use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::config::Config;
use crate::event::{Event, EventBus};
use crate::module::{ModuleId, ModuleStatus};

/// Owns the configuration and the observed status of every module.
///
/// It deliberately does not own the modules themselves: feature modules need
/// concrete types to draw their UI, so the shell owns them and reports status
/// back here. That keeps this crate free of any UI dependency.
pub struct Registry {
    config: Config,
    config_path: PathBuf,
    status: HashMap<ModuleId, ModuleStatus>,
    bus: EventBus,
}

impl Registry {
    pub fn new(config: Config, config_path: PathBuf, bus: EventBus) -> Self {
        let status = ModuleId::ALL.into_iter().map(|id| (id, ModuleStatus::Stopped)).collect();
        Self { config, config_path, status, bus }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut Config {
        &mut self.config
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub fn bus(&self) -> &EventBus {
        &self.bus
    }

    pub fn status(&self, id: ModuleId) -> ModuleStatus {
        self.status.get(&id).copied().unwrap_or(ModuleStatus::Stopped)
    }

    pub fn is_running(&self, id: ModuleId) -> bool {
        self.status(id) == ModuleStatus::Running
    }

    /// Record the outcome of a lifecycle call made by the shell.
    pub fn mark(&mut self, id: ModuleId, status: ModuleStatus) {
        if self.status(id) != status {
            self.status.insert(id, status);
            self.bus.publish(Event::ModuleStateChanged(id));
        }
    }

    /// Request a module be enabled or disabled and persist the choice. The
    /// shell picks the change up on its next sync.
    pub fn set_enabled(&mut self, id: ModuleId, enabled: bool) {
        self.config.set_enabled(id, enabled);
        self.save();
    }

    /// Modules whose desired state differs from their observed state.
    pub fn pending(&self) -> Vec<(ModuleId, bool)> {
        ModuleId::ALL
            .into_iter()
            .filter_map(|id| {
                let want = self.config.is_enabled(id);
                let settled = match self.status(id) {
                    ModuleStatus::Running => want,
                    ModuleStatus::Stopped => !want,
                    // Do not retry a failed start until the user changes config.
                    ModuleStatus::Failed => want,
                };
                (!settled).then_some((id, want))
            })
            .collect()
    }

    /// Re-read the config file from disk.
    pub fn reload_config(&mut self) -> Result<()> {
        self.config = Config::load(&self.config_path)?;
        tracing::info!("configuration reloaded");
        self.bus.publish(Event::ConfigChanged);
        Ok(())
    }

    pub fn save(&self) {
        if let Err(err) = self.config.save(&self.config_path) {
            tracing::error!(error = %err, "saving config failed");
        }
    }
}
