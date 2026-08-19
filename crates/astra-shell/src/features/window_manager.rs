//! Tiling window manager driven by periodic Win32 scans.
//!
//! A polling scan (rather than a WinEvent hook) keeps the whole module on the
//! UI thread with no callback marshalling, which is enough at the 500 ms
//! default and trivially pausable when the module is disabled.
//!
//! Windows are tracked globally but tiled per display: each managed window
//! remembers which monitor it belongs to, and every monitor lays out its own
//! share of the active workspace in its own work area.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::Result;
use astra_core::{Config, Event, EventBus, Layout, Module, ModuleId, State};

use crate::features::layout;
use crate::win32::{self, Monitor, Rect, WindowInfo};

/// A rule matches a window by exact process name or by a fragment of its
/// title, so `chrome.exe` and `Save As` are both valid entries.
fn matches_any(rules: &[String], window: &WindowInfo) -> bool {
    rules.iter().any(|rule| {
        let rule = rule.trim();
        !rule.is_empty()
            && (rule.eq_ignore_ascii_case(&window.process)
                || window.title.to_lowercase().contains(&rule.to_lowercase()))
    })
}

/// One display's workspaces and which of them is showing.
#[derive(Debug, Clone)]
struct Display {
    monitor: isize,
    /// Managed windows per workspace, in tiling order.
    workspaces: Vec<Vec<isize>>,
    active: usize,
}

impl Display {
    fn new(monitor: isize, count: usize) -> Self {
        Self { monitor, workspaces: vec![Vec::new(); count.max(1)], active: 0 }
    }

    fn current(&self) -> &Vec<isize> {
        &self.workspaces[self.active]
    }

    fn current_mut(&mut self) -> &mut Vec<isize> {
        &mut self.workspaces[self.active]
    }
}

/// What we remember about a window between scans.
#[derive(Debug, Clone)]
struct Managed {
    title: String,
    /// Monitor handle this window is assigned to. Changed by moving it.
    monitor: isize,
    minimized: bool,
    fullscreen: bool,
    /// Geometry the window had before we first tiled it, so disabling the
    /// module can put the desktop back exactly as it was.
    original: Option<Rect>,
    /// Whether it was maximized before we took it over.
    was_maximized: bool,
}

pub struct WindowManager {
    running: bool,
    config: astra_core::config::WindowManagerConfig,
    effects: astra_core::config::EffectsConfig,
    bus: EventBus,
    state: State,
    /// Workspaces belong to a display, as they do in komorebi: each monitor
    /// keeps its own set and switching one leaves the others alone.
    displays: Vec<Display>,
    /// Windows the user has explicitly floated this session.
    floating: Vec<isize>,
    known: HashMap<isize, Managed>,
    monitors: Vec<Monitor>,
    /// Space the status bar occupies, subtracted from every work area.
    reserved_top: i32,
    reserved_bottom: i32,
    last_scan: Instant,
    last_focus: Option<isize>,
    /// Geometry we last applied, so we only call SetWindowPos on real changes.
    applied: HashMap<isize, Rect>,
}

impl WindowManager {
    pub fn new(bus: EventBus, state: State, config: &Config) -> Self {
        Self {
            running: false,
            config: config.window_manager.clone(),
            effects: config.effects.clone(),
            bus,
            state,
            displays: Vec::new(),
            floating: Vec::new(),
            known: HashMap::new(),
            monitors: Vec::new(),
            reserved_top: 0,
            reserved_bottom: 0,
            last_scan: Instant::now() - Duration::from_secs(60),
            last_focus: None,
            applied: HashMap::new(),
        }
    }

    pub fn layout(&self) -> Layout {
        self.config.layout
    }

    pub fn set_layout(&mut self, layout: Layout) {
        self.config.layout = layout;
        self.applied.clear();
        self.retile();
    }

    /// Windows on the active workspace of every display, tiled or not.
    pub fn managed(&self) -> Vec<isize> {
        self.displays.iter().flat_map(|display| display.current().iter().copied()).collect()
    }

    /// Display the focused window is on, falling back to the first.
    fn focused_display(&self) -> usize {
        self.last_focus
            .and_then(|handle| self.known.get(&handle))
            .and_then(|window| self.displays.iter().position(|d| d.monitor == window.monitor))
            .unwrap_or(0)
    }

    /// Add or drop displays so there is exactly one entry per monitor.
    fn sync_displays(&mut self) {
        let count = self.config.workspaces.max(1);

        for monitor in &self.monitors {
            if !self.displays.iter().any(|d| d.monitor == monitor.handle) {
                self.displays.push(Display::new(monitor.handle, count));
            }
        }
        for display in &mut self.displays {
            display.workspaces.resize(count, Vec::new());
            display.active = display.active.min(count - 1);
        }

        // A display that went away hands its windows to the first one left.
        let live: Vec<isize> = self.monitors.iter().map(|m| m.handle).collect();
        let (kept, gone): (Vec<Display>, Vec<Display>) =
            self.displays.drain(..).partition(|d| live.contains(&d.monitor));
        self.displays = kept;

        if self.displays.is_empty() {
            self.displays.push(Display::new(live.first().copied().unwrap_or(0), count));
        }
        for orphan in gone {
            for (index, workspace) in orphan.workspaces.into_iter().enumerate() {
                for handle in workspace {
                    if let Some(window) = self.known.get_mut(&handle) {
                        window.monitor = self.displays[0].monitor;
                    }
                    let target = index.min(self.displays[0].workspaces.len() - 1);
                    self.displays[0].workspaces[target].push(handle);
                }
            }
        }
    }

    /// Stylesheet overrides for the tiling gaps; `None` keeps the config value.
    pub fn set_gaps(&mut self, gap: Option<i32>, outer_gap: Option<i32>) {
        if let Some(gap) = gap {
            self.config.gap = gap;
        }
        if let Some(outer_gap) = outer_gap {
            self.config.outer_gap = outer_gap;
        }
        self.applied.clear();
    }

    /// Strip occupied by the status bar, so tiled windows never sit under it.
    pub fn set_reserved(&mut self, top: i32, bottom: i32) {
        if self.reserved_top != top || self.reserved_bottom != bottom {
            self.reserved_top = top;
            self.reserved_bottom = bottom;
            self.applied.clear();
        }
    }

    /// True while a fullscreen window owns the foreground; shell surfaces must
    /// step aside for it.
    pub fn fullscreen_active(&self) -> bool {
        self.last_focus.and_then(|h| self.known.get(&h)).is_some_and(|w| w.fullscreen)
            || self.last_focus.is_some_and(win32::is_fullscreen)
    }

    /// Called every frame; does real work only when the poll interval elapses.
    pub fn tick(&mut self) {
        if !self.running {
            return;
        }
        if self.last_scan.elapsed() < Duration::from_millis(self.config.poll_ms.max(50)) {
            return;
        }
        self.last_scan = Instant::now();

        self.monitors = win32::monitors();
        self.sync_displays();
        self.scan();
        self.follow_mouse();
        self.track_focus();
        self.retile();
        self.publish_state();
    }

    /// Reconcile our workspace lists with the windows that actually exist.
    ///
    /// Minimized windows stay tracked — they keep their workspace and monitor
    /// so restoring one puts it back where it was — they are just not tiled.
    fn scan(&mut self) {
        let windows: Vec<WindowInfo> =
            win32::enumerate_windows().into_iter().filter(|w| self.is_managed(w)).collect();
        let live: Vec<isize> = windows.iter().map(|w| w.handle).collect();
        let mut moved_displays: Vec<(isize, isize)> = Vec::new();

        for window in &windows {
            let fullscreen = !window.minimized && win32::is_fullscreen(window.handle);
            match self.known.get_mut(&window.handle) {
                Some(entry) => {
                    entry.title.clone_from(&window.title);
                    entry.minimized = window.minimized;
                    entry.fullscreen = fullscreen;

                    // A window the user dragged to another screen belongs to
                    // that screen: hand it over so the display it left stops
                    // laying it out and the one it arrived on takes over.
                    if !window.minimized {
                        let monitor = win32::monitor_of_window(window.handle);
                        if entry.monitor != monitor {
                            entry.monitor = monitor;
                            moved_displays.push((window.handle, monitor));
                        }
                    }
                }
                None => {
                    self.known.insert(
                        window.handle,
                        Managed {
                            title: window.title.clone(),
                            monitor: win32::monitor_of_window(window.handle),
                            minimized: window.minimized,
                            fullscreen,
                            original: win32::window_rect(window.handle),
                            was_maximized: win32::is_maximized(window.handle),
                        },
                    );
                    // A new window joins the visible workspace of the display
                    // it appeared on.
                    let monitor = win32::monitor_of_window(window.handle);
                    let display = self
                        .displays
                        .iter()
                        .position(|d| d.monitor == monitor)
                        .unwrap_or(0);
                    self.displays[display].current_mut().push(window.handle);
                    self.bus.publish(Event::WindowCreated(window.handle as u64));
                }
            }
        }

        for (handle, monitor) in moved_displays {
            self.transfer_to_display(handle, monitor);
        }

        let gone: Vec<isize> = self.known.keys().copied().filter(|h| !live.contains(h)).collect();
        for handle in gone {
            self.known.remove(&handle);
            self.applied.remove(&handle);
            self.floating.retain(|h| *h != handle);
            for display in &mut self.displays {
                for workspace in &mut display.workspaces {
                    workspace.retain(|h| *h != handle);
                }
            }
            self.bus.publish(Event::WindowDestroyed(handle as u64));
        }
    }

    /// Move a window out of every display's workspaces and into the visible
    /// workspace of the display it now sits on.
    fn transfer_to_display(&mut self, handle: isize, monitor: isize) {
        for display in &mut self.displays {
            for workspace in &mut display.workspaces {
                workspace.retain(|entry| *entry != handle);
            }
        }

        let target = self.displays.iter_mut().find(|display| display.monitor == monitor);
        match target {
            Some(display) => display.current_mut().push(handle),
            // The window landed on a screen we do not track; keep it managed.
            None => {
                if let Some(display) = self.displays.first_mut() {
                    display.current_mut().push(handle);
                }
            }
        }
        self.applied.remove(&handle);
        tracing::debug!(handle, monitor, "window handed to another display");
    }

    fn is_managed(&self, window: &WindowInfo) -> bool {
        // Our own bar, launcher and settings window are never candidates, and
        // that must not depend on the user leaving a rule in place.
        if window.own {
            return false;
        }
        !matches_any(&self.config.exclude, window) && !matches_any(&self.config.float_rules, window)
    }

    /// Focus whatever the pointer is over, when the option is on.
    fn follow_mouse(&mut self) {
        if !self.config.focus_follows_mouse {
            return;
        }
        let Some(under) = win32::window_under_cursor().filter(|h| !win32::is_shell_window(*h))
        else {
            return;
        };
        if Some(under) == self.last_focus || !self.known.contains_key(&under) {
            return;
        }
        win32::focus_window(under);
    }

    /// Windows eligible for tiling right now: not minimized, not floating and
    /// not fullscreen — a fullscreen window manages its own geometry.
    fn tileable(&self, handle: isize) -> bool {
        !self.floating.contains(&handle)
            && self
                .known
                .get(&handle)
                .is_some_and(|window| !window.minimized && !window.fullscreen)
    }

    fn track_focus(&mut self) {
        let focus = win32::foreground_window();
        if focus == self.last_focus {
            return;
        }
        self.last_focus = focus;

        if let Some(handle) = focus {
            if self.known.contains_key(&handle) {
                self.bus.publish(Event::WindowFocused(handle as u64));
            }
            // Nothing of ours may sit over a fullscreen window. Clicking the
            // wallpaper focuses the desktop, which is not a window we manage.
            if !win32::is_shell_window(handle) && win32::is_fullscreen(handle) {
                win32::raise_window(handle);
            }
        }
        self.apply_focus_opacity();
    }

    /// Dim everything except the focused window.
    fn apply_focus_opacity(&self) {
        let dim = self.effects.inactive_opacity.clamp(0.1, 1.0);
        if !self.effects.enabled || dim >= 1.0 {
            return;
        }
        for handle in self.managed() {
            let opacity = if Some(handle) == self.last_focus { 1.0 } else { dim };
            win32::set_window_opacity(handle, opacity);
        }
    }

    /// Lay out each monitor independently, in its own work area.
    fn retile(&mut self) {
        if self.monitors.is_empty() {
            self.monitors = win32::monitors();
        }

        for monitor in self.monitors.clone() {
            let Some(display) = self.displays.iter().find(|d| d.monitor == monitor.handle) else {
                continue;
            };
            let windows: Vec<isize> =
                display.current().iter().copied().filter(|h| self.tileable(*h)).collect();
            if windows.is_empty() {
                continue;
            }

            let area = self.usable_area(&monitor).inset(self.config.outer_gap);
            let cells = layout::arrange(self.config.layout, area, windows.len(), self.config.gap);

            for (handle, rect) in windows.iter().zip(cells) {
                if self.applied.get(handle) == Some(&rect) {
                    continue;
                }
                win32::move_window(*handle, rect);
                if self.effects.enabled {
                    win32::set_rounded_corners(*handle, self.effects.rounded_corners);
                }
                self.applied.insert(*handle, rect);
            }
        }
    }

    /// Work area minus the strip the status bar sits in.
    fn usable_area(&self, monitor: &Monitor) -> Rect {
        let mut area = monitor.work_area;
        area.y += self.reserved_top;
        area.height = (area.height - self.reserved_top - self.reserved_bottom).max(1);
        area
    }

    fn publish_state(&self) {
        let focused = self.last_focus.and_then(|h| self.known.get(&h));
        let title = focused.map(|w| w.title.clone()).unwrap_or_default();
        let managed = self.managed().iter().filter(|h| self.tileable(**h)).count();
        let display = &self.displays[self.focused_display().min(self.displays.len() - 1)];
        let (active, count) = (display.active, display.workspaces.len());

        self.state.write(|s| {
            s.active_window_title = title;
            s.managed_windows = managed;
            s.active_workspace = active;
            s.workspace_count = count;
        });
    }

    // --- commands ---------------------------------------------------------

    pub fn focus_next(&mut self, delta: isize) {
        // Cycling stays on the display you are looking at.
        let display = self.focused_display();
        let windows: Vec<isize> = self.displays[display]
            .current()
            .iter()
            .copied()
            .filter(|h| self.tileable(*h))
            .collect();
        if windows.is_empty() {
            return;
        }
        let current = self
            .last_focus
            .and_then(|h| windows.iter().position(|w| *w == h))
            .unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(windows.len() as isize) as usize;
        self.focus(windows[next]);
    }

    /// Focus a window, optionally warping the pointer onto it the way
    /// komorebi's `mouse_follows_focus` does.
    fn focus(&self, handle: isize) {
        win32::focus_window(handle);
        if self.config.mouse_follows_focus {
            if let Some(rect) = win32::window_rect(handle) {
                win32::set_cursor_position(
                    rect.x + rect.width / 2,
                    rect.y + rect.height / 2,
                );
            }
        }
    }

    /// Swap the focused window with its neighbour in the tiling order, moving
    /// it through the layout rather than just changing which one has focus.
    pub fn swap_window(&mut self, delta: isize) {
        let Some(handle) = self.last_focus else { return };
        let display = self.focused_display();
        let order: Vec<isize> = self.displays[display]
            .current()
            .iter()
            .copied()
            .filter(|h| self.tileable(*h))
            .collect();
        let Some(position) = order.iter().position(|h| *h == handle) else { return };
        if order.len() < 2 {
            return;
        }

        let target = (position as isize + delta).rem_euclid(order.len() as isize) as usize;
        let workspace = self.displays[display].current_mut();

        let (Some(a), Some(b)) = (
            workspace.iter().position(|h| *h == order[position]),
            workspace.iter().position(|h| *h == order[target]),
        ) else {
            return;
        };
        workspace.swap(a, b);

        self.applied.clear();
        self.retile();
        self.focus(handle);
    }

    /// Move the focused window to the front of the tiling order, which is the
    /// master cell in every layout that has one.
    pub fn promote_window(&mut self) {
        let Some(handle) = self.last_focus else { return };
        let display = self.focused_display();
        let workspace = self.displays[display].current_mut();
        let Some(position) = workspace.iter().position(|h| *h == handle) else { return };

        let handle = workspace.remove(position);
        workspace.insert(0, handle);

        self.applied.clear();
        self.retile();
        self.focus(handle);
    }

    /// Switch the workspace shown on the display holding the focus. Other
    /// displays keep showing whatever they were showing.
    pub fn switch_workspace(&mut self, index: usize) {
        let display = self.focused_display();
        if index >= self.displays[display].workspaces.len()
            || index == self.displays[display].active
        {
            return;
        }

        for handle in self.displays[display].current().clone() {
            win32::set_window_hidden(handle, true);
        }
        self.displays[display].active = index;
        for handle in self.displays[display].current().clone() {
            win32::set_window_hidden(handle, false);
        }

        self.applied.clear();
        self.retile();
        self.bus.publish(Event::WorkspaceChanged { monitor: display, workspace: index });
        self.publish_state();
    }

    /// Move the focused window to another workspace on the same display.
    pub fn send_to_workspace(&mut self, index: usize) {
        let Some(handle) = self.last_focus else { return };
        if !self.known.contains_key(&handle) {
            return;
        }
        let display = self.focused_display();
        if index >= self.displays[display].workspaces.len()
            || index == self.displays[display].active
        {
            return;
        }

        self.displays[display].current_mut().retain(|h| *h != handle);
        self.displays[display].workspaces[index].push(handle);
        win32::set_window_hidden(handle, true);

        self.applied.clear();
        self.retile();
    }

    /// Move the focused window to the next or previous display.
    pub fn send_to_monitor(&mut self, delta: isize) {
        let Some(handle) = self.last_focus else { return };
        if self.monitors.len() < 2 || !self.known.contains_key(&handle) {
            return;
        }

        let current = self.known[&handle].monitor;
        let index = self.monitors.iter().position(|m| m.handle == current).unwrap_or(0) as isize;
        let next = (index + delta).rem_euclid(self.monitors.len() as isize) as usize;
        let target = self.monitors[next];

        if let Some(window) = self.known.get_mut(&handle) {
            window.monitor = target.handle;
        }
        // Hand the window over to the target display's visible workspace.
        for display in &mut self.displays {
            for workspace in &mut display.workspaces {
                workspace.retain(|h| *h != handle);
            }
        }
        if let Some(display) = self.displays.iter_mut().find(|d| d.monitor == target.handle) {
            display.current_mut().push(handle);
        }
        self.floating.retain(|h| *h != handle);

        // A window that is not tiled still has to physically move.
        if !self.tileable(handle) {
            let area = target.work_area;
            win32::move_window(
                handle,
                Rect {
                    x: area.x + area.width / 8,
                    y: area.y + area.height / 8,
                    width: area.width * 3 / 4,
                    height: area.height * 3 / 4,
                },
            );
        }

        self.applied.remove(&handle);
        self.retile();
        self.focus(handle);
    }

    pub fn toggle_floating(&mut self) {
        let Some(handle) = self.last_focus else { return };
        if let Some(position) = self.floating.iter().position(|h| *h == handle) {
            self.floating.remove(position);
        } else {
            self.floating.push(handle);
        }
        self.applied.clear();
        self.retile();
    }

    pub fn cycle_layout(&mut self) {
        let current = Layout::ALL.iter().position(|l| *l == self.config.layout).unwrap_or(0);
        self.set_layout(Layout::ALL[(current + 1) % Layout::ALL.len()]);
    }
}

impl Module for WindowManager {
    fn id(&self) -> ModuleId {
        ModuleId::WindowManager
    }

    fn start(&mut self, config: &Config) -> Result<()> {
        self.config = config.window_manager.clone();
        self.effects = config.effects.clone();
        self.monitors = win32::monitors();
        self.sync_displays();
        self.running = true;
        self.last_scan = Instant::now() - Duration::from_secs(60);
        tracing::info!(
            layout = ?self.config.layout,
            monitors = self.monitors.len(),
            "window manager started"
        );
        Ok(())
    }

    /// Disabling the module must leave the desktop exactly as it was found:
    /// every window un-hidden, opaque, and back at its original geometry.
    fn stop(&mut self) -> Result<()> {
        for handle in self.displays.iter().flat_map(|d| d.workspaces.iter().flatten()) {
            {
                win32::set_window_hidden(*handle, false);
                win32::set_window_opacity(*handle, 1.0);

                let Some(managed) = self.known.get(handle) else { continue };
                if let Some(rect) = managed.original {
                    win32::move_window(*handle, rect);
                }
                if managed.was_maximized {
                    win32::maximize_window(*handle);
                }
            }
        }
        self.running = false;
        self.applied.clear();
        tracing::info!("window manager stopped; original layout restored");
        Ok(())
    }

    fn reload(&mut self, config: &Config) -> Result<()> {
        self.config = config.window_manager.clone();
        self.effects = config.effects.clone();
        self.sync_displays();
        self.applied.clear();
        Ok(())
    }

    fn is_running(&self) -> bool {
        self.running
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(process: &str, title: &str) -> WindowInfo {
        WindowInfo {
            handle: 1,
            title: title.to_owned(),
            process: process.to_owned(),
            minimized: false,
            own: false,
        }
    }

    #[test]
    fn rules_match_process_names_exactly() {
        let rules = vec!["explorer.exe".to_owned()];
        assert!(matches_any(&rules, &window("explorer.exe", "Documents")));
        assert!(matches_any(&rules, &window("EXPLORER.EXE", "Documents")));
        assert!(!matches_any(&rules, &window("explorer.exe.bak", "Documents")));
    }

    #[test]
    fn rules_match_title_fragments() {
        let rules = vec!["Save As".to_owned()];
        assert!(matches_any(&rules, &window("notepad.exe", "Save As")));
        assert!(matches_any(&rules, &window("notepad.exe", "notepad — save as dialog")));
        assert!(!matches_any(&rules, &window("notepad.exe", "Untitled")));
    }

    #[test]
    fn blank_rules_match_nothing() {
        let rules = vec![String::new(), "   ".to_owned()];
        assert!(!matches_any(&rules, &window("notepad.exe", "Untitled")));
    }
}

#[cfg(test)]
mod workspace_tests {
    use super::*;

    fn display(monitor: isize) -> Display {
        Display::new(monitor, 3)
    }

    #[test]
    fn each_display_starts_on_its_first_workspace() {
        let display = display(1);
        assert_eq!(display.workspaces.len(), 3);
        assert_eq!(display.active, 0);
        assert!(display.current().is_empty());
    }

    /// Switching a workspace on one display must not disturb another, which is
    /// the whole point of komorebi's per-monitor model.
    #[test]
    fn displays_track_their_workspaces_independently() {
        let mut first = display(1);
        let mut second = display(2);

        first.current_mut().push(100);
        second.current_mut().push(200);

        first.active = 2;
        first.current_mut().push(101);

        assert_eq!(second.active, 0);
        assert_eq!(second.current(), &vec![200]);
        assert_eq!(first.workspaces[0], vec![100]);
        assert_eq!(first.workspaces[2], vec![101]);
    }
}

#[cfg(test)]
mod transfer_tests {
    use super::*;

    fn manager() -> WindowManager {
        let config = Config::default();
        let mut wm = WindowManager::new(EventBus::new(), State::new(), &config);
        wm.displays = vec![Display::new(1, 3), Display::new(2, 3)];
        wm
    }

    fn track(wm: &mut WindowManager, handle: isize, monitor: isize) {
        wm.known.insert(
            handle,
            Managed {
                title: String::new(),
                monitor,
                minimized: false,
                fullscreen: false,
                original: None,
                was_maximized: false,
            },
        );
        let index = wm.displays.iter().position(|d| d.monitor == monitor).unwrap();
        wm.displays[index].current_mut().push(handle);
    }

    /// Moving a window to another screen must remove it from the display it
    /// left, or both would try to lay it out.
    #[test]
    fn transfer_moves_the_window_between_displays() {
        let mut wm = manager();
        track(&mut wm, 100, 1);
        track(&mut wm, 200, 1);

        wm.transfer_to_display(100, 2);

        assert_eq!(wm.displays[0].current(), &vec![200]);
        assert_eq!(wm.displays[1].current(), &vec![100]);
    }

    #[test]
    fn transfer_lands_on_the_visible_workspace() {
        let mut wm = manager();
        track(&mut wm, 100, 1);
        wm.displays[1].active = 2;

        wm.transfer_to_display(100, 2);

        assert!(wm.displays[1].workspaces[0].is_empty());
        assert_eq!(wm.displays[1].workspaces[2], vec![100]);
    }

    /// A screen we do not track must not swallow the window.
    #[test]
    fn transfer_to_an_unknown_display_keeps_the_window() {
        let mut wm = manager();
        track(&mut wm, 100, 1);

        wm.transfer_to_display(100, 999);

        let total: usize = wm
            .displays
            .iter()
            .flat_map(|display| display.workspaces.iter())
            .map(|workspace| workspace.len())
            .sum();
        assert_eq!(total, 1);
    }
}
