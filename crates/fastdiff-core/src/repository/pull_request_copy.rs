//! Private copies of GitHub repositories, so a pull request link opens without a local clone.
//!
//! A copy is an ordinary Git repository with an empty working tree whose `origin` is the GitHub
//! repository. Commits and folders are downloaded without file contents (`blob:none`); the
//! contents of the changed files are fetched when a pull request is opened. At most
//! [`MAX_COPIES`] copies are kept; opening another one deletes the least recently opened copy
//! that no tab uses.
use super::{Repository, pull_request::Remote};
use crate::{
    CancelToken, Error, PullRequestSpec, Result,
    process::{checked, git_command, run},
};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, SystemTime},
};

/// Copies kept on disk. A copy that a tab uses is never deleted, so more can exist for a while.
pub(crate) const MAX_COPIES: usize = 3;
const LOCK_POLL: Duration = Duration::from_millis(50);
const OUTPUT_LIMIT: usize = 64 * 1024;
/// Serializes creating, reusing, and deleting copies across processes.
const CACHE_LOCK: &str = "lock";
/// Held shared for as long as a [`Repository`] uses the copy; deletion needs it exclusive.
const COPY_LOCK: &str = "fastdiff.lock";
const REMOVING: &str = ".removing";
const CREATING: &str = ".creating";
/// Copies sit in `repos/<owner>/<repo>`, so no repository name can collide with the lock file or
/// the housekeeping folders beside it.
const REPOS: &str = "repos";
/// Raised when the settings written to a copy change; an older copy is updated when reused.
const COPY_VERSION: &str = "1";
const VERSION_KEY: &str = "fastdiff.copyversion";
/// Credentials come from the user's Git configuration first, then from the GitHub CLI.
const GH_CREDENTIAL_KEY: &str = "credential.https://github.com.helper";
const GH_CREDENTIAL_HELPER: &str = "!gh auth git-credential";

/// What a [`Repository`] that is a copy has to remember.
#[derive(Debug)]
pub(super) struct CopyInfo {
    /// `owner/repo` as written in the link.
    pub(super) slug: String,
    /// Keeps the shared lock until the last clone of the repository is dropped.
    _lock: File,
}

/// The folder that holds all copies. It is also the only place `uninstall` has to clean.
pub(crate) fn cache_root() -> Result<PathBuf> {
    let missing = || {
        Error::PullRequest(
            "Cannot find a cache folder for pull request copies. Open the pull request from a clone instead."
                .into(),
        )
    };
    let absolute = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    #[cfg(windows)]
    {
        absolute("LOCALAPPDATA")
            .map(|base| base.join("fastdiff").join("cache").join("pull-requests"))
            .ok_or_else(missing)
    }
    #[cfg(target_os = "macos")]
    {
        absolute("HOME")
            .map(|home| {
                home.join("Library")
                    .join("Caches")
                    .join("fastdiff")
                    .join("pull-requests")
            })
            .ok_or_else(missing)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        absolute("XDG_CACHE_HOME")
            .or_else(|| absolute("HOME").map(|home| home.join(".cache")))
            .map(|base| base.join("fastdiff").join("pull-requests"))
            .ok_or_else(missing)
    }
}

impl Repository {
    /// The repository a pull request opens in: the one at `path` when it has a remote for the
    /// link's repository, otherwise a private copy downloaded from GitHub. A spec without a
    /// repository (`--pr 5`) always means the repository at `path`.
    pub fn discover_for_pull_request(
        path: impl AsRef<Path>,
        spec: &PullRequestSpec,
        cancel: &CancelToken,
    ) -> Result<Self> {
        spec.validate()?;
        let Some(slug) = spec.repository.as_deref() else {
            return Self::discover_with_cancel(path, cancel);
        };
        let root = cache_root()?;
        // A file stands for its folder, as for any document.
        let path = path.as_ref();
        let path = match path.parent() {
            Some(parent) if path.is_file() => parent,
            _ => path,
        };
        match Self::discover_with_cancel(path, cancel) {
            // A copy is only reused through `open_copy`, which also protects it from deletion.
            Ok(local) if !local.is_inside(&root) => {
                if local.matching_remote(slug, cancel)?.is_some() {
                    return Ok(local);
                }
            }
            Ok(_) | Err(Error::Git(_)) => {}
            Err(error) => return Err(error),
        }
        let url = format!("https://github.com/{slug}.git");
        open_copy(&root, slug, &url, cancel)
    }

    fn is_inside(&self, cache_root: &Path) -> bool {
        cache_root
            .canonicalize()
            .is_ok_and(|root| self.root.starts_with(root))
    }
}

/// Opens the copy of `slug` (`owner/repo`), creating it from `url` when needed, and deletes the
/// oldest unused copies beyond [`MAX_COPIES`]. The root and URL are parameters so tests stay
/// offline.
pub(crate) fn open_copy(
    cache_root: &Path,
    slug: &str,
    url: &str,
    cancel: &CancelToken,
) -> Result<Repository> {
    let failed = |reason: String| {
        Error::PullRequest(format!(
            "Could not prepare a local copy of {slug}: {reason}"
        ))
    };
    cancel.check()?;
    let (owner, repo) = slug
        .split_once('/')
        .filter(|(owner, repo)| !owner.is_empty() && !repo.is_empty())
        .ok_or_else(|| Error::InvalidData("invalid pull request".into()))?;
    fs::create_dir_all(cache_root)?;
    let cache_lock = lock_file(&cache_root.join(CACHE_LOCK), cancel, false)?;
    sweep_creating(cache_root);

    let target = cache_root
        .join(REPOS)
        .join(folder_name(owner))
        .join(folder_name(repo));
    let prepared = if target.join(".git").is_dir() {
        update_copy(&target, url, cancel)
    } else {
        create_copy(cache_root, &target, url, cancel)
    };
    prepared.map_err(|error| match error {
        Error::Git(message) => failed(message),
        Error::Io(error) => failed(error.to_string()),
        error => error,
    })?;
    let lock = lock_file(&target.join(".git").join(COPY_LOCK), cancel, true)?;
    lock.set_modified(SystemTime::now())?;
    let root = target.canonicalize()?;
    evict(cache_root, &target);
    // Deleting can take a while; other processes need the cache lock to open their copies.
    drop(cache_lock);
    purge_removing(cache_root);
    Ok(Repository::from_root(
        root,
        Some(Arc::new(CopyInfo {
            slug: slug.to_owned(),
            _lock: lock,
        })),
    ))
}

/// Creates the folder next to its final place and renames it, so a crash leaves no partial copy.
fn create_copy(cache_root: &Path, target: &Path, url: &str, cancel: &CancelToken) -> Result<()> {
    let staging = cache_root.join(CREATING).join(unique_name());
    fs::create_dir_all(&staging)?;
    let result = configure_copy(&staging, url, cancel).and_then(|()| {
        // A folder without a `.git` directory is an interrupted attempt of an older run.
        if target.exists() {
            fs::remove_dir_all(target)?;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(&staging, target).map_err(Error::from)
    });
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

fn configure_copy(folder: &Path, url: &str, cancel: &CancelToken) -> Result<()> {
    let mut command = git_command(folder);
    // No template means no sample hooks; none of this runs from the remote either.
    command.args(["init", "--quiet", "--template=", "."]);
    checked(run(command, OUTPUT_LIMIT, cancel)?)?;
    write_settings(folder, url, cancel)
}

/// Brings a copy made by an older fastdiff up to date; a current copy costs one Git call.
fn update_copy(folder: &Path, url: &str, cancel: &CancelToken) -> Result<()> {
    let mut command = git_command(folder);
    command.args(["config", "--local", "--get", VERSION_KEY]);
    let output = run(command, OUTPUT_LIMIT, cancel)?;
    if String::from_utf8_lossy(&output.stdout).trim() == COPY_VERSION {
        return Ok(());
    }
    write_settings(folder, url, cancel)
}

/// The version marker goes last, so an interrupted write is repeated on the next open. Nothing
/// may ask for input: a prompt would show a window in the middle of loading a tab.
fn write_settings(folder: &Path, url: &str, cancel: &CancelToken) -> Result<()> {
    for (key, value) in [
        ("remote.origin.url", url),
        ("remote.origin.promisor", "true"),
        ("remote.origin.partialclonefilter", "blob:none"),
        (GH_CREDENTIAL_KEY, GH_CREDENTIAL_HELPER),
        ("credential.interactive", "false"),
        ("core.askPass", ""),
        ("gc.auto", "0"),
        ("maintenance.auto", "false"),
        (VERSION_KEY, COPY_VERSION),
    ] {
        let mut command = git_command(folder);
        command.args(["config", "--local", key, value]);
        checked(run(command, OUTPUT_LIMIT, cancel)?)?;
    }
    Ok(())
}

/// The folder name of an owner or repository: lower case, and safe on Windows, where `con`, `nul`
/// and similar names are devices and a trailing dot is dropped. `~` is not a GitHub name
/// character, so the marker cannot collide with another repository.
fn folder_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or_default();
    let device = matches!(stem, "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit());
    match (device, lower.ends_with('.')) {
        (true, _) => format!("~{lower}"),
        (false, true) => format!("{lower}~"),
        (false, false) => lower,
    }
}

/// Opens (creating) a lock file and locks it, polling so a cancelled open does not wait.
fn lock_file(path: &Path, cancel: &CancelToken, shared: bool) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    loop {
        cancel.check()?;
        let attempt = if shared {
            file.try_lock_shared()
        } else {
            file.try_lock()
        };
        match attempt {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) => thread::sleep(LOCK_POLL),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    }
}

/// Deletes the oldest copies until [`MAX_COPIES`] remain, skipping `keep` and copies in use.
fn evict(cache_root: &Path, keep: &Path) {
    let mut copies = list_copies(cache_root);
    copies.sort();
    let mut remaining = copies.len();
    for (_, folder) in copies {
        if remaining <= MAX_COPIES {
            break;
        }
        if folder == keep {
            continue;
        }
        match remove_copy(cache_root, &folder) {
            Ok(true) => remaining -= 1,
            Ok(false) => {}
            Err(error) => eprintln!(
                "fastdiff: could not delete the pull request copy {}: {error}",
                folder.display()
            ),
        }
    }
}

/// `repos/<owner>/<repo>` folders with when they were last opened; unknown ages sort first.
fn list_copies(cache_root: &Path) -> Vec<(SystemTime, PathBuf)> {
    let mut copies = Vec::new();
    for owner in subfolders(&cache_root.join(REPOS)) {
        for folder in subfolders(&owner) {
            let opened = fs::metadata(folder.join(".git").join(COPY_LOCK))
                .and_then(|metadata| metadata.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            copies.push((opened, folder));
        }
    }
    copies
}

fn subfolders(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// Returns `false` when a tab uses the copy. The folder is renamed away first, so a failed
/// deletion leaves no half-deleted copy that could be reused; `purge_removing` finishes it.
fn remove_copy(cache_root: &Path, folder: &Path) -> Result<bool> {
    let lock_path = folder.join(".git").join(COPY_LOCK);
    match OpenOptions::new().read(true).open(&lock_path) {
        Ok(lock) => {
            match lock.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => return Ok(false),
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
            // Windows refuses to rename a folder that has an open file, so release it first.
            // Nobody can start using the copy meanwhile: that needs the cache lock the caller
            // holds.
            drop(lock);
        }
        // A copy that never got its lock file was interrupted before anyone used it.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let removing = cache_root.join(REMOVING);
    fs::create_dir_all(&removing)?;
    let moved = removing.join(unique_name());
    fs::rename(folder, &moved)?;
    if let Some(owner) = folder.parent() {
        let _ = fs::remove_dir(owner);
    }
    Ok(true)
}

/// Deletes what an interrupted creation left behind. Needs the cache lock, which no creation
/// outlives.
fn sweep_creating(cache_root: &Path) {
    delete_entries(&cache_root.join(CREATING));
}

/// Finishes the deletions started by [`remove_copy`], also those of earlier or concurrent runs.
/// Runs without the cache lock: a renamed folder is never used again.
fn purge_removing(cache_root: &Path) {
    delete_entries(&cache_root.join(REMOVING));
}

fn delete_entries(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.filter_map(|entry| entry.ok()) {
        match remove_tree(&entry.path()) {
            Ok(()) => {}
            // Another process deleted it first.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => eprintln!(
                "fastdiff: could not delete {}: {error}",
                entry.path().display()
            ),
        }
    }
}

/// Git marks pack and object files read-only, which blocks deletion on Windows.
fn remove_tree(path: &Path) -> std::io::Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(_) if cfg!(windows) => {
            clear_read_only(path);
            fs::remove_dir_all(path)
        }
        Err(error) => Err(error),
    }
}

fn clear_read_only(path: &Path) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return;
    };
    if metadata.is_dir()
        && let Ok(entries) = fs::read_dir(path)
    {
        for entry in entries.filter_map(|entry| entry.ok()) {
            clear_read_only(&entry.path());
        }
    }
    let mut permissions = metadata.permissions();
    if permissions.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
}

fn unique_name() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

impl Repository {
    /// The `origin`-style remote matching `repository` (`owner/repo`), without network access.
    pub(super) fn matching_remote(
        &self,
        repository: &str,
        cancel: &CancelToken,
    ) -> Result<Option<Remote>> {
        let remotes = self.remote_urls(cancel)?;
        Ok(super::pull_request::find_remote(&remotes, repository))
    }
}

#[cfg(test)]
#[path = "pull_request_copy_tests.rs"]
mod tests;
