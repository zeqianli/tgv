pub mod bindings;
pub mod colors;
pub mod command;
pub mod error;
pub mod jumps;
pub mod keyboard;
pub mod keys;
pub mod layout;
mod macros;
pub mod menu;
pub mod message;
pub mod popup;
pub mod prepare;
pub mod search;
pub mod session;
pub mod settings;
pub mod suggestions;
pub mod viewer;
pub mod viewport;

pub use error::Error;

pub mod prelude {
    pub use crate::{
        keyboard::{InputMode, KeyboardState},
        layout::{AreaType, TrackOrder},
        message::Action,
        viewer::{Effect, Scene, Viewer},
        viewport::{ColumnScale, PixelScale, Scale, Viewport},
    };
}
