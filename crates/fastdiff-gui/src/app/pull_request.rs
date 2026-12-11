//! What a pull request tab shows: its name in the tab strip and the header above the changes.
use super::ReviewTab;
use fastdiff_core::{PullRequestInfo, PullRequestSpec};

impl ReviewTab {
    pub(super) fn is_pull_request(&self) -> bool {
        self.request.pull_request.is_some()
    }

    /// The tab name: "PR #123", with the title once it is known.
    pub(super) fn pull_request_label(&self) -> Option<String> {
        let spec = self.request.pull_request.as_ref()?;
        let title = self
            .pull_request
            .as_ref()
            .and_then(|info| info.title.as_deref());
        Some(label(spec.number, title))
    }

    /// One line above the changes with what is known about the pull request.
    pub(super) fn pull_request_header(&self) -> Option<String> {
        let spec = self.request.pull_request.as_ref()?;
        Some(header(spec.number, self.pull_request.as_ref()))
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

fn label(number: u64, title: Option<&str>) -> String {
    match title {
        Some(title) => format!("PR #{number}: {title}"),
        None => format!("PR #{number}"),
    }
}

fn header(number: u64, info: Option<&PullRequestInfo>) -> String {
    let Some(info) = info else {
        return format!("PR #{number}");
    };
    let mut parts = vec![label(number, info.title.as_deref())];
    match (&info.base, &info.head) {
        (Some(base), Some(head)) => parts.push(format!("{base} \u{2190} {head}")),
        (Some(base), None) => parts.push(format!("into {base}")),
        _ => {}
    }
    if let Some(author) = &info.author {
        parts.push(format!("by {author}"));
    }
    if let Some(state) = &info.state {
        parts.push(state.clone());
    }
    parts.join("  \u{b7}  ")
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
}
