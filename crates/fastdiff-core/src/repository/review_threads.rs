//! Review threads of a GitHub pull request, read with the GitHub CLI. Nothing is written to GitHub.
use super::{Repository, pull_request::clean};
use crate::{
    CancelToken, Error, PullRequestSpec, Result, ReviewComment, ReviewThread, ReviewThreads,
    process::run_network,
};
use serde::Deserialize;
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// REST has no resolved state, so this needs GraphQL.
const QUERY: &str = "query($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) {
    headRefOid
    reviewThreads(first: 50, after: $after) {
      pageInfo { hasNextPage endCursor }
      nodes {
        isResolved isOutdated path line startLine originalLine diffSide subjectType
        comments(first: 50) {
          totalCount
          nodes { author { login } body createdAt url diffHunk }
        }
      }
    }
  } }
}";
/// For all pages together. The WSL client waits a little longer, so this one ends first.
const TIMEOUT: Duration = Duration::from_secs(60);
const PAGE_LIMIT: usize = 8 * 1024 * 1024;
/// Keeps the answer well under the helper's 32 MiB message limit.
const TOTAL_LIMIT: usize = 12 * 1024 * 1024;
const MAX_PAGES: usize = 10;
const EXCERPT_LINES: usize = 4;
const EXCERPT_LINE_CHARS: usize = 400;

#[derive(Deserialize)]
struct Answer {
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    repository: GhRepository,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhRepository {
    pull_request: GhPullRequest,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhPullRequest {
    head_ref_oid: String,
    review_threads: GhThreads,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhThreads {
    page_info: PageInfo,
    nodes: Vec<GhThread>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhThread {
    is_resolved: bool,
    is_outdated: bool,
    path: String,
    line: Option<usize>,
    start_line: Option<usize>,
    original_line: Option<usize>,
    diff_side: Option<String>,
    subject_type: Option<String>,
    comments: GhComments,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhComments {
    total_count: usize,
    nodes: Vec<GhComment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhComment {
    author: Option<GhAuthor>,
    body: String,
    created_at: String,
    url: String,
    diff_hunk: String,
}

#[derive(Deserialize)]
struct GhAuthor {
    login: String,
}

impl GhThread {
    fn into_thread(self) -> Option<ReviewThread> {
        let first = self.comments.nodes.first()?;
        let outdated = self.is_outdated;
        // GitHub also sends a start for some one-line comments.
        let start_line = self.start_line.filter(|start| Some(*start) != self.line);
        Some(ReviewThread {
            line: self.line.filter(|_| !outdated),
            start_line,
            original_line: self.original_line,
            old_side: self.diff_side.as_deref() == Some("LEFT"),
            whole_file: self.subject_type.as_deref() == Some("FILE"),
            resolved: self.is_resolved,
            outdated,
            // Only shown for code that is gone from the diff.
            excerpt: if outdated {
                last_lines(&first.diff_hunk)
            } else {
                Vec::new()
            },
            url: first.url.clone(),
            total_comments: self.comments.total_count.max(self.comments.nodes.len()),
            comments: self
                .comments
                .nodes
                .into_iter()
                .map(|comment| ReviewComment {
                    // GitHub shows deleted accounts as "ghost".
                    author: comment
                        .author
                        .map_or_else(|| "ghost".into(), |author| clean(&author.login)),
                    body: without_controls(&comment.body),
                    created_at: comment.created_at,
                })
                .collect(),
            path: self.path,
        })
    }
}

impl Repository {
    /// Reads the review threads of a pull request that `pull_request` fetched before. Everything
    /// that keeps them from loading is in the result, so the diff is never affected.
    pub fn review_threads(
        &self,
        spec: &PullRequestSpec,
        cancel: &CancelToken,
    ) -> Result<ReviewThreads> {
        cancel.check()?;
        spec.validate()?;
        let Some(slug) = self.pull_request_remote(spec, cancel)?.into_slug() else {
            return Ok(ReviewThreads::default());
        };
        let deadline = Instant::now() + TIMEOUT;
        let mut result = ReviewThreads::default();
        let mut head = None;
        let mut after: Option<String> = None;
        let mut total = 0;
        for page in 0.. {
            if page == MAX_PAGES || total >= TOTAL_LIMIT {
                result.incomplete = true;
                break;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let answer =
                self.review_threads_page(&slug, spec.number, after.as_deref(), remaining, cancel)?;
            let (pull, bytes) = match answer {
                Ok(answer) => answer,
                Err(_) if page > 0 => {
                    result.incomplete = true;
                    break;
                }
                Err(reason) => {
                    result.unavailable = Some(reason);
                    return Ok(result);
                }
            };
            total += bytes;
            head.get_or_insert(pull.head_ref_oid);
            let threads = pull.review_threads;
            result
                .threads
                .extend(threads.nodes.into_iter().filter_map(GhThread::into_thread));
            match threads.page_info {
                PageInfo {
                    has_next_page: true,
                    end_cursor: Some(cursor),
                } => after = Some(cursor),
                _ => break,
            }
        }
        // Line numbers belong to GitHub's head, which may be newer than the commits fetched here.
        let fetched =
            self.commit_id(&format!("refs/fastdiff/pull/{}/head", spec.number), cancel)?;
        result.stale = head != fetched;
        Ok(result)
    }

    /// One page and its size, or why it could not be read.
    fn review_threads_page(
        &self,
        slug: &str,
        number: u64,
        after: Option<&str>,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<std::result::Result<(GhPullRequest, usize), String>> {
        let (owner, name) = slug.split_once('/').unwrap_or_default();
        let mut command = Command::new("gh");
        // `-f` sends the text as it is; only `-F` gives `@` and numbers a meaning.
        command
            .current_dir(&self.root)
            .args(["api", "graphql", "--hostname", "github.com"])
            .args(["-f", &format!("query={QUERY}")])
            .args(["-f", &format!("owner={owner}")])
            .args(["-f", &format!("name={name}")])
            .args(["-F", &format!("number={number}")])
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .stdin(Stdio::null());
        if let Some(after) = after {
            command.args(["-f", &format!("after={after}")]);
        }
        let output = match run_network(command, PAGE_LIMIT, cancel, timeout) {
            Err(Error::GitUnavailable(_)) => {
                return Ok(Err("The GitHub CLI (gh) is not installed.".into()));
            }
            Err(Error::OutputLimit) => {
                return Ok(Err(
                    "The comments exceed the automatic loading limit.".into()
                ));
            }
            result => result?,
        };
        if output.timed_out {
            return Ok(Err(format!(
                "GitHub did not answer within {} s. Press F5 to try again.",
                TIMEOUT.as_secs()
            )));
        }
        if !output.status.success() {
            let text = String::from_utf8_lossy(&output.stderr);
            let reason = text.lines().find(|line| !line.trim().is_empty());
            return Ok(Err(format!(
                "The GitHub CLI failed: {}. Check gh auth status, then press F5.",
                clean(reason.unwrap_or("no details")).trim_end_matches('.')
            )));
        }
        Ok(serde_json::from_slice::<Answer>(&output.stdout)
            .map(|answer| (answer.data.repository.pull_request, output.stdout.len()))
            .map_err(|_| "GitHub sent an answer fastdiff does not understand.".into()))
    }
}

/// Markdown needs its line breaks and tabs; nothing else that is invisible belongs in a comment.
fn without_controls(text: &str) -> String {
    text.chars()
        .filter(|c| matches!(c, '\n' | '\t') || !c.is_control())
        .collect()
}

/// The end of a diff hunk: the commented line is its last one.
fn last_lines(hunk: &str) -> Vec<String> {
    let lines: Vec<&str> = hunk
        .lines()
        .filter(|line| !line.starts_with("@@"))
        .collect();
    lines[lines.len().saturating_sub(EXCERPT_LINES)..]
        .iter()
        .map(|line| {
            let line: String = line.chars().take(EXCERPT_LINE_CHARS).collect();
            without_controls(&line.replace('\t', "    "))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_answers_keep_side_state_and_the_code_of_outdated_threads() {
        let json = br#"{"data":{"repository":{"pullRequest":{"headRefOid":"abc","reviewThreads":{
            "pageInfo":{"hasNextPage":true,"endCursor":"next"},"nodes":[
            {"isResolved":false,"isOutdated":false,"path":"a.rs","line":7,"startLine":7,
             "originalLine":7,"diffSide":"LEFT","subjectType":"LINE","comments":{"totalCount":60,
             "nodes":[{"author":null,"body":"x\r\n\ty\u0007","createdAt":"2026-12-10T09:00:00Z",
             "url":"https://github.com/o/r/pull/1#discussion_r1","diffHunk":"@@ -1 +1 @@\n a"}]}},
            {"isResolved":true,"isOutdated":true,"path":"a.rs","line":4,"startLine":null,
             "originalLine":3,"diffSide":"RIGHT","subjectType":"LINE","comments":{"totalCount":1,
             "nodes":[{"author":{"login":"ana"},"body":"b","createdAt":"","url":"",
             "diffHunk":"@@ -1 +1 @@\n 1\n 2\n a\n-b\n+\tc"}]}},
            {"isResolved":false,"isOutdated":false,"path":"b.rs","line":null,"startLine":null,
             "originalLine":null,"diffSide":"RIGHT","subjectType":"FILE",
             "comments":{"totalCount":0,"nodes":[]}}]}}}}}"#;
        let pull = serde_json::from_slice::<Answer>(json)
            .unwrap()
            .data
            .repository
            .pull_request;
        assert_eq!(pull.head_ref_oid, "abc");
        assert_eq!(
            pull.review_threads.page_info.end_cursor.as_deref(),
            Some("next")
        );
        let threads: Vec<_> = pull
            .review_threads
            .nodes
            .into_iter()
            .filter_map(GhThread::into_thread)
            .collect();
        // A thread whose comments were all deleted is left out.
        let [live, outdated] = &threads[..] else {
            panic!("two threads")
        };
        assert_eq!(
            (live.line, live.start_line, live.old_side),
            (Some(7), None, true)
        );
        assert_eq!(live.comments[0].author, "ghost");
        assert_eq!(live.comments[0].body, "x\n\ty");
        assert_eq!((live.total_comments, live.excerpt.len()), (60, 0));
        assert!(outdated.resolved && outdated.line.is_none());
        assert_eq!(outdated.excerpt, [" 2", " a", "-b", "+    c"]);
        assert!(serde_json::from_slice::<Answer>(br#"{"data":{"repository":null}}"#).is_err());
    }
}
