//! Application launcher.
//!
//! Query prefixes pick a provider:
//!   (none) applications, then indexed files
//!   `>`    run a shell command
//!   `=`    calculator
//!   `?`    web search
//!   `:`    plugin commands
//!   `w`    switch to an open window

use std::path::PathBuf;

use anyhow::Result;
use astra_core::config::LauncherConfig;
use astra_core::{Config, Module, ModuleId};
use parking_lot::RwLock;
use std::sync::Arc;

use crate::features::plugins::PluginHost;
use crate::features::search::FileSearch;
use crate::{calc, fuzzy, win32};

#[derive(Debug, Clone)]
pub enum Action {
    /// Hand a path, shortcut or URL to the shell.
    Open(String),
    /// Run through `cmd /C`.
    Command(String),
    /// Put text on the clipboard (calculator results).
    Copy(String),
    /// Invoke a Lua plugin command by id.
    Plugin(String),
    /// Bring an already-open window to the front.
    Focus(isize),
}

/// Secondary action available on a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    /// Reveal the item in Explorer.
    OpenFolder,
    /// Put the full path on the clipboard.
    CopyPath,
}

impl Extra {
    pub fn label(self) -> &'static str {
        match self {
            Extra::OpenFolder => "Open folder",
            Extra::CopyPath => "Copy path",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Item {
    pub title: String,
    pub subtitle: String,
    pub action: Action,
    /// Character indices in `title` that matched the query, for highlighting.
    pub matches: Vec<usize>,
}

impl Item {
    /// Path whose shell icon represents this result, if it has one.
    pub fn icon_path(&self) -> Option<&str> {
        match &self.action {
            Action::Open(target) if !target.starts_with("http") => Some(target),
            _ => None,
        }
    }

    pub fn is_window(&self) -> bool {
        matches!(self.action, Action::Focus(_))
    }

    /// Extra actions offered on the selected row, the way Flow Launcher exposes
    /// a context menu.
    pub fn extras(&self) -> Vec<Extra> {
        let Some(path) = self.icon_path() else { return Vec::new() };
        let mut extras = vec![Extra::CopyPath];
        if std::path::Path::new(path).parent().is_some() {
            extras.insert(0, Extra::OpenFolder);
        }
        extras
    }
}

#[derive(Debug, Clone)]
struct App {
    name: String,
    path: PathBuf,
}

pub struct Launcher {
    running: bool,
    config: LauncherConfig,
    apps: Arc<RwLock<Vec<App>>>,
    pub open: bool,
    /// Set when the window has just appeared and still needs OS focus.
    pub focus_pending: bool,
    pub query: String,
    pub selected: usize,
    recent: Vec<String>,
}

impl Launcher {
    pub fn new(config: &Config) -> Self {
        Self {
            running: false,
            config: config.launcher.clone(),
            apps: Arc::new(RwLock::new(Vec::new())),
            open: false,
            focus_pending: false,
            query: String::new(),
            selected: 0,
            recent: Vec::new(),
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.query.clear();
            self.selected = 0;
            self.focus_pending = true;
        }
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn app_count(&self) -> usize {
        self.apps.read().len()
    }

    /// Build the result list for the current query.
    pub fn results(&self, search: &FileSearch, plugins: &PluginHost) -> Vec<Item> {
        let query = self.query.trim();
        let limit = self.config.max_results.max(1);

        if let Some(expression) = query.strip_prefix('=') {
            return calc::eval(expression)
                .map(|value| Item {
                    title: format_number(value),
                    subtitle: "Calculator — Enter to copy".into(),
                    action: Action::Copy(format_number(value)),
                    matches: Vec::new(),
                })
                .into_iter()
                .collect();
        }

        if let Some(command) = query.strip_prefix('>') {
            let command = command.trim();
            if command.is_empty() {
                return Vec::new();
            }
            return vec![Item {
                title: command.to_owned(),
                subtitle: "Run command".into(),
                action: Action::Command(command.to_owned()),
                matches: Vec::new(),
            }];
        }

        if let Some(terms) = query.strip_prefix('?') {
            let terms = terms.trim();
            if terms.is_empty() {
                return Vec::new();
            }
            let url = format!("https://duckduckgo.com/?q={}", url_encode(terms));
            return vec![Item {
                title: format!("Search the web for \"{terms}\""),
                subtitle: url.clone(),
                action: Action::Open(url),
                matches: Vec::new(),
            }];
        }

        // Open windows come first: with a tiling WM, switching to a window is
        // more common than launching a second copy of the app.
        if let Some(title) = query.strip_prefix("w ").or_else(|| query.strip_prefix('w').filter(|rest| rest.is_empty()))
        {
            return window_items(title.trim(), limit);
        }

        if let Some(name) = query.strip_prefix(':') {
            return plugins
                .commands()
                .into_iter()
                .filter_map(|command| {
                    let (_, matches) = fuzzy::matches(name.trim(), &command.title)?;
                    Some(Item {
                        title: command.title,
                        subtitle: format!("Plugin — {}", command.plugin),
                        action: Action::Plugin(command.id),
                        matches,
                    })
                })
                .take(limit)
                .collect();
        }

        if query.is_empty() {
            return self.recent_items();
        }

        // Windows and applications are ranked against each other, so a weak
        // match in a long window title cannot outrank an exact app name.
        let mut ranked = scored_windows(query, limit);
        ranked.extend(self.scored_apps(query, limit));
        ranked.sort_by(|a, b| b.0.cmp(&a.0));

        let mut items: Vec<Item> = ranked.into_iter().take(limit).map(|(_, item)| item).collect();
        if items.len() < limit {
            let remaining = limit - items.len();
            items.extend(search.search(query, remaining).into_iter().map(|entry| Item {
                matches: fuzzy::matches(query, &entry.name).map(|(_, m)| m).unwrap_or_default(),
                title: entry.name,
                subtitle: format!(
                    "{} {}",
                    if entry.is_dir { "[dir]" } else { "[file]" },
                    entry.path.display()
                ),
                action: Action::Open(entry.path.display().to_string()),
            }));
        }
        items
    }

    fn scored_apps(&self, query: &str, limit: usize) -> Vec<(i32, Item)> {
        let apps = self.apps.read();
        let mut hits: Vec<(i32, Item)> = apps
            .iter()
            .filter_map(|app| {
                let (score, matches) = fuzzy::matches(query, &app.name)?;
                Some((
                    score,
                    Item {
                        title: app.name.clone(),
                        subtitle: app.path.display().to_string(),
                        action: Action::Open(app.path.display().to_string()),
                        matches,
                    },
                ))
            })
            .collect();

        hits.sort_by(|a, b| b.0.cmp(&a.0));
        hits.truncate(limit);
        hits
    }

    fn recent_items(&self) -> Vec<Item> {
        self.recent
            .iter()
            .rev()
            .take(self.config.max_results)
            .map(|target| Item {
                title: file_stem(target),
                subtitle: "Recent".into(),
                action: Action::Open(target.clone()),
                matches: Vec::new(),
            })
            .collect()
    }

    /// Run a secondary action on a result.
    pub fn run_extra(&mut self, item: &Item, extra: Extra) -> bool {
        let Some(path) = item.icon_path() else { return false };
        self.close();

        match extra {
            Extra::OpenFolder => std::process::Command::new("explorer")
                .arg(format!("/select,{path}"))
                .spawn()
                .inspect_err(|err| tracing::error!(%err, "opening the folder failed"))
                .is_ok(),
            Extra::CopyPath => win32::set_clipboard_text(path),
        }
    }

    /// Execute an item. Returns false if the action failed.
    pub fn activate(&mut self, item: &Item, plugins: &mut PluginHost) -> bool {
        self.close();
        match &item.action {
            Action::Open(target) => {
                self.remember(target);
                win32::shell_execute(target)
            }
            Action::Command(command) => std::process::Command::new("cmd")
                .args(["/C", command])
                .spawn()
                .inspect_err(|err| tracing::error!(%err, "command failed"))
                .is_ok(),
            Action::Copy(text) => win32::set_clipboard_text(text),
            Action::Plugin(id) => plugins.run_command(id).is_ok(),
            Action::Focus(handle) => {
                win32::focus_window(*handle);
                true
            }
        }
    }

    fn remember(&mut self, target: &str) {
        self.recent.retain(|item| item != target);
        self.recent.push(target.to_owned());
        if self.recent.len() > 20 {
            self.recent.remove(0);
        }
    }

    /// Scan the Start Menu on a worker thread.
    fn index_apps(&self) {
        let apps = Arc::clone(&self.apps);
        std::thread::spawn(move || {
            let mut found = Vec::new();
            for root in start_menu_roots() {
                collect_shortcuts(&root, &mut found);
            }
            found.sort_by(|a, b| a.name.cmp(&b.name));
            found.dedup_by(|a, b| a.name == b.name);
            tracing::info!(count = found.len(), "application index built");
            *apps.write() = found;
        });
    }
}

fn window_items(query: &str, limit: usize) -> Vec<Item> {
    scored_windows(query, limit).into_iter().map(|(_, item)| item).collect()
}

/// Open windows whose title matches, as switch-to results, with their scores.
fn scored_windows(query: &str, limit: usize) -> Vec<(i32, Item)> {
    if query.is_empty() {
        return Vec::new();
    }

    let mut hits: Vec<(i32, Item)> = win32::enumerate_windows()
        .into_iter()
        .filter(|window| !window.own && !window.minimized && !window.title.is_empty())
        .filter_map(|window| {
            let (score, matches) = fuzzy::matches(query, &window.title)?;
            Some((
                score,
                Item {
                    title: window.title,
                    subtitle: format!("Switch to {}", window.process),
                    action: Action::Focus(window.handle),
                    matches,
                },
            ))
        })
        .collect();

    hits.sort_by(|a, b| b.0.cmp(&a.0));
    hits.truncate(limit);
    hits
}

fn start_menu_roots() -> Vec<PathBuf> {
    ["ProgramData", "APPDATA"]
        .iter()
        .filter_map(|var| std::env::var_os(var))
        // Joined component by component: a single "a/b/c" literal would keep
        // its forward slashes, and shell APIs such as icon extraction reject
        // those even though the file system accepts them.
        .map(|base| {
            PathBuf::from(base)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
        })
        .filter(|path| path.is_dir())
        .collect()
}

/// Shortcuts are launched via the shell, so no .lnk parsing is needed.
fn collect_shortcuts(root: &PathBuf, out: &mut Vec<App>) {
    let mut queue = vec![root.clone()];
    while let Some(dir) = queue.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        for item in read.flatten() {
            let path = item.path();
            if path.is_dir() {
                queue.push(path);
                continue;
            }
            let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
            if matches!(extension.to_ascii_lowercase().as_str(), "lnk" | "url" | "exe") {
                out.push(App { name: file_stem(&path.display().to_string()), path });
            }
        }
    }
}

fn file_stem(path: &str) -> String {
    PathBuf::from(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned())
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{value:.0}")
    } else {
        format!("{value}")
    }
}

fn url_encode(input: &str) -> String {
    input
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            b' ' => "+".to_owned(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

impl Module for Launcher {
    fn id(&self) -> ModuleId {
        ModuleId::Launcher
    }

    fn start(&mut self, config: &Config) -> Result<()> {
        self.config = config.launcher.clone();
        self.running = true;
        self.index_apps();
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.running = false;
        self.open = false;
        self.apps.write().clear();
        Ok(())
    }

    fn reload(&mut self, config: &Config) -> Result<()> {
        self.config = config.launcher.clone();
        Ok(())
    }

    fn is_running(&self) -> bool {
        self.running
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_search_needs_a_query() {
        assert!(window_items("", 5).is_empty());
    }

    /// Runs against the live desktop: searching for part of a real window title
    /// must find that window and offer to focus it.
    #[test]
    fn finds_an_open_window_by_title() {
        let open = win32::enumerate_windows();
        let Some(target) = open
            .iter()
            .find(|window| !window.own && !window.minimized && window.title.chars().count() > 4)
        else {
            eprintln!("no suitable window open; skipping");
            return;
        };

        let needle: String = target.title.chars().take(4).collect();
        let results = window_items(&needle, 10);
        println!("query {needle:?} -> {} results", results.len());

        assert!(!results.is_empty());
        assert!(results.iter().all(|item| matches!(item.action, Action::Focus(_))));
        assert!(results.iter().any(|item| item.title == target.title));
    }

    #[test]
    fn url_encoding_escapes_query_strings() {
        assert_eq!(url_encode("a b&c"), "a+b%26c");
    }
}
