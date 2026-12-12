//! Color themes: egui chrome, diff and syntax colors, and the theme painted for one frame.
//!
//! Each theme is `const` data in `palettes`. The active selection lives in egui context data
//! (`install`/`active`), so render code reads it the way it reads `ui.visuals()`.
use egui::{Color32, Context, Id, Stroke, Visuals};

mod palettes;
#[cfg(test)]
mod tests;

/// Fill of the active tab in the fastdiff theme: egui's control gray stands out too much there.
const FASTDIFF_ACTIVE_TAB: Color32 = Color32::from_rgb(0x2B, 0x2B, 0x2B);

/// How much of a tab's color its icon takes while an inactive tab is hovered; the rest is panel.
const HOVERED_TAB_ICON_STRENGTH: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThemeId {
    Fastdiff,
    DarkModern,
    OneDarkPro,
    Dracula,
    CatppuccinMocha,
    GithubLight,
}

impl ThemeId {
    pub const ALL: [ThemeId; 6] = [
        ThemeId::Fastdiff,
        ThemeId::DarkModern,
        ThemeId::OneDarkPro,
        ThemeId::Dracula,
        ThemeId::CatppuccinMocha,
        ThemeId::GithubLight,
    ];

    /// Stable id used by `--color-theme` and the settings file.
    pub const fn key(self) -> &'static str {
        match self {
            ThemeId::Fastdiff => "fastdiff",
            ThemeId::DarkModern => "dark-modern",
            ThemeId::OneDarkPro => "one-dark-pro",
            ThemeId::Dracula => "dracula",
            ThemeId::CatppuccinMocha => "catppuccin-mocha",
            ThemeId::GithubLight => "github-light",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|id| id.key() == key)
    }

    pub fn theme(self) -> &'static Theme {
        match self {
            ThemeId::Fastdiff => &palettes::FASTDIFF,
            ThemeId::DarkModern => &palettes::DARK_MODERN,
            ThemeId::OneDarkPro => &palettes::ONE_DARK_PRO,
            ThemeId::Dracula => &palettes::DRACULA,
            ThemeId::CatppuccinMocha => &palettes::CATPPUCCIN_MOCHA,
            ThemeId::GithubLight => &palettes::GITHUB_LIGHT,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Dark,
    Light,
}

#[derive(Debug)]
pub struct Theme {
    pub id: ThemeId,
    pub name: &'static str,
    pub appearance: Appearance,
    /// `None` keeps egui's stock visuals, which is exactly the original fastdiff look.
    pub chrome: Option<Chrome>,
    /// Comparison labels and header rows.
    pub header: Color32,
    pub code: CodePalette,
    pub status: StatusColors,
}

/// Window chrome colors written onto `egui::Visuals`.
#[derive(Debug)]
pub struct Chrome {
    pub panel: Color32,
    pub window: Color32,
    pub border: Color32,
    pub text: Color32,
    pub strong: Color32,
    pub input: Color32,
    pub control: Color32,
    pub control_hover: Color32,
    pub selection_bg: Color32,
    pub selection_fg: Color32,
    pub accent: Color32,
}

/// Everything the code panel paints, so a code-viewer override swaps the whole panel.
#[derive(Debug)]
pub struct CodePalette {
    pub surface: Color32,
    pub text: Color32,
    pub gutter: Color32,
    pub addition: Color32,
    pub deletion: Color32,
    /// Search match background.
    pub highlight: Color32,
    /// Text selection background.
    pub selection: Color32,
    pub syntax: SyntaxColors,
}

#[derive(Debug)]
pub struct SyntaxColors {
    pub keyword: Color32,
    pub string: Color32,
    pub comment: Color32,
    pub number: Color32,
    pub function: Color32,
    pub ty: Color32,
}

#[derive(Debug)]
pub struct StatusColors {
    pub modified: Color32,
    pub untracked: Color32,
    pub conflict: Color32,
    pub error: Color32,
    pub warning: Color32,
    pub reflog_id: Color32,
    pub reflog_branch: Color32,
}

/// The fills of the pull request state pill. The label and glyph on them are always white.
#[derive(Clone, Copy, Debug)]
pub struct PullRequestStateColors {
    pub open: Color32,
    pub merged: Color32,
    pub closed: Color32,
    pub draft: Color32,
}

impl PullRequestStateColors {
    /// Text and glyph on a state fill.
    pub const ON_FILL: Color32 = Color32::WHITE;

    /// The fill for a state word from `PullRequestInfo`; an unknown state is drawn as draft gray.
    pub fn for_state(&self, state: &str) -> Color32 {
        match state {
            "open" => self.open,
            "merged" => self.merged,
            "closed" => self.closed,
            _ => self.draft,
        }
    }
}

/// The color of the active tab's icon and underline, by what the tab shows. A hovered inactive tab
/// takes a dimmed one.
#[derive(Clone, Copy, Debug)]
pub struct TabColors {
    pub repository: Color32,
    pub document: Color32,
    pub pull_request: Color32,
}

impl Theme {
    pub fn visuals(&self) -> Visuals {
        let mut visuals = match self.appearance {
            Appearance::Dark => Visuals::dark(),
            Appearance::Light => Visuals::light(),
        };
        visuals.error_fg_color = self.status.error;
        visuals.warn_fg_color = self.status.warning;
        let Some(chrome) = &self.chrome else {
            return visuals;
        };
        visuals.panel_fill = chrome.panel;
        visuals.window_fill = chrome.window;
        visuals.window_stroke = Stroke::new(1.0, chrome.border);
        visuals.extreme_bg_color = chrome.input;
        visuals.hyperlink_color = chrome.accent;
        visuals.selection.bg_fill = chrome.selection_bg;
        visuals.selection.stroke = Stroke::new(1.0, chrome.selection_fg);
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.bg_fill = chrome.panel;
        widgets.noninteractive.weak_bg_fill = chrome.panel;
        widgets.noninteractive.bg_stroke.color = chrome.border;
        widgets.noninteractive.fg_stroke.color = chrome.text;
        for (state, fill, text) in [
            (&mut widgets.inactive, chrome.control, chrome.text),
            (&mut widgets.hovered, chrome.control_hover, chrome.strong),
            (&mut widgets.active, chrome.control_hover, chrome.strong),
            (&mut widgets.open, chrome.control, chrome.text),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.fg_stroke.color = text;
        }
        widgets.hovered.bg_stroke.color = chrome.accent;
        widgets.active.bg_stroke.color = chrome.accent;
        visuals
    }

    /// Pull request state fills: GitHub's own, one set per appearance. The pill they fill is the
    /// only saturated fill in the window chrome.
    pub fn pull_request_state(&self) -> PullRequestStateColors {
        match self.appearance {
            Appearance::Dark => PullRequestStateColors {
                open: Color32::from_rgb(0x23, 0x86, 0x36),
                merged: Color32::from_rgb(0x89, 0x57, 0xE5),
                closed: Color32::from_rgb(0xDA, 0x36, 0x33),
                draft: Color32::from_rgb(0x6E, 0x76, 0x81),
            },
            Appearance::Light => PullRequestStateColors {
                open: Color32::from_rgb(0x1F, 0x88, 0x3D),
                merged: Color32::from_rgb(0x82, 0x50, 0xDF),
                closed: Color32::from_rgb(0xCF, 0x22, 0x2E),
                draft: Color32::from_rgb(0x59, 0x63, 0x6E),
            },
        }
    }

    /// Teal for a repository, amber for a file, blue for a pull request: one set per appearance,
    /// apart from the green, red and purple of diffs and pull request states.
    pub fn tab_colors(&self) -> TabColors {
        match self.appearance {
            Appearance::Dark => TabColors {
                repository: Color32::from_rgb(0x57, 0xBB, 0xAE),
                document: Color32::from_rgb(0xD2, 0xAE, 0x51),
                pull_request: Color32::from_rgb(0x75, 0x9F, 0xD2),
            },
            Appearance::Light => TabColors {
                repository: Color32::from_rgb(0x34, 0x72, 0x6D),
                document: Color32::from_rgb(0x97, 0x5D, 0x30),
                pull_request: Color32::from_rgb(0x41, 0x66, 0xB8),
            },
        }
    }

    /// Fill of the active tab, and of a tab while it is dragged.
    pub fn active_tab_fill(&self) -> Color32 {
        self.chrome
            .as_ref()
            .map_or(FASTDIFF_ACTIVE_TAB, |chrome| chrome.control)
    }

    /// A tab's color, dimmed toward the panel for the icon of a hovered inactive tab.
    pub fn hovered_tab_icon(&self, color: Color32) -> Color32 {
        self.visuals()
            .panel_fill
            .lerp_to_gamma(color, HOVERED_TAB_ICON_STRENGTH)
    }
}

/// The themes painted this frame: the app chrome and the code panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Active {
    pub app: ThemeId,
    pub code: ThemeId,
}

impl Default for Active {
    fn default() -> Self {
        Self {
            app: ThemeId::Fastdiff,
            code: ThemeId::Fastdiff,
        }
    }
}

impl Active {
    pub fn app_theme(self) -> &'static Theme {
        self.app.theme()
    }

    pub fn code_palette(self) -> &'static CodePalette {
        &self.code.theme().code
    }
}

fn active_id() -> Id {
    Id::new("fastdiff-active-theme")
}

pub fn install(ctx: &Context, active: Active) {
    ctx.data_mut(|data| data.insert_temp(active_id(), active));
}

pub fn active(ctx: &Context) -> Active {
    ctx.data(|data| data.get_temp(active_id()))
        .unwrap_or_default()
}
