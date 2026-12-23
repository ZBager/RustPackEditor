//! The patterns of banners and shields.
//!
//! Until 1.14, they were white where the pattern is and black elsewhere. Since 1.15, they are
//! transparent where the pattern isn't, and have the colors of the cloth below it.

use image::{Rgba, RgbaImage, imageops};

/// The first resource format with transparent patterns.
pub const TRANSPARENT_PATTERNS: u32 = 5;

/// The folders of the patterns, and what the cloth below them was called at first.
pub const PATTERNS: [(&str, &str); 2] = [
    (
        "assets/minecraft/textures/entity/banner/",
        "assets/minecraft/textures/entity/banner_base.png",
    ),
    (
        "assets/minecraft/textures/entity/shield/",
        "assets/minecraft/textures/entity/shield_base.png",
    ),
];

/// Whether a pattern is black and white. Packs don't always fit the version they are made for.
pub fn is_mask(image: &RgbaImage) -> bool {
    let mut visible = image.pixels().filter(|pixel| pixel.0[3] > 0).peekable();
    let is_white = |pixel: &Rgba<u8>| pixel.0[..3] == [255; 3];
    visible.peek().is_some()
        && (visible.clone().any(|pixel| pixel.0[0] < 32) || visible.all(is_white))
}

/// Makes a transparent pattern from a black and white one.
pub fn from_mask(mask: &RgbaImage, cloth: &RgbaImage) -> RgbaImage {
    let cloth = resized(cloth, mask);
    RgbaImage::from_fn(mask.width(), mask.height(), |x, y| {
        let ([strength, _, _, alpha], [red, green, blue, _]) =
            (mask.get_pixel(x, y).0, cloth.get_pixel(x, y).0);
        match alpha > 0 && strength > 0 {
            true => Rgba([red, green, blue, strength]),
            false => Rgba([0; 4]),
        }
    })
}

/// The opposite of [`from_mask`]. `area` is a pattern of the older version, which is black where
/// the cloth has no pattern, but transparent around it.
pub fn to_mask(pattern: &RgbaImage, area: &RgbaImage) -> RgbaImage {
    let area = resized(area, pattern);
    RgbaImage::from_fn(pattern.width(), pattern.height(), |x, y| {
        let strength = pattern.get_pixel(x, y).0[3];
        match area.get_pixel(x, y).0[3] > 0 {
            true => Rgba([strength, strength, strength, 255]),
            false => Rgba([0; 4]),
        }
    })
}

fn resized(image: &RgbaImage, like: &RgbaImage) -> RgbaImage {
    let filter = imageops::FilterType::Nearest;
    imageops::resize(image, like.width(), like.height(), filter)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_become_transparent_and_back() {
        let shades = [[255, 255], [128, 255], [0, 255], [90, 0]];
        let mask = RgbaImage::from_fn(4, 2, |x, _| {
            let [shade, alpha] = shades[x as usize];
            Rgba([shade, shade, shade, alpha])
        });
        let cloth = RgbaImage::from_pixel(2, 1, Rgba([210, 220, 230, 255]));
        assert!(is_mask(&mask));
        let pattern = from_mask(&mask, &cloth);
        assert!(!is_mask(&pattern));
        let expected = [[210, 220, 230, 255], [210, 220, 230, 128], [0; 4], [0; 4]];
        for (x, expected) in (0..).zip(expected) {
            assert_eq!(pattern.get_pixel(x, 1).0, expected);
        }

        let back = to_mask(&pattern, &mask);
        for x in 0..3 {
            assert_eq!(back.get_pixel(x, 0), mask.get_pixel(x, 0));
        }
        assert_eq!(back.get_pixel(3, 0).0, [0; 4]);
    }

    #[test]
    fn tells_apart_the_kinds_of_patterns() {
        let image =
            |colors: [[u8; 4]; 2]| RgbaImage::from_fn(2, 1, |x, _| Rgba(colors[x as usize]));
        assert!(is_mask(&image([[255; 4], [0, 0, 0, 255]])));
        assert!(is_mask(&image([[255; 4], [0; 4]])));
        assert!(!is_mask(&image([[230, 230, 230, 255], [0; 4]])));
        assert!(!is_mask(&image([[0; 4], [0; 4]])));
    }
}
