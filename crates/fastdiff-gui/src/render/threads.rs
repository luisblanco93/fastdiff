//! Review threads drawn between diff rows.
//!
//! Every diff row has one height, and scrolling, hunk jumps and virtualization rely on it. A
//! thread card therefore takes a whole number of rows: it is measured once per width and font
//! size, and its `DisplayLine::Thread` parts are placeholders the one card is drawn over.
use super::{DisplayLine, PreparedDocument, Side, markdown};
use crate::{
    review_comments::{BodyPart, ReviewComment, ReviewThread},
    theme::{CodePalette, ReviewCardColors},
};
use egui::{
    Align, Color32, CornerRadius, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder,
    pos2, vec2,
};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use fastdiff_core::RowKind;
use std::{collections::HashMap, sync::Arc};

/// Where source text starts in a pane; a card's text starts there too.
const CODE_COLUMN: f32 = 64.0;
/// The card reaches into the gutter by this much, which holds the disclosure triangle.
const CARD_INSET: f32 = 24.0;
/// About 75 characters of body text.
const CARD_MAX_WIDTH: f32 = 640.0;
const CARD_RIGHT_GAP: f32 = 12.0;
const CARD_GAP: f32 = 5.0;
const CARD_PADDING: f32 = 10.0;
const HEADER_HEIGHT: f32 = 24.0;
const CARD_RADIUS: u8 = 3;
/// Space between the tinted header and the first comment.
const BODY_GAP: f32 = 3.0;
/// Space above a reply.
const REPLY_GAP: f32 = 10.0;
/// How far replies sit in from the first comment.
const REPLY_INDENT: i8 = 24;
/// The same on a card narrower than `NARROW_CARD`, where reply text also starts under the circle.
const NARROW_INDENT: i8 = 16;
const NARROW_CARD: f32 = 380.0;
/// The circle with a person's initial.
const AVATAR_SIZE: f32 = 16.0;
/// Added to the item spacing between the facts at the right end of a header.
const FACT_GAP: f32 = 6.0;

pub(crate) struct ThreadView {
    pub thread: Arc<ReviewThread>,
    /// The document row the thread sits under; `None` puts it in the group at the top.
    anchor: Option<usize>,
    open: bool,
    rows: usize,
    /// The card's own height; its rows are up to one row taller.
    height: f32,
}

#[derive(Default)]
pub(crate) struct Threads {
    /// Which load of the pull request's threads these are.
    pub version: usize,
    pub items: Vec<ThreadView>,
    group_open: bool,
    group_rows: usize,
    /// Width, font size, layout and system font the row counts were measured for.
    measured: Option<(f32, f32, bool, bool)>,
    cache: CommonMarkCache,
    /// The thread the keyboard or the header arrows went to last.
    pub current: Option<usize>,
    /// A thread to scroll to once the rows are measured.
    pub reveal: Option<usize>,
}

/// What drawing a card asks for.
enum Action {
    None,
    Toggle,
}

impl Threads {
    pub fn new(threads: &[Arc<ReviewThread>], document: &PreparedDocument) -> Self {
        let items = threads
            .iter()
            .map(|thread| ThreadView {
                anchor: anchor(thread, document),
                open: !thread.resolved,
                rows: 1,
                height: HEADER_HEIGHT,
                thread: Arc::clone(thread),
            })
            .collect();
        Self {
            items,
            group_rows: 1,
            ..Self::default()
        }
    }

    /// Newly loaded threads in place of these, keeping what was opened or closed by hand.
    pub fn replaced_by(
        &self,
        threads: &[Arc<ReviewThread>],
        document: &PreparedDocument,
        version: usize,
    ) -> Self {
        let mut new = Self::new(threads, document);
        new.version = version;
        new.group_open = self.group_open;
        for item in &mut new.items {
            let same = |old: &&ThreadView| {
                old.thread.url == item.thread.url && old.thread.resolved == item.thread.resolved
            };
            if let Some(old) = self.items.iter().find(same) {
                item.open = old.open;
            }
        }
        new
    }

    /// The same threads on a reloaded document, keeping what is open.
    pub fn moved_to(&self, document: &PreparedDocument) -> Self {
        let threads: Vec<_> = self.items.iter().map(|item| item.thread.clone()).collect();
        let mut moved = Self::new(&threads, document);
        for (new, old) in moved.items.iter_mut().zip(&self.items) {
            (new.open, new.rows, new.height) = (old.open, old.rows, old.height);
        }
        moved.version = self.version;
        moved.group_open = self.group_open;
        moved.group_rows = self.group_rows;
        moved.current = self.current;
        moved.reveal = self.reveal;
        moved
    }

    /// Commented rows do not count as context, so no fold hides them.
    pub fn unfolded_context(&self, document: &PreparedDocument) -> Vec<bool> {
        let mut context = document.context.clone();
        for anchor in self.items.iter().filter_map(|item| item.anchor) {
            context[anchor] = false;
        }
        context
    }

    /// `lines` with each thread under its line, and unplaced threads in a group at the top.
    pub fn insert_into(&self, lines: Vec<DisplayLine>) -> Vec<DisplayLine> {
        let part_lines = |index: usize| {
            (0..self.items[index].rows).map(move |part| DisplayLine::Thread { index, part })
        };
        let mut result = Vec::with_capacity(lines.len() + self.items.len() * 8);
        let mut under: HashMap<usize, Vec<usize>> = HashMap::new();
        for (index, item) in self.items.iter().enumerate() {
            if let Some(row) = item.anchor {
                under.entry(row).or_default().push(index);
            }
        }
        let mut lines = lines.into_iter().peekable();
        if let Some(label) = lines.next_if(|line| matches!(line, DisplayLine::Comparison(_))) {
            result.push(label);
        }
        if self.items.iter().any(|item| item.anchor.is_none()) {
            result.extend((0..self.group_rows).map(|part| DisplayLine::ThreadGroup { part }));
            if self.group_open {
                for (index, _) in self.unplaced() {
                    result.extend(part_lines(index));
                }
            }
        }
        for line in lines {
            let source = match &line {
                DisplayLine::Source { row, side } => Some((*row, *side)),
                _ => None,
            };
            result.push(line);
            let Some((row, side)) = source else { continue };
            for &index in under.get(&row).into_iter().flatten() {
                let old_side = self.items[index].thread.old_side;
                let same_side = match side {
                    Side::Both => true,
                    Side::Old => old_side,
                    Side::New => !old_side,
                };
                if same_side {
                    result.extend(part_lines(index));
                }
            }
        }
        result
    }

    fn unplaced(&self) -> impl Iterator<Item = (usize, &ThreadView)> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.anchor.is_none())
    }

    /// Opens the thread `id` and its group, and returns whether it is in this file.
    pub fn open_thread(&mut self, id: usize) -> bool {
        let Some(item) = self.items.iter_mut().find(|item| item.thread.id == id) else {
            return false;
        };
        item.open = true;
        if item.anchor.is_none() {
            self.group_open = true;
        }
        self.measured = None;
        true
    }

    pub fn is_measured(&self) -> bool {
        self.items.is_empty() || self.measured.is_some()
    }

    /// Where the card of `id` starts, minus a few rows so the code it is about stays visible.
    pub fn reveal_line(&self, lines: &[DisplayLine], id: usize) -> Option<usize> {
        const ROWS_ABOVE: usize = 5;
        let wanted = self.items.iter().position(|item| item.thread.id == id)?;
        let card = lines.iter().position(
            |line| matches!(line, DisplayLine::Thread { index, .. } if *index == wanted),
        )?;
        // Stop at another card, so the view does not start in the middle of it. A thread in the
        // group at the top shows the group's bar instead.
        let unplaced = self.items[wanted].anchor.is_none();
        let above = lines[..card]
            .iter()
            .rev()
            .take(ROWS_ABOVE)
            .take_while(|line| unplaced || !matches!(line, DisplayLine::Thread { .. }))
            .count();
        Some(card - above)
    }

    /// Lays every card out unseen when the width, font size or layout changed. Returns whether
    /// a row count changed, so the lines must be rebuilt.
    pub fn measure(
        &mut self,
        ui: &mut Ui,
        width: f32,
        row_height: f32,
        font: f32,
        unified: bool,
    ) -> bool {
        if self.items.is_empty() {
            return false;
        }
        // Windows loads the text font when it is first needed, one pass after the first card.
        let system_font = super::markdown_font::preview_font_family(ui.ctx()).is_some();
        let key = (width, font, unified, system_font);
        if self.measured == Some(key) {
            return false;
        }
        self.measured = Some(key);
        let before: Vec<usize> = self.items.iter().map(|item| item.rows).collect();
        let group_rows = rows_for(HEADER_HEIGHT, row_height);
        let group_changed = std::mem::replace(&mut self.group_rows, group_rows) != group_rows;
        for index in 0..self.items.len() {
            let card = self.card_rect(index, ui.max_rect(), unified);
            self.measure_card(ui, index, card, row_height, font);
        }
        let after = self.items.iter().map(|item| item.rows);
        group_changed || !before.into_iter().eq(after)
    }

    /// Lays one card out unseen, with the width of `card`.
    fn measure_card(&mut self, ui: &mut Ui, index: usize, card: Rect, row_height: f32, font: f32) {
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt(("measure-thread", index))
                .max_rect(card)
                .invisible(),
        );
        let item = &mut self.items[index];
        let (_, height) = contents(&mut child, item, &mut self.cache, card, font);
        item.rows = rows_for(height, row_height);
        item.height = height;
    }

    /// The card's rectangle inside the block of rows it covers.
    fn card_rect(&self, index: usize, block: Rect, unified: bool) -> Rect {
        let item = &self.items[index];
        let half = vec2(block.width() / 2.0, block.height());
        let pane = match item.anchor {
            Some(_) if !unified && item.thread.old_side => Rect::from_min_size(block.min, half),
            Some(_) if !unified => Rect::from_min_size(block.center_top(), half),
            _ => block,
        };
        card_in_pane(pane, item.height)
    }

    /// Draws the card that covers the rows of `index`, whose first row starts at `top`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        palette: &CodePalette,
        index: usize,
        top: egui::Pos2,
        width: f32,
        row_height: f32,
        font: f32,
        unified: bool,
    ) -> bool {
        let height = self.items[index].rows as f32 * row_height;
        let block = Rect::from_min_size(top, vec2(width, height));
        ui.painter().rect_filled(block, 0.0, palette.surface);
        let card = self.card_rect(index, block, unified);
        let current = self.current == Some(self.items[index].thread.id);
        let colors = card_colors(ui, self.items[index].thread.resolved);
        paint_card(ui, card, self.items[index].open, current, &colors);
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt(("thread", self.items[index].thread.id))
                .max_rect(card),
        );
        let (action, _) = contents(&mut child, &self.items[index], &mut self.cache, card, font);
        let Action::Toggle = action else { return false };
        self.items[index].open = !self.items[index].open;
        self.current = None;
        // Measured now, so the next pass already has the right rows.
        self.measure_card(ui, index, card, row_height, font);
        true
    }

    /// "2 outdated comments", closed until asked for: they are about code that is gone.
    pub fn draw_group(
        &mut self,
        ui: &mut Ui,
        palette: &CodePalette,
        top: egui::Pos2,
        width: f32,
        row_height: f32,
    ) -> bool {
        let height = self.group_rows as f32 * row_height;
        let block = Rect::from_min_size(top, vec2(width, height));
        ui.painter().rect_filled(block, 0.0, palette.surface);
        let card = card_in_pane(block, HEADER_HEIGHT);
        let (mut outdated, mut whole_file, mut elsewhere) = (0, 0, 0);
        for (_, item) in self.unplaced() {
            if item.thread.whole_file {
                whole_file += 1;
            } else if item.thread.outdated {
                outdated += 1;
            } else {
                elsewhere += 1;
            }
        }
        let label = [
            (outdated, "outdated thread", "outdated threads"),
            (whole_file, "comment on the file", "comments on the file"),
            (
                elsewhere,
                "thread on a line outside this diff",
                "threads on lines outside this diff",
            ),
        ]
        .into_iter()
        .filter(|(number, _, _)| *number > 0)
        .map(|(number, one, many)| count(number, one, many))
        .collect::<Vec<_>>()
        .join(", ");
        let colors = card_colors(ui, true);
        paint_card(ui, card, false, false, &colors);
        let mut child = ui.new_child(UiBuilder::new().id_salt("thread-group").max_rect(card));
        let header = header_rect(card);
        let response = header_button(&mut child, header, self.group_open, &label, &colors);
        let color = if outdated > 0 {
            colors.outdated
        } else {
            colors.fact
        };
        header_text(&mut child, header, |ui| {
            ui.add(
                egui::Label::new(RichText::new(&label).color(color))
                    .selectable(false)
                    .truncate(),
            );
        });
        if response.clicked() {
            self.group_open = !self.group_open;
        }
        response.clicked()
    }
}

/// The row a thread belongs under, or `None` when the current diff does not show its line.
fn anchor(thread: &ReviewThread, document: &PreparedDocument) -> Option<usize> {
    let line = thread.line.filter(|_| !thread.whole_file)?;
    document.rows.iter().position(|prepared| {
        let row = &document.document.comparisons[prepared.comparison].rows[prepared.index];
        let number = if thread.old_side {
            row.old_number
        } else {
            row.new_number
        };
        row.kind != RowKind::Header && number == Some(line)
    })
}

/// The diff rows a card of `height` covers, with its gaps.
fn rows_for(height: f32, row_height: f32) -> usize {
    ((height + 2.0 * CARD_GAP) / row_height).ceil() as usize
}

fn count(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// A card of `height`, centered in the rows it covers so the rounding shows on both sides.
fn card_in_pane(pane: Rect, height: f32) -> Rect {
    let left = CODE_COLUMN - CARD_INSET;
    let width = (pane.width() - left - CARD_RIGHT_GAP).clamp(1.0, CARD_MAX_WIDTH);
    let slack = ((pane.height() - height) / 2.0).max(CARD_GAP).floor();
    Rect::from_min_size(pane.min + vec2(left, slack), vec2(width, height))
}

fn header_rect(card: Rect) -> Rect {
    Rect::from_min_size(card.min, vec2(card.width(), HEADER_HEIGHT))
}

fn card_colors(ui: &Ui, resolved: bool) -> ReviewCardColors {
    let theme = crate::theme::active(ui.ctx()).app_theme();
    theme.review_card(resolved)
}

/// The header keeps the card's rounded corners, only the top ones while the card is open.
fn header_radius(open: bool) -> CornerRadius {
    let bottom = if open { 0 } else { CARD_RADIUS };
    CornerRadius {
        nw: CARD_RADIUS,
        ne: CARD_RADIUS,
        sw: bottom,
        se: bottom,
    }
}

fn paint_card(ui: &Ui, card: Rect, open: bool, current: bool, colors: &ReviewCardColors) {
    let border = if current {
        ui.visuals().selection.stroke.color
    } else {
        colors.border
    };
    let painter = ui.painter();
    painter.rect_filled(card, CARD_RADIUS, colors.fill);
    painter.rect_filled(header_rect(card), header_radius(open), colors.header);
    let stroke = Stroke::new(1.0, border);
    painter.rect_stroke(card, CARD_RADIUS, stroke, StrokeKind::Inside);
}

/// The whole header row opens and closes the card; the triangle sits in the gutter.
fn header_button(
    ui: &mut Ui,
    header: Rect,
    open: bool,
    name: &str,
    colors: &ReviewCardColors,
) -> egui::Response {
    let response = ui.interact(header, ui.id().with("header"), Sense::click());
    let verb = if open { "Collapse" } else { "Expand" };
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("{verb}: {name}"))
    });
    let radius = header_radius(open);
    if response.hovered() {
        ui.painter()
            .rect_filled(header.shrink(1.0), radius, colors.header_hovered);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            header.shrink(1.0),
            radius,
            ui.visuals().selection.stroke,
            StrokeKind::Inside,
        );
    }
    let center = pos2(header.left() + CARD_INSET / 2.0, header.center().y);
    crate::sidebar::disclosure(ui, center, open, colors.fact);
    response
}

/// Runs `add` in the header, from the code column to the card's right padding.
fn header_text(ui: &mut Ui, header: Rect, add: impl FnOnce(&mut Ui)) {
    let rect = Rect::from_min_max(
        pos2(header.left() + CARD_INSET, header.top()),
        pos2(header.right() - CARD_PADDING, header.bottom()),
    );
    let mut row = ui.new_child(
        UiBuilder::new()
            .id_salt("header-text")
            .max_rect(rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 6.0;
    let left = Layout::left_to_right(Align::Center);
    // Callers add what belongs at the right end first; the rest then runs left to right.
    row.scope_builder(UiBuilder::new().layout(left), add);
}

/// The header and, when open, the comments. Returns the height the card needs.
fn contents(
    ui: &mut Ui,
    item: &ThreadView,
    cache: &mut CommonMarkCache,
    card: Rect,
    font: f32,
) -> (Action, f32) {
    let thread = &item.thread;
    let Some(first) = thread.comments.first() else {
        return (Action::None, HEADER_HEIGHT);
    };
    let colors = card_colors(ui, thread.resolved);
    let visuals = ui.visuals_mut();
    visuals.widgets.noninteractive.fg_stroke.color = colors.fact;
    visuals.hyperlink_color = colors.accent;
    visuals.code_bg_color = colors.code;
    let header = header_rect(card);
    let name = format!("thread by {}", first.author);
    let response = header_button(ui, header, item.open, &name, &colors);
    let action = if response.clicked() {
        Action::Toggle
    } else {
        Action::None
    };
    thread_header(ui, header, item, &colors);
    if !item.open {
        return (action, HEADER_HEIGHT);
    }
    let body = Rect::from_min_max(
        pos2(card.left() + CARD_INSET, header.bottom()),
        pos2(card.right() - CARD_PADDING, f32::INFINITY),
    );
    let mut ui = ui.new_child(
        UiBuilder::new()
            .id_salt("body")
            .max_rect(body)
            .layout(Layout::top_down(Align::Min)),
    );
    let ui = &mut ui;
    ui.set_width(body.width());
    ui.spacing_mut().item_spacing.y = 3.0;
    ui.add_space(BODY_GAP);
    if thread.line.is_none() && !thread.whole_file {
        excerpt(ui, &thread.excerpt, font);
    }
    comment_body(ui, 0, first, cache, font);
    replies(ui, &thread.comments[1..], &colors, cache, font);
    if thread.omitted > 0 {
        ui.add_space(REPLY_GAP);
        let more = count(thread.omitted, "more reply", "more replies");
        ui.add(egui::Label::new(format!("{more} on GitHub")).selectable(false));
    }
    (action, ui.min_rect().bottom() - card.top() + CARD_PADDING)
}

/// The replies, one step in and joined to the first comment by a line. GitHub keeps every reply
/// as an answer to the first comment, so there is never a second step.
fn replies(
    ui: &mut Ui,
    replies: &[ReviewComment],
    colors: &ReviewCardColors,
    cache: &mut CommonMarkCache,
    font: f32,
) {
    if replies.is_empty() {
        return;
    }
    let narrow = ui.available_width() < NARROW_CARD;
    let (indent, text_indent) = if narrow {
        (NARROW_INDENT, 0)
    } else {
        (REPLY_INDENT, AVATAR_SIZE as i8 + 6)
    };
    let left = |left: i8| {
        egui::Frame::new().inner_margin(egui::Margin {
            left,
            ..egui::Margin::ZERO
        })
    };
    // Under the middle of the first comment's circle, or left of it where space is short.
    let x = ui.max_rect().left() + if narrow { 4.0 } else { AVATAR_SIZE / 2.0 };
    // On pixel centers, so the straight parts and the bend meet without a step.
    let crisp = |value: f32| value.floor() + 0.5;
    let x = crisp(x);
    let top = ui.min_rect().bottom() + 4.0;
    let mut joints = Vec::with_capacity(replies.len());
    for (index, reply) in replies.iter().enumerate() {
        ui.add_space(REPLY_GAP);
        left(indent).show(ui, |ui| {
            let line = ui.horizontal(|ui| byline(ui, reply, colors)).response.rect;
            joints.push(pos2(line.left(), crisp(line.center().y)));
            left(text_indent).show(ui, |ui| comment_body(ui, index + 1, reply, cache, font));
        });
    }
    let stroke = Stroke::new(1.0, colors.connector);
    let Some((last, others)) = joints.split_last() else {
        return;
    };
    let painter = ui.painter();
    for joint in others {
        painter.hline(x..=joint.x - 4.0, joint.y, stroke);
    }
    const BEND: f32 = 5.0;
    painter.vline(x, top..=last.y - BEND, stroke);
    painter.add(egui::epaint::QuadraticBezierShape::from_points_stroke(
        [
            pos2(x, last.y - BEND),
            pos2(x, last.y),
            pos2(x + BEND, last.y),
        ],
        false,
        Color32::TRANSPARENT,
        stroke,
    ));
    painter.hline(x + BEND..=last.x - 4.0, last.y, stroke);
}

/// Whether a line separates a table's header from its rows, as in `| --- | :-: |`.
fn has_table(markdown: &str) -> bool {
    markdown.lines().any(|line| {
        line.contains('|')
            && line.contains('-')
            && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
    })
}

fn comment_body(
    ui: &mut Ui,
    index: usize,
    comment: &ReviewComment,
    cache: &mut CommonMarkCache,
    font: f32,
) {
    let first_new = ui.ctx().output(|output| output.commands.len());
    ui.push_id(index, |ui| {
        let family = super::markdown_font::preview_font_family(ui.ctx());
        let spacing = ui.spacing().item_spacing;
        // The preview adds 2px over the source size; a card reads at the source size.
        markdown::apply_preview_style(ui.style_mut(), font - 2.0, family);
        ui.spacing_mut().item_spacing = vec2(spacing.x, 6.0);
        for (part, content) in comment.body.iter().enumerate() {
            match content {
                BodyPart::Markdown(text) => {
                    ui.push_id(part, |ui| {
                        if !has_table(text) {
                            CommonMarkViewer::new().show(ui, cache, text);
                            return;
                        }
                        // A table can be wider than the card; the text around it still wraps.
                        let width = ui.available_width();
                        egui::ScrollArea::horizontal()
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_max_width(width);
                                CommonMarkViewer::new().show(ui, cache, text);
                            });
                    });
                }
                BodyPart::Suggestion(lines) => suggestion(ui, lines, font),
            }
        }
        if comment.cut {
            ui.add(
                egui::Label::new("This comment is longer. Read the rest on GitHub.")
                    .selectable(false),
            );
        }
    });
    // A link in a comment never opens a local file.
    ui.ctx()
        .output_mut(|output| markdown::take_local_link(&mut output.commands, first_new));
}

/// Who wrote a comment: their initial in a circle, their name, and whether the pull request is
/// theirs.
fn person(ui: &mut Ui, comment: &ReviewComment, colors: &ReviewCardColors) {
    ui.spacing_mut().item_spacing.x = 6.0;
    let (circle, _) = ui.allocate_exact_size(vec2(AVATAR_SIZE, AVATAR_SIZE), Sense::hover());
    let initial = comment.author.chars().next().unwrap_or('?');
    ui.painter()
        .circle_filled(circle.center(), AVATAR_SIZE / 2.0, colors.avatar);
    ui.painter().text(
        circle.center(),
        egui::Align2::CENTER_CENTER,
        initial.to_uppercase(),
        egui::FontId::proportional(10.0),
        ui.visuals().strong_text_color(),
    );
    ui.add(egui::Label::new(RichText::new(&comment.author).strong()).selectable(false));
    if comment.by_pull_author {
        egui::Frame::new()
            .stroke(Stroke::new(1.0, colors.connector))
            .corner_radius(CARD_RADIUS)
            .inner_margin(egui::Margin::symmetric(4, 0))
            .show(ui, |ui| {
                let label = RichText::new("Author").size(10.5).color(colors.fact);
                ui.add(egui::Label::new(label).selectable(false))
                    .on_hover_text("Opened this pull request");
            });
    }
}

fn byline(ui: &mut Ui, comment: &ReviewComment, colors: &ReviewCardColors) {
    person(ui, comment, colors);
    ui.add(egui::Label::new(&comment.age).selectable(false));
}

fn thread_header(ui: &mut Ui, header: Rect, item: &ThreadView, colors: &ReviewCardColors) {
    let thread = &item.thread;
    let first = &thread.comments[0];
    header_text(ui, header, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let fact = |ui: &mut Ui, text: String| {
                ui.add(egui::Label::new(text).selectable(false));
                ui.add_space(FACT_GAP);
            };
            if item.open && markdown::is_openable_url(&thread.url) {
                ui.hyperlink_to("Open on GitHub", &thread.url);
                ui.add_space(FACT_GAP);
            }
            if !item.open && thread.comments.len() > 1 {
                let last = &thread.comments[thread.comments.len() - 1].author;
                let count = thread.comments.len() + thread.omitted;
                fact(
                    ui,
                    if header.width() < NARROW_CARD {
                        format!("{count} comments")
                    } else {
                        format!("{count} comments, last from {last}")
                    },
                );
            }
            match (thread.outdated, thread.original_line) {
                // Outdated threads are listed under that word, so only the line is news.
                (true, Some(line)) => fact(ui, format!("Was line {line}")),
                (false, _) if item.open => {
                    if let (Some(start), Some(end)) = (thread.start_line, thread.line) {
                        fact(ui, format!("Lines {start} to {end}"));
                    }
                }
                _ => {}
            }
            if thread.resolved {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.add(egui::Label::new("Resolved").selectable(false));
                let (slot, _) = ui.allocate_exact_size(vec2(9.0, 9.0), Sense::hover());
                check_icon(ui, slot, colors.fact);
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_space(FACT_GAP);
            } else {
                let (slot, _) = ui.allocate_exact_size(vec2(11.0, 11.0), Sense::hover());
                crate::sidebar::comment_icon(ui, slot, colors.accent);
                ui.add_space(FACT_GAP);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if item.open {
                    byline(ui, first, colors);
                    return;
                }
                person(ui, first, colors);
                ui.add(
                    egui::Label::new(&first.summary)
                        .selectable(false)
                        .truncate(),
                );
            });
        });
    });
}

/// The lines an outdated thread was written on, tinted like diff rows.
fn excerpt(ui: &mut Ui, lines: &[String], font: f32) {
    let palette = crate::theme::active(ui.ctx()).code_palette();
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for line in lines {
            let fill = match line.as_bytes().first() {
                Some(b'+') => palette.addition,
                Some(b'-') => palette.deletion,
                _ => palette.surface,
            };
            let size = vec2(ui.available_width(), font + 5.0);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            ui.painter().rect_filled(rect, 0.0, fill);
            ui.painter()
                .with_clip_rect(rect.intersect(ui.clip_rect()))
                .text(
                    rect.left_center() + vec2(4.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    line,
                    egui::FontId::monospace(font - 1.0),
                    palette.text,
                );
        }
    });
    ui.add_space(6.0);
}

/// A suggested change as the added lines it would become. Long lines wrap, so nothing is hidden.
fn suggestion(ui: &mut Ui, lines: &[String], font: f32) {
    let palette = crate::theme::active(ui.ctx()).code_palette();
    ui.horizontal(|ui| {
        let title = if lines.is_empty() {
            "Suggested change: remove these lines"
        } else {
            "Suggested change"
        };
        ui.add(egui::Label::new(title).selectable(false));
        if !lines.is_empty() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.link("Copy").clicked() {
                    ui.ctx().copy_text(lines.join("\n"));
                }
            });
        }
    });
    let code = |text: &str| {
        let font = egui::FontId::monospace(font - 1.0);
        RichText::new(text).font(font).color(palette.text)
    };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
        for line in lines {
            let margin = egui::Margin::symmetric(4, 1);
            let row = egui::Frame::new()
                .fill(palette.addition)
                .inner_margin(margin);
            row.show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.add(egui::Label::new(code("+")).selectable(false));
                    ui.add(egui::Label::new(code(line)).wrap());
                    ui.set_min_width(ui.available_width());
                });
            });
        }
    });
}

fn check_icon(ui: &Ui, rect: Rect, color: Color32) {
    ui.painter().add(egui::Shape::line(
        vec![
            pos2(rect.left() + 0.5, rect.center().y + 0.5),
            pos2(rect.left() + 3.2, rect.bottom() - 1.2),
            pos2(rect.right() - 0.5, rect.top() + 1.2),
        ],
        Stroke::new(1.3, color),
    ));
}

#[cfg(test)]
mod tests {
    use super::super::{
        DiffPresentation,
        tests::{prepare, row},
    };
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    fn thread(id: usize, line: Option<usize>, old_side: bool, resolved: bool) -> Arc<ReviewThread> {
        Arc::new(ReviewThread {
            id,
            path: "a.rs".into(),
            line,
            start_line: None,
            original_line: Some(3),
            old_side,
            whole_file: false,
            resolved,
            outdated: line.is_none(),
            excerpt: vec!["+gone".into()],
            url: format!("https://github.com/o/r/pull/1#{id}"),
            omitted: 0,
            comments: vec![crate::review_comments::ReviewComment {
                author: format!("author{id}"),
                by_pull_author: false,
                body: crate::review_comments::body_parts(&format!(
                    "body{id} {}\n```suggestion\nlet suggested = {id};\n```",
                    "word ".repeat(60)
                )),
                summary: format!("body{id}"),
                age: "today".into(),
                cut: false,
            }],
        })
    }

    #[test]
    fn a_table_wider_than_the_card_does_not_widen_the_card() {
        let cell = "wide".repeat(60);
        let table = format!("| a | b |\n| --- | :-: |\n| {cell} | {cell} |");
        assert!(has_table(&table) && !has_table("a - b | c\n---\n"));
        let comment = ReviewComment {
            author: "ana".into(),
            by_pull_author: false,
            body: crate::review_comments::body_parts(&table),
            summary: String::new(),
            age: String::new(),
            cut: true,
        };
        let mut cache = CommonMarkCache::default();
        let mut used = 0.0;
        let mut harness = Harness::builder()
            .with_size(egui::vec2(500.0, 400.0))
            .build_ui(|ui| {
                ui.set_max_width(300.0);
                comment_body(ui, 0, &comment, &mut cache, 13.0);
                used = ui.min_rect().width();
            });
        harness.run();
        assert!(
            harness
                .query_by_label("This comment is longer. Read the rest on GitHub.")
                .is_some()
        );
        drop(harness);
        assert!(used <= 300.5, "{used}");
    }

    #[test]
    fn cards_take_whole_rows_under_their_line_unfold_it_and_collapse() {
        let document = prepare((1..=40).map(|n| row(RowKind::Context, n)).collect());
        let mut presentation = DiffPresentation::new(document, false);
        presentation.set_threads(
            &[
                thread(0, Some(20), false, false),
                thread(1, Some(21), true, true),
                thread(2, None, false, false),
            ],
            1,
        );
        let mut harness = Harness::builder()
            .with_size(egui::vec2(900.0, 900.0))
            .build_ui_state(
                |ui, presentation: &mut DiffPresentation| {
                    presentation.show(ui, egui::Id::new("threads"), 13.0)
                },
                presentation,
            );
        harness.run();
        let rows = |harness: &Harness<'_, DiffPresentation>, wanted: usize| {
            let lines = harness.state().lines.iter();
            lines
                .filter(
                    |line| matches!(line, DisplayLine::Thread { index, .. } if *index == wanted),
                )
                .count()
        };
        // Open, collapsed, and inside the closed group.
        let open = rows(&harness, 0);
        assert!(open > 3, "{open} rows");
        assert_eq!((rows(&harness, 1), rows(&harness, 2)), (2, 0));
        // The line after the card starts exactly where its rows end.
        let above = harness
            .get_all_by_label("let new_20 = 2;")
            .next()
            .unwrap()
            .rect();
        let below = harness
            .get_all_by_label("let new_21 = 2;")
            .next()
            .unwrap()
            .rect();
        assert_eq!(
            (below.top() - above.top()).round(),
            (open + 1) as f32 * 18.0
        );

        assert!(harness.query_by_label("let suggested = 0;").is_some());

        harness.get_by_label("Collapse: thread by author0").click();
        harness.run();
        assert_eq!(rows(&harness, 0), 2);
        harness.get_by_label("Expand: 1 outdated thread").click();
        harness.run();
        assert!(rows(&harness, 2) > 3);
    }
}
