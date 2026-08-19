//! Global hotkey registration and dispatch.
//!
//! Bindings are re-registered whenever configuration changes, so a hot reload
//! of `astrashell.toml` rebinds keys without restarting the shell.

use std::collections::HashMap;
use std::str::FromStr;

use astra_core::Config;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

/// What a bound key should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    ToggleLauncher,
    ToggleClipboard,
    FocusNext,
    FocusPrev,
    CycleLayout,
    ToggleFloating,
    SwitchWorkspace(usize),
    SendToWorkspace(usize),
    /// Move the focused window one display forward or back.
    SendToMonitor(isize),
    /// Move the focused window through the tiling order.
    SwapWindow(isize),
    PromoteWindow,
}

pub struct Hotkeys {
    manager: Option<GlobalHotKeyManager>,
    bindings: HashMap<u32, HotkeyAction>,
    registered: Vec<HotKey>,
}

impl Hotkeys {
    pub fn new() -> Self {
        let manager = GlobalHotKeyManager::new()
            .inspect_err(|err| tracing::error!(%err, "hotkey manager unavailable"))
            .ok();
        Self { manager, bindings: HashMap::new(), registered: Vec::new() }
    }

    /// Replace all bindings with the ones the current config asks for.
    ///
    /// Only bindings for enabled modules are registered, so a disabled module
    /// never steals a key from the rest of the system.
    pub fn apply(&mut self, config: &Config) {
        self.clear();

        if config.launcher.enabled {
            self.bind(&config.launcher.hotkey, HotkeyAction::ToggleLauncher);
        }
        if config.clipboard.enabled {
            self.bind(&config.clipboard.hotkey, HotkeyAction::ToggleClipboard);
        }
        if !config.window_manager.enabled {
            return;
        }

        let keys = &config.window_manager.hotkeys;
        self.bind(&keys.focus_next, HotkeyAction::FocusNext);
        self.bind(&keys.focus_prev, HotkeyAction::FocusPrev);
        self.bind(&keys.cycle_layout, HotkeyAction::CycleLayout);
        self.bind(&keys.toggle_float, HotkeyAction::ToggleFloating);
        self.bind(&keys.next_monitor, HotkeyAction::SendToMonitor(1));
        self.bind(&keys.prev_monitor, HotkeyAction::SendToMonitor(-1));
        self.bind(&keys.swap_next, HotkeyAction::SwapWindow(1));
        self.bind(&keys.swap_prev, HotkeyAction::SwapWindow(-1));
        self.bind(&keys.promote, HotkeyAction::PromoteWindow);

        for index in 0..config.window_manager.workspaces.min(9) {
            let digit = index + 1;
            if !keys.workspace_modifier.is_empty() {
                let combo = format!("{}+Digit{digit}", keys.workspace_modifier);
                self.bind(&combo, HotkeyAction::SwitchWorkspace(index));
            }
            if !keys.send_modifier.is_empty() {
                let combo = format!("{}+Digit{digit}", keys.send_modifier);
                self.bind(&combo, HotkeyAction::SendToWorkspace(index));
            }
        }
    }

    fn bind(&mut self, spec: &str, action: HotkeyAction) {
        let spec = spec.trim();
        if spec.is_empty() {
            return;
        }
        let Some(manager) = &self.manager else { return };

        let hotkey = match HotKey::from_str(spec) {
            Ok(hotkey) => hotkey,
            Err(err) => {
                tracing::warn!(spec, %err, "unparsable hotkey");
                return;
            }
        };

        // A key already owned by another app is a warning, not a failure.
        if let Err(err) = manager.register(hotkey) {
            tracing::warn!(spec, %err, "hotkey registration refused");
            return;
        }
        self.bindings.insert(hotkey.id(), action);
        self.registered.push(hotkey);
    }

    pub fn clear(&mut self) {
        if let Some(manager) = &self.manager {
            for hotkey in self.registered.drain(..) {
                let _ = manager.unregister(hotkey);
            }
        }
        self.bindings.clear();
    }

    /// Drain pending key presses. Releases are ignored.
    pub fn poll(&self) -> Vec<HotkeyAction> {
        let mut actions = Vec::new();
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.state == HotKeyState::Pressed {
                actions.extend(self.bindings.get(&event.id).copied());
            }
        }
        actions
    }
}
