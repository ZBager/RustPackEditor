//! The names of models and textures inside a pack's JSON files.

use serde_json::Value;

/// The name of a model or texture in a JSON file.
pub struct Reference<'a> {
    text: &'a mut String,
    kind: Kind,
    /// The part of the path that this kind of file leaves out.
    folder: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Model,
    Texture,
}

impl Reference<'_> {
    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn text(&self) -> &str {
        self.text
    }

    /// The path of the file in a pack that this refers to.
    pub fn path(&self) -> String {
        let (namespace, name) = self
            .text
            .split_once(':')
            .unwrap_or(("minecraft", self.text));
        let folder = self.folder;
        match self.kind {
            Kind::Model => format!("assets/{namespace}/models/{folder}{name}.json"),
            // Fonts give the extension, other files don't.
            Kind::Texture => {
                let name = name.strip_suffix(".png").unwrap_or(name);
                format!("assets/{namespace}/textures/{folder}{name}.png")
            }
        }
    }

    /// Changes the text to refer to another file, for a game version in which this kind of
    /// file leaves out `folder`. Returns whether that made a difference.
    pub fn set_path(&mut self, path: &str, folder: &str) -> bool {
        let (root, extension) = match self.kind {
            Kind::Model => ("models/", ".json"),
            Kind::Texture => ("textures/", ".png"),
        };
        let parts = path
            .strip_prefix("assets/")
            .and_then(|path| path.split_once('/'))
            .and_then(|(namespace, path)| Some((namespace, path.strip_prefix(root)?)));
        let Some((namespace, name)) = parts else {
            return false;
        };
        let Some(name) = name.strip_prefix(folder) else {
            return false;
        };
        let has_extension = self.kind == Kind::Texture && self.text.ends_with(extension);
        let name = match name.strip_suffix(extension) {
            Some(short) if !has_extension => short,
            _ => name,
        };
        let text = if self.text.contains(':') || namespace != "minecraft" {
            format!("{namespace}:{name}")
        } else {
            name.to_owned()
        };
        let changed = *self.text != text;
        *self.text = text;
        changed
    }
}

/// Calls a function for every model and texture that a file of a pack refers to.
///
/// `model_folder` is the folder that blockstates leave out: `block/` before 1.13, and nothing
/// since then.
pub fn visit(
    file: &str,
    json: &mut Value,
    model_folder: &'static str,
    mut found: impl FnMut(Reference),
) {
    match file.split('/').nth(2) {
        Some("blockstates") => {
            visit_models(json, &["model"], model_folder, &mut found);
        }
        // Special models have a base that tells where they are.
        Some("items") => visit_models(json, &["model", "base"], "", &mut found),
        Some("models") => {
            if let Some(text) = string(json.get_mut("parent")) {
                found(Reference {
                    text,
                    kind: Kind::Model,
                    folder: "",
                });
            }
            if let Some(overrides) = json.get_mut("overrides") {
                visit_models(overrides, &["model"], "", &mut found);
            }
            let textures = json.get_mut("textures").and_then(Value::as_object_mut);
            for texture in textures
                .into_iter()
                .flat_map(|textures| textures.values_mut())
            {
                // Recent versions also accept an object with more settings.
                let texture = match texture {
                    Value::Object(settings) => settings.get_mut("sprite"),
                    texture => Some(texture),
                };
                // Names that start with # stand for another entry of the list.
                if let Some(text) = string(texture).filter(|text| !text.starts_with('#')) {
                    found(Reference {
                        text,
                        kind: Kind::Texture,
                        folder: "",
                    });
                }
            }
        }
        Some("particles") => {
            let textures = json.get_mut("textures").and_then(Value::as_array_mut);
            for texture in textures.into_iter().flatten() {
                if let Some(text) = string(Some(texture)) {
                    found(Reference {
                        text,
                        kind: Kind::Texture,
                        folder: "particle/",
                    });
                }
            }
        }
        Some("font") => {
            let providers = json.get_mut("providers").and_then(Value::as_array_mut);
            for provider in providers.into_iter().flatten() {
                if provider["type"] == "bitmap"
                    && let Some(text) = string(provider.get_mut("file"))
                {
                    found(Reference {
                        text,
                        kind: Kind::Texture,
                        folder: "",
                    });
                }
            }
        }
        _ => {}
    }
}

/// Finds every `"model": "name"`, however deep it is nested. `keys` are the fields with names.
fn visit_models(
    json: &mut Value,
    keys: &[&str],
    folder: &'static str,
    found: &mut impl FnMut(Reference),
) {
    match json {
        Value::Array(items) => {
            for item in items {
                visit_models(item, keys, folder, found);
            }
        }
        Value::Object(fields) => {
            for (key, field) in fields {
                match field {
                    Value::String(text) if keys.contains(&key.as_str()) => found(Reference {
                        text,
                        kind: Kind::Model,
                        folder,
                    }),
                    Value::String(_) => {}
                    field => visit_models(field, keys, folder, found),
                }
            }
        }
        _ => {}
    }
}

fn string(json: Option<&mut Value>) -> Option<&mut String> {
    match json {
        Some(Value::String(text)) => Some(text),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn paths(file: &str, mut json: Value, model_folder: &'static str) -> Vec<String> {
        let mut paths = Vec::new();
        visit(file, &mut json, model_folder, |reference| {
            paths.push(reference.path());
        });
        paths
    }

    #[test]
    fn finds_what_models_refer_to() {
        let model = json!({
            "parent": "minecraft:block/cube",
            "textures": {"up": "mod:block/top", "down": "#up", "side": {"sprite": "block/side"}},
            "overrides": [{"predicate": {"damage": 1}, "model": "item/worn"}],
        });
        let mut found = paths("assets/minecraft/models/block/a.json", model, "");
        found.sort();
        assert_eq!(
            found,
            [
                "assets/minecraft/models/block/cube.json",
                "assets/minecraft/models/item/worn.json",
                "assets/minecraft/textures/block/side.png",
                "assets/mod/textures/block/top.png",
            ]
        );
    }

    #[test]
    fn finds_models_of_blockstates_from_every_version() {
        let old = json!({"variants": {"normal": [{"model": "stone"}, {"model": "mod:stone"}]}});
        assert_eq!(
            paths("assets/minecraft/blockstates/stone.json", old, "block/"),
            [
                "assets/minecraft/models/block/stone.json",
                "assets/mod/models/block/stone.json",
            ]
        );
        let new = json!({"multipart": [{"when": {"up": "true"}, "apply": {"model": "block/a"}}]});
        assert_eq!(
            paths("assets/minecraft/blockstates/a.json", new, ""),
            ["assets/minecraft/models/block/a.json"]
        );
    }

    #[test]
    fn new_names_keep_the_style_of_the_old_ones() {
        let change = |file: &str, mut json: Value, path: &str, folder: &str| {
            visit(file, &mut json, "", |mut reference| {
                reference.set_path(path, folder);
            });
            json
        };
        let texture = "assets/minecraft/textures/block/new.png";
        assert_eq!(
            change(
                "assets/minecraft/models/a.json",
                json!({"textures": {"a": "block/old", "b": "minecraft:block/old"}}),
                texture,
                "",
            ),
            json!({"textures": {"a": "block/new", "b": "minecraft:block/new"}})
        );
        assert_eq!(
            change(
                "assets/minecraft/font/default.json",
                json!({"providers": [{"type": "bitmap", "file": "minecraft:font/old.png"}]}),
                "assets/minecraft/textures/font/new.png",
                "",
            ),
            json!({"providers": [{"type": "bitmap", "file": "minecraft:font/new.png"}]})
        );
        assert_eq!(
            change(
                "assets/minecraft/blockstates/a.json",
                json!({"variants": {"": {"model": "block/old"}}}),
                "assets/minecraft/models/block/new.json",
                "block/",
            ),
            json!({"variants": {"": {"model": "new"}}})
        );
    }
}
