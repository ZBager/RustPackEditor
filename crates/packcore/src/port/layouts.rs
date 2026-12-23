//! Textures that the game took apart and put together in another way.

use std::sync::LazyLock;

use image::{RgbaImage, imageops};

use super::blocks::expand;

const TEXTURES: &str = "assets/minecraft/textures/";

/// How the pieces of a texture are arranged in another one that replaced it.
#[derive(Debug)]
pub struct Layout {
    /// The first resource format in which it is the new way.
    pub since: u32,
    pub old: Pattern,
    pub new: Pattern,
    old_size: (u32, u32),
    new_size: (u32, u32),
    pieces: Vec<Piece>,
}

/// A path that may have a part which is different for each color or kind of wood.
#[derive(Debug, PartialEq, Eq)]
pub struct Pattern(String);

#[derive(Debug, Clone)]
struct Piece {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    turn: Turn,
    new_x: u32,
    new_y: u32,
}

/// Clockwise, except for the one that is upside down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    None,
    Quarter,
    Half,
    ThreeQuarters,
    Flip,
}

pub static LAYOUTS: LazyLock<Vec<Layout>> = LazyLock::new(|| {
    let mut layouts: Vec<Layout> = Vec::new();
    // Those that the next pieces are for.
    let mut start = 0;
    let is_content = |line: &&str| !line.is_empty() && !line.starts_with('#');
    for line in include_str!("../layouts.txt").lines().filter(is_content) {
        let is_valid = if line.starts_with(' ') {
            parse_piece(line).map(|piece| {
                for layout in &mut layouts[start..] {
                    layout.pieces.push(piece.clone());
                }
            })
        } else {
            if layouts.last().is_some_and(|last| !last.pieces.is_empty()) {
                start = layouts.len();
            }
            let new: Option<Vec<Layout>> =
                expand(line).iter().map(|line| parse_layout(line)).collect();
            new.map(|new| layouts.extend(new))
        };
        is_valid.unwrap_or_else(|| panic!("{line} is not a valid layout"));
    }
    layouts
});

fn parse_layout(line: &str) -> Option<Layout> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let number = |index: usize| words.get(index)?.parse::<u32>().ok();
    Some(Layout {
        since: number(0)?,
        old: Pattern(format!("{TEXTURES}{}.png", words.get(1)?)),
        old_size: (number(2)?, number(3)?),
        new: Pattern(format!("{TEXTURES}{}.png", words.get(4)?)),
        new_size: (number(5)?, number(6)?),
        pieces: Vec::new(),
    })
}

fn parse_piece(line: &str) -> Option<Piece> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let number = |index: usize| words.get(index)?.parse::<u32>().ok();
    let turn = match *words.get(4)? {
        "0" => Turn::None,
        "90" => Turn::Quarter,
        "180" => Turn::Half,
        "270" => Turn::ThreeQuarters,
        "flip" => Turn::Flip,
        _ => return None,
    };
    Some(Piece {
        x: number(0)?,
        y: number(1)?,
        width: number(2)?,
        height: number(3)?,
        turn,
        new_x: number(5)?,
        new_y: number(6)?,
    })
}

impl Pattern {
    /// The different part of a path that fits the pattern, which is empty if there is none.
    pub fn variant<'a>(&self, path: &'a str) -> Option<&'a str> {
        let Some((start, end)) = self.0.split_once('*') else {
            return (self.0 == path).then_some("");
        };
        let variant = path.strip_prefix(start)?.strip_suffix(end)?;
        (!variant.contains('/')).then_some(variant)
    }

    pub fn path(&self, variant: &str) -> String {
        self.0.replace('*', variant)
    }
}

impl Turn {
    fn apply(self, image: &RgbaImage) -> RgbaImage {
        match self {
            Self::None => image.clone(),
            Self::Quarter => imageops::rotate90(image),
            Self::Half => imageops::rotate180(image),
            Self::ThreeQuarters => imageops::rotate270(image),
            Self::Flip => imageops::flip_vertical(image),
        }
    }

    fn back(self) -> Self {
        match self {
            Self::Quarter => Self::ThreeQuarters,
            Self::ThreeQuarters => Self::Quarter,
            other => other,
        }
    }
}

impl Layout {
    /// Makes the new texture from an old one. `None` if that has a size that doesn't fit.
    pub fn convert(&self, old: &RgbaImage) -> Option<RgbaImage> {
        let factor = factor(old, self.old_size)?;
        let mut new = RgbaImage::new(self.new_size.0 * factor, self.new_size.1 * factor);
        for piece in &self.pieces {
            let [x, y, width, height] =
                [piece.x, piece.y, piece.width, piece.height].map(|length| length * factor);
            let part = imageops::crop_imm(old, x, y, width, height).to_image();
            let (x, y) = (piece.new_x * factor, piece.new_y * factor);
            imageops::replace(&mut new, &piece.turn.apply(&part), x.into(), y.into());
        }
        Some(new)
    }

    /// How much larger an image is than the new texture in the game. `None` if it doesn't fit.
    pub fn factor(&self, new: &RgbaImage) -> Option<u32> {
        factor(new, self.new_size)
    }

    /// Puts the pieces of a new texture back into an old one. `None` if a size doesn't fit.
    pub fn restore(&self, new: &RgbaImage, old: &mut RgbaImage) -> Option<()> {
        let factor = factor(old, self.old_size)?;
        self.factor(new)?;
        let (width, height) = (self.new_size.0 * factor, self.new_size.1 * factor);
        let new = imageops::resize(new, width, height, imageops::FilterType::Nearest);
        for piece in &self.pieces {
            let (width, height) = match piece.turn {
                Turn::Quarter | Turn::ThreeQuarters => (piece.height, piece.width),
                _ => (piece.width, piece.height),
            };
            let [x, y, width, height] =
                [piece.new_x, piece.new_y, width, height].map(|length| length * factor);
            let part = imageops::crop_imm(&new, x, y, width, height).to_image();
            let (x, y) = (piece.x * factor, piece.y * factor);
            imageops::replace(old, &piece.turn.back().apply(&part), x.into(), y.into());
        }
        Some(())
    }
}

fn factor(image: &RgbaImage, (width, height): (u32, u32)) -> Option<u32> {
    let factor = image.width() / width;
    let fits = factor > 0 && image.dimensions() == (width * factor, height * factor);
    fits.then_some(factor)
}

/// The image with the tabs of the creative inventory. 1.19.3 made them narrower to fit a seventh
/// one into each row.
pub const TABS: &str = "assets/minecraft/textures/gui/container/creative_inventory/tabs.png";
/// The first resource format with the narrower tabs.
pub const NARROW_TABS: u32 = 12;

const SHEET: (u32, u32) = (256, 256);
const ROWS: u32 = 4;
const ROW_HEIGHT: u32 = 32;
const WIDE: u32 = 28;
const NARROW: u32 = 26;
/// The columns of pixels that the wide tabs have more follow after this many others.
const KEPT: u32 = 23;
/// For each narrow tab, the wide one that it is made from. The first and the last one look
/// different, because they are at the edges of the window.
const WIDE_TABS: [u32; 7] = [0, 1, 2, 3, 4, 4, 5];
/// For each wide tab, the narrow one that it is made from.
const NARROW_TABS_FOR: [u32; 6] = [0, 1, 2, 3, 4, 6];

/// Whether an image has the wide tabs from before 1.19.3. `None` if that isn't clear.
pub fn has_wide_tabs(image: &RgbaImage) -> Option<bool> {
    let factor = factor(image, SHEET)?;
    // The tabs in the middle look the same, so an image repeats itself after each of them.
    let difference = |tab: u32| {
        let (start, end) = (tab * factor, tab * 4 * factor);
        let rows = (0..ROWS * ROW_HEIGHT * factor).step_by(factor as usize);
        let points = rows.flat_map(|y| (start..end).map(move |x| (x, y)));
        points
            .map(|(x, y)| {
                let (a, b) = (image.get_pixel(x, y), image.get_pixel(x + tab * factor, y));
                let channels = a.0.iter().zip(b.0);
                channels.map(|(a, b)| u64::from(a.abs_diff(b))).sum::<u64>()
            })
            .sum::<u64>()
            / u64::from(end - start)
    };
    let (wide, narrow) = (difference(WIDE), difference(NARROW));
    if wide * 2 < narrow {
        Some(true)
    } else if narrow * 2 < wide {
        Some(false)
    } else {
        None
    }
}

/// Converts the tabs from before 1.19.3. `None` if the image has a size that doesn't fit.
pub fn narrow_tabs(image: &RgbaImage) -> Option<RgbaImage> {
    let factor = factor(image, SHEET)?;
    let mut new = without_tabs(image, factor);
    for row in 0..ROWS {
        for (tab, wide) in (0..).zip(WIDE_TABS) {
            let mut copy = |from: u32, to: u32, width: u32| {
                let (from, to) = (wide * WIDE + from, tab * NARROW + to);
                copy_columns(image, &mut new, factor, row, (from, to, width));
            };
            copy(0, 0, KEPT);
            copy(KEPT + WIDE - NARROW, KEPT, NARROW - KEPT);
        }
    }
    Some(new)
}

/// The opposite of [`narrow_tabs`].
pub fn widen_tabs(image: &RgbaImage) -> Option<RgbaImage> {
    let factor = factor(image, SHEET)?;
    let mut new = without_tabs(image, factor);
    for row in 0..ROWS {
        for (tab, narrow) in (0..).zip(NARROW_TABS_FOR) {
            let mut copy = |from: u32, to: u32, width: u32| {
                let (from, to) = (narrow * NARROW + from, tab * WIDE + to);
                copy_columns(image, &mut new, factor, row, (from, to, width));
            };
            copy(0, 0, KEPT);
            for column in KEPT..KEPT + WIDE - NARROW {
                copy(KEPT - 1, column, 1);
            }
            copy(KEPT, KEPT + WIDE - NARROW, NARROW - KEPT);
        }
    }
    Some(new)
}

/// Copies some columns of a row of tabs. The numbers are the old and the new x, and the width.
fn copy_columns(
    from: &RgbaImage,
    to: &mut RgbaImage,
    factor: u32,
    row: u32,
    columns: (u32, u32, u32),
) {
    let (old_x, new_x, width) = columns;
    let y = row * ROW_HEIGHT * factor;
    let size = (width * factor, ROW_HEIGHT * factor);
    let part = imageops::crop_imm(from, old_x * factor, y, size.0, size.1).to_image();
    imageops::replace(to, &part, (new_x * factor).into(), y.into());
}

/// The rest of the image, which has the scroll bar.
fn without_tabs(image: &RgbaImage, factor: u32) -> RgbaImage {
    let mut image = image.clone();
    let width = (7 * NARROW).max(6 * WIDE) * factor;
    let empty = RgbaImage::new(width, ROWS * ROW_HEIGHT * factor);
    imageops::replace(&mut image, &empty, 0, 0);
    image
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    /// An image in which every pixel is different.
    fn unique(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, y| {
            Rgba([x as u8, y as u8, (x / 256 + 2 * (y / 256)) as u8, 255])
        })
    }

    #[test]
    fn pieces_lie_inside_the_textures_and_do_not_overlap() {
        assert!(LAYOUTS.len() >= 27);
        for layout in LAYOUTS.iter() {
            let old = unique(layout.old_size.0, layout.old_size.1);
            let new = layout.convert(&old).unwrap();
            let visible = new.pixels().filter(|pixel| pixel.0[3] > 0).count();
            let pieces = layout.pieces.iter();
            let area: u32 = pieces.map(|piece| piece.width * piece.height).sum();
            assert_eq!(visible, area as usize, "{layout:?}");
            for piece in &layout.pieces {
                assert!(piece.x + piece.width <= layout.old_size.0, "{piece:?}");
                assert!(piece.y + piece.height <= layout.old_size.1, "{piece:?}");
            }
        }
    }

    #[test]
    fn restoring_is_the_opposite_of_converting() {
        for layout in LAYOUTS.iter() {
            let old = unique(layout.old_size.0 * 2, layout.old_size.1 * 2);
            let new = layout.convert(&old).unwrap();
            let mut restored = old.clone();
            layout.restore(&new, &mut restored).unwrap();
            assert_eq!(restored, old, "{layout:?}");
            let mut empty = RgbaImage::new(old.width(), old.height());
            layout.restore(&new, &mut empty).unwrap();
            assert_eq!(layout.convert(&empty).unwrap(), new, "{layout:?}");
        }
    }

    #[test]
    fn images_with_another_shape_are_left_alone() {
        let layout = &LAYOUTS[0];
        for (width, height) in [(64, 32), (63, 63), (32, 32), (128, 64)] {
            assert!(layout.convert(&RgbaImage::new(width, height)).is_none());
        }
        assert!(narrow_tabs(&RgbaImage::new(256, 128)).is_none());
    }

    #[test]
    fn patterns_find_the_part_that_differs() {
        let beds = Pattern("entity/bed/*.png".to_owned());
        assert_eq!(beds.variant("entity/bed/red.png"), Some("red"));
        assert_eq!(beds.variant("entity/bed/old/red.png"), None);
        assert_eq!(beds.variant("entity/cow/red.png"), None);
        assert_eq!(beds.path("red"), "entity/bed/red.png");
        let shared = Pattern("block/bed_down.png".to_owned());
        assert_eq!(shared.variant("block/bed_down.png"), Some(""));
        assert_eq!(shared.path("red"), "block/bed_down.png");
    }

    #[test]
    fn tabs_become_narrower_and_wider() {
        // Tabs with borders on both sides, like the ones in the game.
        let draw = |tab: u32, count: u32| {
            RgbaImage::from_fn(512, 512, |x, y| {
                let (x, y) = (x / 2, y / 2);
                match (x % tab, y < 128 && x < tab * count) {
                    (_, false) => Rgba([0; 4]),
                    (0, _) => Rgba([255; 4]),
                    (column, _) if column == tab - 1 => Rgba([0, 0, 0, 255]),
                    _ => Rgba([100, 100, 100, 255]),
                }
            })
        };
        let (wide, narrow) = (draw(28, 6), draw(26, 7));
        assert_eq!(has_wide_tabs(&wide), Some(true));
        assert_eq!(has_wide_tabs(&narrow), Some(false));
        assert_eq!(has_wide_tabs(&RgbaImage::new(256, 256)), None);
        assert_eq!(narrow_tabs(&wide).unwrap(), narrow);
        assert_eq!(widen_tabs(&narrow).unwrap(), wide);

        // What isn't a tab stays where it is.
        let mut sheet = wide;
        sheet.put_pixel(470, 5, Rgba([1, 2, 3, 255]));
        assert_eq!(narrow_tabs(&sheet).unwrap().get_pixel(470, 5).0[0], 1);
    }
}
