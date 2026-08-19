//! Bridges the CSS-like stylesheet onto egui.
//!
//! Everything the theme can change is read here, so hot reload is just
//! "re-parse the file and rebuild this struct".

use astra_core::theme::{Rgba, StyleSheet};
use eframe::egui::{self, Color32, CornerRadius};

/// Resolved values for one surface (`.status-bar`, `.launcher`, `.widget`, …).
#[derive(Debug, Clone, Copy)]
pub struct Surface {
    pub background: Color32,
    pub foreground: Color32,
    pub rounding: f32,
    pub padding: f32,
    pub opacity: f32,
    pub blur: bool,
}

#[derive(Debug, Clone)]
pub struct Theme {
    pub sheet: StyleSheet,
    pub shell: Surface,
    pub bar: Surface,
    pub launcher: Surface,
    pub widget: Surface,
    pub popup: Surface,
    /// Background of bar chips and the launcher search field.
    pub chip: Color32,
    pub chip_rounding: f32,
    /// Hairline around each pill.
    pub chip_outline: Color32,
    pub accent: Color32,
    pub muted: Color32,
    pub font_size: f32,
    /// `.status-bar { height }`; `None` falls back to the config value.
    pub bar_height: Option<f32>,
    pub launcher_size: egui::Vec2,
}

impl Default for Theme {
    fn default() -> Self {
        Self::from_sheet(StyleSheet::parse(astra_core::theme::DEFAULT_CSS))
    }
}

impl Theme {
    pub fn from_sheet(sheet: StyleSheet) -> Self {
        let shell = surface(&sheet, ".shell", Surface {
            background: Color32::from_rgb(0x1e, 0x1e, 0x2e),
            foreground: Color32::from_rgb(0xcd, 0xd6, 0xf4),
            rounding: 8.0,
            padding: 8.0,
            opacity: 1.0,
            blur: false,
        });

        Self {
            accent: sheet.color(".shell", "accent").map_or(Color32::from_rgb(0x89, 0xb4, 0xfa), color),
            muted: sheet.color(".shell", "muted").map_or(Color32::from_rgb(0x6c, 0x70, 0x86), color),
            font_size: sheet.number(".shell", "font-size").unwrap_or(14.0),
            bar_height: sheet.number(".status-bar", "height"),
            launcher_size: egui::vec2(
                sheet.number(".launcher", "width").unwrap_or(640.0),
                sheet.number(".launcher", "height").unwrap_or(420.0),
            ),
            chip: sheet
                .color(".chip", "background")
                .map_or(Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 20), color),
            chip_rounding: sheet.number(".chip", "rounding").unwrap_or(14.0),
            chip_outline: sheet.color(".chip", "border").map_or(
                Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 16),
                color,
            ),
            popup: surface(&sheet, ".panel", shell),
            bar: surface(&sheet, ".status-bar", shell),
            launcher: surface(&sheet, ".launcher", shell),
            widget: surface(&sheet, ".widget", shell),
            shell,
            sheet,
        }
    }

    /// Window-manager metrics live in the stylesheet too, so gaps and corner
    /// radius can be tuned without touching the config file.
    pub fn window_gap(&self) -> Option<i32> {
        self.sheet.number(".window", "gap").map(|v| v as i32)
    }

    pub fn window_outer_gap(&self) -> Option<i32> {
        self.sheet.number(".window", "outer-gap").map(|v| v as i32)
    }

    /// Bump the text scale for a window meant to be read at a desk, rather
    /// than the bar's compact readouts.
    pub fn use_reading_size(ui: &mut egui::Ui) {
        for (_, font) in ui.style_mut().text_styles.iter_mut() {
            font.size *= 1.25;
        }
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.spacing_mut().button_padding = egui::vec2(8.0, 4.0);
        ui.spacing_mut().interact_size.y = 24.0;
    }

    /// Apply global look-and-feel to an egui context.
    pub fn apply(&self, ctx: &egui::Context) {
        // egui keeps a light and a dark style; the stylesheet is authoritative
        // for both, so write the same resolved values into each.
        let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();

        for (_, font) in style.text_styles.iter_mut() {
            font.size = self.font_size * (font.size / 14.0).max(0.6);
        }

        let visuals = &mut style.visuals;
        visuals.dark_mode = is_dark(self.shell.background);
        visuals.panel_fill = self.shell.background;
        visuals.window_fill = self.shell.background;
        visuals.extreme_bg_color = darken(self.shell.background, 0.6);
        visuals.override_text_color = Some(self.shell.foreground);
        visuals.selection.bg_fill = self.accent.gamma_multiply(0.45);
        visuals.hyperlink_color = self.accent;

        let rounding = CornerRadius::same(self.shell.rounding as u8);
        visuals.window_corner_radius = rounding;
        visuals.widgets.noninteractive.corner_radius = rounding;
        visuals.widgets.inactive.corner_radius = rounding;
        visuals.widgets.hovered.corner_radius = rounding;
        visuals.widgets.active.corner_radius = rounding;

        let style = std::sync::Arc::new(style);
        ctx.set_style_of(egui::Theme::Dark, style.clone());
        ctx.set_style_of(egui::Theme::Light, style);
    }
}

fn surface(sheet: &StyleSheet, selector: &str, fallback: Surface) -> Surface {
    Surface {
        background: sheet.color(selector, "background").map_or(fallback.background, color),
        foreground: sheet.color(selector, "foreground").map_or(fallback.foreground, color),
        rounding: sheet
            .number(selector, "rounding")
            .or_else(|| sheet.number(selector, "border-radius"))
            .unwrap_or(fallback.rounding),
        padding: sheet.number(selector, "padding").unwrap_or(fallback.padding),
        opacity: sheet.number(selector, "opacity").unwrap_or(fallback.opacity),
        blur: sheet.boolean(selector, "backdrop-blur").unwrap_or(fallback.blur),
    }
}

fn color(rgba: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3])
}

fn is_dark(background: Color32) -> bool {
    let [r, g, b, _] = background.to_array();
    (r as u32 + g as u32 + b as u32) / 3 < 128
}

fn darken(color: Color32, factor: f32) -> Color32 {
    let [r, g, b, a] = color.to_array();
    let scale = |c: u8| (c as f32 * factor) as u8;
    Color32::from_rgba_unmultiplied(scale(r), scale(g), scale(b), a)
}
