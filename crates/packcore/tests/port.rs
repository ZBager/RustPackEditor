use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
};

use image::Rgba;
use packcore::{
    Error, Format, Pack, RgbaImage,
    port::{Issue, Port},
};
use serde_json::{Value, json};
use tempfile::TempDir;

type Files<'a> = &'a [(&'a str, Vec<u8>)];

fn png(image: &RgbaImage) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn plain(width: u32, height: u32, shade: u8) -> Vec<u8> {
    png(&RgbaImage::from_pixel(
        width,
        height,
        Rgba([shade, shade, shade, 255]),
    ))
}

fn text(json: Value) -> Vec<u8> {
    json.to_string().into_bytes()
}

fn mcmeta(format: u32) -> (&'static str, Vec<u8>) {
    let json = json!({"pack": {"description": "Test", "pack_format": format}});
    ("pack.mcmeta", text(json))
}

fn texture(name: &str) -> String {
    format!("assets/minecraft/textures/{name}.png")
}

fn write_pack(dir: &TempDir, name: &str, files: Files) -> PathBuf {
    let root = dir.path().join(name);
    for (path, bytes) in files {
        let path = match path.contains('.') {
            true => (*path).to_owned(),
            false => texture(path),
        };
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }
    root
}

/// Converts a pack for a game with these files. Names without an extension are textures.
struct Converted {
    dir: TempDir,
    pack: Pack,
    port: Port,
}

impl Converted {
    fn new(files: Files, game: Files, format: u32) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut pack = Pack::open(write_pack(&dir, "Pack", files)).unwrap();
        let mut game = Pack::open(write_pack(&dir, "Game", game)).unwrap();
        let target = Format {
            major: format,
            minor: None,
        };
        let port = Port::new(&mut pack, &mut game, target).unwrap();
        Self { dir, pack, port }
    }

    fn has(&self, path: &str) -> bool {
        self.port.entries().any(|entry| entry == path)
    }

    /// Writes the converted pack and opens it.
    fn written(&mut self) -> Pack {
        let path = self.dir.path().join("New");
        self.port.write(&mut self.pack, &path).unwrap();
        Pack::open(path).unwrap()
    }

    fn json(&mut self, path: &str) -> Value {
        let path = path.to_owned();
        let bytes = self.written().read(&path).unwrap();
        fs::remove_dir_all(self.dir.path().join("New")).unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn image(&mut self, name: &str) -> RgbaImage {
        let bytes = self.written().read(&texture(name)).unwrap();
        fs::remove_dir_all(self.dir.path().join("New")).unwrap();
        image::load_from_memory(&bytes).unwrap().into_rgba8()
    }

    fn issues(&self, path: &str) -> Vec<&Issue> {
        let notes = self.port.report().notes.iter();
        notes
            .filter(|note| note.path == path)
            .map(|note| &note.issue)
            .collect()
    }
}

#[test]
fn renames_files_together_with_their_references() {
    let mut new = Converted::new(
        &[
            mcmeta(15),
            ("block/grass", plain(16, 16, 1)),
            (
                "assets/minecraft/textures/block/grass.png.mcmeta",
                b"{}".to_vec(),
            ),
            ("block/grass_n", plain(16, 16, 2)),
            ("block/my_own", plain(16, 16, 3)),
            (
                "assets/minecraft/blockstates/grass.json",
                text(json!({"variants": {"": {"model": "minecraft:block/grass"}}})),
            ),
            (
                "assets/minecraft/models/block/grass.json",
                text(
                    json!({"parent": "block/cross", "textures": {"a": "block/grass", "b": "block/my_own"}}),
                ),
            ),
        ],
        &[
            ("block/short_grass", plain(16, 16, 0)),
            (
                "assets/minecraft/blockstates/short_grass.json",
                b"{}".to_vec(),
            ),
            (
                "assets/minecraft/models/block/short_grass.json",
                b"{}".to_vec(),
            ),
            ("assets/minecraft/models/block/cross.json", b"{}".to_vec()),
        ],
        34,
    );
    for path in [
        texture("block/short_grass"),
        texture("block/short_grass_n"),
        texture("block/my_own"),
        texture("block/short_grass") + ".mcmeta",
    ] {
        assert!(new.has(&path), "{path}");
    }
    assert!(!new.port.entries().any(|path| path.contains("/grass")));
    assert_eq!(
        new.json("assets/minecraft/blockstates/short_grass.json"),
        json!({"variants": {"": {"model": "minecraft:block/short_grass"}}})
    );
    assert_eq!(
        new.json("assets/minecraft/models/block/short_grass.json"),
        json!({"parent": "block/cross", "textures": {"a": "block/short_grass", "b": "block/my_own"}})
    );
    assert_eq!(new.port.report().notes, []);
}

const OLD_GRASS: &str = "assets/minecraft/blockstates/grass.json";

#[test]
fn names_that_1_13_reused_are_swapped() {
    let block = |model: &str| text(json!({"variants": {"normal": {"model": model}}}));
    let old: Files = &[
        mcmeta(3),
        (OLD_GRASS, block("grass_normal")),
        (
            "assets/minecraft/blockstates/tall_grass.json",
            block("my_plant"),
        ),
        (
            "assets/minecraft/models/block/my_plant.json",
            text(json!({"textures": {"a": "blocks/my_plant", "b": "blocks/tallgrass"}})),
        ),
        ("blocks/my_plant", plain(16, 16, 1)),
        ("blocks/unused", plain(16, 16, 1)),
    ];
    let mut new = Converted::new(
        old,
        &[
            (
                OLD_GRASS,
                text(json!({"variants": {"": {"model": "block/grass"}}})),
            ),
            (
                "assets/minecraft/blockstates/grass_block.json",
                b"{}".to_vec(),
            ),
            (
                "assets/minecraft/models/block/grass_block.json",
                b"{}".to_vec(),
            ),
            ("block/grass", plain(16, 16, 0)),
        ],
        4,
    );
    assert_eq!(
        new.json("assets/minecraft/blockstates/grass_block.json"),
        json!({"variants": {"": {"model": "block/grass_block"}}})
    );
    // The plant had been called tall_grass before it got the name of the block.
    assert_eq!(
        new.json(OLD_GRASS),
        json!({"variants": {"": {"model": "block/my_plant"}}})
    );
    assert_eq!(
        new.json("assets/minecraft/models/block/my_plant.json"),
        json!({"textures": {"a": "block/my_plant", "b": "block/grass"}})
    );
    assert_eq!(new.issues(&texture("blocks/unused")), [&Issue::Unused]);

    // And back again.
    let path = new.dir.path().join("Middle");
    new.port.write(&mut new.pack, &path).unwrap();
    let game = write_pack(
        &new.dir,
        "Old game",
        &[
            (OLD_GRASS, b"{}".to_vec()),
            (
                "assets/minecraft/blockstates/tall_grass.json",
                b"{}".to_vec(),
            ),
            (
                "assets/minecraft/models/block/grass_normal.json",
                b"{}".to_vec(),
            ),
            ("blocks/tallgrass", plain(16, 16, 0)),
        ],
    );
    let (mut pack, mut game) = (Pack::open(path).unwrap(), Pack::open(game).unwrap());
    let target = Format {
        major: 3,
        minor: None,
    };
    let port = Port::new(&mut pack, &mut game, target).unwrap();
    let back = new.dir.path().join("Back");
    port.write(&mut pack, &back).unwrap();
    for (name, bytes) in &old[..4] {
        let json = |bytes: &[u8]| serde_json::from_slice::<Value>(bytes).unwrap();
        assert_eq!(
            json(&fs::read(back.join(name)).unwrap()),
            json(bytes),
            "{name}"
        );
    }
}

/// An image in which every pixel is different.
fn sheet(size: u32) -> RgbaImage {
    RgbaImage::from_fn(size, size, |x, y| {
        Rgba([x as u8, y as u8, (x / 256 + 2 * (y / 256)) as u8, 255])
    })
}

const HEART: &str = "gui/sprites/hud/heart/full";

#[test]
fn cuts_sheets_in_every_resolution() {
    let mut new = Converted::new(
        &[
            mcmeta(15),
            ("gui/icons", png(&sheet(512))),
            ("gui/sprites/hud/food_full", plain(9, 9, 7)),
        ],
        &[
            (HEART, plain(9, 9, 0)),
            ("gui/sprites/hud/food_full", plain(9, 9, 0)),
            (
                "assets/minecraft/textures/gui/sprites/hud/heart/full.png.mcmeta",
                b"{}".to_vec(),
            ),
        ],
        22,
    );
    let heart = image::imageops::crop_imm(&sheet(512), 104, 0, 18, 18).to_image();
    assert_eq!(new.image(HEART), heart);
    assert!(new.has(&(texture(HEART) + ".mcmeta")));
    assert!(!new.has(&texture("gui/icons")));
    // What the pack has already is better than the old sheet.
    assert_eq!(new.image("gui/sprites/hud/food_full").dimensions(), (9, 9));
    assert_eq!(new.port.report().cut, [texture(HEART)]);
    assert!(new.port.report().revived.is_empty());
}

#[test]
fn sheets_from_before_the_packs_own_version_are_used_again() {
    let mut icons = sheet(256);
    let heart = image::imageops::crop_imm(&icons, 52, 0, 9, 9).to_image();
    // Icons that the sheet doesn't have stay as they are in the game.
    for (x, y) in (178..187).flat_map(|x| (0..9).map(move |y| (x, y))) {
        icons.put_pixel(x, y, Rgba([0; 4]));
    }
    let tab = "gui/sprites/container/creative_inventory/tab_top_selected_3";
    let game: Files = &[
        (HEART, plain(9, 9, 0)),
        ("gui/sprites/hud/heart/frozen_full", plain(9, 9, 0)),
        (tab, plain(26, 32, 0)),
    ];
    let tabs = "gui/container/creative_inventory/tabs";
    let files: Files = &[
        mcmeta(22),
        ("gui/icons", png(&icons)),
        (tabs, png(&sheet(256))),
    ];
    let mut new = Converted::new(files, game, 34);
    assert_eq!(new.image(HEART), heart);
    assert!(!new.has(&texture("gui/sprites/hud/heart/frozen_full")));
    assert_eq!(new.port.report().revived, [texture("gui/icons")]);
    // The tabs were in other places before 1.19.3, and nobody knows how old the sheet is.
    assert!(!new.has(&texture(tab)));
    assert_eq!(new.issues(&texture(tabs)), [&Issue::Layout(1)]);
}

#[test]
fn sheets_that_cannot_be_divided_are_kept_and_noted() {
    let new = Converted::new(
        &[mcmeta(15), ("gui/icons", png(&sheet(250)))],
        &[(HEART, plain(9, 9, 0))],
        22,
    );
    let issues = new.issues(&texture("gui/icons"));
    assert_eq!(issues, [&Issue::SheetSize(250, 250)]);
    assert!(new.has(&texture("gui/icons")));
}

#[test]
fn puts_sheets_together_for_older_versions() {
    let heart = RgbaImage::from_pixel(18, 18, Rgba([200, 0, 0, 255]));
    let mut new = Converted::new(
        &[mcmeta(22), (HEART, png(&heart))],
        &[("gui/icons", png(&sheet(256)))],
        15,
    );
    let icons = new.image("gui/icons");
    // The whole sheet gets the higher resolution of the pack.
    assert_eq!(icons.dimensions(), (512, 512));
    assert_eq!(
        image::imageops::crop_imm(&icons, 104, 0, 18, 18).to_image(),
        heart
    );
    assert_eq!(icons.get_pixel(103, 0), sheet(256).get_pixel(51, 0));
    assert!(!new.has(&texture(HEART)));
    assert_eq!(new.port.report().assembled, [texture("gui/icons")]);
}

const SWORD: &str = "assets/minecraft/items/sword.json";
const SWORD_MODEL: &str = "assets/minecraft/models/item/sword.json";

#[test]
fn items_get_a_definition_if_the_game_uses_another_model() {
    let model = text(json!({"overrides": [], "textures": {"layer0": "item/sword"}}));
    let definition =
        |model: &str| text(json!({"model": {"type": "minecraft:model", "model": model}}));
    let bow = "assets/minecraft/models/item/bow.json";
    let mut new = Converted::new(
        &[
            mcmeta(34),
            (SWORD_MODEL, model.clone()),
            ("assets/minecraft/models/item/axe.json", b"{}".to_vec()),
            (bow, b"{}".to_vec()),
        ],
        &[
            ("item/sword", plain(16, 16, 0)),
            (SWORD, definition("minecraft:block/sword")),
            (
                "assets/minecraft/items/axe.json",
                definition("minecraft:item/axe"),
            ),
            ("assets/minecraft/models/item/axe.json", b"{}".to_vec()),
            (
                "assets/minecraft/items/bow.json",
                text(json!({"model": {"type": "minecraft:condition"}})),
            ),
        ],
        55,
    );
    assert_eq!(
        new.json(SWORD),
        json!({"model": {"type": "minecraft:model", "model": "minecraft:item/sword"}})
    );
    assert!(!new.has("assets/minecraft/items/axe.json"));
    assert_eq!(new.issues(SWORD_MODEL), [&Issue::ItemOverrides]);
    assert_eq!(new.issues(bow), [&Issue::ItemDefinition]);

    let mut old = Converted::new(
        &[
            mcmeta(55),
            (SWORD, definition("block/sword")),
            ("assets/minecraft/models/block/sword.json", b"{}".to_vec()),
        ],
        &[(SWORD_MODEL, b"{}".to_vec())],
        34,
    );
    assert_eq!(old.json(SWORD_MODEL), json!({"parent": "block/sword"}));
    assert!(!old.has(SWORD));
}

#[test]
fn declares_the_format_the_way_the_version_expects() {
    let everything = json!({"pack": {
        "description": "Test",
        "pack_format": 15,
        "supported_formats": [15, 34],
        "min_format": 15,
        "max_format": 34,
    }, "language": {}});
    let convert = |format| {
        let files = [("pack.mcmeta", text(everything.clone()))];
        Converted::new(&files, &[("block/dirt", plain(1, 1, 0))], format).json("pack.mcmeta")
    };
    assert_eq!(
        convert(46),
        json!({"pack": {"description": "Test", "pack_format": 46}, "language": {}})
    );
    assert_eq!(
        convert(104),
        json!({"pack": {"description": "Test", "min_format": 104, "max_format": 104}, "language": {}})
    );
}

#[test]
fn textures_of_optifine_rules_keep_their_old_name_too() {
    let new = Converted::new(
        &[
            mcmeta(15),
            ("block/grass", plain(16, 16, 1)),
            (
                "assets/minecraft/optifine/ctm/a.properties",
                b"tiles=textures/block/grass".to_vec(),
            ),
        ],
        &[("block/short_grass", plain(16, 16, 0))],
        34,
    );
    assert!(new.has(&texture("block/grass")) && new.has(&texture("block/short_grass")));
    assert_eq!(new.port.report().notes, []);
}

#[test]
fn notes_what_needs_attention() {
    let used = "assets/minecraft/models/block/used.json";
    let new = Converted::new(
        &[
            mcmeta(15),
            ("entity/cow", plain(64, 32, 1)),
            ("block/water", plain(16, 512, 1)),
            ("other_mod/thing", plain(16, 16, 1)),
            (
                used,
                text(
                    json!({"parent": "block/nothing", "textures": {"a": "block/nothing", "b": "#a"}}),
                ),
            ),
            (
                "assets/minecraft/models/block/unused.json",
                text(json!({"parent": "block/nothing"})),
            ),
            ("assets/minecraft/blockstates/broken.json", b"{".to_vec()),
            (
                "assets/mod/models/block/a.json",
                text(json!({"parent": "mod:block/unknown"})),
            ),
        ],
        &[
            ("entity/cow", plain(64, 64, 0)),
            ("block/water", plain(16, 512, 0)),
            ("block/used", plain(16, 16, 0)),
            (used, b"{}".to_vec()),
            ("assets/minecraft/blockstates/broken.json", b"{}".to_vec()),
        ],
        34,
    );
    assert_eq!(
        new.issues(&texture("entity/cow")),
        [&Issue::Shape {
            pack: (64, 32),
            game: (64, 64)
        }]
    );
    assert_eq!(
        new.issues(used),
        [
            &Issue::MissingModel("block/nothing".to_owned()),
            &Issue::MissingTexture("block/nothing".to_owned()),
        ]
    );
    assert_eq!(
        new.issues("assets/minecraft/models/block/unused.json"),
        [&Issue::Unused]
    );
    let broken = new.issues("assets/minecraft/blockstates/broken.json");
    assert!(matches!(broken[..], [Issue::Unreadable(_)]), "{broken:?}");
    // Nothing is known about other mods.
    assert_eq!(new.port.report().notes.len(), 5);
}

fn contents(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut pack = Pack::open(root).unwrap();
    let paths: Vec<String> = pack.entries().map(str::to_owned).collect();
    let read = |path: String| (path.clone(), pack.read(&path).unwrap());
    paths.into_iter().map(read).collect()
}

#[test]
fn writes_a_new_pack_and_leaves_the_original_alone() {
    let dir = tempfile::tempdir().unwrap();
    let files: Files = &[
        mcmeta(15),
        ("block/grass", plain(16, 16, 1)),
        ("block/dirt", plain(16, 16, 1)),
    ];
    let root = write_pack(&dir, "Pack", files);
    let before = contents(&root);
    let mut pack = Pack::open(&root).unwrap();
    // Changes that aren't saved are part of the new pack.
    let dirt = texture("block/dirt");
    pack.replace(&dirt, plain(16, 16, 99)).unwrap();
    let game: Files = &[
        ("block/short_grass", plain(16, 16, 0)),
        ("block/dirt", plain(16, 16, 0)),
    ];
    let mut game = Pack::open(write_pack(&dir, "Game", game)).unwrap();
    let target = Format {
        major: 34,
        minor: None,
    };
    let port = Port::new(&mut pack, &mut game, target).unwrap();

    let (folder, zip) = (dir.path().join("New"), dir.path().join("New.zip"));
    port.write(&mut pack, &folder).unwrap();
    port.write(&mut pack, &zip).unwrap();
    assert_eq!(contents(&folder), contents(&zip));
    assert_eq!(
        Pack::open(&zip).unwrap().read(&dirt).unwrap(),
        plain(16, 16, 99)
    );
    assert_eq!(contents(&root), before);

    // Nothing is ever overwritten, and no temporary files stay behind.
    for path in [&folder, &zip, &root] {
        let result = port.write(&mut pack, path);
        assert!(matches!(result, Err(Error::TargetExists(_))), "{result:?}");
    }
    assert_eq!(contents(&root), before);
    let mut left: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["Game", "New", "New.zip", "Pack"]);
}
