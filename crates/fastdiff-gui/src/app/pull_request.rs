//! What a pull request tab shows: its name in the tab strip, the toolbar button, the header above
//! the changes, and the status bar entry.
use super::ReviewTab;
use crate::sidebar::pull_request_icon;
use egui::{Align, Layout, Rect, RichText, Sense, Stroke, Ui, Vec2, vec2};
use fastdiff_core::{PullRequestInfo, PullRequestSpec};

/// The glyph's size in the tab strip, toolbar button, header and status bar.
const GLYPH_SIZE: f32 = 11.0;
const ROW_HEIGHT: f32 = 24.0;
const BUTTON_PADDING: f32 = 6.0;

impl ReviewTab {
    pub(super) fn is_pull_request(&self) -> bool {
        self.request.pull_request.is_some()
    }

    fn pull_request_number(&self) -> Option<u64> {
        self.request.pull_request.as_ref().map(|spec| spec.number)
    }

    /// The tab name: "PR #123", with the title once it is known.
    pub(super) fn pull_request_label(&self) -> Option<String> {
        let title = self
            .pull_request
            .as_ref()
            .and_then(|info| info.title.as_deref());
        Some(label(self.pull_request_number()?, title))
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

/// Two rows above the path: the glyph, number, title and state, then what the pull request does.
pub(super) fn show_header(tab: &ReviewTab, ui: &mut Ui) {
    let (Some(number), Some(info)) = (tab.pull_request_number(), tab.pull_request.as_ref()) else {
        if let Some(number) = tab.pull_request_number() {
            header_title_row(ui, number, None, None);
            ui.separator();
        }
        return;
    };
    header_title_row(ui, number, info.title.as_deref(), info.state.as_deref());
    let line = sentence(info);
    ui.add(egui::Label::new(RichText::new(&line).weak()).truncate())
        .on_hover_text(line);
    ui.separator();
}

fn header_title_row(ui: &mut Ui, number: u64, title: Option<&str>, state: Option<&str>) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), ROW_HEIGHT),
        Layout::right_to_left(Align::Center),
        |ui| {
            if let Some(state) = state {
                state_badge(ui, state);
            }
            let left = Layout::left_to_right(Align::Center).with_main_align(Align::Min);
            ui.with_layout(left, |ui| {
                let (slot, _) =
                    ui.allocate_exact_size(vec2(GLYPH_SIZE, ROW_HEIGHT), Sense::hover());
                pull_request_icon(
                    ui,
                    Rect::from_center_size(slot.center(), Vec2::splat(GLYPH_SIZE)),
                    ui.visuals().weak_text_color(),
                );
                ui.label(RichText::new(format!("#{number}")).weak());
                let title = title.unwrap_or("Pull request");
                ui.add(egui::Label::new(RichText::new(title).strong()).truncate())
                    .on_hover_text(title);
            });
        },
    );
}

/// The state word in its GitHub color: text and a 1px outline, never a fill.
fn state_badge(ui: &mut Ui, state: &str) {
    let colors = crate::theme::active(ui.ctx())
        .app_theme()
        .pull_request_state();
    let color = colors.for_state(state);
    let mut word = state.to_owned();
    if let Some(first) = word.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    egui::Frame::new()
        .stroke(Stroke::new(1.0, color))
        .corner_radius(2.0)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(word).small().color(color)).selectable(false));
        });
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

/// What the pull request does, in words: no arrows, which the UI font cannot draw.
pub(super) fn sentence(info: &PullRequestInfo) -> String {
    let Some(base) = &info.base else {
        return String::new();
    };
    if info.head.is_none() && info.state.is_none() {
        return format!("Compared with {base} (default branch)");
    }
    let into = match &info.head {
        Some(head) => format!("{head} into {base}"),
        None => format!("into {base}"),
    };
    let author = info.author.as_deref();
    match info.state.as_deref() {
        Some("merged") => match author {
            Some(author) => format!("{author} merged {into}"),
            None => format!("Merged {into}"),
        },
        Some("closed") => format!("Closed: {into}"),
        _ => match author {
            Some(author) => format!("{author} wants to merge {into}"),
            None => format!("Wants to merge {into}"),
        },
    }
}

fn label(number: u64, title: Option<&str>) -> String {
    match title {
        Some(title) => format!("PR #{number}: {title}"),
        None => format!("PR #{number}"),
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
            (
                info(Some("open"), None, Some("fix")),
                "Wants to merge fix into main",
            ),
            (
                info(Some("open"), Some("octo"), None),
                "octo wants to merge into main",
            ),
            (
                info(Some("merged"), Some("octo"), Some("fix")),
                "octo merged fix into main",
            ),
            (
                info(Some("merged"), None, Some("fix")),
                "Merged fix into main",
            ),
            (
                info(Some("closed"), Some("octo"), Some("fix")),
                "Closed: fix into main",
            ),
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
