//! Which textures the game looks for, and what they are called in other versions.

use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

use serde_json::Value;

use crate::{Pack, metadata::parse_json};

const TEXTURES: &str = "assets/minecraft/textures/";

/// All names that a texture had over time, from oldest to newest.
type History = Vec<&'static str>;

static HISTORIES: LazyLock<Vec<History>> = LazyLock::new(|| {
    include_str!("renames.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.split_whitespace().collect())
        .collect()
});

static BY_NAME: LazyLock<HashMap<&str, &History>> = LazyLock::new(|| {
    let names = |history: &'static History| history.iter().map(move |name| (*name, history));
    HISTORIES.iter().flat_map(names).collect()
});

/// Finds the name of a texture in another version of the game, newer or older.
/// `exists` tells whether that version has a texture.
pub fn name_in_version(path: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    let name = short_name(path)?;
    let history = BY_NAME.get(name)?;
    let others = history.iter().rev().filter(|other| **other != name);
    others
        .map(|other| format!("{TEXTURES}{other}.png"))
        .find(|path| exists(path))
}

/// Orders the names of the same texture from oldest to newest.
pub fn age(path: &str) -> usize {
    let position = |name| BY_NAME.get(name)?.iter().position(|other| *other == name);
    short_name(path).and_then(position).unwrap_or(0)
}

fn short_name(path: &str) -> Option<&str> {
    path.strip_prefix(TEXTURES)?.strip_suffix(".png")
}

/// Collects the paths of all textures that a pack's own files mention, such as its models,
/// fonts and OptiFine rules. The game loads those even if it doesn't have them itself.
///
/// Some of the paths may not exist. Files that can't be read are skipped.
pub fn mentioned_textures(pack: &mut Pack) -> HashSet<String> {
    let is_relevant = |path: &&str| {
        let extension = path.rsplit('.').next().unwrap_or_default();
        path.starts_with("assets/") && ["json", "properties", "jem", "jpm"].contains(&extension)
    };
    let files: Vec<String> = pack
        .entries()
        .filter(is_relevant)
        .map(str::to_owned)
        .collect();
    let mut mentioned = HashSet::new();
    for file in files {
        let Ok(bytes) = pack.read(&file) else {
            continue;
        };
        if file.ends_with(".properties") {
            for line in String::from_utf8_lossy(&bytes).lines() {
                if let Some((_, value)) = line.split_once('=') {
                    value
                        .split_whitespace()
                        .for_each(|word| add_texture(word, "", &mut mentioned));
                }
            }
        } else if let Ok(json) = parse_json(&bytes) {
            // Some kinds of files leave out the start of the path.
            match file.split('/').nth(2) {
                Some("particles") => add_strings(&json, "particle/", &mut mentioned),
                Some("post_effect" | "shaders") => add_strings(&json, "effect/", &mut mentioned),
                Some("equipment") => {
                    for (layer, textures) in json["layers"].as_object().into_iter().flatten() {
                        let folder = format!("entity/equipment/{layer}/");
                        add_strings(textures, &folder, &mut mentioned);
                    }
                }
                _ => {}
            }
            add_strings(&json, "", &mut mentioned);
        }
    }
    mentioned
}

fn add_strings(json: &Value, folder: &str, mentioned: &mut HashSet<String>) {
    match json {
        Value::String(text) => add_texture(text, folder, mentioned),
        Value::Array(items) => items
            .iter()
            .for_each(|item| add_strings(item, folder, mentioned)),
        Value::Object(fields) => {
            fields
                .values()
                .for_each(|field| add_strings(field, folder, mentioned));
        }
        _ => {}
    }
}

/// Understands `block/dirt`, `minecraft:block/dirt` and `textures/block/dirt.png`.
fn add_texture(text: &str, folder: &str, mentioned: &mut HashSet<String>) {
    let (namespace, name) = text.split_once(':').unwrap_or(("minecraft", text));
    let name = name.strip_prefix("textures/").unwrap_or(name);
    let name = name.strip_suffix(".png").unwrap_or(name);
    mentioned.insert(format!("assets/{namespace}/textures/{folder}{name}.png"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_belongs_to_one_texture() {
        let mut seen = HashSet::new();
        for history in HISTORIES.iter() {
            assert!(history.len() >= 2, "{history:?}");
            for name in history {
                assert!(seen.insert(name), "{name} is listed twice");
            }
        }
    }

    #[test]
    fn finds_names_in_both_directions() {
        let path = |name: &str| format!("{TEXTURES}{name}.png");
        let find = |name: &str, existing: &str| {
            name_in_version(&path(name), |other| other == path(existing))
        };
        assert_eq!(
            find("block/grass_path_top", "block/dirt_path_top"),
            Some(path("block/dirt_path_top"))
        );
        assert_eq!(
            find("block/dirt_path_top", "blocks/grass_path_top"),
            Some(path("blocks/grass_path_top"))
        );
        assert_eq!(
            find("entity/alex", "entity/player/slim/alex"),
            Some(path("entity/player/slim/alex"))
        );
        assert_eq!(find("block/grass_path_top", "block/dirt"), None);
        assert_eq!(find("block/my_own_texture", "block/dirt"), None);
        assert!(age(&path("blocks/tallgrass")) < age(&path("block/grass")));
    }
}
