use crate::{Error, Result, image::ImageSides};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    #[default]
    All,
    Unstaged,
    Staged,
    Unpushed,
    /// The files of a GitHub pull request; opened with `--pr` or a link, never chosen.
    PullRequest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflogEntry {
    pub id: String,
    pub short_id: String,
    pub decorations: String,
    pub selector: String,
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflogList {
    pub branch: Option<String>,
    pub entries: Vec<ReflogEntry>,
    pub notice: Option<String>,
    #[serde(default)]
    pub snapshot: Option<u64>,
    #[serde(default)]
    pub start: usize,
    #[serde(default)]
    pub has_more: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReflogRequest {
    pub start: usize,
    pub snapshot: Option<u64>,
    pub boundary: Option<ReflogEntry>,
}

/// Git names are bytes, not UTF-8. Display text must never be used for file access.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GitPath(pub Vec<u8>);

impl GitPath {
    pub fn display(&self) -> String {
        String::from_utf8_lossy(&self.0).into_owned()
    }

    pub fn from_path(path: &Path) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            Self(path.as_os_str().as_bytes().to_vec())
        }
        #[cfg(not(unix))]
        {
            Self(path.to_string_lossy().replace('\\', "/").into_bytes())
        }
    }

    pub fn to_path_buf(&self) -> Result<PathBuf> {
        if self.0.contains(&0) {
            return Err(Error::InvalidPath);
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            Ok(std::ffi::OsString::from_vec(self.0.clone()).into())
        }
        #[cfg(not(unix))]
        {
            let name = std::str::from_utf8(&self.0).map_err(|_| Error::InvalidPath)?;
            Ok(PathBuf::from(name))
        }
    }

    pub(crate) fn relative_path(&self) -> Result<PathBuf> {
        let path = self.to_path_buf()?;
        if path.as_os_str().is_empty()
            || !path
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
        {
            return Err(Error::InvalidPath);
        }
        Ok(path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: GitPath,
    pub old_path: Option<GitPath>,
    pub staged: bool,
    pub unstaged: bool,
    pub untracked: bool,
    pub conflict: bool,
    pub status: String,
    #[serde(default)]
    pub committed: Option<CommittedComparison>,
}

/// Commit IDs and paths captured together during refresh, independent of working-tree renames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommittedComparison {
    pub base: String,
    pub head: String,
    pub path: GitPath,
    pub old_path: Option<GitPath>,
    pub status: String,
}

/// A GitHub pull request to open: `repository` is `owner/repo`, or `None` for remote `origin`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestSpec {
    pub repository: Option<String>,
    pub number: u64,
}

/// What is known about a pull request; everything except the number may be missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestInfo {
    pub number: u64,
    /// `owner/repo` of the GitHub remote the pull request was fetched from, when it is one.
    pub repository: Option<String>,
    /// Whether that remote is `origin`, which is what `--pr` uses.
    pub via_origin: bool,
    pub title: Option<String>,
    pub author: Option<String>,
    pub state: Option<String>,
    /// Target branch name.
    pub base: Option<String>,
    /// Source branch name.
    pub head: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestStatus {
    pub files: Vec<FileChange>,
    pub notice: Option<String>,
    pub info: PullRequestInfo,
}

/// The review threads of a pull request, and what is known to be wrong with them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewThreads {
    pub threads: Vec<ReviewThread>,
    /// Why no thread could be loaded.
    pub unavailable: Option<String>,
    /// There are more threads than these.
    pub incomplete: bool,
    /// GitHub has newer commits than the ones shown, so lines may not match.
    pub stale: bool,
}

/// A discussion about one line, a range of lines, or a whole file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewThread {
    pub path: String,
    /// The commented line in the current diff; `None` when outdated or about the whole file.
    pub line: Option<usize>,
    /// The first line of a commented range.
    pub start_line: Option<usize>,
    /// The line when the comment was written.
    pub original_line: Option<usize>,
    /// `line` counts in the old version of the file.
    pub old_side: bool,
    pub whole_file: bool,
    pub resolved: bool,
    pub outdated: bool,
    /// The code an outdated thread was written on, with diff prefixes.
    pub excerpt: Vec<String>,
    pub url: String,
    /// Never empty. Replies all answer the first one.
    pub comments: Vec<ReviewComment>,
    /// How many comments GitHub has, which can be more than `comments`.
    pub total_comments: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    pub author: String,
    /// Markdown.
    pub body: String,
    /// ISO 8601 in UTC.
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffDocument {
    pub comparisons: Vec<Comparison>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comparison {
    pub label: String,
    pub patch: String,
    pub rows: Vec<DiffRow>,
    pub summary: Option<String>,
    /// Set for a binary change of an image, so a viewer can fetch and show the pictures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<ImageSides>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowKind {
    Context,
    Addition,
    Deletion,
    Header,
    Change,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffRow {
    pub kind: RowKind,
    pub old_number: Option<usize>,
    pub new_number: Option<usize>,
    pub left: String,
    pub right: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_validate_boundaries_but_preserve_display_characters() {
        assert_eq!(View::default(), View::All);
        assert_eq!(GitPath(b"line\n\tname".to_vec()).display(), "line\n\tname");
        for bytes in [
            b"".as_slice(),
            b"..",
            b"nested/../outside",
            b"/absolute",
            b"bad\0",
        ] {
            assert!(GitPath(bytes.to_vec()).relative_path().is_err());
        }
        assert_eq!(
            GitPath(b"nested/valid".to_vec()).relative_path().unwrap(),
            Path::new("nested/valid")
        );
    }
}
