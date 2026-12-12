//! The repository tab strip: identity tabs, their close controls and the window-wide controls beside them.
use super::tab_motion::{self, TabMotion};
use super::{Fastdiff, ReviewTab, theme_menu};
use crate::settings::step_zoom;
use fastdiff_cli::OpenTarget;

const TAB_ROW_HEIGHT: f32 = 32.0;
/// The + button after the tabs.
const PLUS_BUTTON_WIDTH: f32 = 24.0;
/// Thickness of the tab strip's scroll bar. It sits in its own band under the tabs.
pub(super) const TAB_SCROLL_BAR_WIDTH: f32 = 4.0;
/// Space between the tabs and the scroll bar.
pub(super) const TAB_SCROLL_BAR_GAP: f32 = 1.0;
const TAB_ICON_SIZE: f32 = 11.0;
/// Space between the tab name and its close control; with the control's own padding the ✕ sits
/// as far from the name as from the tab's right edge.
const TAB_CLOSE_GAP: f32 = 8.0;
/// A folder suffix wider than this is truncated so it cannot push the close control away.
const TAB_SUFFIX_MAX_WIDTH: f32 = 140.0;
/// While a tab is dragged within this distance of the strip's edge, the strip scrolls that way.
const TAB_DRAG_EDGE_ZONE: f32 = 24.0;
/// Points the strip scrolls per frame while a dragged tab waits in the edge zone.
const TAB_DRAG_EDGE_SCROLL_STEP: f32 = 8.0;

/// How far the ✕ goes from the text color to the strong one while the pointer is on it.
const TAB_CLOSE_HOVER_STRENGTH: f32 = 0.5;

/// What a tab shows, which decides its icon and its color while active or hovered.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TabKind {
    Repository,
    Document,
    PullRequest,
}

impl TabKind {
    fn color(self, theme: &crate::theme::Theme) -> egui::Color32 {
        let colors = theme.tab_colors();
        match self {
            Self::Repository => colors.repository,
            Self::Document => colors.document,
            Self::PullRequest => colors.pull_request,
        }
    }
}

struct TabView<'a> {
    title: &'a str,
    name: &'a str,
    folder: Option<&'a str>,
    selected: bool,
    kind: TabKind,
    reveal: bool,
}

enum TabAction {
    Select,
    Close,
}

/// Where a drawn tab sits, where it is painted, and whether the user is dragging it.
struct TabHandle {
    rect: egui::Rect,
    painted: egui::Rect,
    dragging: bool,
}

/// What the strip collects while it lays the tabs out.
#[derive(Default)]
struct StripState {
    close: Option<usize>,
    drag: StripDrag,
    /// Where the selected tab's width is remembered, and its width this pass.
    selected: Option<(egui::Id, f32)>,
}

impl StripState {
    /// Whether the selected tab's width differs from the one remembered, then remembers it. Only
    /// a pass that is kept calls this, so a discarded pass sees the same growth again.
    fn selected_grew(&self, ui: &egui::Ui) -> bool {
        let Some((key, width)) = self.selected else {
            return false;
        };
        let previous = ui.data(|data| data.get_temp::<f32>(key));
        ui.data_mut(|data| data.insert_temp(key, width));
        previous.is_some_and(|previous| (previous - width).abs() > 0.5)
    }
}

/// Stores what the next pass needs: the selection, and whether to reveal the tab once more.
fn remember_reveal(ui: &egui::Ui, selection: TabSelection, reveal_next: bool) {
    ui.data_mut(|data| {
        data.insert_temp(selection_id(ui), selection);
        data.insert_temp(reveal_again_id(ui), reveal_next);
    });
    if reveal_next {
        ui.ctx().request_repaint();
    }
}

/// The names the strip shows, worked out once per pass.
struct TabNames<'a> {
    titles: Vec<&'a str>,
    labels: Vec<Option<String>>,
    hovers: Vec<Option<String>>,
    suffixes: Vec<Option<String>>,
}

impl<'a> TabNames<'a> {
    fn of(tabs: &'a [ReviewTab]) -> Self {
        let titles = tab_titles(tabs);
        // A pull request tab is named after the pull request, not its repository folder.
        let labels: Vec<Option<String>> = tabs.iter().map(ReviewTab::pull_request_label).collect();
        let hovers = tabs.iter().map(ReviewTab::pull_request_hover).collect();
        let keys: Vec<String> = titles
            .iter()
            .zip(&labels)
            .map(|(title, label)| match label {
                Some(label) => label.replace(['/', '\\'], "\u{2215}"),
                None => (*title).to_owned(),
            })
            .collect();
        let suffixes = tab_suffixes(&keys.iter().map(String::as_str).collect::<Vec<_>>());
        Self {
            titles,
            labels,
            hovers,
            suffixes,
        }
    }

    fn view(&self, index: usize, tab: &ReviewTab, selected: bool, reveal: bool) -> TabView<'_> {
        let title = self.titles[index];
        TabView {
            title: self.hovers[index].as_deref().unwrap_or(title),
            name: self.labels[index].as_deref().unwrap_or(tab_name(title)),
            folder: self.suffixes[index].as_deref(),
            selected,
            kind: if tab.is_pull_request() {
                TabKind::PullRequest
            } else if tab.request.target == OpenTarget::Document {
                TabKind::Document
            } else {
                TabKind::Repository
            },
            reveal: selected && reveal,
        }
    }
}

/// The tabs' slots as laid out this pass, and the one being dragged with where it is painted.
#[derive(Default)]
struct StripDrag {
    rects: Vec<egui::Rect>,
    dragged: Option<(usize, egui::Rect)>,
}

impl StripDrag {
    fn record(&mut self, index: usize, handle: &TabHandle) {
        self.rects.push(handle.rect);
        if handle.dragging {
            self.dragged = Some((index, handle.painted));
        }
    }

    /// The dragged tab's current and next position, one step toward where it is painted. It
    /// swaps as soon as its leading edge passes the middle of its neighbour, so the swap comes
    /// at the same point wherever the tab was grabbed. The neighbour then sits on the other
    /// side with its middle beyond the tab's trailing edge, so a still tab cannot swap back.
    fn step(&self) -> Option<(usize, usize)> {
        let (from, painted) = self.dragged?;
        let passed_left = from > 0 && painted.left() < self.rects[from - 1].center().x;
        let passed_right = self
            .rects
            .get(from + 1)
            .is_some_and(|next| painted.right() > next.center().x);
        match (passed_left, passed_right) {
            (true, _) => Some((from, from - 1)),
            (_, true) => Some((from, from + 1)),
            _ => None,
        }
    }
}

/// How far to scroll the strip this frame while a tab is dragged near one of its ends.
fn edge_scroll_delta(pointer_x: f32, viewport: egui::Rect) -> f32 {
    if pointer_x < viewport.left() + TAB_DRAG_EDGE_ZONE {
        TAB_DRAG_EDGE_SCROLL_STEP
    } else if pointer_x > viewport.right() - TAB_DRAG_EDGE_ZONE {
        -TAB_DRAG_EDGE_SCROLL_STEP
    } else {
        0.0
    }
}

/// A solid, thin scroll bar for the tab strip. egui's default bar floats over the content, so on
/// hover it covered the tab names; a solid bar takes its own band, and only while tabs overflow.
pub(super) fn tab_strip_scroll_style(base: &egui::style::ScrollStyle) -> egui::style::ScrollStyle {
    egui::style::ScrollStyle {
        floating: false,
        bar_width: TAB_SCROLL_BAR_WIDTH,
        bar_inner_margin: TAB_SCROLL_BAR_GAP,
        bar_outer_margin: 0.0,
        ..*base
    }
}

pub(super) fn tab_name(title: &str) -> &str {
    title
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(title)
}

fn parent_segments(title: &str) -> Vec<&str> {
    let mut segments: Vec<&str> = title
        .trim_end_matches(['/', '\\'])
        .split(['/', '\\'])
        .filter(|segment| !segment.is_empty())
        .collect();
    segments.pop();
    segments
}

fn parent_tail(parents: &[&str], depth: usize) -> Option<String> {
    let tail = &parents[parents.len().saturating_sub(depth)..];
    (!tail.is_empty()).then(|| tail.join("/"))
}

/// For tabs that share a name, the shortest run of parent folders that tells them apart.
pub(super) fn tab_suffixes(titles: &[&str]) -> Vec<Option<String>> {
    titles
        .iter()
        .enumerate()
        .map(|(index, title)| {
            let name = tab_name(title);
            let rivals: Vec<Vec<&str>> = titles
                .iter()
                .enumerate()
                .filter(|&(other, other_title)| other != index && tab_name(other_title) == name)
                .map(|(_, other_title)| parent_segments(other_title))
                .collect();
            if rivals.is_empty() {
                return None;
            }
            let own = parent_segments(title);
            let longest = rivals.iter().map(Vec::len).fold(own.len(), usize::max);
            let depth = (1..=longest.max(1))
                .find(|&depth| {
                    rivals
                        .iter()
                        .all(|rival| parent_tail(rival, depth) != parent_tail(&own, depth))
                })
                .unwrap_or(longest);
            parent_tail(&own, depth)
        })
        .collect()
}

impl Fastdiff {
    pub(super) fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let selection = self.selection();
        let selection_changed = reveal_selected(ui, selection);
        // The pass after a change reveals again: the strip clamps a scroll to the width it had
        // the pass before, so a tab that just grew or arrived is only half in view the first time.
        let reveal_again = ui
            .data(|data| data.get_temp::<bool>(reveal_again_id(ui)))
            .unwrap_or(false);
        let names = TabNames::of(&self.tabs);
        let popover_open = self.open_pull_request.is_open();
        let slide_id = ui.id().with("tab-slide-until");
        let slide = tab_motion::sliding(ui.ctx(), slide_id);
        // The tabs are created before the window-wide controls so keyboard and screen-reader
        // order reach them first. The controls sit at the right edge, so the tabs reserve the
        // width the controls had on the previous pass.
        // The row grows by the scroll bar band only while the tabs overflow, as seen last pass.
        let overflowing = ui
            .data(|data| data.get_temp::<bool>(overflow_id(ui)))
            .unwrap_or(false);
        let band = if overflowing {
            tab_strip_scroll_style(&ui.spacing().scroll).allocated_width()
        } else {
            0.0
        };
        let (_, row) = ui.allocate_space(egui::vec2(ui.available_width(), TAB_ROW_HEIGHT + band));
        let controls_width = ui
            .data(|data| data.get_temp::<f32>(controls_width_id(ui)))
            .unwrap_or(0.0);
        let gap = ui.spacing().item_spacing.x;
        let split = (row.max.x - controls_width).max(row.min.x);
        // The + stays outside the scroll area, so it is always visible and its popover has a
        // real anchor; the tabs scroll in the room it leaves.
        let tabs_rect = row.with_max_x((split - gap - PLUS_BUTTON_WIDTH).max(row.min.x));
        let mut state = StripState::default();
        let reveal = selection_changed || reveal_again;
        let strip = Self::tab_strip(
            ui,
            tabs_rect,
            (&self.tabs, &mut self.selected_tab),
            &names,
            (reveal, slide),
            &mut state,
        );
        // Right after the last visible tab, or at the end of the strip when the tabs overflow.
        let plus_x = tabs_rect.min.x + strip.content_size.x.min(strip.inner_rect.width());
        self.place_plus(ui, egui::pos2(plus_x, row.min.y), popover_open);
        let overflows = strip.content_size.x > strip.inner_rect.width() + 0.5;
        let overflow_changed = overflows != overflowing;
        if overflow_changed {
            let id = overflow_id(ui);
            ui.data_mut(|data| data.insert_temp(id, overflows));
            ui.ctx().request_discard("tab strip overflow changed");
        }
        let controls_changed = self.show_controls(ui, row, split, controls_width);
        if !controls_changed && !overflow_changed {
            // Read again: a click on a tab this pass already moved the selection, and storing
            // it now keeps that click from scrolling the strip on the next pass. The selected
            // tab's width is stored here too, so a pass that is discarded sees the growth again.
            let grew = state.selected_grew(ui);
            remember_reveal(ui, self.selection(), selection_changed || grew);
        }
        ui.separator();
        if state.drag.dragged.is_some() {
            tab_motion::keep_sliding(ui.ctx(), slide_id);
        }
        let reorder = state.drag.step();
        if let Some(index) = state.close {
            self.close_tab(index);
        } else {
            if let Some((from, to)) = reorder {
                self.move_tab(from, to);
            }
            self.sync_tab_activity();
        }
    }

    /// The scrolling strip of tabs inside `tabs_rect`.
    fn tab_strip(
        ui: &mut egui::Ui,
        tabs_rect: egui::Rect,
        (tabs, selected_tab): (&[ReviewTab], &mut usize),
        names: &TabNames,
        (reveal, slide): (bool, bool),
        state: &mut StripState,
    ) -> egui::scroll_area::ScrollAreaOutput<()> {
        let mut tabs_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(tabs_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        tabs_ui.spacing_mut().scroll = tab_strip_scroll_style(&ui.spacing().scroll);
        egui::ScrollArea::horizontal()
            .id_salt("repository-tabs")
            .auto_shrink([false, true])
            // A drag on a tab reorders it, so it must not also scroll the strip.
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: false,
                ..Default::default()
            })
            .show(&mut tabs_ui, |ui| {
                // `ui.horizontal` is only as tall as a button and centres the 32 px tabs on that, which
                // hangs them below the scroll area. A row of exactly the tab height keeps the tabs
                // inside it, so the scroll bar band sits under them and not over them.
                let row = egui::vec2(ui.available_width(), TAB_ROW_HEIGHT);
                ui.allocate_ui_with_layout(
                    row,
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let motion = TabMotion {
                            origin_x: ui.max_rect().min.x,
                            slide,
                        };
                        for (index, tab) in tabs.iter().enumerate() {
                            let selected = index == *selected_tab;
                            let view = names.view(index, tab, selected, reveal);
                            // Child ids follow the tab, not its position, when tabs are reordered.
                            let handle = ui
                                .push_id(tab.id, |ui| {
                                    Self::tab(ui, tab.id, view, motion, |action| match action {
                                        TabAction::Select => *selected_tab = index,
                                        TabAction::Close => state.close = Some(index),
                                    })
                                })
                                .inner;
                            state.drag.record(index, &handle);
                            if selected {
                                // The title of a pull request arrives after its tab opened.
                                let key = ui.id().with(("selected-tab-width", tab.id));
                                state.selected = Some((key, handle.rect.width()));
                            }
                        }
                        if state.drag.dragged.is_some() {
                            scroll_strip_at_edge(ui);
                        }
                    },
                );
            })
    }

    fn place_plus(&mut self, ui: &mut egui::Ui, at: egui::Pos2, popover_open: bool) {
        let mut plus_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_size(
                    at,
                    egui::vec2(PLUS_BUTTON_WIDTH, TAB_ROW_HEIGHT),
                ))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let plus = Self::open_pull_request_button(&mut plus_ui, popover_open);
        if plus.clicked() {
            self.open_pull_request.toggle();
        }
        self.show_open_popover(ui.ctx(), plus.rect);
    }

    /// The window-wide controls at the right end of the row. Returns whether their width changed,
    /// which discards the pass so the tabs reserve the right room.
    fn show_controls(
        &mut self,
        ui: &mut egui::Ui,
        row: egui::Rect,
        split: f32,
        previous_width: f32,
    ) -> bool {
        let mut controls_ui = ui.new_child(
            egui::UiBuilder::new()
                // The controls keep the tab row height; the extra band under it is the scroll bar's.
                .max_rect(row.with_min_x(split).with_max_y(row.min.y + TAB_ROW_HEIGHT))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        Self::global_controls(&mut controls_ui, &mut self.help_open, &mut self.appearance);
        let measured = controls_ui.min_rect().width();
        let changed = (measured - previous_width).abs() > 0.5;
        if changed {
            let id = controls_width_id(ui);
            ui.data_mut(|data| data.insert_temp(id, measured));
            ui.ctx().request_discard("global controls changed width");
        }
        changed
    }

    /// What the strip scrolls to: the selected tab's identity and how many tabs there are, so a
    /// reorder, which changes neither, does not scroll the selected tab to the centre.
    fn selection(&self) -> TabSelection {
        (
            self.tabs.get(self.selected_tab).map(|tab| tab.id),
            self.tabs.len(),
        )
    }

    fn tab(
        ui: &mut egui::Ui,
        tab_id: u64,
        view: TabView,
        motion: TabMotion,
        act: impl FnMut(TabAction),
    ) -> TabHandle {
        let drag_id = egui::Id::new(("tab-drag", tab_id));
        // The drag area is registered here, before the tab's buttons, with a rect that is
        // replaced once the tab has its size. egui gives a click to the topmost widget that
        // senses it, but ignores clicks on anything under a drag-only widget, so a drag area
        // added after the buttons would swallow every click on the tab.
        ui.interact(
            egui::Rect::from_min_size(ui.cursor().min, egui::Vec2::ZERO),
            drag_id,
            egui::Sense::DRAG,
        );
        let (slot, close, shift) = if ui.ctx().is_being_dragged(drag_id) {
            Self::dragged_tab(ui, tab_id, view, motion, act)
        } else {
            Self::resting_tab(ui, tab_id, view, motion, act)
        };
        // The close control is left out, so a press on it closes the tab and cannot start a drag.
        // The drag area stays in the strip's layer and in the tab's slot while its tab is painted
        // elsewhere: the layer a tab floats on takes no input, and a widget that moved with the
        // pointer would lose the drag it is following.
        let grip = slot.with_max_x(close.min.x);
        let response = ui.interact(grip, drag_id, egui::Sense::DRAG);
        if response.dragged() {
            // A hand, not `Grabbing`: Windows shows `Grab` and `Grabbing` as the four-way move arrow.
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        TabHandle {
            rect: slot,
            painted: slot.translate(egui::vec2(shift, 0.0)),
            dragging: response.dragged(),
        }
    }

    /// A tab at rest or sliding into its slot: painted in the strip, shifted by the slide.
    fn resting_tab(
        ui: &mut egui::Ui,
        tab_id: u64,
        view: TabView,
        motion: TabMotion,
        act: impl FnMut(TabAction),
    ) -> (egui::Rect, egui::Rect, f32) {
        let shift = tab_motion::resting_shift(ui.ctx(), tab_id, motion, ui.cursor().min.x);
        let (slot, close) = ui
            .with_visual_transform(
                egui::emath::TSTransform::from_translation(egui::vec2(shift, 0.0)),
                |ui| tab_body(ui, view, false, act),
            )
            .inner;
        (slot, close, shift)
    }

    /// The tab being dragged: painted on its own layer above the strip, following the pointer
    /// sideways. Its slot stays in the strip's layout, marked by a faint placeholder.
    fn dragged_tab(
        ui: &mut egui::Ui,
        tab_id: u64,
        view: TabView,
        motion: TabMotion,
        act: impl FnMut(TabAction),
    ) -> (egui::Rect, egui::Rect, f32) {
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new(("tab-float", tab_id)));
        let (slot, close) = ui
            .scope_builder(egui::UiBuilder::new().layer_id(layer), |ui| {
                tab_body(ui, view, true, act)
            })
            .inner;
        let shift = tab_motion::dragged_shift(ui.ctx(), tab_id, motion, slot, ui.clip_rect());
        let transform = egui::emath::TSTransform::from_translation(egui::vec2(shift, 0.0));
        ui.ctx().transform_layer_shapes(layer, transform);
        ui.painter().rect_filled(
            slot,
            tab_corner_radius(),
            crate::theme::active(ui.ctx())
                .app_theme()
                .active_tab_fill()
                .gamma_multiply(0.5),
        );
        // The pointer may rest between events while the tab follows it.
        ui.ctx().request_repaint();
        (slot, close, shift)
    }

    fn open_pull_request_button(ui: &mut egui::Ui, open: bool) -> egui::Response {
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(PLUS_BUTTON_WIDTH, 24.0), egui::Sense::click());
        let response = response.on_hover_text("Open a pull request");
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                ui.is_enabled(),
                "Open a pull request",
            )
        });
        let color = if open || response.hovered() || response.has_focus() {
            ui.visuals().strong_text_color()
        } else {
            ui.visuals().weak_text_color()
        };
        plus_icon(ui, rect, color);
        focus_ring(ui, &response);
        response
    }

    /// Window-wide controls: they apply to every tab, so they sit beside the tabs, not in a tab's toolbar.
    /// Added left to right in visual order, so keyboard and screen-reader order match what is seen.
    fn global_controls(
        ui: &mut egui::Ui,
        help_open: &mut bool,
        appearance: &mut theme_menu::Appearance,
    ) {
        let zoom = ui.ctx().zoom_factor();
        if ui
            .small_button("UI −")
            .on_hover_text("Scale the whole interface")
            .clicked()
        {
            ui.ctx().set_zoom_factor(step_zoom(zoom, false));
        }
        ui.small(format!("{:.0}%", zoom * 100.0));
        if ui
            .small_button("UI +")
            .on_hover_text("Scale the whole interface")
            .clicked()
        {
            ui.ctx().set_zoom_factor(step_zoom(zoom, true));
        }
        appearance.show_menu(ui);
        if ui.small_button("Help").clicked() {
            *help_open = true;
        }
    }
}

fn overflow_id(ui: &egui::Ui) -> egui::Id {
    ui.id().with("tab-strip-overflow")
}

fn controls_width_id(ui: &egui::Ui) -> egui::Id {
    ui.id().with("global-controls-width")
}

fn reveal_again_id(ui: &egui::Ui) -> egui::Id {
    ui.id().with("reveal-selected-again")
}

fn selection_id(ui: &egui::Ui) -> egui::Id {
    ui.id().with("selected-repository-tab")
}

/// The selected tab's id, if any, and the tab count.
type TabSelection = (Option<u64>, usize);

/// Whether the selection changed since the last kept pass, which is when the selected tab is
/// scrolled into view. Read-only: a pass that is discarded must not consume the change.
fn reveal_selected(ui: &egui::Ui, selection: TabSelection) -> bool {
    let previous = ui.data(|data| data.get_temp::<TabSelection>(selection_id(ui)));
    previous != Some(selection)
}

/// Scrolls the strip toward an end while the pointer holds a dragged tab near it.
fn scroll_strip_at_edge(ui: &egui::Ui) {
    let Some(pointer) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    let delta = edge_scroll_delta(pointer.x, ui.clip_rect());
    if delta != 0.0 {
        ui.scroll_with_delta(egui::vec2(delta, 0.0));
        ui.ctx().request_repaint();
    }
}

/// The path each tab is named after: the file for a document tab, the repository root otherwise.
fn tab_titles(tabs: &[ReviewTab]) -> Vec<&str> {
    tabs.iter()
        .map(|tab| {
            if tab.request.target == OpenTarget::Document {
                tab.request.repository.as_str()
            } else {
                tab.root.as_str()
            }
        })
        .collect()
}

fn tab_corner_radius() -> egui::CornerRadius {
    egui::CornerRadius {
        nw: 4,
        ne: 4,
        sw: 0,
        se: 0,
    }
}

/// The tab's frame, content and selection underline. Returns the frame's rect and the close
/// control's rect. `lifted` is true while the tab is dragged and keeps its background.
fn tab_body(
    ui: &mut egui::Ui,
    view: TabView,
    lifted: bool,
    mut act: impl FnMut(TabAction),
) -> (egui::Rect, egui::Rect) {
    let TabView {
        title,
        name,
        folder,
        selected,
        kind,
        reveal,
    } = view;
    let theme = crate::theme::active(ui.ctx()).app_theme();
    let color = kind.color(theme);
    let fill = if selected || lifted {
        theme.active_tab_fill()
    } else {
        egui::Color32::TRANSPARENT
    };
    let mut frame = egui::Frame::new()
        .fill(fill)
        .corner_radius(tab_corner_radius())
        .inner_margin(egui::Margin::symmetric(8, 4))
        .begin(ui);
    let content = &mut frame.content_ui;
    let (icon, mut over_label) = tab_icon_slot(content, &mut act);
    content.add_space(4.0);
    over_label |= tab_label(content, title, name, selected, &mut act);
    if let Some(folder) = folder {
        content.add_space(2.0);
        over_label |= tab_suffix(content, folder, &mut act);
    }
    content.add_space(TAB_CLOSE_GAP);
    let close = close_control(content, name, selected || over_label, &mut act);
    // The icon answers to the whole tab, so it is painted once the size of the tab is known.
    let hovered = ui.rect_contains_pointer(frame.content_ui.min_rect() + frame.frame.inner_margin);
    let icon_color = if selected {
        color
    } else if hovered {
        theme.hovered_tab_icon(color)
    } else {
        ui.visuals().weak_text_color()
    };
    paint_tab_icon(&frame.content_ui, icon, icon_color, kind);
    let response = frame.end(ui);
    if selected {
        selected_underline(ui, &response, color, reveal);
    }
    (response.rect, close)
}

pub(super) fn focus_ring(ui: &egui::Ui, response: &egui::Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            2.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
}

/// Width of `text` laid out on one line, for sizing a truncating widget to its content.
fn text_width(ui: &egui::Ui, text: &str, style: egui::TextStyle, color: egui::Color32) -> f32 {
    let font = style.resolve(ui.style());
    ui.painter()
        .layout_no_wrap(text.to_owned(), font, color)
        .size()
        .x
}

/// Room for the tab's icon; returns where to paint it and whether the pointer is over it.
fn tab_icon_slot(ui: &mut egui::Ui, act: &mut impl FnMut(TabAction)) -> (egui::Rect, bool) {
    // Allocate the full label height so the icon centers on the name. CLICK without
    // FOCUSABLE: the name button is the tab's keyboard stop, not the icon.
    let (slot, response) =
        ui.allocate_exact_size(egui::vec2(TAB_ICON_SIZE, 24.0), egui::Sense::CLICK);
    if response.clicked() {
        act(TabAction::Select);
    }
    let icon = egui::Rect::from_center_size(slot.center(), egui::Vec2::splat(TAB_ICON_SIZE));
    (icon, response.hovered())
}

fn paint_tab_icon(ui: &egui::Ui, icon: egui::Rect, color: egui::Color32, kind: TabKind) {
    match kind {
        TabKind::Document => crate::sidebar::document_icon(ui, icon, color),
        TabKind::PullRequest => crate::sidebar::pull_request_icon(ui, icon, color),
        TabKind::Repository => crate::sidebar::folder_icon(ui, icon, false, color),
    }
}

/// The + after the last tab, which opens the pull request popover. Weak until hovered or open.
fn plus_icon(ui: &egui::Ui, rect: egui::Rect, color: egui::Color32) {
    let center = rect.center();
    let stroke = egui::Stroke::new(1.2, color);
    for (a, b) in [
        (egui::vec2(-4.0, 0.0), egui::vec2(4.0, 0.0)),
        (egui::vec2(0.0, -4.0), egui::vec2(0.0, 4.0)),
    ] {
        ui.painter().line_segment([center + a, center + b], stroke);
    }
}

/// The name button, the tab's keyboard stop; returns whether the pointer is over it.
fn tab_label(
    ui: &mut egui::Ui,
    title: &str,
    name: &str,
    selected: bool,
    act: &mut impl FnMut(TabAction),
) -> bool {
    let width =
        text_width(ui, name, egui::TextStyle::Button, ui.visuals().text_color()).clamp(48.0, 180.0);
    let label = egui::RichText::new(name).color(if selected {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    });
    let response = ui.add_sized(
        [width, 24.0],
        egui::Button::new(label).frame(false).truncate(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            name,
        )
    });
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::Tab);
        node.clear_toggled();
        node.set_selected(selected);
    });
    focus_ring(ui, &response);
    let hovered = response.hovered();
    if response.on_hover_text(title).clicked() {
        act(TabAction::Select);
    }
    hovered
}

/// The parent-folder suffix that tells same-named tabs apart; returns whether the pointer is over it.
fn tab_suffix(ui: &mut egui::Ui, folder: &str, act: &mut impl FnMut(TabAction)) -> bool {
    let width = text_width(
        ui,
        folder,
        egui::TextStyle::Small,
        ui.visuals().weak_text_color(),
    )
    .min(TAB_SUFFIX_MAX_WIDTH);
    let suffix = ui.add_sized(
        [width, 24.0],
        egui::Label::new(egui::RichText::new(folder).small().weak())
            .selectable(false)
            .truncate()
            .sense(egui::Sense::CLICK),
    );
    if suffix.clicked() {
        act(TabAction::Select);
    }
    suffix.hovered()
}

/// The ✕ button, painted by hand because egui's default fonts have no such glyph.
/// `emphasized` is true while the tab is selected or hovered.
fn close_control(
    ui: &mut egui::Ui,
    name: &str,
    emphasized: bool,
    act: &mut impl FnMut(TabAction),
) -> egui::Rect {
    let response = ui.add_sized([24.0, 24.0], egui::Button::new("").frame(false));
    let close_label = format!("Close {name} tab");
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &close_label)
    });
    focus_ring(ui, &response);
    let center = response.rect.center();
    let color = if response.hovered() {
        ui.visuals()
            .text_color()
            .lerp_to_gamma(ui.visuals().strong_text_color(), TAB_CLOSE_HOVER_STRENGTH)
    } else if emphasized {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let stroke = egui::Stroke::new(1.2, color);
    for (a, b) in [((-3.0, -3.0), (3.0, 3.0)), ((-3.0, 3.0), (3.0, -3.0))] {
        ui.painter().line_segment(
            [center + egui::vec2(a.0, a.1), center + egui::vec2(b.0, b.1)],
            stroke,
        );
    }
    let rect = response.rect;
    if response.on_hover_text(close_label).clicked() {
        act(TabAction::Close);
    }
    rect
}

fn selected_underline(ui: &egui::Ui, frame: &egui::Response, color: egui::Color32, reveal: bool) {
    if reveal {
        frame.scroll_to_me(Some(egui::Align::Center));
    }
    ui.painter().line_segment(
        [frame.rect.left_bottom(), frame.rect.right_bottom()],
        egui::Stroke::new(2.0, color),
    );
}
