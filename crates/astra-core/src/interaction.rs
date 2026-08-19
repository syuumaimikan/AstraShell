//! Mouse areas, event nodes and particles for widget designs.
//!
//! This is the half of a design that *reacts*: regions the pointer can enter,
//! a graph of `trigger → action` nodes, and a small particle emitter. The
//! runtime below is a plain state machine — no scripting engine — so a widget
//! costs a handful of floats per frame rather than an interpreter.

use serde::{Deserialize, Serialize};

/// A rectangle in design space that the pointer can interact with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MouseArea {
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Extra margin around the rectangle that still counts as inside, so a
    /// widget can react before the pointer strictly reaches it.
    pub near: f32,
}

impl Default for MouseArea {
    fn default() -> Self {
        Self { name: "area".into(), x: 0.0, y: 0.0, width: 80.0, height: 80.0, near: 0.0 }
    }
}

impl MouseArea {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x - self.near
            && y >= self.y - self.near
            && x <= self.x + self.width + self.near
            && y <= self.y + self.height + self.near
    }
}

/// Something that happens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    /// Fires once when the widget appears.
    #[default]
    Start,
    /// The pointer entered the area with this index.
    Enter,
    /// The pointer left it.
    Leave,
    /// The area was clicked.
    Click,
    /// Repeats on an interval.
    Every,
}

impl Trigger {
    pub const ALL: [Trigger; 5] =
        [Trigger::Start, Trigger::Enter, Trigger::Leave, Trigger::Click, Trigger::Every];

    pub fn label(self) -> &'static str {
        match self {
            Trigger::Start => "On start",
            Trigger::Enter => "Mouse enter",
            Trigger::Leave => "Mouse leave",
            Trigger::Click => "Click",
            Trigger::Every => "Every",
        }
    }

    /// Whether this trigger reads the node's `area` field.
    pub fn uses_area(self) -> bool {
        matches!(self, Trigger::Enter | Trigger::Leave | Trigger::Click)
    }
}

/// What a trigger does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Run the timeline forward from the start.
    #[default]
    Play,
    /// Run it backwards to the start, which is what makes hover animations
    /// return to rest when the pointer leaves.
    Rewind,
    Pause,
    ToggleOn,
    ToggleOff,
    ToggleFlip,
    /// Spawn a burst of particles.
    Emit,
}

impl Action {
    pub const ALL: [Action; 7] = [
        Action::Play,
        Action::Rewind,
        Action::Pause,
        Action::ToggleOn,
        Action::ToggleOff,
        Action::ToggleFlip,
        Action::Emit,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Action::Play => "Play",
            Action::Rewind => "Rewind",
            Action::Pause => "Pause",
            Action::ToggleOn => "Toggle on",
            Action::ToggleOff => "Toggle off",
            Action::ToggleFlip => "Toggle flip",
            Action::Emit => "Emit particles",
        }
    }
}

/// One `trigger → action` pair, drawn as a node in the Hub.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Node {
    pub trigger: Trigger,
    pub action: Action,
    /// Area the trigger watches, when it needs one.
    pub area: usize,
    /// Interval for `Trigger::Every`.
    pub every_ms: u32,
    /// Where the node sits on the graph canvas.
    pub pos: [f32; 2],
}

impl Default for Node {
    fn default() -> Self {
        Self {
            trigger: Trigger::Start,
            action: Action::Play,
            area: 0,
            every_ms: 1000,
            pos: [40.0, 40.0],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Particles {
    /// Design-space point particles spawn from.
    pub x: f32,
    pub y: f32,
    pub count: u32,
    /// Pixels per second.
    pub speed: f32,
    pub life_ms: u32,
    pub size: f32,
    pub color: String,
    /// Downward pull, in pixels per second squared.
    pub gravity: f32,
}

impl Default for Particles {
    fn default() -> Self {
        Self {
            x: 60.0,
            y: 60.0,
            count: 24,
            speed: 90.0,
            life_ms: 900,
            size: 3.0,
            color: "#89b4fa".into(),
            gravity: 120.0,
        }
    }
}

/// A live particle. Plain data, updated in place.
#[derive(Debug, Clone, Copy)]
pub struct Particle {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    /// Remaining life in seconds; drawn faded as it runs out.
    pub life: f32,
    pub max_life: f32,
}

/// Per-instance state: where the timeline is, what is hovered, live particles.
#[derive(Debug, Default)]
pub struct Runtime {
    pub time_ms: f32,
    pub playing: bool,
    /// -1 while rewinding, 1 while playing forward.
    pub direction: f32,
    pub toggle: bool,
    hovered: Vec<bool>,
    started: bool,
    every_accumulator: Vec<f32>,
    pub particles: Vec<Particle>,
    /// Cheap deterministic source, so no RNG dependency is needed.
    seed: u32,
}

/// What the shell knows about the pointer this frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pointer {
    /// Position in design space, if the pointer is over the widget at all.
    pub position: Option<(f32, f32)>,
    pub clicked: bool,
}

impl Runtime {
    /// Advance one frame and fire whatever the nodes ask for.
    pub fn update(
        &mut self,
        nodes: &[Node],
        areas: &[MouseArea],
        particles: Option<&Particles>,
        pointer: Pointer,
        duration_ms: u32,
        dt: f32,
    ) {
        self.hovered.resize(areas.len(), false);
        self.every_accumulator.resize(nodes.len(), 0.0);

        // Work out which areas the pointer is in, and what changed.
        let mut entered = vec![false; areas.len()];
        let mut left = vec![false; areas.len()];
        for (index, area) in areas.iter().enumerate() {
            let inside = pointer.position.is_some_and(|(x, y)| area.contains(x, y));
            entered[index] = inside && !self.hovered[index];
            left[index] = !inside && self.hovered[index];
            self.hovered[index] = inside;
        }

        for (index, node) in nodes.iter().enumerate() {
            let fired = match node.trigger {
                Trigger::Start => !self.started,
                Trigger::Enter => entered.get(node.area).copied().unwrap_or(false),
                Trigger::Leave => left.get(node.area).copied().unwrap_or(false),
                Trigger::Click => {
                    pointer.clicked && self.hovered.get(node.area).copied().unwrap_or(false)
                }
                Trigger::Every => {
                    let interval = node.every_ms.max(1) as f32 / 1000.0;
                    self.every_accumulator[index] += dt;
                    if self.every_accumulator[index] >= interval {
                        self.every_accumulator[index] -= interval;
                        true
                    } else {
                        false
                    }
                }
            };

            if fired {
                self.run(node.action, particles);
            }
        }
        self.started = true;

        self.advance_timeline(duration_ms, dt);
        self.advance_particles(dt);
    }

    fn run(&mut self, action: Action, particles: Option<&Particles>) {
        match action {
            Action::Play => {
                self.playing = true;
                self.direction = 1.0;
            }
            Action::Rewind => {
                self.playing = true;
                self.direction = -1.0;
            }
            Action::Pause => self.playing = false,
            Action::ToggleOn => self.toggle = true,
            Action::ToggleOff => self.toggle = false,
            Action::ToggleFlip => self.toggle = !self.toggle,
            Action::Emit => {
                if let Some(config) = particles {
                    self.emit(config);
                }
            }
        }
    }

    fn advance_timeline(&mut self, duration_ms: u32, dt: f32) {
        if !self.playing || duration_ms == 0 {
            return;
        }
        if self.direction == 0.0 {
            self.direction = 1.0;
        }

        self.time_ms += self.direction * dt * 1000.0;

        // Playing stops at the end and rewinding stops at the start, so a
        // hover animation settles instead of looping.
        if self.time_ms >= duration_ms as f32 {
            self.time_ms = duration_ms as f32;
            self.playing = false;
        } else if self.time_ms <= 0.0 {
            self.time_ms = 0.0;
            self.playing = false;
        }
    }

    fn emit(&mut self, config: &Particles) {
        let life = config.life_ms.max(1) as f32 / 1000.0;

        for _ in 0..config.count.min(500) {
            let angle = self.random() * std::f32::consts::TAU;
            let speed = config.speed * (0.4 + 0.6 * self.random());

            self.particles.push(Particle {
                x: config.x,
                y: config.y,
                vx: angle.cos() * speed,
                vy: angle.sin() * speed,
                life,
                max_life: life,
            });
        }

        // A runaway emitter would otherwise grow without bound.
        const MAX: usize = 2000;
        if self.particles.len() > MAX {
            let excess = self.particles.len() - MAX;
            self.particles.drain(..excess);
        }
    }

    fn advance_particles(&mut self, dt: f32) {
        if self.particles.is_empty() {
            return;
        }
        let gravity = 120.0;

        for particle in &mut self.particles {
            particle.vy += gravity * dt;
            particle.x += particle.vx * dt;
            particle.y += particle.vy * dt;
            particle.life -= dt;
        }
        self.particles.retain(|particle| particle.life > 0.0);
    }

    /// Xorshift: deterministic, allocation free, and good enough for sparks.
    fn random(&mut self) -> f32 {
        if self.seed == 0 {
            self.seed = 0x9e37_79b9;
        }
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed >> 8) as f32 / (1 << 24) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> MouseArea {
        MouseArea { x: 10.0, y: 10.0, width: 50.0, height: 50.0, near: 0.0, name: "a".into() }
    }

    #[test]
    fn areas_test_containment_with_their_margin() {
        let mut area = area();
        assert!(area.contains(30.0, 30.0));
        assert!(!area.contains(5.0, 30.0));

        area.near = 10.0;
        assert!(area.contains(5.0, 30.0));
    }

    #[test]
    fn entering_an_area_fires_once() {
        let areas = vec![area()];
        let nodes =
            vec![Node { trigger: Trigger::Enter, action: Action::ToggleFlip, ..Node::default() }];
        let mut runtime = Runtime::default();

        let inside = Pointer { position: Some((30.0, 30.0)), clicked: false };
        runtime.update(&nodes, &areas, None, inside, 0, 0.016);
        assert!(runtime.toggle, "entering should have flipped the toggle");

        // Staying inside must not fire again.
        runtime.update(&nodes, &areas, None, inside, 0, 0.016);
        assert!(runtime.toggle);
    }

    #[test]
    fn leaving_rewinds_and_the_timeline_settles_at_zero() {
        let areas = vec![area()];
        let nodes = vec![
            Node { trigger: Trigger::Enter, action: Action::Play, ..Node::default() },
            Node { trigger: Trigger::Leave, action: Action::Rewind, ..Node::default() },
        ];
        let mut runtime = Runtime::default();

        let inside = Pointer { position: Some((30.0, 30.0)), clicked: false };
        let outside = Pointer { position: None, clicked: false };

        runtime.update(&nodes, &areas, None, inside, 200, 0.1);
        assert!(runtime.time_ms > 0.0);

        runtime.update(&nodes, &areas, None, outside, 200, 0.1);
        runtime.update(&nodes, &areas, None, outside, 200, 0.1);
        assert_eq!(runtime.time_ms, 0.0);
        assert!(!runtime.playing, "rewinding should stop at the start");
    }

    #[test]
    fn start_fires_only_on_the_first_frame() {
        let nodes =
            vec![Node { trigger: Trigger::Start, action: Action::ToggleFlip, ..Node::default() }];
        let mut runtime = Runtime::default();

        runtime.update(&nodes, &[], None, Pointer::default(), 0, 0.016);
        assert!(runtime.toggle);
        runtime.update(&nodes, &[], None, Pointer::default(), 0, 0.016);
        assert!(runtime.toggle, "start must not fire again");
    }

    #[test]
    fn every_fires_on_its_interval() {
        let nodes = vec![Node {
            trigger: Trigger::Every,
            action: Action::ToggleFlip,
            every_ms: 100,
            ..Node::default()
        }];
        let mut runtime = Runtime::default();

        runtime.update(&nodes, &[], None, Pointer::default(), 0, 0.05);
        assert!(!runtime.toggle, "half an interval is too early");

        runtime.update(&nodes, &[], None, Pointer::default(), 0, 0.06);
        assert!(runtime.toggle);
    }

    #[test]
    fn particles_expire_and_stay_bounded() {
        let config = Particles { count: 10, life_ms: 100, ..Particles::default() };
        let nodes =
            vec![Node { trigger: Trigger::Start, action: Action::Emit, ..Node::default() }];
        let mut runtime = Runtime::default();

        runtime.update(&nodes, &[], Some(&config), Pointer::default(), 0, 0.016);
        assert_eq!(runtime.particles.len(), 10);

        // Well past their life: every one should be gone.
        runtime.update(&nodes, &[], Some(&config), Pointer::default(), 0, 0.5);
        assert!(runtime.particles.is_empty());
    }
}
