use std::sync::Arc;

use parking_lot::RwLock;

/// Small pieces of runtime state that several modules read.
#[derive(Debug, Default, Clone)]
pub struct SharedState {
    pub active_window_title: String,
    pub active_workspace: usize,
    pub workspace_count: usize,
    pub cpu_percent: f32,
    pub memory_percent: f32,
    pub managed_windows: usize,
}

#[derive(Clone, Default)]
pub struct State(Arc<RwLock<SharedState>>);

impl State {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read(&self) -> SharedState {
        self.0.read().clone()
    }

    pub fn write(&self, f: impl FnOnce(&mut SharedState)) {
        f(&mut self.0.write());
    }
}
