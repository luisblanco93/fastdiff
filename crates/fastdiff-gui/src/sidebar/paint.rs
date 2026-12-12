use super::model::TreeRow;
use egui::{Align2, Color32, Pos2, Rect, Response, Stroke, Ui, Vec2, pos2, vec2};
use fastdiff_core::FileChange;

pub(super) fn search_field(ui: &mut Ui, filter: &mut String) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(18.0, 24.0), egui::Sense::hover());
        let center = rect.center() - vec2(2.0, 2.0);
        let stroke = Stroke::new(1.4, ui.visuals().weak_text_color());
        ui.painter().circle_stroke(center, 4.0, stroke);
        ui.painter()
            .line_segment([center + vec2(3.0, 3.0), center + vec2(6.0, 6.0)], stroke);
        ui.add_sized(
            vec2(ui.available_width(), 24.0),
            egui::TextEdit::singleline(filter)
                .id(egui::Id::new("filename-filter"))
                .vertical_align(egui::Align::Center)
                .hint_text("Filter files…"),
        );
    });
    ui.add_space(5.0);
}

pub(super) fn row_button(
    ui: &mut Ui,
    row: &TreeRow,
    file: Option<&FileChange>,
    selected: bool,
    expanded: bool,
    theme: bool,
    comments: usize,
) -> Response {
    let response = ui
        .push_id((row.file.is_some(), &row.key), |ui| {
            ui.add_sized(
                vec2(ui.available_width(), 24.0),
                egui::Button::new("").frame(false).selected(selected),
            )
        })
        .inner;
    let label = file.map(|file| file.path.display()).unwrap_or_else(|| {
        format!(
            "{} folder {}",
            if expanded { "Collapse" } else { "Expand" },
            row.label
        )
    });
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), selected, &label)
    });
    if ui.is_rect_visible(response.rect) {
        let rect = response.rect;
        let visuals = ui.style().interact_selectable(&response, selected);
        if selected || response.hovered() || response.has_focus() {
            ui.painter().rect_filled(rect, 3.0, visuals.weak_bg_fill);
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect.shrink(0.5),
                3.0,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Inside,
            );
        }
        let available = rect.width();
        let indent = (row.depth as f32 * 16.0).min((available - 100.0).max(0.0));
        let color = visuals.text_color();
        let icon_color = ui.visuals().weak_text_color();
        let arrow = pos2(rect.left() + indent + 10.0, rect.center().y);
        if file.is_none() {
            disclosure(ui, arrow, expanded, icon_color);
        }
        let icon = Rect::from_center_size(arrow + vec2(20.0, 0.0), vec2(14.0, 14.0));
        if !theme || !super::icons::paint(ui, icon, file.map(|file| file.path.0.as_slice())) {
            if file.is_none() {
                folder_icon(ui, icon, expanded, icon_color);
            } else {
                document_icon(ui, icon, icon_color);
            }
        }
        let text_left = icon.right() + 7.0;
        let badge = file.map(status_badge).unwrap_or("");
        let badge_width = if badge.is_empty() && comments == 0 {
            0.0
        } else {
            35.0
        };
        let label_rect = Rect::from_min_max(
            pos2(text_left, rect.top()),
            pos2(
                (rect.right() - badge_width - 5.0).max(text_left),
                rect.bottom(),
            ),
        );
        let font = egui::TextStyle::Body.resolve(ui.style());
        let mut job = egui::text::LayoutJob::simple(
            row.label.clone(),
            font.clone(),
            color,
            label_rect.width(),
        );
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        job.wrap.overflow_character = Some('…');
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        ui.painter()
            .with_clip_rect(label_rect.intersect(ui.clip_rect()))
            .galley(
                pos2(text_left, rect.center().y - galley.size().y / 2.0),
                galley,
                color,
            );
        // Pull request files have no status badge, so the count takes its place.
        if comments > 0 {
            let count = ui.painter().text(
                pos2(rect.right() - 6.0, rect.center().y),
                Align2::RIGHT_CENTER,
                comments,
                font.clone(),
                color,
            );
            let bubble = Rect::from_center_size(
                pos2(count.left() - 10.0, rect.center().y),
                Vec2::splat(11.0),
            );
            comment_icon(ui, bubble, icon_color);
        }
        if !badge.is_empty() {
            let status = &crate::theme::active(ui.ctx()).app_theme().status;
            let badge_color = file
                .map(|file| {
                    if file.conflict {
                        status.conflict
                    } else if file.untracked {
                        status.untracked
                    } else {
                        status.modified
                    }
                })
                .unwrap_or(color);
            ui.painter().text(
                pos2(rect.right() - 6.0, rect.center().y),
                Align2::RIGHT_CENTER,
                badge,
                font,
                badge_color,
            );
        }
    }
    response
}

pub(super) fn status_badge(file: &FileChange) -> &'static str {
    if file.conflict {
        "!"
    } else if file.untracked {
        "+"
    } else if file.staged && file.unstaged {
        "S+U"
    } else if file.staged {
        "S"
    } else if file.unstaged {
        "U"
    } else {
        ""
    }
}

pub(crate) fn disclosure(ui: &Ui, center: Pos2, expanded: bool, color: Color32) {
    let points = if expanded {
        [
            center + vec2(-3.5, -2.0),
            center + vec2(3.5, -2.0),
            center + vec2(0.0, 2.5),
        ]
    } else {
        [
            center + vec2(-2.0, -3.5),
            center + vec2(-2.0, 3.5),
            center + vec2(2.5, 0.0),
        ]
    };
    ui.painter().add(egui::Shape::convex_polygon(
        points.to_vec(),
        color,
        Stroke::NONE,
    ));
}

pub(crate) fn folder_icon(ui: &Ui, rect: Rect, open: bool, color: Color32) {
    let left = rect.left();
    let top = rect.top() + 3.0;
    let points = vec![
        pos2(left, top),
        pos2(left + 5.0, top),
        pos2(left + 7.0, top + 2.0),
        pos2(rect.right(), top + 2.0),
        pos2(rect.right(), rect.bottom() - 1.0),
        pos2(left, rect.bottom() - 1.0),
    ];
    ui.painter().add(egui::Shape::convex_polygon(
        points,
        color.gamma_multiply(0.55),
        Stroke::new(1.0, color),
    ));
    if open {
        ui.painter().line_segment(
            [pos2(left, top + 5.0), pos2(rect.right(), top + 5.0)],
            Stroke::new(1.0, color),
        );
    }
}

pub(crate) fn document_icon(ui: &Ui, rect: Rect, color: Color32) {
    let rect = rect.shrink2(Vec2::new(2.0, 0.0));
    let points = vec![
        rect.left_top(),
        pos2(rect.right() - 3.0, rect.top()),
        pos2(rect.right(), rect.top() + 3.0),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    ui.painter()
        .add(egui::Shape::line(points, Stroke::new(1.1, color)));
    ui.painter().line_segment(
        [
            pos2(rect.right() - 3.0, rect.top()),
            pos2(rect.right() - 3.0, rect.top() + 3.0),
        ],
        Stroke::new(1.1, color),
    );
    for y in [6.0, 9.0] {
        ui.painter().line_segment(
            [
                rect.left_top() + vec2(2.0, y),
                rect.right_top() + vec2(-2.0, y),
            ],
            Stroke::new(1.0, color),
        );
    }
}

/// Which pull request glyph to draw: the plain one, or the variant that tells the state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PullRequestGlyph {
    Open,
    Merged,
    Closed,
    Draft,
}

impl PullRequestGlyph {
    /// The glyph for a state word from `PullRequestInfo`; an unknown state reads as a draft.
    pub(crate) fn for_state(state: &str) -> Self {
        match state {
            "open" => Self::Open,
            "merged" => Self::Merged,
            "closed" => Self::Closed,
            _ => Self::Draft,
        }
    }
}

/// A speech bubble: an outlined box with a tail at the lower left.
pub(crate) fn comment_icon(ui: &Ui, rect: Rect, color: Color32) {
    let (left, right) = (rect.left() + 0.5, rect.right() - 0.5);
    let (top, bottom) = (rect.top() + 1.0, rect.bottom() - 3.0);
    ui.painter().add(egui::Shape::closed_line(
        vec![
            pos2(left + 1.0, top),
            pos2(right - 1.0, top),
            pos2(right, top + 1.0),
            pos2(right, bottom - 1.0),
            pos2(right - 1.0, bottom),
            pos2(left + 5.0, bottom),
            pos2(left + 2.5, bottom + 2.5),
            pos2(left + 2.5, bottom),
            pos2(left + 1.0, bottom),
            pos2(left, bottom - 1.0),
            pos2(left, top + 1.0),
        ],
        Stroke::new(1.1, color),
    ));
}

/// A pull request: two branch dots joined on the left, a third on the right whose line bends
/// toward them with an arrowhead. Drawn like the other tab icons, 11px square.
pub(crate) fn pull_request_icon(ui: &Ui, rect: Rect, color: Color32) {
    pull_request_state_icon(ui, rect, color, PullRequestGlyph::Open);
}

/// The pull request glyph of one state. Merged joins the right dot to the left line with a
/// curve, closed ends the right line in a cross, and draft dashes the right line.
pub(crate) fn pull_request_state_icon(
    ui: &Ui,
    rect: Rect,
    color: Color32,
    glyph: PullRequestGlyph,
) {
    const RADIUS: f32 = 1.6;
    let stroke = Stroke::new(1.1, color);
    let painter = ui.painter();
    let left = rect.left() + 2.4;
    let right = rect.right() - 2.4;
    let top = rect.top() + 2.4;
    let bottom = rect.bottom() - 2.4;
    for center in [pos2(left, top), pos2(left, bottom), pos2(right, bottom)] {
        painter.circle_stroke(center, RADIUS, stroke);
    }
    painter.line_segment(
        [pos2(left, top + RADIUS), pos2(left, bottom - RADIUS)],
        stroke,
    );
    let bend = top;
    match glyph {
        PullRequestGlyph::Merged => {
            let middle = rect.center().y;
            painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                [
                    pos2(right, bottom - RADIUS),
                    pos2(right, middle),
                    pos2(left + 2.6, middle),
                    pos2(left, middle),
                ],
                false,
                Color32::TRANSPARENT,
                stroke,
            ));
        }
        PullRequestGlyph::Closed => {
            let cross = pos2(right, top + 0.2);
            painter.line_segment(
                [pos2(right, bottom - RADIUS), pos2(right, cross.y + 1.6)],
                stroke,
            );
            for sign in [-1.0, 1.0] {
                painter.line_segment(
                    [
                        cross + vec2(-1.4, -1.4 * sign),
                        cross + vec2(1.4, 1.4 * sign),
                    ],
                    stroke,
                );
            }
        }
        PullRequestGlyph::Open | PullRequestGlyph::Draft => {
            let line = vec![
                pos2(right, bottom - RADIUS),
                pos2(right, bend),
                pos2(right - 3.0, bend),
            ];
            if glyph == PullRequestGlyph::Draft {
                painter.extend(egui::Shape::dashed_line(&line, stroke, 1.3, 1.3));
            } else {
                painter.add(egui::Shape::line(line, stroke));
            }
            painter.add(egui::Shape::line(
                vec![
                    pos2(right - 1.6, bend - 1.6),
                    pos2(right - 3.2, bend),
                    pos2(right - 1.6, bend + 1.6),
                ],
                stroke,
            ));
        }
    }
}
