//! Desktop widgets.
//!
//! Each instance becomes its own borderless, always-on-desktop viewport. This
//! module owns their configuration and content; `ui::surfaces` draws them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use astra_core::config::{WidgetInstance, WidgetsConfig};
use astra_core::design::{Behavior, Inputs, WidgetDesign};
use astra_core::interaction::{Pointer, Runtime};
use astra_core::{Config, Module, ModuleId, State};

use crate::win32;

/// Built-in widget kinds. Anything else is looked up in the plugin host.
pub const BUILTIN_KINDS: [&str; 6] = ["clock", "cpu", "ram", "sysinfo", "notes", "custom"];

/// Prefix marking a widget kind that refers to a design file.
pub const DESIGN_PREFIX: &str = "design:";

pub struct DesktopWidgets {
    running: bool,
    config: WidgetsConfig,
    state: State,
    /// Free-text content for `notes` widgets, indexed like `config.widgets`.
    notes: Vec<String>,
    /// Designs loaded from `widgets/*.toml`, keyed by file stem.
    designs: HashMap<String, WidgetDesign>,
    /// On/off state per widget instance, for designs with a toggle behaviour.
    toggles: Vec<bool>,
    /// Live interaction state per widget instance: timeline position, hovered
    /// areas and particles.
    runtimes: Vec<Runtime>,
    dir: PathBuf,
}

impl DesktopWidgets {
    pub fn new(state: State, config: &Config, data_dir: &Path) -> Self {
        let dir = data_dir.join("widgets");
        std::fs::create_dir_all(&dir).ok();

        let mut widgets = Self {
            running: false,
            notes: vec![String::new(); config.desktop_widgets.widgets.len()],
            toggles: vec![false; config.desktop_widgets.widgets.len()],
            runtimes: Vec::new(),
            config: config.desktop_widgets.clone(),
            state,
            designs: HashMap::new(),
            dir,
        };
        widgets.reload_designs();
        widgets
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Re-read every design file. Called on start and on hot reload.
    pub fn reload_designs(&mut self) {
        self.designs.clear();

        let Ok(entries) = std::fs::read_dir(&self.dir) else { return };
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.extension().is_none_or(|extension| extension != "toml") {
                continue;
            }
            let Some(key) = path.file_stem().map(|stem| stem.to_string_lossy().into_owned())
            else {
                continue;
            };

            match WidgetDesign::load(&path) {
                Ok(design) => {
                    self.designs.insert(key, design);
                }
                // A broken design must not stop the others loading.
                Err(err) => tracing::error!(path = %path.display(), error = %err, "design failed"),
            }
        }
        tracing::info!(count = self.designs.len(), "widget designs loaded");
    }

    /// Design names available to place, sorted.
    pub fn design_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.designs.keys().cloned().collect();
        names.sort();
        names
    }

    pub fn design(&self, name: &str) -> Option<&WidgetDesign> {
        self.designs.get(name)
    }

    pub fn design_mut(&mut self, name: &str) -> Option<&mut WidgetDesign> {
        self.designs.get_mut(name)
    }

    pub fn save_design(&self, name: &str) {
        let Some(design) = self.designs.get(name) else { return };
        let path = self.dir.join(format!("{name}.toml"));
        if let Err(err) = design.save(&path) {
            tracing::error!(path = %path.display(), error = %err, "saving design failed");
        }
    }

    /// Step one widget's interaction state and hand back where its timeline
    /// sits, so the caller can resolve the design at that moment.
    pub fn tick_runtime(&mut self, index: usize, design: &str, pointer: Pointer, dt: f32) -> u32 {
        while self.runtimes.len() <= index {
            self.runtimes.push(Runtime::default());
        }

        let Some(design) = self.designs.get(design) else { return 0 };

        // The runtime lives in a separate field, so take the pieces it needs
        // before borrowing it mutably.
        let (nodes, areas, particles, duration) = (
            design.nodes.clone(),
            design.areas.clone(),
            design.particles.clone(),
            design.duration_ms,
        );
        let empty = nodes.is_empty();

        let runtime = &mut self.runtimes[index];
        runtime.update(&nodes, &areas, particles.as_ref(), pointer, duration, dt);

        // A design with no nodes has nothing to drive its timeline, so it just
        // runs on wall time the way a looping animation should.
        if empty {
            return 0;
        }
        runtime.time_ms.max(0.0) as u32
    }

    pub fn runtime(&self, index: usize) -> Option<&Runtime> {
        self.runtimes.get(index)
    }

    /// Live values a design can be wired to.
    pub fn inputs(&self, index: usize) -> Inputs {
        let snapshot = self.state.read();
        let time = win32::local_time();

        // Hands sweep continuously: the hour hand moves through the hour, and
        // the minute hand through the minute, rather than jumping.
        let seconds = time.second as f32 / 60.0;
        let minutes = (time.minute as f32 + seconds) / 60.0;
        let hours = ((time.hour % 12) as f32 + minutes) / 12.0;

        Inputs {
            hours,
            minutes,
            seconds,
            cpu: snapshot.cpu_percent / 100.0,
            memory: snapshot.memory_percent / 100.0,
            battery: win32::battery().map_or(1.0, |battery| battery.percent as f32 / 100.0),
            // A design's own nodes own the toggle once it has any; otherwise
            // the widget's click behaviour does.
            toggle: if self
                .runtimes
                .get(index)
                .map(|runtime| runtime.toggle)
                .unwrap_or_else(|| self.toggles.get(index).copied().unwrap_or(false))
            {
                1.0
            } else {
                0.0
            },
        }
    }

    /// Handle a click on a widget, honouring its design's behaviour.
    pub fn press(&mut self, index: usize, design: &str) {
        let Some(behavior) = self.designs.get(design).map(|design| design.behavior) else {
            return;
        };
        if behavior != Behavior::Toggle {
            return;
        }
        while self.toggles.len() <= index {
            self.toggles.push(false);
        }
        self.toggles[index] = !self.toggles[index];
    }

    pub fn instances(&self) -> &[WidgetInstance] {
        &self.config.widgets
    }

    pub fn note_mut(&mut self, index: usize) -> &mut String {
        while self.notes.len() <= index {
            self.notes.push(String::new());
        }
        &mut self.notes[index]
    }

    /// Fill a user-written template with live values. This is the whole of
    /// the "no code" widget path: no scripting, just placeholders.
    pub fn render_template(&self, template: &str) -> String {
        let snapshot = self.state.read();
        let t = win32::local_time();

        let replacements = [
            ("{cpu}", format!("{:.0}", snapshot.cpu_percent)),
            ("{ram}", format!("{:.0}", snapshot.memory_percent)),
            ("{workspace}", format!("{}", snapshot.active_workspace + 1)),
            ("{windows}", format!("{}", snapshot.managed_windows)),
            ("{window}", snapshot.active_window_title.clone()),
            ("{time}", format!("{:02}:{:02}:{:02}", t.hour, t.minute, t.second)),
            ("{date}", format!("{:04}-{:02}-{:02}", t.year, t.month, t.day)),
        ];

        let mut text = template.to_owned();
        for (token, value) in replacements {
            text = text.replace(token, &value);
        }
        text
    }

    /// Text body for a built-in widget kind.
    pub fn content(&self, kind: &str) -> Option<String> {
        let snapshot = self.state.read();
        let text = match kind {
            "clock" => {
                let t = win32::local_time();
                format!("{:02}:{:02}:{:02}\n{:04}-{:02}-{:02}", t.hour, t.minute, t.second, t.year, t.month, t.day)
            }
            "cpu" => format!("CPU\n{:.0}%", snapshot.cpu_percent),
            "ram" => format!("RAM\n{:.0}%", snapshot.memory_percent),
            "sysinfo" => format!(
                "Workspace {}/{}\nWindows {}\nCPU {:.0}%  RAM {:.0}%",
                snapshot.active_workspace + 1,
                snapshot.workspace_count.max(1),
                snapshot.managed_windows,
                snapshot.cpu_percent,
                snapshot.memory_percent
            ),
            _ => return None,
        };
        Some(text)
    }

    pub fn add(&mut self, kind: &str) {
        self.config.widgets.push(WidgetInstance { kind: kind.to_owned(), ..Default::default() });
        self.notes.push(String::new());
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.config.widgets.len() {
            self.config.widgets.remove(index);
            self.notes.remove(index);
        }
    }

    /// Record a drag so the position survives a restart. The caller persists.
    pub fn set_position(&mut self, index: usize, x: f32, y: f32) {
        if let Some(instance) = self.config.widgets.get_mut(index) {
            instance.x = x;
            instance.y = y;
        }
    }

    pub fn instance_mut(&mut self, index: usize) -> Option<&mut WidgetInstance> {
        self.config.widgets.get_mut(index)
    }

    /// Copy the live layout back into the shared config before saving.
    pub fn write_back(&self, config: &mut Config) {
        config.desktop_widgets.widgets = self.config.widgets.clone();
    }
}

impl Module for DesktopWidgets {
    fn id(&self) -> ModuleId {
        ModuleId::DesktopWidgets
    }

    fn start(&mut self, config: &Config) -> Result<()> {
        self.config = config.desktop_widgets.clone();
        self.notes.resize(self.config.widgets.len(), String::new());
        self.toggles.resize(self.config.widgets.len(), false);
        self.runtimes.clear();
        self.reload_designs();
        self.running = true;
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.running = false;
        Ok(())
    }

    fn reload(&mut self, config: &Config) -> Result<()> {
        self.config = config.desktop_widgets.clone();
        self.notes.resize(self.config.widgets.len(), String::new());
        self.toggles.resize(self.config.widgets.len(), false);
        self.reload_designs();
        Ok(())
    }

    fn is_running(&self) -> bool {
        self.running
    }
}
