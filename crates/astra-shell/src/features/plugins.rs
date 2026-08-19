//! Lua plugin host.
//!
//! One Lua state runs every plugin. Plugins register commands and widgets
//! through the `astra` global; the host only ever exposes that table, never its
//! internals, so the API can stay stable while the shell changes underneath.
//!
//! A failing plugin is disabled and logged — it never takes the shell down.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{anyhow, Context, Result};
use astra_core::config::PluginsConfig;
use astra_core::{Config, Event, EventBus, Module, ModuleId, State};
use mlua::{Lua, Table};
use serde::Deserialize;

const COMMAND_REGISTRY: &str = "astra.commands";
const WIDGET_REGISTRY: &str = "astra.widgets";

#[derive(Debug, Clone, Deserialize)]
struct Manifest {
    name: String,
    #[serde(default)]
    version: String,
    entry: String,
    #[serde(default)]
    permissions: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PluginInfo {
    pub name: String,
    pub version: String,
    pub path: PathBuf,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CommandInfo {
    pub id: String,
    pub title: String,
    pub plugin: String,
}

#[derive(Debug, Clone)]
pub struct WidgetInfo {
    /// Fully qualified as `<plugin>.<id>`, which is what the bar and desktop
    /// widget config refer to.
    pub id: String,
    pub title: String,
}

/// Registrations collected while Lua files execute.
#[derive(Default)]
struct Registrations {
    commands: Vec<CommandInfo>,
    widgets: Vec<WidgetInfo>,
}

pub struct PluginHost {
    running: bool,
    config: PluginsConfig,
    dir: PathBuf,
    bus: EventBus,
    state: State,
    lua: Option<Lua>,
    registrations: Rc<RefCell<Registrations>>,
    plugins: Vec<PluginInfo>,
}

impl PluginHost {
    pub fn new(bus: EventBus, state: State, config: &Config, data_dir: &Path) -> Self {
        Self {
            running: false,
            config: config.plugins.clone(),
            dir: data_dir.join("plugins"),
            bus,
            state,
            lua: None,
            registrations: Rc::new(RefCell::new(Registrations::default())),
            plugins: Vec::new(),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn plugins(&self) -> &[PluginInfo] {
        &self.plugins
    }

    pub fn commands(&self) -> Vec<CommandInfo> {
        self.registrations.borrow().commands.clone()
    }

    pub fn widgets(&self) -> Vec<WidgetInfo> {
        self.registrations.borrow().widgets.clone()
    }

    /// Tear down and rebuild the Lua state. Used on start and on hot reload.
    pub fn reload_all(&mut self) {
        self.lua = None;
        self.registrations.borrow_mut().commands.clear();
        self.registrations.borrow_mut().widgets.clear();
        self.plugins.clear();

        if !self.running {
            return;
        }

        let lua = match self.build_runtime() {
            Ok(lua) => lua,
            Err(err) => {
                tracing::error!(error = %err, "lua runtime unavailable; plugins disabled");
                return;
            }
        };

        for directory in discover(&self.dir) {
            let info = self.load_plugin(&lua, &directory);
            if let Some(error) = &info.error {
                tracing::error!(plugin = %info.name, %error, "plugin failed to load");
            } else {
                tracing::info!(plugin = %info.name, "plugin loaded");
                self.bus.publish(Event::PluginLoaded(info.name.clone()));
            }
            self.plugins.push(info);
        }

        self.lua = Some(lua);
    }

    /// Install the `astra` global. Everything a plugin can do goes through here.
    fn build_runtime(&self) -> mlua::Result<Lua> {
        let lua = Lua::new();
        lua.set_named_registry_value(COMMAND_REGISTRY, lua.create_table()?)?;
        lua.set_named_registry_value(WIDGET_REGISTRY, lua.create_table()?)?;

        let astra = lua.create_table()?;

        let registrations = Rc::clone(&self.registrations);
        astra.set(
            "register_command",
            lua.create_function(move |lua, (id, title, callback): (String, String, mlua::Function)| {
                let owner = current_plugin(lua)?;
                require_permission(lua, "command")?;
                let table: Table = lua.named_registry_value(COMMAND_REGISTRY)?;
                let key = format!("{owner}.{id}");
                table.set(key.clone(), callback)?;
                registrations.borrow_mut().commands.push(CommandInfo {
                    id: key,
                    title,
                    plugin: owner,
                });
                Ok(())
            })?,
        )?;

        let registrations = Rc::clone(&self.registrations);
        astra.set(
            "register_widget",
            lua.create_function(move |lua, (id, title, callback): (String, String, mlua::Function)| {
                let owner = current_plugin(lua)?;
                require_permission(lua, "widget")?;
                let table: Table = lua.named_registry_value(WIDGET_REGISTRY)?;
                let key = format!("{owner}.{id}");
                table.set(key.clone(), callback)?;
                registrations.borrow_mut().widgets.push(WidgetInfo { id: key, title });
                Ok(())
            })?,
        )?;

        astra.set(
            "log",
            lua.create_function(|lua, message: String| {
                let owner = current_plugin(lua).unwrap_or_default();
                tracing::info!(plugin = %owner, "{message}");
                Ok(())
            })?,
        )?;

        let state = self.state.clone();
        astra.set(
            "state",
            lua.create_function(move |lua, ()| {
                let snapshot = state.read();
                let table = lua.create_table()?;
                table.set("cpu", snapshot.cpu_percent)?;
                table.set("memory", snapshot.memory_percent)?;
                table.set("workspace", snapshot.active_workspace + 1)?;
                table.set("windows", snapshot.managed_windows)?;
                table.set("active_window", snapshot.active_window_title.clone())?;
                Ok(table)
            })?,
        )?;

        lua.globals().set("astra", astra)?;
        Ok(lua)
    }

    fn load_plugin(&self, lua: &Lua, directory: &Path) -> PluginInfo {
        let mut info = PluginInfo {
            name: directory.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            version: String::new(),
            path: directory.to_path_buf(),
            error: None,
        };

        match self.try_load(lua, directory) {
            Ok(manifest) => {
                info.name = manifest.name;
                info.version = manifest.version;
            }
            Err(err) => info.error = Some(format!("{err:#}")),
        }
        info
    }

    fn try_load(&self, lua: &Lua, directory: &Path) -> Result<Manifest> {
        let manifest_path = directory.join("plugin.toml");
        let text = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("reading {}", manifest_path.display()))?;
        let manifest: Manifest = toml::from_str(&text).context("parsing plugin.toml")?;

        if self.config.disabled.iter().any(|name| *name == manifest.name) {
            return Err(anyhow!("disabled in configuration"));
        }

        let entry = directory.join(&manifest.entry);
        let source = std::fs::read_to_string(&entry)
            .with_context(|| format!("reading {}", entry.display()))?;

        // The current plugin's identity and grants drive permission checks.
        set_context(lua, Some((&manifest.name, &manifest.permissions)))
            .map_err(lua_error)
            .context("preparing plugin context")?;

        let result = lua
            .load(&source)
            .set_name(entry.display().to_string())
            .exec()
            .map_err(lua_error)
            .with_context(|| format!("executing {}", entry.display()));

        set_context(lua, None).ok();
        result?;
        Ok(manifest)
    }

    pub fn run_command(&mut self, id: &str) -> Result<()> {
        let Some(lua) = &self.lua else { return Err(anyhow!("plugin host not running")) };
        let table: Table = lua.named_registry_value(COMMAND_REGISTRY).map_err(lua_error)?;
        let callback: mlua::Function = table.get(id).map_err(lua_error)?;

        callback.call::<()>(()).map_err(|err| {
            tracing::error!(command = id, error = %err, "plugin command failed");
            anyhow!("{err}")
        })
    }

    /// Render a plugin widget to text. Errors become the displayed value so a
    /// broken widget is visible without breaking the bar.
    pub fn widget_text(&self, id: &str) -> Option<String> {
        let lua = self.lua.as_ref()?;
        let table: Table = lua.named_registry_value(WIDGET_REGISTRY).ok()?;
        let callback: mlua::Function = table.get(id).ok()?;
        match callback.call::<String>(()) {
            Ok(text) => Some(text),
            Err(err) => Some(format!("!{err}")),
        }
    }
}

/// Identity and grants of the plugin currently being loaded.
fn set_context(lua: &Lua, context: Option<(&str, &[String])>) -> mlua::Result<()> {
    match context {
        Some((name, permissions)) => {
            lua.globals().set("__astra_plugin", name)?;
            lua.globals().set("__astra_permissions", permissions.to_vec())
        }
        None => {
            lua.globals().set("__astra_plugin", mlua::Nil)?;
            lua.globals().set("__astra_permissions", mlua::Nil)
        }
    }
}

/// `mlua::Error` is neither `Send` nor `Sync`, so flatten it to a message.
fn lua_error(err: mlua::Error) -> anyhow::Error {
    anyhow!("{err}")
}

fn current_plugin(lua: &Lua) -> mlua::Result<String> {
    lua.globals().get::<String>("__astra_plugin")
}

fn require_permission(lua: &Lua, permission: &str) -> mlua::Result<()> {
    let granted: Vec<String> = lua.globals().get("__astra_permissions").unwrap_or_default();
    if granted.iter().any(|p| p == permission) {
        return Ok(());
    }
    Err(mlua::Error::runtime(format!("missing '{permission}' permission in plugin.toml")))
}

fn discover(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<PathBuf> =
        read.flatten().map(|e| e.path()).filter(|p| p.join("plugin.toml").is_file()).collect();
    found.sort();
    found
}

impl Module for PluginHost {
    fn id(&self) -> ModuleId {
        ModuleId::Plugins
    }

    fn start(&mut self, config: &Config) -> Result<()> {
        self.config = config.plugins.clone();
        std::fs::create_dir_all(&self.dir).ok();
        self.running = true;
        self.reload_all();
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        for plugin in &self.plugins {
            self.bus.publish(Event::PluginUnloaded(plugin.name.clone()));
        }
        self.running = false;
        self.lua = None;
        self.plugins.clear();
        self.registrations.borrow_mut().commands.clear();
        self.registrations.borrow_mut().widgets.clear();
        Ok(())
    }

    fn reload(&mut self, config: &Config) -> Result<()> {
        self.config = config.plugins.clone();
        self.reload_all();
        Ok(())
    }

    fn is_running(&self) -> bool {
        self.running
    }
}
