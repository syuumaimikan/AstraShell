//! Borderless shell surfaces, each its own egui viewport.
//!
//! Immediate viewports are used rather than deferred ones because their UI
//! closure can borrow the shell; a deferred viewport would need everything
//! behind `Arc<Mutex<..>>` for no gain.

use astra_core::config::BarPosition;
use astra_core::{ModuleId, SharedState};
use eframe::egui;

use crate::app::Shell;
use crate::features::bar::{Cell, DiskUsage, Popup, Zone, GROUPED};
use crate::features::launcher::{Extra, Item};
use crate::features::media::{MediaCommand, MediaInfo};
use crate::features::plugins::PluginHost;
use crate::i18n::t;
use crate::ui::style::Theme;
use crate::win32;
use crate::win32::audio::{AudioSession, MasterVolume};

/// Window title used to find the bar again from Win32, for pinning it.
pub(crate) const BAR_TITLE: &str = "AstraShell Status Bar";

impl Shell {
    pub(crate) fn show_surfaces(&mut self, ctx: &egui::Context) {
        // A fullscreen window owns the screen, so the bar hides rather than
        // floating over its title bar controls. The viewport itself is kept
        // alive and only toggled: destroying and re-creating an immediate
        // viewport between frames makes egui panic with "the user callback was
        // never called".
        let visible = !self.window_manager.fullscreen_active();

        if self.registry.is_running(ModuleId::StatusBar) {
            // YASB puts a bar on every screen; so does this.
            for (index, monitor) in win32::monitors().into_iter().enumerate() {
                self.show_bar(ctx, index, monitor, visible);
            }
            if !visible {
                self.bar_popup = None;
                self.bar_popup_focused = false;
            }
            self.show_bar_popup(ctx, visible);
        }
        // Every surface below is rendered on every frame and merely toggled
        // between visible and hidden. Dropping an immediate viewport and
        // bringing it back panics inside egui when the window cannot be
        // re-created, which showed up as the shell exiting on an ordinary
        // Alt+Space.
        self.show_launcher(ctx);
        self.show_clipboard(ctx);
        self.show_widgets(ctx);
        self.show_hub(ctx);
    }

    // --- status bar -------------------------------------------------------

    fn show_bar(
        &mut self,
        ctx: &egui::Context,
        index: usize,
        monitor: win32::Monitor,
        visible: bool,
    ) {
        let (position, size) = self.bar_geometry(ctx, &monitor);

        let builder = egui::ViewportBuilder::default()
            .with_title(if index == 0 {
                BAR_TITLE.to_owned()
            } else {
                format!("{BAR_TITLE} {index}")
            })
            .with_position(position)
            .with_inner_size(size)
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(true)
            .with_taskbar(false)
            .with_window_level(egui::WindowLevel::AlwaysOnTop);

        let layout_name = self.window_manager.layout().label();
        self.bar.set_layout_name(layout_name);

        // Upload the art before borrowing the plugin host for the closure.
        let media = self.bar.media();
        let art = self.media_art(ctx, &media);

        let zones =
            [self.bar.cells(Zone::Left), self.bar.cells(Zone::Center), self.bar.cells(Zone::Right)];
        let snapshot = self.state.read();
        let theme = self.theme.clone();
        let plugins = self.registry.is_running(ModuleId::Plugins).then_some(&self.plugins);

        let mut command: Option<MediaCommand> = None;
        let mut toggle: Option<(Popup, f32)> = None;
        let mut workspace: Option<usize> = None;

        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of(("astra-bar", monitor.handle)),
            builder,
            |ui, _class| {
                // Re-assert geometry every frame: the bar must not be draggable
                // and has to follow resolution or DPI changes.
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
                    position[0],
                    position[1],
                )));
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Visible(visible));

                // Clicking a chip would otherwise leave egui's focus ring on
                // it, which reads as a white outline across the bar.
                let visuals = &mut ui.style_mut().visuals;
                visuals.widgets.hovered.bg_stroke = egui::Stroke::NONE;
                visuals.widgets.active.bg_stroke = egui::Stroke::NONE;
                visuals.widgets.open.bg_stroke = egui::Stroke::NONE;
                visuals.selection.stroke = egui::Stroke::NONE;
                visuals.window_stroke = egui::Stroke::NONE;

                egui::Frame::NONE
                    .fill(theme.bar.background)
                    .inner_margin(egui::Margin::symmetric(theme.bar.padding as i8, 0))
                    .show(ui, |ui| {
                        ui.set_height(size.y);
                        // The viewport rect is the whole bar; `max_rect` here
                        // is only as wide as the content laid out so far, which
                        // would make the three zones overlap on the left.
                        let full = ui
                            .ctx()
                            .viewport_rect()
                            .shrink2(egui::vec2(theme.bar.padding, 0.0));

                        // The centre zone is laid out first so the side zones
                        // cannot push the clock off the middle of the screen.
                        zone_ui(ui, full, egui::Align::Center, |ui| {
                            draw_zone(
                                ui,
                                &zones[1],
                                &theme,
                                &snapshot,
                                plugins,
                                &mut toggle,
                                &mut workspace,
                            );
                        });
                        zone_ui(ui, full, egui::Align::Min, |ui| {
                            draw_zone(
                                ui,
                                &zones[0],
                                &theme,
                                &snapshot,
                                plugins,
                                &mut toggle,
                                &mut workspace,
                            );
                        });
                        zone_ui(ui, full, egui::Align::Max, |ui| {
                            // This zone lays out right to left, so the items are
                            // walked in reverse while each group keeps its own
                            // internal order.
                            draw_items(
                                ui,
                                &group_cells(&zones[2]),
                                true,
                                &theme,
                                &snapshot,
                                plugins,
                                &mut toggle,
                                &mut workspace,
                                Some((&media, art.as_ref(), &mut command)),
                            );
                        });
                    });
            },
        );

        if let Some(command) = command {
            self.bar.media_command(command);
        }
        if let Some(index) = workspace {
            self.window_manager.switch_workspace(index);
        }
        if let Some((popup, anchor)) = toggle {
            self.toggle_bar_popup(popup, anchor);
        }
    }

    /// Open, close or move the panel hanging below a bar chip.
    fn toggle_bar_popup(&mut self, popup: Popup, anchor: f32) {
        self.bar_popup = match self.bar_popup {
            Some((current, _)) if current == popup => None,
            _ => Some((popup, anchor)),
        };
        self.bar_popup_focused = false;
    }

    /// The panel a bar chip opened: calendar, volume mixer or disk usage.
    fn show_bar_popup(&mut self, ctx: &egui::Context, bar_visible: bool) {
        let open = bar_visible && self.bar_popup.is_some();
        let (popup, anchor) = self.bar_popup.unwrap_or((Popup::System, 0.0));

        // Viewports need an explicit size, so each panel derives its height
        // from how many rows it is about to draw.
        let size = match popup {
            Popup::Calendar => egui::vec2(300.0, 250.0),
            Popup::Volume => {
                let rows = 1 + self.bar.audio_sessions().len().min(5);
                egui::vec2(320.0, 96.0 + 62.0 * rows as f32)
            }
            Popup::Disks => {
                let rows = self.bar.disks().len().max(1);
                egui::vec2(320.0, 58.0 + 46.0 * rows as f32)
            }
            Popup::System => egui::vec2(300.0, 168.0),
        };

        let scale = ctx.pixels_per_point().max(0.1);
        let area = win32::primary_monitor().work_area;
        let screen_width = area.width as f32 / scale;
        let x = (anchor - size.x / 2.0).clamp(4.0, (screen_width - size.x - 4.0).max(4.0));
        let bar = self.bar_height();
        let y = match self.registry.config().bar.position {
            BarPosition::Top => area.y as f32 / scale + bar + 6.0,
            BarPosition::Bottom => (area.y + area.height) as f32 / scale - bar - size.y - 6.0,
        };

        let builder = egui::ViewportBuilder::default()
            .with_title("AstraShell Panel")
            .with_position([x, y])
            .with_inner_size(size)
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(true)
            .with_taskbar(false)
            .with_window_level(egui::WindowLevel::AlwaysOnTop);

        let theme = self.theme.clone();
        let master = self.bar.volume_state();
        let sessions = self.bar.audio_sessions().to_vec();
        let disks = self.bar.disks().to_vec();
        let snapshot = self.state.read();

        // Take the focus on the first frame so losing it can dismiss the panel.
        let focus_panel = !self.bar_popup_focused;
        self.bar_popup_focused = true;

        let mut close = false;
        let mut volume_change: Option<(Option<u32>, f32)> = None;
        let mut mute_toggle: Option<(Option<u32>, bool)> = None;

        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("astra-panel"),
            builder,
            |ui, _class| {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Visible(open));
                if !open {
                    return;
                }
                if focus_panel {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
                }

                fill_surface(ui, theme.popup, |ui| {
                    match popup {
                        Popup::Calendar => calendar_panel(ui, &theme),
                        Popup::Volume => volume_panel(
                            ui,
                            &theme,
                            master,
                            &sessions,
                            &mut volume_change,
                            &mut mute_toggle,
                        ),
                        Popup::Disks => disk_panel(ui, &theme, &disks),
                        Popup::System => system_panel(ui, &theme, &snapshot),
                    }

                    // Clicking anywhere else dismisses the panel, which is what
                    // every other shell popup does.
                    close = ui.ctx().input(|i| {
                        i.key_pressed(egui::Key::Escape)
                            || i.viewport().close_requested()
                            || (!focus_panel && i.viewport().focused == Some(false))
                    });
                });
            },
        );

        if let Some((pid, level)) = volume_change {
            match pid {
                Some(pid) => win32::audio::set_session_volume(pid, level),
                None => win32::audio::set_master_volume(level),
            }
        }
        if let Some((pid, muted)) = mute_toggle {
            match pid {
                Some(pid) => win32::audio::set_session_muted(pid, muted),
                None => win32::audio::set_master_muted(muted),
            }
        }
        if close {
            self.bar_popup = None;
            self.bar_popup_focused = false;
        }
    }

    /// Bar position and size in logical points, measured against the display's
    /// full bounds.
    ///
    /// The work area is deliberately *not* used: registering the bar as an
    /// appbar shrinks the work area by the bar's own height, so positioning
    /// against it would make the bar step down the screen a little further
    /// every frame.
    fn bar_geometry(&self, ctx: &egui::Context, monitor: &win32::Monitor) -> ([f32; 2], egui::Vec2) {
        let scale = ctx.pixels_per_point().max(0.1);
        let bounds = monitor.bounds;
        let height = self.bar_height();

        let x = bounds.x as f32 / scale;
        let width = bounds.width as f32 / scale;
        let y = match self.bar.config().position {
            BarPosition::Top => bounds.y as f32 / scale,
            BarPosition::Bottom => (bounds.y + bounds.height) as f32 / scale - height,
        };
        ([x, y], egui::vec2(width, height))
    }

    /// Bar height in logical points; the stylesheet wins over the config.
    pub(crate) fn bar_height(&self) -> f32 {
        self.theme.bar_height.unwrap_or(self.bar.config().height).max(1.0)
    }

    /// Upload the current album art, reusing the texture until the track changes.
    fn media_art(&mut self, ctx: &egui::Context, media: &MediaInfo) -> Option<egui::TextureHandle> {
        let Some(art) = &media.art else {
            self.media_texture = None;
            return None;
        };

        if self.media_texture.as_ref().map(|(generation, _)| *generation)
            != Some(media.art_generation)
        {
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [art.width as usize, art.height as usize],
                &art.rgba,
            );
            let texture = ctx.load_texture("media-art", image, egui::TextureOptions::LINEAR);
            self.media_texture = Some((media.art_generation, texture));
        }
        self.media_texture.as_ref().map(|(_, texture)| texture.clone())
    }

    // --- launcher ---------------------------------------------------------

    fn show_launcher(&mut self, ctx: &egui::Context) {
        let open = self.launcher.open;
        let size = self.theme.launcher_size;
        let builder = popup_viewport("AstraShell Launcher", size);

        let theme = self.theme.clone();
        let hint = t(self.locale, "launcher.hint");
        // Building results for a hidden launcher would search on every frame.
        let items = if open { self.launcher.results(&self.search, &self.plugins) } else { Vec::new() };
        let icons = if open { self.launcher_icons(ctx, &items) } else { Vec::new() };

        let launcher = &mut self.launcher;
        let mut activate: Option<Item> = None;
        let mut run_extra: Option<(Item, Extra)> = None;
        let mut close = false;

        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("astra-launcher"),
            builder,
            |ui, _class| {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Visible(open));
                if !open {
                    return;
                }

                // The window is created without activation, so it has to ask
                // for keyboard focus itself the first frame it exists.
                if launcher.focus_pending {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
                    launcher.focus_pending = false;
                }

                surface_frame(theme.launcher, theme.launcher.rounding).show(ui, |ui| {
                    search_field(ui, &theme, &mut launcher.query, hint);

                    let keys = ui.ctx().input(|i| Keys {
                        up: i.key_pressed(egui::Key::ArrowUp),
                        down: i.key_pressed(egui::Key::ArrowDown),
                        enter: i.key_pressed(egui::Key::Enter),
                        escape: i.key_pressed(egui::Key::Escape),
                        closed: i.viewport().close_requested(),
                        // Alt+1..9 activates a row directly, like Flow Launcher.
                        alt_digit: i
                            .modifiers
                            .alt
                            .then(|| (1..=9).find(|n| i.key_pressed(digit_key(*n))))
                            .flatten(),
                    });

                    if !items.is_empty() {
                        if keys.down {
                            launcher.selected = (launcher.selected + 1) % items.len();
                        }
                        if keys.up {
                            launcher.selected = (launcher.selected + items.len() - 1) % items.len();
                        }
                    }
                    launcher.selected = launcher.selected.min(items.len().saturating_sub(1));

                    close = keys.escape || keys.closed;
                    if keys.enter {
                        activate = items.get(launcher.selected).cloned();
                    }
                    if let Some(digit) = keys.alt_digit {
                        activate = items.get(digit - 1).cloned();
                    }

                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for (index, item) in items.iter().enumerate() {
                            let icon = icons.get(index).and_then(|icon| icon.as_ref());
                            let selected = index == launcher.selected;
                            if result_row(ui, &theme, item, icon, index, selected) {
                                activate = Some(item.clone());
                            }

                            // Secondary actions hang under the selected row.
                            if selected {
                                let available = item.extras();
                                if !available.is_empty() {
                                    ui.horizontal(|ui| {
                                        ui.add_space(44.0);
                                        for extra in available {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        egui::RichText::new(extra.label())
                                                            .size(11.0)
                                                            .color(theme.muted),
                                                    )
                                                    .frame(false),
                                                )
                                                .clicked()
                                            {
                                                run_extra = Some((item.clone(), extra));
                                            }
                                        }
                                    });
                                }
                            }
                        }
                    });
                });
            },
        );

        if let Some((item, extra)) = run_extra {
            self.launcher.run_extra(&item, extra);
        } else if let Some(item) = activate {
            self.launcher.activate(&item, &mut self.plugins);
        } else if close {
            self.launcher.close();
        }
    }

    /// Resolve and cache one shell icon per visible result.
    fn launcher_icons(
        &mut self,
        ctx: &egui::Context,
        items: &[Item],
    ) -> Vec<Option<egui::TextureHandle>> {
        items
            .iter()
            .map(|item| {
                let path = item.icon_path()?;
                if let Some(texture) = self.icon_cache.get(path) {
                    return texture.clone();
                }

                let texture = win32::icons::for_path(path).map(|icon| {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [icon.width as usize, icon.height as usize],
                        &icon.rgba,
                    );
                    ctx.load_texture(path, image, egui::TextureOptions::LINEAR)
                });
                self.icon_cache.insert(path.to_owned(), texture.clone());
                texture
            })
            .collect()
    }

    // --- clipboard history ------------------------------------------------

    fn show_clipboard(&mut self, ctx: &egui::Context) {
        let open = self.clipboard.open;
        let builder = popup_viewport("AstraShell Clipboard", egui::vec2(520.0, 460.0));

        let style = self.theme.launcher;
        let muted = self.theme.muted;
        let locale = self.locale;
        let clipboard = &mut self.clipboard;

        let mut apply = None;
        let mut pin = None;
        let mut remove = None;
        let mut close = false;

        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("astra-clipboard"),
            builder,
            |ui, _class| {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Visible(open));
                if !open {
                    return;
                }
                if clipboard.focus_pending {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
                    clipboard.focus_pending = false;
                }

                fill_surface(ui, style, |ui| {
                    ui.horizontal(|ui| {
                        ui.strong(t(locale, "module.clipboard"));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.weak(t(locale, "clipboard.hint"));
                        });
                    });
                    ui.add(
                        egui::TextEdit::singleline(&mut clipboard.query)
                            .hint_text(t(locale, "clipboard.search"))
                            .desired_width(f32::INFINITY),
                    )
                    .request_focus();

                    let (escape, closed, digit) = ui.ctx().input(|i| {
                        (
                            i.key_pressed(egui::Key::Escape),
                            i.viewport().close_requested(),
                            i.modifiers
                                .alt
                                .then(|| (1..=9).find(|n| i.key_pressed(digit_key(*n))))
                                .flatten(),
                        )
                    });
                    close = escape || closed;

                    // Alt+N picks the Nth visible entry, as Clibor does.
                    if let Some(digit) = digit {
                        if let Some((index, _)) = clipboard.filtered().get(digit - 1) {
                            apply = Some(*index);
                        }
                    }

                    ui.separator();
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for (index, entry) in clipboard.filtered() {
                            let row = egui::Frame::NONE
                                .corner_radius(6.0)
                                .inner_margin(egui::Margin::symmetric(8, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(if entry.pinned {
                                                    "★"
                                                } else {
                                                    "☆"
                                                })
                                                .frame(false),
                                            )
                                            .clicked()
                                        {
                                            pin = Some(index);
                                        }

                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            ui.label(entry.preview(72));
                                            ui.label(
                                                egui::RichText::new(relative_age(
                                                    entry.captured_at,
                                                ))
                                                .color(muted)
                                                .size(10.0),
                                            );
                                        });

                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .add(egui::Button::new("✖").frame(false))
                                                    .clicked()
                                                {
                                                    remove = Some(index);
                                                }
                                            },
                                        );
                                    });
                                })
                                .response;

                            if row.interact(egui::Sense::click()).clicked() {
                                apply = Some(index);
                            }
                        }
                    });
                });
            },
        );

        if let Some(index) = apply {
            let paste = self.registry.config().clipboard.paste_on_select;
            self.clipboard.apply(index, paste);
        }
        if let Some(index) = pin {
            self.clipboard.toggle_pin(index);
        }
        if let Some(index) = remove {
            self.clipboard.remove(index);
        }
        if close {
            self.clipboard.close();
        }
    }

    // --- desktop widgets --------------------------------------------------

    fn show_widgets(&mut self, ctx: &egui::Context) {
        let running = self.registry.is_running(ModuleId::DesktopWidgets);
        let style = self.theme.widget;
        let shader = self.registry.config().effects.widget_shader.clone();
        let shaders_enabled = self.registry.config().effects.enabled && !shader.is_empty();
        let plugins_running = self.registry.is_running(ModuleId::Plugins);
        let time = self.elapsed();
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.1);

        let mut moved: Vec<(usize, f32, f32)> = Vec::new();

        // Viewports are never dropped, so keep rendering the ones that existed
        // before the list shrank; they are simply hidden.
        let live = self.widgets.instances().len();
        self.widget_viewports = self.widget_viewports.max(live);

        for index in 0..self.widget_viewports {
            let shown = running && index < live;
            let instance = self
                .widgets
                .instances()
                .get(index)
                .cloned()
                .unwrap_or_default();

            let builder = egui::ViewportBuilder::default()
                .with_title(format!("AstraShell Widget {index}"))
                .with_position([instance.x, instance.y])
                .with_inner_size([instance.width, instance.height])
                .with_decorations(false)
                .with_resizable(false)
                .with_transparent(true)
                .with_taskbar(false)
                .with_window_level(egui::WindowLevel::AlwaysOnBottom);

            let design = instance
                .kind
                .strip_prefix(crate::features::widgets::DESIGN_PREFIX)
                .map(str::to_owned);

            // Where the pointer sits inside this widget, in design space.
            let pointer = design
                .as_ref()
                .and_then(|name| self.widgets.design(name).map(|d| (d.width, d.height)))
                .map(|(width, height)| {
                    design_pointer(ctx, index, instance.width, instance.height, width, height)
                })
                .unwrap_or_default();

            let elapsed = if let Some(name) = &design {
                self.widgets.tick_runtime(index, name, pointer, dt)
            } else {
                0
            };

            // Resolve the design up front: painting must not hold a borrow of
            // the widget module, which the notes editor needs mutably.
            let frame = design.as_ref().map(|name| {
                let inputs = self.widgets.inputs(index);
                let clock = if elapsed > 0 { elapsed } else { (time * 1000.0) as u32 };
                self.widgets
                    .design(name)
                    .map(|design| crate::ui::design::resolve(design, clock, &inputs))
            });

            let particles = design
                .as_ref()
                .and_then(|name| {
                    let config = self.widgets.design(name)?.particles.clone();
                    let runtime = self.widgets.runtime(index)?;
                    Some((config?, runtime.particles.clone()))
                })
                .filter(|(_, live)| !live.is_empty());

            let body = if design.is_some() {
                None
            } else if instance.kind == "custom" {
                Some(self.widgets.render_template(&instance.template))
            } else {
                None
            };
            let body = body
                .or_else(|| self.widgets.content(&instance.kind))
                .or_else(|| {
                    plugins_running.then(|| self.plugins.widget_text(&instance.kind)).flatten()
                })
                .unwrap_or_else(|| format!("? {}", instance.kind));

            let widgets = &mut self.widgets;
            let shaders = &self.shaders;
            let mut delta = egui::Vec2::ZERO;
            let mut pressed = false;

            ctx.show_viewport_immediate(
                egui::ViewportId::from_hash_of(("astra-widget", index)),
                builder,
                |ui, _class| {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Visible(shown));
                    if !shown {
                        return;
                    }

                    let mut style = style;
                    style.background = style.background.gamma_multiply(instance.opacity);

                    fill_surface(ui, style, |ui| {
                        if shaders_enabled {
                            shaders.paint(ui, ui.max_rect(), &shader, time);
                        }

                        if let Some(frame) = &frame {
                            match frame {
                                Some(frame) => {
                                    crate::ui::design::paint(ui, ui.max_rect(), frame);
                                    if let Some((config, live)) = &particles {
                                        crate::ui::design::paint_particles(
                                            ui,
                                            ui.max_rect(),
                                            frame,
                                            config,
                                            live,
                                        );
                                    }
                                }
                                None => {
                                    ui.label(
                                        egui::RichText::new("? design not found")
                                            .color(style.foreground),
                                    );
                                }
                            }
                        } else if instance.kind == "notes" {
                            ui.add_sized(
                                ui.available_size(),
                                egui::TextEdit::multiline(widgets.note_mut(index)),
                            );
                        } else {
                            ui.label(
                                egui::RichText::new(body.as_str())
                                    .color(style.foreground)
                                    .size(18.0),
                            );
                        }

                        // Drag anywhere on the body to move the widget.
                        let response = ui.interact(
                            ui.max_rect(),
                            ui.id().with("drag"),
                            egui::Sense::click_and_drag(),
                        );
                        if response.dragged() {
                            delta = response.drag_delta();
                        }
                        if response.clicked() {
                            pressed = true;
                        }
                    });
                },
            );

            if delta != egui::Vec2::ZERO {
                moved.push((index, instance.x + delta.x, instance.y + delta.y));
            }
            if pressed {
                if let Some(name) = &design {
                    self.widgets.press(index, name);
                }
            }
        }

        if !moved.is_empty() {
            for (index, x, y) in moved {
                self.widgets.set_position(index, x, y);
            }
            self.save_config();
        }
    }
}

struct Keys {
    up: bool,
    down: bool,
    enter: bool,
    escape: bool,
    closed: bool,
    alt_digit: Option<usize>,
}

fn digit_key(digit: usize) -> egui::Key {
    const KEYS: [egui::Key; 9] = [
        egui::Key::Num1,
        egui::Key::Num2,
        egui::Key::Num3,
        egui::Key::Num4,
        egui::Key::Num5,
        egui::Key::Num6,
        egui::Key::Num7,
        egui::Key::Num8,
        egui::Key::Num9,
    ];
    KEYS[digit - 1]
}

// --- bar building blocks ---------------------------------------------------

/// Lay one zone out over the full bar rect, aligned left, centre or right.
fn zone_ui(
    ui: &mut egui::Ui,
    full: egui::Rect,
    align: egui::Align,
    contents: impl FnOnce(&mut egui::Ui),
) {
    // Neither `left_to_right` with a centred main axis nor `top_down(Center)`
    // reliably centres a content-sized row, so the centre zone is placed with
    // an anchored Area, which is the primitive built for exactly this.
    if align == egui::Align::Center {
        egui::Area::new(egui::Id::new("astra-bar-center"))
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(ui.ctx(), |ui| {
                ui.horizontal(contents);
            });
        return;
    }

    let layout = if align == egui::Align::Max {
        egui::Layout::right_to_left(egui::Align::Center)
    } else {
        egui::Layout::left_to_right(egui::Align::Center)
    };
    ui.scope_builder(egui::UiBuilder::new().max_rect(full).layout(layout), |ui| {
        ui.set_height(full.height());
        contents(ui);
    });
}

#[allow(clippy::too_many_arguments)]
/// One drawable bar item: a single cell, or a run of readouts sharing a pill.
type BarItem<'a> = &'a [Cell];

/// Split a zone into items, keeping consecutive grouped ids together the way
/// the reference bar keeps CPU / RAM / GPU in one pill.
fn group_cells(cells: &[Cell]) -> Vec<BarItem<'_>> {
    let mut items = Vec::new();
    let mut index = 0;

    while index < cells.len() {
        if GROUPED.contains(&cells[index].id.as_str()) {
            let end = cells[index..]
                .iter()
                .position(|cell| !GROUPED.contains(&cell.id.as_str()))
                .map_or(cells.len(), |offset| index + offset);
            items.push(&cells[index..end]);
            index = end;
        } else {
            items.push(&cells[index..index + 1]);
            index += 1;
        }
    }
    items
}

#[allow(clippy::too_many_arguments)]
fn draw_zone(
    ui: &mut egui::Ui,
    cells: &[Cell],
    theme: &Theme,
    snapshot: &SharedState,
    plugins: Option<&PluginHost>,
    toggle: &mut Option<(Popup, f32)>,
    workspace: &mut Option<usize>,
) {
    draw_items(ui, &group_cells(cells), false, theme, snapshot, plugins, toggle, workspace, None);
}

#[allow(clippy::too_many_arguments)]
fn draw_items(
    ui: &mut egui::Ui,
    items: &[BarItem<'_>],
    reverse: bool,
    theme: &Theme,
    snapshot: &SharedState,
    plugins: Option<&PluginHost>,
    toggle: &mut Option<(Popup, f32)>,
    workspace: &mut Option<usize>,
    mut media: Option<(&MediaInfo, Option<&egui::TextureHandle>, &mut Option<MediaCommand>)>,
) {
    let ordered: Vec<&BarItem<'_>> = if reverse {
        items.iter().rev().collect()
    } else {
        items.iter().collect()
    };

    for item in ordered {
        if item.len() > 1 {
            draw_group(ui, item, reverse, theme, toggle);
            continue;
        }

        let cell = &item[0];
        match cell.id.as_str() {
            "workspaces" => {
                if let Some(clicked) = workspace_pills(ui, theme, snapshot) {
                    *workspace = Some(clicked);
                }
            }
            "media" => {
                if let Some((info, art, command)) = media.as_mut() {
                    media_cell(ui, info, *art, theme, command);
                }
            }
            _ => draw_cell(ui, cell, theme, plugins, toggle),
        }
    }
}

/// Several readouts inside one pill, separated by spacing rather than lines.
fn draw_group(
    ui: &mut egui::Ui,
    cells: &[Cell],
    reverse: bool,
    theme: &Theme,
    toggle: &mut Option<(Popup, f32)>,
) {
    // In the right-hand zone the pill's own contents lay out right to left, so
    // the cells are fed in reverse to keep the readouts in reading order.
    let ordered: Vec<&Cell> =
        if reverse { cells.iter().rev().collect() } else { cells.iter().collect() };

    let response = chip(ui, theme, |ui| {
        for (index, cell) in ordered.into_iter().enumerate() {
            if index > 0 {
                ui.add_space(10.0);
            }
            if !cell.glyph.is_empty() {
                ui.colored_label(theme.accent, cell.glyph);
            }
            ui.colored_label(theme.bar.foreground, &cell.text);
        }
    });

    // The whole pill opens the panel of whichever cell was clicked first.
    if let Some(popup) = cells.iter().find_map(|cell| cell.popup) {
        let response = response.interact(egui::Sense::click());
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() {
            *toggle = Some((popup, response.rect.center().x));
        }
    }
}

/// One bar chip: optional accent glyph plus text, clickable when it owns a popup.
fn draw_cell(
    ui: &mut egui::Ui,
    cell: &Cell,
    theme: &Theme,
    plugins: Option<&PluginHost>,
    toggle: &mut Option<(Popup, f32)>,
) {
    // `{id}` marks a widget the bar could not resolve; try the plugin host.
    let text = match plugins {
        Some(host) if cell.text.starts_with('{') => host
            .widget_text(cell.text.trim_matches(['{', '}']))
            .unwrap_or_else(|| cell.text.clone()),
        _ => cell.text.clone(),
    };
    if text.is_empty() && cell.glyph.is_empty() {
        return;
    }

    let response = chip(ui, theme, |ui| {
        if !cell.glyph.is_empty() {
            ui.colored_label(theme.accent, cell.glyph);
        }
        if !text.is_empty() {
            ui.colored_label(theme.bar.foreground, text);
        }
    });

    if let Some(popup) = cell.popup {
        let response = response.interact(egui::Sense::click());
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() {
            *toggle = Some((popup, response.rect.center().x));
        }
    }
}

/// Rounded, subtly filled container shared by every bar chip.
fn chip(ui: &mut egui::Ui, theme: &Theme, contents: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    egui::Frame::NONE
        .fill(theme.chip)
        .corner_radius(theme.chip_rounding)
        .stroke(egui::Stroke::new(1.0, theme.chip_outline))
        .inner_margin(egui::Margin::symmetric(11, 3))
        .outer_margin(egui::Margin::symmetric(4, 0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.horizontal_centered(contents)
        })
        .response
}

/// Workspace pills; returns the workspace the user clicked.
fn workspace_pills(ui: &mut egui::Ui, theme: &Theme, snapshot: &SharedState) -> Option<usize> {
    let mut clicked = None;
    for index in 0..snapshot.workspace_count.max(1) {
        let active = index == snapshot.active_workspace;
        let fill = if active { theme.accent.gamma_multiply(0.9) } else { theme.chip };
        let text_color = if active { theme.bar.background } else { theme.muted };

        let response = egui::Frame::NONE
            .fill(fill)
            .corner_radius(theme.chip_rounding)
            .stroke(egui::Stroke::new(1.0, theme.chip_outline))
            .inner_margin(egui::Margin::symmetric(10, 3))
            .outer_margin(egui::Margin::symmetric(2, 0))
            .show(ui, |ui| {
                ui.colored_label(text_color, format!("{}", index + 1));
            })
            .response;

        if response.interact(egui::Sense::click()).clicked() {
            clicked = Some(index);
        }
    }
    clicked
}

fn media_cell(
    ui: &mut egui::Ui,
    media: &MediaInfo,
    art: Option<&egui::TextureHandle>,
    theme: &Theme,
    command: &mut Option<MediaCommand>,
) {
    if !media.has_session {
        return;
    }

    chip(ui, theme, |ui| {
        if let Some(texture) = art {
            ui.add(
                egui::Image::new(texture)
                    .fit_to_exact_size(egui::vec2(22.0, 22.0))
                    .corner_radius(11.0),
            );
        }

        let label = media.label();
        if !label.is_empty() {
            ui.colored_label(theme.bar.foreground, truncate(&label, 26));
        }

        for (glyph, action) in [
            ("\u{23ee}", MediaCommand::Previous),
            (if media.playing { "\u{23f8}" } else { "\u{25b6}" }, MediaCommand::PlayPause),
            ("\u{23ed}", MediaCommand::Next),
        ] {
            if ui.add(egui::Button::new(glyph).frame(false)).clicked() {
                *command = Some(action);
            }
        }
    });
}

// --- bar panels ------------------------------------------------------------

fn panel_heading(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    ui.label(egui::RichText::new(text).color(theme.muted).size(11.0));
    ui.add_space(6.0);
}

/// Labelled usage bar, the row style shared by the disk and system panels.
fn meter(ui: &mut egui::Ui, theme: &Theme, label: &str, detail: &str, fraction: f32) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).color(theme.popup.foreground).size(12.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new(detail).color(theme.muted).size(12.0));
        });
    });

    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3.0, theme.chip);

    let filled = egui::Rect::from_min_size(
        rect.min,
        egui::vec2(rect.width() * fraction.clamp(0.0, 1.0), rect.height()),
    );
    ui.painter().rect_filled(filled, 3.0, theme.accent);
    ui.add_space(12.0);
}

fn disk_panel(ui: &mut egui::Ui, theme: &Theme, disks: &[DiskUsage]) {
    panel_heading(ui, theme, "STORAGE");
    if disks.is_empty() {
        ui.label(egui::RichText::new("No drives reported").color(theme.muted).size(12.0));
        return;
    }
    for disk in disks {
        let detail = format!(
            "{} / {}",
            crate::features::bar::human_bytes(disk.used),
            crate::features::bar::human_bytes(disk.total)
        );
        meter(ui, theme, &disk.label.to_uppercase(), &detail, disk.fraction());
    }
}

fn system_panel(ui: &mut egui::Ui, theme: &Theme, snapshot: &SharedState) {
    panel_heading(ui, theme, "SYSTEM");
    meter(ui, theme, "CPU", &format!("{:.0}%", snapshot.cpu_percent), snapshot.cpu_percent / 100.0);
    meter(
        ui,
        theme,
        "MEMORY",
        &format!("{:.0}%", snapshot.memory_percent),
        snapshot.memory_percent / 100.0,
    );
    ui.label(
        egui::RichText::new(format!(
            "{} windows on workspace {}",
            snapshot.managed_windows,
            snapshot.active_workspace + 1
        ))
        .color(theme.muted)
        .size(12.0),
    );
}

/// Master volume plus one slider per application currently playing audio.
fn volume_panel(
    ui: &mut egui::Ui,
    theme: &Theme,
    master: MasterVolume,
    sessions: &[AudioSession],
    volume_change: &mut Option<(Option<u32>, f32)>,
    mute_toggle: &mut Option<(Option<u32>, bool)>,
) {
    panel_heading(ui, theme, "OUTPUT");
    volume_row(ui, theme, "Master", master.volume, master.muted, None, volume_change, mute_toggle);

    ui.add_space(4.0);
    panel_heading(ui, theme, "APPLICATIONS");
    if sessions.is_empty() {
        ui.label(egui::RichText::new("Nothing is playing").color(theme.muted).size(12.0));
        return;
    }

    egui::ScrollArea::vertical().show(ui, |ui| {
        for session in sessions {
            volume_row(
                ui,
                theme,
                &session.name,
                session.volume,
                session.muted,
                Some(session.pid),
                volume_change,
                mute_toggle,
            );
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn volume_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    level: f32,
    muted: bool,
    pid: Option<u32>,
    volume_change: &mut Option<(Option<u32>, f32)>,
    mute_toggle: &mut Option<(Option<u32>, bool)>,
) {
    ui.horizontal(|ui| {
        if ui.add(egui::Button::new(if muted { "🔇" } else { "🔊" }).frame(false)).clicked() {
            *mute_toggle = Some((pid, !muted));
        }
        ui.label(egui::RichText::new(truncate(label, 20)).color(theme.popup.foreground).size(12.0));
    });

    let mut value = level;
    if ui.add(egui::Slider::new(&mut value, 0.0..=1.0).show_value(false)).changed() {
        *volume_change = Some((pid, value));
    }
    ui.add_space(8.0);
}

/// Month view for the current date, Sunday-first like the Windows calendar.
fn calendar_panel(ui: &mut egui::Ui, theme: &Theme) {
    let now = win32::local_time();
    panel_heading(ui, theme, &format!("{} {}", month_name(now.month), now.year));

    let first_weekday = weekday_of(now.year, now.month, 1);
    let days = days_in_month(now.year, now.month);

    egui::Grid::new("calendar").num_columns(7).spacing([8.0, 6.0]).show(ui, |ui| {
        for name in ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"] {
            ui.label(egui::RichText::new(name).color(theme.muted).size(11.0));
        }
        ui.end_row();

        let mut column = 0;
        for _ in 0..first_weekday {
            ui.label("");
            column += 1;
        }
        for day in 1..=days {
            let text = egui::RichText::new(format!("{day:>2}")).size(12.0);
            if day == now.day {
                ui.label(text.color(theme.accent).strong());
            } else {
                ui.label(text.color(theme.popup.foreground));
            }

            column += 1;
            if column % 7 == 0 {
                ui.end_row();
            }
        }
    });
}

fn month_name(month: u16) -> &'static str {
    const NAMES: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September",
        "October", "November", "December",
    ];
    NAMES.get(month.saturating_sub(1) as usize).copied().unwrap_or("")
}

fn days_in_month(year: u16, month: u16) -> u16 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 30,
    }
}

fn is_leap(year: u16) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Sakamoto's method; 0 = Sunday.
fn weekday_of(year: u16, month: u16, day: u16) -> u16 {
    const OFFSETS: [u16; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let month = month.clamp(1, 12);
    let year = if month < 3 { year - 1 } else { year };
    (year + year / 4 - year / 100 + year / 400 + OFFSETS[(month - 1) as usize] + day) % 7
}

// --- launcher building blocks ----------------------------------------------

fn search_field(ui: &mut egui::Ui, theme: &Theme, query: &mut String, hint: &str) {
    egui::Frame::NONE
        .fill(theme.chip)
        .corner_radius(theme.launcher.rounding)
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let response = ui.add(
                    egui::TextEdit::singleline(query)
                        .hint_text(hint)
                        .frame(egui::Frame::NONE)
                        .desired_width(ui.available_width() - 28.0)
                        .font(egui::FontId::proportional(20.0)),
                );
                response.request_focus();
                ui.label(egui::RichText::new("🔍").color(theme.muted).size(16.0));
            });
        });
}

/// One launcher result: icon, highlighted title, subtitle and `Alt+N` hint.
fn result_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    item: &Item,
    icon: Option<&egui::TextureHandle>,
    index: usize,
    selected: bool,
) -> bool {
    let fill = if selected { theme.accent } else { egui::Color32::TRANSPARENT };
    let title_color = if selected { egui::Color32::WHITE } else { theme.launcher.foreground };
    let sub_color = if selected { egui::Color32::from_white_alpha(190) } else { theme.muted };

    let response = egui::Frame::NONE
        .fill(fill)
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                match icon {
                    Some(texture) => {
                        ui.add(egui::Image::new(texture).fit_to_exact_size(egui::vec2(28.0, 28.0)));
                    }
                    None if item.is_window() => {
                        // Open windows have no file to take an icon from.
                        ui.add_sized(
                            egui::vec2(28.0, 28.0),
                            egui::Label::new(
                                egui::RichText::new("❐").color(sub_color).size(16.0),
                            ),
                        );
                    }
                    None => {
                        ui.allocate_space(egui::vec2(28.0, 28.0));
                    }
                }
                ui.add_space(6.0);

                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(highlighted(
                        &item.title,
                        &item.matches,
                        title_color,
                        theme.accent,
                        selected,
                    ));
                    if !item.subtitle.is_empty() {
                        ui.label(
                            egui::RichText::new(truncate(&item.subtitle, 74))
                                .color(sub_color)
                                .size(11.0),
                        );
                    }
                });

                if index < 9 {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!("Alt+{}", index + 1))
                                .color(sub_color)
                                .size(11.0),
                        );
                    });
                }
            });
        })
        .response;

    response.interact(egui::Sense::click()).clicked()
}

/// Title with the matched characters emphasised, the way Flow Launcher does it.
fn highlighted(
    title: &str,
    matches: &[usize],
    base: egui::Color32,
    accent: egui::Color32,
    selected: bool,
) -> egui::WidgetText {
    let mut job = egui::text::LayoutJob::default();
    let hit_color = if selected { egui::Color32::WHITE } else { accent };

    for (index, character) in title.chars().enumerate() {
        let hit = matches.contains(&index);
        job.append(
            &character.to_string(),
            0.0,
            egui::TextFormat {
                color: if hit { hit_color } else { base },
                font_id: egui::FontId::proportional(14.0),
                ..Default::default()
            },
        );
    }
    job.into()
}

// --- shared ----------------------------------------------------------------

/// Centred, borderless, always-on-top popup used by the launcher and clipboard.
fn popup_viewport(title: &str, size: egui::Vec2) -> egui::ViewportBuilder {
    let area = win32::primary_monitor().work_area;
    let position = [
        area.x as f32 + (area.width as f32 - size.x) / 2.0,
        area.y as f32 + area.height as f32 * 0.18,
    ];

    egui::ViewportBuilder::default()
        .with_title(title)
        .with_position(position)
        .with_inner_size(size)
        .with_decorations(false)
        .with_resizable(false)
        .with_transparent(true)
        .with_taskbar(false)
        .with_window_level(egui::WindowLevel::AlwaysOnTop)
}

fn surface_frame(style: super::style::Surface, rounding: f32) -> egui::Frame {
    egui::Frame::NONE
        .fill(style.background)
        .corner_radius(rounding)
        .inner_margin(egui::Margin::same(style.padding as i8))
}

/// Paint a surface across the whole viewport, then lay content out inside it.
///
/// Sizing a `Frame` to the viewport does not work when the content is shorter
/// than the window: the frame shrinks to its content and the remainder is left
/// unpainted, which shows up as a bright rectangle. Painting the background
/// directly avoids depending on layout at all.
fn fill_surface(
    ui: &mut egui::Ui,
    style: super::style::Surface,
    contents: impl FnOnce(&mut egui::Ui),
) {
    let rect = ui.ctx().viewport_rect();
    ui.painter().rect_filled(rect, style.rounding, style.background);

    let padding = style.padding;
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect.shrink(padding))
            .layout(egui::Layout::top_down(egui::Align::Min)),
        contents,
    );
}

fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    text.chars().take(width).collect::<String>() + "…"
}

/// Human-friendly age without pulling in a date library.
fn relative_age(captured_at: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    let seconds = now.saturating_sub(captured_at);

    match seconds {
        0..=59 => format!("{seconds}s ago"),
        60..=3599 => format!("{}m ago", seconds / 60),
        3600..=86_399 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86_400),
    }
}

/// Where the pointer is inside a widget, expressed in that design's own
/// coordinates. `None` when it is somewhere else entirely.
fn design_pointer(
    ctx: &egui::Context,
    index: usize,
    widget_width: f32,
    widget_height: f32,
    design_width: f32,
    design_height: f32,
) -> astra_core::interaction::Pointer {
    let viewport = egui::ViewportId::from_hash_of(("astra-widget", index));

    let (position, clicked) = ctx.input_for(viewport, |input| {
        (input.pointer.hover_pos(), input.pointer.any_click())
    });

    let scale = (widget_width / design_width).min(widget_height / design_height).max(0.001);
    let canvas = egui::vec2(design_width * scale, design_height * scale);
    let origin = egui::pos2((widget_width - canvas.x) / 2.0, (widget_height - canvas.y) / 2.0);

    astra_core::interaction::Pointer {
        position: position.map(|pos| ((pos.x - origin.x) / scale, (pos.y - origin.y) / scale)),
        clicked,
    }
}
