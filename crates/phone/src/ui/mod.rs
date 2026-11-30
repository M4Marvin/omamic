//! The app's core: every piece of app state, the screen logic and the view
//! models, in Rust, in an Elm shape. The Kotlin shell renders view models and
//! executes effects; see `docs/ui-core.md`.
mod core;
mod effect;
mod event;
mod model;
mod update;
mod usb;
mod voice;
mod view;
#[cfg(test)]
mod soak;

pub use core::*;
// Link re-exports with the model types.
pub use effect::*;
pub use event::*;
pub use model::*;
pub use usb::*;
pub use voice::*;
pub use view::*;
