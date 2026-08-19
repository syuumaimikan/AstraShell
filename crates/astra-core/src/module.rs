use anyhow::Result;
use serde::{Deserialize, Serialize};

/// Stable identifier for every top-level feature module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleId {
    WindowManager,
    StatusBar,
    Launcher,
    FileSearch,
    Clipboard,
    DesktopWidgets,
    Plugins,
}

impl ModuleId {
    pub const ALL: [ModuleId; 7] = [
        ModuleId::WindowManager,
        ModuleId::StatusBar,
        ModuleId::Launcher,
        ModuleId::FileSearch,
        ModuleId::Clipboard,
        ModuleId::DesktopWidgets,
        ModuleId::Plugins,
    ];

    /// Localization key; the display string is resolved by the UI layer.
    pub fn key(self) -> &'static str {
        match self {
            ModuleId::WindowManager => "module.window_manager",
            ModuleId::StatusBar => "module.status_bar",
            ModuleId::Launcher => "module.launcher",
            ModuleId::FileSearch => "module.file_search",
            ModuleId::Clipboard => "module.clipboard",
            ModuleId::DesktopWidgets => "module.desktop_widgets",
            ModuleId::Plugins => "module.plugins",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleStatus {
    Stopped,
    Running,
    Failed,
}

/// Lifecycle contract shared by every feature module.
///
/// `start`/`stop` must be cheap enough to run while the shell is live: toggling
/// a module never restarts the process.
pub trait Module {
    fn id(&self) -> ModuleId;

    fn start(&mut self, config: &crate::Config) -> Result<()>;
    fn stop(&mut self) -> Result<()>;

    /// Re-apply configuration in place. Defaults to a stop/start cycle.
    fn reload(&mut self, config: &crate::Config) -> Result<()> {
        self.stop()?;
        self.start(config)
    }

    fn is_running(&self) -> bool;
}
