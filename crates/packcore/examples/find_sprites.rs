//! Finds out where the game's small images were cut out of older sheets, for `src/sprites.txt`.
//!
//! Takes game jars from oldest to newest. The last one is the first version with the small
//! images. If one of them appears somewhere inside an image of the version before, pixel by
//! pixel, it was cut out there. The other jars show since when the sheets had each part.
//!
//! `cargo run --release --example find_sprites -- [--art programmer_art.zip] older.jar... new.jar`
//!
//! Prints `first since sheet width height x y w h sprite` for each. From the format `first` on,
//! the part was in the sheet, with a `*` if there was something else in its place before. From
//! `since` on, it is an image of its own. Then come, and then, as comments, the
//! new images that weren't found, or that were found in several places and need a rule in this file.

use std::{collections::BTreeMap, path::Path, thread};

use image::imageops;
use packcore::{Pack, RgbaImage, Texture, minecraft::InstalledVersion};

type Textures = BTreeMap<String, RgbaImage>;

/// Which sheet a group of small images comes from, if several sheets had the same image. Each
/// screen of the game used its own one.
const SHEETS: &[(&str, &str)] = &[
    ("gui/sprites/boss_bar/", "gui/bars"),
    (
        "gui/sprites/container/creative_inventory/",
        "gui/container/creative_inventory/tabs",
    ),
    ("gui/sprites/container/slot", "gui/container/stats_icons"),
    ("gui/sprites/hud/", "gui/icons"),
    ("gui/sprites/icon/ping_", "gui/icons"),
    ("gui/sprites/recipe_book/button", "gui/recipe_button"),
    ("gui/sprites/server_list/", "gui/server_selection"),
    ("gui/sprites/statistics/", "gui/container/stats_icons"),
    ("gui/sprites/transferable_list/", "gui/resource_packs"),
    ("gui/sprites/widget/button", "gui/widgets"),
    ("gui/sprites/widget/slider", "gui/slider"),
    ("gui/sprites/world_list/", "gui/world_selection"),
    ("particle/", "particle/particles"),
];

/// Where to cut, if a sheet had the same image several times. These are the places that the
/// game drew from.
const POSITIONS: &[(&str, u32, u32)] = &[
    ("gui/sprites/container/horse/chest_slots", 0, 166),
    ("gui/sprites/hud/armor_full", 34, 9),
    ("gui/sprites/hud/heart/container", 16, 0),
    ("gui/sprites/hud/heart/container_blinking", 25, 0),
    ("gui/sprites/hud/heart/container_hardcore", 16, 45),
    ("gui/sprites/hud/heart/container_hardcore_blinking", 25, 45),
    ("gui/sprites/hud/heart/vehicle_container", 52, 9),
    ("gui/sprites/recipe_book/slot_many_uncraftable", 54, 231),
    ("gui/sprites/recipe_book/slot_uncraftable", 54, 206),
    ("gui/sprites/world_list/error", 96, 0),
    ("gui/sprites/world_list/join", 0, 0),
    ("gui/sprites/world_list/join_highlighted", 0, 32),
    ("gui/sprites/world_list/warning", 64, 0),
    ("painting/back", 192, 0),
    ("particle/splash_0", 24, 8),
];

/// Parts that sheets had something else in place of, up to this format. The others changed only
/// in style, which was decided by looking at how similar they are.
const LAYOUT_CHANGES: &[(&str, u32)] = &[
    ("gui/sprites/container/creative_inventory/tab_", 12),
    ("gui/sprites/container/inventory/effect_background_small", 8),
    ("gui/sprites/gamemode_switcher/", 7),
    ("gui/sprites/toast/right_click", 7),
    ("gui/sprites/toast/social_interactions", 6),
    ("map/decorations/", 4),
];

/// Exceptions from the changes above.
const UNCHANGED: &[&str] = &[
    "map/decorations/blue_marker",
    "map/decorations/frame",
    "map/decorations/player",
    "map/decorations/red_marker",
];

/// Images that were moved by a pixel or two when they were cut out, so that they can't be
/// found, or are found in the wrong place. The numbers are from the code of 1.13.2.
const MOVED: &[(&str, &str, u32, u32)] = &[
    ("particle/drip_fall", "particle/particles", 0, 56),
    ("particle/drip_hang", "particle/particles", 8, 56),
    ("particle/drip_land", "particle/particles", 16, 56),
];

/// Numbered images that lie next to each other: the number and position of the first one.
const ROWS: &[(&str, u32, u32, u32)] = &[
    (
        "gui/sprites/container/creative_inventory/tab_top_unselected_",
        1,
        0,
        0,
    ),
    (
        "gui/sprites/container/creative_inventory/tab_top_selected_",
        1,
        0,
        32,
    ),
    (
        "gui/sprites/container/creative_inventory/tab_bottom_unselected_",
        1,
        0,
        64,
    ),
    (
        "gui/sprites/container/creative_inventory/tab_bottom_selected_",
        1,
        0,
        96,
    ),
    ("particle/generic_", 0, 0, 0),
    ("particle/spell_", 0, 0, 72),
    ("particle/spark_", 0, 0, 80),
    ("particle/glitter_", 0, 0, 88),
];

/// Where a tab of the advancement screen was: the first, one in between, or the last.
fn advancement_tab(name: &str, width: u32) -> Option<(u32, u32)> {
    let (side, rest) = name
        .strip_prefix("gui/sprites/advancements/tab_")?
        .split_once('_')?;
    let start = match side {
        "left" => 0,
        "right" => 96,
        _ => return None,
    };
    let step = match rest.split('_').next()? {
        "top" => 0,
        "middle" => 1,
        _ => 2,
    };
    let y = if rest.ends_with("selected") { 92 } else { 64 };
    Some((start + step * width, y))
}

/// Decides where a small image was cut out, if it appears in several places.
fn choose<'a>(
    name: &str,
    width: u32,
    mut places: Vec<Place<'a>>,
) -> Result<Place<'a>, Vec<Place<'a>>> {
    // Every screen had its own sheet, often with the same name as the folder is called now.
    let folder = name
        .strip_prefix("gui/sprites/")
        .and_then(|name| name.rsplit_once('/'))
        .map(|(folder, _)| format!("gui/{folder}"));
    let rule = SHEETS.iter().find(|(start, _)| name.starts_with(start));
    let sheet = [folder.as_deref(), rule.map(|(_, sheet)| *sheet)]
        .into_iter()
        .flatten()
        .find(|sheet| places.iter().any(|place| place.sheet == *sheet));
    if let Some(sheet) = sheet {
        places.retain(|place| place.sheet == sheet);
    }

    let position = POSITIONS.iter().find(|(other, ..)| *other == name);
    let row = ROWS.iter().find_map(|(start, first, x, y)| {
        let number: u32 = name.strip_prefix(start)?.parse().ok()?;
        Some((x + (number - first) * width, *y))
    });
    let position = position
        .map(|(_, x, y)| (*x, *y))
        .or(row)
        .or_else(|| advancement_tab(name, width));
    // The background of a boss bar is above its progress. The connection bars were in the sheet
    // twice, and the game drew the lower ones.
    let is_ping = ["/ping_", "/unreachable", "/incompatible"]
        .iter()
        .any(|part| name.contains(part));
    let is_notch = name.contains("/notched_");
    if let Some(position) = position {
        places.retain(|place| (place.x, place.y) == position);
    } else if is_ping || (is_notch && name.ends_with("_progress")) {
        let lowest = places.iter().map(|place| place.y).max();
        places.retain(|place| Some(place.y) == lowest);
    } else if is_notch {
        let highest = places.iter().map(|place| place.y).min();
        places.retain(|place| Some(place.y) == highest);
    }
    places.sort();
    places.dedup();
    match places.len() {
        1 => Ok(places.remove(0)),
        _ => Err(places),
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Place<'a> {
    sheet: &'a str,
    x: u32,
    y: u32,
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let art = args.iter().position(|arg| arg == "--art").map(|position| {
        args.remove(position);
        load(&args.remove(position))
    });
    let art = art.unwrap_or_default();
    let [older @ .., old, new] = args.as_slice() else {
        panic!("expected at least two game jars");
    };
    let format = format_of(new);
    let older: Vec<(u32, Textures)> = older
        .iter()
        .rev()
        .map(|jar| (format_of(jar), load(jar)))
        .collect();
    let old_format = format_of(old);
    let (old, new) = (load(old), load(new));

    // Sheets are images that are gone, or that lost some of their contents.
    let sheets: Vec<(&String, &RgbaImage)> = old
        .iter()
        .filter(|(name, image)| new.get(*name) != Some(image))
        .filter(|(name, _)| {
            let other = ["block", "item", "font/"];
            !other.iter().any(|start| name.starts_with(start))
        })
        .collect();
    let sprites: Vec<&String> = new
        .keys()
        .filter(|name| !old.contains_key(*name))
        .filter(|name| !name.starts_with("block/") && !name.starts_with("item/"))
        .collect();

    let threads = thread::available_parallelism().map_or(4, |count| count.get().min(8));
    let results: Vec<(&String, Vec<Place>)> = thread::scope(|scope| {
        let work = sprites.chunks(sprites.len().div_ceil(threads).max(1));
        let running: Vec<_> = work
            .map(|names| {
                scope.spawn(|| {
                    let find_all = |name: &&'_ String| {
                        let images = [new.get(*name), art.get(*name)].into_iter().flatten();
                        images
                            .flat_map(|sprite| find(sprite, &sheets))
                            .collect::<Vec<_>>()
                    };
                    names
                        .iter()
                        .map(|name| (*name, find_all(name)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        running
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect()
    });

    let mut open_questions = Vec::new();
    for (name, places) in results {
        let size = new[name].dimensions();
        let moved = MOVED.iter().find(|(other, ..)| other == name);
        let choice = match moved {
            Some((_, sheet, x, y)) => Ok(Place {
                sheet,
                x: *x,
                y: *y,
            }),
            None => choose(name, size.0, places),
        };
        match choice {
            Ok(Place { sheet, x, y }) => {
                let (width, height) = old[sheet].dimensions();
                let has_part = |textures: &Textures| {
                    textures.get(sheet).is_some_and(|image| {
                        let part = imageops::crop_imm(image, x, y, size.0, size.1).to_image();
                        part.dimensions() == size && part.pixels().any(|pixel| pixel.0[3] > 0)
                    })
                };
                let first = older
                    .iter()
                    .take_while(|(_, textures)| has_part(textures))
                    .last()
                    .map_or(old_format, |(format, _)| *format);
                let changed = LAYOUT_CHANGES
                    .iter()
                    .find(|(start, _)| name.starts_with(start))
                    .filter(|_| !UNCHANGED.contains(&name.as_str()));
                let first = changed.map_or(first, |(_, format)| first.max(*format));
                let mark = if changed.is_some() { "*" } else { "" };
                println!(
                    "{first}{mark} {format} {sheet} {width} {height} {x} {y} {} {} {name}",
                    size.0, size.1
                );
            }
            Err(places) if places.is_empty() => {
                open_questions.push(format!("# not found: {name} {}x{}", size.0, size.1));
            }
            Err(places) => open_questions.push(format!("# undecided: {name} {places:?}")),
        }
    }
    open_questions
        .iter()
        .for_each(|question| println!("{question}"));
}

fn format_of(jar: &str) -> u32 {
    let name = Path::new(jar).file_stem().unwrap().to_str().unwrap();
    let version = InstalledVersion {
        name: name.replace("minecraft-", "").replace("-client", ""),
        launcher: "",
        jar: jar.into(),
    };
    version
        .resource_format()
        .expect("the jar has a format")
        .major
}

fn load(path: &str) -> Textures {
    let mut pack = Pack::open(path).unwrap_or_else(|error| panic!("{error}"));
    let paths: Vec<String> = pack.textures().map(str::to_owned).collect();
    let mut textures = Textures::new();
    for path in paths {
        let name = path
            .strip_prefix("assets/minecraft/textures/")
            .and_then(|name| name.strip_suffix(".png"));
        if let Some(name) = name
            && let Ok(texture) = Texture::load(&mut pack, &path)
        {
            let mut image = texture.image;
            for pixel in image.pixels_mut().filter(|pixel| pixel.0[3] == 0) {
                pixel.0 = [0; 4];
            }
            textures.insert(name.to_owned(), image);
        }
    }
    textures
}

/// All places where an image appears inside one of the sheets.
fn find<'a>(sprite: &RgbaImage, sheets: &[(&'a String, &RgbaImage)]) -> Vec<Place<'a>> {
    let mut places = Vec::new();
    // Comparing a visible pixel first rules out nearly every position at once.
    let Some((probe_x, probe_y, probe)) = sprite
        .enumerate_pixels()
        .find(|(_, _, pixel)| pixel.0[3] > 0)
    else {
        return places;
    };
    let (width, height) = sprite.dimensions();
    for (name, sheet) in sheets {
        if sheet.width() < width || sheet.height() < height || sheet.dimensions() == (width, height)
        {
            continue;
        }
        for y in 0..=sheet.height() - height {
            for x in 0..=sheet.width() - width {
                if sheet.get_pixel(x + probe_x, y + probe_y) == probe
                    && sprite
                        .enumerate_pixels()
                        .all(|(dx, dy, pixel)| sheet.get_pixel(x + dx, y + dy) == pixel)
                {
                    places.push(Place { sheet: name, x, y });
                }
            }
        }
    }
    places
}
