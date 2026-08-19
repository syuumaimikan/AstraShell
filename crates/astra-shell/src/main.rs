// Release builds run without a console; logs go to the log file instead.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod calc;
mod features;
mod fuzzy;
mod gpu;
mod hotkeys;
mod i18n;
mod tray;
mod ui;
mod win32;

use anyhow::{Context, Result};
use astra_core::{config::Config, logging, paths, EventBus, Registry, State};
use eframe::egui;

use crate::app::Shell;
use crate::i18n::Locale;
use crate::tray::Tray;

fn main() -> Result<()> {
    let data_dir = paths::data_dir();
    let _guard = logging::init(&paths::log_dir());

    // A second copy would put a second bar on every screen and fight over the
    // same hotkeys, so refuse to start one.
    let Some(_instance) = win32::claim_single_instance() else {
        tracing::warn!("AstraShell is already running");
        return Ok(());
    };

    let config_path = paths::config_path();
    let config = Config::load_or_create(&config_path)?;
    let locale = Locale::from_tag(&config.general.locale);
    install_assets(&data_dir, &config);

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        config = %config_path.display(),
        "AstraShell starting"
    );

    // Shell APIs (icon extraction, ShellExecute) need an initialized apartment
    // on the thread that calls them, which is the UI thread.
    unsafe {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    // `AstraShell.exe --hub` goes straight to the builder, which is handy when
    // a shortcut should open it rather than the tray.
    let open_hub = std::env::args().any(|argument| argument == "--hub");

    let bus = EventBus::new();
    let state = State::new();
    let registry = Registry::new(config, config_path, bus.clone());

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(i18n::t(locale, "settings.title"))
            .with_inner_size([720.0, 620.0])
            .with_min_inner_size([520.0, 400.0])
            // The root viewport's flags decide the GL pixel format for every
            // viewport, so request alpha here or the bar and widgets cannot be
            // transparent.
            .with_transparent(true)
            .with_visible(false),
        ..Default::default()
    };

    eframe::run_native(
        "AstraShell",
        options,
        Box::new(move |cc| {
            // Custom shader pipelines must target the same format the renderer
            // uses, so it is captured here rather than assumed.
            let format = cc
                .wgpu_render_state
                .as_ref()
                .map(|state| state.target_format)
                .unwrap_or(egui_wgpu::wgpu::TextureFormat::Bgra8Unorm);

            // The tray must be created on the thread running the event loop.
            let tray = Tray::new(locale, &registry)?;
            let mut shell = Shell::new(registry, bus, state, tray, locale, data_dir, format);
            shell.hub_open = open_hub;
            Ok(Box::new(shell) as Box<dyn eframe::App>)
        }),
    )
    .map_err(|err| anyhow::anyhow!("{err}"))
    .context("running AstraShell")
}

/// Write the default theme, shader and example plugin on first run so the data
/// directory is immediately explorable. Existing files are never overwritten.
fn install_assets(data_dir: &std::path::Path, config: &Config) {
    let write_once = |path: std::path::PathBuf, contents: &str| {
        if path.exists() {
            return;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        if let Err(err) = std::fs::write(&path, contents) {
            tracing::warn!(path = %path.display(), %err, "could not install default asset");
        }
    };

    write_once(data_dir.join(&config.general.theme), astra_core::theme::DEFAULT_CSS);
    write_once(
        data_dir.join("shaders").join("widget.wgsl"),
        include_str!("../assets/widget.wgsl"),
    );
    for (name, contents) in [
        ("analog-clock.toml", include_str!("../assets/designs/analog-clock.toml")),
        ("toggle.toml", include_str!("../assets/designs/toggle.toml")),
        ("cpu-meter.toml", include_str!("../assets/designs/cpu-meter.toml")),
        ("hover-card.toml", include_str!("../assets/designs/hover-card.toml")),
    ] {
        write_once(data_dir.join("widgets").join(name), contents);
    }

    write_once(
        data_dir.join("plugins/example/plugin.toml"),
        include_str!("../assets/example_plugin/plugin.toml"),
    );
    write_once(
        data_dir.join("plugins/example/main.lua"),
        include_str!("../assets/example_plugin/main.lua"),
    );
}
