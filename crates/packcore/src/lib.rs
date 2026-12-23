//! Reading, inspecting and modifying Minecraft resource packs.
//!
//! This crate knows nothing about the user interface. [`Pack`] opens a pack from a folder or
//! an archive, [`Texture`] decodes its images, and [`minecraft`] finds installed game versions.

mod error;
mod metadata;
pub mod minecraft;
mod pack;
mod texture;

pub use error::{Error, Result};
pub use metadata::{Format, FormatRange, PackInfo};
pub use pack::Pack;
pub use texture::{Animation, Frame, Playback, ReplacementWarning, Texture, shrink};

pub use image::RgbaImage;
