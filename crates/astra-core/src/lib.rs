//! AstraShell core runtime: configuration, module lifecycle, events, shared
//! state, theming and hot-reload plumbing. Contains no UI and no Win32 code.

pub mod config;
pub mod design;
pub mod interaction;
pub mod event;
pub mod logging;
pub mod module;
pub mod paths;
pub mod registry;
pub mod state;
pub mod theme;
pub mod watcher;

pub use config::{Config, Layout};
pub use design::WidgetDesign;
pub use event::{Event, EventBus};
pub use module::{Module, ModuleId, ModuleStatus};
pub use registry::Registry;
pub use state::{SharedState, State};
pub use theme::StyleSheet;
pub use watcher::Watcher;
