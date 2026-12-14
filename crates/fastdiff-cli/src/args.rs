use crate::{COLOR_THEMES, Error, Result};
use fastdiff_core::{GitPath, PullRequestSpec, View};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;

pub const HELP: &str = "fastdiff [repository|file] [--file path] [--view all|unstaged|staged|unpushed] [--theme] [--color-theme name]\nfastdiff [repository] (--pr number | https://github.com/owner/repo/pull/number)\n\nOpens full text files or current Git changes in a desktop window and returns after acceptance.\nThe default repository is the current directory.\nUse --pr or a GitHub pull request link to review a pull request: its commits are fetched from the matching Git remote (origin for --pr), without changing your branches or working tree. A link also works outside a clone of its repository: fastdiff then keeps a private copy of the last 3 repositories it opened this way in your cache folder. Install and sign in to the GitHub CLI (gh) to show the title, author, state, and target branch, and to open private repositories.\nMaterial icons are on by default. When they are turned off in the Settings menu, use --theme to enable them for all tabs in the window until it closes.\nUse --color-theme to set the window's color theme until it closes without saving it: fastdiff, dark-modern, one-dark-pro, dracula, catppuccin-mocha, or github-light.\nUse --native in WSL to open a Linux window.\nSet FASTDIFF_WINDOWS_EXE to the Windows fastdiff-gui.exe for WSL.\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenTarget {
    Repository,
    Document,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenRequest {
    pub target: OpenTarget,
    pub repository: String,
    pub file: Option<GitPath>,
    pub view: View,
    pub wsl: Option<WslTarget>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub theme: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<PullRequestSpec>,
}

impl OpenRequest {
    pub fn validate(&self) -> Result<()> {
        if self.repository.is_empty() || self.repository.contains('\0') {
            return Err(Error::InvalidArgument(
                "Repository path must not be empty or contain NUL".into(),
            ));
        }
        if self.target == OpenTarget::Document && self.file.is_some() {
            return Err(Error::InvalidArgument(
                "--file requires a repository target".into(),
            ));
        }
        if self.view == View::PullRequest && self.pull_request.is_none() {
            return Err(Error::InvalidArgument(
                "The pull request view requires a pull request".into(),
            ));
        }
        if let Some(pull_request) = &self.pull_request {
            pull_request
                .validate()
                .map_err(|error| Error::InvalidArgument(error.to_string()))?;
            if self.target != OpenTarget::Repository
                || self.file.is_some()
                || self.view != View::All
            {
                return Err(Error::InvalidArgument(
                    "A pull request cannot be combined with --file, --view, or a document".into(),
                ));
            }
        }
        if let Some(file) = &self.file
            && (file.0.contains(&0) || file.0.is_empty())
        {
            return Err(Error::InvalidArgument(
                "File path must not be empty or contain NUL".into(),
            ));
        }
        // Only the form is checked: a GUI that does not know the id ignores it.
        if let Some(name) = &self.color_theme
            && (name.is_empty()
                || name.len() > 64
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
        {
            return Err(Error::InvalidArgument(
                "Color theme names use lowercase letters, digits, and hyphens".into(),
            ));
        }
        if let Some(wsl) = &self.wsl {
            wsl.validate()?;
            if !self.repository.starts_with('/') {
                return Err(Error::InvalidArgument(
                    "WSL repository must be an absolute Linux path".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WslTarget {
    pub distribution: String,
    pub user: String,
    pub helper: String,
}

impl WslTarget {
    pub fn validate(&self) -> Result<()> {
        for value in [&self.distribution, &self.user, &self.helper] {
            if value.is_empty() || value.contains('\0') {
                return Err(Error::InvalidArgument(
                    "WSL distribution, user, and helper must be nonempty and contain no NUL".into(),
                ));
            }
        }
        if !self.helper.starts_with('/') {
            return Err(Error::InvalidArgument(
                "WSL helper must be an absolute Linux executable path".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug)]
pub enum Command {
    Open {
        request: OpenRequest,
        native: bool,
    },
    Helper {
        repository: String,
        target: OpenTarget,
        /// The link the tab was opened from; `--pr` numbers need no help from the helper.
        pull_request: Option<PullRequestSpec>,
    },
    Help,
    Version,
}

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command> {
    let mut args = args.into_iter();
    let mut repository = None;
    let mut file = None;
    let mut view = View::All;
    let mut native = false;
    let mut theme = false;
    let mut color_theme = None;
    let mut helper = false;
    let mut document = false;
    let mut view_given = false;
    let mut pull_request = None;
    let mut positional_only = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--") if !positional_only => positional_only = true,
            Some("--help" | "-h") if !positional_only => return Ok(Command::Help),
            Some("--version" | "-V") if !positional_only => return Ok(Command::Version),
            Some("--native") if !positional_only => native = true,
            Some("--theme") if !positional_only => theme = true,
            Some("--color-theme") if !positional_only => {
                let value = args.next().ok_or_else(|| missing("--color-theme"))?;
                color_theme = match value.to_str() {
                    Some(name) if COLOR_THEMES.contains(&name) => Some(name.to_owned()),
                    _ => {
                        return Err(Error::InvalidArgument(format!(
                            "--color-theme must be one of: {}",
                            COLOR_THEMES.join(", ")
                        )));
                    }
                };
            }
            Some("--helper") if !positional_only => helper = true,
            Some("--document") if !positional_only => document = true,
            Some("--file") if !positional_only => {
                let value = args.next().ok_or_else(|| missing("--file"))?;
                file = Some(GitPath::from_path(std::path::Path::new(&value)));
            }
            Some("--pr") if !positional_only => {
                let value = args.next().ok_or_else(|| missing("--pr"))?;
                let number = value
                    .to_str()
                    .filter(|number| number.bytes().all(|byte| byte.is_ascii_digit()))
                    .and_then(|number| number.parse::<u64>().ok())
                    .filter(|number| *number > 0)
                    .ok_or_else(|| {
                        Error::InvalidArgument(
                            "--pr requires a positive pull request number".into(),
                        )
                    })?;
                set_pull_request(
                    &mut pull_request,
                    PullRequestSpec {
                        repository: None,
                        number,
                    },
                )?;
            }
            Some("--view") if !positional_only => {
                view_given = true;
                let value = args.next().ok_or_else(|| missing("--view"))?;
                view = match value.to_str() {
                    Some("all") => View::All,
                    Some("unstaged") => View::Unstaged,
                    Some("staged") => View::Staged,
                    Some("unpushed") => View::Unpushed,
                    _ => {
                        return Err(Error::InvalidArgument(
                            "--view must be all, unstaged, staged, or unpushed".into(),
                        ));
                    }
                };
            }
            _ if !positional_only && arg.to_string_lossy().starts_with('-') => {
                return Err(Error::InvalidArgument(format!(
                    "Unknown option: {}",
                    arg.to_string_lossy()
                )));
            }
            Some(link) if !positional_only && is_link(link) => {
                let spec = PullRequestSpec::from_link(link)
                    .map_err(|error| Error::InvalidArgument(error.to_string()))?;
                set_pull_request(&mut pull_request, spec)?;
            }
            _ => {
                let value = arg.into_string().map_err(|_| {
                    Error::InvalidArgument("Repository paths must be valid Unicode".into())
                })?;
                if repository.replace(value).is_some() {
                    return Err(Error::InvalidArgument(
                        "Only one repository may be supplied".into(),
                    ));
                }
            }
        }
    }
    if pull_request.is_some() && (document || view_given || file.is_some()) {
        return Err(Error::InvalidArgument(
            "A pull request cannot be combined with --file, --view, or --document".into(),
        ));
    }
    let repository = repository.unwrap_or_else(|| ".".into());
    let target =
        if document || (pull_request.is_none() && std::path::Path::new(&repository).is_file()) {
            OpenTarget::Document
        } else {
            OpenTarget::Repository
        };
    let request = OpenRequest {
        target,
        repository,
        file,
        view,
        wsl: None,
        theme,
        color_theme,
        pull_request,
    };
    request.validate()?;
    if helper {
        Ok(Command::Helper {
            repository: request.repository,
            target,
            pull_request: request.pull_request,
        })
    } else {
        Ok(Command::Open { request, native })
    }
}

fn missing(option: &str) -> Error {
    Error::InvalidArgument(format!("{option} requires a value"))
}

fn is_link(value: &str) -> bool {
    ["https://", "http://"].iter().any(|scheme| {
        value
            .get(..scheme.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
    })
}

fn set_pull_request(slot: &mut Option<PullRequestSpec>, spec: PullRequestSpec) -> Result<()> {
    if slot.replace(spec).is_some() {
        return Err(Error::InvalidArgument(
            "Only one pull request may be supplied".into(),
        ));
    }
    Ok(())
}
