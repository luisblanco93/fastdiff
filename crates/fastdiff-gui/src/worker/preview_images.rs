//! Adds the pictures of a preview after its text is on screen: the picture of an SVG file, or the
//! local images of a Markdown file, one per worker pass, so a request from the UI never waits for
//! more than one.
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

use fastdiff_cli::Backend;
use fastdiff_core::{CancelToken, GitPath, ImageSource};

use super::{PreparedDocument, image, svg};
use crate::{
    markdown_links::{PathStyle, resolve},
    render::{
        markdown::{document_text, is_markdown_path, render_text},
        markdown_front_matter::markdown_body,
        markdown_images::{ImageRef, PreviewImages, scan},
    },
};

const MAX_IMAGES: usize = 64;
const MAX_PIXEL_BYTES: usize = 128 * 1024 * 1024;
const LONG_SIDE: u32 = 2048;
/// A read that takes this long and then fails points at a dead connection, so the images after
/// it are not tried.
const GIVE_UP_AFTER: Duration = Duration::from_secs(10);

/// The images of one document that are still to be loaded.
pub(super) struct PreviewJob {
    document: Arc<PreparedDocument>,
    /// Absolute path of the Markdown file, which its image paths are relative to.
    path: String,
    /// The commit to read from, for a pull request; otherwise the files on disk.
    commit: Option<String>,
    style: PathStyle,
    waiting: VecDeque<ImageRef>,
    loaded: PreviewImages,
    pixel_bytes: usize,
}

impl PreviewJob {
    /// `None` when the document has no picture to add.
    pub(super) fn new(
        document: &Arc<PreparedDocument>,
        path: &str,
        commit: Option<String>,
        is_wsl: bool,
    ) -> Option<Self> {
        let images = if is_markdown_path(path) {
            scan(markdown_body(&render_text(document)?)).1
        } else {
            Vec::new()
        };
        (document.is_svg || !images.is_empty()).then(|| Self {
            document: Arc::clone(document),
            path: path.to_owned(),
            commit,
            style: PathStyle::of_tab(is_wsl),
            waiting: images.into_iter().take(MAX_IMAGES).collect(),
            loaded: PreviewImages::new(),
            pixel_bytes: 0,
        })
    }

    pub(super) fn is_for(&self, document: Option<&Arc<PreparedDocument>>) -> bool {
        document.is_some_and(|document| Arc::ptr_eq(document, &self.document))
    }

    /// Loads the next image. Returns whether the job is finished, with the pictures published.
    pub(super) fn step(
        &mut self,
        backend: &Backend,
        context: &egui::Context,
        token: &CancelToken,
    ) -> bool {
        if self.document.is_svg {
            let text = document_text(&self.document);
            let picture = svg::draw_to_content(text.as_bytes(), "svg file", context);
            let _ = self.document.svg.set(picture);
            context.request_repaint();
            return true;
        }
        if let Some(image) = self.waiting.front() {
            let started = Instant::now();
            let content = self.load(image, backend, context, token);
            if token.is_cancelled() {
                // Kept in front: the next pass reads it again.
                return false;
            }
            let failed = !matches!(content, Some(image::ImageContent::Loaded(_)));
            if let Some(reference) = self.waiting.pop_front()
                && let Some(image::ImageContent::Loaded(picture)) = content
            {
                let bytes = picture.texture.byte_size();
                if self.pixel_bytes + bytes <= MAX_PIXEL_BYTES {
                    self.pixel_bytes += bytes;
                    self.loaded.insert(reference.key, picture);
                }
            }
            if failed && started.elapsed() >= GIVE_UP_AFTER {
                self.waiting.clear();
            }
        }
        if !self.waiting.is_empty() {
            return false;
        }
        let _ = self
            .document
            .preview_images
            .set(Arc::new(std::mem::take(&mut self.loaded)));
        context.request_repaint();
        true
    }

    /// `None` for an image that stays a placeholder.
    fn load(
        &self,
        image: &ImageRef,
        backend: &Backend,
        context: &egui::Context,
        token: &CancelToken,
    ) -> Option<image::ImageContent> {
        let root = backend.has_repository().then(|| backend.root());
        let path = resolve(&self.path, root, &image.link, self.style)?;
        let source = match root {
            // Images load without a click, so inside a repository only its own files are read.
            Some(root) => {
                let path = repository_path(root, &path, self.style)?;
                match &self.commit {
                    Some(commit) => ImageSource::Committed {
                        commit: commit.clone(),
                        path,
                    },
                    None => ImageSource::Worktree { path },
                }
            }
            None => ImageSource::File { path: path.clone() },
        };
        let data = backend.image(&source, token).ok()?;
        Some(if svg::is_svg_path(&path) {
            svg::draw_to_content(&data.bytes, &image.key, context)
        } else {
            image::decode_to_content(&data.bytes, &image.key, LONG_SIDE, context)
        })
    }
}

/// `path` relative to the repository, or `None` when it is outside.
fn repository_path(root: &str, path: &str, style: PathStyle) -> Option<GitPath> {
    let root = root.trim_end_matches(['/', '\\']);
    let relative = path.strip_prefix(root)?;
    match style {
        PathStyle::Posix => Some(GitPath(relative.strip_prefix('/')?.as_bytes().to_vec())),
        PathStyle::Windows => Some(GitPath(
            relative.strip_prefix('\\')?.replace('\\', "/").into_bytes(),
        )),
    }
}
