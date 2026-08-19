//! The settings window (root viewport).
//!
//! Every control writes straight into the live `Config` and saves, so the file
//! and the GUI never disagree.

use astra_core::config::{BarPosition, Layout, WallpaperMode, WidgetInstance};
use astra_core::{ModuleId, ModuleStatus};
use eframe::egui;

use crate::app::Shell;
use crate::features::widgets::{BUILTIN_KINDS, DESIGN_PREFIX};
use crate::i18n::{t, Locale};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Modules,
    WindowManager,
    Bar,
    Launcher,
    Search,
    Clipboard,
    Widgets,
    Designs,
    Plugins,
    Appearance,
    Desktop,
    About,
}

impl SettingsTab {
    /// Sidebar sections. Grouping is what makes twelve pages readable.
    const GROUPS: &'static [(&'static str, &'static [SettingsTab])] = &[
        ("settings.group_general", &[SettingsTab::Modules]),
        (
            "settings.group_features",
            &[
                SettingsTab::WindowManager,
                SettingsTab::Bar,
                SettingsTab::Launcher,
                SettingsTab::Search,
                SettingsTab::Clipboard,
            ],
        ),
        (
            "settings.group_look",
            &[
                SettingsTab::Widgets,
                SettingsTab::Designs,
                SettingsTab::Appearance,
                SettingsTab::Desktop,
            ],
        ),
        ("settings.group_system", &[SettingsTab::Plugins, SettingsTab::About]),
    ];

    /// One line of context under the page title.
    fn hint(self) -> Option<&'static str> {
        Some(match self {
            SettingsTab::Modules => "settings.hint_modules",
            SettingsTab::WindowManager => "settings.hint_wm",
            SettingsTab::Bar => "settings.hint_bar",
            SettingsTab::Launcher => "settings.hint_launcher",
            SettingsTab::Search => "settings.hint_search",
            SettingsTab::Clipboard => "settings.hint_clipboard",
            SettingsTab::Widgets => "settings.hint_widgets",
            SettingsTab::Designs => "settings.hint_designs",
            SettingsTab::Plugins => "settings.hint_plugins",
            SettingsTab::Appearance => "settings.hint_appearance",
            SettingsTab::Desktop => "settings.hint_desktop",
            SettingsTab::About => return None,
        })
    }

    fn key(self) -> &'static str {
        match self {
            SettingsTab::Modules => "settings.modules",
            SettingsTab::WindowManager => "module.window_manager",
            SettingsTab::Bar => "module.status_bar",
            SettingsTab::Launcher => "module.launcher",
            SettingsTab::Search => "module.file_search",
            SettingsTab::Clipboard => "module.clipboard",
            SettingsTab::Widgets => "module.desktop_widgets",
            SettingsTab::Designs => "designs.title",
            SettingsTab::Plugins => "module.plugins",
            SettingsTab::Appearance => "settings.appearance",
            SettingsTab::Desktop => "settings.desktop",
            SettingsTab::About => "settings.about",
        }
    }
}

impl Shell {
    pub(crate) fn settings_ui(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let theme = self.theme.clone();
        crate::ui::style::Theme::use_reading_size(ui);

        // A sidebar rather than a row of tabs: twelve wrapped tabs were the
        // main reason this window was hard to read.
        egui::Panel::left("astra-settings-nav")
            .resizable(false)
            .exact_size(196.0)
            .frame(
                egui::Frame::NONE
                    .fill(theme.chip)
                    .inner_margin(egui::Margin::symmetric(10, 14)),
            )
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(t(locale, "app.name")).size(17.0).strong(),
                );
                ui.label(
                    egui::RichText::new(env!("CARGO_PKG_VERSION")).size(11.0).color(theme.muted),
                );
                ui.add_space(14.0);

                egui::ScrollArea::vertical().show(ui, |ui| {
                    for (group, tabs) in SettingsTab::GROUPS {
                        ui.label(
                            egui::RichText::new(t(locale, group))
                                .size(10.5)
                                .color(theme.muted),
                        );
                        ui.add_space(3.0);

                        for tab in *tabs {
                            let selected = self.tab == *tab;
                            let label = egui::RichText::new(t(locale, tab.key()))
                                .color(if selected { theme.shell.foreground } else { theme.muted });

                            let response = egui::Frame::NONE
                                .fill(if selected {
                                    theme.accent.gamma_multiply(0.30)
                                } else {
                                    egui::Color32::TRANSPARENT
                                })
                                .corner_radius(7.0)
                                .inner_margin(egui::Margin::symmetric(9, 5))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(label);
                                })
                                .response;

                            if response.interact(egui::Sense::click()).clicked() {
                                self.tab = *tab;
                            }
                        }
                        ui.add_space(10.0);
                    }
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(20, 16)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(t(locale, self.tab.key())).size(20.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(t(locale, "settings.hide")).clicked() {
                            let ctx = ui.ctx().clone();
                            self.set_settings_visible(&ctx, false);
                        }
                    });
                });
                if let Some(hint) = self.tab.hint() {
                    ui.label(egui::RichText::new(t(locale, hint)).color(theme.muted).size(12.0));
                }
                ui.add_space(12.0);

                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 7.0;
                    ui.set_width(ui.available_width());

                    match self.tab {
                        SettingsTab::Modules => self.modules_tab(ui),
                        SettingsTab::WindowManager => self.window_manager_tab(ui),
                        SettingsTab::Bar => self.bar_tab(ui),
                        SettingsTab::Launcher => self.launcher_tab(ui),
                        SettingsTab::Search => self.search_tab(ui),
                        SettingsTab::Clipboard => self.clipboard_tab(ui),
                        SettingsTab::Widgets => self.widgets_tab(ui),
                        SettingsTab::Designs => self.designs_tab(ui),
                        SettingsTab::Plugins => self.plugins_tab(ui),
                        SettingsTab::Appearance => self.appearance_tab(ui),
                        SettingsTab::Desktop => self.desktop_tab(ui),
                        SettingsTab::About => self.about_tab(ui),
                    }
                });
            });
    }

    fn modules_tab(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        for id in ModuleId::ALL {
            ui.horizontal(|ui| {
                let mut enabled = self.registry.config().is_enabled(id);
                if ui.checkbox(&mut enabled, t(locale, id.key())).changed() {
                    self.set_module_enabled(id, enabled);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let status = self.registry.status(id);
                    ui.colored_label(status_color(status, &self.theme), status_text(locale, status));
                });
            });
        }

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(t(locale, "tray.reload_config")).clicked() {
                if let Err(err) = self.registry.reload_config() {
                    tracing::error!(error = %err, "reload failed");
                }
            }
            if ui.button(t(locale, "settings.open_folder")).clicked() {
                crate::win32::shell_execute(&self.data_dir.display().to_string());
            }
        });
    }

    fn window_manager_tab(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let mut dirty = false;

        ui.horizontal(|ui| {
            ui.label(t(locale, "wm.layout"));
            let current = self.registry.config().window_manager.layout;
            for layout in Layout::ALL {
                if ui.selectable_label(current == layout, layout.label()).clicked() {
                    self.registry.config_mut().window_manager.layout = layout;
                    self.window_manager.set_layout(layout);
                    dirty = true;
                }
            }
        });

        let wm = &mut self.registry.config_mut().window_manager;
        dirty |= ui.add(egui::Slider::new(&mut wm.gap, 0..=48).text(t(locale, "wm.gap"))).changed();
        dirty |= ui
            .add(egui::Slider::new(&mut wm.outer_gap, 0..=48).text(t(locale, "wm.outer_gap")))
            .changed();
        dirty |= ui
            .add(egui::Slider::new(&mut wm.workspaces, 1..=9).text(t(locale, "wm.workspaces")))
            .changed();
        dirty |= ui
            .add(egui::Slider::new(&mut wm.poll_ms, 100..=2000).text(t(locale, "wm.poll")))
            .changed();
        dirty |= ui
            .checkbox(&mut wm.focus_follows_mouse, t(locale, "wm.focus_follows_mouse"))
            .changed();
        dirty |= ui
            .checkbox(&mut wm.mouse_follows_focus, t(locale, "wm.mouse_follows_focus"))
            .changed();

        ui.add_space(8.0);
        ui.label(egui::RichText::new(t(locale, "settings.hotkeys")).strong());
        let keys = &mut wm.hotkeys;
        for (label, value) in [
            ("wm.focus_next", &mut keys.focus_next),
            ("wm.focus_prev", &mut keys.focus_prev),
            ("wm.cycle_layout", &mut keys.cycle_layout),
            ("wm.toggle_float", &mut keys.toggle_float),
            ("wm.workspace_modifier", &mut keys.workspace_modifier),
            ("wm.send_modifier", &mut keys.send_modifier),
            ("wm.next_monitor", &mut keys.next_monitor),
            ("wm.prev_monitor", &mut keys.prev_monitor),
            ("wm.swap_next", &mut keys.swap_next),
            ("wm.swap_prev", &mut keys.swap_prev),
            ("wm.promote", &mut keys.promote),
        ] {
            ui.horizontal(|ui| {
                ui.label(t(locale, label));
                dirty |= ui.text_edit_singleline(value).lost_focus();
            });
        }

        ui.add_space(8.0);
        ui.label(egui::RichText::new(t(locale, "wm.exclude")).strong());
        ui.weak(t(locale, "wm.rule_hint"));
        dirty |= list_editor(ui, &mut self.registry.config_mut().window_manager.exclude);

        if dirty {
            self.save_config();
            self.hotkeys.apply(self.registry.config());
            let config = self.registry.config().clone();
            let _ = astra_core::Module::reload(&mut self.window_manager, &config);
        }
    }

    fn bar_tab(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let bar = &mut self.registry.config_mut().bar;
        let mut dirty = false;

        ui.horizontal(|ui| {
            ui.label(t(locale, "bar.position"));
            for (position, label) in
                [(BarPosition::Top, "bar.top"), (BarPosition::Bottom, "bar.bottom")]
            {
                if ui.selectable_label(bar.position == position, t(locale, label)).clicked() {
                    bar.position = position;
                    dirty = true;
                }
            }
        });
        dirty |=
            ui.add(egui::Slider::new(&mut bar.height, 20.0..=64.0).text(t(locale, "bar.height"))).changed();
        dirty |= ui
            .add(egui::Slider::new(&mut bar.poll_ms, 200..=5000).text(t(locale, "bar.poll")))
            .changed();

        ui.add_space(8.0);
        ui.label(egui::RichText::new(t(locale, "bar.widgets")).strong());
        ui.weak(t(locale, "bar.widgets_hint"));
        for (label, zone) in [("bar.left", 0), ("bar.center", 1), ("bar.right", 2)] {
            ui.add_space(6.0);
            ui.label(t(locale, label));
            let bar = &mut self.registry.config_mut().bar;
            let list = match zone {
                0 => &mut bar.left,
                1 => &mut bar.center,
                _ => &mut bar.right,
            };
            dirty |= list_editor(ui, list);
        }

        if dirty {
            self.save_config();
            let config = self.registry.config().clone();
            let _ = astra_core::Module::reload(&mut self.bar, &config);
        }
    }

    fn launcher_tab(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let launcher = &mut self.registry.config_mut().launcher;
        let mut dirty = false;

        ui.horizontal(|ui| {
            ui.label(t(locale, "settings.hotkey"));
            dirty |= ui.text_edit_singleline(&mut launcher.hotkey).lost_focus();
        });
        dirty |= ui
            .add(egui::Slider::new(&mut launcher.max_results, 3..=40).text(t(locale, "launcher.max_results")))
            .changed();

        ui.add_space(8.0);
        ui.label(format!("{}: {}", t(locale, "launcher.indexed"), self.launcher.app_count()));
        ui.add_space(8.0);
        ui.weak(t(locale, "launcher.prefix_hint"));

        if dirty {
            self.save_config();
            self.hotkeys.apply(self.registry.config());
        }
    }

    fn search_tab(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let mut dirty = false;
        {
            let search = &mut self.registry.config_mut().file_search;
            dirty |= ui
                .add(
                    egui::Slider::new(&mut search.max_entries, 10_000..=2_000_000)
                        .text(t(locale, "search.max_entries")),
                )
                .changed();
        }

        ui.add_space(8.0);
        ui.label(egui::RichText::new(t(locale, "search.roots")).strong());
        ui.weak(t(locale, "search.roots_hint"));
        dirty |= list_editor(ui, &mut self.registry.config_mut().file_search.roots);

        ui.add_space(8.0);
        ui.label(egui::RichText::new(t(locale, "search.ignore")).strong());
        dirty |= list_editor(ui, &mut self.registry.config_mut().file_search.ignore);

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(format!("{}: {}", t(locale, "search.indexed"), self.search.indexed_count()));
            if self.search.is_indexing() {
                ui.spinner();
            }
            if ui.button(t(locale, "search.reindex")).clicked() {
                self.search.reindex();
            }
        });

        if dirty {
            self.save_config();
        }
    }

    fn clipboard_tab(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let clipboard = &mut self.registry.config_mut().clipboard;
        let mut dirty = false;

        ui.horizontal(|ui| {
            ui.label(t(locale, "settings.hotkey"));
            dirty |= ui.text_edit_singleline(&mut clipboard.hotkey).lost_focus();
        });
        dirty |= ui
            .add(
                egui::Slider::new(&mut clipboard.max_history, 10..=2000)
                    .text(t(locale, "clipboard.max_history")),
            )
            .changed();
        dirty |= ui
            .add(egui::Slider::new(&mut clipboard.poll_ms, 100..=5000).text(t(locale, "clipboard.poll")))
            .changed();

        dirty |= ui
            .checkbox(&mut clipboard.paste_on_select, t(locale, "clipboard.paste_on_select"))
            .changed();

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(format!("{}: {}", t(locale, "clipboard.entries"), self.clipboard.history().len()));
            if ui.button(t(locale, "clipboard.clear")).clicked() {
                self.clipboard.clear();
            }
        });

        if dirty {
            self.save_config();
            self.hotkeys.apply(self.registry.config());
            let config = self.registry.config().clone();
            let _ = astra_core::Module::reload(&mut self.clipboard, &config);
        }
    }

    fn widgets_tab(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let design_names = self.widgets.design_names();
        let mut dirty = false;
        let mut remove = None;

        let count = self.widgets.instances().len();
        for index in 0..count {
            let Some(instance) = self.widgets.instance_mut(index) else { continue };
            let WidgetInstance { kind, template, x, y, width, height, opacity } = instance;

            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("#{}", index + 1));
                    egui::ComboBox::from_id_salt(("widget-kind", index))
                        .selected_text(kind.clone())
                        .show_ui(ui, |ui| {
                            for builtin in BUILTIN_KINDS {
                                if ui.selectable_label(kind == builtin, builtin).clicked() {
                                    *kind = builtin.to_owned();
                                    dirty = true;
                                }
                            }
                            for design in &design_names {
                                let value = format!("{DESIGN_PREFIX}{design}");
                                if ui.selectable_label(kind == &value, design).clicked() {
                                    *kind = value;
                                    dirty = true;
                                }
                            }
                        });
                    if ui.button("✖").clicked() {
                        remove = Some(index);
                    }
                });
                if kind == "custom" {
                    ui.horizontal(|ui| {
                        ui.label(t(locale, "widgets.template"));
                        dirty |= ui.text_edit_singleline(template).lost_focus();
                    });
                    ui.weak(t(locale, "widgets.template_hint"));
                }
                ui.horizontal(|ui| {
                    dirty |= ui.add(egui::DragValue::new(x).prefix("x ")).changed();
                    dirty |= ui.add(egui::DragValue::new(y).prefix("y ")).changed();
                    dirty |= ui.add(egui::DragValue::new(width).prefix("w ")).changed();
                    dirty |= ui.add(egui::DragValue::new(height).prefix("h ")).changed();
                });
                dirty |= ui
                    .add(egui::Slider::new(opacity, 0.2..=1.0).text(t(locale, "widgets.opacity")))
                    .changed();
            });
        }

        if let Some(index) = remove {
            self.widgets.remove(index);
            dirty = true;
        }

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(t(locale, "widgets.add"));
            for kind in BUILTIN_KINDS {
                if ui.button(kind).clicked() {
                    self.widgets.add(kind);
                    dirty = true;
                }
            }
        });

        if dirty {
            self.save_config();
        }
    }


    /// A short page: the Hub is where designs are actually built.
    fn designs_tab(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let theme = self.theme.clone();

        if ui.button(egui::RichText::new(t(locale, "hub.open")).size(14.0)).clicked() {
            self.hub_open = true;
        }
        ui.label(egui::RichText::new(t(locale, "hub.hint")).color(theme.muted).size(12.0));

        ui.add_space(12.0);
        let names = self.widgets.design_names();
        if names.is_empty() {
            ui.label(t(locale, "designs.none"));
        } else {
            ui.label(egui::RichText::new(t(locale, "designs.available")).strong());
            for name in &names {
                ui.horizontal(|ui| {
                    ui.label(name);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(t(locale, "designs.edit")).clicked() {
                            self.design_name = Some(name.clone());
                            self.design_part = 0;
                            self.hub_open = true;
                        }
                    });
                });
            }
        }

        ui.add_space(12.0);
        if ui.button(t(locale, "settings.open_folder")).clicked() {
            crate::win32::shell_execute(&self.widgets.dir().display().to_string());
        }
    }

    fn plugins_tab(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;

        ui.horizontal(|ui| {
            if ui.button(t(locale, "plugins.reload")).clicked() {
                self.plugins.reload_all();
            }
            if ui.button(t(locale, "settings.open_folder")).clicked() {
                crate::win32::shell_execute(&self.plugins.dir().display().to_string());
            }
        });
        ui.add_space(8.0);

        if self.plugins.plugins().is_empty() {
            ui.weak(t(locale, "plugins.none"));
        }
        for plugin in self.plugins.plugins() {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.strong(&plugin.name);
                    ui.weak(&plugin.version);
                });
                match &plugin.error {
                    Some(error) => {
                        ui.colored_label(egui::Color32::from_rgb(0xf3, 0x8b, 0xa8), error);
                    }
                    None => {
                        ui.weak(plugin.path.display().to_string());
                    }
                }
            });
        }

        ui.add_space(8.0);
        ui.label(egui::RichText::new(t(locale, "plugins.widgets")).strong());
        for widget in self.plugins.widgets() {
            ui.horizontal(|ui| {
                ui.label(&widget.title);
                ui.weak(&widget.id);
            });
        }

        ui.add_space(8.0);
        ui.label(egui::RichText::new(t(locale, "plugins.commands")).strong());
        for command in self.plugins.commands() {
            ui.horizontal(|ui| {
                if ui.button(&command.title).clicked() {
                    let _ = self.plugins.run_command(&command.id);
                }
                ui.weak(format!(":{}", command.id));
            });
        }
    }

    fn appearance_tab(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let mut dirty = false;

        ui.horizontal(|ui| {
            ui.label(t(locale, "settings.language"));
            for candidate in Locale::ALL {
                if ui.selectable_label(self.locale == candidate, candidate.label()).clicked()
                    && self.locale != candidate
                {
                    self.locale = candidate;
                    self.registry.config_mut().general.locale = candidate.tag().to_owned();
                    dirty = true;
                }
            }
        });
        ui.weak(t(locale, "settings.language_hint"));

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(t(locale, "settings.theme_file"));
            dirty |= ui
                .text_edit_singleline(&mut self.registry.config_mut().general.theme)
                .lost_focus();
            if ui.button(t(locale, "settings.reload_theme")).clicked() {
                self.reload_theme();
            }
        });

        ui.add_space(8.0);
        ui.label(egui::RichText::new(t(locale, "settings.effects")).strong());
        {
            let effects = &mut self.registry.config_mut().effects;
            dirty |= ui.checkbox(&mut effects.enabled, t(locale, "effects.enabled")).changed();
            dirty |= ui.checkbox(&mut effects.blur, t(locale, "effects.blur")).changed();
            dirty |= ui
                .checkbox(&mut effects.rounded_corners, t(locale, "effects.rounded"))
                .changed();
            dirty |= ui
                .add(
                    egui::Slider::new(&mut effects.inactive_opacity, 0.3..=1.0)
                        .text(t(locale, "effects.inactive_opacity")),
                )
                .changed();
            ui.horizontal(|ui| {
                ui.label(t(locale, "effects.shader"));
                dirty |= ui.text_edit_singleline(&mut effects.widget_shader).lost_focus();
            });
        }

        if dirty {
            self.save_config();
            let effects = self.registry.config().effects.clone();
            self.effects.update_config(&effects);
            self.shaders.invalidate_all();
        }
    }

    /// DesktopForge-style direct customisation of Windows itself.
    fn desktop_tab(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let mut dirty = false;

        ui.label(egui::RichText::new(t(locale, "desktop.wallpaper")).strong());
        ui.horizontal(|ui| {
            let mode = self.registry.config().desktop.wallpaper.mode;
            for candidate in WallpaperMode::ALL {
                if ui.selectable_label(mode == candidate, candidate.label()).clicked() {
                    self.registry.config_mut().desktop.wallpaper.mode = candidate;
                    dirty = true;
                }
            }
        });

        let mode = self.registry.config().desktop.wallpaper.mode;
        let wallpaper = &mut self.registry.config_mut().desktop.wallpaper;
        match mode {
            WallpaperMode::None => {
                ui.weak(t(locale, "desktop.wallpaper_off"));
            }
            WallpaperMode::Image | WallpaperMode::Slideshow => {
                ui.weak(if mode == WallpaperMode::Image {
                    t(locale, "desktop.wallpaper_hint")
                } else {
                    t(locale, "desktop.slideshow_hint")
                });
                dirty |= ui.text_edit_singleline(&mut wallpaper.path).lost_focus();
                if mode == WallpaperMode::Slideshow {
                    dirty |= ui
                        .add(
                            egui::Slider::new(&mut wallpaper.interval_secs, 5..=3600)
                                .text(t(locale, "desktop.interval")),
                        )
                        .changed();
                }
            }
            WallpaperMode::Solid | WallpaperMode::Gradient => {
                ui.horizontal(|ui| {
                    ui.label(t(locale, "desktop.color"));
                    dirty |= ui.text_edit_singleline(&mut wallpaper.color).lost_focus();
                });
                if mode == WallpaperMode::Gradient {
                    ui.horizontal(|ui| {
                        ui.label(t(locale, "desktop.color_end"));
                        dirty |= ui.text_edit_singleline(&mut wallpaper.color_end).lost_focus();
                    });
                }
            }
        }

        if ui.button(t(locale, "desktop.apply")).clicked() {
            dirty = true;
        }

        ui.add_space(12.0);
        // Autostart lives in the registry rather than the config file, so it is
        // read back from Windows rather than mirrored.
        let mut autostart = crate::win32::autostart_enabled();
        if ui.checkbox(&mut autostart, t(locale, "desktop.autostart")).changed()
            && !crate::win32::set_autostart(autostart)
        {
            tracing::error!(autostart, "could not change the autostart entry");
        }

        dirty |= ui
            .checkbox(
                &mut self.registry.config_mut().desktop.hide_taskbar,
                t(locale, "desktop.hide_taskbar"),
            )
            .changed();
        ui.weak(t(locale, "desktop.taskbar_hint"));

        ui.add_space(16.0);
        ui.label(egui::RichText::new(t(locale, "presets.title")).strong());
        ui.weak(t(locale, "presets.hint"));

        ui.horizontal(|ui| {
            ui.text_edit_singleline(&mut self.preset_name);
            if ui.button(t(locale, "presets.save")).clicked() {
                let name = self.preset_name.clone();
                self.save_preset(&name);
            }
        });

        for preset in self.presets.list() {
            ui.horizontal(|ui| {
                if ui.button(&preset).clicked() {
                    self.load_preset(&preset);
                }
                if ui.small_button("\u{2716}").clicked() {
                    self.presets.remove(&preset);
                }
            });
        }

        ui.add_space(16.0);
        ui.label(egui::RichText::new(t(locale, "icons.title")).strong());
        ui.weak(t(locale, "icons.hint"));
        ui.horizontal(|ui| {
            if ui.button(t(locale, "icons.save")).clicked() {
                self.icon_status = self.save_icon_layout();
            }
            if ui.button(t(locale, "icons.restore")).clicked() {
                self.icon_status = self.restore_icon_layout();
            }
            if ui.button(t(locale, "icons.arrange")).clicked() {
                self.icon_status = self.arrange_icons();
            }
        });
        dirty |= ui
            .add(
                egui::Slider::new(&mut self.registry.config_mut().desktop.icon_rows, 2..=20)
                    .text(t(locale, "icons.rows")),
            )
            .changed();
        if self.icon_status > 0 {
            ui.weak(format!("{}: {}", t(locale, "icons.affected"), self.icon_status));
        }

        ui.add_space(12.0);
        ui.label(egui::RichText::new(t(locale, "desktop.widgets")).strong());
        ui.weak(t(locale, "desktop.widgets_hint"));

        if dirty {
            self.save_config();
            self.apply_desktop();
        }
    }

    fn about_tab(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        ui.label(format!("AstraShell {}", env!("CARGO_PKG_VERSION")));
        ui.weak(t(locale, "settings.tagline"));
        ui.add_space(8.0);

        for (label, value) in [
            ("settings.config_path", self.registry.config_path().display().to_string()),
            ("settings.data_dir", self.data_dir.display().to_string()),
            ("settings.shader_dir", self.shaders.dir().display().to_string()),
            ("settings.plugin_dir", self.plugins.dir().display().to_string()),
        ] {
            ui.horizontal(|ui| {
                ui.label(t(locale, label));
                ui.weak(value);
            });
        }

        ui.add_space(12.0);
        if ui.button(t(locale, "tray.exit")).clicked() {
            let ctx = ui.ctx().clone();
            self.exit(&ctx);
        }
    }
}

/// Editable list of strings with add/remove, used for rules and widget ids.
fn list_editor(ui: &mut egui::Ui, items: &mut Vec<String>) -> bool {
    let mut dirty = false;
    let mut remove = None;

    for (index, item) in items.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            dirty |= ui.text_edit_singleline(item).lost_focus();
            if ui.button("✖").clicked() {
                remove = Some(index);
            }
        });
    }
    if let Some(index) = remove {
        items.remove(index);
        dirty = true;
    }
    if ui.button("＋").clicked() {
        items.push(String::new());
        dirty = true;
    }
    dirty
}

fn status_text(locale: Locale, status: ModuleStatus) -> &'static str {
    match status {
        ModuleStatus::Running => t(locale, "status.running"),
        ModuleStatus::Stopped => t(locale, "status.stopped"),
        ModuleStatus::Failed => t(locale, "status.failed"),
    }
}

fn status_color(status: ModuleStatus, theme: &super::style::Theme) -> egui::Color32 {
    match status {
        ModuleStatus::Running => egui::Color32::from_rgb(0xa6, 0xe3, 0xa1),
        ModuleStatus::Stopped => theme.muted,
        ModuleStatus::Failed => egui::Color32::from_rgb(0xf3, 0x8b, 0xa8),
    }
}
