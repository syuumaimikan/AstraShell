# AstraShell

A single-executable desktop environment for Windows 11, written in Rust. It
brings the parts of an Arch Linux / Hyprland-style setup that Windows lacks —
tiling, a scriptable status bar, a keyboard launcher, clipboard history and
desktop widgets — into one tray-resident process with a live-reloading config.

Everything is implemented natively against Win32 and egui. No existing tool is
wrapped or shelled out to.

```
AstraShell.exe
└── tray icon
    ├── Window Manager      tiling, workspaces, hotkeys
    ├── Status Bar          clock, CPU, RAM, disk, network, workspaces
    ├── Launcher            apps, files, commands, calculator, web, plugins
    ├── File Search         filename index over your folders
    ├── Clipboard           searchable, pinnable history
    ├── Desktop Widgets     draggable, shader-backed
    └── Plugins             Lua
```

## Build

Requires the MSVC Rust toolchain on Windows.

```bash
cargo build --release
```

The binary lands at `target/release/AstraShell.exe`. Run it and it goes straight
to the tray; left-click the icon (or use the menu) to open Settings.

## Where things live

On first run AstraShell writes its defaults to
`%APPDATA%\AstraShell\AstraShell\config\`:

| File | Purpose |
| --- | --- |
| `astrashell.toml` | All configuration |
| `theme.css` | CSS-like stylesheet |
| `shaders/widget.glsl` | Widget background shader |
| `plugins/example/` | Example Lua plugin |
| `logs/` | Daily rolling logs |

**Portable mode**: put an `astrashell.toml` next to `AstraShell.exe` and that
directory is used instead.

## Modules

Every feature is a module with a `start` / `stop` / `reload` lifecycle. Toggling
one from the tray or Settings takes effect immediately — the process never
restarts, and a module that fails to start is marked failed and contained rather
than taking the shell down.

### Window manager

Tiles top-level windows on a polling scan (500 ms by default). Layouts: Grid
(the default, komorebi-style near-square packing), BSP, Columns, Rows, Monocle,
Stack, Floating. Nine workspaces, switched by hiding and showing windows so they
also leave the alt-tab list.

**Workspaces belong to a display**, as they do in komorebi: every monitor keeps
its own set of nine and switching one leaves the others showing whatever they
were showing. Each monitor tiles its own workspace in its own work area.

Dragging a window to another screen **hands it over**: the display it left drops
it from its workspace and stops laying it out, and the display it arrived on
takes it into the workspace currently showing there. Unplugging a display hands its
windows to the first one left rather than losing them.

`focus_follows_mouse` focuses whatever the pointer is over;
`mouse_follows_focus` warps the pointer onto a window when the focus moves to
it — the two halves komorebi offers.

Minimized and maximized windows are handled explicitly: a maximized window is
restored before it is tiled, because `SetWindowPos` is ignored on one, and
minimized windows keep their workspace and monitor but are not tiled, so
restoring one puts it back where it was. Disabling the module puts every window
back at its original geometry, re-maximizing the ones that were maximized. Fullscreen windows are left alone
entirely — they manage their own geometry, the bar hides, and the window is
raised above every shell surface.

Default hotkeys (`global-hotkey` syntax, e.g. `Alt+KeyJ`, `Alt+Shift+Digit1`):

| Key | Action |
| --- | --- |
| `Alt+J` / `Alt+K` | Focus next / previous |
| `Alt+L` | Cycle layout |
| `Alt+F` | Toggle floating |
| `Alt+1…9` | Switch workspace |
| `Alt+Shift+1…9` | Send window to workspace |
| `Alt+.` / `Alt+,` | Send window to next / previous display |
| `Alt+Shift+J` / `K` | Swap with the next / previous window |
| `Alt+Enter` | Move the window into the master cell |

Layouts cycle in order: Grid, BSP, Columns, Rows, Monocle, Stack, Floating.

`exclude` skips windows entirely; `float_rules` keeps them visible but untiled.
Each rule matches a process name exactly *or* any part of a window title, so
`chrome.exe` and `Save As` are both valid. `focus_follows_mouse` does what it
says.

### Launcher

`Alt+Space`. Typing searches open windows, then the Start Menu index, then the
file index.
Results show the real shell icon, the matched characters highlighted in the
title, and an `Alt+1`…`Alt+9` shortcut that activates the row directly.
Prefixes pick a different provider:

| Prefix | Provider |
| --- | --- |
| *(none)* | Applications, then indexed files |
| `>` | Run a command through `cmd /C` |
| `=` | Calculator (`+ - * / % ^`, parentheses) |
| `?` | Web search |
| `:` | Plugin commands |
| `w ` | Switch to an open window |

Open windows, applications and files are scored against each other and ranked
together, so a loose match in a long window title cannot outrank an exact
application name. The selected row offers **Open folder** and **Copy path**.

### File search

A directory walk into an in-memory index built on a worker thread; searching
never blocks the UI. Defaults to your user profile, capped at 400 000 entries.
Swapping this for an NTFS USN journal reader later means replacing one function.

### Clipboard

`Alt+V`. `Alt+1`…`Alt+9` picks an entry directly. Text history is polled through
the Win32 clipboard sequence number, so no listener window is needed. Picking an entry pastes it straight into the window
you came from — the shell remembers which window had the focus, restores it and
sends Ctrl+V — so it behaves like Clibor rather than only filling the clipboard.
Turn that off with `paste_on_select = false`. Entries can be pinned; unpinned ones are trimmed to
`max_history`. Stored as JSON next to the config.

### Status bar

A bar on every display, with three zones like YASB: `left`, `center` and
`right`, each an ordered list of widget ids. Available ids are `layout`, `workspaces`, `active_window`, `windows`,
`clock`, `cpu`, `ram`, `disk`, `network`, `volume`, `battery`, `media`, or any
plugin widget id.

```toml
[bar]
left   = ["layout", "workspaces", "active_window"]
center = ["clock"]
right  = ["media", "cpu", "ram", "disk", "network", "volume", "battery"]
```

Each item is a rounded chip; workspace pills are clickable and switch workspace.

**Panels.** Some chips drop a panel below the bar when clicked. Click the same
chip again, or press `Esc`, to dismiss it.

| Chip | Panel |
| --- | --- |
| `clock` | Month calendar with today highlighted |
| `volume` | Master volume plus a slider and mute button per application |
| `disk` | Usage bar per drive, with used / total |
| `cpu`, `ram` | CPU, memory and window counts |

The volume panel is a real per-application mixer built on WASAPI audio sessions,
so moving a slider changes that application's volume immediately.

`media` reads the Windows media session (SMTC): album art, track and artist, plus
previous / play-pause / next controls. Artwork is fetched and decoded on a worker
thread and only re-decoded when the track changes.

Consecutive system readouts share one rounded pill, so `cpu`, `ram`, `disk` and
`network` read as a single group rather than four separate chips.

The bar reserves its strip from every monitor's work area, so tiled windows never
sit underneath it. **Maximizing** is contained the same way: a window that
maximizes would otherwise cover the bar and bury its own title bar buttons, so it
is restored and sized to the usable area instead — full width, top edge just
below the bar. It is marked non-activatable and re-asserts its own geometry
each frame, so it cannot take focus or be dragged out of place.

### Desktop widgets

`clock`, `cpu`, `ram`, `sysinfo`, `notes`, plus any plugin-registered widget.
Each is a borderless always-on-bottom window; drag it and the position is saved.

### Desktop

Settings → Desktop changes Windows itself, with no config files and no scripting:

- **Wallpaper** — five modes. `Image` points at a file; `Solid` and `Gradient`
  render a PNG from colours you pick and apply that; `Slideshow` rotates through
  a folder on a timer; `Off` leaves the background alone.
- **Taskbar** — hide the Windows taskbar so AstraShell's bar replaces it. It is
  always restored when AstraShell exits, so you cannot get stranded without one.
- **Desktop icons** — save the current arrangement, restore it later, or pack the
  icons into a grid. Arranging saves the old layout first, so it is undoable.
- **Presets** — save the entire configuration under a name and switch between
  whole desktop setups in one click.

Icon positions are read and written through the desktop `SysListView32`, which
means allocating a buffer inside Explorer with `VirtualAllocEx`. Only icon
coordinates and names are touched.

### Widget builder

Widgets can be *designed* rather than coded. A design is a TOML file in
`widgets/`: a canvas, a list of shape parts, an optional keyframe timeline, and
**wiring** that drives a property straight from a live value.

```toml
name = "Analog Clock"
width = 260.0
height = 260.0

[[parts]]
name = "SecHand"
shape = "rect"          # rect | ellipse | arc | text
x = 129.0
y = 45.0
width = 2.0
height = 92.0
color = "#f38ba8"
wire = { source = "seconds", target = "rotation", from = 0.0, to = 360.0 }
```

Sources: `hours`, `minutes`, `seconds`, `cpu`, `memory`, `battery`, `toggle`.
Targets: `rotation`, `x`, `y`, `width`, `height`, `opacity`. A wired property
needs no animation — the second hand above sweeps because it is bound to the
clock, not because someone keyed it.

For movement that is not driven by data, each part takes keyframes:

```toml
[[parts.keyframes]]
at_ms = 0
x = 15.0

[[parts.keyframes]]
at_ms = 320
x = 155.0
```

`behavior = "toggle"` makes a click flip the `toggle` source, which is how the
bundled switch design animates its knob.

### DesktopForge Hub

Designs are built in a window of their own — Settings → Widget Builder → **Open
DesktopForge Hub**, the tray menu, or `AstraShell.exe --hub`. It has three pages:

| Page | What it does |
| --- | --- |
| Widget | Live preview, parts list, and every property of the selected part |
| Timeline | A track per part; scrub the playhead and press `+KF` to key the current pose, click a mark to delete it |
| Wiring | A node view: sources on the left, parts on the right. Click a source, then a part, to connect them; the wire is drawn between the two |

Changes are written straight back to the design file, and saving a design from
any editor hot-reloads it.

Three designs ship as examples: `analog-clock`, `toggle` and `cpu-meter`. Place
one by choosing it as a widget kind.

Rendering is deliberately plain: parts are resolved to numbers once per frame
and painted directly into egui — no scene graph, no scripting engine, no
textures.

### Custom widgets

The `custom` widget kind takes a template string instead of code:

```
CPU {cpu}%  RAM {ram}%  ·  {time}
```

Placeholders: `{cpu}`, `{ram}`, `{workspace}`, `{windows}`, `{window}`, `{time}`,
`{date}`. For anything beyond substitution, write a Lua plugin widget.

## Theming

`theme.css` is a small CSS subset — flat rules, `property: value` declarations,
`#rgb` / `#rrggbbaa` / `rgba()` colors. Save the file and the shell re-parses and
repaints; no restart.

```css
.status-bar {
    height: 32px;
    background: #181825ee;
    backdrop-blur: true;
}

.window {
    gap: 8px;        /* overrides the config's tiling gaps */
    outer-gap: 8px;
}
```

Selectors: `.shell`, `.status-bar`, `.launcher`, `.widget`, `.window`.

## Plugins

Lua, via `mlua`. A plugin is a directory under `plugins/` with a manifest and an
entry script. Permissions are declared up front and enforced at registration.

```toml
# plugins/example/plugin.toml
name = "example"
version = "0.1.0"
entry = "main.lua"
permissions = ["widget", "command"]
```

```lua
astra.register_command("hello", "Say hello", function()
    astra.log("hello from Lua")
end)

astra.register_widget("load", "System load", function()
    local s = astra.state()
    return string.format("CPU %.0f%% | RAM %.0f%%", s.cpu, s.memory)
end)
```

Commands appear in the launcher under `:`. Widgets can be placed on the bar or
the desktop by their qualified id (`example.load`). A plugin that throws is
logged and disabled; the shell keeps running. Saving any file under `plugins/`
reloads them all.

## Hot reload

A file watcher on the data directory maps changes to targeted reloads:

| Changed | Effect |
| --- | --- |
| `astrashell.toml` | Config re-read, modules reloaded, hotkeys rebound |
| `*.css` | Stylesheet re-parsed and repainted |
| `shaders/*.glsl` | Shader program dropped and recompiled next frame |
| `plugins/**` | Lua state rebuilt |

A shader that fails to compile logs its error and falls back to flat fill.

## Architecture

```
astra-core          no UI, no Win32
├── config          typed TOML sections
├── module          lifecycle trait + ids
├── registry        config + observed module status
├── event           in-process publish/subscribe bus
├── state           shared snapshot (CPU, workspace, active window)
├── theme           CSS-subset parser
└── watcher         file changes → events

astra-shell
├── win32           window enumeration, DWM, clipboard, hotkey targets
├── features/       the seven modules
├── gpu/            DWM effects, hot-reloading GLSL
├── ui/             settings window and the borderless surfaces
└── app             owns the modules, drives their lifecycle, hosts the UI
```

One process, one event loop. The settings window is egui's root viewport; the
bar, launcher, clipboard popup and each widget are immediate viewports created
only while their module runs.

## Running it daily

- **Single instance.** A second copy exits immediately rather than putting a
  second bar on every screen and fighting over the hotkeys.
- **Start with Windows.** Settings → Desktop registers the current executable
  under `HKCU\...\CurrentVersion\Run`, so a portable copy registers itself.

## Renderer

AstraShell renders with **wgpu on Vulkan**. Two notes on why:

- wgpu's D3D12 backend pulls `gpu-allocator` 0.28, which is built against an
  incompatible `windows` crate version and does not compile, so the Vulkan
  backend is selected explicitly.
- The OpenGL backend could not produce a transparent window on this driver, so
  translucent surfaces did not work. Vulkan does, and the swapchain is cleared
  fully transparent, which is what makes the blurred bar and widgets possible.

Shaders are WGSL. A fullscreen vertex stage and a uniform block (`u.time`,
`u.width`, `u.height`) are prepended automatically, so a widget shader is just a
fragment entry point.

## Not implemented

DesktopForge also ships a vector scene editor (shapes, pen tool, bezier handles),
a keyframe timeline, window-open animations for other applications, and video
wallpapers. None of those are implemented here — each is a substantial subsystem
in its own right rather than a missing switch, and the timeline is listed as
under development by DesktopForge itself.

## Shell windows

The desktop, the taskbar and their helper windows (`Progman`, `WorkerW`,
`Shell_TrayWnd`, …) are recognised by window class and excluded from management
entirely. Without that, clicking the wallpaper looks like focusing a fullscreen
window: the bar hides and the desktop is raised over everything else.

## Known limitations

- On some WGL drivers eframe reports *"Cannot create transparent window"* and the
  bar, launcher and widgets render opaque. They remain fully functional; the
  theme's background color is used instead of true transparency.
- Backdrop blur and rounded corners use `DWMWA_SYSTEMBACKDROP_TYPE`, which needs
  Windows 11 22H2 or newer. Older builds ignore it.
- Locale changes apply to the settings UI immediately, but the tray menu is
  rebuilt only at startup.

## License

MIT.
