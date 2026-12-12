//! What a pull request tab shows: its name in the tab strip, the toolbar button, the header above
//! the changes, and the status bar entry.
use super::ReviewTab;
use crate::render::markdown::is_markdown_path;
use crate::sidebar::{PullRequestGlyph, pull_request_icon, pull_request_state_icon};
use crate::theme::PullRequestStateColors;
use egui::{Align, Layout, Rect, RichText, Sense, Ui, Vec2, vec2};
use fastdiff_core::{FileChange, GitPath, PullRequestInfo, PullRequestSpec};

/// The glyph's size in the tab strip, toolbar button, header and status bar.
const GLYPH_SIZE: f32 = 11.0;
const ROW_HEIGHT: f32 = 24.0;
const BUTTON_PADDING: f32 = 6.0;
/// The state pill: 20px tall and fully rounded, its glyph and word 4px apart.
const PILL_HEIGHT: f32 = 20.0;
const PILL_PADDING: f32 = 8.0;
const PILL_GAP: f32 = 4.0;

impl ReviewTab {
    pub(super) fn is_pull_request(&self) -> bool {
        self.request.pull_request.is_some()
    }

    fn pull_request_number(&self) -> Option<u64> {
        self.request.pull_request.as_ref().map(|spec| spec.number)
    }

    /// The tab name: "#123", with the title once it is known. The glyph says it is a pull request.
    pub(super) fn pull_request_label(&self) -> Option<String> {
        let title = self
            .pull_request
            .as_ref()
            .and_then(|info| info.title.as_deref());
        Some(label(self.pull_request_number()?, title))
    }

    /// The tab's hover text: the full title, which the tab may truncate.
    pub(super) fn pull_request_hover(&self) -> Option<String> {
        let number = self.pull_request_number()?;
        Some(
            match self
                .pull_request
                .as_ref()
                .and_then(|info| info.title.as_deref())
            {
                Some(title) => format!("Pull request #{number}: {title}"),
                None => format!("Pull request #{number}"),
            },
        )
    }

    fn selected_change(&self) -> Option<&FileChange> {
        let selected = self.selected.as_ref()?;
        self.files.iter().find(|file| &file.path == selected)
    }

    /// A Markdown file of the pull request can be previewed rendered.
    pub(super) fn pull_request_preview_offered(&self) -> bool {
        self.is_pull_request()
            && self.selected_change().is_some_and(|file| {
                file.committed.is_some() && is_markdown_path(&file.path.display())
            })
    }

    /// The head commit and path of the selected Markdown file, unless the pull request deletes it.
    fn preview_target(&self) -> Option<(String, GitPath)> {
        let file = self
            .selected_change()
            .filter(|_| self.pull_request_preview_offered())?;
        let committed = file.committed.as_ref()?;
        (!committed.status.starts_with('D'))
            .then(|| (committed.head.clone(), committed.path.clone()))
    }

    /// Preview on loads the head version of the file rendered; off returns to the diff. Switching
    /// to another file turns it off, so the tree always opens a file's diff first.
    pub(super) fn toggle_pull_request_preview(&mut self) {
        if self.document_mode {
            let selected = self.selected.clone();
            let index = selected.and_then(|path| self.files.iter().position(|f| f.path == path));
            match index {
                Some(index) => self.select_file(index, false),
                None => {
                    self.document_mode = false;
                    self.markdown.clear();
                }
            }
        } else {
            self.show_pull_request_preview(false);
        }
    }

    /// Loads the selected file's head version. `keep` leaves what is on screen until it arrives.
    fn show_pull_request_preview(&mut self, keep: bool) -> bool {
        let Some((commit, path)) = self.preview_target() else {
            return false;
        };
        self.document_mode = true;
        if !keep {
            // A refresh keeps the source view the user chose.
            self.markdown.set_source(false);
        }
        self.generation += 1;
        self.loading = true;
        self.provisional = false;
        self.error = None;
        if !keep {
            self.presentation = None;
            self.clear_search_results();
        }
        if let Some(worker) = &self.worker {
            worker.committed_document(self.generation, commit, path);
        }
        true
    }

    /// A refreshed pull request may have a new head: read the preview again from it.
    pub(super) fn reload_pull_request_preview(&mut self) -> bool {
        self.show_pull_request_preview(true)
    }

    /// The path row's one Preview toggle.
    pub(super) fn pull_request_preview_button(&mut self, ui: &mut Ui) {
        let target = self.preview_target();
        let rendered =
            self.document_mode && !self.markdown.is_source() && !self.markdown.is_too_large();
        let hover = if target.is_some() {
            Self::markdown_hover()
        } else {
            "This pull request deletes the file".to_owned()
        };
        let response = ui
            .add_enabled(
                target.is_some(),
                egui::Button::selectable(rendered, "Preview"),
            )
            .on_hover_text(hover);
        if response.clicked() {
            self.press_pull_request_preview();
        }
    }

    /// What the Preview button and Ctrl+Shift+V do: bring the rendering back after a search
    /// switched to the source, otherwise turn the preview on or off.
    pub(super) fn press_pull_request_preview(&mut self) {
        if self.document_mode && self.markdown.is_source() {
            self.markdown.set_source(false);
        } else {
            self.toggle_pull_request_preview();
        }
    }

    /// The status bar text: the pull request's source branch, or its number until that is known.
    pub(super) fn pull_request_status_text(&self) -> Option<String> {
        let number = self.pull_request_number()?;
        let head = self
            .pull_request
            .as_ref()
            .and_then(|info| info.head.clone());
        Some(head.unwrap_or_else(|| format!("PR #{number}")))
    }
}

/// The toolbar's one selected button, where a local tab has its Git views.
pub(super) fn toolbar_button(tab: &ReviewTab, ui: &mut Ui) {
    let Some(number) = tab.pull_request_number() else {
        return;
    };
    let text = format!("PR #{number}");
    let font = egui::TextStyle::Button.resolve(ui.style());
    let color = ui.visuals().selection.stroke.color;
    let galley = ui.painter().layout_no_wrap(text.clone(), font, color);
    let size = vec2(
        BUTTON_PADDING * 2.0 + GLYPH_SIZE + 5.0 + galley.size().x,
        ui.spacing().interact_size.y.min(18.0),
    );
    // A label, not a button: it shows which pull request this is and does nothing.
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, 2.0, ui.visuals().selection.bg_fill);
    let glyph = Rect::from_center_size(
        egui::pos2(
            rect.left() + BUTTON_PADDING + GLYPH_SIZE / 2.0,
            rect.center().y,
        ),
        Vec2::splat(GLYPH_SIZE),
    );
    pull_request_icon(ui, glyph, color);
    ui.painter().galley(
        egui::pos2(glyph.right() + 5.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, true, &text)
    });
    response.on_hover_text(format!("Pull request #{number}"));
}

/// The status bar entry that stands where a local tab shows its branch.
pub(super) fn status_entry(ui: &mut Ui, text: &str) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(vec2(GLYPH_SIZE, 18.0), Sense::hover());
        pull_request_icon(
            ui,
            Rect::from_center_size(rect.center(), Vec2::splat(GLYPH_SIZE)),
            ui.visuals().text_color(),
        );
        // Like the branch name: truncated with the full text on hover, left aligned.
        let width = super::BRANCH_LABEL_MAX_WIDTH.min(ui.available_width() * 0.5);
        ui.allocate_ui_with_layout(
            vec2(width, 18.0),
            Layout::left_to_right(Align::Center).with_main_align(Align::Min),
            |ui| {
                super::highlight::highlightable_label(ui, "pull-request", text, RichText::new(text))
            },
        );
    });
}

/// Two rows above the path: the glyph, number, state and title, then who wants what merged where.
/// Returns which way to move when a review thread arrow was pressed.
pub(super) fn show_header(tab: &ReviewTab, ui: &mut Ui) -> Option<bool> {
    let (Some(number), Some(info)) = (tab.pull_request_number(), tab.pull_request.as_ref()) else {
        if let Some(number) = tab.pull_request_number() {
            header_title_row(ui, number, None, None, None);
            ui.separator();
        }
        return None;
    };
    let step = header_title_row(
        ui,
        number,
        info.title.as_deref(),
        info.state.as_deref(),
        Some(&tab.review),
    );
    let parts = sentence_parts(info);
    if !parts.is_empty() {
        let mut job = egui::text::LayoutJob::default();
        for part in &parts {
            let color = if part.branch {
                ui.visuals().text_color()
            } else {
                ui.visuals().weak_text_color()
            };
            job.append(
                &part.text,
                0.0,
                egui::TextFormat::simple(egui::TextStyle::Body.resolve(ui.style()), color),
            );
        }
        ui.add(egui::Label::new(job).truncate())
            .on_hover_text(sentence(info));
    }
    ui.separator();
    step
}

/// The glyph, `#n` and the state badge keep their size; the title takes the rest and truncates.
fn header_title_row(
    ui: &mut Ui,
    number: u64,
    title: Option<&str>,
    state: Option<&str>,
    review: Option<&super::review_comments::Review>,
) -> Option<bool> {
    let left = Layout::left_to_right(Align::Center).with_main_align(Align::Min);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), ROW_HEIGHT), left, |ui| {
        let (slot, _) = ui.allocate_exact_size(vec2(GLYPH_SIZE, ROW_HEIGHT), Sense::hover());
        pull_request_icon(
            ui,
            Rect::from_center_size(slot.center(), Vec2::splat(GLYPH_SIZE)),
            ui.visuals().weak_text_color(),
        );
        ui.label(RichText::new(format!("#{number}")).weak());
        if let Some(state) = state {
            state_badge(ui, state);
        }
        let title = title.unwrap_or("Pull request");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let step = review.and_then(|review| review.header_controls(ui));
            ui.with_layout(left, |ui| {
                ui.add(egui::Label::new(RichText::new(title).strong()).truncate())
                    .on_hover_text(title);
            });
            step
        })
        .inner
    })
    .inner
}

/// The state as a GitHub-style pill: a fully rounded fill in the state's color, the state's
/// glyph and its word, both white.
fn state_badge(ui: &mut Ui, state: &str) {
    let colors = crate::theme::active(ui.ctx())
        .app_theme()
        .pull_request_state();
    let fill = colors.for_state(state);
    let on_fill = PullRequestStateColors::ON_FILL;
    let mut word = state.to_owned();
    if let Some(first) = word.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let font = egui::TextStyle::Small.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(word.clone(), font, on_fill);
    let size = vec2(
        PILL_PADDING * 2.0 + GLYPH_SIZE + PILL_GAP + galley.size().x,
        PILL_HEIGHT,
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, PILL_HEIGHT / 2.0, fill);
    let glyph = Rect::from_center_size(
        egui::pos2(
            rect.left() + PILL_PADDING + GLYPH_SIZE / 2.0,
            rect.center().y,
        ),
        Vec2::splat(GLYPH_SIZE),
    );
    pull_request_state_icon(ui, glyph, on_fill, PullRequestGlyph::for_state(state));
    ui.painter().galley(
        egui::pos2(
            glyph.right() + PILL_GAP,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        on_fill,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, word.clone()));
}

/// Whether two requests are links to the same pull request, whatever folder each came from. A
/// repository name has no case on GitHub.
pub(super) fn same_linked_pull_request(
    existing: Option<&PullRequestSpec>,
    incoming: Option<&PullRequestSpec>,
) -> bool {
    match (existing, incoming) {
        (
            Some(PullRequestSpec {
                repository: Some(existing),
                number: existing_number,
            }),
            Some(PullRequestSpec {
                repository: Some(incoming),
                number: incoming_number,
            }),
        ) => existing_number == incoming_number && existing.eq_ignore_ascii_case(incoming),
        _ => false,
    }
}

/// Whether a tab that opened `existing` is already showing the pull request `incoming` asks
/// for. `--pr 5` and the link for the origin repository name the same pull request, which the
/// tab only knows once its first status has arrived.
pub(super) fn same_pull_request(
    existing: Option<&PullRequestSpec>,
    info: Option<&PullRequestInfo>,
    incoming: Option<&PullRequestSpec>,
) -> bool {
    let (existing, incoming) = match (existing, incoming) {
        (None, None) => return true,
        (Some(existing), Some(incoming)) => (existing, incoming),
        _ => return false,
    };
    if existing == incoming {
        return true;
    }
    let Some(info) = info.filter(|_| existing.number == incoming.number) else {
        return false;
    };
    match (&existing.repository, &incoming.repository) {
        (None, Some(link)) => info
            .repository
            .as_ref()
            .is_some_and(|slug| slug.eq_ignore_ascii_case(link)),
        (Some(_), None) => info.via_origin,
        _ => false,
    }
}

/// One piece of the header's second row: a branch name reads in the normal text color, the
/// connecting words and the author in the weak one.
pub(super) struct Part {
    pub(super) text: String,
    pub(super) branch: bool,
}

/// What the pull request does, in words: no arrows, which the UI font cannot draw.
pub(super) fn sentence_parts(info: &PullRequestInfo) -> Vec<Part> {
    let word = |text: &str| Part {
        text: text.to_owned(),
        branch: false,
    };
    let branch = |text: &str| Part {
        text: text.to_owned(),
        branch: true,
    };
    let Some(base) = &info.base else {
        return Vec::new();
    };
    if info.head.is_none() && info.state.is_none() {
        return vec![
            word("Compared with "),
            branch(base),
            word(" (default branch)"),
        ];
    }
    let verb = match info.state.as_deref() {
        Some("merged") => "merged",
        Some("closed") => "wanted to merge",
        _ => "wants to merge",
    };
    let mut parts = Vec::new();
    // Without an author the state badge already says the rest, so only the branches remain.
    if let Some(author) = &info.author {
        parts.push(word(&format!("{author} {verb} ")));
    }
    match &info.head {
        Some(head) => {
            parts.push(branch(head));
            parts.push(word(" into "));
        }
        None => parts.push(word(if info.author.is_some() {
            "into "
        } else {
            "Into "
        })),
    }
    parts.push(branch(base));
    parts
}

/// The sentence as plain text, for the hover.
pub(super) fn sentence(info: &PullRequestInfo) -> String {
    sentence_parts(info)
        .into_iter()
        .map(|part| part.text)
        .collect()
}

fn label(number: u64, title: Option<&str>) -> String {
    match title {
        Some(title) => format!("#{number} {title}"),
        None => format!("#{number}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_and_origin_link_name_the_same_pull_request() {
        let spec = |repository: Option<&str>, number| PullRequestSpec {
            repository: repository.map(Into::into),
            number,
        };
        let info = |repository: Option<&str>, via_origin| PullRequestInfo {
            number: 5,
            repository: repository.map(Into::into),
            via_origin,
            title: None,
            author: None,
            state: None,
            base: None,
            head: None,
        };
        let same = same_pull_request;
        assert!(same(None, None, None));
        assert!(!same(None, None, Some(&spec(None, 5))));
        // Opened with --pr 5; the link names origin's repository.
        let by_number = info(Some("Octo/Repo"), true);
        assert!(same(
            Some(&spec(None, 5)),
            Some(&by_number),
            Some(&spec(Some("octo/repo"), 5))
        ));
        assert!(!same(
            Some(&spec(None, 5)),
            Some(&by_number),
            Some(&spec(Some("octo/repo"), 6))
        ));
        assert!(!same(
            Some(&spec(None, 5)),
            Some(&by_number),
            Some(&spec(Some("other/repo"), 5))
        ));
        assert!(!same(
            Some(&spec(None, 5)),
            None,
            Some(&spec(Some("octo/repo"), 5))
        ));
        // Opened with a link; --pr 5 means origin.
        let by_link = info(Some("octo/repo"), true);
        assert!(same(
            Some(&spec(Some("octo/repo"), 5)),
            Some(&by_link),
            Some(&spec(None, 5))
        ));
        let by_upstream = info(Some("octo/repo"), false);
        assert!(!same(
            Some(&spec(Some("octo/repo"), 5)),
            Some(&by_upstream),
            Some(&spec(None, 5))
        ));
    }

    #[test]
    fn header_sentences_name_the_branches_without_arrows() {
        let info =
            |state: Option<&str>, author: Option<&str>, head: Option<&str>| PullRequestInfo {
                number: 5,
                repository: None,
                via_origin: true,
                title: Some("Fix it".into()),
                author: author.map(Into::into),
                state: state.map(Into::into),
                base: Some("main".into()),
                head: head.map(Into::into),
            };
        let cases = [
            (
                info(Some("open"), Some("octo"), Some("fix")),
                "octo wants to merge fix into main",
            ),
            (
                info(Some("draft"), Some("octo"), Some("fix")),
                "octo wants to merge fix into main",
            ),
            (info(Some("open"), None, Some("fix")), "fix into main"),
            (
                info(Some("open"), Some("octo"), None),
                "octo wants to merge into main",
            ),
            (
                info(Some("merged"), Some("octo"), Some("fix")),
                "octo merged fix into main",
            ),
            (info(Some("merged"), None, Some("fix")), "fix into main"),
            (
                info(Some("closed"), Some("octo"), Some("fix")),
                "octo wanted to merge fix into main",
            ),
            (info(Some("closed"), None, Some("fix")), "fix into main"),
            (
                info(None, None, None),
                "Compared with main (default branch)",
            ),
        ];
        for (info, expected) in cases {
            let line = sentence(&info);
            assert_eq!(line, expected);
            assert!(!line.contains(['\u{2190}', '\u{2192}']));
        }

        // The state pill: one glyph and one GitHub fill per state, by appearance.
        let hex = |color: egui::Color32| (color.r(), color.g(), color.b());
        let dark = crate::theme::ThemeId::Fastdiff.theme().pull_request_state();
        let light = crate::theme::ThemeId::GithubLight
            .theme()
            .pull_request_state();
        for (state, glyph, dark_fill, light_fill) in [
            (
                "open",
                PullRequestGlyph::Open,
                (0x23, 0x86, 0x36),
                (0x1F, 0x88, 0x3D),
            ),
            (
                "merged",
                PullRequestGlyph::Merged,
                (0x89, 0x57, 0xE5),
                (0x82, 0x50, 0xDF),
            ),
            (
                "closed",
                PullRequestGlyph::Closed,
                (0xDA, 0x36, 0x33),
                (0xCF, 0x22, 0x2E),
            ),
            (
                "draft",
                PullRequestGlyph::Draft,
                (0x6E, 0x76, 0x81),
                (0x59, 0x63, 0x6E),
            ),
        ] {
            assert_eq!(PullRequestGlyph::for_state(state), glyph);
            assert_eq!(hex(dark.for_state(state)), dark_fill, "{state}");
            assert_eq!(hex(light.for_state(state)), light_fill, "{state}");
        }

        // The popover accepts a link, "57" or "#57"; anything else is an inline error.
        let parse = |text: &str| {
            crate::app::open_pull_request::parse_input(text)
                .map(|spec| (spec.repository, spec.number))
        };
        assert_eq!(parse("57"), Ok((None, 57)));
        assert_eq!(parse(" #57 "), Ok((None, 57)));
        assert_eq!(
            parse("https://github.com/octo/repo/pull/9/commits"),
            Ok((Some("octo/repo".into()), 9))
        );
        for text in [
            "",
            "#",
            "0",
            "#0",
            "5x",
            "https://github.com/octo/repo",
            "pull 5",
        ] {
            assert!(parse(text).is_err(), "{text:?}");
        }
    }
}
