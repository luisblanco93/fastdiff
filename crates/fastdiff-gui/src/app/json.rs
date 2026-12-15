//! Pretty/Source wiring for `.json` documents: the formatted text is built once per loaded
//! document and shown in place of the source, which the tab keeps.

use super::ReviewTab;
use crate::{render::DiffPresentation, worker::PreparedDocument};
use fastdiff_core::{CancelToken, json_pretty};
use std::sync::{Arc, Weak};

const NOT_JSON_NOTICE: &str = "Not strict JSON, or too large to format; showing the source.";
const FORMATTED_NOTICE: &str = "Formatted JSON · line numbers do not match the file";

pub(super) fn is_json_path(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
}

/// Whether a tab shows the formatted text of its JSON document, and that text.
#[derive(Default)]
pub(crate) struct JsonView {
    pretty: bool,
    // A `Weak` keeps the allocation reserved, so a later document cannot reuse the address.
    built_from: Option<Weak<PreparedDocument>>,
    /// `None` after `built_from` is set: the document is not strict JSON.
    shown: Option<DiffPresentation>,
}

impl JsonView {
    pub(crate) fn is_pretty(&self) -> bool {
        self.pretty
    }

    pub(crate) fn set_pretty(&mut self, pretty: bool) {
        self.pretty = pretty;
    }

    /// Back to Source with nothing cached, as for a file that was just selected.
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Builds the formatted text for `document` when it changed; drops it when it is not wanted.
    fn sync(&mut self, wanted: bool, document: Option<&Arc<PreparedDocument>>) {
        let Some(document) = document.filter(|document| wanted && document.is_document) else {
            self.built_from = None;
            self.shown = None;
            return;
        };
        let current = self.built_from.as_ref().and_then(Weak::upgrade);
        if current.is_some_and(|built| Arc::ptr_eq(&built, document)) {
            return;
        }
        self.built_from = Some(Arc::downgrade(document));
        let previous = self.shown.take();
        self.shown = formatted_presentation(document);
        if let (Some(shown), Some(previous)) = (&mut self.shown, &previous) {
            shown.preserve_state_from(previous);
        }
    }

    /// The presentation to draw: the formatted one, or `source` when none is shown.
    pub(crate) fn presentation<'a>(
        &'a mut self,
        source: &'a mut Option<DiffPresentation>,
    ) -> Option<&'a mut DiffPresentation> {
        match &mut self.shown {
            Some(shown) => Some(shown),
            None => source.as_mut(),
        }
    }

    fn show_notice(&self, ui: &mut egui::Ui) {
        if self.shown.is_some() {
            ui.small(FORMATTED_NOTICE);
        } else if self.built_from.is_some() {
            ui.colored_label(ui.visuals().warn_fg_color, NOT_JSON_NOTICE);
        }
    }
}

fn formatted_presentation(document: &PreparedDocument) -> Option<DiffPresentation> {
    let rows = &document.document.comparisons.first()?.rows;
    let mut text = String::new();
    for row in rows {
        text.push_str(&row.right);
        text.push('\n');
    }
    let formatted = json_pretty::pretty(&text)?;
    let prepared = PreparedDocument::from_text(String::new(), formatted, &CancelToken::default());
    Some(DiffPresentation::new(Arc::new(prepared), true))
}

impl ReviewTab {
    pub(super) fn shows_json_file(&self) -> bool {
        !self.is_pull_request()
            && self
                .document_location()
                .is_some_and(|path| is_json_path(&path))
    }

    /// Pretty is a choice for the file itself, not for its diff.
    pub(super) fn json_formatted(&self) -> bool {
        self.document_mode && self.shows_json_file() && self.json.is_pretty()
    }

    /// Brings the formatted text up to date with the loaded document, then shows its notice.
    pub(super) fn sync_json(&mut self, ui: &mut egui::Ui) {
        let wanted = self.json_formatted();
        let document = self.presentation.as_ref().map(|shown| &shown.document);
        self.json.sync(wanted, document);
        if wanted {
            self.json.show_notice(ui);
        }
    }

    /// **Pretty** beside **Source** for a `.json` file, in the same row as Preview.
    pub(super) fn json_button(&mut self, ui: &mut egui::Ui, enabled: bool) {
        if !self.shows_json_file() {
            return;
        }
        let pretty = ui
            .add_enabled(
                enabled,
                egui::Button::selectable(self.json_formatted(), "Pretty"),
            )
            .on_hover_text("Show the JSON re-indented (formatted view: line numbers differ)");
        if pretty.clicked() {
            self.json.set_pretty(true);
            self.clear_search_results();
            self.toggle_document(true);
        }
    }
}
