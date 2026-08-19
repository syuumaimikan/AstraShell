//! Clipboard history.
//!
//! Phase 6 scope: text entries, polled through the Win32 clipboard sequence
//! number so no clipboard-listener window is required. History is persisted as
//! JSON next to the config; a database only pays off once images land here.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use astra_core::config::ClipboardConfig;
use astra_core::{Config, Event, EventBus, Module, ModuleId};
use serde::{Deserialize, Serialize};

use crate::{fuzzy, win32};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipEntry {
    pub text: String,
    pub pinned: bool,
    /// Unix seconds.
    pub captured_at: u64,
}

impl ClipEntry {
    /// First line, trimmed for list display.
    pub fn preview(&self, width: usize) -> String {
        let line = self.text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().trim();
        if line.chars().count() <= width {
            return line.to_owned();
        }
        line.chars().take(width).collect::<String>() + "…"
    }
}

pub struct ClipboardManager {
    running: bool,
    config: ClipboardConfig,
    bus: EventBus,
    history: Vec<ClipEntry>,
    store_path: PathBuf,
    last_sequence: u32,
    last_poll: Instant,
    pub open: bool,
    /// Set when the window has just appeared and still needs OS focus.
    pub focus_pending: bool,
    pub query: String,
    /// Window that had the focus when the popup opened, so an entry can be
    /// pasted straight back into it.
    previous_window: isize,
}

impl ClipboardManager {
    pub fn new(bus: EventBus, config: &Config, data_dir: &std::path::Path) -> Self {
        let store_path = data_dir.join("clipboard.json");
        Self {
            running: false,
            config: config.clipboard.clone(),
            bus,
            history: load(&store_path),
            store_path,
            last_sequence: win32::clipboard_sequence(),
            last_poll: Instant::now(),
            open: false,
            focus_pending: false,
            query: String::new(),
            previous_window: 0,
        }
    }

    pub fn history(&self) -> &[ClipEntry] {
        &self.history
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.query.clear();
            self.focus_pending = true;
            // Remember the target now: opening our own window will steal focus.
            self.previous_window = win32::foreground_window().unwrap_or(0);
        }
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// Pinned entries first, then most recent, filtered by the search query.
    pub fn filtered(&self) -> Vec<(usize, &ClipEntry)> {
        let query = self.query.trim();
        let mut items: Vec<(usize, &ClipEntry)> = self
            .history
            .iter()
            .enumerate()
            .filter(|(_, entry)| query.is_empty() || fuzzy::score(query, &entry.text).is_some())
            .collect();

        items.sort_by(|a, b| {
            b.1.pinned.cmp(&a.1.pinned).then(b.1.captured_at.cmp(&a.1.captured_at))
        });
        items
    }

    pub fn tick(&mut self) {
        if !self.running {
            return;
        }
        if self.last_poll.elapsed() < Duration::from_millis(self.config.poll_ms.max(100)) {
            return;
        }
        self.last_poll = Instant::now();

        let sequence = win32::clipboard_sequence();
        if sequence == self.last_sequence {
            return;
        }
        self.last_sequence = sequence;

        let Some(text) = win32::clipboard_text() else { return };
        if text.trim().is_empty() {
            return;
        }
        self.capture(text);
    }

    fn capture(&mut self, text: String) {
        // Re-copying an existing entry moves it to the top instead of duplicating.
        if let Some(position) = self.history.iter().position(|entry| entry.text == text) {
            self.history[position].captured_at = now();
        } else {
            self.history.push(ClipEntry { text, pinned: false, captured_at: now() });
        }
        self.trim();
        self.persist();
        self.bus.publish(Event::ClipboardChanged);
    }

    /// Put an entry back on the clipboard and, when `paste` is set, send it to
    /// the window that was focused before the popup opened.
    pub fn apply(&mut self, index: usize, paste: bool) {
        let Some(entry) = self.history.get(index) else { return };
        if !win32::set_clipboard_text(&entry.text) {
            return;
        }
        self.last_sequence = win32::clipboard_sequence();

        let target = self.previous_window;
        self.close();

        if paste && target != 0 {
            win32::restore_foreground(target);
            // The target needs a moment to actually take the focus before the
            // keystrokes arrive, or they land nowhere.
            std::thread::sleep(std::time::Duration::from_millis(80));
            let sent = win32::send_paste();
            tracing::info!(target, sent, "pasted into the previous window");
        }
    }

    pub fn toggle_pin(&mut self, index: usize) {
        if let Some(entry) = self.history.get_mut(index) {
            entry.pinned = !entry.pinned;
            self.persist();
        }
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.history.len() {
            self.history.remove(index);
            self.persist();
        }
    }

    pub fn clear(&mut self) {
        self.history.retain(|entry| entry.pinned);
        self.persist();
    }

    /// Drop the oldest unpinned entries once the cap is exceeded.
    fn trim(&mut self) {
        let max = self.config.max_history.max(1);
        while self.history.iter().filter(|e| !e.pinned).count() > max {
            let Some(position) = self
                .history
                .iter()
                .enumerate()
                .filter(|(_, e)| !e.pinned)
                .min_by_key(|(_, e)| e.captured_at)
                .map(|(i, _)| i)
            else {
                break;
            };
            self.history.remove(position);
        }
    }

    fn persist(&self) {
        let Ok(json) = serde_json::to_string(&self.history) else { return };
        if let Err(err) = std::fs::write(&self.store_path, json) {
            tracing::error!(error = %err, "saving clipboard history failed");
        }
    }
}

fn load(path: &std::path::Path) -> Vec<ClipEntry> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

impl Module for ClipboardManager {
    fn id(&self) -> ModuleId {
        ModuleId::Clipboard
    }

    fn start(&mut self, config: &Config) -> Result<()> {
        self.config = config.clipboard.clone();
        self.last_sequence = win32::clipboard_sequence();
        self.running = true;

        // Whatever is on the clipboard right now is the newest entry; without
        // this the first thing you copied before starting is invisible.
        if let Some(text) = win32::clipboard_text() {
            if !text.trim().is_empty() {
                self.capture(text);
            }
        }
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.running = false;
        self.open = false;
        self.persist();
        Ok(())
    }

    fn reload(&mut self, config: &Config) -> Result<()> {
        self.config = config.clipboard.clone();
        self.trim();
        Ok(())
    }

    fn is_running(&self) -> bool {
        self.running
    }
}
