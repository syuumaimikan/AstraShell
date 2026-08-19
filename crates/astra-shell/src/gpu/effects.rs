//! Compositor effects for AstraShell's own surfaces.
//!
//! Blur and rounded corners come from DWM rather than being painted by us: the
//! desktop compositor already blurs what is *behind* a window, which no amount
//! of in-window drawing can reproduce.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use astra_core::config::EffectsConfig;

use crate::win32;

/// Viewports are created lazily by egui, so rescan periodically rather than
/// assuming every surface exists at startup.
const RESCAN: Duration = Duration::from_millis(1000);

pub struct Effects {
    config: EffectsConfig,
    /// Window handles already configured, so DWM calls happen once each.
    applied: HashSet<isize>,
    last_scan: Instant,
}

impl Effects {
    pub fn new(config: &EffectsConfig) -> Self {
        Self {
            config: config.clone(),
            applied: HashSet::new(),
            last_scan: Instant::now() - RESCAN,
        }
    }

    /// Re-apply everything when the effect settings themselves change.
    pub fn update_config(&mut self, config: &EffectsConfig) {
        let changed = self.config.enabled != config.enabled
            || self.config.blur != config.blur
            || self.config.rounded_corners != config.rounded_corners;
        self.config = config.clone();
        if changed {
            self.applied.clear();
            self.last_scan = Instant::now() - RESCAN;
        }
    }

    /// Apply blur and corner rounding to every shell window we own.
    pub fn tick(&mut self) {
        if self.last_scan.elapsed() < RESCAN {
            return;
        }
        self.last_scan = Instant::now();

        let blur = self.config.enabled && self.config.blur;
        let rounded = self.config.enabled && self.config.rounded_corners;

        for (handle, title) in win32::own_windows() {
            if !self.applied.insert(handle) {
                continue;
            }
            // The bar spans the screen edge; rounding it would show desktop
            // through the corners.
            let is_bar = title.contains("Status Bar");
            win32::set_backdrop_blur(handle, blur);
            win32::set_rounded_corners(handle, rounded && !is_bar);
        }
    }
}
