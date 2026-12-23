//! The user interface of RustPackEditor.

mod app;
mod canvas;
mod details;
mod dialogs;
mod editing;
mod editors;
mod grid;
mod porting;
mod session;
mod thumbnails;
mod tree;

pub use app::{App, Setup};
pub use editors::Editor;

/// Names the folder in which the app keeps its data.
pub const APP_ID: &str = "rustpackeditor";
