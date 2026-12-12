use super::tests::viewer;
use super::*;
use egui_kittest::{Harness, kittest::Queryable};

fn document_tab(path: &str) -> ReviewTab {
    let mut tab = super::tests::fixture();
    tab.request.target = OpenTarget::Document;
    tab.request.repository = path.into();
    tab.has_repository = false;
    tab.document_mode = true;
    tab
}

/// An app with `count` document tabs named `file0.rs`, `file1.rs`, ..., the last one selected.
fn app_with_tabs(count: usize) -> Fastdiff {
    let mut app = viewer();
    app.tabs = (0..count)
        .map(|index| document_tab(&format!("/d/file{index}.rs")))
        .collect();
    app.selected_tab = count - 1;
    app
}

fn harness(app: Fastdiff, width: f32) -> Harness<'static, Fastdiff> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(width, 300.0))
        .build_state(|context, app| app.show(context), app);
    harness.run();
    harness
}

#[test]
fn tab_strip_scroll_style_is_solid_thin_and_fits_under_the_tabs() {
    let style = tab_strip_scroll_style(&egui::style::ScrollStyle::floating());
    assert!(!style.floating, "a floating bar is painted over the tabs");
    assert_eq!(style.bar_width, TAB_SCROLL_BAR_WIDTH);
    assert!(
        style.allocated_width() <= TAB_SCROLL_BAR_WIDTH + TAB_SCROLL_BAR_GAP,
        "the bar band is {}",
        style.allocated_width()
    );
}

#[test]
fn tab_strip_scroll_style_keeps_the_base_colours() {
    let mut base = egui::style::ScrollStyle::floating();
    base.foreground_color = !base.foreground_color;
    base.active_handle_opacity = 0.123;
    let style = tab_strip_scroll_style(&base);
    assert_eq!(style.foreground_color, base.foreground_color);
    assert_eq!(style.active_handle_opacity, 0.123);
}

fn content_top(harness: &Harness<'static, Fastdiff>) -> f32 {
    harness.get_by_label("Search document").rect().top()
}

#[test]
fn a_few_tabs_add_no_scroll_bar_band() {
    let two = harness(app_with_tabs(2), 1200.0);
    let three = harness(app_with_tabs(3), 1200.0);
    assert_eq!(content_top(&two), content_top(&three));
}

#[test]
fn overflowing_tabs_keep_their_place_and_the_row_grows_by_the_scroll_bar_band() {
    let few = harness(app_with_tabs(2), 700.0);
    let few_label = few.get_by_label("file0.rs").rect();
    let many = harness(app_with_tabs(20), 700.0);
    let label = many.get_by_label("file0.rs").rect();
    // The band is added below the tabs, so they neither move nor shrink.
    assert!(
        (label.top() - few_label.top()).abs() <= 0.5
            && (label.height() - few_label.height()).abs() <= 0.5,
        "tab label moved from {few_label:?} to {label:?}"
    );
    // The content below the tab row starts lower by the band, so nothing overlaps the bar.
    let band = tab_strip_scroll_style(&egui::style::ScrollStyle::floating()).allocated_width();
    assert!(
        (content_top(&many) - content_top(&few) - band).abs() <= 0.5,
        "content moved by {} instead of {band}",
        content_top(&many) - content_top(&few)
    );
}

#[test]
fn closing_tabs_until_they_fit_removes_the_scroll_bar_band() {
    let mut harness = harness(app_with_tabs(20), 700.0);
    let overflowing_top = content_top(&harness);
    harness.state_mut().tabs.truncate(2);
    harness.state_mut().selected_tab = 1;
    // The newly selected tab shows a loading spinner, which keeps repainting.
    harness.run_steps(6);
    let fitting = self::harness(app_with_tabs(2), 700.0);
    assert!(overflowing_top > content_top(&fitting));
    assert_eq!(content_top(&harness), content_top(&fitting));
}

/// Where the visible strip ends: the + follows it.
fn plus_left(harness: &Harness<'static, Fastdiff>) -> f32 {
    harness.get_by_label("Open a pull request").rect().left()
}

#[test]
fn the_selected_last_tab_is_scrolled_into_the_visible_strip() {
    let mut harness = harness(app_with_tabs(20), 700.0);
    harness.run();
    harness.run();
    let last = harness.get_by_label("file19.rs").rect();
    let strip_end = harness.get_by_label("UI −").rect().left();
    assert!(
        last.right() <= strip_end && last.left() >= 0.0,
        "selected tab spans {}..{}, the strip ends at {strip_end}",
        last.left(),
        last.right()
    );
    // The whole tab, close button included, is inside the strip.
    let close = harness.get_by_label("Close file19.rs tab").rect();
    assert!(close.right() <= plus_left(&harness), "close at {close:?}");
    // So is a tab that is added last or whose name grows once it is known.
    let state = harness.state_mut();
    state.tabs.push(document_tab(
        "/d/a-much-longer-document-name-than-the-others.rs",
    ));
    state.selected_tab = state.tabs.len() - 1;
    harness.run_steps(6);
    let close = harness
        .get_by_label("Close a-much-longer-document-name-than-the-others.rs tab")
        .rect();
    assert!(close.right() <= plus_left(&harness), "close at {close:?}");
    let state = harness.state_mut();
    state.tabs.push(document_tab("/d/s.rs"));
    state.selected_tab = state.tabs.len() - 1;
    harness.run_steps(6);
    let state = harness.state_mut();
    let last_index = state.tabs.len() - 1;
    state.tabs[last_index].request.repository = "/d/the-name-grows-once-it-is-known.rs".into();
    harness.run_steps(6);
    let close = harness
        .get_by_label("Close the-name-grows-once-it-is-known.rs tab")
        .rect();
    assert!(close.right() <= plus_left(&harness), "close at {close:?}");
    // A name that grows while the strip starts to overflow in the same pass is revealed too.
    let mut small = self::harness(app_with_tabs(4), 700.0);
    small.state_mut().tabs[3].request.repository =
        "/d/this-title-makes-the-strip-overflow.rs".into();
    small.run_steps(6);
    let close = small
        .get_by_label("Close this-title-makes-the-strip-overflow.rs tab")
        .rect();
    assert!(close.right() <= plus_left(&small), "close at {close:?}");
    // The + stays visible between the strip and the controls, with the controls' usual gap.
    let plus = harness.get_by_label("Open a pull request").rect();
    assert!(
        plus.left() >= close.right(),
        "+ at {plus:?}, close {close:?}"
    );
    assert!(
        (strip_end - plus.right() - 8.0).abs() <= 0.5,
        "+ at {plus:?}, controls at {strip_end}"
    );
}

/// The scroll bar track and the selected tab's underline, as painted last frame.
fn painted_bar_and_underline(harness: &Harness<'static, Fastdiff>) -> (egui::Rect, f32) {
    use egui::epaint::Shape;
    fn walk(shape: &Shape, bars: &mut Vec<egui::Rect>, underlines: &mut Vec<f32>) {
        match shape {
            Shape::Vec(list) => list.iter().for_each(|s| walk(s, bars, underlines)),
            Shape::Rect(r) if (r.rect.height() - TAB_SCROLL_BAR_WIDTH).abs() < 0.01 => {
                bars.push(r.rect)
            }
            Shape::LineSegment { points, stroke }
                if stroke.width == 2.0 && points[0].y == points[1].y =>
            {
                underlines.push(points[0].y)
            }
            _ => {}
        }
    }
    let (mut bars, mut underlines) = (Vec::new(), Vec::new());
    for clipped in &harness.output().shapes {
        walk(&clipped.shape, &mut bars, &mut underlines);
    }
    let bar = bars
        .into_iter()
        .find(|rect| rect.width() > 50.0 && rect.top() < 120.0)
        .expect("scroll bar track painted");
    (bar, underlines[0])
}

#[test]
fn the_scroll_bar_is_painted_below_the_tabs_not_over_them() {
    let mut harness = harness(app_with_tabs(20), 700.0);
    harness.run_steps(8);
    let (bar, underline) = painted_bar_and_underline(&harness);
    // The underline is 2 px wide, centred on the bottom edge of the selected tab.
    assert!(
        bar.top() >= underline + 1.0 - 0.01,
        "bar starts at {} but the tab ends at {underline}",
        bar.top()
    );
}

#[test]
fn the_status_bar_ends_with_the_app_version_at_any_width() {
    for width in [420.0, 1200.0] {
        let harness = harness(app_with_tabs(1), width);
        let label = harness.get_by_label(&version_label()).rect();
        assert!(
            label.right() <= width && label.right() >= width - 24.0,
            "{width}: version label at {label:?}"
        );
    }
}

fn tab_ids(app: &Fastdiff) -> Vec<u64> {
    app.tabs.iter().map(|tab| tab.id).collect()
}

/// Everything a reload or a worker priority change would alter, keyed by tab id.
fn tab_activity(app: &Fastdiff) -> Vec<(u64, u64, u64, bool)> {
    let mut activity: Vec<_> = app
        .tabs
        .iter()
        .map(|tab| {
            (
                tab.id,
                tab.generation,
                tab.reflog_generation,
                tab.foreground,
            )
        })
        .collect();
    activity.sort_unstable();
    activity
}

#[test]
fn moving_tabs_keeps_the_selection_on_its_tab_and_reloads_nothing() {
    let mut app = app_with_tabs(4);
    app.selected_tab = 1;
    app.sync_tab_activity();
    let ids = tab_ids(&app);
    let selected = ids[1];
    let before = tab_activity(&app);
    // The selected tab itself, then another tab across it in each direction.
    for (from, to, selected_at) in [(1, 3, 3), (0, 3, 2), (3, 0, 3), (1, 1, 3), (0, 9, 3)] {
        app.move_tab(from, to);
        assert_eq!(app.selected_tab, selected_at, "move {from} -> {to}");
        assert_eq!(
            app.tabs[app.selected_tab].id, selected,
            "move {from} -> {to}"
        );
    }
    let mut moved = tab_ids(&app);
    moved.sort_unstable();
    let mut original = ids;
    original.sort_unstable();
    assert_eq!(moved, original, "no tab is lost or duplicated");
    app.sync_tab_activity();
    assert_eq!(tab_activity(&app), before);
}

/// Presses on `from`, drags to `to` in small steps and releases there.
fn drag_pointer(harness: &mut Harness<'static, Fastdiff>, from: egui::Pos2, to: egui::Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let send = |harness: &mut Harness<'static, Fastdiff>, event| {
        harness.input_mut().events.push(event);
        harness.step();
    };
    send(harness, egui::Event::PointerMoved(from));
    send(harness, button(from, true));
    for step in 1..=10 {
        let pos = from + (to - from) * (step as f32 / 10.0);
        send(harness, egui::Event::PointerMoved(pos));
    }
    send(harness, button(to, false));
    harness.run_steps(3);
}

/// Asserts every tab name is painted at the same distance from its layout slot, which is the
/// case only while no tab is displaced by a drag or a slide.
fn assert_painted_in_slots(harness: &Harness<'static, Fastdiff>) {
    use egui::epaint::Shape;
    fn walk(shape: &Shape, harness: &Harness<'static, Fastdiff>, offsets: &mut Vec<f32>) {
        match shape {
            Shape::Vec(list) => list.iter().for_each(|s| walk(s, harness, offsets)),
            Shape::Text(text) if text.galley.text().starts_with("file") => {
                let slot = harness.get_by_label(text.galley.text()).rect();
                offsets.push(text.pos.x - slot.min.x);
            }
            _ => {}
        }
    }
    let mut offsets = Vec::new();
    for clipped in &harness.output().shapes {
        walk(&clipped.shape, harness, &mut offsets);
    }
    assert!(offsets.len() >= 2, "tab names were painted");
    assert!(
        offsets
            .iter()
            .all(|offset| (offset - offsets[0]).abs() < 0.01),
        "tabs are painted away from their slots: {offsets:?}"
    );
}

#[test]
fn dragging_a_tab_past_its_neighbour_reorders_it_and_a_click_still_selects() {
    let mut harness = harness(app_with_tabs(3), 1200.0);
    let ids = tab_ids(harness.state());
    let generation = harness.state().tabs[2].generation;
    let from = harness.get_by_label("file0.rs").rect().center();
    let to = harness.get_by_label("file1.rs").rect().right_center() + egui::vec2(8.0, 0.0);
    drag_pointer(&mut harness, from, to);
    let state = harness.state();
    assert_eq!(tab_ids(state), [ids[1], ids[0], ids[2]]);
    assert_painted_in_slots(&harness);
    assert_eq!(state.selected_tab, 2, "the selection stays on its tab");
    assert_eq!(
        state.tabs[2].generation, generation,
        "the selected tab was not reloaded"
    );
    // A drag that starts on the close control moves nothing and closes nothing.
    let close = harness.get_by_label("Close file1.rs tab").rect().center();
    drag_pointer(&mut harness, close, close + egui::vec2(160.0, 0.0));
    assert_eq!(tab_ids(harness.state()), [ids[1], ids[0], ids[2]]);
    // A plain click, with no drag, still selects.
    harness.get_by_label("file1.rs").click();
    harness.run_steps(3);
    let state = harness.state();
    assert_eq!(state.tabs[state.selected_tab].id, ids[1]);
    assert_eq!(
        tab_ids(state),
        [ids[1], ids[0], ids[2]],
        "a click does not reorder"
    );
    // Closing a tab moves the tabs after it, which snap into place instead of sliding.
    harness.state_mut().close_tab(1);
    harness.step();
    assert_painted_in_slots(&harness);
}

/// Whether an outline of this color is painted; every tab icon has one.
fn paints_outline(harness: &Harness<'static, Fastdiff>, color: egui::Color32) -> bool {
    harness
        .output()
        .shapes
        .iter()
        .any(|clipped| match &clipped.shape {
            egui::Shape::Path(path) => path.stroke.color == egui::epaint::ColorMode::Solid(color),
            egui::Shape::Circle(circle) => circle.stroke.color == color,
            _ => false,
        })
}

/// A repository, a document and a pull request tab, with the repository tab active.
fn app_with_one_tab_of_each_kind() -> Fastdiff {
    let mut app = app_with_tabs(3);
    app.tabs[0].request.target = OpenTarget::Repository;
    app.tabs[1].request.target = OpenTarget::Document;
    app.tabs[2].request.target = OpenTarget::Repository;
    app.tabs[2].request.pull_request = Some(fastdiff_core::PullRequestSpec {
        repository: None,
        number: 5,
    });
    app.selected_tab = 0;
    app
}

#[test]
fn the_active_tab_is_colored_by_what_it_shows_and_the_others_are_not() {
    let mut harness = harness(app_with_one_tab_of_each_kind(), 1100.0);
    let colors = crate::theme::active(&harness.ctx).app_theme().tab_colors();
    let colors = [colors.repository, colors.document, colors.pull_request];
    for selected in 0..colors.len() {
        harness.state_mut().selected_tab = selected;
        harness.run_steps(3);
        let only_selected = std::array::from_fn(|index| index == selected);
        let icons = colors.map(|color| paints_outline(&harness, color));
        assert_eq!(icons, only_selected);
        let underlined = colors.map(|color| {
            let underline = egui::Stroke::new(2.0, color);
            harness.output().shapes.iter().any(|clipped| {
                matches!(&clipped.shape, egui::Shape::LineSegment { stroke, .. } if *stroke == underline)
            })
        });
        assert_eq!(underlined, only_selected);
    }
}

#[test]
fn an_inactive_tab_shows_its_dimmed_color_while_any_part_of_it_is_hovered() {
    let mut harness = harness(app_with_one_tab_of_each_kind(), 1100.0);
    let theme = crate::theme::active(&harness.ctx).app_theme();
    let dimmed = theme.hovered_tab_icon(theme.tab_colors().document);
    assert!(!paints_outline(&harness, dimmed));
    let close = harness.get_by_label("Close file1.rs tab").rect();
    for over in [close.center(), close.left_center() - egui::vec2(20.0, 0.0)] {
        harness.event(egui::Event::PointerMoved(over));
        harness.run_steps(2);
        assert!(paints_outline(&harness, dimmed), "hovered at {over:?}");
    }
    harness.event(egui::Event::PointerMoved(egui::pos2(600.0, 200.0)));
    harness.run_steps(2);
    assert!(!paints_outline(&harness, dimmed));
}
