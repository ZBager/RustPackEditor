//! Finds out how the game's models and blockstates were renamed, for `src/model_renames.txt`.
//!
//! Takes game jars from oldest to newest. A file that is gone was renamed if exactly one new
//! file has the same contents, apart from the names of textures and models that were renamed
//! as well:
//!
//! `cargo run --release --example find_model_renames -- old.jar ... new.jar`
//!
//! Prints all names of each file from oldest to newest, and then, as comments, what couldn't be
//! decided and needs an entry in this file. Names from before 1.13 start with `old:`, because
//! that version used some of them for other things: `grass` was a block and became a plant.

use std::collections::{BTreeMap, BTreeSet};

use packcore::{Pack, names::name_in_version};
use serde_json::Value;

const ASSETS: &str = "assets/minecraft/";

/// Renames that the contents don't show, because more has changed than names.
const DECIDED: &[(&str, &str)] = &[
    ("blockstates/chain", "blockstates/iron_chain"),
    (
        "blockstates/chiseled_brick_monster_egg",
        "blockstates/infested_chiseled_stone_bricks",
    ),
    (
        "blockstates/chiseled_stonebrick",
        "blockstates/chiseled_stone_bricks",
    ),
    (
        "blockstates/cracked_brick_monster_egg",
        "blockstates/infested_cracked_stone_bricks",
    ),
    (
        "blockstates/cracked_stonebrick",
        "blockstates/cracked_stone_bricks",
    ),
    ("blockstates/double_grass", "blockstates/tall_grass"),
    ("blockstates/golden_rail", "blockstates/powered_rail"),
    (
        "blockstates/mossy_brick_monster_egg",
        "blockstates/infested_mossy_stone_bricks",
    ),
    (
        "blockstates/mossy_stonebrick",
        "blockstates/mossy_stone_bricks",
    ),
    ("blockstates/sign", "blockstates/oak_sign"),
    ("blockstates/slime", "blockstates/slime_block"),
    ("blockstates/snow", "blockstates/snow_block"),
    ("blockstates/snow_layer", "blockstates/snow"),
    (
        "blockstates/stone_brick_monster_egg",
        "blockstates/infested_stone_bricks",
    ),
    ("blockstates/stonebrick", "blockstates/stone_bricks"),
    ("blockstates/wall_sign", "blockstates/oak_wall_sign"),
    ("models/block/acacia_bark", "models/block/acacia_wood"),
    (
        "models/block/anvil_slightly_damaged",
        "models/block/chipped_anvil",
    ),
    ("models/block/anvil_undamaged", "models/block/anvil"),
    (
        "models/block/anvil_very_damaged",
        "models/block/damaged_anvil",
    ),
    ("models/block/birch_bark", "models/block/birch_wood"),
    (
        "models/block/cauldron_level1",
        "models/block/water_cauldron_level1",
    ),
    (
        "models/block/cauldron_level2",
        "models/block/water_cauldron_level2",
    ),
    (
        "models/block/cauldron_level3",
        "models/block/water_cauldron_full",
    ),
    ("models/block/dark_oak_bark", "models/block/dark_oak_wood"),
    ("models/block/grass_normal", "models/block/grass_block"),
    ("models/block/half_slab_oak", "models/block/oak_slab"),
    ("models/block/jungle_bark", "models/block/jungle_wood"),
    ("models/block/oak_bark", "models/block/oak_wood"),
    ("models/block/slime", "models/block/slime_block"),
    ("models/block/spruce_bark", "models/block/spruce_wood"),
    // Another slab got the old names.
    ("models/block/stone_slab", "models/block/smooth_stone_slab"),
    (
        "models/block/stone_slab_top",
        "models/block/smooth_stone_slab_top",
    ),
    ("models/block/upper_slab_oak", "models/block/oak_slab_top"),
    ("models/item/anvil_intact", "models/item/anvil"),
    (
        "models/item/anvil_slightly_damaged",
        "models/item/chipped_anvil",
    ),
    (
        "models/item/anvil_very_damaged",
        "models/item/damaged_anvil",
    ),
    (
        "models/item/chiseled_brick_monster_egg",
        "models/item/infested_chiseled_stone_bricks",
    ),
    (
        "models/item/chiseled_stonebrick",
        "models/item/chiseled_stone_bricks",
    ),
    (
        "models/item/cracked_brick_monster_egg",
        "models/item/infested_cracked_stone_bricks",
    ),
    (
        "models/item/cracked_stonebrick",
        "models/item/cracked_stone_bricks",
    ),
    (
        "models/item/mossy_brick_monster_egg",
        "models/item/infested_mossy_stone_bricks",
    ),
    (
        "models/item/mossy_stonebrick",
        "models/item/mossy_stone_bricks",
    ),
    (
        "models/item/silver_shulker_box",
        "models/item/light_gray_shulker_box",
    ),
    ("models/item/skull_char", "models/item/player_head"),
    ("models/item/skull_creeper", "models/item/creeper_head"),
    ("models/item/skull_dragon", "models/item/dragon_head"),
    ("models/item/skull_skeleton", "models/item/skeleton_skull"),
    (
        "models/item/skull_wither",
        "models/item/wither_skeleton_skull",
    ),
    ("models/item/skull_zombie", "models/item/zombie_head"),
    ("models/item/slime", "models/item/slime_block"),
    (
        "models/item/stone_brick_monster_egg",
        "models/item/infested_stone_bricks",
    ),
    ("models/item/stonebrick", "models/item/stone_bricks"),
    (
        "models/item/zombie_pigman_spawn_egg",
        "models/item/zombified_piglin_spawn_egg",
    ),
];

struct Version {
    files: BTreeMap<String, Value>,
    pack: Pack,
    /// Whether this is a version before 1.13.
    is_old: bool,
}

fn main() {
    let jars: Vec<String> = std::env::args().skip(1).collect();
    let versions: Vec<Version> = jars.iter().map(|jar| load(jar)).collect();
    let mut histories: Vec<Vec<String>> = Vec::new();
    let mut open_questions = Vec::new();

    for (index, pair) in versions.windows(2).enumerate() {
        let [old, new] = pair else { unreachable!() };
        // When names were reused, a file can also be there and be something else now.
        let reused = |name: &String| {
            let translated = |file: &Value| translate(name, file, &new.pack, &BTreeMap::new());
            old.is_old
                && !new.is_old
                && translated(&old.files[name]) != translated(&new.files[name])
        };
        let gone: Vec<&String> = old
            .files
            .keys()
            .filter(|name| !new.files.contains_key(*name) || reused(name))
            .collect();
        let added: Vec<&String> = new
            .files
            .keys()
            .filter(|name| !old.files.contains_key(*name) || reused(name))
            .collect();
        let mut renames: BTreeMap<String, String> = DECIDED
            .iter()
            .filter(|(from, to)| {
                old.files.contains_key(*from) && added.iter().any(|name| *name == to)
            })
            .map(|(from, to)| ((*from).to_owned(), (*to).to_owned()))
            .collect();

        // Finding one rename can reveal others, because files refer to each other.
        let mut questions = Vec::new();
        loop {
            questions.clear();
            let mut by_contents: BTreeMap<String, (Vec<&String>, Vec<&String>)> = BTreeMap::new();
            for name in &gone {
                let contents = translate(name, &old.files[*name], &new.pack, &renames);
                by_contents.entry(contents).or_default().0.push(name);
            }
            for name in &added {
                let contents = translate(name, &new.files[*name], &new.pack, &BTreeMap::new());
                by_contents.entry(contents).or_default().1.push(name);
            }
            let count = renames.len();
            for (from, to) in by_contents.values() {
                match (from.as_slice(), to.as_slice()) {
                    ([from], [to]) => {
                        renames
                            .entry((*from).clone())
                            .or_insert_with(|| (*to).clone());
                    }
                    ([], _) | (_, []) => {}
                    (from, to) => questions.push(format!("# {}: {from:?} -> {to:?}", jars[index])),
                }
            }
            if renames.len() == count {
                break;
            }
        }
        open_questions.append(&mut questions);
        let blockstates = gone
            .iter()
            .filter(|name| name.starts_with("blockstates/") && !renames.contains_key(**name));
        open_questions.extend(blockstates.map(|name| format!("# {}: gone: {name}", jars[index])));

        let mark = |version: &Version, name: String| match version.is_old {
            true => format!("old:{name}"),
            false => name,
        };
        // A file that only refers to others by new names has kept its own.
        for (from, to) in renames.into_iter().filter(|(from, to)| from != to) {
            let (from, to) = (mark(old, from), mark(new, to));
            match histories
                .iter_mut()
                .find(|history| history.last() == Some(&from))
            {
                Some(history) => history.push(to),
                None => histories.push(vec![from, to]),
            }
        }
    }

    histories.sort();
    let mut seen = BTreeSet::new();
    for history in histories {
        for name in &history {
            assert!(seen.insert(name.clone()), "{name} is in several histories");
        }
        println!("{}", history.join(" "));
    }
    open_questions
        .iter()
        .for_each(|question| println!("{question}"));
}

fn load(jar: &str) -> Version {
    let mut pack = Pack::open(jar).unwrap_or_else(|error| panic!("{error}"));
    let is_relevant = |name: &str| name.starts_with("models/") || name.starts_with("blockstates/");
    let names: Vec<String> = pack
        .entries()
        .filter_map(|path| path.strip_prefix(ASSETS)?.strip_suffix(".json"))
        .filter(|name| is_relevant(name))
        .map(str::to_owned)
        .collect();
    let mut files = BTreeMap::new();
    for name in names {
        let bytes = pack.read(&format!("{ASSETS}{name}.json")).unwrap();
        if let Ok(json) = serde_json::from_slice(&bytes) {
            files.insert(name, json);
        }
    }
    let is_old = pack.contains("assets/minecraft/textures/blocks/stone.png");
    Version {
        files,
        pack,
        is_old,
    }
}

/// Writes a file the way the new version would, so that equal files become equal text.
fn translate(file: &str, json: &Value, new: &Pack, renames: &BTreeMap<String, String>) -> String {
    let mut json = json.clone();
    if let Some(variants) = json.get_mut("variants").and_then(Value::as_object_mut)
        && let Some(variant) = variants.remove("normal")
    {
        variants.insert(String::new(), variant);
    }
    walk(&mut json, "", &mut |key, text| {
        let name = text.strip_prefix("minecraft:").unwrap_or(text).to_owned();
        *text = if key == "model" || key == "parent" {
            // Before 1.13, blockstates left out the folder.
            let name = match file.starts_with("blockstates/") && !name.contains('/') {
                true => format!("block/{name}"),
                false => name,
            };
            let renamed = renames.get(&format!("models/{name}"));
            renamed.map_or(name.clone(), |new| new["models/".len()..].to_owned())
        } else {
            let path = format!("{ASSETS}textures/{name}.png");
            let renamed = (!new.contains(&path))
                .then(|| name_in_version(&path, |path| new.contains(path)))
                .flatten();
            let short = renamed.as_deref().and_then(|path| {
                path.strip_prefix(ASSETS)?
                    .strip_prefix("textures/")?
                    .strip_suffix(".png")
            });
            short.unwrap_or(&name).to_owned()
        };
    });
    let kind = file
        .split('/')
        .take(if file.starts_with("models/") { 2 } else { 1 });
    let kind: Vec<&str> = kind.collect();
    format!("{} {}", kind.join("/"), sorted(&json))
}

fn walk(json: &mut Value, key: &str, change: &mut impl FnMut(&str, &mut String)) {
    match json {
        Value::String(text) => change(key, text),
        Value::Array(items) => items.iter_mut().for_each(|item| walk(item, key, change)),
        Value::Object(fields) => fields
            .iter_mut()
            .for_each(|(key, field)| walk(field, key, change)),
        _ => {}
    }
}

/// JSON text that doesn't depend on the order of the fields.
fn sorted(json: &Value) -> String {
    match json {
        Value::Object(fields) => {
            let fields: BTreeMap<&String, String> = fields
                .iter()
                .map(|(key, field)| (key, sorted(field)))
                .collect();
            format!("{fields:?}")
        }
        Value::Array(items) => format!("{:?}", items.iter().map(sorted).collect::<Vec<_>>()),
        other => other.to_string(),
    }
}
