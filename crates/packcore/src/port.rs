//! Converting packs to other versions of the game, newer or older.
//!
//! [`Port::new`] works out what the converted pack looks like without changing anything, and
//! [`Port::write`] saves it as a new pack.

mod references;
mod sheets;

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt,
    io::Cursor,
    path::Path,
};

use image::{ImageFormat, ImageReader, RgbaImage};
use serde_json::{Value, json};

use crate::{
    Error, Format, Pack, Result, Texture,
    metadata::parse_json,
    names::{Era, age, find_name, mentioned_in, name_in_version},
    pack::write_new,
};
use references::{Kind, visit};
use sheets::{Part, SHEETS, is_empty};

const ASSETS: &str = "assets/minecraft/";
const TEXTURES: &str = "assets/minecraft/textures/";

/// 1.13 gave most blocks and items new names and changed how models are found.
const FLATTENING: u32 = 4;
/// 1.21.4 introduced files that choose the model of an item.
const ITEM_DEFINITIONS: u32 = 46;
/// 1.21.9 replaced `pack_format` with a range.
const FORMAT_RANGES: u32 = 65;

const ITEMS: &str = "assets/minecraft/items/";
const ITEM_MODELS: &str = "assets/minecraft/models/item/";

/// The folders with JSON files whose references are changed.
const ADAPTED: [&str; 5] = ["blockstates", "font", "items", "models", "particles"];

/// The folders of textures that belong to models, before and after 1.13.
const MODEL_TEXTURES: [(&str, &str); 2] = [("blocks/", "block/"), ("items/", "item/")];

/// A converted pack that isn't written yet.
#[derive(Debug)]
pub struct Port {
    files: BTreeMap<String, Content>,
    report: Report,
}

#[derive(Debug, Clone)]
enum Content {
    /// The same as this file of the original pack.
    Original(String),
    New(Vec<u8>),
}

/// What was done to convert a pack, and what is left to do by hand.
#[derive(Debug, Default)]
pub struct Report {
    /// Files that have another name in this version: the old name and the new one.
    pub renamed: Vec<(String, String)>,
    /// Textures that were cut out of larger images.
    pub cut: Vec<String>,
    /// Larger images that the pack's own version didn't use anymore. What was cut out of them
    /// makes the converted pack look different from the original.
    pub revived: Vec<String>,
    /// Images that were put together from smaller textures.
    pub assembled: Vec<String>,
    /// Files whose contents were adapted.
    pub adapted: Vec<String>,
    /// What needs attention, by file. Sorted.
    pub notes: Vec<Note>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Note {
    pub path: String,
    pub issue: Issue,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Issue {
    /// The version has no such file, so it has no effect.
    Unused,
    /// The image has other proportions than the one of the game.
    Shape {
        pack: (u32, u32),
        game: (u32, u32),
    },
    /// Some parts of an image can't be converted, because they looked different.
    Layout(usize),
    /// The image has a size that can't be divided into its parts.
    SheetSize(u32, u32),
    MissingModel(String),
    MissingTexture(String),
    /// Block states that the game's own file doesn't know.
    States(Vec<String>),
    /// Models that depend on the state of an item, which work differently now.
    ItemOverrides,
    /// The game chooses the model of this item in a way that can't be converted.
    ItemDefinition,
    /// Parts of the pack for certain versions only.
    Overlays,
    Unreadable(String),
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unused => write!(f, "this version doesn't use it"),
            Self::Shape { pack, game } => write!(
                f,
                "is {}×{}, but the game's image is {}×{}, so its parts may be in other places",
                pack.0, pack.1, game.0, game.1
            ),
            Self::Layout(1) => write!(f, "one part of it had another layout and wasn't converted"),
            Self::Layout(count) => {
                write!(
                    f,
                    "{count} parts of it had another layout and weren't converted"
                )
            }
            Self::SheetSize(width, height) => {
                write!(
                    f,
                    "is {width}×{height}, which can't be divided into its parts"
                )
            }
            Self::MissingModel(name) => write!(f, "uses the model {name}, which doesn't exist"),
            Self::MissingTexture(name) => {
                write!(f, "uses the texture {name}, which doesn't exist")
            }
            Self::States(names) => write!(
                f,
                "depends on block states that may not exist: {}",
                names.join(", ")
            ),
            Self::ItemOverrides => write!(
                f,
                "changes with the state of the item, which works differently in this version"
            ),
            Self::ItemDefinition => {
                write!(f, "chooses its model in a way that can't be converted")
            }
            Self::Overlays => write!(
                f,
                "has overlays for certain versions, which were copied unchanged"
            ),
            Self::Unreadable(error) => write!(f, "couldn't be read: {error}"),
        }
    }
}

impl Port {
    /// Converts a pack for a version of the game. `game` is the jar of that version, and
    /// `target` its resource format. Unsaved changes of the pack are included.
    pub fn new(pack: &mut Pack, game: &mut Pack, target: Format) -> Result<Self> {
        let formats = match pack.info() {
            Ok(info) => info.and_then(|info| info.formats),
            Err(_) => None,
        };
        let source = match formats {
            Some(formats) => (formats.min.major, formats.max.major),
            None => {
                let format = guess_format(pack).unwrap_or(target.major);
                (format, format)
            }
        };
        let files = pack
            .entries()
            .map(|path| (path.to_owned(), Content::Original(path.to_owned())))
            .collect();
        let mut conversion = Conversion {
            pack,
            game,
            source,
            target,
            files,
            renamed: BTreeMap::new(),
            finished: HashSet::new(),
            uses: HashMap::new(),
            report: Report::default(),
        };
        // Models that are made for older versions need the older names as well.
        if target.major < ITEM_DEFINITIONS {
            conversion.convert_item_definitions()?;
        }
        conversion.rename_files();
        conversion.cut_sheets()?;
        conversion.assemble_sheets()?;
        if target.major >= ITEM_DEFINITIONS {
            conversion.make_item_definitions()?;
        }
        conversion.adapt_json()?;
        conversion.write_metadata()?;
        conversion.check()?;

        let Conversion {
            files,
            renamed,
            mut report,
            ..
        } = conversion;
        report.renamed = renamed.into_iter().collect();
        report.notes.sort();
        report.notes.dedup();
        Ok(Self { files, report })
    }

    pub fn report(&self) -> &Report {
        &self.report
    }

    /// The paths of all files in the converted pack, sorted.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// Writes the converted pack to a new folder, or to an archive if the path ends with
    /// `.zip`. Fails if something exists there. `pack` must be the pack that was converted.
    pub fn write(&self, pack: &mut Pack, path: &Path) -> Result<()> {
        let files = self.files.iter().map(|(name, content)| {
            let bytes = match content {
                Content::Original(original) => pack.read(original)?,
                Content::New(bytes) => bytes.clone(),
            };
            Ok((name.as_str(), bytes))
        });
        write_new(path, files)
    }
}

/// The state of a conversion in progress.
struct Conversion<'a> {
    pack: &'a mut Pack,
    game: &'a mut Pack,
    /// The oldest and newest format that the pack was made for.
    source: (u32, u32),
    target: Format,
    files: BTreeMap<String, Content>,
    /// New names by old name.
    renamed: BTreeMap<String, String>,
    /// New files that refer to others by their new names already.
    finished: HashSet<String>,
    /// The models and textures that each file of the converted pack uses.
    uses: HashMap<String, Vec<String>>,
    report: Report,
}

impl Conversion<'_> {
    fn note(&mut self, path: &str, issue: Issue) {
        let path = path.to_owned();
        self.report.notes.push(Note { path, issue });
    }

    fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        match self.files.get(path) {
            Some(Content::Original(original)) => self.pack.read(original),
            Some(Content::New(bytes)) => Ok(bytes.clone()),
            None => Err(Error::MissingEntry(path.to_owned())),
        }
    }

    /// Reads and parses a file. If that fails, it is noted and the file stays as it is.
    fn read_json(&mut self, path: &str) -> Result<Option<Value>> {
        let bytes = self.read(path)?;
        match parse_json(&bytes) {
            Ok(json) => Ok(Some(json)),
            Err(error) => {
                self.note(path, Issue::Unreadable(error.to_string()));
                Ok(None)
            }
        }
    }

    fn write_json(&mut self, path: &str, json: &Value) -> Result<()> {
        let mut bytes = serde_json::to_vec_pretty(json)?;
        bytes.push(b'\n');
        self.files.insert(path.to_owned(), Content::New(bytes));
        Ok(())
    }

    /// Decodes an image of the converted pack, or the first frame if it is animated.
    fn read_image(&mut self, path: &str) -> Result<Option<RgbaImage>> {
        let metadata = format!("{path}.mcmeta");
        let metadata = self.files.contains_key(&metadata).then_some(metadata);
        let metadata = metadata.map(|path| self.read(&path)).transpose()?;
        match Texture::decode(&self.read(path)?, metadata.as_deref()) {
            Ok(texture) => Ok(Some(texture.thumbnail(u32::MAX))),
            Err(error) => {
                self.note(path, Issue::Unreadable(error.to_string()));
                Ok(None)
            }
        }
    }

    fn write_image(&mut self, path: &str, image: &RgbaImage) -> Result<()> {
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, ImageFormat::Png)?;
        self.files
            .insert(path.to_owned(), Content::New(png.into_inner()));
        Ok(())
    }

    /// Removes a texture that was converted into something else.
    fn remove_texture(&mut self, path: &str) {
        self.files.remove(path);
        self.files.remove(&format!("{path}.mcmeta"));
    }

    fn crosses(&self, format: u32) -> bool {
        (self.source.0 < format) != (self.target.major < format)
    }

    /// Renames textures, models and blockstates to what the game calls them.
    fn rename_files(&mut self) {
        // References in most files are changed later. Textures that others mention, such as
        // OptiFine rules, stay available under their old names too.
        let adapted = mentioned_in(self.pack, is_adapted);
        let fixed = mentioned_in(self.pack, |path| !is_adapted(path));

        let mut files: Vec<&String> = self.files.keys().collect();
        // If a pack has the same file under several old names, the latest one counts.
        files.sort_by_cached_key(|path| Reverse(age(path)));
        let mut renames: BTreeMap<String, String> = BTreeMap::new();
        let mut taken = HashSet::new();
        for old in files {
            let new = self.new_name(old).or_else(|| {
                // The game loads textures for models only from certain folders.
                let is_used = adapted.contains(old) || fixed.contains(old);
                let is_own = is_used && !self.game.contains(old);
                self.in_model_folder(old).filter(|_| is_own)
            });
            let Some(new) = new.filter(|new| taken.insert(new.clone())) else {
                continue;
            };
            // Images that shader packs and glowing textures have next to the actual one.
            for suffix in ["_n.png", "_s.png", "_e.png"] {
                let extra = |path: &str| Some(format!("{}{suffix}", path.strip_suffix(".png")?));
                if let (Some(old), Some(new)) = (extra(old), extra(&new))
                    && self.files.contains_key(&old)
                    && !self.game.contains(&old)
                    && self.new_name(&old).is_none()
                    && taken.insert(new.clone())
                {
                    renames.insert(old, new);
                }
            }
            renames.insert(old.clone(), new);
        }
        // A new name is free if the pack has no such file, or if that one is renamed as well.
        loop {
            let is_free = |new: &String| !self.files.contains_key(new) || renames.contains_key(new);
            let blocked: Vec<String> = renames
                .iter()
                .filter(|(_, new)| !is_free(new))
                .map(|(old, _)| old.clone())
                .collect();
            if blocked.is_empty() {
                break;
            }
            renames.retain(|old, _| !blocked.contains(old));
        }

        // All at once, because files can swap their names.
        let mut moved = Vec::new();
        for (old, new) in &renames {
            for extension in ["", ".mcmeta"] {
                let name = format!("{old}{extension}");
                let content = match fixed.contains(old) {
                    true => self.files.get(&name).cloned(),
                    false => self.files.remove(&name),
                };
                moved.extend(content.map(|content| (format!("{new}{extension}"), content)));
            }
        }
        self.files.extend(moved);
        self.renamed = renames;
    }

    /// The name of a file in the target version, if it has another one there.
    fn new_name(&self, path: &str) -> Option<String> {
        let is_model = !path.starts_with(TEXTURES);
        // Only then can the same name mean something else.
        if self.game.contains(path) && !(is_model && self.crosses(FLATTENING)) {
            return None;
        }
        let new = find_name(path, era(self.source.0), era(self.target.major), |path| {
            self.game.contains(path)
        });
        new.filter(|new| new != path)
    }

    /// Where the target version looks for a pack's own texture of a block or item.
    fn in_model_folder(&self, path: &str) -> Option<String> {
        let name = path.strip_prefix(TEXTURES)?.strip_suffix(".png")?;
        MODEL_TEXTURES.iter().find_map(|(old, new)| {
            let (from, to) = match self.target.major < FLATTENING {
                true => (new, old),
                false => (old, new),
            };
            let name = name.strip_prefix(from)?;
            Some(format!("{TEXTURES}{to}{name}.png"))
        })
    }

    /// Cuts images that hold many small ones into the separate textures of newer versions.
    ///
    /// Packs often still have sheets that their own version doesn't use anymore. Those are
    /// converted too, as far as it is clear what they contain.
    fn cut_sheets(&mut self) -> Result<()> {
        let source = self.source.0;
        for sheet in SHEETS.iter() {
            if !self.files.contains_key(&sheet.path) {
                continue;
            }
            let parts: Vec<(&Part, String)> = sheet
                .parts
                .iter()
                .filter_map(|part| Some((part, self.name_in_game(&part.texture)?)))
                .filter(|(_, name)| !self.files.contains_key(name))
                .collect();
            if parts.is_empty() {
                continue;
            }
            let Some(image) = self.read_image(&sheet.path)? else {
                continue;
            };
            let (mut other_layout, mut fits, mut is_leftover) = (0, true, false);
            for (part, name) in parts {
                // Otherwise, nobody knows for which older version the sheet was made. That
                // includes 1.13 and 1.14, which have the same format. Only one has sheets.
                let is_current = source < part.since;
                let format = is_current.then_some(source);
                let size = sheet.original_size(&image, format);
                let texture = sheet.cut(&image, size, part);
                if texture.is_none() && sheet.contains(size, part) {
                    fits = false;
                    continue;
                }
                let is_blank = texture.as_ref().is_none_or(is_empty);

                let is_absent = match format {
                    Some(format) => format < part.first,
                    None => part.moved || is_blank,
                };
                if is_absent {
                    // Something else may have been in this place.
                    other_layout += usize::from(part.moved && !is_blank);
                    continue;
                }
                let Some(texture) = texture else {
                    continue;
                };
                self.write_image(&name, &texture)?;
                // The game takes this from the pack that has the texture. It tells how to
                // stretch buttons, for example.
                let metadata = format!("{name}.mcmeta");
                if self.game.contains(&metadata) {
                    let bytes = self.game.read(&metadata)?;
                    self.files.insert(metadata, Content::New(bytes));
                }
                self.report.cut.push(name);
                is_leftover |= !is_current && part.since != FLATTENING;
            }
            if !fits {
                let (width, height) = image.dimensions();
                self.note(&sheet.path, Issue::SheetSize(width, height));
            } else if !self.game.contains(&sheet.path) {
                self.remove_texture(&sheet.path);
            }
            if other_layout > 0 {
                self.note(&sheet.path, Issue::Layout(other_layout));
            }
            if is_leftover {
                self.report.revived.push(sheet.path.clone());
            }
        }
        Ok(())
    }

    /// Puts the images together that held many small textures in older versions.
    fn assemble_sheets(&mut self) -> Result<()> {
        for sheet in SHEETS.iter() {
            if !self.game.contains(&sheet.path) {
                continue;
            }
            let parts: Vec<&Part> = sheet
                .parts
                .iter()
                .filter(|part| part.first <= self.target.major && part.since <= self.source.1)
                .filter(|part| self.name_in_game(&part.texture).is_none())
                .collect();
            if parts.is_empty() {
                continue;
            }
            let mut images = Vec::new();
            for part in parts {
                let name = match self.files.contains_key(&part.texture) {
                    true => Some(part.texture.clone()),
                    false => name_in_version(&part.texture, |path| self.files.contains_key(path)),
                };
                if let Some(name) = name
                    && let Some(image) = self.read_image(&name)?
                {
                    self.remove_texture(&name);
                    images.push((part, image));
                }
            }
            let has_background = self.files.contains_key(&sheet.path);
            let background = match has_background {
                true => self.read_image(&sheet.path)?,
                false => None,
            };
            if images.is_empty() && background.is_none() {
                continue;
            }
            let default = Texture::load(self.game, &sheet.path)?.image;
            if let Some(image) = sheet.assemble(&default, background.as_ref(), &images) {
                self.write_image(&sheet.path, &image)?;
                self.report.assembled.push(sheet.path.clone());
            }
        }
        Ok(())
    }

    fn name_in_game(&self, path: &str) -> Option<String> {
        match self.game.contains(path) {
            true => Some(path.to_owned()),
            false => name_in_version(path, |path| self.game.contains(path)),
        }
    }

    /// The names of the items that have a file in this folder.
    fn items_in(&self, folder: &str) -> Vec<String> {
        let name = |path: &String| {
            let name = path.strip_prefix(folder)?.strip_suffix(".json")?;
            Some(name.to_owned())
        };
        self.files.keys().filter_map(name).collect()
    }

    /// Since 1.21.4, a separate file says which model an item has. Before, it was always the
    /// one with the name of the item. This makes sure that the game still finds those.
    fn make_item_definitions(&mut self) -> Result<()> {
        if !self.crosses(ITEM_DEFINITIONS) {
            return Ok(());
        }
        for item in self.items_in(ITEM_MODELS) {
            let model = format!("{ITEM_MODELS}{item}.json");
            let file = format!("{ITEMS}{item}.json");
            let Some(json) = self.read_json(&model)? else {
                continue;
            };
            if json.get("overrides").is_some() {
                self.note(&model, Issue::ItemOverrides);
            }
            if self.files.contains_key(&file) || !self.game.contains(&file) {
                continue;
            }
            let mut definition = parse_json(&self.game.read(&file)?)?;
            let mut uses_model = false;
            visit(&file, &mut definition, "", |reference| {
                uses_model |= reference.path() == model;
            });
            if uses_model {
                continue;
            }
            match simple_model(&mut definition) {
                Some(name) => {
                    *name = format!("minecraft:item/{item}");
                    self.write_json(&file, &definition)?;
                    self.uses.insert(file.clone(), vec![model]);
                    self.finished.insert(file.clone());
                    self.report.adapted.push(file);
                }
                None => self.note(&model, Issue::ItemDefinition),
            }
        }
        Ok(())
    }

    /// The opposite of [`Self::make_item_definitions`].
    fn convert_item_definitions(&mut self) -> Result<()> {
        for item in self.items_in(ITEMS) {
            let model = format!("{ITEM_MODELS}{item}.json");
            let file = format!("{ITEMS}{item}.json");
            let Some(mut definition) = self.read_json(&file)? else {
                continue;
            };
            let Some(name) = simple_model(&mut definition).cloned() else {
                self.note(&file, Issue::ItemDefinition);
                continue;
            };
            self.files.remove(&file);
            let is_own = name.strip_prefix("minecraft:").unwrap_or(&name) == format!("item/{item}");
            if !is_own && !self.files.contains_key(&model) {
                self.write_json(&model, &json!({ "parent": name }))?;
                self.report.adapted.push(model);
            }
        }
        Ok(())
    }

    /// Changes the names inside JSON files, and the parts of blockstates that 1.13 changed.
    fn adapt_json(&mut self) -> Result<()> {
        let files: Vec<String> = self
            .files
            .keys()
            .filter(|path| path.starts_with("assets/") && path.ends_with(".json"))
            .cloned()
            .collect();
        let mut generated = generated_textures(self.game);
        generated.extend(generated_textures(self.pack));
        for file in files {
            if !is_adapted(&file) || self.finished.contains(&file) {
                continue;
            }
            let kind = file.split('/').nth(2).unwrap_or_default();
            let is_blockstate = kind == "blockstates";
            let Some(mut json) = self.read_json(&file)? else {
                continue;
            };
            let folder = |format: u32| match is_blockstate && format < FLATTENING {
                true => "block/",
                false => "",
            };
            let (old_folder, new_folder) = (folder(self.source.0), folder(self.target.major));
            let mut changed = false;
            let (mut missing, mut uses) = (Vec::new(), Vec::new());
            visit(&file, &mut json, old_folder, |mut reference| {
                let old = reference.path();
                match self.find(&old) {
                    Some(new) => {
                        let folder = if reference.kind() == Kind::Texture {
                            if kind == "particles" { "particle/" } else { "" }
                        } else {
                            new_folder
                        };
                        changed |= reference.set_path(&new, folder);
                        uses.push(new);
                    }
                    // Nothing is known about the files of mods, and some models are built in.
                    None if old.starts_with(ASSETS)
                        && !old.contains("/models/builtin/")
                        && !generated.contains(&old) =>
                    {
                        let name = reference.text().to_owned();
                        missing.push(match reference.kind() {
                            Kind::Model => Issue::MissingModel(name),
                            Kind::Texture => Issue::MissingTexture(name),
                        });
                    }
                    None => {}
                }
            });
            self.uses.insert(file.clone(), uses);
            for issue in missing {
                self.note(&file, issue);
            }
            if is_blockstate && self.crosses(FLATTENING) {
                changed |= self.convert_variants(&mut json);
                self.check_states(&file, &json)?;
            }
            if changed {
                self.write_json(&file, &json)?;
                if !self.report.adapted.contains(&file) {
                    self.report.adapted.push(file);
                }
            }
        }
        Ok(())
    }

    /// Finds the current path of a model or texture that a file of the original pack uses.
    fn find(&self, path: &str) -> Option<String> {
        let exists = |path: &str| self.files.contains_key(path) || self.game.contains(path);
        if let Some(new) = self.renamed.get(path) {
            return Some(new.clone());
        }
        if self.pack.contains(path) && self.files.contains_key(path) {
            return Some(path.to_owned());
        }
        self.new_name(path)
            .or_else(|| exists(path).then(|| path.to_owned()))
            .or_else(|| {
                let new = find_name(path, era(self.source.0), era(self.target.major), exists);
                new.or_else(|| self.in_model_folder(path).filter(|path| exists(path)))
            })
    }

    /// Blocks without states had a variant called `normal` before 1.13. Now its name is empty.
    fn convert_variants(&self, json: &mut Value) -> bool {
        let (old, new) = match self.target.major < FLATTENING {
            true => ("", "normal"),
            false => ("normal", ""),
        };
        let Some(variants) = json.get_mut("variants").and_then(Value::as_object_mut) else {
            return false;
        };
        match variants.remove(old) {
            Some(variant) if !variants.contains_key(new) => {
                variants.insert(new.to_owned(), variant);
                true
            }
            _ => false,
        }
    }

    /// Notes states that the game's version of a blockstate file doesn't mention. 1.13 renamed
    /// many, and made separate blocks out of others.
    fn check_states(&mut self, file: &str, json: &Value) -> Result<()> {
        if !self.game.contains(file) {
            return Ok(());
        }
        let default = parse_json(&self.game.read(file)?)?;
        let known = states(&default);
        let unknown: Vec<String> = states(json).difference(&known).cloned().collect();
        if !unknown.is_empty() {
            self.note(file, Issue::States(unknown));
        }
        Ok(())
    }

    /// Declares the target version in `pack.mcmeta`.
    fn write_metadata(&mut self) -> Result<()> {
        const FILE: &str = "pack.mcmeta";
        let json = match self.files.contains_key(FILE) {
            true => self.read_json(FILE)?,
            false => None,
        };
        let mut json = json.unwrap_or_else(|| json!({}));
        if !json["pack"].is_object() {
            json["pack"] = json!({ "description": self.pack.name() });
        }
        if let Some(pack) = json["pack"].as_object_mut() {
            let all = [
                "pack_format",
                "supported_formats",
                "min_format",
                "max_format",
            ];
            for key in all {
                pack.remove(key);
            }
            let format = self.target.major;
            if format < FORMAT_RANGES {
                pack.insert("pack_format".to_owned(), format.into());
            } else {
                pack.insert("min_format".to_owned(), format.into());
                pack.insert("max_format".to_owned(), format.into());
            }
        }
        if json.get("overlays").is_some() {
            self.note(FILE, Issue::Overlays);
        }
        self.write_json(FILE, &json)
    }

    /// Notes files that have no effect in the target version, or not the intended one.
    fn check(&mut self) -> Result<()> {
        let fixed = mentioned_in(self.pack, |path| !is_adapted(path));
        // The game loads files that it knows by name, and those that they use. Nothing is known
        // about which files mods load.
        let paths: Vec<String> = self.files.keys().cloned().collect();
        let explained: HashSet<String> = self
            .report
            .notes
            .iter()
            .filter(|note| matches!(note.issue, Issue::SheetSize(..) | Issue::ItemDefinition))
            .map(|note| note.path.clone())
            .collect();
        let mut loaded: HashSet<String> = HashSet::new();
        let mut open: Vec<String> = paths
            .iter()
            .filter(|path| {
                self.game.contains(path) || fixed.contains(*path) || !path.starts_with(ASSETS)
            })
            .cloned()
            .collect();
        while let Some(path) = open.pop() {
            if loaded.insert(path.clone()) {
                open.extend(self.uses.get(&path).into_iter().flatten().cloned());
            }
        }
        // Folders that the game doesn't have at all belong to OptiFine or other mods.
        let folder = |path: &str| {
            let mut parts = path.strip_prefix(TEXTURES)?.split('/');
            let first = parts.next()?;
            parts.next().map(|_| first.to_owned())
        };
        let known: HashSet<String> = self.game.entries().filter_map(folder).collect();
        let is_old = |name: &str| {
            MODEL_TEXTURES.iter().any(|(old, new)| {
                [old, new]
                    .iter()
                    .any(|folder| folder.trim_end_matches('/') == name)
            })
        };
        for path in paths {
            let is_texture = path.starts_with(TEXTURES) && path.ends_with(".png");
            let is_model = path.ends_with(".json")
                && ["models/", "blockstates/", "items/"].iter().any(|folder| {
                    path[..]
                        .strip_prefix(ASSETS)
                        .is_some_and(|path| path.starts_with(folder))
                });
            if !is_texture && !is_model {
                continue;
            }
            if !self.game.contains(&path) {
                let is_known = !is_texture
                    || folder(&path).is_none_or(|name| known.contains(&name) || is_old(&name));
                let is_extra = ["_n.png", "_s.png", "_e.png"].iter().any(|suffix| {
                    path.strip_suffix(suffix)
                        .is_some_and(|name| self.files.contains_key(&format!("{name}.png")))
                });
                if is_known
                    && !is_extra
                    && !loaded.contains(&path)
                    && !explained.contains(&path)
                    && !path.starts_with(PANORAMA)
                {
                    self.note(&path, Issue::Unused);
                }
            } else if is_texture {
                self.check_shape(&path)?;
            }
        }
        // Mistakes in files that aren't used don't matter.
        let unused: HashSet<String> = self
            .report
            .notes
            .iter()
            .filter(|note| note.issue == Issue::Unused)
            .map(|note| note.path.clone())
            .collect();
        self.report
            .notes
            .retain(|note| note.issue == Issue::Unused || !unused.contains(&note.path));
        Ok(())
    }

    fn check_shape(&mut self, path: &str) -> Result<()> {
        let metadata = format!("{path}.mcmeta");
        // The proportions of animated textures depend on their number of frames.
        if self.files.contains_key(&metadata) || self.game.contains(&metadata) {
            return Ok(());
        }
        let size = |png: Vec<u8>| {
            ImageReader::with_format(Cursor::new(png), ImageFormat::Png).into_dimensions()
        };
        let game = size(self.game.read(path)?)?;
        match size(self.read(path)?) {
            Ok(pack) => {
                let product = |a: u32, b: u32| u64::from(a) * u64::from(b);
                if product(pack.0, game.1) != product(pack.1, game.0) {
                    self.note(path, Issue::Shape { pack, game });
                }
            }
            Err(error) => self.note(path, Issue::Unreadable(error.to_string())),
        }
        Ok(())
    }
}

fn era(format: u32) -> Era {
    match format < FLATTENING {
        true => Era::Before1_13,
        false => Era::Since1_13,
    }
}

/// Whether the references in a file are changed when the files they refer to are renamed.
fn is_adapted(path: &str) -> bool {
    let kind = path.split('/').nth(2);
    path.ends_with(".json") && kind.is_some_and(|kind| ADAPTED.contains(&kind))
}

/// The game has the images behind the title screen, but not in its jar.
const PANORAMA: &str = "assets/minecraft/textures/gui/title/background/panorama";

/// The format of a pack that doesn't say, which is common for jars.
fn guess_format(pack: &mut Pack) -> Option<u32> {
    let version = pack.read("version.json").ok();
    if let Some(format) = version.and_then(|json| Format::from_version_json(&json)) {
        return Some(format.major);
    }
    // The old folder names give away the oldest packs.
    let start = format!("{TEXTURES}blocks/");
    let is_old = pack.textures().any(|path| path.starts_with(&start));
    is_old.then_some(FLATTENING - 1)
}

/// The textures that the game makes itself by coloring others, such as armor trims on items.
fn generated_textures(pack: &mut Pack) -> HashSet<String> {
    let is_atlas = |path: &&str| path.split('/').nth(2) == Some("atlases");
    let atlases: Vec<String> = pack.entries().filter(is_atlas).map(str::to_owned).collect();
    let mut generated = HashSet::new();
    for atlas in atlases {
        let Ok(json) = pack.read(&atlas).and_then(|bytes| parse_json(&bytes)) else {
            continue;
        };
        for source in json["sources"].as_array().into_iter().flatten() {
            let separator = source["separator"].as_str().unwrap_or("_");
            let colors = source["permutations"].as_object().into_iter().flatten();
            for (color, _) in colors {
                for texture in source["textures"].as_array().into_iter().flatten() {
                    let name = texture.as_str().unwrap_or_default();
                    let (namespace, name) = name.split_once(':').unwrap_or(("minecraft", name));
                    generated.insert(format!(
                        "assets/{namespace}/textures/{name}{separator}{color}.png"
                    ));
                }
            }
        }
    }
    generated
}

/// The model of an item definition that always shows the same one.
fn simple_model(definition: &mut Value) -> Option<&mut String> {
    let model = definition.get_mut("model")?;
    let kind = model.get("type")?.as_str()?;
    if kind.strip_prefix("minecraft:").unwrap_or(kind) != "model" {
        return None;
    }
    match model.get_mut("model")? {
        Value::String(name) => Some(name),
        _ => None,
    }
}

/// The names of the states that a blockstate file depends on.
fn states(json: &Value) -> BTreeSet<String> {
    fn conditions(json: &Value, states: &mut BTreeSet<String>) {
        match json {
            Value::Array(items) => items.iter().for_each(|item| conditions(item, states)),
            Value::Object(fields) => {
                for (key, value) in fields {
                    match value {
                        Value::Array(_) | Value::Object(_) => conditions(value, states),
                        _ => {
                            states.insert(key.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut states = BTreeSet::new();
    let variants = json["variants"].as_object();
    for variant in variants.into_iter().flat_map(|variants| variants.keys()) {
        let pairs = variant.split(',').filter_map(|state| state.split_once('='));
        states.extend(pairs.map(|(name, _)| name.trim().to_owned()));
    }
    for case in json["multipart"].as_array().into_iter().flatten() {
        conditions(&case["when"], &mut states);
    }
    states
}
