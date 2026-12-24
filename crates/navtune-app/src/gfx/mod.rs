//! Drawing: a small immediate-mode canvas on Metal, with text from Core Text.

mod atlas;
pub mod canvas;
pub mod gpu;
pub mod image;
mod text;

pub use canvas::{Canvas, FontSpec, TextAlign, VAlign};
pub use gpu::Gpu;
