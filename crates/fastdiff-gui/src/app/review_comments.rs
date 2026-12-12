//! What a pull request tab knows about its review threads, and moving between them.
use super::ReviewTab;
use crate::review_comments::{ReviewThread, prepare};
use egui::{Sense, Ui, vec2};
use fastdiff_core::ReviewThreads;
use std::{collections::HashMap, sync::Arc};

#[derive(Default)]
pub(super) struct Review {
    /// As loaded, to tell whether a refresh changed anything.
    loaded: ReviewThreads,
    threads: Vec<Arc<ReviewThread>>,
    per_file: Arc<HashMap<Vec<u8>, usize>>,
    /// Counts the loads that changed something; a diff shows the threads of one version.
    version: usize,
    current: Option<usize>,
    /// A thread to show once its file's diff is on screen.
    pending: Option<usize>,
}

impl Review {
    pub(super) fn accept(&mut self, mut loaded: ReviewThreads, pull_author: Option<&str>) {
        // A refresh that fails keeps the threads that are already shown.
        if loaded.unavailable.is_some() && !self.threads.is_empty() {
            loaded.threads.clone_from(&self.loaded.threads);
            loaded.incomplete = self.loaded.incomplete;
            loaded.stale = self.loaded.stale;
        }
        if loaded.threads != self.loaded.threads {
            self.threads = prepare(&loaded, pull_author);
            self.version += 1;
            (self.current, self.pending) = (None, None);
            let mut per_file = HashMap::new();
            for thread in self.visited() {
                *per_file.entry(thread.path.as_bytes().to_vec()).or_default() += 1;
            }
            self.per_file = Arc::new(per_file);
        }
        self.loaded = loaded;
    }

    /// A short label for what is wrong with the threads, and the explanation behind it.
    fn problem(&self) -> Option<(&'static str, &str)> {
        if let Some(reason) = &self.loaded.unavailable {
            let label = if self.threads.is_empty() {
                "Comments unavailable"
            } else {
                "Comments not refreshed"
            };
            return Some((label, reason));
        }
        if self.loaded.stale {
            return Some((
                "New commits, press F5",
                "GitHub has newer commits than this diff, so comments may be on the wrong line.",
            ));
        }
        self.loaded.incomplete.then_some((
            "Some comments missing",
            "This pull request has more review threads than fastdiff loads. See the rest on GitHub.",
        ))
    }

    fn unresolved(&self) -> usize {
        let threads = self.threads.iter();
        threads.filter(|thread| !thread.resolved).count()
    }

    /// The threads that are counted and visited: the unresolved ones, or all of them once
    /// everything is resolved, so a finished discussion can still be found.
    fn visited(&self) -> impl Iterator<Item = &Arc<ReviewThread>> {
        let all_resolved = self.unresolved() == 0;
        let threads = self.threads.iter();
        threads.filter(move |thread| all_resolved || !thread.resolved)
    }

    pub(super) fn threads_per_file(&self) -> Arc<HashMap<Vec<u8>, usize>> {
        Arc::clone(&self.per_file)
    }

    /// The count and the arrows at the right end of the title row, added right to left.
    pub(super) fn header_controls(&self, ui: &mut Ui) -> Option<bool> {
        if self.threads.is_empty() {
            self.show_problem(ui);
            return None;
        }
        let mut step = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            for (up, name, hint) in [
                (false, "Next thread", "Next review thread (Ctrl+Shift+Down)"),
                (
                    true,
                    "Previous thread",
                    "Previous review thread (Ctrl+Shift+Up)",
                ),
            ] {
                if super::search_arrow(ui, up, name, hint).clicked() {
                    step = Some(!up);
                }
            }
        });
        let text = match self.unresolved() {
            0 => format!("{} resolved", self.threads.len()),
            unresolved => format!("{unresolved} unresolved"),
        };
        ui.label(text);
        let (slot, _) = ui.allocate_exact_size(vec2(11.0, 11.0), Sense::hover());
        crate::sidebar::comment_icon(ui, slot, ui.visuals().weak_text_color());
        self.show_problem(ui);
        step
    }

    fn show_problem(&self, ui: &mut Ui) {
        if let Some((label, reason)) = self.problem() {
            let text = egui::RichText::new(label).color(ui.visuals().warn_fg_color);
            ui.label(text).on_hover_text(reason);
        }
    }
}

impl ReviewTab {
    /// Gives a newly loaded diff the threads of its file, and every diff newly loaded threads.
    pub(super) fn place_threads(&mut self) {
        let Some(presentation) = &mut self.presentation else {
            return;
        };
        if presentation.document.is_document {
            return;
        }
        if presentation.threads.version != self.review.version {
            let path = self.selected.as_ref().map(|path| path.0.as_slice());
            let threads: Vec<_> = self
                .review
                .threads
                .iter()
                .filter(|thread| Some(thread.path.as_bytes()) == path)
                .cloned()
                .collect();
            presentation.set_threads(&threads, self.review.version);
        }
        if let Some(id) = self.review.pending
            && presentation.threads.open_thread(id)
        {
            presentation.threads.current = Some(id);
            presentation.threads.reveal = Some(id);
            presentation.rebuild();
            self.review.pending = None;
        }
    }

    /// Goes to the next or previous thread, in the order of the file tree.
    pub(super) fn navigate_thread(&mut self, next: bool) {
        let mut order: Vec<(usize, bool, usize, usize)> = self
            .review
            .visited()
            .filter_map(|thread| {
                let file = self.tree.file_index(thread.path.as_bytes())?;
                let position = self.visible_files.iter().position(|index| *index == file)?;
                Some((
                    position,
                    thread.line.is_some(),
                    thread.line.unwrap_or(0),
                    thread.id,
                ))
            })
            .collect();
        order.sort_unstable();
        if order.is_empty() {
            return;
        }
        let current = self
            .review
            .current
            .and_then(|id| order.iter().position(|entry| entry.3 == id));
        let selected = self
            .selected
            .as_ref()
            .and_then(|path| self.tree.file_index(&path.0))
            .and_then(|file| self.visible_files.iter().position(|index| *index == file))
            .unwrap_or(0);
        let target = match (current, next) {
            (Some(index), true) => (index + 1) % order.len(),
            (Some(index), false) => (index + order.len() - 1) % order.len(),
            // Nothing visited yet: start from the file on screen.
            (None, true) => order
                .iter()
                .position(|entry| entry.0 >= selected)
                .unwrap_or(0),
            (None, false) => order
                .iter()
                .rposition(|entry| entry.0 <= selected)
                .unwrap_or(order.len() - 1),
        };
        let (position, _, _, id) = order[target];
        self.review.current = Some(id);
        self.review.pending = Some(id);
        let file = self.visible_files[position];
        if self.selected.as_ref() != Some(&self.files[file].path) || self.document_mode {
            self.tree.reveal(file);
            self.select_file(file, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Event, tests::viewer};
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use fastdiff_core::{PullRequestInfo, PullRequestSpec};

    fn loaded(path: &str) -> ReviewThreads {
        ReviewThreads {
            threads: vec![fastdiff_core::ReviewThread {
                path: path.into(),
                line: Some(1),
                start_line: None,
                original_line: Some(1),
                old_side: false,
                whole_file: false,
                resolved: false,
                outdated: false,
                excerpt: Vec::new(),
                url: "https://github.com/o/r/pull/1#r".into(),
                comments: vec![fastdiff_core::ReviewComment {
                    author: "ana".into(),
                    body: "Why this name?".into(),
                    created_at: String::new(),
                }],
                total_comments: 1,
            }],
            ..ReviewThreads::default()
        }
    }

    #[test]
    fn the_next_file_of_a_pull_request_never_keeps_the_diff_of_the_one_before() {
        let mut tab = super::super::tests::fixture();
        tab.request.pull_request = Some(PullRequestSpec {
            repository: None,
            number: 1,
        });
        assert!(tab.presentation.is_some());
        tab.navigate_file(true);
        assert!(tab.presentation.is_none() && tab.loading);
    }

    #[test]
    fn threads_that_arrive_after_the_diff_show_up_and_survive_a_failed_refresh() {
        let mut app = viewer();
        app.tabs[0].request.pull_request = Some(PullRequestSpec {
            repository: None,
            number: 1,
        });
        app.tabs[0].pull_request = Some(PullRequestInfo {
            number: 1,
            repository: None,
            via_origin: true,
            title: None,
            author: None,
            state: None,
            base: None,
            head: None,
        });
        let path = app.tabs[0].files[0].path.display();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1400.0, 800.0))
            .build_state(
                |context, app: &mut super::super::Fastdiff| app.show(context),
                app,
            );
        harness.run_steps(3);
        assert!(harness.query_by_label("Why this name?").is_none());
        let mut receive = |review: ReviewThreads| {
            let event = Event::ReviewThreads(Box::new(review));
            harness.state_mut().tabs[0].apply_events(vec![event], false);
            harness.run_steps(4);
            [
                "Why this name?",
                "1 unresolved",
                "Comments unavailable",
                "Comments not refreshed",
            ]
            .map(|label| harness.query_by_label(label).is_some())
        };
        let failed = || ReviewThreads {
            unavailable: Some("The GitHub CLI (gh) is not installed.".into()),
            ..ReviewThreads::default()
        };
        assert_eq!(receive(failed()), [false, false, true, false]);
        assert_eq!(receive(loaded(&path)), [true, true, false, false]);
        assert_eq!(receive(failed()), [true, true, false, true]);
        // Another file's thread is counted, but not drawn here.
        assert_eq!(receive(loaded("other.rs")), [false, true, false, false]);
    }
}
