use std::path::PathBuf;

use directories::ProjectDirs;

/// Root directory for user data (config, logs, themes, plugins).
///
/// Portable mode: if `astrashell.toml` sits next to the executable, use that
/// directory. Otherwise fall back to the OS config dir.
pub fn data_dir() -> PathBuf {
    if let Some(portable) = portable_dir() {
        return portable;
    }
    ProjectDirs::from("dev", "AstraShell", "AstraShell")
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn portable_dir() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    exe_dir.join(CONFIG_FILE).is_file().then_some(exe_dir)
}

pub const CONFIG_FILE: &str = "astrashell.toml";

pub fn config_path() -> PathBuf {
    data_dir().join(CONFIG_FILE)
}

pub fn log_dir() -> PathBuf {
    data_dir().join("logs")
}
