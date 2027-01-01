//! How the user wants the interface to look. Stored in `[ui]` of `settings.toml`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    Dark,
    Light,
    /// Follow the Windows setting.
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrbTier {
    Auto,
    Ultra,
    High,
    Balanced,
    Lite,
    Still,
}

/// The colour that stands out. `ui/theme.slint` knows how it looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    Cherry,
    Brown,
    Orange,
    Gold,
    Yellow,
    Green,
    Blue,
    Purple,
    Pink,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiPreferences {
    pub theme: ThemeChoice,
    pub accent: Accent,
    pub sidebar_open: bool,
    pub chat_terminal: bool,
    pub orb_tier: OrbTier,
    /// The finest tier this PC managed when it was measured. `Auto` before that.
    pub orb_measured: OrbTier,
    /// Percent, 0 to 30.
    pub orb_behind: u8,
    pub reduced_motion: bool,
    pub window_width: u32,
    pub window_height: u32,
    pub window_maximized: bool,
    /// Left and top in pixels of the whole desktop. Empty lets Windows choose.
    pub window_at: Vec<i32>,
    pub floating_orb: bool,
    /// 72, 88 or 112.
    pub floating_size: u32,
    /// The small orb leaves while the main window is in front.
    pub floating_hides: bool,
    pub floating_at: Vec<i32>,
    pub tray: bool,
    /// Closing the window leaves Crafter in the tray.
    pub keep_running: bool,
    /// The user has been told what closing the window does then.
    pub tray_explained: bool,
}

/// The same as `defaults/settings.toml`, for tests and demos.
impl Default for UiPreferences {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::Dark,
            accent: Accent::Cherry,
            sidebar_open: false,
            chat_terminal: false,
            orb_tier: OrbTier::Auto,
            orb_measured: OrbTier::Auto,
            orb_behind: 16,
            reduced_motion: false,
            window_width: 1440,
            window_height: 900,
            window_maximized: false,
            window_at: Vec::new(),
            floating_orb: true,
            floating_size: 88,
            floating_hides: true,
            floating_at: Vec::new(),
            tray: true,
            keep_running: true,
            tray_explained: false,
        }
    }
}

impl ThemeChoice {
    pub const ALL: [Self; 3] = [Self::Dark, Self::Light, Self::System];

    /// The name in `settings.toml` and in commands.
    pub fn id(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::System => "system",
        }
    }
}

impl Accent {
    pub const ALL: [Self; 9] = [
        Self::Cherry,
        Self::Brown,
        Self::Orange,
        Self::Gold,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
        Self::Pink,
    ];

    /// The name in `settings.toml` and in commands.
    pub fn id(self) -> &'static str {
        match self {
            Self::Cherry => "cherry",
            Self::Brown => "brown",
            Self::Orange => "orange",
            Self::Gold => "gold",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Pink => "pink",
        }
    }
}

impl OrbTier {
    pub const ALL: [Self; 6] = [
        Self::Auto,
        Self::Ultra,
        Self::High,
        Self::Balanced,
        Self::Lite,
        Self::Still,
    ];

    /// The name in `settings.toml` and in commands.
    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Ultra => "ultra",
            Self::High => "high",
            Self::Balanced => "balanced",
            Self::Lite => "lite",
            Self::Still => "still",
        }
    }
}

/// One change to [`UiPreferences`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preference {
    Theme(ThemeChoice),
    Accent(Accent),
    SidebarOpen(bool),
    /// The Chat page shows the terminal.
    ChatTerminal(bool),
    OrbTier(OrbTier),
    OrbMeasured(OrbTier),
    OrbBehind(u8),
    ReducedMotion(bool),
    Window {
        width: u32,
        height: u32,
        maximized: bool,
        at: [i32; 2],
    },
    FloatingOrb(bool),
    FloatingSize(u32),
    FloatingHides(bool),
    FloatingAt([i32; 2]),
    Tray(bool),
    KeepRunning(bool),
    TrayExplained,
}
