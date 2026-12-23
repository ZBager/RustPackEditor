//! Images that hold many small ones, which later versions of the game cut into separate files.

use std::{collections::BTreeMap, sync::LazyLock};

use image::{RgbaImage, imageops};

const TEXTURES: &str = "assets/minecraft/textures/";

/// A part of a sheet, and the texture it became.
#[derive(Debug)]
pub struct Part {
    /// The first resource format in which the sheet had the part in this place.
    pub first: u32,
    /// Whether older sheets had something else in this place.
    pub moved: bool,
    /// The first resource format that has the part as a texture of its own.
    pub since: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub texture: String,
}

/// A sheet as it was in the game. Packs may have it in a higher resolution.
#[derive(Debug)]
pub struct Sheet {
    pub path: String,
    /// The size in the last version that had all parts in it.
    width: u32,
    height: u32,
    pub parts: Vec<Part>,
}

/// Sheets that were smaller before a format. The parts they had were in the same places.
const SMALLER_BEFORE: &[(&str, u32, (u32, u32))] = &[
    ("gui/checkbox", 6, (32, 64)),
    ("map/map_icons", 4, (32, 32)),
    ("particle/particles", 4, (128, 128)),
];

pub static SHEETS: LazyLock<Vec<Sheet>> = LazyLock::new(|| {
    let mut sheets = BTreeMap::new();
    let lines = include_str!("../sprites.txt").lines();
    for line in lines.filter(|line| !line.starts_with('#')) {
        parse_line(line, &mut sheets).expect("sprites.txt has a valid format");
    }
    sheets.into_values().collect()
});

fn parse_line(line: &'static str, sheets: &mut BTreeMap<&'static str, Sheet>) -> Option<()> {
    let words: Vec<&str> = line.split(' ').collect();
    let [first, since, sheet, numbers @ .., texture] = words.as_slice() else {
        return None;
    };
    let numbers: Vec<u32> = numbers.iter().map_while(|word| word.parse().ok()).collect();
    let [sheet_width, sheet_height, x, y, width, height] = numbers[..] else {
        return None;
    };
    let entry = sheets.entry(sheet).or_insert_with(|| Sheet {
        path: format!("{TEXTURES}{sheet}.png"),
        width: sheet_width,
        height: sheet_height,
        parts: Vec::new(),
    });
    entry.parts.push(Part {
        first: first.trim_end_matches('*').parse().ok()?,
        moved: first.ends_with('*'),
        since: since.parse().ok()?,
        x,
        y,
        width,
        height,
        texture: format!("{TEXTURES}{texture}.png"),
    });
    Some(())
}

impl Sheet {
    /// The size that the game's own sheet had when this image was made for it. `format` is
    /// what the image was made for, if that is known.
    pub fn original_size(&self, image: &RgbaImage, format: Option<u32>) -> (u32, u32) {
        let full = (self.width, self.height);
        let smaller = SMALLER_BEFORE
            .iter()
            .find(|(name, ..)| self.path == format!("{TEXTURES}{name}.png"));
        let Some((_, before, smaller)) = smaller else {
            return full;
        };
        let is_smaller = match format {
            Some(format) => format < *before,
            None => image.width() < self.width || self.has_older_layout(image, *smaller),
        };
        if is_smaller { *smaller } else { full }
    }

    /// Whether an image in the current size is a high-definition version of a smaller sheet.
    /// If no part is further to the right than before, the game left that side empty.
    fn has_older_layout(&self, image: &RgbaImage, smaller: (u32, u32)) -> bool {
        let is_left = |part: &Part| part.x + part.width <= smaller.0;
        let right = image.width() * smaller.0 / self.width;
        let mut pixels = image.enumerate_pixels();
        self.parts.iter().all(is_left) && pixels.any(|(x, _, pixel)| x >= right && pixel.0[3] > 0)
    }

    /// Whether the sheet had a part when it had this size.
    pub fn contains(&self, (width, height): (u32, u32), part: &Part) -> bool {
        part.x + part.width <= width && part.y + part.height <= height
    }

    /// Cuts a part out of a pack's version of the sheet, whose size in the game was
    /// `original`. `None` if the image has a size that doesn't fit, so that the part would
    /// start or end in the middle of a pixel, or if the sheet didn't have the part.
    pub fn cut(
        &self,
        image: &RgbaImage,
        (sheet_width, sheet_height): (u32, u32),
        part: &Part,
    ) -> Option<RgbaImage> {
        if !self.contains((sheet_width, sheet_height), part) {
            return None;
        }
        let across = |length: u32| scale(length, image.width(), sheet_width);
        let down = |length: u32| scale(length, image.height(), sheet_height);
        let (x, y) = (across(part.x)?, down(part.y)?);
        let (width, height) = (across(part.width)?, down(part.height)?);
        Some(imageops::crop_imm(image, x, y, width, height).to_image())
    }

    /// Puts the sheet for a game version together. `default` is the sheet of that version, and
    /// `parts` are the parts that the pack has.
    ///
    /// `background` is what the pack has under the sheet's name. Newer versions still use that
    /// for many screens, but without the parts. Those that the pack doesn't have as textures
    /// either come from the default sheet. `None` if there is nothing to add to the background.
    pub fn assemble(
        &self,
        default: &RgbaImage,
        background: Option<&RgbaImage>,
        parts: &[(&Part, RgbaImage)],
    ) -> Option<RgbaImage> {
        let (width, height) = default.dimensions();
        // The highest resolution of everything that goes into the sheet.
        let factors = parts.iter().map(|(part, image)| {
            let across = image.width().div_ceil(part.width);
            across.max(image.height().div_ceil(part.height))
        });
        let factor = factors
            .chain(background.map(|image| image.width().div_ceil(width)))
            .max()
            .unwrap_or(1)
            .clamp(1, LARGEST_FACTOR);

        let resize = |image: &RgbaImage, width: u32, height: u32| {
            let size = (width * factor, height * factor);
            imageops::resize(image, size.0, size.1, imageops::FilterType::Nearest)
        };
        let default = resize(default, width, height);
        let mut sheet = match background {
            Some(image) => resize(image, width, height),
            None => default.clone(),
        };
        let mut changed = false;
        for part in &self.parts {
            if !self.contains((width, height), part) {
                continue;
            }
            let (x, y) = (part.x * factor, part.y * factor);
            let crop = |image: &RgbaImage| {
                let (width, height) = (part.width * factor, part.height * factor);
                imageops::crop_imm(image, x, y, width, height).to_image()
            };
            let own = parts
                .iter()
                .find(|(other, _)| other.texture == part.texture);
            let image = match own {
                Some((_, image)) => resize(image, part.width, part.height),
                None if is_empty(&crop(&sheet)) && !is_empty(&crop(&default)) => crop(&default),
                None => continue,
            };
            imageops::replace(&mut sheet, &image, x.into(), y.into());
            changed = true;
        }
        changed.then_some(sheet)
    }
}

/// Whether nothing of an image is visible.
pub fn is_empty(image: &RgbaImage) -> bool {
    image.pixels().all(|pixel| pixel.0[3] == 0)
}

/// Keeps sheets below 8192 pixels, which every graphics card supports.
const LARGEST_FACTOR: u32 = 32;

/// Converts a length to another resolution, if it stays a whole number.
fn scale(length: u32, actual: u32, original: u32) -> Option<u32> {
    let scaled = u64::from(length) * u64::from(actual);
    let original = u64::from(original);
    if !scaled.is_multiple_of(original) {
        return None;
    }
    u32::try_from(scaled / original).ok()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use image::Rgba;

    use super::*;

    #[test]
    fn parts_lie_inside_their_sheet_and_are_listed_once() {
        let mut seen = HashSet::new();
        for sheet in SHEETS.iter() {
            for part in &sheet.parts {
                assert!(part.x + part.width <= sheet.width, "{part:?}");
                assert!(part.y + part.height <= sheet.height, "{part:?}");
                assert!(seen.insert(&part.texture), "{part:?}");
                assert!(part.first <= part.since, "{part:?}");
            }
        }
        assert!(seen.len() > 500);
    }

    #[test]
    fn cutting_and_assembling_are_opposites() {
        let sheet = SHEETS
            .iter()
            .find(|sheet| sheet.path.ends_with("gui/icons.png"))
            .unwrap();
        // Every pixel is different, in twice the original resolution.
        let image = RgbaImage::from_fn(512, 512, |x, y| {
            Rgba([x as u8, y as u8, (x / 256 + 2 * (y / 256)) as u8, 255])
        });
        let parts: Vec<_> = sheet
            .parts
            .iter()
            .map(|part| (part, sheet.cut(&image, (256, 256), part).unwrap()))
            .collect();
        let default = RgbaImage::new(256, 256);
        let assembled = sheet.assemble(&default, None, &parts).unwrap();
        assert_eq!(assembled.dimensions(), (512, 512));
        for (part, cut) in &parts {
            assert_eq!(
                &sheet.cut(&assembled, (256, 256), part).unwrap(),
                cut,
                "{part:?}"
            );
        }
        // The space between the parts stays as it is in the game.
        assert_eq!(assembled.get_pixel(511, 511).0, [0; 4]);
    }

    #[test]
    fn older_sheets_are_recognized() {
        let path = format!("{TEXTURES}particle/particles.png");
        let sheet = SHEETS.iter().find(|sheet| sheet.path == path).unwrap();
        let (small, full) = ((128, 128), (256, 256));
        let mut image = RgbaImage::new(256, 256);
        image.put_pixel(5, 5, Rgba([255; 4]));
        assert_eq!(sheet.original_size(&image, Some(3)), small);
        assert_eq!(sheet.original_size(&image, Some(4)), full);
        assert_eq!(sheet.original_size(&image, None), full);
        // Content in the space that 1.13 added means that this is an older one, enlarged.
        image.put_pixel(200, 5, Rgba([255; 4]));
        assert_eq!(sheet.original_size(&image, None), small);
        assert_eq!(sheet.original_size(&RgbaImage::new(128, 128), None), small);
    }

    #[test]
    fn sheets_with_an_odd_size_are_not_cut() {
        let sheet = &SHEETS[0];
        let image = RgbaImage::new(sheet.width + 1, sheet.height + 1);
        let size = (sheet.width, sheet.height);
        assert!(sheet.cut(&image, size, &sheet.parts[0]).is_none());
    }
}
