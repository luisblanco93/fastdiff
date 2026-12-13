//! Resolves a local link in a rendered Markdown file to the path of the file it names.
//!
//! Paths are handled as text, not with `std::path`: a Windows GUI shows WSL files by their Linux
//! paths, so the rules depend on the tab, not on the platform the GUI runs on.

/// Path rules for the tab's files: Linux paths for WSL and Linux, Windows paths otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathStyle {
    Posix,
    Windows,
}

impl PathStyle {
    /// WSL files keep their Linux paths, also when the GUI runs on Windows.
    pub(crate) fn of_tab(is_wsl: bool) -> Self {
        if is_wsl || !cfg!(windows) {
            Self::Posix
        } else {
            Self::Windows
        }
    }

    fn separator(self) -> char {
        match self {
            Self::Posix => '/',
            Self::Windows => '\\',
        }
    }

    fn is_separator(self, c: char) -> bool {
        c == '/' || (self == Self::Windows && c == '\\')
    }
}

/// Decodes `%XX` escapes. Returns `None` for a malformed escape or text that is not UTF-8.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = text.get(index + 1..index + 3)?;
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            decoded.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn non_empty_segments(rest: &str, style: PathStyle) -> Vec<&str> {
    rest.split(|c| style.is_separator(c))
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// Splits `C:` off a path that starts with a drive letter. Both characters are ASCII, so the
/// split falls on a character boundary.
fn drive_prefix(path: &str) -> Option<(&str, &str)> {
    let bytes = path.as_bytes();
    (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        .then(|| path.split_at(2))
}

/// Splits an absolute path into its root (`/`, `C:` or `\\server\share`) and its segments.
fn split_absolute(path: &str, style: PathStyle) -> Option<(String, Vec<&str>)> {
    let segments = |rest| non_empty_segments(rest, style);
    match style {
        PathStyle::Posix => path
            .strip_prefix('/')
            .map(|rest| (String::new(), segments(rest))),
        PathStyle::Windows => {
            let unc = path
                .strip_prefix("\\\\")
                .or_else(|| path.strip_prefix("//"));
            if let Some(rest) = unc {
                let mut parts = segments(rest);
                if parts.len() < 2 {
                    return None;
                }
                let share = parts.drain(..2).collect::<Vec<_>>();
                return Some((format!("\\\\{}\\{}", share[0], share[1]), parts));
            }
            let (drive, rest) = drive_prefix(path)?;
            (rest.is_empty() || rest.starts_with(|c| style.is_separator(c)))
                .then(|| (drive.to_owned(), segments(rest)))
        }
    }
}

/// Applies the segments of `relative` to `base`, dropping `.` and resolving `..`. A `..` never
/// removes the first `floor` segments, as `..` at a file system root stays at the root.
fn push_segments<'a>(base: &mut Vec<&'a str>, relative: &'a str, floor: usize, style: PathStyle) {
    for segment in relative.split(|c| style.is_separator(c)) {
        match segment {
            "" | "." => {}
            ".." => {
                if base.len() > floor {
                    base.pop();
                }
            }
            name => base.push(name),
        }
    }
}

/// Whether a decoded Windows link is one fastdiff must not open: a share or device path such as
/// `\\host\share` or `\\?\C:`, a drive-relative path such as `C:x.md`, or a `:` anywhere else,
/// which names an NTFS stream.
fn is_unsafe_windows_link(path: &str) -> bool {
    let style = PathStyle::Windows;
    let mut chars = path.chars();
    if chars.next().is_some_and(|c| style.is_separator(c))
        && chars.next().is_some_and(|c| style.is_separator(c))
    {
        return true;
    }
    match drive_prefix(path) {
        Some((_, rest)) => {
            rest.contains(':') || !(rest.is_empty() || rest.starts_with(|c| style.is_separator(c)))
        }
        None => path.contains(':'),
    }
}

/// The absolute path a local link names, or `None` when it names no file: an empty link, a
/// `#section` of the same document, a folder, or a path that cannot be resolved.
///
/// `document` is the absolute path of the Markdown file. `root` is its repository's root, which a
/// link starting with `/` is relative to, as on GitHub, and which such a link cannot leave;
/// without a repository such a link is an absolute path.
pub(crate) fn resolve(
    document: &str,
    root: Option<&str>,
    link: &str,
    style: PathStyle,
) -> Option<String> {
    let path = link.split(['#', '?']).next().unwrap_or_default();
    // Decoded first, so the checks below also see what an escape hides.
    let path = percent_decode(path)?;
    let last = path
        .rsplit(|c| style.is_separator(c))
        .next()
        .unwrap_or_default();
    if path.contains('\0')
        || matches!(last, "" | "." | "..")
        || (style == PathStyle::Windows && is_unsafe_windows_link(&path))
    {
        return None;
    }
    // A Windows link may name another drive, such as `D:/notes.md`.
    let drive = drive_prefix(&path).filter(|_| style == PathStyle::Windows);
    let (prefix, mut segments, relative, floor) = if let Some((drive, rest)) = drive {
        (drive.to_owned(), Vec::new(), rest, 0)
    } else if path.starts_with(|c| style.is_separator(c)) {
        match root {
            Some(root) => {
                let (prefix, segments) = split_absolute(root, style)?;
                let floor = segments.len();
                (prefix, segments, path.as_str(), floor)
            }
            None => (
                split_absolute(document, style)?.0,
                Vec::new(),
                path.as_str(),
                0,
            ),
        }
    } else {
        let (prefix, mut segments) = split_absolute(document, style)?;
        segments.pop();
        (prefix, segments, path.as_str(), 0)
    };
    push_segments(&mut segments, relative, floor, style);
    if segments.is_empty() {
        return None;
    }
    let separator = style.separator();
    let joined = segments.join(&separator.to_string());
    Some(format!("{prefix}{separator}{joined}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posix(document: &str, root: Option<&str>, link: &str) -> Option<String> {
        resolve(document, root, link, PathStyle::Posix)
    }

    #[test]
    fn a_relative_link_resolves_against_the_documents_folder() {
        let document = "/repo/docs/guide.md";
        assert_eq!(
            posix(document, None, "usage.md").as_deref(),
            Some("/repo/docs/usage.md")
        );
        assert_eq!(
            posix(document, None, "./a/b.md").as_deref(),
            Some("/repo/docs/a/b.md")
        );
        assert_eq!(
            posix(document, None, "../README.md").as_deref(),
            Some("/repo/README.md")
        );
        assert_eq!(
            posix(document, None, "../../../../x.md").as_deref(),
            Some("/x.md")
        );
        assert_eq!(
            posix(document, None, "a//b/../c.md").as_deref(),
            Some("/repo/docs/a/c.md")
        );
    }

    #[test]
    fn fragments_queries_and_escapes_are_handled() {
        let document = "/repo/README.md";
        assert_eq!(
            posix(document, None, "docs/usage.md#theme").as_deref(),
            Some("/repo/docs/usage.md")
        );
        assert_eq!(
            posix(document, None, "a.md?plain=1").as_deref(),
            Some("/repo/a.md")
        );
        assert_eq!(
            posix(document, None, "my%20notes.md").as_deref(),
            Some("/repo/my notes.md")
        );
        assert_eq!(
            posix(document, None, "caf%C3%A9.md").as_deref(),
            Some("/repo/café.md")
        );
    }

    #[test]
    fn a_link_that_names_no_file_resolves_to_nothing() {
        let document = "/repo/README.md";
        for link in [
            "", "#section", "?x", "docs/", "%zz.md", "%FF.md", "a%00.md", ".", "/", "a/..",
            "%+1.md",
        ] {
            assert_eq!(posix(document, None, link), None, "{link:?}");
        }
        assert_eq!(posix(document, Some("/repo"), "/"), None);
        assert_eq!(posix("relative.md", None, "a.md"), None);
    }

    #[test]
    fn a_leading_slash_is_the_repository_root_or_else_an_absolute_path() {
        let document = "/repo/docs/guide.md";
        assert_eq!(
            posix(document, Some("/repo"), "/src/main.rs").as_deref(),
            Some("/repo/src/main.rs")
        );
        // As on GitHub, a root link stays in the repository.
        assert_eq!(
            posix(document, Some("/repo"), "/../etc/x.md").as_deref(),
            Some("/repo/etc/x.md")
        );
        assert_eq!(
            posix(document, None, "/etc/hosts").as_deref(),
            Some("/etc/hosts")
        );
    }

    #[test]
    fn windows_paths_keep_their_drive_or_share_and_accept_both_separators() {
        let windows = |document, root, link| resolve(document, root, link, PathStyle::Windows);
        assert_eq!(
            windows("C:\\repo\\docs\\guide.md", None, "../src/main.rs").as_deref(),
            Some("C:\\repo\\src\\main.rs")
        );
        assert_eq!(
            windows("C:\\repo\\README.md", Some("C:\\repo"), "/docs\\usage.md").as_deref(),
            Some("C:\\repo\\docs\\usage.md")
        );
        assert_eq!(
            windows("C:\\repo\\README.md", None, "/x.md").as_deref(),
            Some("C:\\x.md")
        );
        assert_eq!(
            windows("C:\\repo\\README.md", None, "D:/other/y.md").as_deref(),
            Some("D:\\other\\y.md")
        );
        assert_eq!(
            windows("\\\\server\\share\\docs\\a.md", None, "../../../b.md").as_deref(),
            Some("\\\\server\\share\\b.md")
        );
        for (link, path) in [
            ("résumé.md", "C:\\repo\\résumé.md"),
            ("日本.md", "C:\\repo\\日本.md"),
            ("a日/b.md", "C:\\repo\\a日\\b.md"),
        ] {
            assert_eq!(
                windows("C:\\repo\\README.md", None, link).as_deref(),
                Some(path),
                "{link}"
            );
        }
    }

    #[test]
    fn windows_links_never_name_a_share_a_device_or_a_stream() {
        let windows = |link| resolve("C:\\repo\\README.md", None, link, PathStyle::Windows);
        for link in [
            "%5C%5Chost%5Cshare%5Cx.md",
            "%2F%2Fhost/share/x.md",
            "/%2Fhost/share/x.md",
            "%5C%5C.%5Cpipe%5Cn",
            "%5C%5C%3F%5CC:%5Cx.md",
            "C:x.md",
            "x.md:stream",
            "a/..",
        ] {
            assert_eq!(windows(link), None, "{link}");
        }
    }
}
