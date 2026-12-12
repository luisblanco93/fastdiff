//! Opening a pull request from inside the app: the + button's popover and pasted links.
use super::{Fastdiff, ReviewTab, tabs::tab_name};
use egui::{Event, Key, RichText};
use fastdiff_cli::{OpenRequest, OpenTarget};
use fastdiff_core::{PullRequestSpec, View};

const FIELD_ID: &str = "open-pull-request-field";
const POPOVER_WIDTH: f32 = 300.0;
const INVALID_INPUT: &str =
    "Not a pull request. Paste https://github.com/<owner>/<repo>/pull/<number> or a number.";
const NUMBER_NEEDS_REPOSITORY: &str =
    "This tab has no repository. Paste the pull request link instead.";

/// The + button's popover and the request waiting to be opened once the frame's panels are done.
#[derive(Default)]
pub(super) struct Entry {
    popover: Option<Popover>,
    pending: Option<OpenRequest>,
}

struct Popover {
    text: String,
    error: Option<String>,
    /// The field takes focus on the first frame.
    focus: bool,
}

/// Whether `id` is a text field: typing there must not trigger shortcuts or open a pasted link.
fn is_text_field(id: egui::Id) -> bool {
    [FIELD_ID, "filename-filter", "diff-search"]
        .iter()
        .any(|name| id == egui::Id::new(*name))
}

/// Whether a text field has keyboard focus.
pub(super) fn text_field_focused(context: &egui::Context) -> bool {
    context.memory(|memory| memory.focused().is_some_and(is_text_field))
}

impl Entry {
    pub(super) fn is_open(&self) -> bool {
        self.popover.is_some()
    }

    pub(super) fn toggle(&mut self) {
        self.popover = match self.popover {
            Some(_) => None,
            None => Some(Popover {
                text: String::new(),
                error: None,
                focus: true,
            }),
        };
    }

    pub(super) fn take_pending(&mut self) -> Option<OpenRequest> {
        self.pending.take()
    }
}

/// A link or a pull request number as typed in the popover: `https://github.com/o/r/pull/5`,
/// `57`, or `#57`. A number means the pull request of remote `origin`, or of the tab's own
/// repository when the tab was opened by a link (see [`request_for`]).
pub(super) fn parse_input(text: &str) -> Result<PullRequestSpec, String> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return match digits.parse::<u64>() {
            Ok(number) if number > 0 => Ok(PullRequestSpec {
                repository: None,
                number,
            }),
            _ => Err(INVALID_INPUT.into()),
        };
    }
    PullRequestSpec::from_link(text).map_err(|_| INVALID_INPUT.into())
}

/// Pasted text that is a GitHub pull request link. A bare number is not: pasting one is
/// ordinary text.
fn pasted_link(text: &str) -> Option<PullRequestSpec> {
    let text = text.trim();
    text.starts_with("https://")
        .then(|| PullRequestSpec::from_link(text).ok())
        .flatten()
}

/// The repository a bare number means in `tab`: the one a link opened the tab with, which may
/// have no clone at all. Otherwise a number keeps meaning remote `origin`.
fn number_repository(tab: &ReviewTab) -> Option<&str> {
    tab.request
        .pull_request
        .as_ref()
        .and_then(|spec| spec.repository.as_deref())
}

/// The request that opens `spec` from the tab's folder. A link works anywhere, also outside a
/// Git repository (a repository without a matching remote gets a private copy); a bare number
/// needs the tab's repository, so it gives `None` in a tab without one. The request keeps the
/// tab's WSL target; theme options are left to the window. A repository tab keeps the path it
/// was opened with, so reopening finds the same tab; a document tab uses the root of the
/// repository its file belongs to, or its folder outside Git.
fn request_for(tab: &ReviewTab, mut spec: PullRequestSpec) -> Option<OpenRequest> {
    if spec.repository.is_none() {
        spec.repository = number_repository(tab).map(str::to_owned);
        if spec.repository.is_none() && !tab.has_repository {
            return None;
        }
    }
    let mut request = tab.request.clone();
    if request.target == OpenTarget::Document {
        request.repository = tab.root.clone();
    }
    request.target = OpenTarget::Repository;
    request.file = None;
    request.view = View::All;
    request.theme = false;
    request.color_theme = None;
    request.pull_request = Some(spec);
    Some(request)
}

impl Fastdiff {
    /// Shows the popover under the + button at `anchor`.
    pub(super) fn show_open_popover(&mut self, context: &egui::Context, anchor: egui::Rect) {
        let Some(popover) = &mut self.open_pull_request.popover else {
            return;
        };
        let repository = self.tabs.get(self.selected_tab).and_then(|tab| {
            number_repository(tab)
                .map(str::to_owned)
                .or_else(|| tab.has_repository.then(|| tab_name(&tab.root).to_owned()))
        });
        let mut submitted = false;
        let area = egui::Area::new(egui::Id::new("open-pull-request"))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor.left_bottom() + egui::vec2(0.0, 4.0))
            .show(context, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    submitted = popover_contents(ui, popover, repository.as_deref());
                });
            });
        let outside = context.input(|input| {
            input.pointer.any_pressed()
                && input.pointer.interact_pos().is_some_and(|position| {
                    !area.response.rect.contains(position) && !anchor.contains(position)
                })
        });
        if outside || context.input(|input| input.key_pressed(Key::Escape)) {
            self.open_pull_request.popover = None;
            return;
        }
        if submitted {
            self.submit_open_popover();
        }
    }

    fn submit_open_popover(&mut self) {
        let Some(popover) = &mut self.open_pull_request.popover else {
            return;
        };
        match parse_input(&popover.text) {
            Err(message) => {
                popover.error = Some(message);
                // Enter ends editing in a single-line field; keep the cursor there.
                popover.focus = true;
            }
            Ok(spec) => {
                let request = self
                    .tabs
                    .get(self.selected_tab)
                    .and_then(|tab| request_for(tab, spec));
                if request.is_some() {
                    self.open_pull_request.pending = request;
                    self.open_pull_request.popover = None;
                } else {
                    popover.error = Some(NUMBER_NEEDS_REPOSITORY.into());
                    popover.focus = true;
                }
            }
        }
    }

    /// Pasting a pull request link outside a text field opens it.
    pub(super) fn open_pasted_pull_request(&mut self, context: &egui::Context) {
        let focused = context.memory(|memory| memory.focused());
        let shift = context.input(|input| input.modifiers.shift);
        let tab = self.tabs.get(self.selected_tab);
        let request =
            context.input_mut(|input| take_pasted_request(focused, shift, &mut input.events, tab));
        if request.is_some() {
            self.open_pull_request.pending = request;
        }
    }
}

/// The popover's rows; returns whether Enter was pressed in the field.
fn popover_contents(ui: &mut egui::Ui, popover: &mut Popover, repository: Option<&str>) -> bool {
    ui.set_width(POPOVER_WIDTH);
    ui.label(RichText::new("Open a pull request").strong());
    let field = ui.add(
        egui::TextEdit::singleline(&mut popover.text)
            .id(egui::Id::new(FIELD_ID))
            .hint_text("Paste a pull request link or number")
            .desired_width(f32::INFINITY),
    );
    if std::mem::take(&mut popover.focus) {
        field.request_focus();
    }
    if field.changed() {
        popover.error = None;
    }
    let submitted = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
    if let Some(error) = &popover.error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    let hint = match repository {
        Some(name) => format!("A number means a pull request of {name} \u{b7} Enter"),
        None => "Enter to open".into(),
    };
    ui.label(RichText::new(hint).small().weak());
    submitted
}

/// Takes the first pasted pull request link out of `events` and returns the request that opens
/// it. Nothing is taken while a text field has focus (the text belongs to it) or while Shift is
/// held (Ctrl+Shift+V is the Markdown toggle).
fn take_pasted_request(
    focused: Option<egui::Id>,
    shift: bool,
    events: &mut Vec<Event>,
    tab: Option<&ReviewTab>,
) -> Option<OpenRequest> {
    if shift || focused.is_some_and(is_text_field) {
        return None;
    }
    let (index, spec) = events
        .iter()
        .enumerate()
        .find_map(|(index, event)| match event {
            Event::Paste(text) => pasted_link(text).map(|spec| (index, spec)),
            _ => None,
        })?;
    let request = request_for(tab?, spec)?;
    events.remove(index);
    Some(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_pull_request_links_open_and_other_text_does_not() {
        let pr = |text: &str| pasted_link(text).map(|spec| (spec.repository, spec.number));
        assert_eq!(
            pr(" https://github.com/octo/repo/pull/5/files\n"),
            Some((Some("octo/repo".into()), 5))
        );
        for text in [
            "57",
            "#57",
            "hello world",
            "https://github.com/octo/repo",
            "https://example.com/octo/repo/pull/5",
            "see https://github.com/octo/repo/pull/5",
            "",
        ] {
            assert_eq!(pr(text), None, "{text:?}");
        }

        // The request keeps the tab's path and WSL target; a document uses its repository root.
        let spec = || PullRequestSpec {
            repository: None,
            number: 5,
        };
        let mut tab = crate::app::tests::fixture();
        tab.request.repository = "/repo/sub".into();
        tab.root = "/repo".into();
        tab.request.wsl = Some(fastdiff_cli::WslTarget {
            distribution: "Ubuntu".into(),
            user: "luis".into(),
            helper: "/usr/bin/fastdiff".into(),
        });
        let request = request_for(&tab, spec()).unwrap();
        assert_eq!(request.repository, "/repo/sub");
        assert_eq!(request.wsl, tab.request.wsl);
        assert_eq!(request.pull_request, Some(spec()));
        assert!(request.file.is_none() && request.view == View::All);
        tab.request.target = OpenTarget::Document;
        tab.request.repository = "/repo/sub/main.rs".into();
        let request = request_for(&tab, spec()).unwrap();
        assert_eq!(request.repository, "/repo");
        assert_eq!(request.target, OpenTarget::Repository);
        // Outside Git a link still opens, from the tab's folder; a bare number cannot.
        tab.has_repository = false;
        assert!(request_for(&tab, spec()).is_none());
        let link = PullRequestSpec {
            repository: Some("octo/repo".into()),
            number: 6,
        };
        let request = request_for(&tab, link.clone()).unwrap();
        assert_eq!(request.repository, "/repo");
        assert_eq!(request.pull_request, Some(link));
        // In a tab opened by a link, a bare number means that tab's repository.
        tab.request.pull_request = Some(PullRequestSpec {
            repository: Some("octo/repo".into()),
            number: 5,
        });
        let request = request_for(&tab, spec()).unwrap();
        assert_eq!(
            request.pull_request.unwrap().repository.as_deref(),
            Some("octo/repo")
        );
        tab.request.pull_request = None;

        // A pasted link opens only outside text fields, without Shift, in a repository tab.
        tab.has_repository = true;
        let link = || Event::Paste("https://github.com/octo/repo/pull/5".into());
        let take = |focused: Option<egui::Id>, shift, tab: Option<&ReviewTab>| {
            let mut events = vec![Event::Paste("plain".into()), link()];
            let request = take_pasted_request(focused, shift, &mut events, tab);
            (request.is_some(), events.len())
        };
        assert_eq!(take(None, false, Some(&tab)), (true, 1));
        assert_eq!(
            take(Some(egui::Id::new("a button")), false, Some(&tab)),
            (true, 1)
        );
        for field in [FIELD_ID, "filename-filter", "diff-search"] {
            assert_eq!(
                take(Some(egui::Id::new(field)), false, Some(&tab)),
                (false, 2)
            );
        }
        assert_eq!(take(None, true, Some(&tab)), (false, 2));
        assert_eq!(take(None, false, None), (false, 2));
        tab.has_repository = false;
        assert_eq!(take(None, false, Some(&tab)), (true, 1));
    }
}
