use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::module::ModuleId;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub window_manager: WindowManagerConfig,
    pub bar: BarConfig,
    pub launcher: LauncherConfig,
    pub file_search: FileSearchConfig,
    pub clipboard: ClipboardConfig,
    pub desktop_widgets: WidgetsConfig,
    pub plugins: PluginsConfig,
    pub effects: EffectsConfig,
    pub desktop: DesktopConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    /// UI language tag, e.g. "en-US" or "ja-JP".
    pub locale: String,
    /// Stylesheet file name inside the data directory.
    pub theme: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowManagerConfig {
    pub enabled: bool,
    pub layout: Layout,
    pub gap: i32,
    pub outer_gap: i32,
    pub workspaces: usize,
    /// Rules for windows that stay visible but untiled. Each entry matches a
    /// process name exactly, or any part of a window title.
    pub float_rules: Vec<String>,
    /// Rules for windows ignored entirely, matched the same way.
    pub exclude: Vec<String>,
    /// Focus whichever window the mouse is over, as komorebi can.
    pub focus_follows_mouse: bool,
    /// Warp the pointer onto a window when the focus moves to it.
    pub mouse_follows_focus: bool,
    /// Milliseconds between window-tree scans.
    pub poll_ms: u64,
    pub hotkeys: WindowHotkeys,
}

/// Hotkeys use the `global-hotkey` syntax, e.g. `Alt+KeyJ`, `Alt+Shift+Digit1`.
/// An empty string disables a binding.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowHotkeys {
    pub focus_next: String,
    pub focus_prev: String,
    pub cycle_layout: String,
    pub toggle_float: String,
    /// Combined with `Digit1`..`Digit9` to switch workspaces.
    pub workspace_modifier: String,
    /// Combined with `Digit1`..`Digit9` to move a window to a workspace.
    pub send_modifier: String,
    /// Move the focused window to the next / previous display.
    pub next_monitor: String,
    pub prev_monitor: String,
    /// Move the focused window through the tiling order.
    pub swap_next: String,
    pub swap_prev: String,
    /// Move the focused window into the master cell.
    pub promote: String,
}

impl Default for WindowHotkeys {
    fn default() -> Self {
        Self {
            focus_next: "Alt+KeyJ".into(),
            focus_prev: "Alt+KeyK".into(),
            cycle_layout: "Alt+KeyL".into(),
            toggle_float: "Alt+KeyF".into(),
            workspace_modifier: "Alt".into(),
            send_modifier: "Alt+Shift".into(),
            next_monitor: "Alt+Period".into(),
            prev_monitor: "Alt+Comma".into(),
            swap_next: "Alt+Shift+KeyJ".into(),
            swap_prev: "Alt+Shift+KeyK".into(),
            promote: "Alt+Enter".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    Grid,
    Bsp,
    Columns,
    Rows,
    Monocle,
    Stack,
    Floating,
}

impl Layout {
    pub const ALL: [Layout; 7] = [
        Layout::Grid,
        Layout::Bsp,
        Layout::Columns,
        Layout::Rows,
        Layout::Monocle,
        Layout::Stack,
        Layout::Floating,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Layout::Grid => "Grid",
            Layout::Bsp => "BSP",
            Layout::Columns => "Columns",
            Layout::Rows => "Rows",
            Layout::Monocle => "Monocle",
            Layout::Stack => "Stack",
            Layout::Floating => "Floating",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarPosition {
    Top,
    Bottom,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BarConfig {
    pub enabled: bool,
    pub position: BarPosition,
    pub height: f32,
    /// Widget ids per zone; unknown ids are resolved by plugins.
    pub left: Vec<String>,
    pub center: Vec<String>,
    pub right: Vec<String>,
    pub poll_ms: u64,
}

impl BarConfig {
    /// Every configured widget id, in draw order.
    pub fn all_widgets(&self) -> impl Iterator<Item = &String> {
        self.left.iter().chain(&self.center).chain(&self.right)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LauncherConfig {
    pub enabled: bool,
    pub hotkey: String,
    pub max_results: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FileSearchConfig {
    pub enabled: bool,
    /// Directories to index. Empty means the user profile.
    pub roots: Vec<String>,
    pub max_entries: usize,
    pub ignore: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipboardConfig {
    pub enabled: bool,
    pub max_history: usize,
    pub poll_ms: u64,
    pub hotkey: String,
    /// Paste the chosen entry into the previous window instead of only putting
    /// it on the clipboard.
    pub paste_on_select: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WidgetsConfig {
    pub enabled: bool,
    pub widgets: Vec<WidgetInstance>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WidgetInstance {
    /// Built-in kind ("clock", "cpu", "ram", "sysinfo", "notes") or a
    /// plugin-provided widget id.
    pub kind: String,
    /// For the `custom` kind: text with `{cpu}`, `{ram}`, `{workspace}`,
    /// `{windows}`, `{window}`, `{time}` and `{date}` placeholders.
    pub template: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub opacity: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginsConfig {
    pub enabled: bool,
    pub disabled: Vec<String>,
}

/// Desktop-level customisation applied to Windows itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopConfig {
    pub wallpaper: WallpaperConfig,
    /// Hide the Windows taskbar so AstraShell's bar replaces it.
    pub hide_taskbar: bool,
    /// Icons per column when arranging the desktop into a grid.
    pub icon_rows: usize,
}

impl Default for DesktopConfig {
    fn default() -> Self {
        Self { wallpaper: WallpaperConfig::default(), hide_taskbar: false, icon_rows: 8 }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperMode {
    /// Leave the desktop background alone.
    #[default]
    None,
    Image,
    Solid,
    Gradient,
    Slideshow,
}

impl WallpaperMode {
    pub const ALL: [WallpaperMode; 5] = [
        WallpaperMode::None,
        WallpaperMode::Image,
        WallpaperMode::Solid,
        WallpaperMode::Gradient,
        WallpaperMode::Slideshow,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WallpaperMode::None => "Off",
            WallpaperMode::Image => "Image",
            WallpaperMode::Solid => "Solid",
            WallpaperMode::Gradient => "Gradient",
            WallpaperMode::Slideshow => "Slideshow",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WallpaperConfig {
    pub mode: WallpaperMode,
    /// Image file, or the folder to rotate through in slideshow mode.
    pub path: String,
    /// Solid colour, or the first stop of a gradient.
    pub color: String,
    /// Second gradient stop.
    pub color_end: String,
    /// Seconds between slideshow changes.
    pub interval_secs: u64,
}

impl Default for WallpaperConfig {
    fn default() -> Self {
        Self {
            mode: WallpaperMode::None,
            path: String::new(),
            color: "#1e1e2e".into(),
            color_end: "#45475a".into(),
            interval_secs: 300,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EffectsConfig {
    pub enabled: bool,
    /// Acrylic/blur behind shell surfaces.
    pub blur: bool,
    pub rounded_corners: bool,
    /// Opacity applied to unfocused managed windows (1.0 disables).
    pub inactive_opacity: f32,
    /// Shader used to paint widget backgrounds, from `shaders/`.
    pub widget_shader: String,
}

impl Default for General {
    fn default() -> Self {
        Self { locale: "en-US".into(), theme: "theme.css".into() }
    }
}

impl Default for WindowManagerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            layout: Layout::Grid,
            gap: 8,
            outer_gap: 8,
            workspaces: 9,
            float_rules: vec!["ApplicationFrameHost.exe".into()],
            exclude: vec!["AstraShell.exe".into(), "explorer.exe".into()],
            poll_ms: 500,
            focus_follows_mouse: false,
            mouse_follows_focus: false,
            hotkeys: WindowHotkeys::default(),
        }
    }
}

impl Default for BarConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            position: BarPosition::Top,
            height: 32.0,
            left: ["layout", "workspaces", "active_window"].map(String::from).to_vec(),
            center: ["clock"].map(String::from).to_vec(),
            right: ["media", "cpu", "ram", "disk", "network", "volume", "battery"]
                .map(String::from)
                .to_vec(),
            poll_ms: 1000,
        }
    }
}

impl Default for LauncherConfig {
    fn default() -> Self {
        Self { enabled: false, hotkey: "Alt+Space".into(), max_results: 12 }
    }
}

impl Default for FileSearchConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            roots: Vec::new(),
            max_entries: 400_000,
            ignore: ["node_modules", "target", ".git", "Temp"].map(String::from).to_vec(),
        }
    }
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            max_history: 200,
            poll_ms: 500,
            hotkey: "Alt+KeyV".into(),
            paste_on_select: true,
        }
    }
}

impl Default for WidgetsConfig {
    fn default() -> Self {
        Self { enabled: false, widgets: vec![WidgetInstance::default()] }
    }
}

impl Default for WidgetInstance {
    fn default() -> Self {
        Self {
            kind: "clock".into(),
            template: "CPU {cpu}%  RAM {ram}%".into(),
            x: 64.0,
            y: 64.0,
            width: 240.0,
            height: 120.0,
            opacity: 0.95,
        }
    }
}

impl Default for PluginsConfig {
    fn default() -> Self {
        Self { enabled: false, disabled: Vec::new() }
    }
}

impl Default for EffectsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            blur: true,
            rounded_corners: true,
            inactive_opacity: 1.0,
            widget_shader: "widget.wgsl".into(),
        }
    }
}

impl Default for BarPosition {
    fn default() -> Self {
        Self::Top
    }
}

impl Config {
    /// Load from disk, writing defaults if the file does not exist yet.
    pub fn load_or_create(path: &Path) -> Result<Self> {
        if path.exists() {
            return Self::load(path);
        }
        let config = Config::default();
        config.save(path)?;
        Ok(config)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading config {}", path.display()))?;
        let mut config: Config =
            toml::from_str(&text).with_context(|| format!("parsing config {}", path.display()))?;
        config.migrate();
        Ok(config)
    }

    /// Bring settings written by an older build up to date.
    fn migrate(&mut self) {
        // Shaders were GLSL before the renderer moved to wgpu; feeding one to
        // the WGSL compiler only produces parse errors.
        if self.effects.widget_shader.ends_with(".glsl") {
            self.effects.widget_shader = EffectsConfig::default().widget_shader;
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        let text = toml::to_string_pretty(self).context("serializing config")?;
        std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
    }

    pub fn is_enabled(&self, id: ModuleId) -> bool {
        match id {
            ModuleId::WindowManager => self.window_manager.enabled,
            ModuleId::StatusBar => self.bar.enabled,
            ModuleId::Launcher => self.launcher.enabled,
            ModuleId::FileSearch => self.file_search.enabled,
            ModuleId::Clipboard => self.clipboard.enabled,
            ModuleId::DesktopWidgets => self.desktop_widgets.enabled,
            ModuleId::Plugins => self.plugins.enabled,
        }
    }

    pub fn set_enabled(&mut self, id: ModuleId, enabled: bool) {
        match id {
            ModuleId::WindowManager => self.window_manager.enabled = enabled,
            ModuleId::StatusBar => self.bar.enabled = enabled,
            ModuleId::Launcher => self.launcher.enabled = enabled,
            ModuleId::FileSearch => self.file_search.enabled = enabled,
            ModuleId::Clipboard => self.clipboard.enabled = enabled,
            ModuleId::DesktopWidgets => self.desktop_widgets.enabled = enabled,
            ModuleId::Plugins => self.plugins.enabled = enabled,
        }
    }
}
