use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use parking_lot::Mutex;

use crate::module::ModuleId;

/// Cross-module notifications. Modules publish facts, never commands, so that
/// features stay decoupled from each other.
#[derive(Debug, Clone)]
pub enum Event {
    WindowCreated(u64),
    WindowDestroyed(u64),
    WindowFocused(u64),
    WorkspaceChanged { monitor: usize, workspace: usize },
    ClipboardChanged,
    ConfigChanged,
    ThemeChanged,
    ShaderChanged(String),
    /// A file under `plugins/` changed on disk. Distinct from `PluginLoaded`
    /// so the plugin host reloading does not re-trigger itself.
    PluginsChanged,
    /// A widget design under `widgets/` changed on disk.
    DesignsChanged,
    PluginLoaded(String),
    PluginUnloaded(String),
    ModuleStateChanged(ModuleId),
    LauncherToggle,
}

#[derive(Clone, Default)]
pub struct EventBus {
    subscribers: Arc<Mutex<Vec<Sender<Event>>>>,
}

impl EventBus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&self) -> Receiver<Event> {
        let (tx, rx) = channel();
        self.subscribers.lock().push(tx);
        rx
    }

    /// Fan out to live subscribers; dropped receivers are pruned here.
    pub fn publish(&self, event: Event) {
        tracing::trace!(?event, "event");
        self.subscribers.lock().retain(|tx| tx.send(event.clone()).is_ok());
    }
}
