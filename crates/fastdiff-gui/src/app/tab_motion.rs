//! Motion of the tab strip: the dragged tab follows the pointer and the other tabs slide into
//! the slots a reorder gives them. Only painting moves; interaction rects stay in the slots.

/// How long a tab takes to slide into its slot after a reorder or a release.
const TAB_SLIDE_SECONDS: f32 = 0.12;
/// Extra time the strip keeps sliding after the last drag frame, so a slide that starts on the
/// final frame is not cut short by the frame clock.
const TAB_SLIDE_GRACE_SECONDS: f64 = 0.05;

/// What a tab needs to move: where the strip's content starts and whether tabs may slide.
#[derive(Clone, Copy)]
pub(super) struct TabMotion {
    /// Left edge of the strip's content. Tab positions are tracked relative to it, so scrolling
    /// the strip or moving the window does not look like a move of the tabs.
    pub origin_x: f32,
    pub slide: bool,
}

/// Whether tabs may slide now. Tabs slide only around a drag: opening or closing a tab, a resize
/// or a zoom change slots too, and those must snap, not glide.
pub(super) fn sliding(ctx: &egui::Context, strip: egui::Id) -> bool {
    let until = ctx.data(|data| data.get_temp::<f64>(strip));
    until.is_some_and(|until| ctx.input(|input| input.time) < until)
}

/// Keeps sliding enabled for a little longer; called on every frame a tab is being dragged.
pub(super) fn keep_sliding(ctx: &egui::Context, strip: egui::Id) {
    let until =
        ctx.input(|input| input.time) + f64::from(TAB_SLIDE_SECONDS) + TAB_SLIDE_GRACE_SECONDS;
    ctx.data_mut(|data| data.insert_temp(strip, until));
}

/// The painted left edge of a tab, relative to the strip's content. egui's value animation
/// returns the previous value on the frame the target changes, so a snap returns the target
/// itself; the call still records it as the point the next slide starts from.
fn painted_x(ctx: &egui::Context, tab_id: u64, target: f32, animate: bool) -> f32 {
    let id = egui::Id::new(("tab-x", tab_id));
    if animate {
        ctx.animate_value_with_time(id, target, TAB_SLIDE_SECONDS)
    } else {
        ctx.animate_value_with_time(id, target, 0.0);
        target
    }
}

fn grab_id(tab_id: u64) -> egui::Id {
    egui::Id::new(("tab-grab", tab_id))
}

/// How far a tab that is not being dragged is painted from its slot. It reaches zero as the tab
/// settles, including a dragged tab that was just released. Also forgets the last grab.
pub(super) fn resting_shift(
    ctx: &egui::Context,
    tab_id: u64,
    motion: TabMotion,
    slot_x: f32,
) -> f32 {
    ctx.data_mut(|data| data.remove::<f32>(grab_id(tab_id)));
    let local = slot_x - motion.origin_x;
    painted_x(ctx, tab_id, local, motion.slide) - local
}

/// How far the dragged tab is painted from its slot: it keeps the point the user grabbed under
/// the pointer, whatever swaps moved its slot, and stays inside the strip's visible area.
pub(super) fn dragged_shift(
    ctx: &egui::Context,
    tab_id: u64,
    motion: TabMotion,
    slot: egui::Rect,
    visible: egui::Rect,
) -> f32 {
    let Some(pointer) = ctx.pointer_latest_pos() else {
        return 0.0;
    };
    let grab = grab_offset(ctx, tab_id, pointer.x, slot.min.x);
    let shift = clamp_shift(pointer.x - grab - slot.min.x, slot, visible);
    painted_x(ctx, tab_id, slot.min.x - motion.origin_x + shift, false);
    shift
}

/// Where in the tab the press landed, fixed on the first drag frame: no swap has moved the slot
/// yet, so the press origin is still measured against the slot it started in.
fn grab_offset(ctx: &egui::Context, tab_id: u64, pointer_x: f32, slot_x: f32) -> f32 {
    let id = grab_id(tab_id);
    if let Some(grab) = ctx.data(|data| data.get_temp::<f32>(id)) {
        return grab;
    }
    let press_x = ctx
        .input(|input| input.pointer.press_origin())
        .map_or(pointer_x, |origin| origin.x);
    let grab = press_x - slot_x;
    ctx.data_mut(|data| data.insert_temp(id, grab));
    grab
}

/// Keeps `slot` shifted by `shift` inside `visible`; a tab wider than the area keeps its left edge.
fn clamp_shift(shift: f32, slot: egui::Rect, visible: egui::Rect) -> f32 {
    shift
        .min(visible.right() - slot.max.x)
        .max(visible.left() - slot.min.x)
}
