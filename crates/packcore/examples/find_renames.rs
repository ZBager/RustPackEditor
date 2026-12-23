//! Finds out how the game's textures were renamed over time, for `src/renames.txt`.
//!
//! Takes game jars from oldest to newest. A texture that disappears from one version while
//! another one with the same pixels appears was renamed. When the game's look changed at the
//! same time, the Programmer Art pack helps, as it has the old images under newer names:
//!
//! `cargo run --example find_renames -- [--art programmer_art.zip] 1.12.2.jar 1.13.2.jar …`
//!
//! Prints one line per texture with all of its names, and then, as comments, cases that need
//! a decision by a human.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    thread,
};

use packcore::{Pack, RgbaImage, Texture};

type Textures = BTreeMap<String, RgbaImage>;

/// Renames that pixels can't prove, because several textures look the same or because the new
/// one was redrawn.
const DECIDED: &[(&str, &str)] = &[
    ("blocks/beetroots_stage_0", "block/beetroots_stage0"),
    ("blocks/beetroots_stage_1", "block/beetroots_stage1"),
    ("blocks/beetroots_stage_2", "block/beetroots_stage2"),
    ("blocks/carrots_stage_0", "block/carrots_stage0"),
    ("blocks/carrots_stage_1", "block/carrots_stage1"),
    ("blocks/carrots_stage_2", "block/carrots_stage2"),
    ("blocks/potatoes_stage_0", "block/potatoes_stage0"),
    ("blocks/potatoes_stage_1", "block/potatoes_stage1"),
    ("blocks/potatoes_stage_2", "block/potatoes_stage2"),
    ("blocks/leaves_acacia", "block/acacia_leaves"),
    ("blocks/leaves_big_oak", "block/dark_oak_leaves"),
    ("blocks/leaves_birch", "block/birch_leaves"),
    ("blocks/leaves_oak", "block/oak_leaves"),
    ("blocks/melon_stem_connected", "block/attached_melon_stem"),
    ("blocks/melon_stem_disconnected", "block/melon_stem"),
    (
        "blocks/pumpkin_stem_connected",
        "block/attached_pumpkin_stem",
    ),
    ("blocks/pumpkin_stem_disconnected", "block/pumpkin_stem"),
    ("blocks/water_flow", "block/water_flow"),
    ("blocks/water_overlay", "block/water_overlay"),
    ("blocks/water_still", "block/water_still"),
    ("entity/cow/mooshroom", "entity/cow/red_mooshroom"),
    ("entity/sheep/sheep_fur", "entity/sheep/sheep_wool"),
    ("items/fish_clownfish_raw", "item/tropical_fish"),
    ("items/fish_cod_cooked", "item/cooked_cod"),
    ("items/fish_cod_raw", "item/cod"),
    ("items/fish_pufferfish_raw", "item/pufferfish"),
    ("items/fish_salmon_cooked", "item/cooked_salmon"),
    ("items/fish_salmon_raw", "item/salmon"),
    ("items/map_empty", "item/map"),
    ("items/map_filled", "item/filled_map"),
    ("items/potion_bottle_drinkable", "item/potion"),
    ("items/potion_bottle_empty", "item/glass_bottle"),
];

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let art = args.iter().position(|arg| arg == "--art").map(|position| {
        args.remove(position);
        load(&args.remove(position))
    });
    let art = art.unwrap_or_default();
    let versions: Vec<(String, Textures)> = thread::scope(|scope| {
        let loading: Vec<_> = args
            .iter()
            .map(|path| scope.spawn(|| (path.clone(), load(path))))
            .collect();
        loading
            .into_iter()
            .map(|version| version.join().unwrap())
            .collect()
    });

    let mut histories: Vec<Vec<String>> = Vec::new();
    let mut open_questions = Vec::new();
    for step in versions.windows(2) {
        let [(_, old), (name, new)] = step else {
            unreachable!()
        };
        let (renames, questions) = compare(old, new, &art);
        for (from, to) in renames {
            match histories
                .iter_mut()
                .find(|history| history.last() == Some(&from))
            {
                Some(history) => history.push(to),
                None => histories.push(vec![from, to]),
            }
        }
        open_questions.extend(
            questions
                .into_iter()
                .map(|question| format!("# {name}: {question}")),
        );
    }
    for history in &mut histories {
        // Some textures got an earlier name back.
        let mut seen = BTreeSet::new();
        history.retain(|name| seen.insert(name.clone()));
    }
    histories.sort();
    for history in histories {
        println!("{}", history.join(" "));
    }
    for question in open_questions {
        println!("{question}");
    }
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
            // The colour of invisible pixels changes without anyone noticing.
            for pixel in image.pixels_mut().filter(|pixel| pixel.0[3] == 0) {
                pixel.0 = [0; 4];
            }
            textures.insert(name.to_owned(), image);
        }
    }
    textures
}

fn compare(old: &Textures, new: &Textures, art: &Textures) -> (Vec<(String, String)>, Vec<String>) {
    let mut removed: BTreeSet<&String> =
        old.keys().filter(|name| !new.contains_key(*name)).collect();
    let mut added: BTreeSet<&String> = new.keys().filter(|name| !old.contains_key(*name)).collect();
    let mut renames = Vec::new();
    let mut questions = Vec::new();

    for (from, to) in DECIDED {
        if removed.remove(&from.to_string()) && added.remove(&to.to_string()) {
            renames.push((from.to_string(), to.to_string()));
        }
    }

    let mut same_pixels: HashMap<&RgbaImage, (BTreeSet<&String>, BTreeSet<&String>)> =
        HashMap::new();
    for name in &removed {
        same_pixels.entry(&old[*name]).or_default().0.insert(name);
    }
    for name in &added {
        for image in [new.get(*name), art.get(*name)].into_iter().flatten() {
            if let Some((_, names)) = same_pixels.get_mut(image) {
                names.insert(name);
            }
        }
    }
    let mut groups: Vec<_> = same_pixels
        .into_values()
        .filter(|(_, to)| !to.is_empty())
        .collect();
    groups.sort();
    for (mut from, mut to) in groups {
        let mut pairs = Vec::new();
        // Several textures can look the same, but then most of them keep their file names.
        for old_name in from.clone() {
            let mut same_name = to
                .iter()
                .filter(|name| file_name(name) == file_name(old_name));
            if let (Some(new_name), None) = (same_name.next().copied(), same_name.next()) {
                from.remove(old_name);
                to.remove(new_name);
                pairs.push((old_name, new_name));
            }
        }
        if from.len() == 1 && to.len() == 1 {
            pairs.extend(from.pop_first().zip(to.pop_first()));
        }
        if !from.is_empty() && !to.is_empty() {
            questions.push(format!("same pixels: {from:?} -> {to:?}"));
        }
        for (from, to) in pairs {
            removed.remove(from);
            added.remove(to);
            renames.push((from.clone(), to.clone()));
        }
    }

    for from in removed {
        let similar = added.iter().map(|to| {
            let images = [new.get(*to), art.get(*to)].into_iter().flatten();
            let best = images.map(|image| similarity(&old[from], image)).max();
            (best.unwrap_or(0), *to)
        });
        questions.push(match similar.max() {
            Some((percent, to)) if percent >= 40 => format!("{percent}% similar: {from} -> {to}"),
            _ => format!("gone: {from}"),
        });
    }
    (renames, questions)
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// How many percent of the pixels are the same, not counting those that are transparent in both.
fn similarity(a: &RgbaImage, b: &RgbaImage) -> usize {
    if a.dimensions() != b.dimensions() {
        return 0;
    }
    let visible = a
        .pixels()
        .zip(b.pixels())
        .filter(|(a, b)| a.0[3] > 0 || b.0[3] > 0);
    let (same, total) = visible.fold((0, 0), |(same, total), (a, b)| {
        (same + usize::from(a == b), total + 1)
    });
    same * 100 / total.max(1)
}
