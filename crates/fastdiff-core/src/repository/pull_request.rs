//! GitHub pull requests: fetch the head and target commits into `refs/fastdiff/` and compare them.
use super::{Repository, ReviewMetadata, parse_commit_id};
use crate::{
    CancelToken, Error, FileChange, PullRequestInfo, PullRequestSpec, PullRequestStatus, Result,
    process::{GitOutput, checked, git_command, run, run_network},
};
use serde::Deserialize;
use std::{
    process::{Command, Stdio},
    time::Duration,
};

const DEFAULT_REMOTE: &str = "origin";
const SMALL_OUTPUT_LIMIT: usize = 64 * 1024;
const GH_OUTPUT_LIMIT: usize = 256 * 1024;
const GH_FIELDS: &str = "number,title,author,state,isDraft,baseRefName,headRefName";
/// Same bound as the WSL helper's wait for a pull request.
const NETWORK_TIMEOUT: Duration = Duration::from_secs(180);
const NULL_DEVICE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };
const TEXT_LIMIT: usize = 200;
const EXTRA_CHANGES: &str = "Comparing against the default branch: pull requests that target another branch may show extra changes.";
const DETAILS_NOTICE: &str = "Pull request details and review comments unavailable (the GitHub CLI gh is missing, not signed in, or cannot see this pull request).";
const NOT_GITHUB_NOTICE: &str = "Pull request details are only available for GitHub remotes.";

/// A failure that is shown as a notice instead of an error, so the tab still opens.
enum Failure {
    Unavailable(String),
    Error(Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::OutputLimit => Self::Unavailable(
                "Pull request unavailable: Git output exceeds the automatic loading limit.".into(),
            ),
            error => Self::Error(error),
        }
    }
}

type Step<T> = std::result::Result<T, Failure>;

pub(super) struct Remote {
    name: String,
    is_origin: bool,
    /// `owner/repo` when the remote is a GitHub repository.
    slug: Option<String>,
}

impl Remote {
    pub(super) fn into_slug(self) -> Option<String> {
        self.slug
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhPullRequest {
    number: u64,
    title: Option<String>,
    author: Option<GhAuthor>,
    state: Option<String>,
    is_draft: Option<bool>,
    base_ref_name: String,
    head_ref_name: Option<String>,
}

impl GhPullRequest {
    /// Copies the details into `info`, bounded and without control characters.
    fn fill(self, info: &mut PullRequestInfo) {
        info.title = self.title.map(|title| clean(&title));
        info.author = self
            .author
            .and_then(|author| author.login)
            .map(|login| clean(&login));
        info.state = self.state.map(|state| clean(&state).to_ascii_lowercase());
        if info.state.as_deref() == Some("open") && self.is_draft == Some(true) {
            info.state = Some("draft".into());
        }
        info.base = Some(self.base_ref_name);
        info.head = self.head_ref_name.map(|head| clean(&head));
    }
}

#[derive(Deserialize)]
struct GhAuthor {
    login: Option<String>,
}

impl PullRequestSpec {
    /// Checks a spec that crossed a process boundary.
    pub fn validate(&self) -> Result<()> {
        let valid_repository = self.repository.as_deref().is_none_or(|repository| {
            repository
                .split_once('/')
                .is_some_and(|(owner, repo)| is_github_name(owner) && is_github_name(repo))
        });
        if self.number == 0 || !valid_repository {
            return Err(Error::InvalidData("invalid pull request".into()));
        }
        Ok(())
    }

    /// Accepts `https://github.com/<owner>/<repo>/pull/<n>` with an optional `/files`,
    /// `/commits` or `/checks` tab, trailing slash, query, and fragment.
    pub fn from_link(link: &str) -> Result<Self> {
        let invalid = || {
            Error::PullRequest(format!(
                "Not a GitHub pull request link: {link}. Expected https://github.com/<owner>/<repo>/pull/<number>."
            ))
        };
        let link = link.trim();
        let (scheme, rest) = link.split_once("://").ok_or_else(invalid)?;
        if !scheme.eq_ignore_ascii_case("https") {
            return Err(invalid());
        }
        let rest = rest.split(['#', '?']).next().unwrap_or_default();
        let mut segments = rest.split('/');
        let host = segments.next().unwrap_or_default();
        if !host.eq_ignore_ascii_case("github.com") {
            return Err(invalid());
        }
        let (owner, repo, kind, number) = (
            segments.next(),
            segments.next(),
            segments.next(),
            segments.next(),
        );
        let (Some(owner), Some(repo), Some("pull"), Some(number)) = (owner, repo, kind, number)
        else {
            return Err(invalid());
        };
        let tab_ok = match segments.next() {
            None | Some("" | "files" | "commits" | "checks") => true,
            Some(_) => false,
        };
        let trailing_ok = segments.all(str::is_empty);
        let number = number
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| number.parse::<u64>().ok())
            .flatten()
            .filter(|number| *number > 0);
        match number {
            Some(number)
                if tab_ok && trailing_ok && is_github_name(owner) && is_github_name(repo) =>
            {
                Ok(Self {
                    repository: Some(format!("{owner}/{repo}")),
                    number,
                })
            }
            _ => Err(invalid()),
        }
    }
}

impl Repository {
    /// Fetches the pull request into `refs/fastdiff/pull/<n>/` and lists its changed files.
    /// Network, authentication, and missing-PR failures are notices; the tab still opens.
    pub fn pull_request(
        &self,
        spec: &PullRequestSpec,
        cancel: &CancelToken,
    ) -> Result<PullRequestStatus> {
        cancel.check()?;
        spec.validate()?;
        let remote = self.pull_request_remote(spec, cancel)?;
        let mut info = PullRequestInfo {
            number: spec.number,
            repository: remote.slug.clone(),
            via_origin: remote.is_origin,
            title: None,
            author: None,
            state: None,
            base: None,
            head: None,
        };
        let details = match &remote.slug {
            Some(slug) => self.gh_details(slug, spec.number, cancel)?,
            None => None,
        };
        let notice = match details {
            Some(details) => {
                details.fill(&mut info);
                None
            }
            None if remote.slug.is_some() => Some(format!("{DETAILS_NOTICE} {EXTRA_CHANGES}")),
            None => Some(format!("{NOT_GITHUB_NOTICE} {EXTRA_CHANGES}")),
        };
        match self.compare_pull_request(&remote, spec.number, &mut info, cancel) {
            Ok(files) => Ok(PullRequestStatus {
                files,
                notice,
                info,
            }),
            Err(Failure::Unavailable(message)) => Ok(PullRequestStatus {
                files: Vec::new(),
                notice: Some(message),
                info,
            }),
            Err(Failure::Error(error)) => Err(error),
        }
    }

    fn compare_pull_request(
        &self,
        remote: &Remote,
        number: u64,
        info: &mut PullRequestInfo,
        cancel: &CancelToken,
    ) -> Step<Vec<FileChange>> {
        let base = match info.base.clone() {
            Some(base) => base,
            None => {
                let base = self.default_branch(&remote.name, cancel)?;
                info.base = Some(base.clone());
                base
            }
        };
        self.validate_branch_name(&base, cancel)?;
        let (head, base_id) = self.fetch_pull_refs(&remote.name, number, &base, cancel)?;
        let mut command = git_command(&self.root);
        command.args(["merge-base", &base_id, &head]);
        let output = run(command, SMALL_OUTPUT_LIMIT, cancel)?;
        if output.status.code() == Some(1) {
            return Err(Failure::Unavailable(format!(
                "Pull request #{number} unavailable: it shares no history with {base}."
            )));
        }
        let merge_base = parse_commit_id(&checked(output)?)?;
        if self.copy.is_some() {
            self.fetch_changed_contents(&merge_base, &head, number, cancel)?;
        }
        let mut metadata = ReviewMetadata::default();
        let files = self.committed_changes(&merge_base, &head, &mut metadata, cancel)?;
        self.remember_filter_overrides(&metadata);
        Ok(files)
    }

    /// Fetches the pull request head and its target branch into `refs/fastdiff/pull/<n>/` and
    /// returns their commit IDs.
    fn fetch_pull_refs(
        &self,
        remote: &str,
        number: u64,
        base: &str,
        cancel: &CancelToken,
    ) -> Step<(String, String)> {
        let head_ref = format!("refs/fastdiff/pull/{number}/head");
        let base_ref = format!("refs/fastdiff/pull/{number}/base");
        let mut command = self.network_command();
        // An empty refmap stops Git from also updating remote-tracking branches.
        command
            .args([
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-write-fetch-head",
                "--no-recurse-submodules",
                "--refmap=",
            ])
            .arg(remote)
            .arg(format!("+refs/pull/{number}/head:{head_ref}"))
            .arg(format!("+refs/heads/{base}:{base_ref}"));
        let output = run_network(command, SMALL_OUTPUT_LIMIT, cancel, NETWORK_TIMEOUT)?;
        if !output.status.success() || output.timed_out {
            return Err(Failure::Unavailable(format!(
                "Pull request #{number} unavailable: fetching from {} {}",
                self.remote_label(remote),
                self.failure_reason(&output)
            )));
        }
        match (
            self.commit_id(&head_ref, cancel)?,
            self.commit_id(&base_ref, cancel)?,
        ) {
            (Some(head), Some(base)) => Ok((head, base)),
            _ => Err(Failure::Unavailable(format!(
                "Pull request #{number} unavailable: the fetch did not produce both commits."
            ))),
        }
    }

    /// Reads configured remotes only; no network access.
    pub(super) fn pull_request_remote(
        &self,
        spec: &PullRequestSpec,
        cancel: &CancelToken,
    ) -> Result<Remote> {
        let remotes = self.remote_urls(cancel)?;
        // A copy is only reachable through its link, never through `--pr`, so its tab must not
        // match a later `--pr 5` from the same folder.
        let copy = self.copy.is_some();
        let Some(repository) = &spec.repository else {
            let (name, url) = remotes
                .iter()
                .find(|(name, _)| name == DEFAULT_REMOTE)
                .ok_or_else(|| {
                    Error::PullRequest(format!(
                        "This repository has no remote named {DEFAULT_REMOTE}. Open the pull request link instead."
                    ))
                })?;
            return Ok(Remote {
                name: name.clone(),
                is_origin: !copy,
                slug: github_slug(url).map(|(owner, repo)| format!("{owner}/{repo}")),
            });
        };
        if copy {
            // Created from the link, so `origin` is the repository; tests point it elsewhere.
            let url = remotes
                .iter()
                .find(|(name, _)| name == DEFAULT_REMOTE)
                .map(|(_, url)| url.as_str())
                .unwrap_or_default();
            return Ok(Remote {
                name: DEFAULT_REMOTE.into(),
                is_origin: false,
                slug: github_slug(url).map(|(owner, repo)| format!("{owner}/{repo}")),
            });
        }
        find_remote(&remotes, repository).ok_or_else(|| {
            Error::PullRequest(format!(
                "This repository has no remote for {repository}. Open the pull request from a clone of {repository}, or add it with git remote add."
            ))
        })
    }

    /// Downloads the contents of every changed file in one batch. Without this, Git would fetch
    /// missing contents one at a time while the diff is computed, outside the time limit.
    fn fetch_changed_contents(
        &self,
        merge_base: &str,
        head: &str,
        number: u64,
        cancel: &CancelToken,
    ) -> Step<()> {
        let mut command = self.network_command();
        command
            .args([
                "diff",
                "--shortstat",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
            ])
            .arg(merge_base)
            .arg(head);
        let output = run_network(command, SMALL_OUTPUT_LIMIT, cancel, NETWORK_TIMEOUT)?;
        if !output.status.success() || output.timed_out {
            return Err(Failure::Unavailable(format!(
                "Pull request #{number} unavailable: downloading the changed files {}",
                self.failure_reason(&output)
            )));
        }
        Ok(())
    }

    /// A Git command for the network. Its overrides keep it from running hooks or background
    /// maintenance in the repository; a copy also never opens a credential window.
    fn network_command(&self) -> Command {
        let mut command = git_command(&self.root);
        command
            .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false", "-c"])
            .arg(format!("core.hooksPath={NULL_DEVICE}"));
        if self.copy.is_some() {
            // No credential or passphrase window: an editor's terminal exports GIT_ASKPASS, and
            // empty values stop Git and ssh from using any askpass program.
            command
                .args(["-c", "core.askPass="])
                .env("GCM_INTERACTIVE", "never")
                .env("GIT_ASKPASS", "")
                .env("SSH_ASKPASS", "")
                .env("SSH_ASKPASS_REQUIRE", "never");
        }
        command
    }

    /// What a notice calls the remote: the repository for a copy, otherwise the remote's name.
    fn remote_label(&self, remote: &str) -> String {
        match &self.copy {
            Some(copy) => copy.slug.clone(),
            None => remote.to_owned(),
        }
    }

    /// Why a network command failed, for the end of a notice sentence.
    fn failure_reason(&self, output: &GitOutput) -> String {
        let reason = if output.timed_out {
            format!("timed out after {} s", NETWORK_TIMEOUT.as_secs())
        } else {
            format!("failed: {}", summarize(&output.stderr))
        };
        match &self.copy {
            Some(copy) if output.timed_out => format!(
                "{reason}. {} may be too large to download here: clone it and open the link from the clone.",
                copy.slug
            ),
            Some(copy) => format!(
                "{reason}. Check the link; for a private repository run gh auth login, or sign in with Git. Repository: {}.",
                copy.slug
            ),
            None => reason,
        }
    }

    /// `git remote -v` applies `url.<base>.insteadOf` rewrites, unlike the raw config.
    pub(super) fn remote_urls(&self, cancel: &CancelToken) -> Result<Vec<(String, String)>> {
        let mut command = git_command(&self.root);
        command.args(["remote", "-v"]);
        let bytes = checked(run(command, SMALL_OUTPUT_LIMIT, cancel)?)?;
        Ok(parse_remote_urls(&String::from_utf8_lossy(&bytes)))
    }

    /// Details are optional: a missing or unauthenticated `gh` never fails the open.
    fn gh_details(
        &self,
        slug: &str,
        number: u64,
        cancel: &CancelToken,
    ) -> Result<Option<GhPullRequest>> {
        let mut command = Command::new("gh");
        command
            .current_dir(&self.root)
            .args(["pr", "view"])
            .arg(number.to_string())
            .args(["--repo", &format!("github.com/{slug}"), "--json", GH_FIELDS])
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .stdin(Stdio::null());
        let output = match run_network(command, GH_OUTPUT_LIMIT, cancel, NETWORK_TIMEOUT) {
            Err(Error::GitUnavailable(_) | Error::OutputLimit) => return Ok(None),
            result => result?,
        };
        if output.timed_out || !output.status.success() {
            return Ok(None);
        }
        Ok(parse_gh_details(&output.stdout, number))
    }

    /// The remote's default branch, from the local `refs/remotes/<remote>/HEAD` when set.
    fn default_branch(&self, remote: &str, cancel: &CancelToken) -> Step<String> {
        let mut command = git_command(&self.root);
        command.args(["symbolic-ref", "--quiet"]);
        command.arg(format!("refs/remotes/{remote}/HEAD"));
        let output = run(command, SMALL_OUTPUT_LIMIT, cancel)?;
        if output.status.success() {
            let target = String::from_utf8_lossy(&output.stdout);
            let prefix = format!("refs/remotes/{remote}/");
            if let Some(branch) = target.trim().strip_prefix(&prefix) {
                return Ok(branch.to_owned());
            }
        }
        let mut command = self.network_command();
        command.args(["ls-remote", "--symref", remote, "HEAD"]);
        let output = run_network(command, SMALL_OUTPUT_LIMIT, cancel, NETWORK_TIMEOUT)?;
        if !output.status.success() || output.timed_out {
            return Err(Failure::Unavailable(format!(
                "Pull request unavailable: reading the default branch of {} {}",
                self.remote_label(remote),
                self.failure_reason(&output)
            )));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        text.lines()
            .find_map(|line| {
                line.strip_prefix("ref: refs/heads/")
                    .and_then(|rest| rest.strip_suffix("\tHEAD"))
            })
            .map(str::to_owned)
            .ok_or_else(|| {
                Failure::Unavailable(format!(
                    "Pull request unavailable: could not determine the default branch of {remote}."
                ))
            })
    }

    /// The name goes into a refspec, so reject anything Git would not accept as a branch.
    fn validate_branch_name(&self, branch: &str, cancel: &CancelToken) -> Step<()> {
        let mut command = git_command(&self.root);
        command.args(["check-ref-format"]);
        command.arg(format!("refs/heads/{branch}"));
        if run(command, SMALL_OUTPUT_LIMIT, cancel)?.status.success() {
            Ok(())
        } else {
            Err(Failure::Unavailable(format!(
                "Pull request unavailable: {branch:?} is not a valid branch name."
            )))
        }
    }
}

/// The fetch URL of each remote in `git remote -v` output. A partial clone appends its filter,
/// as in `origin\thttps://example.test/r.git (fetch) [blob:none]`.
fn parse_remote_urls(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once('\t')?;
            let (url, _) = rest.split_once(" (fetch)")?;
            (!name.starts_with('-')).then(|| (name.to_owned(), url.to_owned()))
        })
        .collect()
}

fn parse_gh_details(json: &[u8], number: u64) -> Option<GhPullRequest> {
    serde_json::from_slice::<GhPullRequest>(json)
        .ok()
        .filter(|details| details.number == number)
}

/// Text shown in the tab: control characters (including newlines) become spaces and the length
/// is bounded.
pub(super) fn clean(text: &str) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let text = text.trim();
    if text.chars().count() > TEXT_LIMIT {
        let mut cut: String = text.chars().take(TEXT_LIMIT).collect();
        cut.push('\u{2026}');
        cut
    } else {
        text.to_owned()
    }
}

/// One line of Git's error output, bounded for display in a notice.
fn summarize(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = lines.clone().next();
    let line = lines
        .find(|line| line.starts_with("fatal:"))
        .or(first)
        .unwrap_or("no details from Git");
    line.chars().take(300).collect()
}

/// GitHub owner and repository names: ASCII letters, digits, `.`, `_`, and `-`.
fn is_github_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// The remote for `repository` (`owner/repo`, any case); `origin` wins over other matches.
pub(super) fn find_remote(remotes: &[(String, String)], repository: &str) -> Option<Remote> {
    let (owner, repo) = repository.split_once('/').unwrap_or_default();
    let matches = |url: &str| {
        github_slug(url).is_some_and(|(found_owner, found_repo)| {
            found_owner.eq_ignore_ascii_case(owner) && found_repo.eq_ignore_ascii_case(repo)
        })
    };
    let (name, _) = remotes
        .iter()
        .filter(|(_, url)| matches(url))
        .min_by_key(|(name, _)| name != DEFAULT_REMOTE)?;
    Some(Remote {
        name: name.clone(),
        is_origin: name == DEFAULT_REMOTE,
        slug: Some(format!("{owner}/{repo}")),
    })
}

/// The `owner/repo` of a GitHub remote URL (HTTPS, `git@github.com:`, or `ssh://`).
fn github_slug(url: &str) -> Option<(String, String)> {
    let (authority, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            if !["https", "http", "ssh", "git"]
                .iter()
                .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
            {
                return None;
            }
            let (authority, path) = rest.split_once('/')?;
            // Drop an explicit port; scp-style URLs use ':' as the path separator instead.
            (authority.split(':').next()?, path)
        }
        None => url.split_once(':')?,
    };
    let host = authority.rsplit('@').next()?;
    if !host.eq_ignore_ascii_case("github.com") {
        return None;
    }
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = path.split_once('/')?;
    (is_github_name(owner) && is_github_name(repo)).then(|| (owner.to_owned(), repo.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_remotes_and_gh_details_are_parsed_strictly() {
        let spec = |repository: &str, number| PullRequestSpec {
            repository: Some(repository.into()),
            number,
        };
        for link in [
            "https://github.com/octo/Hello-World.rs/pull/12",
            "https://github.com/octo/Hello-World.rs/pull/12/",
            "https://github.com/octo/Hello-World.rs/pull/12/files",
            "https://github.com/octo/Hello-World.rs/pull/12/commits?x=1#diff-abc",
            "https://GitHub.com/octo/Hello-World.rs/pull/12/checks",
            " https://github.com/octo/Hello-World.rs/pull/12#issuecomment-1 ",
        ] {
            assert_eq!(
                PullRequestSpec::from_link(link).unwrap(),
                spec("octo/Hello-World.rs", 12),
                "{link}"
            );
        }
        for link in [
            "http://github.com/octo/repo/pull/1",
            "https://gitlab.com/octo/repo/pull/1",
            "https://github.com.evil.example/octo/repo/pull/1",
            "https://user@github.com/octo/repo/pull/1",
            "https://github.com/octo/repo/pull/0",
            "https://github.com/octo/repo/pull/+1",
            "https://github.com/octo/repo/pull/abc",
            "https://github.com/octo/repo/pull/99999999999999999999999",
            "https://github.com/octo/repo/issues/1",
            "https://github.com/octo/repo/pull/1/unknown",
            "https://github.com/octo/repo/pull/1/files/extra",
            "https://github.com/octo/re po/pull/1",
            "https://github.com/octo/../pull/1",
            "https://github.com/octo/repo",
            "octo/repo#1",
        ] {
            assert!(
                matches!(PullRequestSpec::from_link(link), Err(Error::PullRequest(_))),
                "{link}"
            );
        }

        let slug = |url| github_slug(url).map(|(owner, repo)| format!("{owner}/{repo}"));
        for url in [
            "https://github.com/Octo/Repo",
            "https://github.com/Octo/Repo.git",
            "https://github.com/Octo/Repo/",
            "https://token@github.com/Octo/Repo.git",
            "git@github.com:Octo/Repo.git",
            "ssh://git@github.com/Octo/Repo.git",
            "ssh://git@github.com:22/Octo/Repo",
        ] {
            assert_eq!(slug(url).as_deref(), Some("Octo/Repo"), "{url}");
        }
        for url in [
            "https://gitlab.com/Octo/Repo.git",
            "git@gitlab.com:Octo/Repo.git",
            "/srv/git/Octo/Repo.git",
            "https://github.com/Octo",
            "https://github.com/Octo/Repo/extra",
            "file:///github.com/Octo/Repo",
        ] {
            assert_eq!(slug(url), None, "{url}");
        }

        let listing = "origin\thttps://github.com/o/r.git (fetch) [blob:none]\n\
            origin\thttps://github.com/o/r.git (push)\n\
            up stream\tgit@github.com:o/r.git (fetch)\n";
        assert_eq!(
            parse_remote_urls(listing),
            [
                ("origin".to_owned(), "https://github.com/o/r.git".to_owned()),
                ("up stream".to_owned(), "git@github.com:o/r.git".to_owned()),
            ]
        );

        let json = br#"{"number":7,"title":"Fix it","author":{"login":"octo","is_bot":false},
            "state":"OPEN","isDraft":true,"baseRefName":"main","headRefName":"fix","url":"https://example.test"}"#;
        let details = parse_gh_details(json, 7).unwrap();
        assert_eq!(details.title.as_deref(), Some("Fix it"));
        assert_eq!(
            details.author.and_then(|author| author.login).as_deref(),
            Some("octo")
        );
        assert_eq!(details.state.as_deref(), Some("OPEN"));
        let mut info = PullRequestInfo {
            number: 7,
            repository: None,
            via_origin: false,
            title: None,
            author: None,
            state: None,
            base: None,
            head: None,
        };
        parse_gh_details(json, 7).unwrap().fill(&mut info);
        assert_eq!(info.state.as_deref(), Some("draft"));
        assert_eq!(
            (
                details.base_ref_name.as_str(),
                details.head_ref_name.as_deref()
            ),
            ("main", Some("fix"))
        );
        assert_eq!(clean("a\nb\tc\u{7}  "), "a b c");
        let long = clean(&"x".repeat(500));
        assert_eq!(long.chars().count(), TEXT_LIMIT + 1);
        assert!(long.ends_with('\u{2026}'));
        assert!(parse_gh_details(json, 8).is_none());
        assert!(parse_gh_details(b"not json", 7).is_none());
        assert!(parse_gh_details(br#"{"number":7}"#, 7).is_none());
    }
}
