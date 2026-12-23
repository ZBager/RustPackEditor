//! Reading, inspecting and modifying Minecraft resource packs.
//!
//! This crate knows nothing about the user interface. [`Pack`] opens a pack from a folder or
//! an archive, [`Texture`] decodes its images, [`minecraft`] finds installed game versions,
//! [`names`] knows how the game's files were renamed over time, and [`port`] converts packs to
//! other versions.

mod error;
mod metadata;
pub mod minecraft;
pub mod names;
mod pack;
pub mod port;
mod texture;

pub use error::{Error, Result};
pub use metadata::{Format, FormatRange, PackInfo};
pub use pack::{Pack, is_safe_path};
pub use texture::{Animation, Frame, Playback, ReplacementWarning, Texture, encode_png, shrink};

pub use image::RgbaImage;
