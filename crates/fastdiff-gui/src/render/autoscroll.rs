//! Middle-click scrolling: a wheel click drops a marker on the content, and the content then
//! scrolls toward the pointer, faster the farther it is from the marker.
use crate::settings::DEFAULT_SCROLL_LINES;
use egui::{
    Area, Context, CursorIcon, Event, Id, Order, Pos2, Sense, Shape, Stroke,
    scroll_area::ScrollAreaOutput, text_selection::LabelSelectionState, vec2,
};

/// Vertical distance from the marker within which the content rests.
const DEAD_ZONE: f32 = 10.0;
/// Points per second, at the default scroll speed, for each point beyond the dead zone.
const SPEED: f32 = 8.0;
/// The longest frame that counts in full, so a slow one does not jump.
const MAX_FRAME_SECONDS: f32 = 0.1;

#[derive(Clone, Copy)]
struct Autoscroll {
    /// The scroll area that moves.
    owner: Id,
    anchor: Pos2,
    /// The button that started it is still down; releasing it away from the marker stops.
    held: bool,
    /// The last pass that drew the owner. A gap means it was replaced, such as by another tab.
    seen: u64,
}

fn state_id() -> Id {
    Id::new("autoscroll")
}

fn speed_id() -> Id {
    Id::new("autoscroll-speed")
}

/// Makes one wheel step move `lines` rows of code, and scales middle-click scrolling to match.
pub(crate) fn configure_scroll(context: &Context, lines: u8, font_size: f32) {
    let step = f32::from(lines) * (font_size + 5.0);
    if context.options(|options| options.input_options.line_scroll_speed) != step {
        context.options_mut(|options| options.input_options.line_scroll_speed = step);
    }
    let factor = f32::from(lines) / f32::from(DEFAULT_SCROLL_LINES);
    context.data_mut(|data| data.insert_temp(speed_id(), factor));
}

/// Starts, moves or stops middle-click scrolling of the area just shown. Returns whether it is
/// active for this area.
pub(super) fn apply<R>(ui: &egui::Ui, output: &mut ScrollAreaOutput<R>) -> bool {
    let context = ui.ctx();
    let pass = context.cumulative_pass_nr();
    let active = context
        .data(|data| data.get_temp::<Autoscroll>(state_id()))
        .filter(|active| pass.saturating_sub(active.seen) <= 1);
    let next = match active {
        Some(active) if active.owner != output.id => return false,
        Some(active) => proceed(context, active),
        None => start(ui, output),
    };
    let Some(next) = next else {
        if active.is_some() {
            context.data_mut(|data| data.remove::<Autoscroll>(state_id()));
            // Take the marker off the screen.
            context.request_repaint();
        }
        return false;
    };
    let next = Autoscroll { seen: pass, ..next };
    context.data_mut(|data| data.insert_temp(state_id(), next));
    if next.held {
        // The toolkit also pans and selects label text with the middle button.
        context.stop_dragging();
        if let Some(selection) = context.plugin_opt::<LabelSelectionState>() {
            selection.lock().clear_selection();
        }
    }
    // A frame that is laid out again must not move twice.
    if context.current_pass_index() == 0 {
        advance(context, next, output);
    }
    show_overlay(context, next.anchor);
    true
}

fn start<R>(ui: &egui::Ui, output: &ScrollAreaOutput<R>) -> Option<Autoscroll> {
    let anchor = ui.input(|input| {
        input.events.iter().find_map(|event| match event {
            Event::PointerButton {
                pos,
                button: egui::PointerButton::Middle,
                pressed: true,
                ..
            } => Some(*pos),
            _ => None,
        })
    })?;
    let context = ui.ctx();
    // A middle click on a link opens it.
    let on_link = context.output(|output| output.cursor_icon) == CursorIcon::PointingHand;
    let starts = output.inner_rect.contains(anchor)
        && output.content_size.y > output.inner_rect.height()
        && context.layer_id_at(anchor) == Some(ui.layer_id())
        && !on_link;
    starts.then_some(Autoscroll {
        owner: output.id,
        anchor,
        held: true,
        seen: 0,
    })
}

/// The state for this pass, or `None` when the input stops the scrolling.
fn proceed(context: &Context, active: Autoscroll) -> Option<Autoscroll> {
    let (stopped, held) = context.input(|input| {
        // Shortcuts consume their key events before the content is drawn, so ask for held keys.
        let stopped = !input.keys_down.is_empty()
            || input.events.iter().any(|event| {
                matches!(
                    event,
                    Event::PointerButton { pressed: true, .. }
                        | Event::Key { pressed: true, .. }
                        | Event::MouseWheel { .. }
                        | Event::WindowFocused(false)
                )
            });
        (stopped, input.pointer.middle_down())
    });
    let released_away = active.held && !held && distance(context, active.anchor) != 0.0;
    (!stopped && !released_away).then_some(Autoscroll {
        held: active.held && held,
        ..active
    })
}

/// How far the pointer is below (or, negative, above) the dead zone; 0 inside it and while the
/// pointer is outside the window.
fn distance(context: &Context, anchor: Pos2) -> f32 {
    let offset = context
        .input(|input| input.pointer.latest_pos())
        .map_or(0.0, |pointer| pointer.y - anchor.y);
    offset.signum() * (offset.abs() - DEAD_ZONE).max(0.0)
}

fn advance<R>(context: &Context, active: Autoscroll, output: &mut ScrollAreaOutput<R>) {
    let distance = distance(context, active.anchor);
    let offset = output.state.offset.y;
    let maximum = (output.content_size.y - output.inner_rect.height()).max(0.0);
    // Resting, or at the end it scrolls toward: do not keep the window repainting.
    if distance == 0.0 || (distance > 0.0 && offset >= maximum) || (distance < 0.0 && offset <= 0.0)
    {
        return;
    }
    let factor = context
        .data(|data| data.get_temp::<f32>(speed_id()))
        .unwrap_or(1.0);
    let seconds = context
        .input(|input| input.stable_dt)
        .min(MAX_FRAME_SECONDS);
    output.state.offset.y = (offset + distance * SPEED * factor * seconds).clamp(0.0, maximum);
    output.state.store(context, output.id);
    context.request_repaint();
}

/// Draws the marker on a layer over the whole window, which also keeps the click that stops the
/// scrolling from reaching the content.
fn show_overlay(context: &Context, anchor: Pos2) {
    let window = context.content_rect();
    Area::new(Id::new("autoscroll-overlay"))
        .order(Order::Foreground)
        .fixed_pos(window.min)
        .fade_in(false)
        .show(context, |ui| {
            ui.allocate_rect(window, Sense::click_and_drag());
            let fill = ui.visuals().strong_text_color();
            let outline = Stroke::new(1.0, ui.visuals().extreme_bg_color);
            let painter = ui.painter();
            painter.circle(anchor, 2.0, fill, outline);
            for direction in [-1.0, 1.0] {
                let point = |x: f32, y: f32| anchor + vec2(x, y * direction);
                painter.add(Shape::convex_polygon(
                    vec![point(0.0, 12.0), point(-7.0, 5.0), point(7.0, 5.0)],
                    fill,
                    outline,
                ));
            }
        });
    // The cursor would cover the marker it was just clicked on.
    let on_marker = context
        .input(|input| input.pointer.latest_pos())
        .is_some_and(|pointer| pointer.distance(anchor) <= DEAD_ZONE);
    context.set_cursor_icon(if on_marker {
        CursorIcon::None
    } else {
        CursorIcon::AllScroll
    });
}

#[cfg(test)]
mod tests {
    use super::super::{DiffPresentation, markdown::MarkdownView, selection::Pane, tests};
    use super::*;
    use crate::worker::PreparedDocument;
    use egui::PointerButton::{Middle, Primary};
    use egui_kittest::{Harness, kittest::Queryable};
    use std::sync::Arc;

    fn button<S>(harness: &mut Harness<'_, S>, pos: Pos2, button: egui::PointerButton, down: bool) {
        harness.event(Event::PointerMoved(pos));
        harness.event(Event::PointerButton {
            pos,
            button,
            pressed: down,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(2);
    }

    fn move_to<S>(harness: &mut Harness<'_, S>, pos: Pos2) {
        harness.event(Event::PointerMoved(pos));
        harness.run_steps(10);
    }

    fn diff(rows: u32) -> Harness<'static, DiffPresentation> {
        let rows = (1..=rows).map(|n| tests::row(fastdiff_core::RowKind::Change, n as _));
        let presentation = DiffPresentation::new(tests::prepare(rows.collect()), false);
        Harness::builder()
            .with_size(vec2(800.0, 300.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, diff: &mut DiffPresentation| diff.show(ui, Id::new("diff"), 13.0),
                presentation,
            )
    }

    #[test]
    fn a_middle_click_scrolls_toward_the_pointer_until_a_click_that_does_nothing_else() {
        let mut harness = diff(200);
        let document = harness.state().document.clone();
        harness
            .state_mut()
            .selection
            .select_all(&document, 0, Pane::Old);
        harness.run();
        let selection = harness.state().selection.range;
        let anchor = Pos2::new(200.0, 120.0);
        button(&mut harness, anchor, Middle, true);
        button(&mut harness, anchor, Middle, false);
        assert_eq!(harness.state().scroll_y, 0.0, "it rests at the marker");
        move_to(&mut harness, anchor + vec2(0.0, 100.0));
        let down = harness.state().scroll_y;
        assert!(down > 50.0, "{down}");
        move_to(&mut harness, anchor - vec2(0.0, 60.0));
        let up = harness.state().scroll_y;
        assert!(up < down, "{up} {down}");
        // At the top it stops asking for frames, so `run` settles.
        harness.run_steps(60);
        harness.run();
        assert_eq!(harness.state().scroll_y, 0.0);

        move_to(&mut harness, anchor + vec2(0.0, 100.0));
        button(&mut harness, anchor + vec2(0.0, 100.0), Primary, true);
        button(&mut harness, anchor + vec2(0.0, 100.0), Primary, false);
        let stopped = harness.state().scroll_y;
        move_to(&mut harness, anchor + vec2(0.0, 150.0));
        assert_eq!(harness.state().scroll_y, stopped);
        assert_eq!(harness.state().selection.range, selection);
    }

    #[test]
    fn a_held_middle_button_scrolls_until_released_and_short_content_never_does() {
        let anchor = Pos2::new(200.0, 60.0);
        let below = anchor + vec2(0.0, 100.0);
        let mut harness = diff(200);
        button(&mut harness, anchor, Middle, true);
        move_to(&mut harness, below);
        assert!(harness.state().scroll_y > 50.0);
        button(&mut harness, below, Middle, false);
        let stopped = harness.state().scroll_y;
        // Twice the lines of the setting scrolls twice as far in the same time.
        let mut faster = diff(200);
        configure_scroll(&faster.ctx, DEFAULT_SCROLL_LINES * 2, 13.0);
        button(&mut faster, anchor, Middle, true);
        move_to(&mut faster, below);
        button(&mut faster, below, Middle, false);
        let ratio = faster.state().scroll_y / stopped;
        assert!((ratio - 2.0).abs() < 0.01, "{ratio}");

        harness.run_steps(10);
        assert_eq!(harness.state().scroll_y, stopped);

        let mut harness = diff(3);
        button(&mut harness, anchor, Middle, true);
        move_to(&mut harness, below);
        assert!(
            harness
                .ctx
                .data(|data| data.get_temp::<Autoscroll>(state_id()))
                .is_none()
        );
    }

    #[test]
    fn the_preview_scrolls_without_selecting_text_and_a_link_does_not_start_it() {
        let text = format!(
            "[link](https://a.io)\n\nstart\n\n{}",
            "more text\n\n".repeat(80)
        );
        let document = Arc::new(PreparedDocument::from_text(
            "a.md".into(),
            text,
            &fastdiff_core::CancelToken::default(),
        ));
        let mut view = MarkdownView::default();
        view.resolve(&document);
        let mut harness = Harness::builder()
            .with_size(vec2(600.0, 300.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, view: &mut MarkdownView| {
                    view.show(ui, "preview", 13.0);
                },
                view,
            );
        harness.run();
        let active = |harness: &Harness<'_, MarkdownView>| {
            harness
                .ctx
                .data(|data| data.get_temp::<Autoscroll>(state_id()))
                .is_some()
        };
        let link = harness.get_by_label("link").rect().center();
        harness.hover_at(link);
        harness.run();
        button(&mut harness, link, Middle, true);
        button(&mut harness, link, Middle, false);
        assert!(!active(&harness));

        let start = harness.get_by_label("start").rect();
        harness.hover_at(start.center());
        harness.run();
        button(&mut harness, start.center(), Middle, true);
        move_to(&mut harness, start.center() + vec2(0.0, 100.0));
        assert!(active(&harness));
        let moved = start.top() - harness.get_by_label("start").rect().top();
        assert!(moved > 50.0, "{moved}");
        let selection = harness.ctx.plugin::<LabelSelectionState>();
        assert!(!selection.lock().has_selection());
    }
}
