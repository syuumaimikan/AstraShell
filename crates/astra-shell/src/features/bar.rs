//! Status bar data source.
//!
//! The bar owns sampling only; drawing lives in `ui::bar`. Sampling is rate
//! limited by `bar.poll_ms` so a 60 fps repaint never means 60 fs reads.

use std::time::{Duration, Instant};

use anyhow::Result;
use astra_core::config::BarConfig;
use astra_core::{Config, Module, ModuleId, State};
use sysinfo::{Disks, Networks, System};

use crate::features::media::{MediaCommand, MediaInfo, MediaWatcher};
use crate::win32::audio::{AudioSession, MasterVolume};
use crate::win32::{self, Battery};

/// Ids drawn together inside a single pill, the way the reference bar groups
/// its system readouts.
pub const GROUPED: [&str; 4] = ["cpu", "ram", "disk", "network"];

/// Which end of the bar a widget is drawn at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Left,
    Center,
    Right,
}

/// One resolved cell of the bar, ready to draw.
#[derive(Debug, Clone)]
pub struct Cell {
    pub id: String,
    pub text: String,
    /// Leading glyph, drawn in the accent colour.
    pub glyph: &'static str,
    /// Panel this cell opens when clicked.
    pub popup: Option<Popup>,
}

/// A popup plus the screen x it should hang from.
pub type PopupAnchor = (Popup, f32);

/// Panels a bar cell can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Popup {
    Calendar,
    Volume,
    Disks,
    System,
}

pub struct StatusBar {
    running: bool,
    config: BarConfig,
    state: State,
    system: System,
    disks: Disks,
    networks: Networks,
    last_sample: Instant,
    cpu: f32,
    memory_used: u64,
    memory_total: u64,
    disk_used: u64,
    disk_total: u64,
    network_down: u64,
    network_up: u64,
    disk_list: Vec<DiskUsage>,
    volume: MasterVolume,
    audio_sessions: Vec<AudioSession>,
    battery: Option<Battery>,
    layout_name: String,
    /// Present only while the bar is running; dropping it stops the worker.
    media: Option<MediaWatcher>,
}

/// One mounted volume, for the disk popup.
#[derive(Debug, Clone)]
pub struct DiskUsage {
    pub label: String,
    pub used: u64,
    pub total: u64,
}

impl DiskUsage {
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (self.used as f64 / self.total as f64) as f32
    }
}

impl StatusBar {
    pub fn new(state: State, config: &Config) -> Self {
        Self {
            running: false,
            config: config.bar.clone(),
            state,
            system: System::new(),
            disks: Disks::new_with_refreshed_list(),
            networks: Networks::new_with_refreshed_list(),
            last_sample: Instant::now() - Duration::from_secs(60),
            cpu: 0.0,
            memory_used: 0,
            memory_total: 0,
            disk_used: 0,
            disk_total: 0,
            network_down: 0,
            network_up: 0,
            disk_list: Vec::new(),
            volume: MasterVolume::default(),
            audio_sessions: Vec::new(),
            battery: None,
            layout_name: String::new(),
            media: None,
        }
    }

    pub fn media(&self) -> MediaInfo {
        self.media.as_ref().map(MediaWatcher::info).unwrap_or_default()
    }

    pub fn media_command(&self, command: MediaCommand) {
        if let Some(watcher) = &self.media {
            watcher.send(command);
        }
    }

    pub fn config(&self) -> &BarConfig {
        &self.config
    }

    pub fn tick(&mut self) {
        if !self.running {
            return;
        }
        if self.last_sample.elapsed() < Duration::from_millis(self.config.poll_ms.max(200)) {
            return;
        }
        let elapsed = self.last_sample.elapsed().as_secs_f64().max(0.001);
        self.last_sample = Instant::now();

        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.cpu = self.system.global_cpu_usage();
        self.memory_used = self.system.used_memory();
        self.memory_total = self.system.total_memory();

        self.disks.refresh();
        self.disk_total = self.disks.list().iter().map(|d| d.total_space()).sum();
        let available: u64 = self.disks.list().iter().map(|d| d.available_space()).sum();
        self.disk_used = self.disk_total.saturating_sub(available);
        self.disk_list = self
            .disks
            .list()
            .iter()
            .filter(|disk| disk.total_space() > 0)
            .map(|disk| DiskUsage {
                label: disk_label(disk),
                used: disk.total_space().saturating_sub(disk.available_space()),
                total: disk.total_space(),
            })
            .collect();

        self.volume = win32::audio::master_volume();
        self.audio_sessions = win32::audio::sessions();
        self.battery = win32::battery();

        self.networks.refresh();
        let received: u64 = self.networks.list().values().map(|n| n.received()).sum();
        let transmitted: u64 = self.networks.list().values().map(|n| n.transmitted()).sum();
        self.network_down = (received as f64 / elapsed) as u64;
        self.network_up = (transmitted as f64 / elapsed) as u64;

        let (cpu, memory) = (self.cpu, self.memory_percent());
        self.state.write(|s| {
            s.cpu_percent = cpu;
            s.memory_percent = memory;
        });
    }

    fn memory_percent(&self) -> f32 {
        if self.memory_total == 0 {
            return 0.0;
        }
        self.memory_used as f32 / self.memory_total as f32 * 100.0
    }

    /// Resolve one zone's widget ids into displayable cells. Ids the bar does
    /// not know are wrapped in braces so the caller can try the plugin host.
    pub fn cells(&self, zone: Zone) -> Vec<Cell> {
        let snapshot = self.state.read();
        let ids = match zone {
            Zone::Left => &self.config.left,
            Zone::Center => &self.config.center,
            Zone::Right => &self.config.right,
        };

        ids.iter()
            .map(|id| {
                let (glyph, text, popup) = match id.as_str() {
                    // Drawn by the bar UI rather than as text.
                    "media" | "workspaces" => ("", String::new(), None),
                    "layout" => ("", self.layout_name.clone(), None),
                    "clock" => ("", self.clock_text(), Some(Popup::Calendar)),
                    "cpu" => ("", format!("CPU: {:.0}%", self.cpu), Some(Popup::System)),
                    "ram" => (
                        "",
                        format!("RAM: {:.0}%", self.memory_percent()),
                        Some(Popup::System),
                    ),
                    "disk" => (
                        "",
                        format!("DISK: {:.0}%", percent(self.disk_used, self.disk_total)),
                        Some(Popup::Disks),
                    ),
                    "network" => (
                        "",
                        format!(
                            "NET: {} / {}",
                            human_rate(self.network_down),
                            human_rate(self.network_up)
                        ),
                        None,
                    ),
                    "volume" => (self.volume_glyph(), self.volume_text(), Some(Popup::Volume)),
                    "battery" => (self.battery_glyph(), self.battery_text(), None),
                    "active_window" => (
                        "",
                        truncate(&snapshot.active_window_title, 34),
                        None,
                    ),
                    "windows" => ("", format!("{} win", snapshot.managed_windows), None),
                    other => ("", format!("{{{other}}}"), None),
                };
                Cell { id: id.clone(), text, glyph, popup }
            })
            .collect()
    }

    fn volume_glyph(&self) -> &'static str {
        if self.volume.muted || self.volume.volume <= 0.001 {
            "🔇"
        } else {
            "🔊"
        }
    }

    /// Compact bar label for the current layout, e.g. "Grid".

    fn volume_text(&self) -> String {
        if self.volume.muted {
            return String::new();
        }
        format!("{:.0}%", self.volume.volume * 100.0)
    }

    fn battery_glyph(&self) -> &'static str {
        match self.battery {
            Some(battery) if battery.charging => "⚡",
            _ => "",
        }
    }

    fn battery_text(&self) -> String {
        match self.battery {
            Some(battery) => format!("{}%", battery.percent),
            None => "AC".into(),
        }
    }

    pub fn volume_state(&self) -> MasterVolume {
        self.volume
    }

    pub fn audio_sessions(&self) -> &[AudioSession] {
        &self.audio_sessions
    }

    pub fn disks(&self) -> &[DiskUsage] {
        &self.disk_list
    }

    /// Label shown by the `layout` cell; the shell keeps it in sync.
    pub fn set_layout_name(&mut self, name: &str) {
        if self.layout_name != name {
            self.layout_name = name.to_owned();
        }
    }

    fn clock_text(&self) -> String {
        let t = win32::local_time();
        const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        let day = DAYS.get(t.weekday as usize).copied().unwrap_or("");
        format!("{day} {:04}-{:02}-{:02} {:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute)
    }
}

/// `NAME (C:)`, matching how Explorer labels drives.
fn disk_label(disk: &sysinfo::Disk) -> String {
    let mount = disk.mount_point().display().to_string();
    let drive = mount.trim_end_matches(['\\', '/']).to_owned();
    let name = disk.name().to_string_lossy().trim().to_owned();
    if name.is_empty() {
        drive
    } else {
        format!("{name} ({drive})")
    }
}

pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "GB", "TB", "PB"];
    if bytes < 1 << 30 {
        return format!("{:.1}GB", bytes as f64 / (1u64 << 30) as f64);
    }
    let mut value = bytes as f64 / (1u64 << 30) as f64;
    let mut unit = 1;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1}{}", UNITS[unit])
}

fn percent(used: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    used as f32 / total as f32 * 100.0
}

fn human_rate(bytes_per_second: u64) -> String {
    const UNITS: [&str; 4] = ["B/s", "K/s", "M/s", "G/s"];
    let mut value = bytes_per_second as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.0}{}", UNITS[unit])
}

fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    text.chars().take(width).collect::<String>() + "…"
}

impl Module for StatusBar {
    fn id(&self) -> ModuleId {
        ModuleId::StatusBar
    }

    fn start(&mut self, config: &Config) -> Result<()> {
        self.config = config.bar.clone();
        self.system = System::new();
        if self.config.all_widgets().any(|id| id == "media") {
            self.media = Some(MediaWatcher::start());
        }
        self.running = true;
        self.last_sample = Instant::now() - Duration::from_secs(60);
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.media = None;
        self.running = false;
        Ok(())
    }

    fn reload(&mut self, config: &Config) -> Result<()> {
        self.config = config.bar.clone();
        let wanted = self.config.all_widgets().any(|id| id == "media");
        match (wanted, self.media.is_some()) {
            (true, false) => self.media = Some(MediaWatcher::start()),
            (false, true) => self.media = None,
            _ => {}
        }
        Ok(())
    }

    fn is_running(&self) -> bool {
        self.running
    }
}
