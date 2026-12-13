//! Repository IO, filesystem notifications, and source tokenization stay off the UI thread.
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use fastdiff_cli::{Backend, OpenRequest, OpenTarget};
use fastdiff_core::{
    CancelToken, DiffDocument, FileChange, GitPath, PullRequestInfo, ReflogList, ReflogRequest,
    ReviewThreads, View,
};
use unicode_width::UnicodeWidthChar;

use crate::{
    highlight::{PREVIEW_SUFFIX, Span, highlight, preview_len},
    render::{DisplayLine, make_lines, markdown_images::PreviewImages},
    sidebar::TreeModel,
};

mod cache;
pub(crate) mod image;
mod memory;
mod preview_images;
pub(crate) mod svg;
mod svg_check;
mod watch;
use cache::PreparedCache;
mod reflog;
use preview_images::PreviewJob;
use reflog::ReflogState;

#[cfg(test)]
mod cache_worker_tests;

#[cfg(test)]
mod reflog_tests;

#[cfg(test)]
mod lifecycle_tests;

#[cfg(test)]
pub(crate) mod test_support;

#[cfg(all(test, unix))]
mod recovery_tests;

pub struct PreparedRow {
    pub comparison: usize,
    pub index: usize,
    pub left: Vec<Span>,
    pub right: Vec<Span>,
}

const LONG_LINE_BYTES: usize = 4096;
const CHECKPOINT_CHARACTERS: usize = 256;

#[derive(Clone, Copy, Default)]
pub(crate) struct LineCheckpoint {
    pub row: usize,
    pub byte: usize,
    pub character: usize,
    pub columns: usize,
}

pub struct PreparedDocument {
    pub is_document: bool,
    pub document: DiffDocument,
    pub rows: Vec<PreparedRow>,
    pub context: Vec<bool>,
    pub max_columns: usize,
    pub left_columns: usize,
    pub right_columns: usize,
    pub side_lines: Arc<[DisplayLine]>,
    pub unified_lines: Arc<[DisplayLine]>,
    pub(crate) long_line_checkpoints: Vec<LineCheckpoint>,
    /// Pictures per comparison; empty for a text document.
    pub images: Vec<image::ComparisonImages>,
    /// Some picture could not be read; an explicit refresh (F5) reads it again.
    pub(crate) retry_images: bool,
    pub(crate) image_key: Option<image::ImageKey>,
    /// The document is an SVG file, which draws a picture.
    pub(crate) is_svg: bool,
    /// The picture an SVG file draws, or why it draws none; set once, after the text is shown.
    pub(crate) svg: OnceLock<image::ImageContent>,
    /// Local images of a Markdown file; set once, after the text is already shown.
    pub(crate) preview_images: OnceLock<Arc<PreviewImages>>,
}

impl PreparedDocument {
    pub fn new(document: DiffDocument, cancel: &CancelToken) -> Self {
        let rows: Vec<PreparedRow> = document
            .comparisons
            .iter()
            .enumerate()
            .flat_map(|(comparison, item)| {
                item.rows
                    .iter()
                    .enumerate()
                    .map(move |(index, row)| PreparedRow {
                        comparison,
                        index,
                        left: if cancel.is_cancelled() {
                            Vec::new()
                        } else {
                            highlight(&row.left)
                        },
                        right: if cancel.is_cancelled() {
                            Vec::new()
                        } else {
                            highlight(&row.right)
                        },
                    })
            })
            .collect();
        let (left_columns, right_columns) = rows.iter().fold((0, 0), |(left, right), prepared| {
            let row = &document.comparisons[prepared.comparison].rows[prepared.index];
            (
                left.max(display_columns(&row.left)),
                right.max(display_columns(&row.right)),
            )
        });
        let max_columns = left_columns.max(right_columns);
        let context = rows
            .iter()
            .map(|prepared| {
                document.comparisons[prepared.comparison].rows[prepared.index].kind
                    == fastdiff_core::RowKind::Context
            })
            .collect();
        let mut prepared = Self {
            is_document: false,
            document,
            rows,
            context,
            max_columns,
            left_columns,
            right_columns,
            side_lines: Arc::from([]),
            unified_lines: Arc::from([]),
            long_line_checkpoints: Vec::new(),
            images: Vec::new(),
            retry_images: false,
            image_key: None,
            is_svg: false,
            svg: OnceLock::new(),
            preview_images: OnceLock::new(),
        };
        prepared.side_lines = make_lines(&prepared, false, &Default::default()).into();
        prepared.unified_lines = make_lines(&prepared, true, &Default::default()).into();
        prepared
    }
    /// Builds a full-file document directly: one pass creates the rows, their highlights and the
    /// widest line, without the diff-mode widths and line arrays a general diff needs.
    pub fn from_text(_path: String, text: String, cancel: &CancelToken) -> Self {
        let mut checkpoints = Vec::new();
        let mut right_columns = 0;
        let mut source_rows = Vec::new();
        let mut rows = Vec::new();
        for (index, line) in text.lines().enumerate() {
            rows.push(PreparedRow {
                comparison: 0,
                index,
                left: Vec::new(),
                right: if cancel.is_cancelled() {
                    Vec::new()
                } else {
                    highlight(line)
                },
            });
            right_columns = right_columns.max(line_columns(line, index, cancel, &mut checkpoints));
            source_rows.push(fastdiff_core::DiffRow {
                kind: fastdiff_core::RowKind::Context,
                old_number: None,
                new_number: Some(index + 1),
                left: String::new(),
                right: line.to_owned(),
            });
        }
        let mut prepared = Self {
            is_document: true,
            document: DiffDocument {
                comparisons: vec![fastdiff_core::Comparison {
                    label: "Full file".into(),
                    patch: String::new(),
                    summary: None,
                    images: None,
                    rows: source_rows,
                }],
            },
            context: vec![false; rows.len()],
            rows,
            max_columns: right_columns,
            left_columns: 0,
            right_columns,
            side_lines: Arc::from([]),
            unified_lines: Arc::from([]),
            long_line_checkpoints: if cancel.is_cancelled() {
                Vec::new()
            } else {
                checkpoints
            },
            images: Vec::new(),
            retry_images: false,
            image_key: None,
            is_svg: false,
            svg: OnceLock::new(),
            preview_images: OnceLock::new(),
        };
        prepared.side_lines = make_lines(&prepared, true, &Default::default()).into();
        prepared.unified_lines = Arc::clone(&prepared.side_lines);
        prepared
    }

    /// A full-file document as the worker shows it; `PreviewJob` adds its pictures.
    fn from_file(path: String, text: String, token: &CancelToken) -> Self {
        Self {
            is_svg: svg::is_svg_path(&path),
            ..Self::from_text(path, text, token)
        }
    }

    pub fn has_images(&self) -> bool {
        self.images.iter().any(|images| !images.is_empty())
    }

    pub(crate) fn line_checkpoints(&self, row: usize) -> &[LineCheckpoint] {
        let start = self
            .long_line_checkpoints
            .partition_point(|checkpoint| checkpoint.row < row);
        let count =
            self.long_line_checkpoints[start..].partition_point(|checkpoint| checkpoint.row == row);
        &self.long_line_checkpoints[start..start + count]
    }

    pub(crate) fn line_character_count(&self, row: usize) -> Option<usize> {
        self.line_checkpoints(row)
            .last()
            .map(|checkpoint| checkpoint.character)
    }
}

pub(crate) fn character_columns(character: char) -> usize {
    if character == '\t' {
        4
    } else {
        character.width().unwrap_or(1).max(1)
    }
}

/// Display columns of `line`; a line over `LONG_LINE_BYTES` also appends the checkpoints
/// that let the renderer window it. A cancelled build reports 0 columns.
fn line_columns(
    line: &str,
    row: usize,
    cancel: &CancelToken,
    checkpoints: &mut Vec<LineCheckpoint>,
) -> usize {
    let indexed = line.len() > LONG_LINE_BYTES;
    let mut columns = 0;
    let mut characters = 0;
    for (byte, character) in line.char_indices() {
        if characters % CHECKPOINT_CHARACTERS == 0 {
            if cancel.is_cancelled() {
                return 0;
            }
            if indexed {
                checkpoints.push(LineCheckpoint {
                    row,
                    byte,
                    character: characters,
                    columns,
                });
            }
        }
        columns += character_columns(character);
        characters += 1;
    }
    if indexed {
        checkpoints.push(LineCheckpoint {
            row,
            byte: line.len(),
            character: characters,
            columns,
        });
    }
    columns
}

fn display_columns(text: &str) -> usize {
    let end = preview_len(text);
    let columns: usize = text[..end]
        .chars()
        .map(|character| {
            // egui advances a tab by four monospace spaces (epaint::text::TAB_SIZE).
            if character == '\t' {
                4
            } else {
                character.width().unwrap_or(1)
            }
        })
        .sum();
    columns
        + if end < text.len() {
            PREVIEW_SUFFIX.chars().count()
        } else {
            0
        }
}

#[derive(Default)]
struct PreparedStatus {
    files: Arc<Vec<FileChange>>,
    model: Arc<TreeModel>,
}

impl PreparedStatus {
    fn prepare(&self, files: Vec<FileChange>, token: &CancelToken) -> Option<Self> {
        if token.is_cancelled() {
            return None;
        }
        let equal = files == *self.files;
        let same_paths = equal
            || files
                .iter()
                .map(|file| &file.path)
                .eq(self.files.iter().map(|file| &file.path));
        let model = if same_paths {
            Arc::clone(&self.model)
        } else {
            Arc::new(TreeModel::new(&files))
        };
        let files = if equal {
            Arc::clone(&self.files)
        } else {
            Arc::new(files)
        };
        (!token.is_cancelled()).then_some(Self { files, model })
    }
}

pub(crate) enum Event {
    Ready(String, bool),
    Branch {
        generation: u64,
        branch: Option<String>,
    },
    Reflog {
        generation: u64,
        list: ReflogList,
    },
    ReflogError {
        generation: u64,
        message: String,
    },
    Notice {
        generation: u64,
        message: Option<String>,
    },
    PullRequest {
        generation: u64,
        info: Box<PullRequestInfo>,
    },
    /// Arrives some time after the files; not tied to what is selected.
    ReviewThreads(Box<ReviewThreads>),
    DocumentPath {
        generation: u64,
        path: String,
    },
    Availability {
        generation: u64,
        available: bool,
    },
    Status {
        generation: u64,
        automatic: bool,
        files: Arc<Vec<FileChange>>,
        model: Arc<TreeModel>,
    },
    Diff {
        generation: u64,
        document: Arc<PreparedDocument>,
    },
    /// Cached content shown while the verifying `Diff` is computed; never proof of freshness.
    Provisional {
        generation: u64,
        document: Arc<PreparedDocument>,
    },
    Search {
        generation: u64,
        request_id: u64,
        query: String,
        hits: Vec<usize>,
    },
    Error {
        generation: u64,
        message: String,
    },
}

enum Command {
    Reflog {
        generation: u64,
        enabled: bool,
    },
    ReflogMore {
        generation: u64,
        request: ReflogRequest,
    },
    Document {
        generation: u64,
        path: String,
        view: View,
    },
    /// A file as stored in a commit: the pull request version of a Markdown file.
    CommittedDocument {
        generation: u64,
        commit: String,
        path: GitPath,
    },
    Refresh {
        generation: u64,
        view: View,
    },
    Diff {
        generation: u64,
        view: View,
        file: FileChange,
    },
    Search {
        generation: u64,
        request_id: u64,
        query: String,
    },
}

#[derive(Default)]
struct Pending {
    reflog: Option<Command>,
    work: Option<Command>,
    search: Option<Command>,
}

struct Shared {
    pending: Mutex<Pending>,
    events: Mutex<VecDeque<Event>>,
    active: Mutex<CancelToken>,
    /// Review threads or preview images are loading: any request goes first and they start over afterwards.
    yielding: AtomicBool,
    latest_search_id: AtomicU64,
    foreground: AtomicBool,
    stopped: AtomicBool,
    dirty: AtomicBool,
    initialized: AtomicBool,
}

pub struct Worker {
    wake: SyncSender<()>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    #[cfg(test)]
    pub(crate) fn test_with_thread(thread: JoinHandle<()>) -> (Self, CancelToken) {
        let (wake, _) = mpsc::sync_channel(1);
        let token = CancelToken::default();
        let shared = Arc::new(Shared {
            pending: Mutex::new(Pending::default()),
            events: Mutex::new(VecDeque::new()),
            active: Mutex::new(token.clone()),
            yielding: AtomicBool::new(false),
            latest_search_id: AtomicU64::new(0),
            foreground: AtomicBool::new(true),
            stopped: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            initialized: AtomicBool::new(false),
        });
        (
            Self {
                wake,
                shared,
                thread: Some(thread),
            },
            token,
        )
    }

    pub fn spawn(request: OpenRequest, context: egui::Context) -> Self {
        let (wake, receiver) = mpsc::sync_channel(1);
        let _ = wake.try_send(());
        let shared = Arc::new(Shared {
            pending: Mutex::new(Pending::default()),
            events: Mutex::new(VecDeque::new()),
            active: Mutex::new(CancelToken::default()),
            yielding: AtomicBool::new(false),
            latest_search_id: AtomicU64::new(0),
            foreground: AtomicBool::new(true),
            stopped: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            initialized: AtomicBool::new(false),
        });
        let thread_shared = Arc::clone(&shared);
        let thread_wake = wake.clone();
        let worker_thread = thread::spawn(move || {
            run(request, receiver, thread_wake, context, thread_shared);
        });
        Self {
            wake,
            shared,
            thread: Some(worker_thread),
        }
    }

    fn cancel(&self) {
        if let Ok(active) = self.shared.active.lock() {
            active.cancel();
        }
    }

    fn stop(&self) {
        self.shared.stopped.store(true, Ordering::Release);
        self.cancel();
        let _ = self.wake.try_send(());
    }

    pub(crate) fn retire(mut self) -> Option<JoinHandle<()>> {
        self.stop();
        self.thread.take()
    }

    pub fn set_foreground(&self, foreground: bool) {
        if self.shared.foreground.swap(foreground, Ordering::AcqRel) == foreground {
            return;
        }
        if !foreground && self.shared.initialized.load(Ordering::Acquire) {
            self.cancel();
        }
        let _ = self.wake.try_send(());
    }

    pub fn refresh(&self, generation: u64, view: View) {
        self.submit(Command::Refresh { generation, view });
    }

    pub fn reflog(&self, generation: u64, enabled: bool) {
        self.submit(Command::Reflog {
            generation,
            enabled,
        });
    }

    pub fn reflog_more(&self, generation: u64, request: ReflogRequest) {
        self.submit(Command::ReflogMore {
            generation,
            request,
        });
    }

    pub fn diff(&self, generation: u64, view: View, file: FileChange) {
        self.submit(Command::Diff {
            generation,
            view,
            file,
        });
    }

    pub fn document(&self, generation: u64, path: String, view: View) {
        self.submit(Command::Document {
            generation,
            path,
            view,
        });
    }

    pub fn committed_document(&self, generation: u64, commit: String, path: GitPath) {
        self.submit(Command::CommittedDocument {
            generation,
            commit,
            path,
        });
    }

    pub fn search(&self, generation: u64, request_id: u64, query: String) {
        self.submit(Command::Search {
            generation,
            request_id,
            query,
        });
    }

    fn submit(&self, command: Command) {
        if let Ok(mut pending) = self.shared.pending.lock() {
            if self.shared.yielding.load(Ordering::Acquire) {
                self.cancel();
            }
            if matches!(command, Command::Reflog { .. }) {
                pending.reflog = Some(command);
            } else if matches!(command, Command::ReflogMore { .. }) {
                if pending.reflog.is_none() {
                    pending.reflog = Some(command);
                }
            } else if let Command::Search { request_id, .. } = &command {
                self.shared
                    .latest_search_id
                    .store(*request_id, Ordering::Release);
                pending.search = Some(command);
            } else {
                if self.shared.initialized.load(Ordering::Acquire) {
                    self.cancel();
                }
                pending.work = Some(command);
                pending.search = None;
            }
        }
        let _ = self.wake.try_send(());
    }

    pub(crate) fn drain_events(&self) -> Vec<Event> {
        self.shared
            .events
            .lock()
            .map(|mut events| events.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.thread.take()
            && worker.join().is_err()
        {
            eprintln!("fastdiff worker: thread panicked during shutdown");
        }
    }
}

/// Latest point at which a deferred watcher is built when no diff was requested.
const WATCHER_DEFER_LIMIT: Duration = Duration::from_millis(1500);

/// How long the worker stays free for the first diff before it loads review threads.
const REVIEW_THREADS_DELAY: Duration = Duration::from_millis(200);

/// A deferred watcher is built once the first diff is shown, or at the deadline (counted from
/// the first published status) when none is.
fn watcher_due(
    deferred: bool,
    first_diff_shown: bool,
    now: Instant,
    deadline: Option<Instant>,
) -> bool {
    deferred && (first_diff_shown || deadline.is_some_and(|at| now >= at))
}

/// How often a standalone document refreshes its branch and Git status on a plain timer tick.
const DOCUMENT_GIT_POLL: Duration = Duration::from_secs(10);

/// A document shows neither the branch list nor the changed files, and switching to a Git view
/// refreshes both, so on a plain timer tick it only re-reads its file. Git runs while a
/// request, explicit refresh or filesystem event is still owed a published status (a cancelled
/// or failed poll stays owed), and otherwise on the slower interval that still covers a
/// filesystem that raises no events.
fn git_poll_due(document_open: bool, owed: bool, now: Instant, next_git_poll: Instant) -> bool {
    !document_open || owed || now >= next_git_poll
}

fn run(
    request: OpenRequest,
    receiver: Receiver<()>,
    wake: SyncSender<()>,
    context: egui::Context,
    shared: Arc<Shared>,
) {
    run_with_discovery(
        request,
        receiver,
        wake,
        context,
        shared,
        Backend::discover_with_cancel,
    );
}

fn run_with_discovery(
    request: OpenRequest,
    receiver: Receiver<()>,
    wake: SyncSender<()>,
    context: egui::Context,
    shared: Arc<Shared>,
    mut discover: impl FnMut(&OpenRequest, &CancelToken) -> fastdiff_cli::Result<Backend>,
) {
    let Some(startup_cancel) = activate(&shared) else {
        return;
    };
    let mut backend = match discover(&request, &startup_cancel) {
        Ok(backend) => backend,
        Err(error) => {
            emit(
                &shared,
                &context,
                Event::Error {
                    generation: 0,
                    message: error.to_string(),
                },
            );
            return;
        }
    };
    shared.initialized.store(true, Ordering::Release);
    emit(
        &shared,
        &context,
        Event::Ready(backend.root().to_owned(), backend.has_repository()),
    );
    let mut document_path =
        (request.target == OpenTarget::Document).then(|| request.repository.clone());
    // Building the watcher costs hundreds of milliseconds on Windows (it resolves the Git
    // metadata paths and registers the whole repository) and nothing needs it before the first
    // content is shown, so every native target creates it afterwards. The 2 s poll covers the
    // gap, and a document is re-read as soon as the watcher exists (see below).
    // A pull request is fetched on open and on refresh only, and has no working tree to watch.
    let pull_request = request.pull_request.clone();
    let mut watcher_deferred = request.wsl.is_none() && pull_request.is_none();
    let mut watcher_deadline: Option<Instant> = None;
    let mut first_diff_shown = false;
    let mut watcher: Option<watch::WatchCoverage> = None;
    let mut generation = 0;
    let mut view = if pull_request.is_some() {
        View::PullRequest
    } else {
        request.view
    };
    let mut next_poll = Instant::now();
    let mut next_git_poll = Instant::now();
    let mut git_owed = true;
    let mut explicit_refresh = true;
    let mut dirty: Option<Instant> = None;
    let mut watch_dirty: Option<Instant> = None;
    let mut was_foreground = true;
    let mut current_document: Option<Arc<PreparedDocument>> = None;
    let mut current_status = PreparedStatus::default();
    let mut prepared_cache = PreparedCache::default();
    let mut reflog = ReflogState::default();
    let mut next_reflog_poll = Instant::now();
    let mut review_threads_due: Option<Instant> = None;
    let mut preview: Option<PreviewJob> = None;
    // An explicit request reads the images of a document again, also when its text is unchanged.
    let mut reload_images = false;
    while !shared.stopped.load(Ordering::Acquire) {
        if shared.foreground.load(Ordering::Acquire) {
            let _ = receiver.recv_timeout(Duration::from_millis(50));
        } else {
            let _ = receiver.recv();
        }
        if shared.stopped.load(Ordering::Acquire) {
            break;
        }
        if !shared.foreground.load(Ordering::Acquire) {
            was_foreground = false;
            continue;
        }
        if !was_foreground {
            was_foreground = true;
            if let Some(watcher) = &mut watcher
                && let Some(token) = activate(&shared)
            {
                report_watch_diagnostics(watcher.rebuild(&token));
            }
        }
        if watcher
            .as_ref()
            .is_some_and(watch::WatchCoverage::take_received)
        {
            watch_dirty = Some(Instant::now() + Duration::from_millis(250));
        }
        if shared.dirty.swap(false, Ordering::AcqRel) {
            dirty = Some(Instant::now() + Duration::from_millis(250));
        }
        let job = shared
            .pending
            .lock()
            .ok()
            .and_then(|mut pending| take_pending_job(&shared, &mut pending));
        if backend.needs_reconnect()
            && let Some((
                Command::Refresh {
                    generation: requested,
                    ..
                }
                | Command::Document {
                    generation: requested,
                    ..
                }
                | Command::CommittedDocument {
                    generation: requested,
                    ..
                },
                token,
            )) = &job
        {
            if token.is_cancelled() {
                continue;
            }
            match discover(&request, token) {
                Ok(reconnected) if !token.is_cancelled() => {
                    drop(std::mem::replace(&mut backend, reconnected));
                    current_document = None;
                    current_status = PreparedStatus::default();
                    prepared_cache = PreparedCache::default();
                    if let Some(reflog_generation) = reflog.generation {
                        reflog.open(reflog_generation, true);
                    }
                    next_reflog_poll = Instant::now();
                    if token.is_cancelled() {
                        continue;
                    }
                }
                Err(error) if !token.is_cancelled() => {
                    emit(
                        &shared,
                        &context,
                        Event::Error {
                            generation: *requested,
                            message: error.to_string(),
                        },
                    );
                    continue;
                }
                _ => continue,
            }
        }
        match job {
            Some((
                Command::Reflog {
                    generation: requested,
                    enabled,
                },
                _,
            )) => {
                reflog.open(requested, enabled);
                next_reflog_poll = Instant::now();
            }
            Some((
                Command::ReflogMore {
                    generation,
                    request,
                },
                _,
            )) => {
                reflog.more(generation, request);
            }
            Some((
                Command::Document {
                    generation: requested,
                    path,
                    view: requested_view,
                },
                token,
            )) => {
                generation = requested;
                document_path = Some(path);
                reload_images = true;
                if let Some(watcher) = &mut watcher {
                    report_watch_diagnostics(
                        watcher.update_document(document_path.as_deref(), &token),
                    );
                }
                view = requested_view;
                explicit_refresh = true;
                next_poll = Instant::now();
            }

            Some((
                Command::CommittedDocument {
                    generation: requested,
                    commit,
                    path,
                },
                token,
            )) => {
                generation = requested;
                document_path = None;
                if let Some(watcher) = &mut watcher {
                    report_watch_diagnostics(watcher.update_document(None, &token));
                }
                match backend.committed_document(&commit, &path, &token) {
                    Ok(text) if !token.is_cancelled() => {
                        let path = text.path.clone();
                        let document =
                            Arc::new(PreparedDocument::from_file(text.path, text.text, &token));
                        if token.is_cancelled() {
                            continue;
                        }
                        preview =
                            PreviewJob::new(&document, &path, Some(commit), request.wsl.is_some());
                        current_document = Some(Arc::clone(&document));
                        emit(
                            &shared,
                            &context,
                            Event::Diff {
                                generation,
                                document,
                            },
                        );
                        first_diff_shown = true;
                    }
                    Err(error) if !token.is_cancelled() => emit(
                        &shared,
                        &context,
                        Event::Error {
                            generation,
                            message: error.to_string(),
                        },
                    ),
                    _ => {}
                }
            }
            Some((
                Command::Refresh {
                    generation: requested,
                    view: requested_view,
                },
                token,
            )) => {
                generation = requested;
                view = requested_view;
                explicit_refresh = true;
                document_path = None;
                if let Some(watcher) = &mut watcher {
                    report_watch_diagnostics(watcher.update_document(None, &token));
                    report_watch_diagnostics(watcher.rebuild(&token));
                }
                if current_document
                    .as_ref()
                    .is_some_and(|document| document.is_document || document.retry_images)
                {
                    current_document = None;
                }
                if let Some(reflog_generation) = reflog.generation {
                    reflog.open(reflog_generation, true);
                }
                next_poll = Instant::now();
            }
            Some((
                Command::Diff {
                    generation: requested,
                    view: requested_view,
                    file,
                },
                token,
            )) => {
                generation = requested;
                view = requested_view;
                document_path = None;
                if let Some(watcher) = &mut watcher {
                    report_watch_diagnostics(watcher.update_document(None, &token));
                }
                // Stale-while-revalidate: show the last prepared result for this file at once.
                // The verified `Diff` below replaces it, or confirms it with the same Arc.
                if let Some(cached) = prepared_cache.peek(view, &file, &token)
                    && !current_document
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &cached))
                {
                    // Dropped after the lock is released, like every other retired event.
                    let retired = if let Ok(_active) = shared.active.lock()
                        && !token.is_cancelled()
                    {
                        queue_event(
                            &shared,
                            &context,
                            Event::Provisional {
                                generation,
                                document: cached,
                            },
                        )
                    } else {
                        None
                    };
                    drop(retired);
                }
                let availability_error = match backend.document_exists(&file.path, &token) {
                    Ok(available) => {
                        emit(
                            &shared,
                            &context,
                            Event::Availability {
                                generation,
                                available,
                            },
                        );
                        None
                    }
                    Err(error) if !token.is_cancelled() => {
                        emit(
                            &shared,
                            &context,
                            Event::Availability {
                                generation,
                                available: false,
                            },
                        );
                        Some(error.to_string())
                    }
                    _ => continue,
                };
                if token.is_cancelled() || backend.needs_reconnect() {
                    if let Some(message) = availability_error
                        && !token.is_cancelled()
                    {
                        emit(
                            &shared,
                            &context,
                            Event::Error {
                                generation,
                                message,
                            },
                        );
                    }
                    continue;
                }
                match backend.diff(&file, view, &token) {
                    Ok(document) if !token.is_cancelled() => {
                        let document = if let Some(current) = &current_document
                            && !current.is_document
                            && current.document == document
                            && !token.is_cancelled()
                        {
                            Arc::clone(current)
                        } else if document.comparisons.iter().any(|c| c.images.is_some()) {
                            // Pictures are fetched and decoded here; they never enter the cache.
                            match image::prepare_diff(&backend, document, &context, &token) {
                                Some(prepared) => Arc::new(prepared),
                                None => continue,
                            }
                        } else if let Some(cached) =
                            prepared_cache.get(view, &file, &document, &token)
                        {
                            cached
                        } else {
                            if token.is_cancelled() {
                                continue;
                            }
                            Arc::new(PreparedDocument::new(document, &token))
                        };
                        let candidate =
                            prepared_cache.candidate(view, &file, Arc::clone(&document), &token);
                        let mut retired = Vec::new();
                        let mut previous = None;
                        let mut retired_event = None;
                        // Serialize only admission and publication with cancellation.
                        if let Ok(_active) = shared.active.lock()
                            && !token.is_cancelled()
                        {
                            retired = prepared_cache.admit(candidate, &token);
                            previous = current_document.replace(Arc::clone(&document));
                            retired_event = queue_event(
                                &shared,
                                &context,
                                Event::Diff {
                                    generation,
                                    document,
                                },
                            );
                        }
                        drop((retired, previous, retired_event));
                    }
                    Err(error) if !token.is_cancelled() => emit(
                        &shared,
                        &context,
                        Event::Error {
                            generation,
                            message: error.to_string(),
                        },
                    ),
                    _ => {}
                }
                if let Some(message) = availability_error {
                    emit(
                        &shared,
                        &context,
                        Event::Error {
                            generation,
                            message,
                        },
                    );
                }
                first_diff_shown |= !token.is_cancelled();
            }
            Some((
                Command::Search {
                    generation: requested,
                    request_id,
                    query,
                },
                token,
            )) => {
                if let Some(hits) = search_document(current_document.as_deref(), &query, || {
                    search_current(&shared, &token, request_id)
                }) {
                    publish_search(
                        &shared, &context, &token, requested, request_id, query, hits,
                    );
                }
            }
            None => {}
        }
        if shared.stopped.load(Ordering::Acquire) {
            break;
        }
        if backend.needs_reconnect() {
            continue;
        }
        preview = preview.filter(|job| job.is_for(current_document.as_ref()));
        if let Some(job) = &mut preview
            && let Some(token) = activate_yielding(&shared)
        {
            let finished = job.step(&backend, &context, &token);
            shared.yielding.store(false, Ordering::Release);
            if finished {
                preview = None;
            } else {
                // The next image follows at once instead of after the usual wait.
                let _ = wake.try_send(());
            }
            if backend.needs_reconnect() {
                continue;
            }
        }
        if watcher_due(
            watcher_deferred,
            first_diff_shown,
            Instant::now(),
            watcher_deadline,
        ) && shared.pending.lock().is_ok_and(|pending| {
            pending.work.is_none() && pending.reflog.is_none() && pending.search.is_none()
        }) && let Some(token) = activate(&shared)
        {
            // A request that arrives mid-build cancels the token; keep deferring and retry.
            if let Some(mut created) = watch::WatchCoverage::new_unless_cancelled(
                &backend,
                document_path.as_deref(),
                wake.clone(),
                &token,
            ) {
                report_watch_diagnostics(created.take_diagnostics());
                watcher = Some(created);
                watcher_deferred = false;
                // An edit made before the watcher was registered raised no event. Re-reading the
                // document now bounds its staleness by the build time instead of the 2 s poll.
                if document_path.is_some() {
                    next_poll = Instant::now();
                }
            }
        }
        if watch_dirty.is_some_and(|at| Instant::now() >= at)
            && let Some(token) = activate(&shared)
            && let Some(watcher) = &mut watcher
        {
            watch_dirty = None;
            let change = watcher.take_pending(&token);
            report_watch_diagnostics(change.diagnostics);
            if change.rebuild {
                report_watch_diagnostics(watcher.rebuild(&token));
            }
            if change.relevant || token.is_cancelled() {
                dirty = Some(Instant::now());
            }
        }
        if reflog.generation.is_some()
            && (reflog.request.is_some()
                || Instant::now() >= next_reflog_poll
                || dirty.is_some_and(|at| Instant::now() >= at))
        {
            let token = shared.pending.lock().ok().and_then(|pending| {
                if pending.work.is_some() || pending.reflog.is_some() {
                    None
                } else {
                    activate(&shared)
                }
            });
            if let Some(token) = token {
                if reflog.poll(&backend, &shared, &context, &token) {
                    next_reflog_poll = Instant::now() + Duration::from_secs(2);
                }
                if token.is_cancelled() || backend.needs_reconnect() {
                    continue;
                }
            }
        }
        if backend.needs_reconnect() {
            continue;
        }
        if let Some(spec) = &pull_request
            && review_threads_due.is_some_and(|at| Instant::now() >= at)
            && let Some(token) = activate_yielding(&shared)
        {
            let result = backend.review_threads(spec, &token);
            shared.yielding.store(false, Ordering::Release);
            if token.is_cancelled() {
                review_threads_due = Some(Instant::now() + REVIEW_THREADS_DELAY);
                continue;
            }
            review_threads_due = None;
            let review = result.unwrap_or_else(|error| ReviewThreads {
                unavailable: Some(error.to_string()),
                ..ReviewThreads::default()
            });
            emit(&shared, &context, Event::ReviewThreads(Box::new(review)));
            if backend.needs_reconnect() {
                continue;
            }
        }
        if Instant::now() >= next_poll || dirty.is_some_and(|at| Instant::now() >= at) {
            let now = Instant::now();
            git_owed |= explicit_refresh || dirty.is_some_and(|at| now >= at);
            let git_due = if pull_request.is_some() {
                explicit_refresh
            } else {
                git_poll_due(document_path.is_some(), git_owed, now, next_git_poll)
            };
            dirty = None;
            next_poll = now + Duration::from_secs(2);
            let token = shared.pending.lock().ok().and_then(|pending| {
                if pending.work.is_some() {
                    None
                } else {
                    activate(&shared)
                }
            });
            let Some(token) = token else {
                continue;
            };
            if git_due && backend.has_repository() && pull_request.is_none() {
                match backend.current_branch(&token) {
                    Ok(branch) if !token.is_cancelled() => {
                        emit(&shared, &context, Event::Branch { generation, branch })
                    }
                    Err(error) if !token.is_cancelled() => emit(
                        &shared,
                        &context,
                        Event::Error {
                            generation,
                            message: error.to_string(),
                        },
                    ),
                    _ => continue,
                }
                if token.is_cancelled() || backend.needs_reconnect() {
                    continue;
                }
            }
            if let Some(path) = &document_path {
                // A document that cannot be read still gets its watcher, so a file that appears
                // later is noticed by events and not only by the poll.
                watcher_deadline.get_or_insert_with(|| Instant::now() + WATCHER_DEFER_LIMIT);
                if fastdiff_core::is_image_path(path) {
                    first_diff_shown |= image::poll_document(
                        &backend,
                        path,
                        generation,
                        &shared,
                        &context,
                        &token,
                        &mut current_document,
                    );
                } else {
                    match backend.document(path, &token) {
                        Ok(text) if !token.is_cancelled() => {
                            emit(
                                &shared,
                                &context,
                                Event::Availability {
                                    generation,
                                    available: true,
                                },
                            );
                            emit(
                                &shared,
                                &context,
                                Event::DocumentPath {
                                    generation,
                                    path: text.path.clone(),
                                },
                            );
                            let path = text.path.clone();
                            let mut is_new = false;
                            let document = if let Some(current) = &current_document
                                && current.is_document
                                && current.is_svg == svg::is_svg_path(&path)
                                && !(reload_images && current.preview_images.get().is_some())
                                && current.image_key.is_none()
                                && current.document.comparisons[0]
                                    .rows
                                    .iter()
                                    .map(|row| row.right.as_str())
                                    .eq(text.text.lines())
                            {
                                Arc::clone(current)
                            } else {
                                let large = text.text.len() >= memory::TRIM_THRESHOLD_BYTES;
                                is_new = true;
                                let prepared =
                                    PreparedDocument::from_file(text.path, text.text, &token);
                                if large {
                                    memory::release_freed_memory();
                                }
                                Arc::new(prepared)
                            };
                            if token.is_cancelled() {
                                continue;
                            }
                            reload_images = false;
                            if is_new {
                                preview =
                                    PreviewJob::new(&document, &path, None, request.wsl.is_some());
                            }
                            current_document = Some(Arc::clone(&document));
                            emit(
                                &shared,
                                &context,
                                Event::Diff {
                                    generation,
                                    document,
                                },
                            );
                            first_diff_shown = true;
                        }
                        Err(error) if !token.is_cancelled() => emit(
                            &shared,
                            &context,
                            Event::Error {
                                generation,
                                message: error.to_string(),
                            },
                        ),
                        _ => {}
                    }
                }
                if token.is_cancelled() || backend.needs_reconnect() {
                    continue;
                }
            }
            if !git_due || !backend.has_repository() {
                continue;
            }
            let status = match &pull_request {
                Some(spec) => backend.pull_request(spec, &token).map(|status| {
                    let info = Event::PullRequest {
                        generation,
                        info: Box::new(status.info),
                    };
                    (status.files, status.notice, Some(info))
                }),
                None => backend
                    .status_with_notice(view, &token)
                    .map(|(files, notice)| (files, notice, None)),
            };
            match status {
                Ok((files, message, info)) if !token.is_cancelled() => {
                    let Some(status) = current_status.prepare(files, &token) else {
                        continue;
                    };
                    let obsolete = prepared_cache.obsolete(view, &status.files, &token);
                    let mut retired = Vec::new();
                    let mut previous = None;
                    let mut retired_events = [None, None, None];
                    if let Ok(_active) = shared.active.lock()
                        && !token.is_cancelled()
                    {
                        retired = prepared_cache.remove_obsolete(&obsolete);
                        retired_events[2] =
                            info.and_then(|info| queue_event(&shared, &context, info));
                        retired_events[0] = queue_event(
                            &shared,
                            &context,
                            Event::Notice {
                                generation,
                                message,
                            },
                        );
                        previous = Some(std::mem::replace(&mut current_status, status));
                        retired_events[1] = queue_event(
                            &shared,
                            &context,
                            Event::Status {
                                generation,
                                automatic: !explicit_refresh,
                                files: Arc::clone(&current_status.files),
                                model: Arc::clone(&current_status.model),
                            },
                        );
                        explicit_refresh = false;
                        if pull_request.is_some() {
                            review_threads_due = Some(Instant::now() + REVIEW_THREADS_DELAY);
                        }
                        git_owed = false;
                        next_git_poll = Instant::now() + DOCUMENT_GIT_POLL;
                        watcher_deadline
                            .get_or_insert_with(|| Instant::now() + WATCHER_DEFER_LIMIT);
                    }
                    drop((retired, previous, retired_events));
                }
                Err(error) if !token.is_cancelled() => {
                    // A failed pull request fetch is not retried until the next explicit refresh.
                    if pull_request.is_some() {
                        explicit_refresh = false;
                    }
                    emit(
                        &shared,
                        &context,
                        Event::Error {
                            generation,
                            message: error.to_string(),
                        },
                    );
                }
                _ => {}
            }
        }
    }
}

fn search_document(
    document: Option<&PreparedDocument>,
    query: &str,
    mut current: impl FnMut() -> bool,
) -> Option<Vec<usize>> {
    let needle = query.to_lowercase();
    let mut hits = Vec::new();
    if !needle.is_empty()
        && let Some(document) = document
    {
        for (index, prepared) in document.rows.iter().enumerate() {
            if !current() {
                return None;
            }
            let row = &document.document.comparisons[prepared.comparison].rows[prepared.index];
            let matches = if row.left.to_lowercase().contains(&needle) {
                true
            } else {
                if !current() {
                    return None;
                }
                row.right.to_lowercase().contains(&needle)
            };
            if matches {
                hits.push(index);
            }
        }
    }
    current().then_some(hits)
}

fn search_current(shared: &Shared, token: &CancelToken, request_id: u64) -> bool {
    !token.is_cancelled()
        && shared.latest_search_id.load(Ordering::Acquire) == request_id
        && !shared.stopped.load(Ordering::Acquire)
        && shared.foreground.load(Ordering::Acquire)
}

fn publish_search(
    shared: &Shared,
    context: &egui::Context,
    token: &CancelToken,
    generation: u64,
    request_id: u64,
    query: String,
    hits: Vec<usize>,
) {
    // A newer submission cannot race the final check and event enqueue.
    let retired = if let Ok(_pending) = shared.pending.lock()
        && search_current(shared, token, request_id)
    {
        queue_event(
            shared,
            context,
            Event::Search {
                generation,
                request_id,
                query,
                hits,
            },
        )
    } else {
        None
    };
    drop(retired);
}

/// Selects the next queued command under the `pending` lock (lock order: pending, then active).
/// Activation precedes dequeue, so a deactivation observed there leaves the command queued.
fn take_pending_job(shared: &Shared, pending: &mut Pending) -> Option<(Command, CancelToken)> {
    if pending.reflog.is_none() && pending.work.is_none() && pending.search.is_none() {
        return None;
    }
    let token = activate(shared)?;
    let command = pending
        .reflog
        .take()
        .or_else(|| pending.work.take())
        .or_else(|| pending.search.take())?;
    Some((command, token))
}

fn activate(shared: &Shared) -> Option<CancelToken> {
    let token = CancelToken::default();
    let mut current = shared.active.lock().ok()?;
    if shared.stopped.load(Ordering::Acquire)
        || (shared.initialized.load(Ordering::Acquire)
            && !shared.foreground.load(Ordering::Acquire))
    {
        return None;
    }
    *current = token.clone();
    Some(token)
}

/// A token that any new request cancels, or `None` while one is waiting (lock order: pending,
/// then active).
fn activate_yielding(shared: &Shared) -> Option<CancelToken> {
    let pending = shared.pending.lock().ok()?;
    if pending.work.is_some() || pending.reflog.is_some() || pending.search.is_some() {
        return None;
    }
    let token = activate(shared)?;
    shared.yielding.store(true, Ordering::Release);
    Some(token)
}

fn emit(shared: &Shared, context: &egui::Context, event: Event) {
    drop(queue_event(shared, context, event));
}

fn queue_event(shared: &Shared, context: &egui::Context, event: Event) -> Option<Event> {
    let retired = if let Ok(mut events) = shared.events.lock() {
        let duplicate_error = if let Event::ReflogError { generation, .. } = &event {
            events.iter().position(|queued| {
                matches!(queued, Event::ReflogError { generation: queued_generation, .. }
                    if generation == queued_generation)
            })
        } else {
            None
        };
        let retired = if let Some(index) = duplicate_error {
            events.remove(index)
        } else if events.len() >= 16 {
            // Reflog pages and review threads are sent once, so they must survive ordinary
            // polling until the UI drains them.
            let index = events
                .iter()
                .position(|queued| {
                    !matches!(
                        queued,
                        Event::Reflog { .. } | Event::ReflogError { .. } | Event::ReviewThreads(_)
                    )
                })
                .unwrap_or(0);
            events.remove(index)
        } else {
            None
        };
        events.push_back(event);
        retired
    } else {
        Some(event)
    };
    context.request_repaint();
    retired
}

fn report_watch_diagnostics(messages: Vec<String>) {
    for message in messages {
        eprintln!("fastdiff watcher: {message}");
    }
}

#[cfg(test)]
mod search_tests;

#[cfg(test)]
mod document_tests;

#[cfg(test)]
mod document_watch_tests;

#[cfg(test)]
mod tests {
    use super::test_support::{
        EventProgress, event_progress, reflog_progress, wait_event, wait_events_until, wait_reflog,
        wait_status,
    };
    use super::*;

    fn status_file(path: &[u8]) -> FileChange {
        FileChange {
            path: fastdiff_core::GitPath(path.to_vec()),
            old_path: None,
            staged: false,
            unstaged: true,
            untracked: false,
            conflict: false,
            status: "M".into(),
            committed: None,
        }
    }

    #[test]
    fn prepared_status_reuses_equal_files_and_metadata_only_models() {
        let token = CancelToken::default();
        let first = PreparedStatus::default()
            .prepare(
                vec![status_file(b"a/item.rs"), status_file(b"b/item.rs")],
                &token,
            )
            .unwrap();
        let equal = first.prepare(first.files.as_ref().clone(), &token).unwrap();
        assert!(Arc::ptr_eq(&first.files, &equal.files));
        assert!(Arc::ptr_eq(&first.model, &equal.model));
        let mut metadata = first.files.as_ref().clone();
        metadata[0].staged = true;
        metadata[0].old_path = Some(fastdiff_core::GitPath(b"old.rs".to_vec()));
        let changed = equal.prepare(metadata, &token).unwrap();
        assert!(!Arc::ptr_eq(&equal.files, &changed.files));
        assert!(Arc::ptr_eq(&equal.model, &changed.model));
        assert!(changed.files[0].staged);
    }

    #[test]
    fn prepared_status_rebuilds_for_order_additions_removals_and_raw_paths() {
        let token = CancelToken::default();
        let mut previous = PreparedStatus::default();
        for paths in [
            vec![b"a/item.rs".as_slice(), b"b/\xff.rs".as_slice()],
            vec![b"b/\xff.rs".as_slice(), b"a/item.rs".as_slice()],
            vec![
                b"b/\xff.rs".as_slice(),
                b"a/item.rs".as_slice(),
                b"new.rs".as_slice(),
            ],
            vec![b"b/\xfe.rs".as_slice()],
            vec![],
        ] {
            let next = previous
                .prepare(paths.iter().map(|path| status_file(path)).collect(), &token)
                .unwrap();
            assert!(!Arc::ptr_eq(&previous.model, &next.model));
            assert_eq!(next.model.file_paths, paths);
            previous = next;
        }
    }

    #[test]
    fn cancelled_status_does_not_prepare_a_snapshot() {
        let previous = PreparedStatus::default();
        let token = CancelToken::default();
        token.cancel();
        assert!(
            previous
                .prepare(vec![status_file(b"item.rs")], &token)
                .is_none()
        );
        assert!(previous.files.is_empty());
        assert!(previous.model.file_paths.is_empty());
    }
    use std::process::Command as ProcessCommand;

    #[test]
    fn tabbed_source_lines_have_their_full_visual_scroll_width() {
        let source = format!("{}{}", "\t".repeat(20), "x".repeat(20));
        let document = DiffDocument {
            comparisons: vec![fastdiff_core::Comparison {
                label: "Unstaged".into(),
                patch: String::new(),
                summary: None,
                images: None,
                rows: vec![fastdiff_core::DiffRow {
                    kind: fastdiff_core::RowKind::Addition,
                    old_number: None,
                    new_number: Some(1),
                    left: String::new(),
                    right: source.clone(),
                }],
            }],
        };
        let prepared = PreparedDocument::new(document, &CancelToken::default());
        assert_eq!(prepared.max_columns, 100);
        assert_eq!(prepared.left_columns, 0);
        assert_eq!(prepared.right_columns, 100);
        assert_eq!(prepared.document.comparisons[0].rows[0].right, source);
    }

    #[test]
    fn visual_columns_include_wide_unicode_and_long_line_notice() {
        assert_eq!(display_columns("漢字\tx"), 9);
        let line = "x".repeat(crate::highlight::MAX_PREVIEW_BYTES + 1);
        assert_eq!(
            display_columns(&line),
            crate::highlight::MAX_PREVIEW_BYTES + PREVIEW_SUFFIX.chars().count()
        );
    }

    #[test]
    fn reflog_refresh_branch_changes_alongside_file_loading() {
        let directory = tempfile::tempdir().unwrap();
        assert!(
            ProcessCommand::new("git")
                .args(["init", "-q", "-b", "first"])
                .current_dir(directory.path())
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(directory.path().join("notes.txt"), "needle\n").unwrap();
        let worker = Worker::spawn(
            OpenRequest {
                target: OpenTarget::Repository,
                repository: directory.path().to_string_lossy().into_owned(),
                file: None,
                view: View::All,
                wsl: None,
                theme: false,
                color_theme: None,
                pull_request: None,
            },
            egui::Context::default(),
        );
        worker.reflog(1, true);
        let list = wait_reflog(&worker, 1);
        assert_eq!(list.branch.as_deref(), Some("first"));
        assert!(list.entries.is_empty());
        assert!(
            ProcessCommand::new("git")
                .args(["symbolic-ref", "HEAD", "refs/heads/second"])
                .current_dir(directory.path())
                .status()
                .unwrap()
                .success()
        );
        worker.reflog(2, true);
        assert_eq!(wait_reflog(&worker, 2).branch.as_deref(), Some("second"));

        assert!(
            ProcessCommand::new("git")
                .args(["symbolic-ref", "HEAD", "refs/heads/third"])
                .current_dir(directory.path())
                .status()
                .unwrap()
                .success()
        );
        wait_events_until(&worker, "reflog generation 2 branch third", |event| {
            if matches!(event, Event::Reflog { generation: 2, list } if list.branch.as_deref() == Some("third"))
            {
                EventProgress::Complete
            } else {
                reflog_progress(event, 2)
            }
        });

        worker.refresh(3, View::All);
        let Event::Branch { branch, .. } = wait_event(&worker, 3, |event| {
            matches!(event, Event::Branch { generation: 3, .. })
        }) else {
            panic!("Expected branch metadata with reflog open");
        };
        assert_eq!(branch.as_deref(), Some("third"));
        // A second refresh avoids relying on events already drained with Branch.
        worker.refresh(4, View::All);
        wait_event(&worker, 4, |event| {
            matches!(event, Event::Status { generation: 4, .. })
        });
        // The unchanged poll no longer republishes metadata drained with Status.
        worker.reflog(2, true);
        assert_eq!(wait_reflog(&worker, 2).branch.as_deref(), Some("third"));
        worker.reflog(5, false);
        worker.refresh(6, View::All);
        wait_event(&worker, 6, |event| {
            matches!(event, Event::Status { generation: 6, .. })
        });
        thread::sleep(Duration::from_millis(2200));
        assert!(
            !worker
                .drain_events()
                .iter()
                .any(|event| { matches!(event, Event::Reflog { .. } | Event::ReflogError { .. }) }),
            "Collapsed panel kept polling reflog"
        );
    }

    #[test]
    fn reflog_commands_preserve_active_work_and_pending_searches() {
        let (wake, _) = mpsc::sync_channel(1);
        let shared = Arc::new(Shared {
            pending: Mutex::new(Pending::default()),
            events: Mutex::new(VecDeque::new()),
            active: Mutex::new(CancelToken::default()),
            yielding: AtomicBool::new(false),
            latest_search_id: AtomicU64::new(0),
            foreground: AtomicBool::new(true),
            stopped: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            initialized: AtomicBool::new(true),
        });
        let worker = Worker {
            wake,
            shared,
            thread: None,
        };
        let active = activate(&worker.shared).unwrap();
        worker.search(1, 1, "needle".into());
        worker.reflog(2, true);
        assert!(!active.is_cancelled());
        let pending = worker.shared.pending.lock().unwrap();
        assert!(matches!(
            pending.reflog,
            Some(Command::Reflog {
                generation: 2,
                enabled: true
            })
        ));
        assert!(matches!(
            pending.search,
            Some(Command::Search { generation: 1, .. })
        ));
        drop(pending);
        worker.refresh(3, View::All);
        assert!(matches!(
            worker.shared.pending.lock().unwrap().reflog,
            Some(Command::Reflog {
                generation: 2,
                enabled: true
            })
        ));
        worker.reflog(4, false);
        assert!(matches!(
            worker.shared.pending.lock().unwrap().work,
            Some(Command::Refresh { generation: 3, .. })
        ));
    }

    #[test]
    fn real_repository_loads_searches_refreshes_and_stops_owned_worker() {
        let directory = tempfile::tempdir().unwrap();
        assert!(
            ProcessCommand::new("git")
                .args(["init", "-q"])
                .current_dir(directory.path())
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(
            directory.path().join("hello.rs"),
            "fn main() { println!(\"first\"); }\n",
        )
        .unwrap();
        let request = OpenRequest {
            target: OpenTarget::Repository,
            repository: directory.path().to_string_lossy().into_owned(),
            file: None,
            view: View::All,
            wsl: None,
            theme: false,
            color_theme: None,
            pull_request: None,
        };
        let worker = Worker::spawn(request, egui::Context::default());
        // A request made before repository discovery completes must survive startup.
        worker.refresh(17, View::All);
        let Event::Status { files, .. } = wait_event(&worker, 17, |event| {
            matches!(event, Event::Status { generation: 17, .. })
        }) else {
            panic!()
        };
        worker.diff(1, View::All, files[0].clone());
        let Event::Diff { document, .. } = wait_event(&worker, 1, |event| {
            matches!(event, Event::Diff { generation: 1, .. })
        }) else {
            panic!()
        };
        assert!(document.document.comparisons[0].patch.contains("first"));
        worker.search(1, 1, "FIRST".into());
        let Event::Search { hits, .. } =
            wait_event(&worker, 1, |event| matches!(event, Event::Search { .. }))
        else {
            panic!()
        };
        assert!(!hits.is_empty());
        std::fs::write(
            directory.path().join("hello.rs"),
            "fn main() { println!(\"second\"); }\n",
        )
        .unwrap();
        worker.refresh(2, View::All);
        let Event::Status { files, .. } = wait_event(&worker, 2, |event| {
            matches!(event, Event::Status { generation: 2, .. })
        }) else {
            panic!()
        };
        worker.diff(3, View::All, files[0].clone());
        let Event::Diff { document, .. } = wait_event(&worker, 3, |event| {
            matches!(event, Event::Diff { generation: 3, .. })
        }) else {
            panic!()
        };
        assert!(document.document.comparisons[0].patch.contains("second"));
        let stop = Instant::now();
        drop(worker);
        assert!(stop.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn git_refresh_stops_document_polling_and_clears_document_search() {
        let directory = tempfile::tempdir().unwrap();
        assert!(
            ProcessCommand::new("git")
                .args(["init", "-q"])
                .current_dir(directory.path())
                .status()
                .unwrap()
                .success()
        );
        let path = directory.path().join("notes.txt");
        std::fs::write(&path, "needle\n").unwrap();
        let worker = Worker::spawn(
            OpenRequest {
                target: OpenTarget::Repository,
                repository: directory.path().to_string_lossy().into_owned(),
                file: None,
                view: View::Staged,
                wsl: None,
                theme: false,
                color_theme: None,
                pull_request: None,
            },
            egui::Context::default(),
        );
        worker.document(1, "notes.txt".into(), View::Staged);
        wait_event(
            &worker,
            1,
            |event| matches!(event, Event::Diff { generation: 1, document } if document.is_document),
        );

        worker.reflog(90, true);
        wait_reflog(&worker, 90);
        worker.search(1, 1, "needle".into());
        let Event::Search { hits, .. } = wait_event(&worker, 1, |event| {
            matches!(event, Event::Search { generation: 1, .. })
        }) else {
            panic!("Expected document search while reflog is open");
        };
        assert_eq!(hits, vec![0]);
        worker.reflog(91, false);

        worker.refresh(2, View::Staged);
        wait_events_until(
            &worker,
            "empty Git status generation 2",
            |event| match event {
                Event::Diff { generation: 2, .. } | Event::DocumentPath { generation: 2, .. } => {
                    EventProgress::Fail("Git refresh restored full-file content".into())
                }
                Event::Status {
                    generation: 2,
                    files,
                    ..
                } => {
                    if files.is_empty() {
                        EventProgress::Complete
                    } else {
                        EventProgress::Fail("Git refresh returned nonempty status".into())
                    }
                }
                _ => event_progress(event, 2),
            },
        );
        worker.search(2, 2, "needle".into());
        let Event::Search { hits, .. } = wait_event(&worker, 2, |event| {
            matches!(event, Event::Search { generation: 2, .. })
        }) else {
            panic!("Expected search result");
        };
        assert!(hits.is_empty());

        worker.document(3, "notes.txt".into(), View::Staged);
        wait_event(
            &worker,
            3,
            |event| matches!(event, Event::Diff { generation: 3, document } if document.is_document),
        );
        std::fs::write(&path, "updated contents\n").unwrap();
        let Event::Diff { document, .. } = wait_event(&worker, 3, |event| {
            matches!(event, Event::Diff { generation: 3, document }
                if document.document.comparisons[0].rows[0].right == "updated contents")
        }) else {
            panic!("Expected refreshed document");
        };
        assert!(document.is_document);
    }

    #[test]
    fn standalone_document_searches_full_lines_and_refreshes_after_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("notes.txt");
        let source = format!("{}Needle\nsecond nEeDle line\n", "x".repeat(20_000));
        std::fs::write(&path, &source).unwrap();
        let worker = Worker::spawn(
            OpenRequest {
                target: OpenTarget::Document,
                repository: path.to_string_lossy().into_owned(),
                file: None,
                view: View::All,
                wsl: None,
                theme: false,
                color_theme: None,
                pull_request: None,
            },
            egui::Context::default(),
        );
        let Event::Diff { document, .. } =
            wait_event(&worker, 0, |event| matches!(event, Event::Diff { .. }))
        else {
            panic!("Expected document");
        };
        assert!(document.is_document);
        assert_eq!(document.rows.len(), 2);
        assert_eq!(document.right_columns, 20_006);
        worker.search(0, 1, "NEEDLE".into());
        let Event::Search { hits, .. } =
            wait_event(&worker, 0, |event| matches!(event, Event::Search { .. }))
        else {
            panic!("Expected search result");
        };
        assert_eq!(hits, vec![0, 1]);
        let replacement = directory.path().join("replacement.txt");
        std::fs::write(&replacement, "replacement contents\n").unwrap();
        #[cfg(windows)]
        std::fs::remove_file(&path).unwrap();
        std::fs::rename(&replacement, &path).unwrap();
        let Event::Diff { document, .. } = wait_event(&worker, 0, |event| {
            matches!(event, Event::Diff { document, .. }
                if document.document.comparisons[0].rows[0].right == "replacement contents")
        }) else {
            panic!("Expected replaced document");
        };
        assert_eq!(document.rows.len(), 1);
        std::fs::remove_file(&path).unwrap();
        let Event::Error { generation, .. } =
            wait_event(&worker, 0, |event| matches!(event, Event::Error { .. }))
        else {
            panic!("Expected missing-file error");
        };
        assert_eq!(generation, 0);
    }

    #[test]
    fn markdown_images_load_from_the_repository_the_commit_or_the_folder() {
        let directory = tempfile::tempdir().unwrap();
        // The canonical path, as the worker reports it; macOS temporary folders are links.
        let base = directory.path().canonicalize().unwrap();
        let root = base.join("repo");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        let save = |path: &std::path::Path, width| {
            ::image::RgbaImage::new(width, 6).save(path).unwrap();
        };
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"/>"#;
        save(&base.join("outside.png"), 5);
        save(&root.join("logo.png"), 10);
        std::fs::write(root.join("docs/mark.svg"), svg).unwrap();
        let text = "![](/logo.png) ![](mark.svg) ![](../../outside.png) ![](missing.png)\n\n\
                    <p>\n<img src='../logo.png' width=4>\n</p>\n";
        std::fs::write(root.join("docs/guide.md"), text).unwrap();
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["commit", "-qm", "one"]);
        let commit = git(&["rev-parse", "HEAD"]);
        save(&root.join("logo.png"), 20);

        let open = |path: &std::path::Path| {
            Worker::spawn(
                OpenRequest {
                    target: OpenTarget::Document,
                    repository: path.to_string_lossy().into_owned(),
                    file: None,
                    view: View::All,
                    wsl: None,
                    theme: false,
                    color_theme: None,
                    pull_request: None,
                },
                egui::Context::default(),
            )
        };
        let widths = |worker: &Worker, generation| {
            let Event::Diff { document, .. } = wait_event(
                worker,
                generation,
                |event| matches!(event, Event::Diff { generation: shown, .. } if *shown == generation),
            ) else {
                panic!("Expected a document");
            };
            let images =
                test_support::poll_until("preview images", Duration::from_secs(10), |_| {
                    document.preview_images.get().cloned()
                })
                .unwrap();
            let mut widths = images.values().map(|image| image.width).collect::<Vec<_>>();
            widths.sort_unstable();
            widths
        };
        let guide = root.join("docs/guide.md");
        let worker = open(&guide);
        assert_eq!(widths(&worker, 0), [9, 20, 20], "not the one outside");
        // F5 requests the same document again: an edited image shows, though the text is the same.
        save(&root.join("logo.png"), 30);
        worker.document(1, guide.to_string_lossy().into_owned(), View::All);
        assert_eq!(widths(&worker, 1), [9, 30, 30]);
        let path = GitPath(b"docs/guide.md".to_vec());
        worker.committed_document(2, commit, path);
        assert_eq!(widths(&worker, 2), [9, 10, 10], "from the commit");
        drop(worker);

        // Without a repository there is no boundary to keep.
        let notes = base.join("notes");
        std::fs::create_dir(&notes).unwrap();
        std::fs::write(notes.join("a.md"), "![](../outside.png)").unwrap();
        assert_eq!(widths(&open(&notes.join("a.md")), 0), [5]);
    }

    #[test]
    fn image_documents_follow_edits_and_never_reuse_a_text_document() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("logo.png");
        ::image::RgbaImage::new(10, 6).save(&path).unwrap();
        let worker = Worker::spawn(
            OpenRequest {
                target: OpenTarget::Document,
                repository: path.to_string_lossy().into_owned(),
                file: None,
                view: View::All,
                wsl: None,
                theme: false,
                color_theme: None,
                pull_request: None,
            },
            egui::Context::default(),
        );
        let size = |document: &PreparedDocument| match &document.images[0].after {
            Some(image::ImageContent::Loaded(loaded)) => (loaded.width, loaded.height),
            _ => panic!("expected a decoded picture"),
        };
        let diff = |event: Event| match event {
            Event::Diff { document, .. } => document,
            _ => panic!("Expected a document"),
        };
        let first = diff(wait_event(&worker, 0, |event| {
            matches!(event, Event::Diff { .. })
        }));
        assert!(first.is_document && first.images[0].single && first.rows.is_empty());
        assert_eq!(size(&first), (10, 6));
        // Unchanged bytes keep the prepared document through the next poll.
        let second = diff(wait_event(&worker, 0, |event| {
            matches!(event, Event::Diff { .. })
        }));
        assert!(Arc::ptr_eq(&first, &second));
        ::image::RgbaImage::new(20, 12).save(&path).unwrap();
        let edited = diff(wait_event(
            &worker,
            0,
            |event| matches!(event, Event::Diff { document, .. } if !Arc::ptr_eq(document, &first)),
        ));
        assert_eq!(size(&edited), (20, 12));
        // An empty text file has no rows either, but it is not the picture.
        let text = directory.path().join("empty.txt");
        std::fs::write(&text, "").unwrap();
        worker.document(1, text.to_string_lossy().into_owned(), View::All);
        let text = diff(wait_event(
            &worker,
            1,
            |event| matches!(event, Event::Diff { document, .. } if document.image_key.is_none()),
        ));
        assert!(text.images.is_empty() && !text.has_images());
    }

    #[test]
    fn changed_pictures_are_fetched_per_side_and_a_failing_side_spares_the_other() {
        let directory = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let output = ProcessCommand::new("git")
                .args(args)
                .current_dir(directory.path())
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}");
        };
        git(&["init", "-q"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.invalid"]);
        let path = directory.path().join("logo.png");
        ::image::RgbaImage::new(10, 6).save(&path).unwrap();
        git(&["add", "logo.png"]);
        git(&["commit", "-qm", "picture"]);
        ::image::RgbaImage::new(20, 12).save(&path).unwrap();
        let worker = Worker::spawn(
            OpenRequest {
                target: OpenTarget::Repository,
                repository: directory.path().to_string_lossy().into_owned(),
                file: None,
                view: View::All,
                wsl: None,
                theme: false,
                color_theme: None,
                pull_request: None,
            },
            egui::Context::default(),
        );
        worker.refresh(1, View::All);
        let Event::Status { files, .. } =
            wait_event(&worker, 1, |event| matches!(event, Event::Status { .. }))
        else {
            panic!("Expected status");
        };
        worker.diff(2, View::All, files[0].clone());
        let Event::Diff { document, .. } =
            wait_event(&worker, 2, |event| matches!(event, Event::Diff { .. }))
        else {
            panic!("Expected a diff");
        };
        assert!(document.has_images() && !document.retry_images);
        let size = |content: &Option<image::ImageContent>| match content {
            Some(image::ImageContent::Loaded(loaded)) => (loaded.width, loaded.height),
            _ => panic!("expected a decoded picture"),
        };
        assert_eq!(size(&document.images[0].before), (10, 6));
        assert_eq!(size(&document.images[0].after), (20, 12));
        // A deleted file has only a Before; an unusable one explains itself beside the other.
        std::fs::remove_file(&path).unwrap();
        worker.diff(3, View::All, files[0].clone());
        let Event::Diff {
            document: deleted, ..
        } = wait_event(&worker, 3, |event| matches!(event, Event::Diff { .. }))
        else {
            panic!("Expected a diff");
        };
        assert_eq!(size(&deleted.images[0].before), (10, 6));
        assert!(deleted.images[0].after.is_none());
        std::fs::write(&path, "not a picture \0").unwrap();
        worker.diff(4, View::All, files[0].clone());
        let Event::Diff {
            document: damaged, ..
        } = wait_event(&worker, 4, |event| matches!(event, Event::Diff { .. }))
        else {
            panic!("Expected a diff");
        };
        assert_eq!(size(&damaged.images[0].before), (10, 6));
        let Some(image::ImageContent::Message(message)) = &damaged.images[0].after else {
            panic!("expected a message for the damaged side");
        };
        assert!(message.contains("damaged"), "{message}");
        assert!(!damaged.retry_images, "a damaged file is not retried");
        // Replaced by a symbolic link: the old picture stays, and nothing fails on every poll.
        #[cfg(unix)]
        {
            std::fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink("elsewhere", &path).unwrap();
            worker.diff(5, View::All, files[0].clone());
            let Event::Diff {
                document: linked, ..
            } = wait_event(&worker, 5, |event| matches!(event, Event::Diff { .. }))
            else {
                panic!("Expected a diff");
            };
            assert_eq!(size(&linked.images[0].before), (10, 6));
            assert!(linked.images[0].after.is_none() && !linked.retry_images);
        }
    }

    #[test]
    fn rapid_requests_and_filesystem_events_are_bounded_and_keep_latest_work() {
        let (wake, _) = mpsc::sync_channel(1);
        let shared = Arc::new(Shared {
            pending: Mutex::new(Pending::default()),
            events: Mutex::new(VecDeque::new()),
            active: Mutex::new(CancelToken::default()),
            yielding: AtomicBool::new(false),
            latest_search_id: AtomicU64::new(0),
            foreground: AtomicBool::new(true),
            stopped: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            initialized: AtomicBool::new(true),
        });
        let worker = Worker {
            wake,
            shared,
            thread: None,
        };
        for generation in 0..1000 {
            worker.refresh(generation, View::All);
        }
        assert!(matches!(
            worker.shared.pending.lock().unwrap().work,
            Some(Command::Refresh {
                generation: 999,
                ..
            })
        ));
        let context = egui::Context::default();
        let mut snapshot = PreparedStatus::default();
        for generation in 0..1000 {
            snapshot = snapshot
                .prepare(
                    vec![status_file(format!("dir/{generation}.rs").as_bytes())],
                    &CancelToken::default(),
                )
                .unwrap();
            emit(
                &worker.shared,
                &context,
                Event::Status {
                    generation,
                    automatic: true,
                    files: Arc::clone(&snapshot.files),
                    model: Arc::clone(&snapshot.model),
                },
            );
        }
        let events = worker.drain_events();
        assert_eq!(events.len(), 16);
        for (offset, event) in events.into_iter().enumerate() {
            let Event::Status {
                generation,
                files,
                model,
                ..
            } = event
            else {
                panic!("Expected complete status snapshot");
            };
            assert_eq!(generation, 984 + offset as u64);
            assert_eq!(files[0].path.0, format!("dir/{generation}.rs").as_bytes());
            assert_eq!(model.file_paths, vec![files[0].path.0.clone()]);
        }
        let active = activate(&worker.shared).unwrap();
        worker.set_foreground(false);
        assert!(active.is_cancelled());
        assert!(activate(&worker.shared).is_none());
        worker.set_foreground(true);
        assert!(!activate(&worker.shared).unwrap().is_cancelled());
        worker.shared.stopped.store(true, Ordering::Release);
        assert!(activate(&worker.shared).is_none());
    }

    #[test]
    fn startup_requests_do_not_cancel_discovery_but_shutdown_does() {
        let (wake, _) = mpsc::sync_channel(1);
        let shared = Arc::new(Shared {
            pending: Mutex::new(Pending::default()),
            events: Mutex::new(VecDeque::new()),
            active: Mutex::new(CancelToken::default()),
            yielding: AtomicBool::new(false),
            latest_search_id: AtomicU64::new(0),
            foreground: AtomicBool::new(true),
            stopped: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            initialized: AtomicBool::new(false),
        });
        let worker = Worker {
            wake,
            shared,
            thread: None,
        };
        let startup = activate(&worker.shared).unwrap();
        worker.set_foreground(false);
        worker.refresh(1, View::Staged);
        assert!(!startup.is_cancelled());
        drop(worker);
        assert!(startup.is_cancelled());
    }

    pub(super) fn git(root: &std::path::Path, args: &[&str]) {
        let output = ProcessCommand::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    pub(super) fn repository_worker() -> (tempfile::TempDir, Worker) {
        let directory = tempfile::tempdir().unwrap();
        git(directory.path(), &["init", "-q", "-b", "main"]);
        std::fs::write(directory.path().join("notes.txt"), "base\n").unwrap();
        git(directory.path(), &["add", "notes.txt"]);
        git(
            directory.path(),
            &[
                "-c",
                "user.name=Worker test",
                "-c",
                "user.email=worker@example.invalid",
                "commit",
                "-qm",
                "base",
            ],
        );
        git(directory.path(), &["branch", "upstream"]);
        git(directory.path(), &["branch", "--set-upstream-to=upstream"]);
        let worker = Worker::spawn(
            OpenRequest {
                target: OpenTarget::Repository,
                repository: directory.path().to_string_lossy().into_owned(),
                file: None,
                view: View::All,
                wsl: None,
                theme: false,
                color_theme: None,
                pull_request: None,
            },
            egui::Context::default(),
        );
        (directory, worker)
    }

    #[test]
    fn explicit_status_refreshes_reuse_complete_snapshots() {
        let (directory, worker) = repository_worker();
        wait_status(&worker, 0, false);
        std::fs::write(directory.path().join("notes.txt"), "changed\n").unwrap();
        worker.refresh(1, View::All);
        let Event::Status {
            files: first,
            model: first_model,
            ..
        } = wait_event(&worker, 1, |event| {
            matches!(
                event,
                Event::Status {
                    generation: 1,
                    automatic: false,
                    ..
                }
            )
        })
        else {
            panic!("Expected initial modified status");
        };
        worker.refresh(2, View::All);
        let Event::Status {
            files: equal,
            model: equal_model,
            ..
        } = wait_event(&worker, 2, |event| {
            matches!(
                event,
                Event::Status {
                    generation: 2,
                    automatic: false,
                    ..
                }
            )
        })
        else {
            panic!("Expected explicit unchanged status");
        };
        assert!(Arc::ptr_eq(&first, &equal));
        assert!(Arc::ptr_eq(&first_model, &equal_model));
        git(directory.path(), &["add", "notes.txt"]);
        worker.refresh(3, View::All);
        let Event::Status {
            files: staged,
            model: staged_model,
            ..
        } = wait_event(&worker, 3, |event| {
            matches!(
                event,
                Event::Status {
                    generation: 3,
                    automatic: false,
                    ..
                }
            )
        })
        else {
            panic!("Expected explicit staged status");
        };
        assert!(staged[0].staged && !staged[0].unstaged);
        assert!(!Arc::ptr_eq(&equal, &staged));
        assert!(Arc::ptr_eq(&equal_model, &staged_model));
    }

    #[test]
    fn inactive_repository_keeps_requests_bounded_without_starting_work() {
        let (directory, worker) = repository_worker();
        wait_status(&worker, 0, false);
        worker.reflog(1, true);
        wait_reflog(&worker, 1);
        worker.set_foreground(false);
        assert!(worker.shared.active.lock().unwrap().is_cancelled());
        worker.drain_events();
        for generation in 1..1000 {
            worker.refresh(generation, View::All);
            worker.search(generation, generation, "queued".into());
            worker.reflog(generation, true);
        }
        std::fs::write(directory.path().join("notes.txt"), "aaaa\n").unwrap();
        worker.shared.dirty.store(true, Ordering::Release);
        let _ = worker.wake.try_send(());
        thread::sleep(Duration::from_millis(2250));
        assert!(
            worker.drain_events().is_empty(),
            "Inactive worker emitted repository work"
        );
        assert!(
            worker.shared.active.lock().unwrap().is_cancelled(),
            "Inactive work replaced the cancelled token"
        );
        assert!(matches!(
            worker.shared.pending.lock().unwrap().work,
            Some(Command::Refresh {
                generation: 999,
                ..
            })
        ));
        worker.refresh(1000, View::All);
        worker.set_foreground(true);
        assert_eq!(wait_status(&worker, 1000, false).len(), 1);
        let stop = Instant::now();
        worker.set_foreground(false);
        drop(worker);
        assert!(stop.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn deactivation_during_job_activation_preserves_queued_command() {
        const WAIT: Duration = Duration::from_secs(10);
        let shared = Shared {
            pending: Mutex::new(Pending {
                reflog: Some(Command::Reflog {
                    generation: 7,
                    enabled: true,
                }),
                ..Pending::default()
            }),
            events: Mutex::new(VecDeque::new()),
            active: Mutex::new(CancelToken::default()),
            yielding: AtomicBool::new(false),
            latest_search_id: AtomicU64::new(0),
            foreground: AtomicBool::new(true),
            stopped: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            initialized: AtomicBool::new(true),
        };
        let is_queued_reflog = |shared: &Shared| {
            matches!(
                shared.pending.lock().unwrap().reflog,
                Some(Command::Reflog {
                    generation: 7,
                    enabled: true
                })
            )
        };
        let (holding_pending, holding_pending_receiver) = mpsc::channel();
        let active = shared.active.lock().unwrap();
        let (confirmed, blocked_job) = thread::scope(|scope| {
            let blocked = scope.spawn(|| {
                let mut pending = shared.pending.lock().unwrap();
                holding_pending.send(()).unwrap();
                take_pending_job(&shared, &mut pending).map(|(command, _)| command)
            });
            let confirmed = test_support::expect_signal(
                &holding_pending_receiver,
                "job selection holding the pending lock",
                WAIT,
            );
            shared.foreground.store(false, Ordering::Release);
            drop(active);
            (confirmed, blocked.join())
        });
        confirmed.unwrap_or_else(|failure| panic!("{failure}"));
        assert!(
            matches!(blocked_job, Ok(None)),
            "Deactivation during activation delivered or lost the command"
        );
        assert!(
            is_queued_reflog(&shared),
            "Deactivation dropped the command"
        );
        shared.foreground.store(true, Ordering::Release);
        let job = take_pending_job(&shared, &mut shared.pending.lock().unwrap());
        assert!(matches!(
            job,
            Some((
                Command::Reflog {
                    generation: 7,
                    enabled: true
                },
                _
            ))
        ));
        assert!(take_pending_job(&shared, &mut shared.pending.lock().unwrap()).is_none());
    }

    #[test]
    fn reflog_queued_while_inactive_is_delivered_after_foreground_resume() {
        let (_directory, worker) = repository_worker();
        wait_status(&worker, 0, false);
        worker.set_foreground(false);
        worker.reflog(7, true);
        worker.set_foreground(true);
        wait_reflog(&worker, 7);
    }

    #[test]
    fn activation_reads_same_size_content_with_restored_timestamp_and_reuses_equal_documents() {
        let (directory, worker) = repository_worker();
        wait_status(&worker, 0, false);
        let path = directory.path().join("notes.txt");
        std::fs::write(&path, "aaaa\n").unwrap();
        worker.refresh(1, View::All);
        let files = wait_status(&worker, 1, false);
        worker.diff(2, View::All, files[0].clone());
        let Event::Diff {
            document: first, ..
        } = wait_event(&worker, 2, |event| {
            matches!(event, Event::Diff { generation: 2, .. })
        })
        else {
            panic!("Expected initial diff")
        };
        worker.diff(3, View::All, files[0].clone());
        let Event::Diff {
            document: unchanged,
            ..
        } = wait_event(&worker, 3, |event| {
            matches!(event, Event::Diff { generation: 3, .. })
        })
        else {
            panic!("Expected unchanged diff")
        };
        assert!(Arc::ptr_eq(&first, &unchanged));
        worker.set_foreground(false);
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::fs::write(&path, "bbbb\n").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        worker.refresh(4, View::All);
        worker.set_foreground(true);
        let refreshed = wait_status(&worker, 4, false);
        assert_eq!(refreshed, files);
        worker.diff(5, View::All, refreshed[0].clone());
        let Event::Diff {
            document: changed, ..
        } = wait_event(&worker, 5, |event| {
            matches!(event, Event::Diff { generation: 5, .. })
        })
        else {
            panic!("Expected refreshed diff")
        };
        assert!(changed.document.comparisons[0].patch.contains("bbbb"));
        assert!(!Arc::ptr_eq(&first, &changed));
        assert_eq!(wait_status(&worker, 5, true), refreshed);
    }

    #[test]
    fn a_document_leaves_git_to_events_and_the_slow_interval() {
        let now = Instant::now();
        let later = now + Duration::from_secs(5);
        assert!(
            git_poll_due(false, false, now, later),
            "Git views poll every tick"
        );
        assert!(
            !git_poll_due(true, false, now, later),
            "plain tick re-reads the file only"
        );
        assert!(
            git_poll_due(true, true, now, later),
            "events and explicit refresh poll Git"
        );
        assert!(
            git_poll_due(true, false, later, later),
            "the slow interval still runs"
        );
    }

    #[test]
    fn deferred_watcher_waits_for_the_first_diff_or_the_deadline() {
        let start = Instant::now();
        let deadline = Some(start + WATCHER_DEFER_LIMIT);
        assert!(!watcher_due(true, false, start, deadline));
        assert!(!watcher_due(
            true,
            false,
            start + WATCHER_DEFER_LIMIT * 2,
            None
        ));
        assert!(watcher_due(true, true, start, None));
        assert!(watcher_due(
            true,
            false,
            start + WATCHER_DEFER_LIMIT,
            deadline
        ));
        assert!(!watcher_due(false, true, start, deadline));
    }

    #[test]
    fn automatic_repository_checks_observe_stage_unstage_commit_and_ref_movement() {
        let (directory, worker) = repository_worker();
        wait_status(&worker, 0, false);
        std::fs::write(directory.path().join("notes.txt"), "aaaa\n").unwrap();
        worker.refresh(1, View::All);
        let files = wait_status(&worker, 1, false);
        assert!(files[0].unstaged && !files[0].staged);
        git(directory.path(), &["add", "notes.txt"]);
        let Event::Status { files, .. } = wait_event(&worker, 1, |event| {
            matches!(event, Event::Status { generation: 1, automatic: true, files, .. }
                if files.len() == 1 && files[0].staged && !files[0].unstaged)
        }) else {
            panic!("Expected staged status")
        };
        assert!(files[0].staged);
        git(
            directory.path(),
            &["reset", "-q", "HEAD", "--", "notes.txt"],
        );
        wait_event(&worker, 1, |event| {
            matches!(event, Event::Status { generation: 1, automatic: true, files, .. }
                if files.len() == 1 && files[0].unstaged && !files[0].staged)
        });
        git(directory.path(), &["add", "notes.txt"]);
        git(
            directory.path(),
            &[
                "-c",
                "user.name=Worker test",
                "-c",
                "user.email=worker@example.invalid",
                "commit",
                "-qm",
                "changed",
            ],
        );
        wait_event(&worker, 1, |event| {
            matches!(event, Event::Status { generation: 1, automatic: true, files, .. }
                if files.len() == 1 && files[0].committed.is_some()
                    && !files[0].staged && !files[0].unstaged)
        });
        git(directory.path(), &["reset", "--hard", "-q", "HEAD~1"]);
        std::fs::write(directory.path().join("notes.txt"), "aaaa\n").unwrap();
        wait_event(&worker, 1, |event| {
            matches!(event, Event::Status { generation: 1, automatic: true, files, .. }
                if files.len() == 1 && files[0].unstaged)
        });
        git(directory.path(), &["checkout", "-qb", "moved"]);
        wait_event(
            &worker,
            1,
            |event| matches!(event, Event::Branch { generation: 1, branch } if branch.as_deref() == Some("moved")),
        );
    }

    #[test]
    fn failed_explicit_refresh_remains_explicit_until_status_succeeds() {
        let (directory, worker) = repository_worker();
        wait_status(&worker, 0, false);
        worker.set_foreground(false);
        let index = directory.path().join(".git/index");
        let contents = std::fs::read(&index).unwrap();
        std::fs::write(&index, "invalid index").unwrap();
        worker.refresh(1, View::Staged);
        worker.set_foreground(true);
        wait_event(&worker, 1, |event| {
            matches!(event, Event::Error { generation: 1, .. })
        });
        std::fs::write(&index, contents).unwrap();
        assert!(wait_status(&worker, 1, false).is_empty());
        assert!(wait_status(&worker, 1, true).is_empty());
    }
}
