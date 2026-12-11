//! What a pull request tab shows: its name in the tab strip and the header above the changes.
use super::ReviewTab;
use fastdiff_core::PullRequestInfo;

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
