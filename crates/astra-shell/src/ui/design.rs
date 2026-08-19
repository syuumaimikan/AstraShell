//! Paints a `WidgetDesign` with egui.
//!
//! Everything is drawn straight into the painter — no textures, no scene graph,
//! one allocation per frame for the resolved parts. The design's canvas is
//! scaled to fit whatever rectangle it is given, so one design works at any
//! widget size.

use astra_core::design::{Inputs, ResolvedPart, Shape, WidgetDesign};
use eframe::egui;

/// A design resolved for one frame, detached from the design itself so the
/// caller can drop its borrow before painting.
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: f32,
    pub height: f32,
    pub background: [u8; 4],
    pub parts: Vec<ResolvedPart>,
}

/// Resolve `design` at a point in time.
pub fn resolve(design: &WidgetDesign, elapsed_ms: u32, inputs: &Inputs) -> Frame {
    Frame {
        width: design.width,
        height: design.height,
        background: astra_core::design::parse_color(&design.background).unwrap_or([0, 0, 0, 0]),
        parts: design.resolve(elapsed_ms, inputs),
    }
}

/// Draw a resolved frame inside `rect`, letterboxed to keep its aspect ratio.
pub fn paint(ui: &egui::Ui, rect: egui::Rect, frame: &Frame) {
    if frame.width <= 0.0 || frame.height <= 0.0 {
        return;
    }

    let scale = (rect.width() / frame.width).min(rect.height() / frame.height);
    let canvas = egui::vec2(frame.width * scale, frame.height * scale);
    let origin = rect.center() - canvas / 2.0;

    let painter = ui.painter().with_clip_rect(rect);

    let background = color(frame.background, 1.0);
    if background.a() > 0 {
        painter.rect_filled(egui::Rect::from_min_size(origin, canvas), 0.0, background);
    }

    for part in &frame.parts {
        paint_part(&painter, origin, scale, part);
    }
}

/// Draw live particles in the same design space as the parts.
pub fn paint_particles(
    ui: &egui::Ui,
    rect: egui::Rect,
    frame: &Frame,
    config: &astra_core::interaction::Particles,
    live: &[astra_core::interaction::Particle],
) {
    if frame.width <= 0.0 || frame.height <= 0.0 {
        return;
    }

    let scale = (rect.width() / frame.width).min(rect.height() / frame.height);
    let canvas = egui::vec2(frame.width * scale, frame.height * scale);
    let origin = rect.center() - canvas / 2.0;

    let base = astra_core::design::parse_color(&config.color).unwrap_or([137, 180, 250, 255]);
    let painter = ui.painter().with_clip_rect(rect);

    for particle in live {
        // Particles fade out over their life rather than vanishing.
        let fade = (particle.life / particle.max_life.max(0.001)).clamp(0.0, 1.0);
        let centre = origin + egui::vec2(particle.x * scale, particle.y * scale);
        painter.circle_filled(centre, config.size * scale, color(base, fade));
    }
}

fn paint_part(painter: &egui::Painter, origin: egui::Pos2, scale: f32, part: &ResolvedPart) {
    if part.opacity <= 0.001 || part.width <= 0.0 || part.height <= 0.0 {
        return;
    }

    let fill = color(part.color, part.opacity);
    let min = origin + egui::vec2(part.x * scale, part.y * scale);
    let size = egui::vec2(part.width * scale, part.height * scale);
    let bounds = egui::Rect::from_min_size(min, size);

    match part.shape {
        Shape::Rect => {
            if part.rotation.abs() < 0.01 {
                painter.rect_filled(bounds, part.corner * scale, fill);
            } else {
                // Rotation has no painter primitive, so the rectangle is drawn
                // as a polygon of four rotated corners.
                let pivot = part
                    .pivot
                    .map(|[x, y]| origin + egui::vec2(x * scale, y * scale))
                    .unwrap_or_else(|| bounds.center());
                painter.add(egui::Shape::convex_polygon(
                    rotated_corners(bounds, part.rotation, pivot),
                    fill,
                    egui::Stroke::NONE,
                ));
            }
        }
        Shape::Ellipse => {
            painter.add(egui::Shape::ellipse_filled(bounds.center(), size / 2.0, fill));
        }
        Shape::Arc => {
            // A ring, stroked at `corner` thickness.
            let width = (part.corner.max(1.0)) * scale;
            painter.add(egui::Shape::ellipse_stroke(
                bounds.center(),
                size / 2.0,
                egui::Stroke::new(width, fill),
            ));
        }
        Shape::Text => {
            painter.text(
                bounds.center(),
                egui::Align2::CENTER_CENTER,
                &part.text,
                egui::FontId::proportional(part.font_size * scale),
                fill,
            );
        }
    }
}

/// Corners of `rect` rotated `degrees` clockwise about `pivot`.
fn rotated_corners(rect: egui::Rect, degrees: f32, pivot: egui::Pos2) -> Vec<egui::Pos2> {
    let angle = degrees.to_radians();
    let (sin, cos) = angle.sin_cos();

    [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()]
        .into_iter()
        .map(|corner| {
            let offset = corner - pivot;
            pivot + egui::vec2(offset.x * cos - offset.y * sin, offset.x * sin + offset.y * cos)
        })
        .collect()
}

fn color(rgba: [u8; 4], opacity: f32) -> egui::Color32 {
    let alpha = (rgba[3] as f32 * opacity.clamp(0.0, 1.0)) as u8;
    egui::Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], alpha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotating_by_ninety_degrees_swaps_the_extents() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(20.0, 4.0));
        let corners = rotated_corners(rect, 90.0, rect.center());

        let width = corners.iter().map(|p| p.x).fold(f32::MIN, f32::max)
            - corners.iter().map(|p| p.x).fold(f32::MAX, f32::min);
        let height = corners.iter().map(|p| p.y).fold(f32::MIN, f32::max)
            - corners.iter().map(|p| p.y).fold(f32::MAX, f32::min);

        assert!((width - 4.0).abs() < 0.01, "width {width}");
        assert!((height - 20.0).abs() < 0.01, "height {height}");
    }

    #[test]
    fn opacity_scales_the_alpha_channel() {
        assert_eq!(color([10, 20, 30, 200], 0.5).a(), 100);
        assert_eq!(color([10, 20, 30, 200], 0.0).a(), 0);
    }
}
