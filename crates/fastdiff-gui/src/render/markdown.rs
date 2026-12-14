//! Rendered Markdown preview for full-file documents.
//!
//! The text comes from rows the GUI already received, so no helper protocol change is needed and
//! nothing here reads files or the network. Local images are the ones the worker already loaded;
//! any other image is a placeholder, because no file or HTTP loader exists.

use super::markdown_blocks::{BlockKind, MarkdownBlock};
use super::markdown_front_matter::{self, Row, split_document};
use super::markdown_images::{
    PREVIEW_SCHEME, PreviewImages, PreviewLoader, has_local_tags, show_html,
};
use crate::worker::PreparedDocument;
use egui::layers::ShapeIdx;
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use std::sync::{Arc, Weak};

/// Largest document rendered as Markdown. This is an unmeasured bound: `CommonMarkViewer::show`
/// parses and lays out the whole document every frame, so bigger files fall back to source.
pub(crate) const MARKDOWN_RENDER_LIMIT_BYTES: usize = 512 * 1024;

pub(crate) const MARKDOWN_LIMIT_NOTICE: &str =
    "Markdown preview is limited to 512 KiB; showing source.";

/// Space kept between the window edge and the reading column.
pub(crate) const PREVIEW_SIDE_MARGIN: f32 = 24.0;
/// Widest the reading column grows; wider windows center it.
const PREVIEW_MAX_COLUMN_WIDTH: f32 = 1280.0;
/// Narrowest the column gets before it simply fills the remaining width.
const PREVIEW_MIN_COLUMN_WIDTH: f32 = 120.0;
/// Space above and below the rendered content.
const PREVIEW_VERTICAL_MARGIN: f32 = 14.0;
/// Space after the last column of a table, reached by scrolling to the right end. Whole pixels
/// below 128: `egui::Margin` stores them as `i8`.
const PREVIEW_TABLE_END_PADDING: f32 = 16.0;
/// Space under a table so the horizontal scroll bar does not cover the last row.
const PREVIEW_TABLE_BOTTOM_PADDING: f32 = 14.0;
/// Extra space between blocks over egui's default. A paragraph is a run of separate labels, so
/// very large values would space wrapped lines unevenly.
const PREVIEW_BLOCK_SPACING: f32 = 8.0;
/// Body text is this much larger than the source font size.
const PREVIEW_BODY_OFFSET: f32 = 2.0;
/// Monospace (inline code and code blocks) relative to the body size.
const PREVIEW_MONO_RATIO: f32 = 0.9;
/// Level 1 headings inside lists and quotes relative to the body size. egui_commonmark
/// interpolates H2 to H6 between the body and this size, so a larger ratio makes the lower
/// levels too big. Top-level headings use `PREVIEW_HEADING_SCALE` instead.
const PREVIEW_HEADING_RATIO: f32 = 1.7;
/// Top-level H1 to H6 relative to the body size, as in VS Code's Markdown preview.
const PREVIEW_HEADING_SCALE: [f32; 6] = [2.0, 1.5, 1.25, 1.0, 0.875, 0.85];
/// Heading levels drawn with a line under them, as in VS Code: H1 and H2.
const PREVIEW_UNDERLINED_LEVELS: u8 = 2;
/// A heading or list drawn as its own block loses the newline egui_commonmark puts between it and
/// the prose around it. This much space restores that gap; see `space_above`.
const PREVIEW_SPLIT_BLOCK_SPACE: f32 = 6.0;
/// Opacity of the line under H1 and H2: VS Code's `textSeparator.foreground` is white at 0x2e
/// (18%) on dark themes and black at 0x2e on light ones.
const PREVIEW_HEADING_RULE_ALPHA: u8 = 0x2e;
const PREVIEW_HEADING_RULE_WIDTH: f32 = 1.0;
/// Left indent of a top-level list relative to the body size. egui_commonmark draws top-level
/// bullets flush with the text; this puts item text about 2.5 em in, as in VS Code.
const PREVIEW_LIST_INDENT_EM: f32 = 1.25;

/// URL schemes a rendered link may hand to the system; everything else is dropped.
const OPENABLE_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

pub(crate) fn is_markdown_path(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown")
        })
}

pub(crate) fn is_openable_url(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, rest)| {
        !rest.is_empty()
            && OPENABLE_SCHEMES
                .iter()
                .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
    })
}

pub(crate) fn fits_render_limit(bytes: usize) -> bool {
    bytes <= MARKDOWN_RENDER_LIMIT_BYTES
}

/// Returns `(space left of the column, column width)` for a viewport of `available` pixels.
fn column_layout(available: f32) -> (f32, f32) {
    let available = available.max(0.0);
    let width = (available - 2.0 * PREVIEW_SIDE_MARGIN)
        .clamp(PREVIEW_MIN_COLUMN_WIDTH, PREVIEW_MAX_COLUMN_WIDTH)
        .min(available);
    (((available - width) / 2.0).max(0.0), width)
}

/// Returns `(body, monospace, heading)` text sizes derived from the source font size.
fn preview_sizes(font_size: f32) -> (f32, f32, f32) {
    let body = font_size + PREVIEW_BODY_OFFSET;
    (
        body,
        body * PREVIEW_MONO_RATIO,
        body * PREVIEW_HEADING_RATIO,
    )
}

/// Scales the preview text styles in `style`. Body and Heading switch to `family` when given
/// (H2 to H6 use Body); Monospace keeps its family so code stays monospaced. Plain text takes the
/// color of an open control: the Default theme's own text color suits labels but is too dim to
/// read pages of, and in the other themes the two are the same.
pub(super) fn apply_preview_style(
    style: &mut egui::Style,
    font_size: f32,
    family: Option<egui::FontFamily>,
) {
    let (body, mono, heading) = preview_sizes(font_size);
    for (text_style, size) in [
        (egui::TextStyle::Body, body),
        (egui::TextStyle::Monospace, mono),
        (egui::TextStyle::Heading, heading),
    ] {
        if let Some(font) = style.text_styles.get_mut(&text_style) {
            font.size = size;
            if let Some(family) = family
                .as_ref()
                .filter(|_| text_style != egui::TextStyle::Monospace)
            {
                font.family = family.clone();
            }
        }
    }
    style.spacing.item_spacing.y += PREVIEW_BLOCK_SPACING;
    let widgets = &mut style.visuals.widgets;
    widgets.noninteractive.fg_stroke.color = widgets.open.text_color();
}

/// Whether a link destination names a local file rather than a URL: it has no scheme. A single
/// letter before `:` is a Windows drive, not a scheme; `//host` is a URL without its scheme.
pub(crate) fn is_local_link(url: &str) -> bool {
    if url.is_empty() || url.starts_with("//") || url.starts_with("\\\\") {
        return false;
    }
    let scheme = url.split_once(':').map(|(scheme, _)| scheme);
    !scheme.is_some_and(|scheme| {
        scheme.len() > 1
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

/// Drops `OpenUrl` commands at or after `first_new` whose URL is not openable, so the system
/// never opens them, and returns the first dropped one that names a local file.
pub(super) fn take_local_link(
    commands: &mut Vec<egui::OutputCommand>,
    first_new: usize,
) -> Option<String> {
    let mut local = None;
    let mut index = 0;
    commands.retain(|command| {
        let new = index >= first_new;
        index += 1;
        let egui::OutputCommand::OpenUrl(open) = command else {
            return true;
        };
        if !new || is_openable_url(&open.url) {
            return true;
        }
        if local.is_none() && is_local_link(&open.url) {
            local = Some(open.url.clone());
        }
        false
    });
    local
}

/// Draws Markdown with the local images that are loaded. HTML stays plain text, as the viewer
/// draws it, except in a block with local images, which `show_html` takes over.
fn show_block(ui: &mut egui::Ui, cache: &mut CommonMarkCache, text: &str) {
    let viewer = CommonMarkViewer::new().default_implicit_uri_scheme(PREVIEW_SCHEME);
    if has_local_tags(text) {
        viewer
            .render_html_fn(Some(&show_html))
            .show(ui, cache, text);
    } else {
        viewer.show(ui, cache, text);
    }
}

/// The text of a full-file document.
pub(crate) fn document_text(document: &PreparedDocument) -> String {
    document_rows(document)
        .iter()
        .map(|row| row.right.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn document_rows(document: &PreparedDocument) -> &[fastdiff_core::DiffRow] {
    let comparison = document.document.comparisons.first();
    comparison.map_or(&[], |comparison| comparison.rows.as_slice())
}

/// The text of a full-file document, or `None` above the size the preview renders.
pub(crate) fn render_text(document: &PreparedDocument) -> Option<String> {
    let rows = document_rows(document);
    let bytes = rows.iter().map(|row| row.right.len() + 1).sum::<usize>();
    fits_render_limit(bytes).then(|| document_text(document))
}

/// Draws one table in its own horizontal scroll area, so a table wider than the column scrolls
/// instead of running past the window edge.
fn show_table(
    ui: &mut egui::Ui,
    cache: &mut CommonMarkCache,
    text: &str,
) -> egui::scroll_area::ScrollAreaOutput<()> {
    egui::ScrollArea::horizontal()
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Frame::NONE
                .inner_margin(egui::Margin {
                    right: PREVIEW_TABLE_END_PADDING as i8,
                    bottom: PREVIEW_TABLE_BOTTOM_PADDING as i8,
                    ..egui::Margin::ZERO
                })
                .show(ui, |ui| {
                    show_block(ui, cache, text);
                });
        })
}

/// Size of a top-level heading of `level` (1 to 6) for a `body` text size.
fn heading_size(level: u8, body: f32) -> f32 {
    let index = usize::from(level.clamp(1, 6) - 1);
    body * PREVIEW_HEADING_SCALE[index]
}

/// Extra space above `current`. Drawn as one document, egui_commonmark leaves a newline between a
/// list or heading and the text around it; drawn as separate blocks they lose it. A heading always
/// starts with its own newline, and a heading with a line under it already has space below.
fn space_above(previous: Option<BlockKind>, current: BlockKind) -> f32 {
    let restores = match (previous, current) {
        (None, _) | (_, BlockKind::Heading(_)) => false,
        (Some(BlockKind::List), _) => true,
        (Some(BlockKind::Heading(level)), _) => level > PREVIEW_UNDERLINED_LEVELS,
        (Some(BlockKind::Prose | BlockKind::Table), kind) => kind == BlockKind::List,
    };
    if restores {
        PREVIEW_SPLIT_BLOCK_SPACE
    } else {
        0.0
    }
}

/// How far below the middle of a body line the middle of a lowercase `x` sits, in points.
/// egui_commonmark centres a bullet on the line box; fonts with a tall ascent, such as Segoe UI,
/// put that above the lowercase letters, so the bullet looks raised.
fn bullet_drop(ui: &egui::Ui) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap("x".to_owned(), font, egui::Color32::WHITE);
    let Some((placed, glyph)) = galley
        .rows
        .first()
        .and_then(|placed| placed.glyphs.first().map(|glyph| (placed, glyph)))
    else {
        return 0.0;
    };
    let x_middle = placed.pos.y + glyph.pos.y + glyph.uv_rect.offset.y + glyph.uv_rect.size.y / 2.0;
    x_middle - ui.text_style_height(&egui::TextStyle::Body) / 2.0
}

/// Moves the bullets egui_commonmark painted on `layer` from `first` on down by `drop`. Its
/// filled and hollow bullets are the only circles with a radius of a sixth of the body line.
fn lower_bullets(ui: &egui::Ui, layer: egui::LayerId, first: ShapeIdx, drop: f32) {
    let radius = ui.text_style_height(&egui::TextStyle::Body) / 6.0;
    ui.ctx().graphics_mut(|graphics| {
        let list = graphics.entry(layer);
        for index in first.0..list.next_idx().0 {
            list.mutate_shape(ShapeIdx(index), |clipped| {
                if let egui::Shape::Circle(circle) = &mut clipped.shape
                    && (circle.radius - radius).abs() <= radius * 0.02
                {
                    circle.center.y += drop;
                }
            });
        }
    });
}

/// Draws one top-level list indented from the column's left edge, with its markers level with
/// the item text.
fn show_list(ui: &mut egui::Ui, cache: &mut CommonMarkCache, text: &str, body: f32) {
    // `egui::Margin` stores whole pixels as `i8`.
    let indent = (body * PREVIEW_LIST_INDENT_EM)
        .round()
        .clamp(0.0, f32::from(i8::MAX)) as i8;
    // Measured before painting: fonts must not be used inside `graphics_mut`.
    let drop = bullet_drop(ui);
    let layer = ui.layer_id();
    let first = ui
        .ctx()
        .graphics_mut(|graphics| graphics.entry(layer).next_idx());
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: indent,
            ..egui::Margin::ZERO
        })
        .show(ui, |ui| {
            // egui_commonmark sizes a marker to one body line, but a wrapping row is at least
            // `interact_size.y` tall and the item text sits lower in a taller row. A body line
            // taller than that minimum (Segoe UI at preview size) left numbers and bullets raised.
            let line = ui.text_style_height(&egui::TextStyle::Body);
            let spacing = ui.spacing_mut();
            spacing.interact_size.y = spacing.interact_size.y.max(line);
            show_block(ui, cache, text);
        });
    lower_bullets(ui, layer, first, drop);
}

fn heading_rule_color(visuals: &egui::Visuals) -> egui::Color32 {
    let base = if visuals.dark_mode { 255 } else { 0 };
    egui::Color32::from_rgba_unmultiplied(base, base, base, PREVIEW_HEADING_RULE_ALPHA)
}

/// Draws one top-level heading at its level's size. The block's text is a level 1 heading, which
/// egui_commonmark draws at the Heading text size, so that size is set for this block only.
/// H1 and H2 get a line under them.
fn show_heading(ui: &mut egui::Ui, cache: &mut CommonMarkCache, text: &str, level: u8, body: f32) {
    ui.scope(|ui| {
        if let Some(font) = ui
            .style_mut()
            .text_styles
            .get_mut(&egui::TextStyle::Heading)
        {
            font.size = heading_size(level, body);
        }
        show_block(ui, cache, text);
    });
    if level <= PREVIEW_UNDERLINED_LEVELS {
        let stroke =
            egui::Stroke::new(PREVIEW_HEADING_RULE_WIDTH, heading_rule_color(ui.visuals()));
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), stroke.width),
            egui::Sense::hover(),
        );
        ui.painter().hline(rect.x_range(), rect.center().y, stroke);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarkdownDisplay {
    Rendered,
    Source,
    /// The file is an SVG, shown as the picture it draws.
    Picture,
    /// Rendered was requested but the document exceeds the size limit.
    TooLarge,
}

/// Per-tab preview state. The text exists only while the rendered view is wanted.
#[derive(Default)]
pub(crate) struct MarkdownView {
    cache: CommonMarkCache,
    source: bool,
    // A `Weak` keeps the allocation reserved, so a later document cannot reuse the address.
    built_from: Option<Weak<PreparedDocument>>,
    front_matter: Vec<Row>,
    blocks: Vec<MarkdownBlock>,
    images: Option<Arc<PreviewImages>>,
    too_large: bool,
}

impl MarkdownView {
    pub(crate) fn is_source(&self) -> bool {
        self.source
    }

    #[cfg(test)]
    pub(crate) fn has_text(&self) -> bool {
        !self.blocks.is_empty() || self.built_from.is_some()
    }

    pub(crate) fn is_too_large(&self) -> bool {
        self.too_large
    }

    pub(crate) fn set_source(&mut self, source: bool) {
        self.source = source;
        if source {
            self.clear();
        }
    }

    /// Drops the rendered text without changing the chosen mode.
    pub(crate) fn clear(&mut self) {
        self.front_matter = Vec::new();
        self.blocks = Vec::new();
        self.images = None;
        self.built_from = None;
        self.too_large = false;
    }

    /// Decides what to show and rebuilds the text when the document changed.
    pub(crate) fn resolve(&mut self, document: &Arc<PreparedDocument>) -> MarkdownDisplay {
        if self.source || !document.is_document {
            return MarkdownDisplay::Source;
        }
        if document.is_svg {
            return MarkdownDisplay::Picture;
        }
        let current = self
            .built_from
            .as_ref()
            .is_some_and(|built| std::ptr::eq(built.as_ptr(), Arc::as_ptr(document)));
        if !current {
            let text = render_text(document);
            self.too_large = text.is_none();
            (self.front_matter, self.blocks) =
                text.map_or_else(Default::default, |text| split_document(&text));
            self.built_from = Some(Arc::downgrade(document));
        }
        // An edited document keeps the pictures of the previous one until its own arrive.
        if let Some(images) = document.preview_images.get() {
            self.images = Some(Arc::clone(images));
        }
        if self.too_large {
            MarkdownDisplay::TooLarge
        } else {
            MarkdownDisplay::Rendered
        }
    }

    /// Draws the preview. `id` must stay stable across reloads so the scroll position survives.
    /// `font_size` is the source font size; the preview text scales with it. Returns the
    /// destination of a clicked link to a local file, for the caller to open.
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        id: impl std::hash::Hash,
        font_size: f32,
    ) -> Option<String> {
        let first_new = ui.ctx().output(|output| output.commands.len());
        let family = super::markdown_font::preview_font_family(ui.ctx());
        let (body, _, _) = preview_sizes(font_size);
        let (cache, rows, blocks) = (&mut self.cache, &self.front_matter, &self.blocks);
        let context = ui.ctx().clone();
        let area = egui::ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink([false, false]);
        PreviewLoader::with(&context, self.images.clone(), || {
            let mut output = area.show(ui, |ui| {
                // Margin cannot center a column in a wide window, so place the column explicitly.
                let (left, width) = column_layout(ui.available_width());
                let origin = ui.available_rect_before_wrap().min + egui::vec2(left, 0.0);
                let column = egui::Rect::from_min_size(origin, egui::vec2(width, f32::INFINITY));
                ui.scope_builder(egui::UiBuilder::new().max_rect(column), |ui| {
                    apply_preview_style(ui.style_mut(), font_size, family);
                    ui.add_space(PREVIEW_VERTICAL_MARGIN);
                    markdown_front_matter::show_table(ui, rows);
                    let mut previous = None;
                    for (index, block) in blocks.iter().enumerate() {
                        // Added here, not at the end of the previous block: space inside a block
                        // would come on top of the item spacing that follows it.
                        ui.add_space(space_above(previous, block.kind));
                        previous = Some(block.kind);
                        ui.push_id(index, |ui| match block.kind {
                            BlockKind::Prose => {
                                show_block(ui, cache, &block.text);
                            }
                            BlockKind::Table => {
                                show_table(ui, cache, &block.text);
                            }
                            BlockKind::Heading(level) => {
                                show_heading(ui, cache, &block.text, level, body);
                            }
                            BlockKind::List => {
                                show_list(ui, cache, &block.text, body);
                            }
                        });
                    }
                    ui.add_space(PREVIEW_VERTICAL_MARGIN);
                });
            });
            super::autoscroll::apply(ui, &mut output);
        });
        ui.ctx()
            .output_mut(|output| take_local_link(&mut output.commands, first_new))
    }
}

#[cfg(test)]
mod tests {
    use super::super::markdown_blocks::split_blocks;
    use super::*;
    use fastdiff_core::CancelToken;

    fn document(text: &str) -> Arc<PreparedDocument> {
        Arc::new(PreparedDocument::from_text(
            "doc.md".into(),
            text.into(),
            &CancelToken::default(),
        ))
    }

    fn prose(text: &str) -> Vec<MarkdownBlock> {
        vec![MarkdownBlock {
            kind: BlockKind::Prose,
            text: text.into(),
        }]
    }

    fn wide_table(columns: usize) -> String {
        let header = (0..columns).map(|n| format!("Col{n}")).collect::<Vec<_>>();
        let row = (0..columns).map(|n| format!("v{n}")).collect::<Vec<_>>();
        format!(
            "| {} |\n|{}\n| {} |\n",
            header.join(" | "),
            "---|".repeat(columns),
            row.join(" | ")
        )
    }

    #[test]
    fn a_wide_table_scrolls_inside_the_column_and_leaves_end_padding() {
        let table = wide_table(50);
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(600.0, 300.0))
            .build_ui_state(
                |ui, output: &mut Option<egui::scroll_area::ScrollAreaOutput<()>>| {
                    let mut cache = CommonMarkCache::default();
                    *output = Some(show_table(ui, &mut cache, &table));
                },
                None,
            );
        harness.run();
        let output = harness.state().as_ref().expect("table drawn");
        assert!(
            output.content_size.x > output.inner_rect.width(),
            "content {:?} must be wider than the viewport {:?}",
            output.content_size,
            output.inner_rect
        );
        assert!(output.inner_rect.width() <= 600.0);
        // The scrollable content ends with the end padding, so the last column is not flush to it.
        use egui_kittest::kittest::Queryable;
        let last = harness.get_by_label("Col49").rect();
        let content_right = output.inner_rect.left() + output.content_size.x;
        assert!(
            last.right() + PREVIEW_TABLE_END_PADDING <= content_right + 0.5,
            "last column ends at {}, content at {content_right}",
            last.right()
        );
    }

    #[test]
    fn a_narrow_table_does_not_need_to_scroll() {
        let table = wide_table(2);
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(600.0, 300.0))
            .build_ui_state(
                |ui, output: &mut Option<egui::scroll_area::ScrollAreaOutput<()>>| {
                    let mut cache = CommonMarkCache::default();
                    *output = Some(show_table(ui, &mut cache, &table));
                },
                None,
            );
        harness.run();
        let output = harness.state().as_ref().expect("table drawn");
        assert!(output.content_size.x <= output.inner_rect.width());
    }

    #[test]
    fn a_document_with_a_table_and_link_definition_draws_all_blocks() {
        let text = format!(
            "# Title\n\n{}\nafter [x]\n\n[x]: https://a.io\n",
            wide_table(3)
        );
        let view = MarkdownView {
            blocks: split_blocks(&text),
            ..MarkdownView::default()
        };
        let mut harness = egui_kittest::Harness::new_ui_state(
            |ui, view: &mut MarkdownView| {
                view.show(ui, "id", 13.0);
            },
            view,
        );
        harness.run();
        use egui_kittest::kittest::Queryable;
        harness.get_by_label("Title");
        harness.get_by_label("Col2");
        harness.get_by_label("x");
    }

    #[test]
    fn markdown_paths_match_case_insensitively_by_final_extension() {
        for path in [
            "a.md",
            "/x/README.MD",
            "notes.markdown",
            "C:\\d\\a.Markdown",
        ] {
            assert!(is_markdown_path(path), "{path}");
        }
        for path in ["a.txt", "README", "readme.md.txt", ".md", "dir.md/file", ""] {
            assert!(!is_markdown_path(path), "{path}");
        }
    }

    #[test]
    fn markdown_links_open_only_http_https_and_mailto() {
        for url in [
            "http://a.io",
            "HTTPS://a.io/x",
            "mailto:a@b.c",
            "MailTo:a@b.c",
        ] {
            assert!(is_openable_url(url), "{url}");
        }
        for url in [
            "file:///etc/passwd",
            "other.md",
            "./other.md#top",
            "javascript:alert(1)",
            "data:text/html,x",
            " http://a.io",
            "http:",
            "",
        ] {
            assert!(!is_openable_url(url), "{url}");
        }
    }

    #[test]
    fn local_links_are_those_without_a_url_scheme() {
        for url in [
            "docs/usage.md",
            "./a b.md#part",
            "../up.md",
            "/abs/x.md",
            "C:/x.md",
            "C:\\x.md",
            "file.md?x=1",
        ] {
            assert!(is_local_link(url), "{url}");
        }
        for url in [
            "",
            "https://a.io",
            "file:///x.md",
            "javascript:x",
            "data:text/html,x",
            "//host/x.md",
            "\\\\host\\x.md",
        ] {
            assert!(!is_local_link(url), "{url}");
        }
    }

    #[test]
    fn markdown_filter_drops_only_new_unsafe_open_url_commands() {
        let open = |url: &str| egui::OutputCommand::OpenUrl(egui::OpenUrl::same_tab(url));
        let mut commands = vec![
            open("file:///old"),
            egui::OutputCommand::CopyText("kept".into()),
            open("other.md"),
            open("https://a.io"),
            open("javascript:x"),
            open("second.md"),
        ];
        // The first new local link is handed back; it and every other unsafe one are dropped.
        assert_eq!(
            take_local_link(&mut commands, 2),
            Some("other.md".to_owned())
        );
        assert_eq!(
            commands,
            vec![
                open("file:///old"),
                egui::OutputCommand::CopyText("kept".into()),
                open("https://a.io"),
            ]
        );
    }

    #[test]
    fn markdown_size_limit_is_inclusive() {
        assert!(fits_render_limit(MARKDOWN_RENDER_LIMIT_BYTES));
        assert!(!fits_render_limit(MARKDOWN_RENDER_LIMIT_BYTES + 1));
    }

    #[test]
    fn markdown_text_is_rebuilt_only_for_a_new_document_and_dropped_in_source() {
        let mut view = MarkdownView::default();
        let first = document("a\n\nb");
        assert_eq!(view.resolve(&first), MarkdownDisplay::Rendered);
        assert_eq!(view.blocks, prose("a\n\nb"));
        view.blocks[0].text.push('!');
        assert_eq!(view.resolve(&first), MarkdownDisplay::Rendered);
        assert!(
            view.blocks[0].text.ends_with('!'),
            "same document keeps its text"
        );
        let second = document("changed");
        assert_eq!(view.resolve(&second), MarkdownDisplay::Rendered);
        assert_eq!(view.blocks, prose("changed"));
        view.set_source(true);
        assert!(view.blocks.is_empty() && view.built_from.is_none());
        assert_eq!(view.resolve(&second), MarkdownDisplay::Source);
        view.set_source(false);
        assert_eq!(view.resolve(&second), MarkdownDisplay::Rendered);
        assert_eq!(view.blocks, prose("changed"));
    }

    #[test]
    fn markdown_over_the_limit_falls_back_without_building_text() {
        let mut view = MarkdownView::default();
        let large = document(&"x".repeat(MARKDOWN_RENDER_LIMIT_BYTES + 1));
        assert_eq!(view.resolve(&large), MarkdownDisplay::TooLarge);
        assert!(view.is_too_large() && view.blocks.is_empty());
        let small = document("fits");
        assert_eq!(view.resolve(&small), MarkdownDisplay::Rendered);
        assert!(!view.is_too_large());
    }

    #[test]
    fn preview_column_fills_narrow_windows_minus_the_margins() {
        let (left, width) = column_layout(500.0);
        assert_eq!(
            (left, width),
            (PREVIEW_SIDE_MARGIN, 500.0 - 2.0 * PREVIEW_SIDE_MARGIN)
        );
    }

    #[test]
    fn preview_column_stops_growing_at_the_cap_and_centers() {
        let at_cap = PREVIEW_MAX_COLUMN_WIDTH + 2.0 * PREVIEW_SIDE_MARGIN;
        assert_eq!(
            column_layout(at_cap),
            (PREVIEW_SIDE_MARGIN, PREVIEW_MAX_COLUMN_WIDTH)
        );
        let (left, width) = column_layout(1400.0);
        assert_eq!(width, PREVIEW_MAX_COLUMN_WIDTH);
        assert!(left > PREVIEW_SIDE_MARGIN);
        assert_eq!(left * 2.0 + width, 1400.0);
    }

    #[test]
    fn preview_column_survives_tiny_and_invalid_widths() {
        for available in [100.0, 10.0, 0.0, -50.0, f32::NAN] {
            let (left, width) = column_layout(available);
            assert!(left >= 0.0 && width >= 0.0, "{available}");
            assert!(left + width <= available.max(0.0), "{available}");
        }
        let (left, width) = column_layout(PREVIEW_MIN_COLUMN_WIDTH);
        assert_eq!((left, width), (0.0, PREVIEW_MIN_COLUMN_WIDTH));
    }

    #[test]
    fn space_is_restored_around_lists_and_under_headings_without_a_line() {
        use BlockKind::{Heading, List, Prose, Table};
        let space = PREVIEW_SPLIT_BLOCK_SPACE;
        for (previous, current, expected) in [
            (None, List, 0.0),
            (Some(Prose), List, space),
            (Some(Table), List, space),
            (Some(List), Prose, space),
            (Some(Heading(3)), Prose, space),
            (Some(Heading(3)), List, space),
            // A heading starts with its own newline; H1 and H2 end with their line.
            (Some(List), Heading(2), 0.0),
            (Some(Prose), Heading(1), 0.0),
            (Some(Heading(2)), List, 0.0),
            (Some(Heading(1)), Prose, 0.0),
            (Some(Prose), Table, 0.0),
        ] {
            assert_eq!(
                space_above(previous, current),
                expected,
                "{previous:?} then {current:?}"
            );
        }
    }

    #[test]
    fn heading_sizes_shrink_from_h1_to_h6() {
        let body = 15.0;
        assert_eq!(heading_size(1, body), 2.0 * body);
        assert_eq!(heading_size(4, body), body);
        let sizes = (1..=6)
            .map(|level| heading_size(level, body))
            .collect::<Vec<_>>();
        assert!(sizes.windows(2).all(|pair| pair[0] > pair[1]), "{sizes:?}");
        // Out-of-range levels clamp instead of panicking.
        assert_eq!(heading_size(0, body), heading_size(1, body));
        assert_eq!(heading_size(9, body), heading_size(6, body));
    }

    #[test]
    fn preview_sizes_derive_from_and_scale_with_the_font_size() {
        let (body, mono, heading) = preview_sizes(13.0);
        assert_eq!(body, 13.0 + PREVIEW_BODY_OFFSET);
        assert!(mono < body && body < heading);
        let (zoomed_body, zoomed_mono, zoomed_heading) = preview_sizes(20.0);
        assert!(zoomed_body > body && zoomed_mono > mono && zoomed_heading > heading);
    }

    #[test]
    fn preview_style_changes_only_text_sizes_block_spacing_and_text_color() {
        let mut style = egui::Style::default();
        let family = style.text_styles[&egui::TextStyle::Body].family.clone();
        let small = style.text_styles[&egui::TextStyle::Small].clone();
        let spacing = style.spacing.item_spacing;
        let text_color = style.visuals.text_color();
        apply_preview_style(&mut style, 13.0, None);
        assert_ne!(style.visuals.text_color(), text_color);
        assert_eq!(
            style.visuals.text_color(),
            style.visuals.widgets.open.text_color()
        );
        let (body, mono, heading) = preview_sizes(13.0);
        assert_eq!(style.text_styles[&egui::TextStyle::Body].size, body);
        assert_eq!(style.text_styles[&egui::TextStyle::Body].family, family);
        assert_eq!(style.text_styles[&egui::TextStyle::Monospace].size, mono);
        assert_eq!(style.text_styles[&egui::TextStyle::Heading].size, heading);
        assert_eq!(style.text_styles[&egui::TextStyle::Small], small);
        assert_eq!(style.spacing.item_spacing.x, spacing.x);
        assert_eq!(
            style.spacing.item_spacing.y,
            spacing.y + PREVIEW_BLOCK_SPACING
        );
    }

    #[test]
    fn preview_style_switches_body_and_heading_but_not_monospace_to_the_family() {
        let mut style = egui::Style::default();
        let mono = style.text_styles[&egui::TextStyle::Monospace]
            .family
            .clone();
        let small = style.text_styles[&egui::TextStyle::Small].clone();
        let family = egui::FontFamily::Name("fastdiff-preview".into());
        apply_preview_style(&mut style, 13.0, Some(family.clone()));
        assert_eq!(style.text_styles[&egui::TextStyle::Body].family, family);
        assert_eq!(style.text_styles[&egui::TextStyle::Heading].family, family);
        assert_eq!(style.text_styles[&egui::TextStyle::Monospace].family, mono);
        assert_eq!(style.text_styles[&egui::TextStyle::Small], small);
    }

    #[test]
    fn preview_draws_headings_while_the_preview_font_is_not_ready() {
        // Marks the font as installed in a pass that has not finished yet, the state right after
        // the first Windows preview frame. On other systems the bundled fonts are used directly.
        let view = MarkdownView {
            blocks: split_blocks("# Title\n\nbody `code`"),
            ..MarkdownView::default()
        };
        let mut harness = egui_kittest::Harness::new_ui_state(
            |ui, view: &mut MarkdownView| {
                super::super::markdown_font::mark_install_pending(ui.ctx());
                view.show(ui, "id", 13.0);
            },
            view,
        );
        harness.run();
        use egui_kittest::kittest::Queryable;
        harness.get_by_label("Title");
    }
}
