//! The shell: owns every module, drives their lifecycle, and hosts all UI.
//!
//! One process, one event loop, several egui viewports. The settings window is
//! the root viewport (hidden until asked for); the bar, launcher, clipboard
//! popup and desktop widgets are immediate viewports created only while their
//! module is running.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use astra_core::{
    Config, Event, EventBus, Module, ModuleId, ModuleStatus, Registry, State, StyleSheet, Watcher,
};
use eframe::egui;

use crate::features::bar::StatusBar;
use crate::features::clipboard::ClipboardManager;
use crate::features::launcher::Launcher;
use crate::features::plugins::PluginHost;
use crate::features::search::FileSearch;
use crate::features::presets::Presets;
use crate::features::wallpaper::Wallpaper;
use crate::features::widgets::DesktopWidgets;
use crate::features::window_manager::WindowManager;
use crate::gpu::{Effects, ShaderCache};
use crate::hotkeys::{HotkeyAction, Hotkeys};
use crate::i18n::Locale;
use crate::tray::{Tray, TrayCommand};
use crate::ui::style::Theme;

pub struct Shell {
    pub(crate) registry: Registry,
    pub(crate) state: State,
    pub(crate) events: Receiver<Event>,
    pub(crate) tray: Tray,
    pub(crate) hotkeys: Hotkeys,
    pub(crate) theme: Theme,
    pub(crate) effects: Effects,
    pub(crate) shaders: ShaderCache,
    pub(crate) data_dir: PathBuf,
    pub(crate) locale: Locale,

    pub(crate) window_manager: WindowManager,
    pub(crate) bar: StatusBar,
    pub(crate) launcher: Launcher,
    pub(crate) search: FileSearch,
    pub(crate) clipboard: ClipboardManager,
    pub(crate) widgets: DesktopWidgets,
    pub(crate) wallpaper: Wallpaper,
    pub(crate) presets: Presets,
    /// Name typed into the preset field in Settings.
    pub(crate) preset_name: String,
    /// Icons touched by the last desktop-icon action, shown in Settings.
    pub(crate) icon_status: usize,
    pub(crate) plugins: PluginHost,

    /// Panel opened from a bar chip, with its horizontal anchor.
    pub(crate) bar_popup: Option<crate::features::bar::PopupAnchor>,
    /// Whether the open panel has already been given the focus.
    pub(crate) bar_popup_focused: bool,
    /// Widget viewports ever created. They are hidden rather than dropped.
    pub(crate) widget_viewports: usize,
    /// Shell icons resolved for launcher results, keyed by path.
    pub(crate) icon_cache: HashMap<String, Option<egui::TextureHandle>>,
    /// Album art upload, keyed by the watcher's art generation.
    pub(crate) media_texture: Option<(u64, egui::TextureHandle)>,
    /// Shell windows already marked non-activatable, so we only do it once.
    pinned: HashSet<isize>,
    /// Bar windows registered with the shell as appbars.
    appbars: Vec<isize>,
    /// The strip last claimed for each of them.
    appbar_rects: HashMap<isize, crate::win32::Rect>,
    last_pin_scan: Instant,
    pub(crate) tab: crate::ui::SettingsTab,
    /// Design being edited in the widget builder, and the selected part.
    pub(crate) design_name: Option<String>,
    pub(crate) design_part: usize,
    /// DesktopForge Hub window state.
    pub(crate) hub_open: bool,
    pub(crate) hub_tab: crate::ui::hub::HubTab,
    pub(crate) hub_playhead: u32,
    pub(crate) hub_area: usize,
    pub(crate) hub_node: usize,
    /// Source waiting to be connected in the node view.
    pub(crate) hub_wire_source: Option<astra_core::design::Source>,
    pub(crate) settings_visible: bool,
    /// Windows sometimes shows the root viewport on its first frames, so the
    /// wanted visibility is re-asserted for a moment after startup.
    visibility_settled: u32,
    pub(crate) exiting: bool,
    pub(crate) started: Instant,
    /// Kept alive for the process lifetime; dropping it stops hot reload.
    _watcher: Option<Watcher>,
}

impl Shell {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        registry: Registry,
        bus: EventBus,
        state: State,
        tray: Tray,
        locale: Locale,
        data_dir: PathBuf,
        surface_format: egui_wgpu::wgpu::TextureFormat,
    ) -> Self {
        let config = registry.config().clone();
        let events = bus.subscribe();

        let watcher = Watcher::new(&data_dir, bus.clone())
            .inspect_err(|err| tracing::error!(%err, "hot reload unavailable"))
            .ok();

        let mut shell = Self {
            theme: load_theme(&data_dir, &config),
            effects: Effects::new(&config.effects),
            shaders: ShaderCache::new(&data_dir, surface_format),
            window_manager: WindowManager::new(bus.clone(), state.clone(), &config),
            bar: StatusBar::new(state.clone(), &config),
            launcher: Launcher::new(&config),
            search: FileSearch::new(&config),
            clipboard: ClipboardManager::new(bus.clone(), &config, &data_dir),
            widgets: DesktopWidgets::new(state.clone(), &config, &data_dir),
            wallpaper: Wallpaper::new(&data_dir, &config.desktop.wallpaper),
            presets: Presets::new(&data_dir),
            preset_name: String::new(),
            icon_status: 0,
            plugins: PluginHost::new(bus, state.clone(), &config, &data_dir),
            registry,
            state,
            events,
            tray,
            hotkeys: Hotkeys::new(),
            data_dir,
            locale,
            bar_popup: None,
            bar_popup_focused: false,
            widget_viewports: 0,
            icon_cache: HashMap::new(),
            media_texture: None,
            pinned: HashSet::new(),
            appbars: Vec::new(),
            appbar_rects: HashMap::new(),
            last_pin_scan: Instant::now() - std::time::Duration::from_secs(60),
            tab: crate::ui::SettingsTab::default(),
            design_name: None,
            design_part: 0,
            hub_open: false,
            hub_tab: crate::ui::hub::HubTab::default(),
            hub_playhead: 0,
            hub_area: 0,
            hub_node: 0,
            hub_wire_source: None,
            settings_visible: false,
            visibility_settled: 0,
            exiting: false,
            started: Instant::now(),
            _watcher: watcher,
        };

        shell.sync_modules();
        shell.hotkeys.apply(shell.registry.config());
        shell.apply_desktop();
        shell
    }

    pub fn elapsed(&self) -> f32 {
        self.started.elapsed().as_secs_f32()
    }

    // --- lifecycle --------------------------------------------------------

    /// Start or stop modules until reality matches the configuration.
    fn sync_modules(&mut self) {
        for (id, enable) in self.registry.pending() {
            let config = self.registry.config().clone();
            let result = if enable {
                self.module(id).start(&config)
            } else {
                self.module(id).stop()
            };

            let status = match result {
                Ok(()) if enable => ModuleStatus::Running,
                Ok(()) => ModuleStatus::Stopped,
                Err(err) => {
                    tracing::error!(module = ?id, error = %err, "module lifecycle failed");
                    ModuleStatus::Failed
                }
            };
            self.registry.mark(id, status);
        }
    }

    /// Dynamic dispatch over the concrete modules, used only by lifecycle code.
    fn module(&mut self, id: ModuleId) -> &mut dyn Module {
        match id {
            ModuleId::WindowManager => &mut self.window_manager,
            ModuleId::StatusBar => &mut self.bar,
            ModuleId::Launcher => &mut self.launcher,
            ModuleId::FileSearch => &mut self.search,
            ModuleId::Clipboard => &mut self.clipboard,
            ModuleId::DesktopWidgets => &mut self.widgets,
            ModuleId::Plugins => &mut self.plugins,
        }
    }

    pub(crate) fn set_module_enabled(&mut self, id: ModuleId, enabled: bool) {
        self.registry.set_enabled(id, enabled);
        self.sync_modules();
        self.hotkeys.apply(self.registry.config());
    }

    /// Re-apply configuration to every running module without restarting them.
    fn reload_modules(&mut self) {
        let config = self.registry.config().clone();
        for id in ModuleId::ALL {
            if !self.registry.is_running(id) {
                continue;
            }
            if let Err(err) = self.module(id).reload(&config) {
                tracing::error!(module = ?id, error = %err, "module reload failed");
            }
        }
        self.effects.update_config(&config.effects);
        self.hotkeys.apply(&config);
        self.apply_desktop();
    }

    pub(crate) fn save_config(&mut self) {
        self.widgets.write_back(self.registry.config_mut());
        self.registry.save();
    }

    /// Push the desktop section onto Windows: wallpaper and taskbar.
    pub(crate) fn apply_desktop(&mut self) {
        let desktop = self.registry.config().desktop.clone();
        self.wallpaper.configure(&desktop.wallpaper);

        // Only touch the taskbar when its state disagrees with the config,
        // so the user can still show it by hand while we are running.
        let visible = crate::win32::taskbar_visible();
        if desktop.hide_taskbar == visible {
            crate::win32::set_taskbar_visible(!desktop.hide_taskbar);
        }
    }

    /// Store the current configuration under `name`.
    pub(crate) fn save_preset(&mut self, name: &str) {
        self.widgets.write_back(self.registry.config_mut());
        let config = self.registry.config().clone();
        if let Err(err) = self.presets.save(name, &config) {
            tracing::error!(preset = name, error = %err, "saving preset failed");
        }
    }

    /// Replace the running configuration with a saved preset.
    pub(crate) fn load_preset(&mut self, name: &str) {
        match self.presets.load(name) {
            Ok(config) => {
                *self.registry.config_mut() = config;
                self.registry.save();
                self.sync_modules();
                self.reload_modules();
                self.reload_theme();
                self.apply_desktop();
                tracing::info!(preset = name, "preset applied");
            }
            Err(err) => tracing::error!(preset = name, error = %err, "loading preset failed"),
        }
    }

    /// Remember where every desktop icon currently sits.
    pub(crate) fn save_icon_layout(&mut self) -> usize {
        let icons = crate::win32::desktop_icons::icons();
        if icons.is_empty() {
            tracing::warn!("no desktop icons were readable");
            return 0;
        }

        let path = self.data_dir.join("desktop-icons.json");
        match serde_json::to_string_pretty(&icons) {
            Ok(json) => {
                if let Err(err) = std::fs::write(&path, json) {
                    tracing::error!(path = %path.display(), %err, "saving icon layout failed");
                    return 0;
                }
                tracing::info!(count = icons.len(), "icon layout saved");
                icons.len()
            }
            Err(err) => {
                tracing::error!(%err, "serializing icon layout failed");
                0
            }
        }
    }

    /// Put the icons back where they were when the layout was saved.
    pub(crate) fn restore_icon_layout(&mut self) -> usize {
        let path = self.data_dir.join("desktop-icons.json");
        let Ok(json) = std::fs::read_to_string(&path) else {
            tracing::warn!(path = %path.display(), "no saved icon layout");
            return 0;
        };
        let Ok(saved) = serde_json::from_str::<Vec<crate::win32::desktop_icons::DesktopIcon>>(&json)
        else {
            tracing::error!("saved icon layout is not readable");
            return 0;
        };

        let moved = crate::win32::desktop_icons::restore(&saved);
        tracing::info!(moved, "icon layout restored");
        moved
    }

    /// Pack the icons into a tidy grid. The previous layout is saved first so
    /// the arrangement can always be undone.
    pub(crate) fn arrange_icons(&mut self) -> usize {
        if !self.data_dir.join("desktop-icons.json").exists() {
            self.save_icon_layout();
        }
        let rows = self.registry.config().desktop.icon_rows.max(1) as i32;
        let arranged = crate::win32::desktop_icons::arrange_grid(80, 96, rows);
        tracing::info!(arranged, "icons arranged");
        arranged
    }

    pub(crate) fn reload_theme(&mut self) {
        let config = self.registry.config().clone();
        self.theme = load_theme(&self.data_dir, &config);

        // `.window { gap; outer-gap }` lets the stylesheet drive tiling metrics;
        // the config values stay the fallback.
        self.window_manager.set_gaps(self.theme.window_gap(), self.theme.window_outer_gap());
    }

    // --- input ------------------------------------------------------------

    fn handle_tray(&mut self, ctx: &egui::Context) {
        for command in self.tray.poll() {
            match command {
                TrayCommand::OpenSettings => self.set_settings_visible(ctx, true),
                TrayCommand::OpenHub => self.hub_open = true,
                TrayCommand::ToggleModule(id) => {
                    let enabled = !self.registry.is_running(id);
                    self.set_module_enabled(id, enabled);
                }
                TrayCommand::ReloadConfig => {
                    if let Err(err) = self.registry.reload_config() {
                        tracing::error!(error = %err, "reload failed");
                    }
                }
                TrayCommand::Restart => self.restart(ctx),
                TrayCommand::Exit => self.exit(ctx),
            }
        }
        self.tray.sync(&self.registry);
    }

    fn handle_hotkeys(&mut self) {
        for action in self.hotkeys.poll() {
            match action {
                HotkeyAction::ToggleLauncher => self.launcher.toggle(),
                HotkeyAction::ToggleClipboard => self.clipboard.toggle(),
                HotkeyAction::FocusNext => self.window_manager.focus_next(1),
                HotkeyAction::FocusPrev => self.window_manager.focus_next(-1),
                HotkeyAction::CycleLayout => {
                    self.window_manager.cycle_layout();
                    let layout = self.window_manager.layout();
                    self.registry.config_mut().window_manager.layout = layout;
                    self.registry.save();
                }
                HotkeyAction::ToggleFloating => self.window_manager.toggle_floating(),
                HotkeyAction::SwitchWorkspace(index) => self.window_manager.switch_workspace(index),
                HotkeyAction::SendToWorkspace(index) => {
                    self.window_manager.send_to_workspace(index)
                }
                HotkeyAction::SendToMonitor(delta) => self.window_manager.send_to_monitor(delta),
                HotkeyAction::SwapWindow(delta) => self.window_manager.swap_window(delta),
                HotkeyAction::PromoteWindow => self.window_manager.promote_window(),
            }
        }
    }

    /// Hot reload: react to file changes picked up by the watcher.
    fn handle_events(&mut self) {
        let mut config_changed = false;
        let mut theme_changed = false;
        let mut plugins_changed = false;
        let mut designs_changed = false;

        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::ConfigChanged => config_changed = true,
                Event::ThemeChanged => theme_changed = true,
                Event::ShaderChanged(name) => self.shaders.invalidate(&name),
                Event::PluginsChanged => plugins_changed = true,
                Event::DesignsChanged => designs_changed = true,
                Event::LauncherToggle => self.launcher.toggle(),
                _ => {}
            }
        }

        if config_changed {
            match self.registry.reload_config() {
                // reload_config republishes ConfigChanged; drain it so the next
                // frame does not reload again.
                Ok(()) => {
                    while self.events.try_recv().is_ok() {}
                    self.sync_modules();
                    self.reload_modules();
                    self.reload_theme();
                }
                Err(err) => tracing::error!(error = %err, "config reload failed"),
            }
        }
        if theme_changed {
            self.reload_theme();
        }
        if plugins_changed && self.registry.is_running(ModuleId::Plugins) {
            self.plugins.reload_all();
        }
        if designs_changed {
            self.widgets.reload_designs();
        }
    }

    fn tick_modules(&mut self, ctx: &egui::Context) {
        self.reserve_bar_strip(ctx);
        self.window_manager.tick();
        self.bar.tick();
        self.clipboard.tick();
        self.effects.tick();
        self.wallpaper.tick();
        self.pin_surfaces();
    }

    /// Tell the tiler how much screen the bar occupies, in physical pixels, so
    /// tiled windows never end up underneath it.
    fn reserve_bar_strip(&mut self, ctx: &egui::Context) {
        let visible = self.registry.is_running(ModuleId::StatusBar)
            && !self.window_manager.fullscreen_active();

        // Once the bar is an appbar, `GetMonitorInfo` already excludes its
        // strip; reserving it again would leave a second gap.
        let reserve = visible && self.appbars.is_empty();

        let (top, bottom) = if reserve {
            let pixels = (self.bar_height() * ctx.pixels_per_point()).ceil() as i32;
            match self.registry.config().bar.position {
                astra_core::config::BarPosition::Top => (pixels, 0),
                astra_core::config::BarPosition::Bottom => (0, pixels),
            }
        } else {
            (0, 0)
        };
        self.window_manager.set_reserved(top, bottom);
    }

    /// The bar must never take focus or be draggable. egui has no per-viewport
    /// handle, so the window is located by title and marked once.
    fn pin_surfaces(&mut self) {
        if self.last_pin_scan.elapsed() < std::time::Duration::from_secs(1) {
            return;
        }
        self.last_pin_scan = Instant::now();

        let bar_edge = match self.registry.config().bar.position {
            astra_core::config::BarPosition::Top => crate::win32::appbar::Edge::Top,
            astra_core::config::BarPosition::Bottom => crate::win32::appbar::Edge::Bottom,
        };
        let bar_running = self.registry.is_running(ModuleId::StatusBar);

        for (handle, title) in crate::win32::own_windows() {
            if !title.starts_with(crate::ui::surfaces::BAR_TITLE) {
                // Widgets live on the desktop, so they are pushed back down
                // every scan: tiling other windows keeps re-raising the z-order.
                if title.starts_with("AstraShell Widget") {
                    crate::win32::send_to_bottom(handle);
                }
                continue;
            }

            if self.pinned.insert(handle) {
                crate::win32::pin_surface(handle);

                // Claim the strip through the shell so maximizing stops below
                // the bar instead of covering it.
                if bar_running {
                    if let Some(rect) = crate::win32::window_rect(handle) {
                        if crate::win32::appbar::register(handle, bar_edge, rect) {
                            self.appbars.push(handle);
                            self.appbar_rects.insert(handle, rect);
                            tracing::info!(handle, "bar registered as an appbar");
                        }
                    }
                }
            } else if self.appbars.contains(&handle) {
                // Re-assert the claim only when the bar actually moved, for
                // example after a resolution change. Doing it unconditionally
                // would fight the geometry the bar sets each frame.
                if let Some(rect) = crate::win32::window_rect(handle) {
                    if self.appbar_rects.get(&handle) != Some(&rect) {
                        crate::win32::appbar::set_position(handle, bar_edge, rect);
                        self.appbar_rects.insert(handle, rect);
                    }
                }
            }
        }
    }

    // --- window control ---------------------------------------------------

    pub(crate) fn set_settings_visible(&mut self, ctx: &egui::Context, visible: bool) {
        self.settings_visible = visible;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(visible));
        if visible {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    fn restart(&mut self, ctx: &egui::Context) {
        match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).spawn()) {
            Ok(_) => self.exit(ctx),
            Err(err) => tracing::error!(error = %err, "restart failed"),
        }
    }

    pub(crate) fn exit(&mut self, ctx: &egui::Context) {
        self.exiting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn shutdown(&mut self) {
        // Never leave the user without a taskbar after we exit, and give back
        // the appbar strip: a stale registration shrinks the desktop until the
        // next sign-in.
        for handle in self.appbars.drain(..) {
            crate::win32::appbar::unregister(handle);
        }
        crate::win32::set_taskbar_visible(true);
        self.save_config();
        self.hotkeys.clear();
        for id in ModuleId::ALL {
            if self.registry.is_running(id) {
                if let Err(err) = self.module(id).stop() {
                    tracing::error!(module = ?id, error = %err, "stop failed during shutdown");
                }
            }
        }
    }
}

fn load_theme(data_dir: &std::path::Path, config: &Config) -> Theme {
    let path = data_dir.join(&config.general.theme);
    match StyleSheet::load(&path) {
        Ok(sheet) => Theme::from_sheet(sheet),
        Err(err) => {
            tracing::warn!(path = %path.display(), %err, "using built-in theme");
            Theme::default()
        }
    }
}

impl eframe::App for Shell {
    /// The root viewport is the settings window.
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        self.handle_tray(&ctx);
        self.handle_hotkeys();
        self.handle_events();
        self.sync_modules();
        self.tick_modules(&ctx);

        self.theme.apply(&ctx);

        // Re-assert the hidden state over the first frames; the viewport can
        // come up visible before our command is processed.
        if self.visibility_settled < 8 {
            self.visibility_settled += 1;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(self.settings_visible));
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.exiting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.set_settings_visible(&ctx, false);
        }

        if self.settings_visible {
            self.settings_ui(ui);
        }

        self.show_surfaces(&ctx);

        // Modules poll on their own schedule, so keep frames coming even while
        // the settings window is hidden.
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }

    /// Every shell surface paints its own background, so the swapchain starts
    /// fully transparent and whatever is behind the window shows through.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn on_exit(&mut self) {
        self.shutdown();
    }
}
