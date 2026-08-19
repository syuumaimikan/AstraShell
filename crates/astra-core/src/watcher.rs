use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};

use crate::event::{Event, EventBus};

/// Editors often emit several events per save; collapse them.
const DEBOUNCE: Duration = Duration::from_millis(250);

/// Watches the data directory and turns file changes into hot-reload events.
pub struct Watcher {
    _inner: RecommendedWatcher,
}

impl Watcher {
    pub fn new(root: &Path, bus: EventBus) -> Result<Self> {
        std::fs::create_dir_all(root).ok();

        let mut seen: HashMap<PathBuf, Instant> = HashMap::new();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else { return };
            if !event.kind.is_modify() && !event.kind.is_create() && !event.kind.is_remove() {
                return;
            }
            for path in event.paths {
                let now = Instant::now();
                if seen.get(&path).is_some_and(|last| now.duration_since(*last) < DEBOUNCE) {
                    continue;
                }
                seen.insert(path.clone(), now);
                if let Some(event) = classify(&path) {
                    tracing::info!(path = %path.display(), "hot reload");
                    bus.publish(event);
                }
            }
        })
        .context("creating file watcher")?;

        watcher.watch(root, RecursiveMode::Recursive).context("watching data dir")?;
        Ok(Self { _inner: watcher })
    }
}

fn classify(path: &Path) -> Option<Event> {
    let name = path.file_name()?.to_str()?;
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    let in_dir = |dir: &str| path.components().any(|c| c.as_os_str() == dir);

    match () {
        _ if name == crate::paths::CONFIG_FILE => Some(Event::ConfigChanged),
        _ if extension == "css" => Some(Event::ThemeChanged),
        _ if in_dir("shaders") && extension == "wgsl" => {
            Some(Event::ShaderChanged(name.to_owned()))
        }
        _ if in_dir("widgets") => Some(Event::DesignsChanged),
        _ if in_dir("plugins") => Some(Event::PluginsChanged),
        _ => None,
    }
}
