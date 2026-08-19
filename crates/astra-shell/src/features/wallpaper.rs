//! Wallpaper engine.
//!
//! Windows only accepts an image file as the desktop background, so solid
//! colours and gradients are rendered to a PNG in the data directory and that
//! file is handed to `SystemParametersInfoW`. Slideshows just rotate through a
//! folder on a timer.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use astra_core::config::{WallpaperConfig, WallpaperMode};

use crate::win32;

pub struct Wallpaper {
    config: WallpaperConfig,
    /// Path last handed to Windows, so we do not re-apply every tick.
    applied: PathBuf,
    /// Files found for a slideshow, and where we are in them.
    playlist: Vec<PathBuf>,
    index: usize,
    last_change: Instant,
    generated_dir: PathBuf,
}

impl Wallpaper {
    pub fn new(data_dir: &Path, config: &WallpaperConfig) -> Self {
        let generated_dir = data_dir.join("generated");
        std::fs::create_dir_all(&generated_dir).ok();

        Self {
            config: config.clone(),
            applied: PathBuf::new(),
            playlist: Vec::new(),
            index: 0,
            last_change: Instant::now(),
            generated_dir,
        }
    }

    /// Re-read configuration and apply it immediately.
    pub fn configure(&mut self, config: &WallpaperConfig) {
        let changed = self.config != *config;
        self.config = config.clone();
        if changed {
            self.playlist.clear();
            self.applied.clear();
            self.apply();
        }
    }

    /// Advance a slideshow when its interval elapses. Cheap to call per frame.
    pub fn tick(&mut self) {
        if self.config.mode != WallpaperMode::Slideshow {
            return;
        }
        let interval = Duration::from_secs(self.config.interval_secs.max(5));
        if self.last_change.elapsed() < interval {
            return;
        }
        self.index = self.index.wrapping_add(1);
        self.apply();
    }

    pub fn apply(&mut self) {
        self.last_change = Instant::now();

        let target = match self.config.mode {
            WallpaperMode::None => return,
            WallpaperMode::Image => PathBuf::from(&self.config.path),
            WallpaperMode::Solid => self.render_solid(),
            WallpaperMode::Gradient => self.render_gradient(),
            WallpaperMode::Slideshow => match self.next_slide() {
                Some(path) => path,
                None => return,
            },
        };

        if target.as_os_str().is_empty() || target == self.applied {
            return;
        }
        if win32::set_wallpaper(&target.display().to_string()) {
            self.applied = target;
        } else {
            tracing::warn!(path = %target.display(), "wallpaper could not be applied");
        }
    }

    /// Current slideshow entry, rebuilding the playlist if it is empty.
    fn next_slide(&mut self) -> Option<PathBuf> {
        if self.playlist.is_empty() {
            self.playlist = image_files(Path::new(&self.config.path));
            if self.playlist.is_empty() {
                tracing::warn!(dir = %self.config.path, "no images for the slideshow");
                return None;
            }
        }
        let index = self.index % self.playlist.len();
        Some(self.playlist[index].clone())
    }

    fn render_solid(&self) -> PathBuf {
        let [r, g, b] = parse_hex(&self.config.color).unwrap_or([30, 30, 46]);
        self.write_png("solid.png", 16, 16, |_, _| [r, g, b])
    }

    /// Vertical two-stop gradient at a size Windows will scale up smoothly.
    fn render_gradient(&self) -> PathBuf {
        let top = parse_hex(&self.config.color).unwrap_or([30, 30, 46]);
        let bottom = parse_hex(&self.config.color_end).unwrap_or([69, 71, 90]);
        const HEIGHT: u32 = 256;

        self.write_png("gradient.png", 2, HEIGHT, |_, y| {
            let t = y as f32 / (HEIGHT - 1) as f32;
            [
                lerp(top[0], bottom[0], t),
                lerp(top[1], bottom[1], t),
                lerp(top[2], bottom[2], t),
            ]
        })
    }

    fn write_png(
        &self,
        name: &str,
        width: u32,
        height: u32,
        pixel: impl Fn(u32, u32) -> [u8; 3],
    ) -> PathBuf {
        let path = self.generated_dir.join(name);
        let mut buffer = image::RgbImage::new(width, height);
        for (x, y, target) in buffer.enumerate_pixels_mut() {
            *target = image::Rgb(pixel(x, y));
        }

        // A distinct name per apply: Windows caches the wallpaper by path, so
        // rewriting the same file is ignored until the next sign-in.
        let stamped = path.with_file_name(format!(
            "{}-{}.png",
            name.trim_end_matches(".png"),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or_default()
        ));

        if let Err(err) = buffer.save(&stamped) {
            tracing::error!(path = %stamped.display(), %err, "could not write wallpaper");
            return PathBuf::new();
        }
        prune_generated(&self.generated_dir, &stamped);
        stamped
    }
}

/// Keep only the newest generated wallpaper so the folder cannot grow forever.
fn prune_generated(dir: &Path, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path != keep && path.extension().is_some_and(|e| e == "png") {
            std::fs::remove_file(path).ok();
        }
    }
}

fn image_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png"))
        })
        .collect();
    found.sort();
    found
}

fn parse_hex(value: &str) -> Option<[u8; 3]> {
    let hex = value.trim().strip_prefix('#')?;
    if hex.len() < 6 {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

fn lerp(from: u8, to: u8, t: f32) -> u8 {
    (from as f32 + (to as f32 - from as f32) * t).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_colors() {
        assert_eq!(parse_hex("#1e1e2e"), Some([0x1e, 0x1e, 0x2e]));
        assert_eq!(parse_hex("1e1e2e"), None);
        assert_eq!(parse_hex("#abc"), None);
    }

    #[test]
    fn interpolates_endpoints_exactly() {
        assert_eq!(lerp(0, 255, 0.0), 0);
        assert_eq!(lerp(0, 255, 1.0), 255);
        assert_eq!(lerp(0, 100, 0.5), 50);
    }
}
