//! Preview/Source wiring for Markdown and SVG documents; the views themselves live in
//! `render::markdown` and `render::image`.

use super::{ReviewTab, shortcuts};
use crate::{
    markdown_links::{PathStyle, resolve},
    render::markdown::is_markdown_path,
    worker::svg::is_svg_path,
};
use fastdiff_cli::{OpenRequest, OpenTarget};
use fastdiff_core::GitPath;

/// Whether a file has a rendered preview beside its source.
pub(super) fn has_preview(path: &str) -> bool {
    is_markdown_path(path) || is_svg_path(path)
}

impl ReviewTab {
    fn path_style(&self) -> PathStyle {
        PathStyle::of_tab(self.request.wsl.is_some())
    }

    /// The request that opens `link`, a local link in the Markdown file shown by this tab, as a
    /// document tab. `None` when the link names no file or the tab shows no file.
    pub(super) fn link_request(&self, link: &str) -> Option<OpenRequest> {
        // The preview shows the pull request's version; the working tree is not what it links to.
        if self.is_pull_request() {
            return None;
        }
        let style = self.path_style();
        let root = self.has_repository.then_some(self.root.as_str());
        let document = if self.request.target == OpenTarget::Document {
            self.request.repository.clone()
        } else {
            // A repository tab shows a path relative to the repository root.
            let selected = self.selected.as_ref()?.display();
            format!("{}/{selected}", self.root.trim_end_matches(['/', '\\']))
        };
        let request = OpenRequest {
            target: OpenTarget::Document,
            repository: resolve(&document, root, link, style)?,
            file: None,
            view: self.request.view,
            wsl: self.request.wsl.clone(),
            theme: false,
            color_theme: None,
            pull_request: None,
        };
        request.validate().ok().map(|()| request)
    }

    /// The file shown by the tab: the opened document, or the selected file of a repository.
    pub(super) fn document_location(&self) -> Option<String> {
        if self.request.target == OpenTarget::Document {
            Some(self.request.repository.clone())
        } else {
            self.selected.as_ref().map(GitPath::display)
        }
    }

    fn shows_previewable_file(&self) -> bool {
        self.document_location()
            .is_some_and(|path| has_preview(&path))
    }

    /// Only the file itself has a rendered preview, not its diff.
    pub(super) fn markdown_eligible(&self) -> bool {
        self.document_mode && self.shows_previewable_file()
    }

    /// A Markdown or SVG file selected in the changes view, which can be opened rendered.
    pub(super) fn markdown_selectable(&self) -> bool {
        self.has_git_views() && !self.document_mode && self.shows_previewable_file()
    }

    /// Raw rows are what search and jumps operate on, so those entry points call this first.
    pub(super) fn show_markdown_source(&mut self) {
        self.json.set_pretty(false);
        if self.markdown_eligible() {
            self.markdown.set_source(true);
        }
    }

    /// Opens the working-tree file of the selected file rendered.
    pub(super) fn open_markdown_rendered(&mut self) {
        if self.markdown_selectable() && self.full_available {
            self.markdown.set_source(false);
            self.toggle_document(true);
        }
    }

    /// Opens the working-tree file itself; for a file with a preview, its raw text.
    pub(super) fn open_source(&mut self) {
        self.json.set_pretty(false);
        if self.shows_previewable_file() {
            self.markdown.set_source(true);
        }
        self.toggle_document(true);
    }

    pub(super) fn toggle_markdown(&mut self) {
        if self.is_pull_request() {
            if self.document_mode || self.pull_request_preview_offered() {
                self.press_pull_request_preview();
            }
        } else if self.markdown_selectable() {
            self.open_markdown_rendered();
        } else if self.markdown_eligible() {
            self.markdown.set_source(!self.markdown.is_source());
        }
    }

    /// **Preview** (Markdown and SVG only) and **Source** for the file of this tab. A tab opened for
    /// one file without a preview has only one way to show it, so it gets no buttons.
    pub(super) fn file_buttons(&mut self, ui: &mut egui::Ui) {
        if self.is_pull_request() {
            // The working tree does not hold the pull request's version, so there is no Source.
            if self.pull_request_preview_offered() {
                self.pull_request_preview_button(ui);
            }
            return;
        }
        let previewable = self.shows_previewable_file();
        let selected = self.has_git_views() && self.selected.is_some();
        if !previewable && !selected && !self.shows_json_file() {
            return;
        }
        let rendered = self.json_formatted()
            || (self.markdown_eligible()
                && !self.markdown.is_source()
                && !self.markdown.is_too_large());
        // A deleted file can only be shown as a diff.
        let enabled = self.document_mode || self.full_available;
        // The row is right to left, so Source is added first and appears last.
        let source = ui
            .add_enabled(
                enabled,
                egui::Button::selectable(self.document_mode && !rendered, "Source"),
            )
            .on_hover_text("Show the file without the diff");
        if source.clicked() {
            self.open_source();
        }
        if previewable {
            let preview = ui
                .add_enabled(enabled, egui::Button::selectable(rendered, "Preview"))
                .on_hover_text(Self::markdown_hover());
            if preview.clicked() {
                self.markdown.set_source(false);
                self.toggle_document(true);
            }
        }
        self.json_button(ui, enabled);
    }

    pub(super) fn markdown_hover() -> String {
        shortcuts::binding_label("Preview (Ctrl+Shift+V)")
    }
}
