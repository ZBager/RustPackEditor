//! Converting packs to other versions of the game, newer or older.
//!
//! [`Port::new`] works out what the converted pack looks like without changing anything, and
//! [`Port::write`] saves it as a new pack.

mod blocks;
mod items;
mod layouts;
mod patterns;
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
    Error, Format, FormatRange, Pack, Result, Texture, encode_png,
    metadata::parse_json,
    names::{Era, add_mentioned, age, find_name, mentions, name_in_version},
    pack::write_new,
};
use blocks::{RULES, Rule, Side};
use items::{Model, Override, Overrides};
use layouts::{LAYOUTS, Layout, NARROW_TABS, TABS};
use patterns::{PATTERNS, TRANSPARENT_PATTERNS};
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
/// 26.2 made beds and signs normal blocks. Their models were empty before.
const MODELED_SIGNS: u32 = 88;

/// 1.20.2 replaced the image with the creative tabs with one for each tab.
const TAB_SPRITES: u32 = 18;

const BLOCKSTATES: &str = "assets/minecraft/blockstates/";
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

/// A blockstate file of the pack whose states are in other files in the target version.
struct TakenBlock {
    path: String,
    json: Value,
    is_used: bool,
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
    /// Textures that kept their name, but have their parts in other places now, or show them in
    /// another way.
    pub converted: Vec<String>,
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
    /// Models that depend on something that this version doesn't know.
    ItemOverrides,
    /// The game chooses the model of this item in a way that can't be converted.
    ItemDefinition,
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
                "changes with something that this version doesn't know, so a part of it is missing"
            ),
            Self::ItemDefinition => {
                write!(
                    f,
                    "chooses its model in a way that can't be converted completely"
                )
            }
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
        let mut files: BTreeMap<String, Content> = pack
            .entries()
            .map(|path| (path.to_owned(), Content::Original(path.to_owned())))
            .collect();
        let source = apply_overlays(pack, &mut files, source, target).unwrap_or(source);
        let original = files.keys().cloned().collect();
        let mut conversion = Conversion {
            pack,
            game,
            source,
            target,
            files,
            original,
            renamed: BTreeMap::new(),
            finished: HashSet::new(),
            other_blocks: Vec::new(),
            has_narrow_tabs: false,
            uses: HashMap::new(),
            report: Report::default(),
        };
        // Models that are made for older versions need the older names as well.
        if target.major < ITEM_DEFINITIONS {
            conversion.convert_item_definitions()?;
        }
        let blocks = conversion.take_blocks()?;
        conversion.rename_files()?;
        conversion.convert_layouts()?;
        conversion.convert_patterns()?;
        conversion.narrow_tabs()?;
        conversion.cut_sheets()?;
        conversion.assemble_sheets()?;
        conversion.widen_tabs()?;
        if target.major >= ITEM_DEFINITIONS {
            conversion.make_item_definitions()?;
        }
        conversion.convert_blocks(blocks)?;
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
    /// The paths that the pack had before the conversion.
    original: HashSet<String>,
    /// New names by old name.
    renamed: BTreeMap<String, String>,
    /// New files that refer to others by their new names already.
    finished: HashSet<String>,
    /// Blockstate files that were left out, because their names stand for another block.
    other_blocks: Vec<String>,
    /// Whether the pack has the image with the tabs of the creative inventory in the layout
    /// since 1.19.3.
    has_narrow_tabs: bool,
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
        let png = encode_png(image)?;
        self.files.insert(path.to_owned(), Content::New(png));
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
    fn rename_files(&mut self) -> Result<()> {
        // References in most files are changed later. Textures that others mention, such as
        // OptiFine rules, stay available under their old names too.
        let adapted = self.mentioned_in(is_adapted)?;
        let fixed = self.mentioned_in(|path| !is_adapted(path))?;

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
            // A block that only has the same name by chance doesn't matter in the other version.
            let is_other = |new: &str| new.starts_with(BLOCKSTATES) && self.crosses(FLATTENING);
            let is_free = |new: &String| {
                !self.files.contains_key(new) || renames.contains_key(new) || is_other(new)
            };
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
        self.renamed.extend(renames);
        Ok(())
    }

    /// The textures that some of the files mention.
    fn mentioned_in(&mut self, include: impl Fn(&str) -> bool) -> Result<HashSet<String>> {
        let files = self.files.keys().filter(|path| mentions(path));
        let files: Vec<String> = files.filter(|path| include(path)).cloned().collect();
        let mut mentioned = HashSet::new();
        for file in files {
            let bytes = self.read(&file)?;
            add_mentioned(&file, &bytes, &mut mentioned);
        }
        Ok(mentioned)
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
                    // These have the current layout already, or it isn't clear which one.
                    _ if sheet.path == TABS && part.moved => !self.has_narrow_tabs || is_blank,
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
                .filter(|part| part.first <= self.target.major || sheet.path == TABS)
                .filter(|part| part.since <= self.source.1)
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
            let mut default = Texture::load(self.game, &sheet.path)?.image;
            if sheet.path == TABS && self.target.major < NARROW_TABS {
                // They become wider at the end.
                default = layouts::narrow_tabs(&default).unwrap_or(default);
                self.has_narrow_tabs = true;
            }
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
    /// one with the name of the item, or one of its overrides. This makes sure that the game
    /// still finds those.
    fn make_item_definitions(&mut self) -> Result<()> {
        if !self.crosses(ITEM_DEFINITIONS) {
            return self.update_item_definitions();
        }
        for item in self.items_in(ITEM_MODELS) {
            let path = format!("{ITEM_MODELS}{item}.json");
            let file = format!("{ITEMS}{item}.json");
            if self.files.contains_key(&file) {
                continue;
            }
            let Some(mut json) = self.read_json(&path)? else {
                continue;
            };
            let old_list = json
                .as_object_mut()
                .and_then(|json| json.shift_remove("overrides"));
            let mut changed = old_list.is_some();
            let mut list = Vec::new();
            for entry in old_list.iter().filter_map(Value::as_array).flatten() {
                let is_item = self.game.contains(&file);
                let Some((conditions, name)) = Override::parse(entry, &item) else {
                    if is_item {
                        self.note(&path, Issue::ItemOverrides);
                    }
                    continue;
                };
                match self.find(&model_path(&name)) {
                    Some(model) => list.push(Override {
                        conditions,
                        model: self.model(&model)?,
                    }),
                    None if is_item => self.note(&path, Issue::MissingModel(name)),
                    None => {}
                }
            }
            if self.game.contains(&file) {
                let game = parse_json(&self.game.read(&file)?)?;
                let model = self.model(&path)?;
                if let Some(mut definition) = items::definition(&item, &model, &list, &game) {
                    let mut uses = Vec::new();
                    visit(&file, &mut definition, "", |reference| {
                        uses.push(reference.path());
                    });
                    self.write_json(&file, &definition)?;
                    self.uses.insert(file.clone(), uses);
                    self.finished.insert(file.clone());
                    self.report.adapted.push(file);
                }
            } else if let Some(item) = item.strip_suffix("_in_hand") {
                // The file of the item itself says how it looks in a hand.
                let file = format!("{ITEMS}{item}.json");
                if self.game.contains(&file) {
                    let game = parse_json(&self.game.read(&file)?)?;
                    let is_known =
                        |entry: &Override| items::mentions_model(&game, &entry.model.name);
                    if !list.iter().all(is_known) {
                        self.note(&path, Issue::ItemOverrides);
                    }
                }
            }
            // Special models don't need this anymore, and the game doesn't know it.
            if json["parent"].as_str().is_some_and(is_drawn_by_game) {
                changed |= json
                    .as_object_mut()
                    .and_then(|json| json.shift_remove("parent"))
                    .is_some();
            }
            if changed {
                self.write_json(&path, &json)?;
                self.report.adapted.push(path);
            }
        }
        Ok(())
    }

    /// Changes files that choose the model of an item for a version that also has them.
    fn update_item_definitions(&mut self) -> Result<()> {
        self.remove_other_beds();
        for item in self.items_in(ITEMS) {
            let file = format!("{ITEMS}{item}.json");
            if !self.game.contains(&file) {
                continue;
            }
            let Some(mut json) = self.read_json(&file)? else {
                continue;
            };
            let old = json.clone();
            let game = parse_json(&self.game.read(&file)?)?;
            if !items::update_special_models(&mut json, &game) {
                // The game can't read the file at all then. Its own one does the same, unless
                // there is more in it.
                self.files.remove(&file);
                if items::overrides(&item, &old).0.list.is_empty() {
                    continue;
                }
                self.note(&file, Issue::ItemDefinition);
            } else if json != old {
                self.write_json(&file, &json)?;
                self.report.adapted.push(file);
            }
        }
        Ok(())
    }

    /// The items of beds show the models of the blocks, or have special ones in versions where
    /// the blocks have none. Only the game's own files fit.
    fn remove_other_beds(&mut self) {
        if self.crosses(MODELED_SIGNS) {
            self.files
                .retain(|path, _| !(path.starts_with(ITEMS) && path.ends_with("_bed.json")));
        }
    }

    /// The opposite of [`Self::make_item_definitions`].
    fn convert_item_definitions(&mut self) -> Result<()> {
        self.remove_other_beds();
        let mut used = HashSet::new();
        for path in self.adapted_files() {
            if kind(&path) != "items"
                && let Some(mut json) = self.read_json(&path)?
            {
                visit(&path, &mut json, "", |reference| {
                    used.insert(reference.path());
                });
            }
        }
        for item in self.items_in(ITEMS) {
            let file = format!("{ITEMS}{item}.json");
            let Some(definition) = self.read_json(&file)? else {
                continue;
            };
            let (list, in_hand) = items::overrides(&item, &definition);
            if list.base.is_none() {
                self.note(&file, Issue::ItemDefinition);
                continue;
            }
            self.files.remove(&file);
            if !list.is_exact {
                let path = format!("{ITEM_MODELS}{item}.json");
                self.note(&path, Issue::ItemDefinition);
            }
            self.write_overrides(&item, list, &used)?;
            let hand = format!("{item}_in_hand");
            if let Some(list) = in_hand
                && self.game.contains(&format!("{ITEM_MODELS}{hand}.json"))
            {
                self.write_overrides(&hand, list, &used)?;
            }
        }
        Ok(())
    }

    /// Makes the model with the name of an item show the right ones. `used` are the models that
    /// other files refer to.
    fn write_overrides(
        &mut self,
        item: &str,
        overrides: Overrides,
        used: &HashSet<String>,
    ) -> Result<()> {
        let Overrides {
            base: Some(base),
            mut list,
            ..
        } = overrides
        else {
            return Ok(());
        };
        let path = format!("{ITEM_MODELS}{item}.json");
        let is_own = |model: &Model| model_path(&model.name) == path;
        let default = match self.game.contains(&path) {
            true => Some(parse_json(&self.game.read(&path)?)?),
            false => None,
        };
        let special: Vec<String> = [&base]
            .into_iter()
            .chain(list.iter().map(|entry| &entry.model))
            .filter(|model| model.is_special)
            .map(|model| model_path(&model.name))
            .collect();
        let mut json = if !is_own(&base) {
            // Something else is under the name that the item needs.
            if self.files.contains_key(&path)
                && (used.contains(&path) || list.iter().any(|entry| is_own(&entry.model)))
                && let Some(content) = self.files.remove(&path)
            {
                let name = format!("{item}_default");
                let new = format!("{ITEM_MODELS}{name}.json");
                self.files.insert(new.clone(), content);
                self.renamed.insert(path.clone(), new);
                for entry in list.iter_mut().filter(|entry| is_own(&entry.model)) {
                    entry.model.name = format!("minecraft:item/{name}");
                }
            }
            json!({ "parent": base.name })
        } else if self.files.contains_key(&path) {
            match self.read_json(&path)? {
                Some(json) => json,
                None => return Ok(()),
            }
        } else {
            match &default {
                Some(json) if !list.is_empty() => json.clone(),
                _ => return Ok(()),
            }
        };
        let old = json.clone();
        if let Some(json) = json.as_object_mut() {
            json.shift_remove("overrides");
            if !list.is_empty() {
                let list: Vec<Value> = list.iter().map(Override::to_json).collect();
                json.insert("overrides".to_owned(), list.into());
            }
        }
        if !is_own(&base) || (json != old && Some(&json) != default.as_ref()) {
            self.write_json(&path, &json)?;
            self.report.adapted.push(path);
        }
        for path in special {
            self.mark_special_model(path)?;
        }
        Ok(())
    }

    /// Before 1.21.4, the model itself said that the game draws an item in a special way.
    fn mark_special_model(&mut self, mut path: String) -> Result<()> {
        for _ in 0..LONGEST_CHAIN {
            if !self.files.contains_key(&path) {
                break;
            }
            let Some(mut json) = self.read_json(&path)? else {
                break;
            };
            if json.get("elements").is_some() {
                break;
            }
            let parent = json["parent"].as_str().map(model_path);
            match parent {
                Some(parent) if self.files.contains_key(&parent) => path = parent,
                Some(parent)
                    if self.find(&parent).is_some() || parent.contains("/models/builtin/") =>
                {
                    break;
                }
                _ => {
                    json["parent"] = DRAWN_BY_GAME.into();
                    self.write_json(&path, &json)?;
                    break;
                }
            }
        }
        Ok(())
    }

    /// Finds out how the game shows a model of the pack or the game.
    fn model(&mut self, path: &str) -> Result<Model> {
        Ok(Model {
            name: model_name(path),
            is_special: self.is_special_model(path.to_owned())?,
        })
    }

    /// Whether a model has no shape of its own, because the game draws the item.
    fn is_special_model(&mut self, mut path: String) -> Result<bool> {
        for _ in 0..LONGEST_CHAIN {
            let is_own = self.files.contains_key(&path);
            let bytes = match is_own {
                true => self.read(&path)?,
                false if self.game.contains(&path) => self.game.read(&path)?,
                // The game has removed some of the models that these are based on.
                false => return Ok(true),
            };
            let Ok(json) = parse_json(&bytes) else {
                break;
            };
            if json.get("elements").is_some() {
                break;
            }
            let Some(parent) = json["parent"].as_str() else {
                // Older models say so themselves. Without that, they are just empty.
                return Ok(!is_own || self.source.0 >= ITEM_DEFINITIONS);
            };
            if is_drawn_by_game(parent) {
                return Ok(true);
            }
            let parent = model_path(parent);
            if parent.contains("/models/builtin/") {
                break;
            }
            path = self.find(&parent).unwrap_or(parent);
        }
        Ok(false)
    }

    /// Takes the blockstates out of the pack that have other states in the target version, by
    /// the names that they have in the rules. They must not get a new name like other files.
    fn take_blocks(&mut self) -> Result<HashMap<&'static str, TakenBlock>> {
        let mut taken: HashMap<&str, TakenBlock> = HashMap::new();
        for rule in self.rules() {
            let (from, to) = self.sides(rule);
            let name = from.names[0].as_str();
            if taken.contains_key(name) || self.blockstate_in_game(to).is_none() {
                continue;
            }
            let exists = |path: &str| self.files.contains_key(path);
            // The first of these formats is also the one of the version with the older name.
            let current = match self.source.0 > FLATTENING {
                true => &from.names[from.names.len() - 1..],
                false => &from.names[..],
            };
            let paths = current.iter().rev().map(|name| blockstate(name));
            let path = paths.clone().find(|path| exists(path)).or_else(|| {
                let is_new = self.source.0 >= FLATTENING;
                let mut paths = paths.filter(|_| is_new);
                paths.find_map(|path| name_in_version(&path, exists))
            });
            if let Some(path) = path
                && let Some(json) = self.read_json(&path)?
            {
                self.files.remove(&path);
                let is_used = false;
                taken.insert(
                    name,
                    TakenBlock {
                        path,
                        json,
                        is_used,
                    },
                );
            }
        }
        // A file that already has the name of a converted one is either for the target version as
        // well, or for another block that doesn't exist there.
        for rule in self.rules() {
            if let Some(path) = self.blockstate_in_game(self.sides(rule).1)
                && self.files.contains_key(&path)
                && let Some(json) = self.read_json(&path)?
            {
                let game = parse_json(&self.game.read(&path)?)?;
                if !states(&json).is_subset(&states(&game)) {
                    self.files.remove(&path);
                    self.other_blocks.push(path);
                }
            }
        }
        if self.crosses(MODELED_SIGNS) {
            // These would make the blocks invisible now, or have no effect.
            self.files.retain(|path, _| {
                let name = path.strip_prefix(BLOCKSTATES);
                let name = name.and_then(|name| name.strip_suffix(".json"));
                !name.is_some_and(|name| name.ends_with("_bed") || name.ends_with("sign"))
            });
        }
        Ok(taken)
    }

    /// The rules for changes between the version of the pack and the target.
    fn rules(&self) -> Vec<&'static Rule> {
        let rules = RULES.iter().filter(|rule| self.crosses(rule.since));
        rules.collect()
    }

    /// The side of a rule that the pack has, and the one that it gets.
    fn sides<'r>(&self, rule: &'r Rule) -> (&'r Side, &'r Side) {
        match self.target.major < rule.since {
            true => (&rule.new, &rule.old),
            false => (&rule.old, &rule.new),
        }
    }

    fn blockstate_in_game(&self, side: &Side) -> Option<String> {
        let paths = side.names.iter().rev().map(|name| blockstate(name));
        let mut existing = paths.clone().filter(|path| self.game.contains(path));
        existing.next().or_else(|| {
            let is_new = self.target.major >= FLATTENING;
            let mut paths = paths.filter(|_| is_new);
            paths.find_map(|path| name_in_version(&path, |path| self.game.contains(path)))
        })
    }

    /// Makes the blockstates that the target version has out of the ones that the pack had. For
    /// states that the pack doesn't have, the new files show what the game does.
    fn convert_blocks(&mut self, mut taken: HashMap<&'static str, TakenBlock>) -> Result<()> {
        for block in taken.values_mut() {
            self.adapt_references(&block.path, &mut block.json, |_, _| {});
            self.uses.remove(&block.path);
        }
        let mut targets: Vec<(String, Vec<&Rule>)> = Vec::new();
        for rule in self.rules() {
            let Some(path) = self.blockstate_in_game(self.sides(rule).1) else {
                continue;
            };
            match targets.iter_mut().find(|(other, _)| *other == path) {
                Some((_, rules)) => rules.push(rule),
                None => targets.push((path, vec![rule])),
            }
        }
        let folder = if self.target.major < FLATTENING {
            "block/"
        } else {
            ""
        };
        for (path, rules) in targets {
            if self.files.contains_key(&path) {
                continue;
            }
            let game = parse_json(&self.game.read(&path)?)?;
            let exists = |model: &Value| {
                let mut found = true;
                let mut json = json!({ "variants": { "": model } });
                visit(&path, &mut json, folder, |reference| {
                    let path = reference.path();
                    found &= !path.starts_with(ASSETS)
                        || self.files.contains_key(&path)
                        || self.game.contains(&path);
                });
                found
            };
            let mut has_own = false;
            let mut used: HashSet<&str> = HashSet::new();
            let states = blocks::states(&game).into_iter().map(|(key, state)| {
                let own = rules.iter().find_map(|rule| {
                    let is_older = self.target.major < rule.since;
                    let original = match is_older {
                        true => rule.to_new(&state)?,
                        false => rule.to_old(&state)?,
                    };
                    let name = self.sides(rule).0.names[0].as_str();
                    let mut models = blocks::models(&taken.get(name)?.json, &original);
                    if !is_older {
                        models.iter_mut().for_each(|model| rule.turn(model));
                    }
                    if models.is_empty() || !models.iter().all(exists) {
                        return None;
                    }
                    used.insert(name);
                    Some(models)
                });
                has_own |= own.is_some();
                let models = own.unwrap_or_else(|| blocks::models(&game, &state));
                (key, state, models)
            });
            let mut json = blocks::build(states.collect());
            for name in used {
                taken.entry(name).and_modify(|block| block.is_used = true);
            }
            if !has_own {
                continue;
            }
            let mut uses = Vec::new();
            visit(&path, &mut json, folder, |reference| {
                uses.push(reference.path());
            });
            self.write_json(&path, &json)?;
            self.uses.insert(path.clone(), uses);
            self.finished.insert(path.clone());
            self.report.adapted.push(path);
        }
        // Some files are already made for the other version, or have none of its states. These
        // stay the way they are, with a note if the game has something else.
        for block in taken.into_values().filter(|block| !block.is_used) {
            if !self.files.contains_key(&block.path) {
                self.write_json(&block.path, &block.json)?;
            }
        }
        for path in std::mem::take(&mut self.other_blocks) {
            if !self.files.contains_key(&path) {
                self.note(&path, Issue::Unused);
            }
        }
        Ok(())
    }

    /// Converts textures that the game took apart and put together in another way.
    fn convert_layouts(&mut self) -> Result<()> {
        let mut used = BTreeSet::new();
        for layout in LAYOUTS.iter() {
            let mut variants = self.variants(layout, self.files.keys());
            // Some textures are the same for all colors of beds. The oldest beds were red.
            variants.sort_by_key(|(variant, _)| variant != "red");
            for (variant, old) in variants {
                let exists = |path: &str| self.game.contains(path);
                let Some(new) = existing_name(layout.new.path(&variant), exists) else {
                    continue;
                };
                // Only the version tells which arrangement a texture has that kept its name.
                let is_same = new == old;
                let is_done = match is_same {
                    true => !self.crosses(layout.since) || self.target.major < layout.since,
                    false => self.files.contains_key(&new) || self.game.contains(&old),
                };
                if is_done {
                    continue;
                }
                let Some(image) = self.read_image(&old)? else {
                    continue;
                };
                match layout.convert(&image) {
                    Some(image) if is_same => {
                        self.write_image(&new, &image)?;
                        self.report.converted.push(new);
                    }
                    Some(image) => {
                        self.write_image(&new, &image)?;
                        self.report.cut.push(new);
                        used.insert(old);
                    }
                    // Some packs already have the new arrangement.
                    None if is_same && layout.factor(&image).is_some() => {}
                    None => {
                        let (width, height) = image.dimensions();
                        self.note(&old, Issue::SheetSize(width, height));
                    }
                }
            }
        }
        // Those that share a texture with others are used as well.
        let explained: HashSet<String> = self
            .report
            .notes
            .iter()
            .map(|note| note.path.clone())
            .collect();
        for path in used.iter().filter(|path| !explained.contains(*path)) {
            self.remove_texture(path);
        }

        let mut used = BTreeSet::new();
        for (index, layout) in LAYOUTS.iter().enumerate() {
            if LAYOUTS[..index].iter().any(|other| other.old == layout.old) {
                continue;
            }
            let parts = LAYOUTS.iter().filter(|other| other.old == layout.old);
            let textures: Vec<String> = self.game.textures().map(str::to_owned).collect();
            for (variant, old) in self.variants(layout, textures.iter()) {
                let mut images = Vec::new();
                let mut is_same = false;
                for part in parts.clone() {
                    let exists = |path: &str| self.files.contains_key(path);
                    let Some(new) = existing_name(part.new.path(&variant), exists) else {
                        continue;
                    };
                    is_same = new == old;
                    let is_done = match is_same {
                        true => !self.crosses(part.since) || self.target.major >= part.since,
                        false => self.files.contains_key(&old) || self.game.contains(&new),
                    };
                    if is_done {
                        continue;
                    }
                    let Some(image) = self.read_image(&new)? else {
                        continue;
                    };
                    match part.factor(&image) {
                        Some(factor) => {
                            images.push((part, image, factor));
                            used.extend((!is_same).then_some(new));
                        }
                        // Some packs still have the old arrangement.
                        None if is_same && part.convert(&image).is_some() => {}
                        None => {
                            let (width, height) = image.dimensions();
                            self.note(&new, Issue::SheetSize(width, height));
                        }
                    }
                }
                let Some(factor) = images.iter().map(|(.., factor)| *factor).max() else {
                    continue;
                };
                let default = Texture::load(self.game, &old)?.image;
                let (width, height) = default.dimensions();
                let filter = image::imageops::FilterType::Nearest;
                let mut image =
                    image::imageops::resize(&default, width * factor, height * factor, filter);
                for (part, new, _) in &images {
                    part.restore(new, &mut image);
                }
                self.write_image(&old, &image)?;
                match is_same {
                    true => self.report.converted.push(old),
                    false => self.report.assembled.push(old),
                }
            }
        }
        for path in used {
            self.remove_texture(&path);
        }
        Ok(())
    }

    /// Converts the patterns of banners and shields, which were black and white until 1.14.
    fn convert_patterns(&mut self) -> Result<()> {
        if !self.crosses(TRANSPARENT_PATTERNS) {
            return Ok(());
        }
        let to_mask = self.target.major < TRANSPARENT_PATTERNS;
        for (folder, cloth) in PATTERNS {
            // Newer versions have the cloth in the same folder.
            let is_pattern = |path: &&String| {
                let name = path.strip_prefix(folder);
                name.is_some_and(|name| name.ends_with(".png") && !name.contains("_base"))
            };
            let paths: Vec<String> = self.files.keys().filter(is_pattern).cloned().collect();
            for path in paths {
                let Some(image) = self.read_image(&path)? else {
                    continue;
                };
                if patterns::is_mask(&image) == to_mask {
                    continue;
                }
                let image = if to_mask {
                    if !self.game.contains(&path) {
                        continue;
                    }
                    let area = Texture::load(self.game, &path)?.image;
                    patterns::to_mask(&image, &area)
                } else {
                    let exists =
                        |path: &str| self.files.contains_key(path) || self.game.contains(path);
                    let Some(cloth) = existing_name(cloth.to_owned(), exists) else {
                        continue;
                    };
                    let own = match self.files.contains_key(&cloth) {
                        true => self.read_image(&cloth)?,
                        false => None,
                    };
                    let cloth = match own {
                        Some(cloth) => cloth,
                        None if self.game.contains(&cloth) => {
                            Texture::load(self.game, &cloth)?.image
                        }
                        None => continue,
                    };
                    patterns::from_mask(&image, &cloth)
                };
                self.write_image(&path, &image)?;
                self.report.converted.push(path);
            }
        }
        Ok(())
    }

    /// Finds the textures that have the old arrangement of a layout, under any of their names,
    /// and which colors or kinds of wood they are for.
    fn variants<'p>(
        &self,
        layout: &Layout,
        paths: impl Iterator<Item = &'p String>,
    ) -> Vec<(String, String)> {
        let fits = |path: &str| layout.old.variant(path).is_some();
        let variant = |path: &'p String| {
            // The new textures are named after the latest name. Light gray was silver once.
            let own = Some(path.clone()).filter(|path| fits(path));
            let names = own.into_iter().chain(name_in_version(path, fits));
            let current = names.max_by_key(|name| age(name))?;
            Some((layout.old.variant(&current)?.to_owned(), path.clone()))
        };
        paths.filter_map(variant).collect()
    }

    /// Converts the tabs of the creative inventory to the layout since 1.19.3, if it is clear
    /// which one the pack has.
    fn narrow_tabs(&mut self) -> Result<()> {
        let (oldest, newest) = self.source;
        let is_same = newest < NARROW_TABS && self.target.major < NARROW_TABS;
        if is_same || !self.files.contains_key(TABS) {
            return Ok(());
        }
        let Some(image) = self.read_image(TABS)? else {
            return Ok(());
        };
        let has_wide_tabs = match newest < NARROW_TABS {
            true => Some(true),
            // Newer versions don't use the image, so nobody knows how old it is.
            false if oldest >= NARROW_TABS && newest < TAB_SPRITES => Some(false),
            false => layouts::has_wide_tabs(&image),
        };
        self.has_narrow_tabs = has_wide_tabs == Some(false);
        if has_wide_tabs == Some(true)
            && let Some(image) = layouts::narrow_tabs(&image)
        {
            self.write_image(TABS, &image)?;
            self.has_narrow_tabs = true;
            if self.game.contains(TABS) {
                self.report.adapted.push(TABS.to_owned());
            }
        }
        Ok(())
    }

    /// The opposite of [`Self::narrow_tabs`], after everything else was done with the image.
    fn widen_tabs(&mut self) -> Result<()> {
        if self.target.major >= NARROW_TABS
            || !self.has_narrow_tabs
            || !self.files.contains_key(TABS)
        {
            return Ok(());
        }
        if let Some(image) = self.read_image(TABS)?
            && let Some(image) = layouts::widen_tabs(&image)
        {
            self.write_image(TABS, &image)?;
            if !self.report.assembled.iter().any(|path| path == TABS) {
                self.report.adapted.push(TABS.to_owned());
            }
        }
        Ok(())
    }

    /// The files with references that are changed.
    fn adapted_files(&self) -> Vec<String> {
        let files = self.files.keys();
        let is_relevant = |path: &&String| path.starts_with("assets/") && is_adapted(path);
        files.filter(is_relevant).cloned().collect()
    }

    /// Changes the names inside JSON files, and the parts of blockstates that 1.13 changed.
    fn adapt_json(&mut self) -> Result<()> {
        let mut generated = generated_textures(self.game);
        generated.extend(generated_textures(self.pack));
        let known_kinds: HashSet<String> = self
            .game
            .entries()
            .map(|path| kind(path).to_owned())
            .collect();
        for file in self.adapted_files() {
            if self.finished.contains(&file) {
                continue;
            }
            if !known_kinds.contains(kind(&file)) {
                continue;
            }
            let is_blockstate = kind(&file) == "blockstates";
            let Some(mut json) = self.read_json(&file)? else {
                continue;
            };
            let mut missing = Vec::new();
            let mut changed = self.adapt_references(&file, &mut json, |issue, path| {
                if !generated.contains(path) {
                    missing.push(issue);
                }
            });
            for issue in missing {
                self.note(&file, issue);
            }
            if is_blockstate && self.game.contains(&file) {
                let game = parse_json(&self.game.read(&file)?)?;
                if file.ends_with("_wall.json") {
                    changed |= blocks::convert_walls(&mut json, &game);
                }
                if self.crosses(FLATTENING) {
                    self.check_states(&file, &json, &game);
                }
            }
            if is_blockstate && self.crosses(FLATTENING) {
                changed |= self.convert_variants(&mut json);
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

    /// Changes the names of models and textures in a file, and remembers which ones it uses.
    /// Calls a function for those that don't exist. Returns whether anything changed.
    fn adapt_references(
        &mut self,
        file: &str,
        json: &mut Value,
        mut missing: impl FnMut(Issue, &str),
    ) -> bool {
        let folder = |format: u32| match kind(file) == "blockstates" && format < FLATTENING {
            true => "block/",
            false => "",
        };
        let (old_folder, new_folder) = (folder(self.source.0), folder(self.target.major));
        let mut changed = false;
        let mut uses = Vec::new();
        visit(file, json, old_folder, |mut reference| {
            let old = reference.path();
            match self.find(&old) {
                Some(new) => {
                    let folder = if reference.kind() == Kind::Texture {
                        if kind(file) == "particles" {
                            "particle/"
                        } else {
                            ""
                        }
                    } else {
                        new_folder
                    };
                    changed |= reference.set_path(&new, folder);
                    uses.push(new);
                }
                // Nothing is known about the files of mods, and some of the game are built in.
                None if old.starts_with(ASSETS)
                    && !old.contains("/models/builtin/")
                    && !old.ends_with("/missingno.png") =>
                {
                    let name = reference.text().to_owned();
                    let issue = match reference.kind() {
                        Kind::Model => Issue::MissingModel(name),
                        Kind::Texture => Issue::MissingTexture(name),
                    };
                    missing(issue, &old);
                }
                None => {}
            }
        });
        self.uses.insert(file.to_owned(), uses);
        changed
    }

    /// Finds the current path of a model or texture that a file of the original pack uses.
    fn find(&self, path: &str) -> Option<String> {
        let exists = |path: &str| self.files.contains_key(path) || self.game.contains(path);
        if let Some(new) = self.renamed.get(path) {
            return Some(new.clone());
        }
        if self.original.contains(path) && self.files.contains_key(path) {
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
    /// some of them.
    fn check_states(&mut self, file: &str, json: &Value, game: &Value) {
        let known = states(game);
        // Saplings still have this, but it never makes a difference.
        let is_sapling = file.ends_with("_sapling.json");
        let is_known = |name: &&String| known.contains(*name) || (is_sapling && *name == "stage");
        let unknown = states(json);
        let unknown: Vec<String> = unknown
            .iter()
            .filter(|name| !is_known(name))
            .cloned()
            .collect();
        if !unknown.is_empty() {
            self.note(file, Issue::States(unknown));
        }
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
        // Those that fit are part of the pack now.
        if let Some(json) = json.as_object_mut() {
            json.shift_remove("overlays");
        }
        self.write_json(FILE, &json)
    }

    /// Notes files that have no effect in the target version, or not the intended one.
    fn check(&mut self) -> Result<()> {
        let fixed = self.mentioned_in(|path| !is_adapted(path))?;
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

/// The parent of models that only tell where the game draws something, until 1.21.3.
const DRAWN_BY_GAME: &str = "builtin/entity";

/// More models than this are never based on each other.
const LONGEST_CHAIN: usize = 32;

fn is_drawn_by_game(parent: &str) -> bool {
    parent.strip_prefix("minecraft:").unwrap_or(parent) == DRAWN_BY_GAME
}

/// The path itself if it exists, or another name of the same texture.
fn existing_name(path: String, exists: impl Fn(&str) -> bool) -> Option<String> {
    match exists(&path) {
        true => Some(path),
        false => name_in_version(&path, exists),
    }
}

fn blockstate(name: &str) -> String {
    format!("{BLOCKSTATES}{name}.json")
}

/// The path of a model that a file refers to.
fn model_path(name: &str) -> String {
    let (namespace, name) = name.split_once(':').unwrap_or(("minecraft", name));
    format!("assets/{namespace}/models/{name}.json")
}

/// The opposite of [`model_path`].
fn model_name(path: &str) -> String {
    let name = path.strip_prefix("assets/").unwrap_or(path);
    let name = name.strip_suffix(".json").unwrap_or(name);
    name.replacen("/models/", ":", 1)
}

/// The folder that tells what a file is for, such as `models`.
fn kind(path: &str) -> &str {
    path.split('/').nth(2).unwrap_or_default()
}

/// Merges the parts of a pack that are only for certain versions, and leaves out all others.
/// The version that is closest to the target counts, which is returned.
fn apply_overlays(
    pack: &mut Pack,
    files: &mut BTreeMap<String, Content>,
    (oldest, newest): (u32, u32),
    target: Format,
) -> Option<(u32, u32)> {
    let json = parse_json(&pack.read("pack.mcmeta").ok()?).ok()?;
    let entries = json["overlays"]["entries"].as_array()?;
    let closest = match target.major.clamp(oldest, newest) {
        major if major == target.major => target,
        major => Format { major, minor: None },
    };
    for entry in entries {
        let Some(folder) = entry["directory"].as_str() else {
            continue;
        };
        let start = format!("{folder}/");
        let names: Vec<String> = files
            .keys()
            .filter(|path| path.starts_with(&start))
            .cloned()
            .collect();
        let is_used = FormatRange::from_overlay(entry).is_some_and(|range| range.contains(closest));
        for name in names {
            // The original stays until the end, because two entries can share a folder.
            if is_used && let Some(content) = files.get(&name).cloned() {
                files.insert(name[start.len()..].to_owned(), content);
            }
        }
    }
    for folder in entries
        .iter()
        .filter_map(|entry| entry["directory"].as_str())
    {
        let start = format!("{folder}/");
        files.retain(|path, _| !path.starts_with(&start));
    }
    Some((closest.major, closest.major))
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
