//! What the game's files are called in different versions.

use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

use serde_json::Value;

use crate::{Pack, metadata::parse_json};

const TEXTURES: &str = "assets/minecraft/textures/";

/// 1.13 renamed most models and blockstates, and used some of the old names for other things.
/// So it takes the version to know what a name means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Era {
    Before1_13,
    Since1_13,
}

/// Marks names from before 1.13 in the list of models.
const OLD: &str = "old:";

/// The names of one kind of file. The lists leave out the start and the end of the paths.
struct Table {
    folder: &'static str,
    extension: &'static str,
    histories: Vec<History>,
    /// The position in `histories` for each name.
    by_name: HashMap<&'static str, usize>,
}

/// All names that a file had over time, from oldest to newest.
type History = Vec<&'static str>;

static TABLES: LazyLock<[Table; 2]> = LazyLock::new(|| {
    [
        Table::parse(TEXTURES, ".png", include_str!("renames.txt")),
        Table::parse(
            "assets/minecraft/",
            ".json",
            include_str!("model_renames.txt"),
        ),
    ]
});

impl Table {
    fn parse(folder: &'static str, extension: &'static str, list: &'static str) -> Self {
        let lines = list.lines().filter(|line| !line.starts_with('#'));
        let histories: Vec<History> = lines
            .map(|line| line.split_whitespace().collect())
            .collect();
        let by_name = histories
            .iter()
            .enumerate()
            .flat_map(|(index, history)| history.iter().map(move |name| (*name, index)))
            .collect();
        Self {
            folder,
            extension,
            histories,
            by_name,
        }
    }

    /// Finds the history of a file, and the position of this name in it.
    fn look_up(&self, path: &str, era: Era) -> Option<(usize, &History)> {
        let name = path
            .strip_prefix(self.folder)?
            .strip_suffix(self.extension)?;
        let index = match era {
            Era::Before1_13 => self.by_name.get(format!("{OLD}{name}").as_str()),
            Era::Since1_13 => None,
        };
        let history = &self.histories[*index.or_else(|| self.by_name.get(name))?];
        let matches = |other: &&str| other.strip_prefix(OLD).unwrap_or(other) == name;
        Some((history.iter().position(matches)?, history))
    }
}

/// Finds the name of a texture in another version of the game, newer or older. `exists` tells
/// whether that version has a texture.
pub fn name_in_version(path: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    find_name(path, Era::Since1_13, Era::Since1_13, exists)
}

/// Finds the name of a texture, model or blockstate file in another version of the game.
/// `from` tells which version the path is from, and `to` which one to look for.
pub fn find_name(path: &str, from: Era, to: Era, exists: impl Fn(&str) -> bool) -> Option<String> {
    TABLES.iter().find_map(|table| {
        let (position, history) = table.look_up(path, from)?;
        let has_eras = history.iter().any(|name| name.starts_with(OLD));
        let names = history.iter().enumerate().rev();
        names
            .filter(|(index, _)| *index != position)
            .filter(|(_, name)| !has_eras || name.starts_with(OLD) == (to == Era::Before1_13))
            .map(|(_, name)| name.strip_prefix(OLD).unwrap_or(name))
            .map(|name| format!("{}{name}{}", table.folder, table.extension))
            .find(|path| exists(path))
    })
}

/// Orders the names of the same texture from oldest to newest.
pub fn age(path: &str) -> usize {
    let position = |table: &Table| Some(table.look_up(path, Era::Since1_13)?.0);
    TABLES.iter().find_map(position).unwrap_or(0)
}

/// Collects the paths of all textures that a pack's own files mention, such as its models,
/// fonts and OptiFine rules. The game loads those even if it doesn't have them itself.
///
/// Some of the paths may not exist. Files that can't be read are skipped.
pub fn mentioned_textures(pack: &mut Pack) -> HashSet<String> {
    mentioned_in(pack, |_| true)
}

/// Like [`mentioned_textures`], but reads only some of the files.
pub(crate) fn mentioned_in(pack: &mut Pack, include: impl Fn(&str) -> bool) -> HashSet<String> {
    let is_relevant = |path: &&str| {
        let extension = path.rsplit('.').next().unwrap_or_default();
        path.starts_with("assets/")
            && ["json", "properties", "jem", "jpm"].contains(&extension)
            && include(path)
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
        for history in TABLES.iter().flat_map(|table| &table.histories) {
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

    #[test]
    fn tells_apart_what_a_name_meant_before_1_13() {
        let path = |name: &str| format!("assets/minecraft/blockstates/{name}.json");
        let find = |name: &str, from: Era, to: Era, existing: &[&str]| {
            find_name(&path(name), from, to, |other| {
                existing.iter().any(|name| other == path(name))
            })
        };
        let (old, new) = (Era::Before1_13, Era::Since1_13);
        let recent = [
            "grass_block",
            "short_grass",
            "stone_stairs",
            "cobblestone_stairs",
        ];
        assert_eq!(find("grass", old, new, &recent), Some(path("grass_block")));
        assert_eq!(find("grass", new, new, &recent), Some(path("short_grass")));
        assert_eq!(
            find("stone_stairs", old, new, &recent),
            Some(path("cobblestone_stairs"))
        );
        assert_eq!(find("stone_stairs", new, new, &recent), None);
        assert_eq!(
            find("grass_block", new, old, &["grass", "stone_stairs"]),
            Some(path("grass"))
        );
        assert_eq!(find("short_grass", new, old, &["grass"]), None);
    }
}
