use std::collections::HashMap;

use anyhow::{Context, Result};
use astra_core::{ModuleId, Registry};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::i18n::{t, Locale};

/// A user action requested through the tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    OpenSettings,
    OpenHub,
    ToggleModule(ModuleId),
    ReloadConfig,
    Restart,
    Exit,
}

pub struct Tray {
    _icon: TrayIcon,
    checks: HashMap<MenuId, (ModuleId, CheckMenuItem)>,
    open_id: MenuId,
    hub_id: MenuId,
    reload_id: MenuId,
    restart_id: MenuId,
    exit_id: MenuId,
}

impl Tray {
    /// Must be built on the thread running the platform event loop.
    pub fn new(locale: Locale, registry: &Registry) -> Result<Self> {
        let menu = Menu::new();

        let open = MenuItem::new(t(locale, "tray.open_settings"), true, None);
        let hub = MenuItem::new(t(locale, "hub.open"), true, None);
        menu.append(&open).context("tray menu")?;
        menu.append(&hub).context("tray menu")?;
        menu.append(&PredefinedMenuItem::separator()).context("tray menu")?;

        let mut checks = HashMap::new();
        for id in ModuleId::ALL {
            let item =
                CheckMenuItem::new(t(locale, id.key()), true, registry.config().is_enabled(id), None);
            menu.append(&item).context("tray menu")?;
            checks.insert(item.id().clone(), (id, item));
        }

        menu.append(&PredefinedMenuItem::separator()).context("tray menu")?;
        let reload = MenuItem::new(t(locale, "tray.reload_config"), true, None);
        let restart = MenuItem::new(t(locale, "tray.restart"), true, None);
        let exit = MenuItem::new(t(locale, "tray.exit"), true, None);
        menu.append(&reload).context("tray menu")?;
        menu.append(&restart).context("tray menu")?;
        menu.append(&exit).context("tray menu")?;

        let icon = TrayIconBuilder::new()
            .with_tooltip(t(locale, "app.name"))
            .with_icon(app_icon()?)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()
            .context("creating tray icon")?;

        Ok(Self {
            _icon: icon,
            checks,
            open_id: open.id().clone(),
            hub_id: hub.id().clone(),
            reload_id: reload.id().clone(),
            restart_id: restart.id().clone(),
            exit_id: exit.id().clone(),
        })
    }

    /// Drain pending tray and menu events into commands.
    pub fn poll(&self) -> Vec<TrayCommand> {
        let mut commands = Vec::new();

        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click { button, button_state, .. } = event {
                if button == MouseButton::Left && button_state == MouseButtonState::Up {
                    commands.push(TrayCommand::OpenSettings);
                }
            }
        }

        while let Ok(event) = MenuEvent::receiver().try_recv() {
            let id = &event.id;
            let command = if *id == self.open_id {
                Some(TrayCommand::OpenSettings)
            } else if *id == self.hub_id {
                Some(TrayCommand::OpenHub)
            } else if *id == self.reload_id {
                Some(TrayCommand::ReloadConfig)
            } else if *id == self.restart_id {
                Some(TrayCommand::Restart)
            } else if *id == self.exit_id {
                Some(TrayCommand::Exit)
            } else {
                self.checks.get(id).map(|(module, _)| TrayCommand::ToggleModule(*module))
            };
            commands.extend(command);
        }

        commands
    }

    /// Mirror the authoritative module state back into the checkboxes.
    pub fn sync(&self, registry: &Registry) {
        for (module, item) in self.checks.values() {
            let running = registry.config().is_enabled(*module);
            if item.is_checked() != running {
                item.set_checked(running);
            }
        }
    }
}

/// Procedural 32x32 icon: a rounded teal tile, so no external asset is needed.
fn app_icon() -> Result<Icon> {
    const SIZE: u32 = 32;
    const RADIUS: f32 = 7.0;

    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let dx = (RADIUS - fx).max(fx - (SIZE as f32 - RADIUS)).max(0.0);
            let dy = (RADIUS - fy).max(fy - (SIZE as f32 - RADIUS)).max(0.0);
            let alpha = if (dx * dx + dy * dy).sqrt() <= RADIUS { 255 } else { 0 };
            let shade = 1.0 - fy / SIZE as f32 * 0.45;
            rgba.extend_from_slice(&[
                (0x2c as f32 * shade) as u8,
                (0xd6 as f32 * shade) as u8,
                (0xc4 as f32 * shade) as u8,
                alpha,
            ]);
        }
    }
    Icon::from_rgba(rgba, SIZE, SIZE).context("building tray icon")
}
