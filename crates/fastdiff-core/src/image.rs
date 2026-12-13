//! Image sides of binary comparisons. Decoding belongs to the GUI; this module only finds
//! which bytes a viewer needs and reads them within the loading limits.
use crate::{CancelToken, Comparison, Error, GitPath, MAX_SOURCE_BYTES, Result, patch};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const MAX_IMAGE_BYTES: usize = MAX_SOURCE_BYTES;
/// Above this size on disk Git is not asked to compare an image: it would hash the whole file on
/// every refresh. The file then gets the plain size summary instead of a message for its side.
pub(crate) const MAX_IMAGE_COMPARE_BYTES: usize = 64 * 1024 * 1024;
pub const IMAGE_TOO_LARGE: &str = "Image exceeds the 10 MiB loading limit";

const IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico"];

/// Where the bytes of one side of an image comparison live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageSource {
    /// A Git object, always named by its full object ID.
    Blob { id: String },
    /// A repository-relative file in the working tree.
    Worktree { path: GitPath },
    /// A repository-relative file as stored in a commit, named by its full object ID.
    Committed { commit: String, path: GitPath },
    /// An arbitrary file that is not read through a repository.
    File { path: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageSides {
    pub before: Option<ImageSource>,
    pub after: Option<ImageSource>,
}

/// An opened image file: its canonical path and its bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// The extension decides, because Git itself does not know a file is a picture.
pub fn is_image_path(path: impl AsRef<[u8]>) -> bool {
    let path = path.as_ref();
    let name = path
        .rsplit(|byte| matches!(byte, b'/' | b'\\'))
        .next()
        .unwrap_or_default();
    let Some(dot) = name.iter().rposition(|byte| *byte == b'.') else {
        return false;
    };
    let extension = &name[dot + 1..];
    IMAGE_EXTENSIONS
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known.as_bytes()))
}

/// Read a file the user named. Unlike a repository file, a symbolic link is followed.
pub fn read_image_file(path: impl AsRef<Path>, cancel: &CancelToken) -> Result<ImageFile> {
    let path = path.as_ref();
    let bytes = read_image_bytes(path, true, cancel)?;
    Ok(ImageFile {
        path: std::fs::canonicalize(path)?.to_string_lossy().into_owned(),
        bytes,
    })
}

pub(crate) fn read_image_bytes(
    path: &Path,
    follow_links: bool,
    cancel: &CancelToken,
) -> Result<Vec<u8>> {
    check_image_size(crate::document::read_regular_file(
        path,
        follow_links,
        cancel,
    )?)
}

pub(crate) fn check_image_size(bytes: Vec<u8>) -> Result<Vec<u8>> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(Error::Document(IMAGE_TOO_LARGE.into()));
    }
    Ok(bytes)
}

/// Which object holds the new side of a working-tree comparison.
#[derive(Clone, Copy)]
pub(crate) enum AfterSide {
    Blob,
    Worktree,
}

pub(crate) fn is_image_change(path: &GitPath, old_path: Option<&GitPath>) -> bool {
    is_image_path(&path.0) || old_path.is_some_and(|old| is_image_path(&old.0))
}

/// Name the pictures of a binary comparison from the object IDs in Git's `index` line.
/// A text patch of an image-named file keeps its rows and gets no images.
pub(crate) fn attach(
    comparison: &mut Comparison,
    path: &GitPath,
    old_path: Option<&GitPath>,
    after: AfterSide,
) {
    if !patch::is_binary(&comparison.patch) {
        return;
    }
    let Some((old, new)) = index_ids(&comparison.patch) else {
        return;
    };
    let before = old
        .filter(|_| is_image_path(&old_path.unwrap_or(path).0))
        .map(|id| ImageSource::Blob { id });
    let after = new
        .filter(|_| is_image_path(&path.0))
        .map(|id| match after {
            AfterSide::Blob => ImageSource::Blob { id },
            AfterSide::Worktree => ImageSource::Worktree { path: path.clone() },
        });
    if before.is_some() || after.is_some() {
        comparison.images = Some(ImageSides { before, after });
    }
}

/// The old and new object IDs; `None` for a side that does not exist. A deletion followed by an
/// addition (a rename with changed content) prints two headers, so the first ID of each side wins.
/// A header for a symbolic link or submodule names no picture and is skipped, so a file replaced
/// by a link still shows its old side. Unrecognized output returns `None`, which keeps the plain
/// binary summary.
fn index_ids(patch: &str) -> Option<(Option<String>, Option<String>)> {
    let mut in_header = false;
    let mut found = false;
    let mut not_a_file = false;
    let (mut old, mut new) = (None, None);
    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            in_header = true;
            not_a_file = false;
        } else if line.starts_with("Binary files ")
            || line == "GIT binary patch"
            || line.starts_with("@@ ")
        {
            in_header = false;
        } else if in_header && line.contains(" file mode ") {
            not_a_file = line.ends_with(" 120000") || line.ends_with(" 160000");
        } else if in_header
            && !not_a_file
            && let Some(rest) = line.strip_prefix("index ")
        {
            let (first, second) = rest.split_whitespace().next()?.split_once("..")?;
            found = true;
            old = old.or(object_id(first)?);
            new = new.or(object_id(second)?);
        }
    }
    found.then_some((old, new))
}

/// `Ok(None)` for the all-zero ID; the outer `None` is a malformed or abbreviated ID.
fn object_id(id: &str) -> Option<Option<String>> {
    if !matches!(id.len(), 40 | 64) || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some((!id.bytes().all(|byte| byte == b'0')).then(|| id.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comparison(patch: &str) -> Comparison {
        patch::parse("Staged", patch.into(), 100)
    }

    #[test]
    fn image_paths_and_index_lines_are_recognized_strictly() {
        for name in ["a.png", "dir/B.JPEG", "x.WebP", "c\\d.ico", "a.tar.gif"] {
            assert!(is_image_path(name), "{name}");
        }
        for name in ["png", "a.png/b", "a.svg", "a.png.txt", "dir.png/file", ""] {
            assert!(!is_image_path(name), "{name}");
        }
        let (a, b, zero) = ("a".repeat(40), "b".repeat(40), "0".repeat(40));
        let path = GitPath(b"logo.png".to_vec());
        let binary = |header: &str| {
            comparison(&format!(
                "diff --git a/x b/x\n{header}\nBinary files a/x and b/x differ\n"
            ))
        };
        let mut modified = binary(&format!("index {a}..{b} 100644"));
        attach(&mut modified, &path, None, AfterSide::Worktree);
        let sides = modified.images.unwrap();
        assert_eq!(sides.before, Some(ImageSource::Blob { id: a.clone() }));
        assert_eq!(
            sides.after,
            Some(ImageSource::Worktree { path: path.clone() })
        );
        let mut added = binary(&format!("new file mode 100644\nindex {zero}..{b}"));
        attach(&mut added, &path, None, AfterSide::Blob);
        let sides = added.images.unwrap();
        assert_eq!(sides.before, None);
        assert_eq!(sides.after, Some(ImageSource::Blob { id: b.clone() }));
        let mut deleted = binary(&format!("deleted file mode 100644\nindex {a}..{zero}"));
        attach(&mut deleted, &path, None, AfterSide::Worktree);
        assert_eq!(deleted.images.unwrap().after, None);
        // Delete plus add: the rename printed as two headers keeps one ID per side.
        let pair = format!(
            "diff --git a/o.png b/o.png\ndeleted file mode 100644\nindex {a}..{zero}\nBinary files a/o.png and /dev/null differ\ndiff --git a/logo.png b/logo.png\nnew file mode 100644\nindex {zero}..{b}\nBinary files /dev/null and b/logo.png differ\n"
        );
        let mut renamed = comparison(&pair);
        attach(
            &mut renamed,
            &path,
            Some(&GitPath(b"o.png".to_vec())),
            AfterSide::Blob,
        );
        let sides = renamed.images.unwrap();
        assert_eq!(sides.before, Some(ImageSource::Blob { id: a.clone() }));
        assert_eq!(sides.after, Some(ImageSource::Blob { id: b.clone() }));
        // A picture replaced by a symbolic link keeps its old side and has no new picture.
        let mut linked = comparison(&format!(
            "diff --git a/logo.png b/logo.png\ndeleted file mode 100644\nindex {a}..{zero}\nBinary files a/logo.png and /dev/null differ\ndiff --git a/logo.png b/logo.png\nnew file mode 120000\nindex {zero}..{b}\n--- /dev/null\n+++ b/logo.png\n@@ -0,0 +1 @@\n+target\n"
        ));
        attach(&mut linked, &path, None, AfterSide::Worktree);
        let sides = linked.images.unwrap();
        assert_eq!(sides.before, Some(ImageSource::Blob { id: a.clone() }));
        assert_eq!(sides.after, None);
        // Abbreviated IDs, a text patch, a pure rename and non-image paths set nothing.
        for patch in [
            comparison(
                "diff --git a/x b/x\nindex abc..def 100644\nBinary files a/x and b/x differ\n",
            ),
            comparison(&format!(
                "diff --git a/x b/x\nindex {a}..{b}\n@@ -1 +1 @@\n-x\n+y\n"
            )),
            comparison("diff --git a/x b/y\nsimilarity index 100%\nrename from x\nrename to y\n"),
        ] {
            let mut patch = patch;
            attach(&mut patch, &path, None, AfterSide::Blob);
            assert!(patch.images.is_none());
        }
        let mut text = binary(&format!("index {a}..{b}"));
        attach(
            &mut text,
            &GitPath(b"data.bin".to_vec()),
            None,
            AfterSide::Blob,
        );
        assert!(text.images.is_none());
    }
}
