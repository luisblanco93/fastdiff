use super::*;
use crate::{PullRequestSpec, View};
use std::{process::Command, thread::sleep};
use tempfile::TempDir;

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn git_text(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

/// A bare remote with `refs/pull/1/head`. `main` has `kept` and `changed`; the pull request
/// edits `changed` and adds `added`, so `kept` is never needed to show the pull request.
fn remote_with_pull_request() -> (TempDir, TempDir) {
    let bare = tempfile::tempdir().unwrap();
    git(bare.path(), &["init", "--bare", "-b", "main"]);
    git(bare.path(), &["config", "uploadpack.allowFilter", "true"]);
    git(
        bare.path(),
        &["config", "uploadpack.allowAnySHA1InWant", "true"],
    );
    let work = tempfile::tempdir().unwrap();
    let root = work.path();
    git(root, &["init", "-b", "main"]);
    git(root, &["config", "user.name", "Diff test"]);
    git(root, &["config", "user.email", "diff@example.invalid"]);
    fs::write(root.join("kept"), "unchanged\n").unwrap();
    fs::write(root.join("changed"), "base\n").unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-m", "base"]);
    git(
        root,
        &["remote", "add", "origin", bare.path().to_str().unwrap()],
    );
    git(root, &["push", "origin", "main"]);
    git(root, &["checkout", "-b", "pr"]);
    fs::write(root.join("changed"), "pr\n").unwrap();
    fs::write(root.join("added"), "new\n").unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-m", "pr"]);
    git(root, &["push", "origin", "pr:refs/pull/1/head"]);
    (bare, work)
}

fn file_url(path: &Path) -> String {
    format!("file://{}", path.display())
}

#[test]
fn copy_downloads_only_changed_contents_and_works_offline_afterwards() {
    let (bare, _work) = remote_with_pull_request();
    let cache = tempfile::tempdir().unwrap();
    let cancel = CancelToken::default();
    let repository = open_copy(cache.path(), "Octo/Repo", &file_url(bare.path()), &cancel).unwrap();
    assert!(repository.is_pull_request_copy());
    assert!(repository.root().ends_with("octo/repo"));
    assert!(!repository.root().join("kept").exists());

    let spec = PullRequestSpec {
        repository: Some("Octo/Repo".into()),
        number: 1,
    };
    let status = repository.pull_request(&spec, &cancel).unwrap();
    assert!(!status.info.via_origin);
    let paths: Vec<_> = status
        .files
        .iter()
        .map(|file| file.path.0.clone())
        .collect();
    assert_eq!(paths, [b"added".to_vec(), b"changed".to_vec()]);

    // Missing objects are listed with a `?` and are never fetched by this command.
    let missing = git_text(
        repository.root(),
        &["rev-list", "--objects", "--all", "--missing=print"],
    );
    let missing: Vec<_> = missing
        .lines()
        .filter(|line| line.starts_with('?'))
        .collect();
    let kept = git_text(
        repository.root(),
        &["rev-parse", "refs/fastdiff/pull/1/base:kept"],
    );
    assert_eq!(missing, [format!("?{}", kept.trim())]);

    // A preview may show a picture the pull request leaves unchanged: only that is downloaded.
    let head = git_text(
        repository.root(),
        &["rev-parse", "refs/fastdiff/pull/1/head"],
    );
    let kept = crate::ImageSource::Committed {
        commit: head.trim().into(),
        path: crate::GitPath(b"kept".to_vec()),
    };
    assert_eq!(
        repository.image_bytes(&kept, &cancel).unwrap(),
        b"unchanged\n"
    );

    fs::remove_dir_all(bare.path()).unwrap();
    let changed = status
        .files
        .iter()
        .find(|file| file.path.0 == b"changed")
        .unwrap();
    let diff = repository
        .diff(changed, View::PullRequest, &cancel)
        .unwrap();
    assert!(diff.comparisons[0].patch.contains("-base"));
    assert!(diff.comparisons[0].patch.contains("+pr"));
    let committed = changed.committed.as_ref().unwrap();
    let text = repository
        .committed_text(&committed.head, &changed.path, &cancel)
        .unwrap();
    assert_eq!(text.text, "pr\n");
}

#[test]
fn copy_failure_names_the_repository() {
    let cache = tempfile::tempdir().unwrap();
    let cancel = CancelToken::default();
    let gone = cache.path().join("no-such-remote");
    let repository = open_copy(cache.path(), "octo/repo", &file_url(&gone), &cancel).unwrap();
    let spec = PullRequestSpec {
        repository: Some("octo/repo".into()),
        number: 1,
    };
    let status = repository.pull_request(&spec, &cancel).unwrap();
    assert!(status.files.is_empty());
    let notice = status.notice.unwrap();
    assert!(
        notice.contains("octo/repo") && notice.contains("gh auth login"),
        "{notice}"
    );
}

#[test]
fn fourth_copy_removes_the_oldest_unused_one_and_keeps_copies_in_use() {
    let cache = tempfile::tempdir().unwrap();
    let cancel = CancelToken::default();
    let open = |slug: &str| open_copy(cache.path(), slug, "file:///nowhere", &cancel).unwrap();
    let exists = |slug: &str| cache.path().join(REPOS).join(slug).join(".git").is_dir();

    let in_use = open("a/one");
    drop(open("b/two"));
    sleep(Duration::from_millis(20));
    let first = open("c/three");
    let marker = first.root().join("marker");
    fs::write(&marker, "x").unwrap();
    drop(first);
    sleep(Duration::from_millis(20));
    drop(open("d/four"));
    // `a/one` is oldest but a tab uses it, so the next oldest, `b/two`, goes.
    assert!(exists("a/one") && !exists("b/two") && exists("c/three") && exists("d/four"));
    assert!(
        !cache.path().join("b").exists(),
        "empty owner folder is removed"
    );

    // An existing copy is reused as it is.
    drop(open("c/three"));
    assert!(marker.exists());

    drop(in_use);
    sleep(Duration::from_millis(20));
    drop(open("e/five"));
    assert!(!exists("a/one"));
    assert!(
        cache
            .path()
            .join(REMOVING)
            .read_dir()
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn local_repository_with_a_matching_remote_is_used_without_a_copy() {
    let local = tempfile::tempdir().unwrap();
    git(local.path(), &["init", "-b", "main"]);
    git(
        local.path(),
        &["remote", "add", "origin", "git@github.com:Octo/Repo.git"],
    );
    let spec = PullRequestSpec {
        repository: Some("octo/repo".into()),
        number: 1,
    };
    let repository =
        Repository::discover_for_pull_request(local.path(), &spec, &CancelToken::default())
            .unwrap();
    assert!(!repository.is_pull_request_copy());
    assert_eq!(repository.root(), local.path().canonicalize().unwrap());
}

#[test]
fn unusual_names_get_safe_folders_and_still_count_toward_the_limit() {
    for (name, folder) in [
        ("Octo", "octo"),
        (".github", ".github"),
        ("CON", "~con"),
        ("nul.txt", "~nul.txt"),
        ("Com1", "~com1"),
        ("com10", "com10"),
        ("repo.", "repo.~"),
    ] {
        assert_eq!(folder_name(name), folder, "{name}");
    }
    let cache = tempfile::tempdir().unwrap();
    let cancel = CancelToken::default();
    // `lock` as an owner must not collide with the cache lock file.
    for slug in [
        "lock/.github",
        "a/.github",
        "b/.github",
        "c/.github",
        "d/.github",
    ] {
        drop(open_copy(cache.path(), slug, "file:///nowhere", &cancel).unwrap());
        sleep(Duration::from_millis(20));
    }
    assert_eq!(list_copies(cache.path()).len(), MAX_COPIES);
    assert!(cache.path().join(CACHE_LOCK).is_file());
}

#[test]
fn an_older_copy_is_updated_when_reused() {
    let cache = tempfile::tempdir().unwrap();
    let cancel = CancelToken::default();
    let first = open_copy(cache.path(), "octo/repo", "file:///nowhere", &cancel).unwrap();
    let root = first.root().to_path_buf();
    drop(first);
    git(&root, &["config", "--unset", VERSION_KEY]);
    git(&root, &["config", "--unset", "core.askPass"]);
    drop(open_copy(cache.path(), "octo/repo", "file:///nowhere", &cancel).unwrap());
    assert_eq!(
        git_text(&root, &["config", "--get", VERSION_KEY]).trim(),
        COPY_VERSION
    );
    assert_eq!(
        git_text(&root, &["config", "--get", "credential.interactive"]).trim(),
        "false"
    );
}
