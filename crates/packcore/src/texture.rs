use std::{fmt, io::Cursor};

use image::{ImageFormat, RgbaImage, imageops};
use serde_json::Value;

use crate::{Pack, Result, metadata::parse_json};

/// The length of a game tick. Animation timings are given in ticks.
const TICKS_PER_SECOND: f64 = 20.0;

/// A decoded image with the metadata from its `.mcmeta` file.
#[derive(Debug, Clone)]
pub struct Texture {
    pub image: RgbaImage,
    pub metadata: Option<Value>,
    pub animation: Option<Animation>,
    /// Why the game would reject the metadata, if it would.
    pub problem: Option<String>,
}

/// A texture whose image is a grid of frames, usually one column wide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Animation {
    pub frame_width: u32,
    pub frame_height: u32,
    pub columns: u32,
    pub rows: u32,
    /// The frames in playing order. Never empty.
    pub frames: Vec<Frame>,
    /// Whether the game blends each frame into the next one.
    pub interpolate: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// The position in the grid, counted row by row.
    pub index: u32,
    pub ticks: u32,
}

/// What an animation shows at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playback {
    /// Positions in [`Animation::frames`].
    pub current: usize,
    pub next: usize,
    /// How far the current frame has played, from 0 to 1.
    pub progress: f32,
}

/// Something about a replacement image that probably isn't intended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplacementWarning {
    AspectRatio { old: (u32, u32), new: (u32, u32) },
    FrameCount { old: u32, new: u32 },
    Metadata(String),
}

impl Texture {
    /// Loads an image and its metadata from a pack, including unsaved changes.
    pub fn load(pack: &mut Pack, path: &str) -> Result<Self> {
        let image = pack.read(path)?;
        let metadata = Self::read_metadata(pack, path)?;
        Self::decode(&image, metadata.as_deref())
    }

    /// Reads the `.mcmeta` file that belongs to an image.
    pub fn read_metadata(pack: &mut Pack, path: &str) -> Result<Option<Vec<u8>>> {
        let path = format!("{path}.mcmeta");
        pack.contains(&path).then(|| pack.read(&path)).transpose()
    }

    /// Decodes a PNG file. Broken metadata is reported in [`Texture::problem`], so that the
    /// image itself can still be shown.
    pub fn decode(png: &[u8], metadata: Option<&[u8]>) -> Result<Self> {
        let image = image::load_from_memory_with_format(png, ImageFormat::Png)?.into_rgba8();
        let mut texture = Self {
            image,
            metadata: None,
            animation: None,
            problem: None,
        };
        match metadata.map(parse_json).transpose() {
            Ok(metadata) => texture.metadata = metadata,
            Err(error) => texture.problem = Some(error.to_string()),
        }
        if let Some(animation) = texture
            .metadata
            .as_ref()
            .and_then(|json| json.get("animation"))
        {
            match Animation::parse(animation, texture.image.dimensions()) {
                Ok(animation) => texture.animation = Some(animation),
                Err(problem) => texture.problem = Some(problem),
            }
        }
        Ok(texture)
    }

    /// The image, or its first frame if it is animated, shrunk to fit a square of `max` pixels.
    pub fn thumbnail(&self, max: u32) -> RgbaImage {
        let first = match &self.animation {
            Some(animation) => {
                let (x, y) = animation.frame_origin(animation.frames[0].index);
                let (width, height) = (animation.frame_width, animation.frame_height);
                imageops::crop_imm(&self.image, x, y, width, height).to_image()
            }
            None => self.image.clone(),
        };
        shrink(first, max)
    }

    /// Compares a replacement with the texture it replaces. A different resolution is fine,
    /// since that is how high-definition packs work.
    pub fn replacement_warnings(&self, new: &Self) -> Vec<ReplacementWarning> {
        let mut warnings = Vec::new();
        let (old_size, new_size) = (self.image.dimensions(), new.image.dimensions());
        let ratio = |a: (u32, u32), b: (u32, u32)| u64::from(a.0) * u64::from(b.1);
        if ratio(old_size, new_size) != ratio(new_size, old_size) {
            warnings.push(ReplacementWarning::AspectRatio {
                old: old_size,
                new: new_size,
            });
        }
        if let (Some(old), Some(new)) = (&self.animation, &new.animation) {
            let (old, new) = (old.columns * old.rows, new.columns * new.rows);
            if old != new {
                warnings.push(ReplacementWarning::FrameCount { old, new });
            }
        }
        if let Some(problem) = &new.problem {
            warnings.push(ReplacementWarning::Metadata(problem.clone()));
        }
        warnings
    }
}

/// Writes an image as a PNG file.
pub fn encode_png(image: &RgbaImage) -> Result<Vec<u8>> {
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png)?;
    Ok(png.into_inner())
}

/// Shrinks an image to fit a square of `max` pixels. Smaller images are returned unchanged.
pub fn shrink(image: RgbaImage, max: u32) -> RgbaImage {
    let (width, height) = image.dimensions();
    let longest = width.max(height);
    if longest <= max {
        return image;
    }
    let scale = |side: u32| ((u64::from(side) * u64::from(max) / u64::from(longest)) as u32).max(1);
    imageops::thumbnail(&image, scale(width), scale(height))
}

impl Animation {
    /// Interprets the `animation` section the way the game does.
    fn parse(json: &Value, (width, height): (u32, u32)) -> Result<Self, String> {
        let number = |json: &Value, key: &str| match json.get(key) {
            None => Ok(None),
            Some(value) => match value.as_u64().and_then(|value| u32::try_from(value).ok()) {
                Some(value) if value > 0 => Ok(Some(value)),
                _ => Err(format!("animation {key} must be a whole number above zero")),
            },
        };

        let (frame_width, frame_height) = match (number(json, "width")?, number(json, "height")?) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, height),
            (None, Some(h)) => (width, h),
            (None, None) => (width.min(height), width.min(height)),
        };
        if !width.is_multiple_of(frame_width) || !height.is_multiple_of(frame_height) {
            return Err(format!(
                "the image is {width}×{height}, which can't be divided into {frame_width}×{frame_height} frames"
            ));
        }
        let (columns, rows) = (width / frame_width, height / frame_height);
        let count = columns * rows;

        let default_ticks = number(json, "frametime")?.unwrap_or(1);
        let frames = match json.get("frames").and_then(Value::as_array) {
            None => (0..count)
                .map(|index| Frame {
                    index,
                    ticks: default_ticks,
                })
                .collect(),
            Some(list) => {
                let mut frames = Vec::with_capacity(list.len());
                for entry in list {
                    let (index, ticks) = match entry {
                        Value::Object(_) => (&entry["index"], number(entry, "time")?),
                        _ => (entry, None),
                    };
                    let index = index.as_u64().ok_or("animation frames must be numbers")?;
                    // The game ignores frames that the image doesn't have.
                    if let Ok(index) = u32::try_from(index)
                        && index < count
                    {
                        frames.push(Frame {
                            index,
                            ticks: ticks.unwrap_or(default_ticks),
                        });
                    }
                }
                frames
            }
        };
        if frames.is_empty() {
            return Err("the animation has no frames that exist in the image".to_owned());
        }

        Ok(Self {
            frame_width,
            frame_height,
            columns,
            rows,
            frames,
            interpolate: json
                .get("interpolate")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }

    /// The top left pixel of a frame, by its position in the grid.
    pub fn frame_origin(&self, index: u32) -> (u32, u32) {
        (
            index % self.columns * self.frame_width,
            index / self.columns * self.frame_height,
        )
    }

    /// How long one loop takes, in seconds.
    pub fn duration(&self) -> f64 {
        self.total_ticks() as f64 / TICKS_PER_SECOND
    }

    /// The moment a frame starts, in seconds, by its position in [`Animation::frames`].
    pub fn start_of(&self, frame: usize) -> f64 {
        let ticks: u64 = self.frames[..frame]
            .iter()
            .map(|frame| u64::from(frame.ticks))
            .sum();
        ticks as f64 / TICKS_PER_SECOND
    }

    /// What is shown after `seconds` of looping.
    pub fn at(&self, seconds: f64) -> Playback {
        let mut tick = (seconds * TICKS_PER_SECOND).rem_euclid(self.total_ticks() as f64);
        for (current, frame) in self.frames.iter().enumerate() {
            let length = f64::from(frame.ticks);
            if tick < length {
                return self.playback(current, (tick / length) as f32);
            }
            tick -= length;
        }
        // Only reachable through rounding at the very end of the loop.
        self.playback(self.frames.len() - 1, 1.0)
    }

    fn playback(&self, current: usize, progress: f32) -> Playback {
        Playback {
            current,
            next: (current + 1) % self.frames.len(),
            progress,
        }
    }

    fn total_ticks(&self) -> u64 {
        self.frames.iter().map(|frame| u64::from(frame.ticks)).sum()
    }
}

impl fmt::Display for ReplacementWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AspectRatio { old, new } => write!(
                f,
                "The shape is different: the original is {}×{}, the new image is {}×{}.",
                old.0, old.1, new.0, new.1
            ),
            Self::FrameCount { old, new } => {
                write!(
                    f,
                    "The original has {old} animation frames, the new image has {new}."
                )
            }
            Self::Metadata(problem) => write!(f, "The game may not load this: {problem}."),
        }
    }
}
