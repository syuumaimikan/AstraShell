//! Named configuration snapshots.
//!
//! A preset is the whole `Config` serialised to `presets/<name>.toml`. Applying
//! one replaces the running configuration, which is why the shell re-syncs
//! modules and re-applies the theme afterwards rather than restarting.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use astra_core::Config;

pub struct Presets {
    dir: PathBuf,
}

impl Presets {
    pub fn new(data_dir: &Path) -> Self {
        let dir = data_dir.join("presets");
        std::fs::create_dir_all(&dir).ok();
        Self { dir }
    }

    /// Preset names, alphabetically.
    pub fn list(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return Vec::new() };
        let mut names: Vec<String> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e == "toml"))
            .filter_map(|path| Some(path.file_stem()?.to_string_lossy().into_owned()))
            .collect();
        names.sort();
        names
    }

    pub fn save(&self, name: &str, config: &Config) -> Result<()> {
        let path = self.path_of(name)?;
        let text = toml::to_string_pretty(config).context("serializing preset")?;
        std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
        tracing::info!(preset = name, "preset saved");
        Ok(())
    }

    pub fn load(&self, name: &str) -> Result<Config> {
        let path = self.path_of(name)?;
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        toml::from_str(&text).context("parsing preset")
    }

    pub fn remove(&self, name: &str) {
        if let Ok(path) = self.path_of(name) {
            if let Err(err) = std::fs::remove_file(&path) {
                tracing::error!(preset = name, %err, "removing preset failed");
            }
        }
    }

    /// Reject anything that would escape the presets directory.
    fn path_of(&self, name: &str) -> Result<PathBuf> {
        let name = name.trim();
        if name.is_empty() {
            return Err(anyhow!("preset name is empty"));
        }
        if name.contains(['/', '\\', ':', '.']) {
            return Err(anyhow!("preset name may not contain path separators"));
        }
        Ok(self.dir.join(format!("{name}.toml")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_traversal() {
        let presets = Presets::new(Path::new("."));
        assert!(presets.path_of("..\\..\\evil").is_err());
        assert!(presets.path_of("a/b").is_err());
        assert!(presets.path_of("  ").is_err());
        assert!(presets.path_of("work").is_ok());
    }
}
