//! Per-user folders, or one `data` folder beside the program in portable mode.

use std::path::{Path, PathBuf};

use crafter_core::{CrafterError, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub config: PathBuf,
    pub state: PathBuf,
    pub portable: bool,
}

/// The user's Documents folder.
pub fn documents() -> Option<PathBuf> {
    directories::UserDirs::new()?
        .document_dir()
        .map(Path::to_owned)
}

impl Paths {
    /// Finds the folders for the running program. Creates nothing.
    pub fn detect() -> Result<Self> {
        let exe = std::env::current_exe().map_err(|e| {
            CrafterError::app("Crafter could not find its own folder.").with_source(e)
        })?;
        Self::of(&exe)
    }

    /// The folders of the Crafter whose `crafter.exe` this is.
    pub fn of(exe: &Path) -> Result<Self> {
        // Development only: a release build ignores it.
        #[cfg(debug_assertions)]
        if let Some(root) = std::env::var_os("CRAFTER_DATA_DIR") {
            return Ok(Self::under(Path::new(&root)));
        }
        if let Some(folder) = exe.parent().filter(|f| f.join("portable.flag").is_file()) {
            return Ok(Self::under(&folder.join("data")));
        }
        let base = directories::BaseDirs::new()
            .ok_or_else(|| CrafterError::app("Windows did not report your user folders."))?;
        Ok(Self {
            config: base.config_dir().join("Crafter"),
            state: base.data_local_dir().join("Crafter"),
            portable: false,
        })
    }

    /// Everything below one folder.
    pub fn under(root: &Path) -> Self {
        Self {
            config: root.join("config"),
            state: root.join("state"),
            portable: true,
        }
    }

    pub fn settings(&self) -> PathBuf {
        self.config.join("settings.toml")
    }

    pub fn launch(&self) -> PathBuf {
        self.config.join("launch.toml")
    }

    pub fn keybinds(&self) -> PathBuf {
        self.config.join("keybinds.toml")
    }

    pub fn models(&self) -> PathBuf {
        self.config.join("models.toml")
    }

    pub fn agents(&self) -> PathBuf {
        self.config.join("agents.toml")
    }

    pub fn connections(&self) -> PathBuf {
        self.config.join("connections.toml")
    }

    /// Where the Hand's sessions run. It has nothing to do with files.
    pub fn hand(&self) -> PathBuf {
        self.state.join("hand")
    }

    /// Signed-in websites of the browser that agents use. Locked for every file tool.
    pub fn browser_profile(&self) -> PathBuf {
        self.state.join("browser-profile")
    }

    /// Other companies' agents that the user has set up.
    pub fn other_agents(&self) -> PathBuf {
        self.config.join("other-agents.toml")
    }

    /// Copies of projects in which those agents work.
    pub fn outside(&self) -> PathBuf {
        self.state.join("outside")
    }

    /// Files that agents deleted.
    pub fn trash(&self) -> PathBuf {
        self.state.join("trash")
    }

    pub fn recent_folders(&self) -> PathBuf {
        self.state.join("recent-folders.toml")
    }

    pub fn permissions(&self) -> PathBuf {
        self.config.join("permissions.json")
    }

    pub fn grants(&self) -> PathBuf {
        self.state.join("grants.json")
    }

    pub fn index(&self) -> PathBuf {
        self.state.join("index.db")
    }

    /// One folder for each session of an agent.
    pub fn sessions(&self) -> PathBuf {
        self.state.join("sessions")
    }

    /// Where Herald's sessions run, and what goes on after a restart.
    pub fn herald(&self) -> PathBuf {
        self.state.join("herald")
    }

    pub fn logs(&self) -> PathBuf {
        self.state.join("logs")
    }
}
