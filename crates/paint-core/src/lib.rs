pub mod analyze;
pub mod canvas;
pub mod color;
pub mod diff;
pub mod draw;
pub mod error;
pub mod grid;
pub mod history;
pub mod palette;
pub mod project;
pub mod region;
pub mod render;

pub use canvas::{Layer, LayerId};
pub use color::Color;
pub use error::{PaintError, Result};
pub use history::{History, Snapshot};
pub use palette::{PaletteEntry, PaletteMode};
pub use project::Project;
