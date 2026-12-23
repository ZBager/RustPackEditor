//! Small previews for the grid, loaded when they first become visible.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use egui::{ColorImage, Context, TextureFilter, TextureHandle, TextureOptions};
use packcore::{Pack, RgbaImage, Texture, shrink};

/// The longest side of a thumbnail, in pixels.
pub const MAX_SIDE: u32 = 128;

/// How long to spend on loading per frame, so that scrolling stays smooth.
const BUDGET: Duration = Duration::from_millis(6);

/// How many thumbnails to keep before dropping the ones that are out of view.
const CAPACITY: usize = 4096;

/// Keeps pixel art sharp when enlarged, and smooth when shrunk.
const OPTIONS: TextureOptions = TextureOptions {
    magnification: TextureFilter::Nearest,
    minification: TextureFilter::Linear,
    ..TextureOptions::NEAREST
};

#[derive(Default)]
pub struct Thumbnails {
    loaded: HashMap<String, Entry>,
    frame: u64,
    deadline: Option<Instant>,
}

struct Entry {
    /// `None` if the file is not a readable image.
    texture: Option<TextureHandle>,
    last_used: u64,
}

pub enum Thumbnail<'a> {
    Ready(&'a TextureHandle),
    Loading,
    Broken,
}

impl Thumbnails {
    /// Must be called once per frame, before [`Thumbnails::get`].
    pub fn begin_frame(&mut self) {
        if self.loaded.len() > CAPACITY {
            self.loaded.retain(|_, entry| entry.last_used == self.frame);
        }
        self.frame += 1;
        self.deadline = None;
    }

    pub fn get(&mut self, ctx: &Context, pack: &mut Pack, path: &str) -> Thumbnail<'_> {
        if !self.loaded.contains_key(path) {
            // The clock starts at the first load, so at least one succeeds per frame.
            let deadline = *self.deadline.get_or_insert_with(|| Instant::now() + BUDGET);
            if Instant::now() >= deadline {
                ctx.request_repaint();
                return Thumbnail::Loading;
            }
            let texture = Texture::load(pack, path)
                .ok()
                .map(|texture| upload(ctx, path, texture.thumbnail(MAX_SIDE)));
            let entry = Entry {
                texture,
                last_used: self.frame,
            };
            self.loaded.insert(path.to_owned(), entry);
        }
        let entry = self.loaded.get_mut(path).expect("it was just loaded");
        entry.last_used = self.frame;
        match &entry.texture {
            Some(texture) => Thumbnail::Ready(texture),
            None => Thumbnail::Broken,
        }
    }

    /// Forgets a thumbnail because the file has changed.
    pub fn invalidate(&mut self, path: &str) {
        self.loaded.remove(path);
    }
}

/// Sends an image to the graphics card, shrinking it if the card can't handle its size.
pub fn upload(ctx: &Context, name: &str, image: RgbaImage) -> TextureHandle {
    let limit = ctx.input(|input| input.max_texture_side);
    let image = shrink(image, u32::try_from(limit).unwrap_or(u32::MAX));
    let size = [image.width() as usize, image.height() as usize];
    ctx.load_texture(
        name,
        ColorImage::from_rgba_unmultiplied(size, &image),
        OPTIONS,
    )
}
