//! Widget designs: shapes, keyframes and internal-value wiring.
//!
//! A design is data, not code. It describes a canvas, a list of parts, and how
//! those parts move — either from a keyframe timeline or by binding a property
//! to a live value such as the seconds hand of a clock or CPU load. The shell
//! resolves a design to concrete numbers each frame and paints it directly, so
//! there is no scene graph, no scripting engine and no per-frame allocation
//! beyond the resolved part list.

use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Shapes a part can take. Deliberately few: everything in the reference
/// designs is built from rectangles, ellipses, arcs and text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    #[default]
    Rect,
    Ellipse,
    /// A stroked arc, for dials and rings.
    Arc,
    Text,
}

impl Shape {
    pub const ALL: [Shape; 4] = [Shape::Rect, Shape::Ellipse, Shape::Arc, Shape::Text];

    pub fn label(self) -> &'static str {
        match self {
            Shape::Rect => "Rect",
            Shape::Ellipse => "Ellipse",
            Shape::Arc => "Arc",
            Shape::Text => "Text",
        }
    }
}

/// A live value a part can be wired to. Every source resolves to `0.0..=1.0`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    #[default]
    None,
    /// Position within the hour, for a minute hand.
    Minutes,
    /// Position within the minute, for a second hand.
    Seconds,
    /// Position within the 12-hour dial, including the minutes elapsed.
    Hours,
    Cpu,
    Memory,
    Battery,
    /// The widget's own on/off state, for toggles.
    Toggle,
}

impl Source {
    pub const ALL: [Source; 8] = [
        Source::None,
        Source::Hours,
        Source::Minutes,
        Source::Seconds,
        Source::Cpu,
        Source::Memory,
        Source::Battery,
        Source::Toggle,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Source::None => "None",
            Source::Hours => "Hours",
            Source::Minutes => "Minutes",
            Source::Seconds => "Seconds",
            Source::Cpu => "CPU",
            Source::Memory => "Memory",
            Source::Battery => "Battery",
            Source::Toggle => "Toggle",
        }
    }
}

/// The property a wire drives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    #[default]
    Rotation,
    X,
    Y,
    Width,
    Height,
    Opacity,
}

impl Target {
    pub const ALL: [Target; 6] = [
        Target::Rotation,
        Target::X,
        Target::Y,
        Target::Width,
        Target::Height,
        Target::Opacity,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Target::Rotation => "Rotation",
            Target::X => "X",
            Target::Y => "Y",
            Target::Width => "Width",
            Target::Height => "Height",
            Target::Opacity => "Opacity",
        }
    }
}

/// One wire: `source` in 0..1 mapped onto `target` between `from` and `to`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wire {
    pub source: Source,
    pub target: Target,
    pub from: f32,
    pub to: f32,
}

impl Default for Wire {
    fn default() -> Self {
        Self { source: Source::None, target: Target::Rotation, from: 0.0, to: 360.0 }
    }
}

/// A timeline entry. Absent fields keep the part's base value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keyframe {
    pub at_ms: u32,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub rotation: Option<f32>,
    pub opacity: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub name: String,
    pub shape: Shape,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Degrees, clockwise, about `pivot`.
    pub rotation: f32,
    /// Point the part turns about, in design-space coordinates. Empty means
    /// the part's own centre; a clock hand sets this to the dial centre.
    pub pivot: Option<[f32; 2]>,
    /// `#rrggbb` or `#rrggbbaa`.
    pub color: String,
    pub opacity: f32,
    /// Corner radius for rectangles, stroke width for arcs.
    pub corner: f32,
    /// Content for `Shape::Text`; `{}` placeholders are filled by the shell.
    pub text: String,
    pub font_size: f32,
    pub wire: Wire,
    pub keyframes: Vec<Keyframe>,
}

impl Default for Part {
    fn default() -> Self {
        Self {
            name: "part".into(),
            shape: Shape::Rect,
            x: 0.0,
            y: 0.0,
            width: 40.0,
            height: 40.0,
            rotation: 0.0,
            pivot: None,
            color: "#cdd6f4".into(),
            opacity: 1.0,
            corner: 0.0,
            text: String::new(),
            font_size: 16.0,
            wire: Wire::default(),
            keyframes: Vec::new(),
        }
    }
}

/// How the timeline plays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    #[default]
    Loop,
    Once,
}

/// What clicking the widget does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Behavior {
    #[default]
    None,
    /// Flip the `Toggle` source between 0 and 1.
    Toggle,
    /// Run the timeline once from the start.
    SinglePress,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WidgetDesign {
    pub name: String,
    /// Design-space canvas. Parts are laid out in these units and the whole
    /// canvas is scaled to fit the widget window.
    pub width: f32,
    pub height: f32,
    /// Timeline length. Zero means the design is static.
    pub duration_ms: u32,
    pub repeat: Repeat,
    pub behavior: Behavior,
    pub background: String,
    pub parts: Vec<Part>,
    /// Regions the pointer can interact with.
    pub areas: Vec<crate::interaction::MouseArea>,
    /// `trigger -> action` graph driving the design.
    pub nodes: Vec<crate::interaction::Node>,
    /// Emitter configuration, used by the `Emit` action.
    pub particles: Option<crate::interaction::Particles>,
}

impl Default for WidgetDesign {
    fn default() -> Self {
        Self {
            name: "design".into(),
            width: 240.0,
            height: 120.0,
            duration_ms: 0,
            repeat: Repeat::Loop,
            behavior: Behavior::None,
            background: "#00000000".into(),
            parts: Vec::new(),
            areas: Vec::new(),
            nodes: Vec::new(),
            particles: None,
        }
    }
}

/// Values a design can be wired to, sampled once per frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct Inputs {
    /// 0..1 through the 12-hour dial.
    pub hours: f32,
    /// 0..1 through the hour.
    pub minutes: f32,
    /// 0..1 through the minute.
    pub seconds: f32,
    pub cpu: f32,
    pub memory: f32,
    pub battery: f32,
    pub toggle: f32,
}

impl Inputs {
    fn value(&self, source: Source) -> Option<f32> {
        match source {
            Source::None => None,
            Source::Hours => Some(self.hours),
            Source::Minutes => Some(self.minutes),
            Source::Seconds => Some(self.seconds),
            Source::Cpu => Some(self.cpu),
            Source::Memory => Some(self.memory),
            Source::Battery => Some(self.battery),
            Source::Toggle => Some(self.toggle),
        }
    }
}

/// A part with every property resolved, ready to paint.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPart {
    pub shape: Shape,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub rotation: f32,
    pub pivot: Option<[f32; 2]>,
    pub opacity: f32,
    pub corner: f32,
    pub color: [u8; 4],
    pub text: String,
    pub font_size: f32,
}

impl WidgetDesign {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading design {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("parsing design {}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let text = toml::to_string_pretty(self).context("serializing design")?;
        std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
    }

    /// Resolve every part at `elapsed_ms` with the given live inputs.
    pub fn resolve(&self, elapsed_ms: u32, inputs: &Inputs) -> Vec<ResolvedPart> {
        let time = self.timeline_position(elapsed_ms);
        self.parts.iter().map(|part| resolve_part(part, time, inputs)).collect()
    }

    /// Where the playhead sits, honouring `repeat`.
    fn timeline_position(&self, elapsed_ms: u32) -> u32 {
        if self.duration_ms == 0 {
            return 0;
        }
        match self.repeat {
            Repeat::Loop => elapsed_ms % self.duration_ms,
            Repeat::Once => elapsed_ms.min(self.duration_ms),
        }
    }
}

fn resolve_part(part: &Part, time_ms: u32, inputs: &Inputs) -> ResolvedPart {
    let mut resolved = ResolvedPart {
        shape: part.shape,
        x: part.x,
        y: part.y,
        width: part.width,
        height: part.height,
        rotation: part.rotation,
        pivot: part.pivot,
        opacity: part.opacity,
        corner: part.corner,
        color: parse_color(&part.color).unwrap_or([205, 214, 244, 255]),
        text: part.text.clone(),
        font_size: part.font_size,
    };

    apply_keyframes(&mut resolved, part, time_ms);

    // Wiring wins over the timeline: a bound property is driven by live data.
    if let Some(value) = inputs.value(part.wire.source) {
        let driven = part.wire.from + (part.wire.to - part.wire.from) * value.clamp(0.0, 1.0);
        match part.wire.target {
            Target::Rotation => resolved.rotation = driven,
            Target::X => resolved.x = driven,
            Target::Y => resolved.y = driven,
            Target::Width => resolved.width = driven,
            Target::Height => resolved.height = driven,
            Target::Opacity => resolved.opacity = driven,
        }
    }

    resolved
}

/// Linear interpolation between the keyframes surrounding `time_ms`.
fn apply_keyframes(resolved: &mut ResolvedPart, part: &Part, time_ms: u32) {
    if part.keyframes.is_empty() {
        return;
    }

    let mut sorted: Vec<&Keyframe> = part.keyframes.iter().collect();
    sorted.sort_by_key(|frame| frame.at_ms);

    let before = sorted.iter().rev().find(|frame| frame.at_ms <= time_ms).copied();
    let after = sorted.iter().find(|frame| frame.at_ms > time_ms).copied();

    let (Some(before), Some(after)) = (before, after) else {
        // Outside the keyed range: hold the nearest frame.
        if let Some(frame) = before.or_else(|| sorted.first().copied()) {
            assign(resolved, frame);
        }
        return;
    };

    let span = (after.at_ms - before.at_ms).max(1) as f32;
    let t = (time_ms - before.at_ms) as f32 / span;

    assign(resolved, before);
    blend(resolved, before, after, t);
}

fn assign(resolved: &mut ResolvedPart, frame: &Keyframe) {
    if let Some(value) = frame.x {
        resolved.x = value;
    }
    if let Some(value) = frame.y {
        resolved.y = value;
    }
    if let Some(value) = frame.width {
        resolved.width = value;
    }
    if let Some(value) = frame.height {
        resolved.height = value;
    }
    if let Some(value) = frame.rotation {
        resolved.rotation = value;
    }
    if let Some(value) = frame.opacity {
        resolved.opacity = value;
    }
}

fn blend(resolved: &mut ResolvedPart, before: &Keyframe, after: &Keyframe, t: f32) {
    let mix = |from: Option<f32>, to: Option<f32>, current: f32| match (from, to) {
        (Some(from), Some(to)) => from + (to - from) * t,
        (None, Some(to)) => current + (to - current) * t,
        _ => current,
    };

    resolved.x = mix(before.x, after.x, resolved.x);
    resolved.y = mix(before.y, after.y, resolved.y);
    resolved.width = mix(before.width, after.width, resolved.width);
    resolved.height = mix(before.height, after.height, resolved.height);
    resolved.rotation = mix(before.rotation, after.rotation, resolved.rotation);
    resolved.opacity = mix(before.opacity, after.opacity, resolved.opacity);
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa`.
pub fn parse_color(value: &str) -> Option<[u8; 4]> {
    let hex = value.trim().strip_prefix('#')?;
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    let nibble = |i: usize| {
        let value = u8::from_str_radix(hex.get(i..i + 1)?, 16).ok()?;
        Some((value << 4) | value)
    };

    match hex.len() {
        3 => Some([nibble(0)?, nibble(1)?, nibble(2)?, 255]),
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 255]),
        8 => Some([byte(0)?, byte(2)?, byte(4)?, byte(6)?]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hand(wire: Wire) -> Part {
        Part { name: "hand".into(), wire, ..Part::default() }
    }

    #[test]
    fn wiring_maps_a_source_onto_a_property() {
        let design = WidgetDesign {
            parts: vec![hand(Wire {
                source: Source::Seconds,
                target: Target::Rotation,
                from: 0.0,
                to: 360.0,
            })],
            ..WidgetDesign::default()
        };

        let quarter = design.resolve(0, &Inputs { seconds: 0.25, ..Inputs::default() });
        assert_eq!(quarter[0].rotation, 90.0);

        let full = design.resolve(0, &Inputs { seconds: 1.0, ..Inputs::default() });
        assert_eq!(full[0].rotation, 360.0);
    }

    #[test]
    fn keyframes_interpolate_between_entries() {
        let part = Part {
            x: 0.0,
            keyframes: vec![
                Keyframe { at_ms: 0, x: Some(0.0), ..Keyframe::default() },
                Keyframe { at_ms: 100, x: Some(50.0), ..Keyframe::default() },
            ],
            ..Part::default()
        };
        let design =
            WidgetDesign { duration_ms: 100, parts: vec![part], ..WidgetDesign::default() };

        assert_eq!(design.resolve(0, &Inputs::default())[0].x, 0.0);
        assert_eq!(design.resolve(50, &Inputs::default())[0].x, 25.0);
        // Looping wraps back to the first frame rather than running past it.
        assert_eq!(design.resolve(100, &Inputs::default())[0].x, 0.0);
    }

    #[test]
    fn a_static_design_ignores_elapsed_time() {
        let design = WidgetDesign { parts: vec![Part::default()], ..WidgetDesign::default() };
        let first = design.resolve(0, &Inputs::default());
        let later = design.resolve(9_999, &Inputs::default());
        assert_eq!(first, later);
    }

    #[test]
    fn colors_parse_in_every_supported_form() {
        assert_eq!(parse_color("#f0a"), Some([0xff, 0x00, 0xaa, 255]));
        assert_eq!(parse_color("#1e1e2e"), Some([0x1e, 0x1e, 0x2e, 255]));
        assert_eq!(parse_color("#1e1e2e80"), Some([0x1e, 0x1e, 0x2e, 0x80]));
        assert_eq!(parse_color("1e1e2e"), None);
    }
}

#[cfg(test)]
mod asset_tests {
    use super::*;

    /// The designs shipped with the shell must parse and resolve. A broken one
    /// would only show up as an empty widget at runtime.
    #[test]
    fn bundled_designs_load_and_resolve() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("astra-shell/assets/designs");

        let mut checked = 0;
        for entry in std::fs::read_dir(&dir).expect("designs directory").flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "toml") {
                continue;
            }

            let design = WidgetDesign::load(&path).expect("design parses");
            assert!(!design.parts.is_empty(), "{} has no parts", path.display());
            assert!(design.width > 0.0 && design.height > 0.0);

            let parts = design.resolve(0, &Inputs::default());
            assert_eq!(parts.len(), design.parts.len());
            checked += 1;
        }
        assert!(checked >= 3, "expected the bundled designs, found {checked}");
    }

    /// The clock hands must sweep a full turn across their source's range.
    #[test]
    fn the_clock_hands_sweep_a_full_turn() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("astra-shell/assets/designs/analog-clock.toml");
        let design = WidgetDesign::load(&path).expect("clock design");

        let index = design
            .parts
            .iter()
            .position(|part| part.wire.source == Source::Seconds)
            .expect("a second hand");

        let start = design.resolve(0, &Inputs { seconds: 0.0, ..Inputs::default() });
        let quarter = design.resolve(0, &Inputs { seconds: 0.25, ..Inputs::default() });
        let end = design.resolve(0, &Inputs { seconds: 1.0, ..Inputs::default() });

        assert_eq!(start[index].rotation, 0.0);
        assert_eq!(quarter[index].rotation, 90.0);
        assert_eq!(end[index].rotation, 360.0);
    }
}

#[cfg(test)]
mod interaction_asset_tests {
    use super::*;
    use crate::interaction::{Action, Pointer, Runtime, Trigger};

    fn hover_card() -> WidgetDesign {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("astra-shell/assets/designs/hover-card.toml");
        WidgetDesign::load(&path).expect("hover-card parses")
    }

    /// The shipped hover design must actually describe the interaction, not
    /// just look right in the editor.
    #[test]
    fn hover_card_wires_enter_and_leave() {
        let design = hover_card();

        assert_eq!(design.areas.len(), 1);
        assert!(design
            .nodes
            .iter()
            .any(|node| node.trigger == Trigger::Enter && node.action == Action::Play));
        assert!(design
            .nodes
            .iter()
            .any(|node| node.trigger == Trigger::Leave && node.action == Action::Rewind));
        assert!(design.particles.is_some());
    }

    /// Hovering it should move the card, and leaving should put it back.
    #[test]
    fn hovering_the_card_animates_and_settles() {
        let design = hover_card();
        let mut runtime = Runtime::default();

        let inside = Pointer { position: Some((110.0, 60.0)), clicked: false };
        let outside = Pointer { position: None, clicked: false };

        let rest = design.resolve(0, &Inputs::default());

        // Run the enter animation to completion.
        for _ in 0..10 {
            runtime.update(
                &design.nodes,
                &design.areas,
                design.particles.as_ref(),
                inside,
                design.duration_ms,
                0.05,
            );
        }
        let hovered = design.resolve(runtime.time_ms as u32, &Inputs::default());
        assert!(hovered[1].y < rest[1].y, "the card should lift on hover");

        for _ in 0..10 {
            runtime.update(
                &design.nodes,
                &design.areas,
                design.particles.as_ref(),
                outside,
                design.duration_ms,
                0.05,
            );
        }
        assert_eq!(runtime.time_ms, 0.0, "leaving should rewind to rest");
    }

    /// Clicking inside the area emits particles; clicking outside does not.
    #[test]
    fn clicking_the_card_emits_particles() {
        let design = hover_card();
        let mut runtime = Runtime::default();

        let click_outside = Pointer { position: Some((5.0, 5.0)), clicked: true };
        runtime.update(
            &design.nodes,
            &design.areas,
            design.particles.as_ref(),
            click_outside,
            design.duration_ms,
            0.016,
        );
        assert!(runtime.particles.is_empty());

        let inside = Pointer { position: Some((110.0, 60.0)), clicked: false };
        runtime.update(
            &design.nodes,
            &design.areas,
            design.particles.as_ref(),
            inside,
            design.duration_ms,
            0.016,
        );
        let click_inside = Pointer { position: Some((110.0, 60.0)), clicked: true };
        runtime.update(
            &design.nodes,
            &design.areas,
            design.particles.as_ref(),
            click_inside,
            design.duration_ms,
            0.016,
        );
        assert!(!runtime.particles.is_empty(), "a click inside should emit");
    }
}
