use crate::{
    benchmark::{Benchmark, TabLocus, TabState},
    render::{
        DiffPresentation,
        markdown::{MARKDOWN_LIMIT_NOTICE, MarkdownDisplay, MarkdownView, is_markdown_path},
    },
    settings::SettingsStore,
    sidebar::{FileTree, TreeView},
    state::Preferences,
    theme::ThemeId,
    worker::{Event, Worker},
};
use fastdiff_cli::{IpcServer, OpenRequest, OpenTarget};
use fastdiff_core::{
    FileChange, GitPath, PullRequestInfo, ReflogList, ReflogRequest, RowKind, View,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::Duration,
};

/// Breathing room above and below the toolbar rows, as in the approved design.
const TOOLBAR_TOP_GAP: f32 = 3.0;
const TOOLBAR_PANEL_BOTTOM_MARGIN: i8 = 6;
const SIDEBAR_TOP_GAP: f32 = 6.0;
const BRANCH_LABEL_MAX_WIDTH: f32 = 360.0;
/// Below this width the toolbar breaks into two rows; egui cannot wrap widget groups.
const TWO_ROW_TOOLBAR_WIDTH: f32 = 480.0;
/// Below this width the diff layout choice moves under the path row, so no button is cut off.
const LAYOUT_ROW_WIDTH: f32 = 360.0;
/// Width of the "N matches" label and its spacing, which only an active search adds to row one.
const MATCH_COUNT_RESERVE: f32 = 80.0;

fn toolbar_needs_two_rows(width: f32, searching: bool) -> bool {
    let reserve = if searching { MATCH_COUNT_RESERVE } else { 0.0 };
    width < TWO_ROW_TOOLBAR_WIDTH + reserve
}

mod highlight;
#[cfg(test)]
mod image_tests;
mod json;
mod markdown;
#[cfg(test)]
mod markdown_tests;
mod open_pull_request;
#[cfg(test)]
mod path_tests;
mod pull_request;
mod reflog;
#[cfg(test)]
mod reflog_paging_tests;
mod repository_identity;
mod review_comments;
mod shortcuts;
mod tab_motion;
mod tabs;
#[cfg(test)]
mod tabs_tests;
#[cfg(test)]
use tabs::{
    TAB_SCROLL_BAR_GAP, TAB_SCROLL_BAR_WIDTH, tab_name, tab_strip_scroll_style, tab_suffixes,
};
mod theme_menu;

#[cfg(test)]
mod theme_menu_tests;

#[cfg(test)]
mod responsive_tests;

#[cfg(test)]
mod snapshot_tests;
#[cfg(test)]
mod source_tests;

#[cfg(test)]
mod ipc_tests;

// Reads /proc/self/stat, which only Linux provides.
#[cfg(all(test, target_os = "linux"))]
mod refresh_measurement;

#[cfg(test)]
mod benchmark_tests;

#[cfg(test)]
mod lifecycle_tests;

/// The app version shown at the right end of the status bar, so a screenshot or bug report says
/// what is running.
fn version_label() -> String {
    format!("v{}", env!("CARGO_PKG_VERSION"))
}

/// Source of tab ids. A tab keeps its id when it moves in the strip.
static NEXT_TAB_ID: AtomicU64 = AtomicU64::new(0);

fn next_tab_id() -> u64 {
    NEXT_TAB_ID.fetch_add(1, Ordering::Relaxed)
}

pub struct ReviewTab {
    /// Identity that survives reordering. egui ids that hold per-tab state (scroll offsets, panel
    /// heights, disclosure state) are keyed by it, not by the tab's position in the strip.
    id: u64,
    request: OpenRequest,
    root: String,
    has_repository: bool,
    document_mode: bool,
    reflog_open: bool,
    reflog: Option<ReflogList>,
    reflog_generation: u64,
    reflog_loading: bool,
    reflog_error: Option<String>,
    reflog_pending: Option<ReflogRequest>,
    reflog_scroll_reset: bool,
    branch: Option<String>,
    full_available: bool,
    notice: Option<String>,
    /// Known once the pull request's first status arrives.
    pull_request: Option<PullRequestInfo>,
    review: review_comments::Review,
    worker: Option<Worker>,
    foreground: bool,
    generation: u64,
    files: Arc<Vec<FileChange>>,
    filter: String,
    visible_files: Vec<usize>,
    tree: FileTree,
    reveal_requested: bool,
    selected: Option<GitPath>,
    view: View,
    presentation: Option<DiffPresentation>,
    loading: bool,
    // The presentation is cached content that the verified diff has not confirmed yet.
    provisional: bool,
    error: Option<String>,
    comparison: usize,
    search: String,
    search_request_id: u64,
    search_hits: Vec<usize>,
    search_index: usize,
    markdown: MarkdownView,
    json: json::JsonView,
    context: egui::Context,
}

impl ReviewTab {
    fn new(request: OpenRequest, context: &egui::Context) -> Self {
        let worker = Worker::spawn(request.clone(), context.clone());
        let reveal_requested = request.file.is_some();
        Self {
            id: next_tab_id(),
            root: request.repository.clone(),
            has_repository: request.target == OpenTarget::Repository,
            document_mode: request.target == OpenTarget::Document,
            reflog_open: false,
            reflog: None,
            reflog_generation: 0,
            reflog_loading: false,
            reflog_error: None,
            reflog_pending: None,
            reflog_scroll_reset: false,
            branch: None,
            full_available: true,
            notice: None,
            pull_request: None,
            review: Default::default(),
            selected: request.file.clone(),
            view: if request.pull_request.is_some() {
                View::PullRequest
            } else {
                request.view
            },
            request,
            worker: Some(worker),
            foreground: true,
            generation: 0,
            files: Arc::new(Vec::new()),
            filter: String::new(),
            visible_files: Vec::new(),
            tree: FileTree::default(),
            reveal_requested,
            presentation: None,
            loading: true,
            provisional: false,
            error: None,
            comparison: 0,
            search: String::new(),
            search_request_id: 0,
            search_hits: Vec::new(),
            search_index: 0,
            markdown: MarkdownView::default(),
            json: Default::default(),
            context: context.clone(),
        }
    }

    fn refresh(&mut self) {
        if self.worker.as_ref().is_some_and(Worker::is_finished) {
            // A pull request tab always shows the pull request view; its request keeps the default.
            if !self.is_pull_request() {
                self.request.view = self.view;
            }
            self.worker = Some(Worker::spawn(self.request.clone(), self.context.clone()));
            self.generation = 0;
        } else {
            self.generation += 1;
        }
        self.loading = true;
        self.error = None;
        if self.document_mode && !self.is_pull_request() {
            self.load_document();
        } else if let Some(worker) = &self.worker {
            worker.refresh(self.generation, self.view);
        }
        if self.reflog_open {
            self.refresh_reflog();
        }
    }

    /// A repository or pull request tab lists changed files; a tab opened for one file does not.
    fn has_changes(&self) -> bool {
        self.has_repository && self.request.target == OpenTarget::Repository
    }

    /// All, Unstaged, Staged, and Unpushed belong to local changes; a pull request has one view.
    fn has_git_views(&self) -> bool {
        self.has_changes() && !self.is_pull_request()
    }

    /// Shows the changes of `view`, also when the tab was showing the file itself.
    fn set_view(&mut self, view: View) {
        if !self.has_git_views() {
            return;
        }
        if self.document_mode {
            self.view = view;
            self.toggle_document(false);
            return;
        }
        if self.view == view {
            return;
        }
        self.view = view;
        self.reveal_requested = false;
        self.presentation = None;
        self.comparison = 0;
        self.clear_search_results();
        self.refresh();
    }

    fn select_file(&mut self, index: usize, preserve: bool) {
        let Some(file) = self.files.get(index).cloned() else {
            return;
        };
        self.generation += 1;
        self.selected = Some(file.path.clone());
        self.document_mode = false;
        self.markdown.clear();
        self.json.reset();
        self.loading = true;
        self.provisional = false;
        self.error = None;
        if !preserve {
            self.presentation = None;
            self.comparison = 0;
            self.clear_search_results();
        }
        if let Some(worker) = &self.worker {
            worker.diff(self.generation, self.view, file);
        }
    }

    fn events(&mut self, unified: bool) -> bool {
        let events: Vec<Event> = self
            .worker
            .as_ref()
            .map(Worker::drain_events)
            .unwrap_or_default();
        self.apply_events(events, unified)
    }

    fn apply_events(&mut self, events: Vec<Event>, unified: bool) -> bool {
        let mut ready = false;
        for event in events {
            match event {
                Event::Ready(root, has_repository) => {
                    self.root = root;
                    self.has_repository = has_repository;
                    if self.request.target == OpenTarget::Document && has_repository {
                        let separator = if self.request.wsl.is_some() || !cfg!(windows) {
                            '/'
                        } else {
                            '\\'
                        };
                        let prefix =
                            format!("{}{}", self.root.trim_end_matches(separator), separator);
                        self.selected = self
                            .request
                            .repository
                            .strip_prefix(&prefix)
                            .map(|path| {
                                if self.request.wsl.is_some() {
                                    GitPath(path.as_bytes().to_vec())
                                } else {
                                    GitPath::from_path(std::path::Path::new(path))
                                }
                            })
                            .or_else(|| self.selected.clone());
                    }
                }
                Event::Branch { generation, branch } if generation == self.generation => {
                    self.branch = Some(branch.unwrap_or_else(|| "Detached HEAD".into()));
                }
                Event::Reflog { generation, list }
                    if generation == self.reflog_generation && self.reflog_open =>
                {
                    ready |= self.accept_reflog(list);
                }
                Event::ReflogError {
                    generation,
                    message,
                } if generation == self.reflog_generation && self.reflog_open => {
                    self.reflog_error = Some(message);
                    self.reflog_loading = false;
                }
                Event::Notice {
                    generation,
                    message,
                } if generation == self.generation => {
                    self.notice = message;
                }
                Event::PullRequest { generation, info } if generation == self.generation => {
                    self.pull_request = Some(*info);
                }
                // Threads belong to the pull request, not to the file that is loading.
                Event::ReviewThreads(review) => {
                    let author = self.pull_request.as_ref();
                    let author = author.and_then(|info| info.author.as_deref());
                    self.review.accept(*review, author);
                }
                Event::Availability {
                    generation,
                    available,
                } if generation == self.generation => {
                    // A pull request has no working tree file to show.
                    self.full_available = available && !self.is_pull_request();
                }
                Event::DocumentPath { generation, path } if generation == self.generation => {
                    if self.request.target == OpenTarget::Document && self.has_repository {
                        self.selected = if self.request.wsl.is_some() {
                            path.strip_prefix(&format!("{}/", self.root.trim_end_matches('/')))
                                .map(|relative| GitPath(relative.as_bytes().to_vec()))
                        } else {
                            std::path::Path::new(&path)
                                .strip_prefix(&self.root)
                                .ok()
                                .map(GitPath::from_path)
                        };
                    }
                }
                Event::Status {
                    generation,
                    automatic,
                    files,
                    model,
                } if generation == self.generation => {
                    let changed = !Arc::ptr_eq(&files, &self.files);
                    self.files = files;
                    if self.tree.update(model) {
                        self.visible_files = self.tree.filtered_files(&self.filter);
                    }
                    if self.document_mode {
                        // A pull request's preview follows its new head; a file the pull request
                        // no longer previews falls back to the diff below.
                        if !self.is_pull_request() || self.reload_pull_request_preview() {
                            continue;
                        }
                        self.document_mode = false;
                        self.markdown.clear();
                    }
                    let selected_index = self
                        .selected
                        .as_ref()
                        .and_then(|path| self.tree.file_index(&path.0));
                    if automatic && !changed {
                        // Status equality cannot detect edits to an already-modified file.
                        if let Some(file) = selected_index.and_then(|index| self.files.get(index))
                            && let Some(worker) = &self.worker
                        {
                            worker.diff(self.generation, self.view, file.clone());
                        }
                        continue;
                    }
                    let requested = std::mem::take(&mut self.reveal_requested);
                    let index = selected_index.or_else(|| {
                        (self.request.target == OpenTarget::Repository
                            && (!requested || self.selected.is_none())
                            && !self.files.is_empty())
                        .then_some(0)
                    });
                    if let Some(index) = index {
                        if requested || Some(&self.files[index].path) != self.selected.as_ref() {
                            self.tree.reveal(index);
                        }
                        self.select_file(
                            index,
                            Some(&self.files[index].path) == self.selected.as_ref(),
                        );
                    } else if requested && self.selected.is_some() {
                        self.toggle_document(true);
                    } else {
                        if self.request.target == OpenTarget::Repository {
                            self.selected = None;
                        }
                        self.presentation = None;
                        self.comparison = 0;
                        self.clear_search_results();
                        self.loading = false;
                        ready = true;
                    }
                }
                Event::Diff {
                    generation,
                    document,
                } if generation == self.generation
                    && document.is_document == self.document_mode =>
                {
                    if self.presentation.as_ref().is_some_and(|presentation| {
                        std::sync::Arc::ptr_eq(&presentation.document, &document)
                    }) {
                        self.loading = false;
                        self.error = None;
                        // Hits were cleared with the old presentation; confirm-in-place must
                        // search again, as the full path below does.
                        if std::mem::take(&mut self.provisional) && !self.search.is_empty() {
                            self.request_search();
                        }
                        ready = true;
                        continue;
                    }
                    self.provisional = false;
                    let mut presentation = DiffPresentation::new(document, unified);
                    if let Some(previous) = &self.presentation {
                        presentation.preserve_state_from(previous);
                    }
                    presentation.search_hits.clone_from(&self.search_hits);
                    self.comparison = self.comparison.min(
                        presentation
                            .document
                            .document
                            .comparisons
                            .len()
                            .saturating_sub(1),
                    );
                    self.presentation = Some(presentation);
                    self.loading = false;
                    self.error = None;
                    if !self.search.is_empty() {
                        self.request_search();
                    }
                    ready = true;
                }
                Event::Provisional {
                    generation,
                    document,
                } if generation == self.generation
                    && document.is_document == self.document_mode =>
                {
                    // Cached content stays flagged as loading until the verified diff arrives.
                    // Skip it when it is already on screen, so selection and drag survive.
                    if !self.loading
                        || self.presentation.as_ref().is_some_and(|presentation| {
                            std::sync::Arc::ptr_eq(&presentation.document, &document)
                        })
                    {
                        continue;
                    }
                    self.provisional = true;
                    let mut presentation = DiffPresentation::new(document, unified);
                    if let Some(previous) = &self.presentation {
                        presentation.preserve_state_from(previous);
                    }
                    presentation.search_hits.clone_from(&self.search_hits);
                    self.comparison = self.comparison.min(
                        presentation
                            .document
                            .document
                            .comparisons
                            .len()
                            .saturating_sub(1),
                    );
                    self.presentation = Some(presentation);
                    self.error = None;
                }
                Event::Search {
                    generation,
                    request_id,
                    query,
                    hits,
                } if generation == self.generation
                    && request_id == self.search_request_id
                    && query == self.search =>
                {
                    self.search_hits = hits;
                    self.search_index = 0;
                    if let Some(presentation) = &mut self.presentation {
                        presentation.search_hits.clone_from(&self.search_hits);
                        if let Some(hit) = self.search_hits.first() {
                            presentation.jump_to_match(*hit, &self.search);
                        }
                    }
                }
                Event::Error {
                    generation,
                    message,
                } if generation == self.generation => {
                    self.error = Some(message);
                    // A pull request's refresh can fail (offline) while its preview is fine, so
                    // the preview stays, as a diff does.
                    if (self.document_mode && !self.is_pull_request()) || self.provisional {
                        self.provisional = false;
                        self.presentation = None;
                        self.clear_search_results();
                    }
                    self.loading = false;
                }
                _ => {}
            }
        }
        ready
    }

    fn document_path(&self) -> Result<String, String> {
        if self.request.target == OpenTarget::Document {
            return Ok(self.request.repository.clone());
        }
        let selected = self.selected.as_ref().ok_or("No file selected")?;
        let path = selected.to_path_buf().map_err(|error| error.to_string())?;
        let path = path
            .to_str()
            .ok_or("Full-file viewing requires a UTF-8 file path")?;
        let separator = if self.request.wsl.is_some() || !cfg!(windows) {
            '/'
        } else {
            '\\'
        };
        Ok(join_document_path(&self.root, path, separator))
    }

    fn load_document(&mut self) {
        match self.document_path() {
            Ok(path) => {
                if let Some(worker) = &self.worker {
                    worker.document(self.generation, path, self.view);
                }
            }
            Err(message) => {
                self.error = Some(message);
                self.loading = false;
                self.presentation = None;
                self.clear_search_results();
            }
        }
    }

    fn toggle_document(&mut self, document_mode: bool) {
        if self.document_mode == document_mode || (document_mode && self.is_pull_request()) {
            return;
        }
        if !document_mode {
            if !self.has_repository {
                return;
            }
            self.document_mode = false;
            self.markdown.clear();
            self.json.reset();
            self.reveal_requested = false;
            self.presentation = None;
            self.comparison = 0;
            self.clear_search_results();
            self.refresh();
            return;
        }
        self.document_mode = true;
        self.generation += 1;
        self.loading = true;
        self.error = None;
        self.presentation = None;
        self.clear_search_results();
        self.load_document();
    }

    fn navigate_file(&mut self, next: bool) {
        if self.request.target == OpenTarget::Document || self.visible_files.is_empty() {
            return;
        }
        let selected_index = self
            .selected
            .as_ref()
            .and_then(|path| self.tree.file_index(&path.0));
        let position = self
            .visible_files
            .iter()
            .position(|index| Some(*index) == selected_index)
            .unwrap_or(0);
        let target = if next {
            (position + 1) % self.visible_files.len()
        } else {
            (position + self.visible_files.len() - 1) % self.visible_files.len()
        };
        let index = self.visible_files[target];
        self.tree.reveal(index);
        if self.document_mode || self.is_pull_request() {
            // Refreshes skip a file shown without its diff, and a pull request has no automatic
            // ones, so nothing else would replace what is on screen.
            self.select_file(index, false);
        } else {
            self.selected = Some(self.files[index].path.clone());
        }
    }

    fn clear_search_results(&mut self) {
        self.search_request_id += 1;
        self.search_hits.clear();
        self.search_index = 0;
        if let Some(presentation) = &mut self.presentation {
            presentation.search_hits.clear();
        }
    }

    fn request_search(&mut self) {
        self.search_request_id += 1;
        if let Some(worker) = &self.worker {
            worker.search(self.generation, self.search_request_id, self.search.clone());
        }
    }

    fn navigate_search(&mut self, next: bool) {
        if self.search_hits.is_empty() {
            return;
        }
        self.show_markdown_source();
        self.search_index = if next {
            (self.search_index + 1) % self.search_hits.len()
        } else {
            (self.search_index + self.search_hits.len() - 1) % self.search_hits.len()
        };
        if let Some(presentation) = &mut self.presentation {
            presentation.jump_to_match(self.search_hits[self.search_index], &self.search);
        }
    }
}

pub struct Fastdiff {
    tabs: Vec<ReviewTab>,
    retired_workers: Vec<JoinHandle<()>>,
    selected_tab: usize,
    preferences: Preferences,
    server: Option<IpcServer>,
    benchmark: Benchmark,
    help_open: bool,
    fallback_fonts: crate::fallback_fonts::Watch,
    appearance: theme_menu::Appearance,
    open_pull_request: open_pull_request::Entry,
}

/// The `--color-theme` override of a request. A GUI that does not know the id ignores it.
fn session_theme(request: &OpenRequest) -> Option<ThemeId> {
    let name = request.color_theme.as_deref()?;
    let theme = ThemeId::from_key(name);
    if theme.is_none() {
        eprintln!("fastdiff-gui: ignoring unknown color theme: {name}");
    }
    theme
}

impl Fastdiff {
    pub fn new(
        request: OpenRequest,
        server: IpcServer,
        context: &egui::Context,
        mut benchmark: Benchmark,
        store: SettingsStore,
    ) -> Self {
        context.set_zoom_factor(store.settings().zoom);
        crate::render::configure_clicks(context);
        let mut appearance = theme_menu::Appearance::new(store, session_theme(&request));
        appearance.session_icons = request.theme;
        appearance.apply(context);
        egui_extras::install_image_loaders(context);
        let wake_context = context.clone();
        server.set_wake_callback(move || wake_context.request_repaint());
        benchmark.accept_request(&request);
        Self {
            tabs: vec![ReviewTab::new(request, context)],
            retired_workers: Vec::new(),
            selected_tab: 0,
            preferences: Preferences::default(),
            server: Some(server),
            benchmark,
            help_open: false,
            fallback_fonts: crate::fallback_fonts::Watch::default(),
            appearance,
            open_pull_request: Default::default(),
        }
    }

    /// Installs a system CJK font the first time a path or diff row needs one.
    fn ensure_fallback_fonts(&mut self, context: &egui::Context) {
        if self.fallback_fonts.is_done() {
            return;
        }
        for (index, tab) in self.tabs.iter().enumerate() {
            let files = Arc::as_ptr(&tab.files) as usize;
            let document = tab.presentation.as_ref().map_or(0, |presentation| {
                Arc::as_ptr(&presentation.document) as usize
            });
            if !self.fallback_fonts.changed(index, files, document) {
                continue;
            }
            // Valid UTF-8 names are borrowed; only a lossy conversion allocates.
            let names: Vec<_> = tab
                .files
                .iter()
                .map(|file| String::from_utf8_lossy(&file.path.0))
                .collect();
            let mut texts: Vec<&str> = names.iter().map(|name| name.as_ref()).collect();
            texts.push(&tab.root);
            if let Some(presentation) = &tab.presentation {
                for comparison in &presentation.document.document.comparisons {
                    texts.push(&comparison.label);
                    for row in &comparison.rows {
                        texts.push(&row.left);
                        texts.push(&row.right);
                    }
                }
            }
            if crate::fallback_fonts::missing_glyphs(context, texts) {
                crate::fallback_fonts::install(context);
                self.fallback_fonts.finish();
                context.request_repaint();
                return;
            }
        }
    }

    fn open(&mut self, request: OpenRequest, context: &egui::Context) {
        self.benchmark.accept_request(&request);
        self.appearance.session_icons |= request.theme;
        // A later request without the flag keeps the window's override.
        if let Some(theme) = session_theme(&request) {
            self.appearance.session = Some(theme);
        }
        if let Some(index) = self.matching_tab(&request, cfg!(windows)) {
            self.selected_tab = index;
            let tab = &mut self.tabs[index];
            tab.reveal_requested = request.file.is_some();
            let document_mode = request.target == OpenTarget::Document;
            let view = if tab.is_pull_request() {
                tab.view
            } else {
                request.view
            };
            if tab.document_mode != document_mode
                || tab.view != view
                || request
                    .file
                    .as_ref()
                    .is_some_and(|file| Some(file) != tab.selected.as_ref())
            {
                tab.presentation = None;
                tab.clear_search_results();
            }
            tab.document_mode = document_mode;
            if !document_mode {
                tab.markdown.clear();
            }
            tab.selected = request.file.or_else(|| tab.selected.clone());
            tab.view = view;
            if tab.foreground {
                tab.refresh();
            }
        } else {
            self.tabs.push(ReviewTab::new(request, context));
            self.selected_tab = self.tabs.len() - 1;
        }
        self.sync_tab_activity();
        context.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    fn matching_tab(&self, request: &OpenRequest, native_windows: bool) -> Option<usize> {
        self.tabs.iter().position(|tab| {
            if !same_wsl(&tab.request, request) {
                return false;
            }
            // Links to one pull request share a tab, wherever they were opened from.
            if pull_request::same_linked_pull_request(
                tab.request.pull_request.as_ref(),
                request.pull_request.as_ref(),
            ) {
                return true;
            }
            repository_identity::same_repository(&tab.request, request, native_windows)
                && pull_request::same_pull_request(
                    tab.request.pull_request.as_ref(),
                    tab.pull_request.as_ref(),
                    request.pull_request.as_ref(),
                )
                && tab.request.target == request.target
        })
    }

    fn sync_tab_activity(&mut self) {
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            let foreground = index == self.selected_tab;
            if foreground == tab.foreground {
                continue;
            }
            tab.foreground = foreground;
            // A pull request is fetched on open and on F5 only, so switching back reloads it
            // only when nothing was shown yet.
            if foreground {
                if !tab.is_pull_request() || tab.pull_request.is_none() {
                    tab.refresh();
                }
            } else {
                tab.generation += 1;
                tab.reflog_generation += 1;
                tab.reflog_pending = None;
                tab.reflog_loading = false;
            }
            if let Some(worker) = &tab.worker {
                worker.set_foreground(foreground);
            }
        }
    }

    /// Moves the tab at `from` to position `to`. The selection follows its tab, and each tab keeps
    /// its own foreground flag, so a reorder never reloads anything.
    fn move_tab(&mut self, from: usize, to: usize) {
        let last = self.tabs.len().saturating_sub(1);
        if from == to || from > last || to > last {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        let selected = self.selected_tab;
        self.selected_tab = if selected == from {
            to
        } else if from < selected && selected <= to {
            selected - 1
        } else if to <= selected && selected < from {
            selected + 1
        } else {
            selected
        };
    }

    fn close_tab(&mut self, index: usize) {
        if let Some(worker) = self.tabs[index].worker.take()
            && let Some(thread) = worker.retire()
        {
            self.retired_workers.push(thread);
        }
        self.tabs.remove(index);
        if index < self.selected_tab {
            self.selected_tab -= 1;
        }
        self.selected_tab = self.selected_tab.min(self.tabs.len().saturating_sub(1));
        self.sync_tab_activity();
    }

    fn collect_finished_workers(&mut self, context: &egui::Context) {
        let mut index = 0;
        while index < self.retired_workers.len() {
            if self.retired_workers[index].is_finished() {
                join_worker(self.retired_workers.swap_remove(index));
            } else {
                index += 1;
            }
        }
        if !self.retired_workers.is_empty() {
            context.request_repaint_after(Duration::from_millis(50));
        }
    }

    fn poll(&mut self, context: &egui::Context) {
        if let Some(server) = &self.server {
            match server.poll() {
                Ok(requests) => {
                    for request in requests {
                        self.open(request, context);
                    }
                }
                Err(error) => {
                    context.request_repaint();
                    if let Some(tab) = self.tabs.get_mut(self.selected_tab) {
                        tab.error = Some(format!("Could not accept another repository: {error}"));
                    }
                }
            }
        }
        self.sync_tab_activity();
        if let Some(tab) = self.tabs.get_mut(self.selected_tab) {
            tab.events(self.preferences.unified);
        }
        self.observe_benchmark();
    }

    /// Report the selected tab's settled state to the benchmark; a no-op without one.
    fn observe_benchmark(&mut self) {
        if !self.benchmark.is_measuring() {
            return;
        }
        let Some(tab) = self.tabs.get(self.selected_tab) else {
            return;
        };
        self.benchmark.observe(&TabState::new(
            TabLocus::new(&tab.request, &tab.root, tab.selected.as_ref(), tab.view),
            tab.document_mode,
            tab.loading,
            tab.error.is_some(),
            tab.presentation
                .as_ref()
                .map(|presentation| &presentation.document),
        ));
    }

    pub fn show(&mut self, context: &egui::Context) {
        self.benchmark.rendered(false);
        self.appearance.apply(context);
        self.sync_zoom(context);
        crate::render::configure_scroll(
            context,
            self.appearance.store.settings().scroll_lines,
            self.preferences.font_size,
        );
        self.shortcuts(context);
        let top_frame = egui::Frame::side_top_panel(&context.style()).inner_margin(egui::Margin {
            left: 8,
            right: 8,
            top: 2,
            bottom: TOOLBAR_PANEL_BOTTOM_MARGIN,
        });
        egui::TopBottomPanel::top("toolbar")
            .frame(top_frame)
            .show(context, |ui| {
                self.tab_bar(ui);
                if let Some(tab) = self.tabs.get_mut(self.selected_tab) {
                    Self::toolbar(tab, ui);
                }
            });
        if self.tabs.is_empty() {
            context.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let tab = &mut self.tabs[self.selected_tab];
        egui::TopBottomPanel::bottom("status").show(context, |ui| {
            ui.horizontal(|ui| {
                if let Some(head) = tab.pull_request_status_text() {
                    pull_request::status_entry(ui, &head);
                }
                if tab.has_repository
                    && let Some(branch) = &tab.branch
                {
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(10.0, 18.0), egui::Sense::hover());
                        let stroke = egui::Stroke::new(1.0, ui.visuals().text_color());
                        let top = rect.min + egui::vec2(2.0, 5.0);
                        let bottom = rect.min + egui::vec2(2.0, 13.0);
                        let fork = rect.min + egui::vec2(8.0, 5.0);
                        ui.painter().line_segment([top, bottom], stroke);
                        ui.painter().add(egui::Shape::line(
                            vec![
                                fork,
                                rect.min + egui::vec2(8.0, 8.0),
                                rect.min + egui::vec2(2.0, 11.0),
                            ],
                            stroke,
                        ));
                        for center in [top, bottom, fork] {
                            ui.painter()
                                .circle(center, 1.4, ui.visuals().panel_fill, stroke);
                        }
                        // A truncated label already shows the full name on hover.
                        // add_sized would center the text; a left-to-right child keeps it at the glyph.
                        ui.allocate_ui_with_layout(
                            egui::vec2(
                                BRANCH_LABEL_MAX_WIDTH.min(ui.available_width() * 0.5),
                                18.0,
                            ),
                            // Not justified: only the name is clickable and highlighted. One
                            // click highlights it, and Ctrl+C copies it.
                            egui::Layout::left_to_right(egui::Align::Center)
                                .with_main_align(egui::Align::Min),
                            |ui| {
                                highlight::highlightable_label(
                                    ui,
                                    "branch",
                                    branch,
                                    egui::RichText::new(branch),
                                )
                            },
                        );
                    });
                }
                if tab.loading {
                    ui.spinner();
                }
                let hints = shortcuts::binding_label("Alt+Up/Down files · Ctrl+F search · F1 help");
                let version = version_label();
                let version_width = ui
                    .painter()
                    .layout_no_wrap(
                        version.clone(),
                        egui::TextStyle::Small.resolve(ui.style()),
                        ui.visuals().text_color(),
                    )
                    .size()
                    .x
                    + ui.spacing().item_spacing.x;
                let hint_width = if ui.available_width() >= 900.0 {
                    ui.painter()
                        .layout_no_wrap(
                            hints.to_owned(),
                            egui::TextStyle::Small.resolve(ui.style()),
                            ui.visuals().text_color(),
                        )
                        .size()
                        .x
                        + ui.spacing().item_spacing.x
                } else {
                    0.0
                };
                ui.add_sized(
                    [
                        (ui.available_width() - hint_width - version_width).max(1.0),
                        18.0,
                    ],
                    egui::Label::new(
                        egui::RichText::new(format!(
                            "{} changed files · {}",
                            tab.files.len(),
                            tab.root
                        ))
                        .small(),
                    )
                    .truncate()
                    .selectable(false),
                )
                .on_hover_text(format!("{}\n{hints}", tab.root));
                if hint_width > 0.0 {
                    ui.small(hints);
                }
                ui.add(
                    egui::Label::new(egui::RichText::new(version).small().weak()).selectable(false),
                );
            });
        });
        let maximum_sidebar = (context.content_rect().width() * 0.4).max(1.0);
        // The changes stay in sight, also while the tab shows a file itself.
        if tab.has_changes() || (tab.has_repository && tab.reflog_open) {
            egui::SidePanel::left("files")
                .resizable(true)
                .default_width(260.0_f32.min(maximum_sidebar))
                .width_range(140.0_f32.min(maximum_sidebar)..=maximum_sidebar)
                .show(context, |ui| {
                    Self::sidebar(tab, ui, self.appearance.icons())
                });
        }
        let mut link_request = None;
        egui::CentralPanel::default().show(context, |ui| {
            let markdown_eligible = tab.markdown_eligible();
            let markdown_path = tab.document_location();
            if let Some(next) = pull_request::show_header(tab, ui) {
                tab.navigate_thread(next);
            }
            tab.place_threads();
            Self::path_row(tab, ui, &mut self.preferences.unified);
            // The notice explains the changes list, so a whole-file view does not show it.
            if !tab.document_mode
                && let Some(notice) = &tab.notice
            {
                ui.label(notice);
            }
            if let Some(error) = &tab.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            tab.sync_json(ui);
            if let Some(presentation) = tab.json.presentation(&mut tab.presentation) {
                presentation.set_layout(
                    self.preferences.unified,
                    ui.available_width(),
                    self.preferences.font_size,
                );
                if presentation.unified && !self.preferences.unified && !tab.document_mode {
                    ui.small("Unified · narrow window");
                }
                let pictures = &presentation.document.images;
                for (index, comparison) in presentation
                    .document
                    .document
                    .comparisons
                    .iter()
                    .enumerate()
                {
                    // A comparison with pictures shows them instead of the binary summary.
                    if pictures.get(index).is_some_and(|images| !images.is_empty()) {
                        continue;
                    }
                    if let Some(summary) = &comparison.summary {
                        ui.label(format!("{}: {summary}", comparison.label));
                    }
                }
                let has_images = presentation.document.has_images();
                let has_rows = !presentation.document.rows.is_empty();
                if has_images {
                    crate::render::image::show(
                        ui,
                        ("images", tab.id, &markdown_path),
                        &presentation.document,
                        presentation.unified,
                        has_rows,
                    );
                }
                // A picture-only document has nothing left for the text view to draw.
                if !has_images || has_rows {
                    if let Some(crate::render::DisplayLine::Limit { omitted }) =
                        presentation.lines.last()
                    {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            format!("Rendering limited to 100,000 rows; {omitted} rows omitted"),
                        );
                    }
                    let marker = self.benchmark.marker(&TabLocus::new(
                        &tab.request,
                        &tab.root,
                        tab.selected.as_ref(),
                        tab.view,
                    ));
                    // A pending benchmark marker is only drawn by the source view.
                    // A link such as `logo.svg` may lead to a file that is no SVG: show its text.
                    let drawable = presentation.document.is_svg
                        || markdown_path.as_deref().is_some_and(is_markdown_path);
                    let display = if markdown_eligible && drawable && marker.is_none() {
                        tab.markdown.resolve(&presentation.document)
                    } else {
                        MarkdownDisplay::Source
                    };
                    if display == MarkdownDisplay::TooLarge {
                        ui.colored_label(ui.visuals().warn_fg_color, MARKDOWN_LIMIT_NOTICE);
                    }
                    if display == MarkdownDisplay::Picture {
                        if let Some(picture) = presentation.document.svg.get() {
                            let id = ("svg", tab.id, &markdown_path);
                            crate::render::image::show_single(ui, id, picture);
                        } else {
                            ui.centered_and_justified(|ui| ui.spinner());
                        }
                    } else if display == MarkdownDisplay::Rendered {
                        // The id omits the document, so a reload keeps the scroll position.
                        let link = tab.markdown.show(
                            ui,
                            ("markdown", tab.id, &markdown_path),
                            self.preferences.font_size,
                        );
                        link_request = link.and_then(|link| tab.link_request(&link));
                    } else {
                        let marker_visible = presentation.show_tracked(
                            ui,
                            egui::Id::new((
                                "diff",
                                tab.id,
                                Arc::as_ptr(&presentation.document),
                                tab.view as u8,
                            )),
                            self.preferences.font_size,
                            marker,
                        );
                        self.benchmark.rendered(marker_visible);
                    }
                }
            } else if tab.loading {
                ui.centered_and_justified(|ui| {
                    ui.label(if tab.document_mode {
                        "Loading document…"
                    } else {
                        "Loading current Git changes…"
                    });
                });
            } else if tab.error.is_none() {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        ui.label(if tab.is_pull_request() {
                            "No changes in this pull request"
                        } else {
                            "No changes in this view"
                        });
                        ui.label(if tab.is_pull_request() {
                            "Refresh (F5) to fetch it again."
                        } else if tab.view == View::All {
                            "Check that this is the right repository, or refresh (F5)."
                        } else {
                            "Try All to see other changes, or refresh (F5)."
                        });
                    });
                });
            }
        });
        // Opened after the panel, which borrows the current tab.
        let pending = self.open_pull_request.take_pending();
        for request in link_request.into_iter().chain(pending) {
            self.open(request, context);
        }
        self.help(context);
    }

    fn toolbar(tab: &mut ReviewTab, ui: &mut egui::Ui) {
        ui.add_space(TOOLBAR_TOP_GAP);
        let has_changes = tab.has_changes();
        if !has_changes || !toolbar_needs_two_rows(ui.available_width(), !tab.search.is_empty()) {
            ui.horizontal(|ui| {
                Self::search_controls(tab, ui);
                if has_changes {
                    ui.separator();
                    Self::view_controls(tab, ui);
                }
            });
        } else {
            // Last-resort per-widget wrapping for very high UI zoom on the narrowest window.
            ui.horizontal_wrapped(|ui| Self::search_controls(tab, ui));
            ui.horizontal_wrapped(|ui| Self::view_controls(tab, ui));
        }
    }

    fn search_controls(tab: &mut ReviewTab, ui: &mut egui::Ui) {
        // The field and its arrows sit 1px apart; the scope keeps the normal gap after them.
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            Self::search_field(tab, ui);
        });
        if !tab.search.is_empty() {
            ui.small(format!("{} matches", tab.search_hits.len()));
        }
    }

    fn search_field(tab: &mut ReviewTab, ui: &mut egui::Ui) {
        let search_label = if tab.document_mode {
            "Search document"
        } else {
            "Search diff"
        };
        let response = ui.add(
            egui::TextEdit::singleline(&mut tab.search)
                .id(egui::Id::new("diff-search"))
                .hint_text(search_label)
                .return_key(None)
                .desired_width(150.0_f32.min(ui.available_width().max(40.0))),
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, ui.is_enabled(), search_label)
        });
        if response.changed() {
            tab.show_markdown_source();
            tab.clear_search_results();
            tab.request_search();
        }
        if response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
            tab.navigate_search(!ui.input(|input| input.modifiers.shift));
        }
        if search_arrow(ui, true, "Previous match", "Previous match (Shift+F3)").clicked() {
            tab.navigate_search(false);
        }
        if search_arrow(ui, false, "Next match", "Next match (F3)").clicked() {
            tab.navigate_search(true);
        }
    }

    /// None is highlighted while the tab shows the file itself; a click returns to the diff.
    fn view_controls(tab: &mut ReviewTab, ui: &mut egui::Ui) {
        if tab.is_pull_request() {
            pull_request::toolbar_button(tab, ui);
            return;
        }
        for (label, view) in [
            ("All", View::All),
            ("Unstaged", View::Unstaged),
            ("Staged", View::Staged),
            ("Unpushed", View::Unpushed),
        ] {
            let active = !tab.document_mode && tab.view == view;
            let response = ui.add(egui::Button::selectable(active, label));
            let response = if view == View::All {
                response.on_hover_text(
                    "Unpushed commits, staged edits, unstaged edits, and untracked files",
                )
            } else {
                response
            };
            if response.clicked() {
                tab.set_view(view);
            }
        }
    }

    /// Selected file or document path with the actions that apply to it. Always rendered so Copy
    /// and the layout choice stay in one place.
    fn path_row(tab: &mut ReviewTab, ui: &mut egui::Ui, unified: &mut bool) {
        let path = if tab.request.target == OpenTarget::Document {
            Some(tab.request.repository.clone())
        } else {
            tab.selected.as_ref().map(GitPath::display)
        };
        // A tab opened for one file has no diff to lay out.
        let has_layout = tab.has_changes() || !tab.document_mode;
        let separate_layout = ui.available_width() < LAYOUT_ROW_WIDTH;
        let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        let right_to_left = egui::Layout::right_to_left(egui::Align::Center);
        ui.allocate_ui_with_layout(row, right_to_left, |ui| {
            tab.file_buttons(ui);
            if has_layout && !separate_layout {
                Self::layout_buttons(tab, ui, unified);
            }
            // Not justified: only the text itself is clickable and highlighted.
            let path_layout =
                egui::Layout::left_to_right(egui::Align::Center).with_main_align(egui::Align::Min);
            ui.with_layout(path_layout, |ui| {
                if let Some(path) = &path {
                    highlight::highlightable_label(
                        ui,
                        "path",
                        path,
                        egui::RichText::new(path).monospace(),
                    )
                    .on_hover_text("Right-click to copy")
                    .context_menu(|ui| Self::copy_menu(tab, ui, path, None));
                }
            });
        });
        if has_layout && separate_layout {
            ui.allocate_ui_with_layout(row, right_to_left, |ui| {
                Self::layout_buttons(tab, ui, unified);
            });
        }
        ui.separator();
    }

    /// Added right to left, so Side by side appears first. While Preview or Source is shown
    /// neither is highlighted, and a click returns to the diff in that layout.
    fn layout_buttons(tab: &mut ReviewTab, ui: &mut egui::Ui, unified: &mut bool) {
        for (label, value) in [("Unified", true), ("Side by side", false)] {
            if ui
                .add(egui::Button::selectable(
                    !tab.document_mode && *unified == value,
                    label,
                ))
                .on_hover_text(shortcuts::binding_label(
                    "Diff layout for all tabs (Ctrl+Shift+U)",
                ))
                .clicked()
            {
                *unified = value;
                if tab.is_pull_request() && tab.document_mode {
                    // The fetched diff is still current, so the pull request is not fetched again.
                    tab.toggle_pull_request_preview();
                } else {
                    tab.toggle_document(false);
                }
            }
        }
    }

    /// The copy actions of a right-click menu. `path` is what Copy path copies. The comparison
    /// actions copy the shown file's selected comparison: the path row's menu always lists them
    /// (disabled when nothing is loaded), a file row's menu only when that file is shown.
    fn copy_menu(tab: &mut ReviewTab, ui: &mut egui::Ui, path: &str, row: Option<&GitPath>) {
        if ui.button("Copy path").clicked() {
            ui.ctx().copy_text(path.to_owned());
            ui.close();
        }
        let available = !tab.document_mode
            && tab.presentation.as_ref().is_some_and(|p| {
                p.document
                    .document
                    .comparisons
                    .get(tab.comparison)
                    .is_some()
            });
        if row.is_some_and(|row| tab.selected.as_ref() != Some(row))
            || (row.is_some() && !available)
        {
            return;
        }
        ui.separator();
        // A picture has no source text to copy.
        let has_pictures = tab.presentation.as_ref().is_some_and(|presentation| {
            presentation
                .document
                .images
                .get(tab.comparison)
                .is_some_and(|images| !images.is_empty())
        });
        ui.add_enabled_ui(available, |ui| {
            if let Some(presentation) = &mut tab.presentation {
                let comparisons = &presentation.document.document.comparisons;
                if let Some(comparison) = comparisons.get(tab.comparison) {
                    ui.label(format!("Copy comparison: {}", comparison.label));
                }
                if comparisons.len() > 1 {
                    let previous = tab.comparison;
                    for (index, comparison) in comparisons.iter().enumerate() {
                        ui.selectable_value(
                            &mut tab.comparison,
                            index,
                            format!("{} comparison", comparison.label),
                        );
                    }
                    if previous != tab.comparison {
                        presentation.clear_selection();
                    }
                    ui.separator();
                }
            }
            for (label, source) in [("Copy patch", false), ("Copy source", true)] {
                if ui
                    .add_enabled(!(source && has_pictures), egui::Button::new(label))
                    .clicked()
                {
                    tab.copy_comparison(ui.ctx(), source);
                    ui.close();
                }
            }
        });
    }

    fn sidebar(tab: &mut ReviewTab, ui: &mut egui::Ui, theme: bool) {
        let height = ui.available_height();
        let header_height = ui.spacing().interact_size.y + 8.0;
        let panel_height = if tab.request.target == OpenTarget::Document {
            height
        } else if tab.reflog_open {
            (height * 0.4).max(header_height)
        } else {
            header_height
        };
        let panel =
            egui::TopBottomPanel::bottom(egui::Id::new(("reflog-panel", tab.id, tab.reflog_open)));
        let panel = if tab.reflog_open && tab.request.target != OpenTarget::Document {
            panel
                .resizable(true)
                .default_height(panel_height)
                .height_range(header_height..=(height - header_height * 3.0).max(header_height))
        } else {
            panel.exact_height(panel_height.min(height))
        };
        // A pull request's commits are fetched into private refs, so the branch reflog is
        // not about it.
        if !tab.is_pull_request() {
            panel.show_inside(ui, |ui| {
                let response = egui::CollapsingHeader::new("Reflog")
                    .id_salt(("reflog-disclosure", tab.id))
                    .open(Some(tab.reflog_open))
                    .show(ui, |ui| tab.show_reflog(ui, theme));
                if response.header_response.clicked() {
                    tab.toggle_reflog();
                }
            });
        }
        if tab.request.target == OpenTarget::Document {
            return;
        }
        ui.shrink_clip_rect(ui.available_rect_before_wrap());
        ui.add_space(SIDEBAR_TOP_GAP);
        let previous_filter = tab.filter.clone();
        // The tree is taken out of the tab while it draws, so a row's context menu can use the tab.
        let mut tree = std::mem::take(&mut tab.tree);
        let mut filter = std::mem::take(&mut tab.filter);
        let files = Arc::clone(&tab.files);
        let root = tab.root.clone();
        let current = tab.selected.clone();
        let comments = tab.review.threads_per_file();
        let view = TreeView {
            root: &root,
            files: &files,
            selected: current.as_ref(),
            theme,
            comments: Some(&comments),
        };
        let selected = tree.show_with_menu(
            ui,
            view,
            &mut filter,
            Some(&mut |ui: &mut egui::Ui, file: &FileChange| {
                Self::copy_menu(tab, ui, &file.path.display(), Some(&file.path));
            }),
        );
        tab.tree = tree;
        tab.filter = filter;
        if previous_filter != tab.filter {
            tab.visible_files = tab.tree.filtered_files(&tab.filter);
        }
        if let Some(index) = selected {
            tab.select_file(index, false);
        }
    }
}

/// Chevron button drawn with the painter: egui's default fonts have no arrow glyphs.
fn search_arrow(ui: &mut egui::Ui, up: bool, name: &str, hint: &str) -> egui::Response {
    let response = ui
        .add_sized([20.0, 20.0], egui::Button::new(""))
        .on_hover_text(hint);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), name));
    let color = if response.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    let tip = if up { -2.5 } else { 2.5 };
    let center = response.rect.center();
    ui.painter().add(egui::Shape::line(
        vec![
            center + egui::vec2(-4.0, -tip),
            center + egui::vec2(0.0, tip),
            center + egui::vec2(4.0, -tip),
        ],
        egui::Stroke::new(1.4, color),
    ));
    response
}

fn join_worker(worker: JoinHandle<()>) {
    if worker.join().is_err() {
        eprintln!("fastdiff worker: thread panicked during cleanup");
    }
}

fn same_wsl(left: &OpenRequest, right: &OpenRequest) -> bool {
    match (&left.wsl, &right.wsl) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.distribution == right.distribution
                && left.user == right.user
                && left.helper == right.helper
        }
        _ => false,
    }
}

impl eframe::App for Fastdiff {
    fn update(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
        self.benchmark.record_frame(frame.info().cpu_usage);
        self.poll(context);
        self.ensure_fallback_fonts(context);
        self.show(context);
        self.collect_finished_workers(context);
        if !context.will_discard() {
            self.benchmark.frame_ready();
        }
        self.benchmark.tick(context);
    }
}

impl Drop for Fastdiff {
    fn drop(&mut self) {
        for tab in &mut self.tabs {
            if let Some(worker) = tab.worker.take()
                && let Some(thread) = worker.retire()
            {
                self.retired_workers.push(thread);
            }
        }
        self.tabs.clear();
        for worker in self.retired_workers.drain(..) {
            join_worker(worker);
        }
        self.appearance.store.flush();
        self.server.take();
        self.benchmark.finish();
    }
}

/// Verbatim Windows roots (`\\?\C:\...`) bypass `/` normalization, so Git's `/`-separated
/// relative paths must use the native separator.
fn join_document_path(root: &str, relative: &str, separator: char) -> String {
    let relative = if separator == '\\' {
        relative.replace('/', "\\")
    } else {
        relative.to_owned()
    };
    format!(
        "{}{}{}",
        root.trim_end_matches(separator),
        separator,
        relative
    )
}

#[cfg(test)]
mod tests;
