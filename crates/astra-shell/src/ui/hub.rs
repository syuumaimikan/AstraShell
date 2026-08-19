//! DesktopForge Hub: a window of its own for building widgets.
//!
//! The Hub is where a design is actually assembled — shapes on a canvas, a
//! keyframe timeline, and a node view for wiring properties to live values.
//! Settings keeps the small stuff; anything that wants room lives here.
//!
//! Like every other surface, the Hub's viewport is created once and then only
//! shown or hidden: dropping an immediate viewport and bringing it back panics
//! inside egui.

use astra_core::design::{Part, Shape, Source, Target};
use eframe::egui;

use crate::app::Shell;
use crate::i18n::t;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HubTab {
    #[default]
    Widget,
    Layout,
    Areas,
    Timeline,
    Nodes,
    Wiring,
}

impl HubTab {
    const ALL: [HubTab; 6] = [
        HubTab::Widget,
        HubTab::Layout,
        HubTab::Areas,
        HubTab::Timeline,
        HubTab::Nodes,
        HubTab::Wiring,
    ];

    fn key(self) -> &'static str {
        match self {
            HubTab::Widget => "hub.widget",
            HubTab::Layout => "hub.layout",
            HubTab::Areas => "hub.areas",
            HubTab::Timeline => "hub.timeline",
            HubTab::Nodes => "hub.nodes",
            HubTab::Wiring => "hub.wiring",
        }
    }
}

impl Shell {
    pub(crate) fn show_hub(&mut self, ctx: &egui::Context) {
        let open = self.hub_open;
        let builder = egui::ViewportBuilder::default()
            .with_title("DesktopForge Hub")
            .with_inner_size([980.0, 720.0])
            .with_min_inner_size([720.0, 520.0]);

        let theme = self.theme.clone();
        let locale = self.locale;
        let mut close = false;

        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("astra-hub"),
            builder,
            |ui, _class| {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Visible(open));
                if !open {
                    return;
                }
                if ui.ctx().input(|i| i.viewport().close_requested()) {
                    close = true;
                }

                crate::ui::style::Theme::use_reading_size(ui);

                egui::Frame::NONE
                    .fill(theme.shell.background)
                    .inner_margin(egui::Margin::same(16))
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());

                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("DesktopForge Hub").size(19.0).strong(),
                            );
                            ui.label(
                                egui::RichText::new(t(locale, "hub.subtitle"))
                                    .color(theme.muted)
                                    .size(12.0),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button(t(locale, "hub.close")).clicked() {
                                        close = true;
                                    }
                                },
                            );
                        });

                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            for tab in HubTab::ALL {
                                if ui
                                    .selectable_label(self.hub_tab == tab, t(locale, tab.key()))
                                    .clicked()
                                {
                                    self.hub_tab = tab;
                                }
                            }
                            ui.separator();
                            for name in self.widgets.design_names() {
                                let selected = self.design_name.as_ref() == Some(&name);
                                if ui.selectable_label(selected, &name).clicked() {
                                    self.design_name = Some(name.clone());
                                    self.design_part = 0;
                                }
                            }
                        });

                        ui.separator();
                        ui.add_space(8.0);

                        match self.hub_tab {
                            HubTab::Widget => self.hub_widget(ui),
                            HubTab::Layout => self.hub_layout(ui),
                            HubTab::Areas => self.hub_areas(ui),
                            HubTab::Timeline => self.hub_timeline(ui),
                            HubTab::Nodes => self.hub_nodes(ui),
                            HubTab::Wiring => self.hub_wiring(ui),
                        }
                    });
            },
        );

        if close {
            self.hub_open = false;
        }
    }

    /// The design currently being edited, defaulting to the first one.
    fn current_design(&mut self) -> Option<String> {
        if self.design_name.is_none() {
            self.design_name = self.widgets.design_names().first().cloned();
        }
        self.design_name.clone()
    }

    // --- widget tab -------------------------------------------------------

    fn hub_widget(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let theme = self.theme.clone();
        let Some(name) = self.current_design() else {
            ui.label(t(locale, "designs.none"));
            return;
        };

        let mut dirty = false;
        let mut add_part = false;
        let mut remove_part = None;

        ui.columns(2, |columns| {
            // Preview, drawn with the renderer the desktop itself uses.
            let inputs = self.widgets.inputs(usize::MAX);
            let elapsed = (self.elapsed() * 1000.0) as u32;
            let frame = self
                .widgets
                .design(&name)
                .map(|design| crate::ui::design::resolve(design, elapsed, &inputs));

            if let Some(frame) = frame {
                let ui = &mut columns[0];
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 320.0),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(rect, 10.0, theme.chip);
                crate::ui::design::paint(ui, rect.shrink(14.0), &frame);
            }

            let ui = &mut columns[1];
            let selected = self.design_part;
            let Some(design) = self.widgets.design_mut(&name) else { return };

            ui.label(egui::RichText::new(t(locale, "designs.parts")).strong());
            egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                for (index, part) in design.parts.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let label = format!("[{}] {}", part.shape.label().to_lowercase(), part.name);
                        if ui.selectable_label(index == selected, label).clicked() {
                            add_part = false;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✖").clicked() {
                                remove_part = Some(index);
                            }
                        });
                    });
                }
            });
            if ui.button(t(locale, "designs.add_part")).clicked() {
                add_part = true;
            }

            ui.add_space(8.0);
            ui.label(egui::RichText::new(t(locale, "designs.properties")).strong());

            if let Some(part) = design.parts.get_mut(selected) {
                dirty |= part_properties(ui, part, locale);
            }
        });

        if let Some(design) = self.widgets.design_mut(&name) {
            if add_part {
                design.parts.push(Part::default());
                self.design_part = design.parts.len() - 1;
                dirty = true;
            }
            if let Some(index) = remove_part {
                design.parts.remove(index);
                self.design_part = self.design_part.min(design.parts.len().saturating_sub(1));
                dirty = true;
            }
        }
        if dirty {
            self.widgets.save_design(&name);
        }
    }

    // --- timeline tab -----------------------------------------------------

    fn hub_timeline(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let theme = self.theme.clone();
        let Some(name) = self.current_design() else {
            ui.label(t(locale, "designs.none"));
            return;
        };

        let mut dirty = false;
        let playhead = self.hub_playhead;
        let selected = self.design_part;
        let Some(design) = self.widgets.design_mut(&name) else { return };

        ui.horizontal(|ui| {
            ui.label(t(locale, "designs.duration"));
            dirty |= ui
                .add(egui::Slider::new(&mut design.duration_ms, 0..=60_000).suffix(" ms"))
                .changed();
        });

        let duration = design.duration_ms.max(1);
        let mut new_playhead = playhead.min(duration);

        ui.add(egui::Slider::new(&mut new_playhead, 0..=duration).text(t(locale, "hub.playhead")));

        ui.add_space(6.0);
        ui.label(egui::RichText::new(t(locale, "hub.tracks")).strong());

        // One row per part, with its keyframes as marks along the row.
        let mut add_key = None;
        let mut remove_key = None;

        egui::ScrollArea::vertical().show(ui, |ui| {
            for (index, part) in design.parts.iter().enumerate() {
                ui.horizontal(|ui| {
                    let label = egui::RichText::new(&part.name)
                        .color(if index == selected { theme.accent } else { theme.muted })
                        .size(12.0);
                    ui.add_sized(egui::vec2(110.0, 18.0), egui::Label::new(label));

                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width() - 70.0, 22.0),
                        egui::Sense::click(),
                    );
                    ui.painter().rect_filled(rect, 5.0, theme.chip);

                    // Playhead.
                    let x = rect.left() + rect.width() * new_playhead as f32 / duration as f32;
                    ui.painter().line_segment(
                        [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                        egui::Stroke::new(1.5, theme.accent),
                    );

                    for (key_index, key) in part.keyframes.iter().enumerate() {
                        let kx = rect.left()
                            + rect.width() * (key.at_ms.min(duration) as f32 / duration as f32);
                        let centre = egui::pos2(kx, rect.center().y);
                        ui.painter().circle_filled(centre, 4.0, theme.accent);

                        // Clicking a mark removes it; there is nowhere else to
                        // put a delete control on a row this small.
                        if response.clicked()
                            && response
                                .interact_pointer_pos()
                                .is_some_and(|pos| (pos.x - kx).abs() < 6.0)
                        {
                            remove_key = Some((index, key_index));
                        }
                    }

                    if ui.small_button("+KF").clicked() {
                        add_key = Some(index);
                    }
                });
            }
        });

        if let Some(index) = add_key {
            if let Some(part) = design.parts.get_mut(index) {
                // A new key records where the part is right now, which is what
                // makes keying feel like "hold this pose".
                part.keyframes.push(astra_core::design::Keyframe {
                    at_ms: new_playhead,
                    x: Some(part.x),
                    y: Some(part.y),
                    width: Some(part.width),
                    height: Some(part.height),
                    rotation: Some(part.rotation),
                    opacity: Some(part.opacity),
                });
                dirty = true;
            }
        }
        if let Some((part_index, key_index)) = remove_key {
            if let Some(part) = design.parts.get_mut(part_index) {
                part.keyframes.remove(key_index);
                dirty = true;
            }
        }

        self.hub_playhead = new_playhead;
        if dirty {
            self.widgets.save_design(&name);
        }
    }

    // --- wiring tab -------------------------------------------------------

    fn hub_wiring(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let theme = self.theme.clone();
        let Some(name) = self.current_design() else {
            ui.label(t(locale, "designs.none"));
            return;
        };

        ui.label(t(locale, "designs.wiring_hint"));
        ui.add_space(8.0);

        let mut dirty = false;
        let pending = self.hub_wire_source;
        let mut pick_source = None;
        let mut connect_to = None;

        let Some(design) = self.widgets.design_mut(&name) else { return };

        let (canvas, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), ui.available_height().max(260.0)),
            egui::Sense::hover(),
        );
        ui.painter().rect_filled(canvas, 10.0, theme.chip.gamma_multiply(0.6));

        let sources = [
            Source::Hours,
            Source::Minutes,
            Source::Seconds,
            Source::Cpu,
            Source::Memory,
            Source::Battery,
            Source::Toggle,
        ];

        let node = egui::vec2(132.0, 26.0);
        let left = canvas.left() + 18.0;
        let right = canvas.right() - node.x - 18.0;

        // Source nodes down the left, part nodes down the right, with a wire
        // drawn for every binding that exists.
        let mut source_anchor = std::collections::HashMap::new();
        for (index, source) in sources.iter().enumerate() {
            let pos = egui::pos2(left, canvas.top() + 20.0 + index as f32 * 34.0);
            let rect = egui::Rect::from_min_size(pos, node);
            let selected = pending == Some(*source);

            ui.painter().rect_filled(
                rect,
                7.0,
                if selected { theme.accent.gamma_multiply(0.5) } else { theme.chip },
            );
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                source.label(),
                egui::FontId::proportional(12.0),
                theme.shell.foreground,
            );

            if ui.interact(rect, ui.id().with(("src", index)), egui::Sense::click()).clicked() {
                pick_source = Some(*source);
            }
            source_anchor.insert(*source, egui::pos2(rect.right(), rect.center().y));
        }

        for (index, part) in design.parts.iter().enumerate() {
            let pos = egui::pos2(right, canvas.top() + 20.0 + index as f32 * 34.0);
            let rect = egui::Rect::from_min_size(pos, node);

            ui.painter().rect_filled(rect, 7.0, theme.chip);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                &part.name,
                egui::FontId::proportional(12.0),
                theme.shell.foreground,
            );

            if part.wire.source != Source::None {
                if let Some(from) = source_anchor.get(&part.wire.source) {
                    ui.painter().line_segment(
                        [*from, egui::pos2(rect.left(), rect.center().y)],
                        egui::Stroke::new(1.6, theme.accent.gamma_multiply(0.9)),
                    );
                }
            }

            if ui.interact(rect, ui.id().with(("dst", index)), egui::Sense::click()).clicked() {
                connect_to = Some(index);
            }
        }

        if let Some(source) = pick_source {
            self.hub_wire_source = if pending == Some(source) { None } else { Some(source) };
        }
        if let Some(index) = connect_to {
            if let (Some(source), Some(part)) = (pending, design.parts.get_mut(index)) {
                part.wire.source = source;
                dirty = true;
            } else {
                self.design_part = index;
            }
        }

        // Range and target for whichever part is selected.
        if let Some(part) = design.parts.get_mut(self.design_part) {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(&part.name);
                for target in Target::ALL {
                    if ui.selectable_label(part.wire.target == target, target.label()).clicked() {
                        part.wire.target = target;
                        dirty = true;
                    }
                }
                dirty |= ui.add(egui::DragValue::new(&mut part.wire.from).prefix("from ")).changed();
                dirty |= ui.add(egui::DragValue::new(&mut part.wire.to).prefix("to ")).changed();
                if ui.button(t(locale, "hub.unwire")).clicked() {
                    part.wire.source = Source::None;
                    dirty = true;
                }
            });
        }

        if dirty {
            self.widgets.save_design(&name);
        }
    }

    // --- layout tab -------------------------------------------------------

    /// Where each widget sits on the desktop and how big it is.
    fn hub_layout(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let theme = self.theme.clone();
        let designs = self.widgets.design_names();
        let mut dirty = false;
        let mut remove = None;
        let mut add: Option<String> = None;

        ui.label(egui::RichText::new(t(locale, "hub.placement")).strong());
        ui.label(egui::RichText::new(t(locale, "hub.placement_hint")).color(theme.muted).size(12.0));
        ui.add_space(8.0);

        egui::ScrollArea::vertical().show(ui, |ui| {
            for index in 0..self.widgets.instances().len() {
                let Some(instance) = self.widgets.instance_mut(index) else { continue };

                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("#{}", index + 1));
                        ui.label(egui::RichText::new(instance.kind.clone()).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✖").clicked() {
                                remove = Some(index);
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        dirty |= ui.add(egui::DragValue::new(&mut instance.x).prefix("x ")).changed();
                        dirty |= ui.add(egui::DragValue::new(&mut instance.y).prefix("y ")).changed();
                        dirty |=
                            ui.add(egui::DragValue::new(&mut instance.width).prefix("w ")).changed();
                        dirty |=
                            ui.add(egui::DragValue::new(&mut instance.height).prefix("h ")).changed();
                    });
                    dirty |= ui
                        .add(egui::Slider::new(&mut instance.opacity, 0.2..=1.0).text("Opacity"))
                        .changed();
                });
            }
        });

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(t(locale, "hub.place"));
            for name in &designs {
                if ui.button(name).clicked() {
                    add = Some(name.clone());
                }
            }
        });

        if let Some(name) = add {
            self.widgets.add(&format!("{}{name}", crate::features::widgets::DESIGN_PREFIX));
            dirty = true;
        }
        if let Some(index) = remove {
            self.widgets.remove(index);
            dirty = true;
        }
        if dirty {
            self.save_config();
        }
    }

    // --- areas tab --------------------------------------------------------

    /// Rectangles the pointer can interact with, drawn over a preview.
    fn hub_areas(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let theme = self.theme.clone();
        let Some(name) = self.current_design() else {
            ui.label(t(locale, "designs.none"));
            return;
        };

        ui.label(egui::RichText::new(t(locale, "hub.areas_hint")).color(theme.muted).size(12.0));
        ui.add_space(6.0);

        let inputs = self.widgets.inputs(usize::MAX);
        let elapsed = (self.elapsed() * 1000.0) as u32;
        let frame = self
            .widgets
            .design(&name)
            .map(|design| crate::ui::design::resolve(design, elapsed, &inputs));

        let mut dirty = false;
        let mut remove = None;
        let selected = self.hub_area;

        ui.columns(2, |columns| {
            let ui = &mut columns[0];
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), 300.0),
                egui::Sense::hover(),
            );
            ui.painter().rect_filled(rect, 10.0, theme.chip);

            if let Some(frame) = &frame {
                crate::ui::design::paint(ui, rect.shrink(12.0), frame);

                // Overlay each area in design space so it lines up with the art.
                let inner = rect.shrink(12.0);
                let scale =
                    (inner.width() / frame.width).min(inner.height() / frame.height);
                let canvas = egui::vec2(frame.width * scale, frame.height * scale);
                let origin = inner.center() - canvas / 2.0;

                if let Some(design) = self.widgets.design(&name) {
                    for (index, area) in design.areas.iter().enumerate() {
                        let box_rect = egui::Rect::from_min_size(
                            origin + egui::vec2(area.x * scale, area.y * scale),
                            egui::vec2(area.width * scale, area.height * scale),
                        );
                        let colour = if index == selected { theme.accent } else { theme.muted };
                        ui.painter().rect_stroke(
                            box_rect,
                            4.0,
                            egui::Stroke::new(1.5, colour),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().text(
                            box_rect.left_top() + egui::vec2(4.0, 2.0),
                            egui::Align2::LEFT_TOP,
                            &area.name,
                            egui::FontId::proportional(10.0),
                            colour,
                        );
                    }
                }
            }

            let ui = &mut columns[1];
            let Some(design) = self.widgets.design_mut(&name) else { return };

            for (index, area) in design.areas.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.selectable_label(index == selected, &area.name).clicked() {
                        remove = None;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("✖").clicked() {
                            remove = Some(index);
                        }
                    });
                });
            }
            if ui.button(t(locale, "hub.add_area")).clicked() {
                design.areas.push(astra_core::interaction::MouseArea::default());
                dirty = true;
            }

            if let Some(area) = design.areas.get_mut(selected) {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(t(locale, "designs.name"));
                    dirty |= ui.text_edit_singleline(&mut area.name).lost_focus();
                });
                for (label, value, range) in [
                    ("X", &mut area.x, 0.0..=512.0),
                    ("Y", &mut area.y, 0.0..=512.0),
                    ("Width", &mut area.width, 1.0..=512.0),
                    ("Height", &mut area.height, 1.0..=512.0),
                    ("Near", &mut area.near, 0.0..=200.0),
                ] {
                    dirty |= ui.add(egui::Slider::new(value, range).text(label)).changed();
                }
            }
        });

        if let Some(index) = remove {
            if let Some(design) = self.widgets.design_mut(&name) {
                design.areas.remove(index);
                self.hub_area = self.hub_area.min(design.areas.len().saturating_sub(1));
                dirty = true;
            }
        }
        if dirty {
            self.widgets.save_design(&name);
        }
    }

    // --- node graph tab ---------------------------------------------------

    /// Event nodes: a trigger on the left, an action on the right, joined by a
    /// wire. Nodes can be dragged around the canvas.
    fn hub_nodes(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let theme = self.theme.clone();
        let Some(name) = self.current_design() else {
            ui.label(t(locale, "designs.none"));
            return;
        };

        let mut dirty = false;
        let mut add = false;
        let mut remove = None;
        let selected = self.hub_node;

        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(t(locale, "hub.nodes_hint")).color(theme.muted).size(12.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(t(locale, "hub.add_node")).clicked() {
                    add = true;
                }
            });
        });

        let area_names: Vec<String> = self
            .widgets
            .design(&name)
            .map(|design| design.areas.iter().map(|area| area.name.clone()).collect())
            .unwrap_or_default();

        let Some(design) = self.widgets.design_mut(&name) else { return };

        let (canvas, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), (ui.available_height() - 120.0).max(200.0)),
            egui::Sense::hover(),
        );
        ui.painter().rect_filled(canvas, 10.0, theme.chip.gamma_multiply(0.6));

        let size = egui::vec2(150.0, 30.0);
        let gap = 190.0;

        for (index, node) in design.nodes.iter_mut().enumerate() {
            let origin = canvas.min + egui::vec2(node.pos[0], node.pos[1]);
            let trigger_rect = egui::Rect::from_min_size(origin, size);
            let action_rect = egui::Rect::from_min_size(origin + egui::vec2(gap, 0.0), size);

            let highlight = index == selected;
            let trigger_fill =
                if highlight { theme.accent.gamma_multiply(0.45) } else { theme.chip };

            ui.painter().line_segment(
                [
                    egui::pos2(trigger_rect.right(), trigger_rect.center().y),
                    egui::pos2(action_rect.left(), action_rect.center().y),
                ],
                egui::Stroke::new(1.6, theme.accent.gamma_multiply(0.8)),
            );

            for (rect, fill, text) in [
                (trigger_rect, trigger_fill, node.trigger.label().to_owned()),
                (action_rect, theme.chip, node.action.label().to_owned()),
            ] {
                ui.painter().rect_filled(rect, 7.0, fill);
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    text,
                    egui::FontId::proportional(12.0),
                    theme.shell.foreground,
                );
            }

            // Dragging the trigger box moves the whole node.
            let response = ui.interact(
                trigger_rect,
                ui.id().with(("node", index)),
                egui::Sense::click_and_drag(),
            );
            if response.clicked() {
                self.hub_node = index;
            }
            if response.dragged() {
                let delta = response.drag_delta();
                node.pos[0] = (node.pos[0] + delta.x).max(0.0);
                node.pos[1] = (node.pos[1] + delta.y).max(0.0);
                dirty = true;
            }
        }

        // Editor for the selected node.
        if let Some(node) = design.nodes.get_mut(selected) {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(t(locale, "hub.trigger"));
                for trigger in astra_core::interaction::Trigger::ALL {
                    if ui.selectable_label(node.trigger == trigger, trigger.label()).clicked() {
                        node.trigger = trigger;
                        dirty = true;
                    }
                }
            });

            if node.trigger.uses_area() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(t(locale, "hub.area"));
                    for (index, area) in area_names.iter().enumerate() {
                        if ui.selectable_label(node.area == index, area).clicked() {
                            node.area = index;
                            dirty = true;
                        }
                    }
                });
            }
            if node.trigger == astra_core::interaction::Trigger::Every {
                dirty |= ui
                    .add(egui::Slider::new(&mut node.every_ms, 50..=10_000).suffix(" ms"))
                    .changed();
            }

            ui.horizontal_wrapped(|ui| {
                ui.label(t(locale, "hub.action"));
                for action in astra_core::interaction::Action::ALL {
                    if ui.selectable_label(node.action == action, action.label()).clicked() {
                        node.action = action;
                        dirty = true;
                    }
                }
            });

            if ui.button(t(locale, "hub.remove_node")).clicked() {
                remove = Some(selected);
            }
        }

        ui.add_space(6.0);
        ui.collapsing(t(locale, "hub.particles"), |ui| {
            let particles = design.particles.get_or_insert_with(Default::default);
            for (label, value, range) in [
                ("X", &mut particles.x, 0.0..=512.0),
                ("Y", &mut particles.y, 0.0..=512.0),
                ("Speed", &mut particles.speed, 10.0..=400.0),
                ("Size", &mut particles.size, 1.0..=12.0),
                ("Gravity", &mut particles.gravity, -300.0..=400.0),
            ] {
                dirty |= ui.add(egui::Slider::new(value, range).text(label)).changed();
            }
            dirty |= ui.add(egui::Slider::new(&mut particles.count, 1..=200).text("Count")).changed();
            dirty |= ui
                .add(egui::Slider::new(&mut particles.life_ms, 100..=5_000).text("Life (ms)"))
                .changed();
            ui.horizontal(|ui| {
                ui.label(t(locale, "designs.color"));
                dirty |= ui.text_edit_singleline(&mut particles.color).lost_focus();
            });
        });

        if add {
            design.nodes.push(astra_core::interaction::Node::default());
            self.hub_node = design.nodes.len() - 1;
            dirty = true;
        }
        if let Some(index) = remove {
            design.nodes.remove(index);
            self.hub_node = self.hub_node.min(design.nodes.len().saturating_sub(1));
            dirty = true;
        }
        if dirty {
            self.widgets.save_design(&name);
        }
    }
}

/// The property panel, shared by the Hub and the Settings page.
pub(crate) fn part_properties(ui: &mut egui::Ui, part: &mut Part, locale: crate::i18n::Locale) -> bool {
    let mut dirty = false;

    ui.horizontal(|ui| {
        ui.label(t(locale, "designs.name"));
        dirty |= ui.text_edit_singleline(&mut part.name).lost_focus();
    });
    ui.horizontal_wrapped(|ui| {
        for shape in Shape::ALL {
            if ui.selectable_label(part.shape == shape, shape.label()).clicked() {
                part.shape = shape;
                dirty = true;
            }
        }
    });

    for (label, value, range) in [
        ("X", &mut part.x, 0.0..=512.0),
        ("Y", &mut part.y, 0.0..=512.0),
        ("Width", &mut part.width, 0.0..=512.0),
        ("Height", &mut part.height, 0.0..=512.0),
        ("Rotation", &mut part.rotation, -360.0..=360.0),
        ("Corner", &mut part.corner, 0.0..=64.0),
        ("Opacity", &mut part.opacity, 0.0..=1.0),
    ] {
        dirty |= ui.add(egui::Slider::new(value, range).text(label)).changed();
    }

    ui.horizontal(|ui| {
        ui.label(t(locale, "designs.color"));
        dirty |= ui.text_edit_singleline(&mut part.color).lost_focus();
    });

    if part.shape == Shape::Text {
        ui.horizontal(|ui| {
            ui.label(t(locale, "designs.text"));
            dirty |= ui.text_edit_singleline(&mut part.text).lost_focus();
        });
        dirty |= ui.add(egui::Slider::new(&mut part.font_size, 6.0..=72.0).text("Font")).changed();
    }

    dirty
}
