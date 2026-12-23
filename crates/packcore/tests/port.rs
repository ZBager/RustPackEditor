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

const BOW: &str = "assets/minecraft/items/bow.json";
const BOW_MODEL: &str = "assets/minecraft/models/item/bow.json";

fn item_model(name: &str) -> Value {
    json!({"type": "minecraft:model", "model": name})
}

fn definition(name: &str) -> Vec<u8> {
    text(json!({ "model": item_model(name) }))
}

fn simple_model(texture: &str) -> Vec<u8> {
    text(json!({"parent": "item/generated", "textures": {"layer0": texture}}))
}

/// The model that most items are based on. The game has it in every version.
fn generated() -> (&'static str, Vec<u8>) {
    let path = "assets/minecraft/models/item/generated.json";
    (path, text(json!({"parent": "builtin/generated"})))
}

/// A blockstate file with one model for each state.
fn variants(states: &[(&str, &str)]) -> Vec<u8> {
    let variants: serde_json::Map<String, Value> = states
        .iter()
        .map(|(state, model)| ((*state).to_owned(), json!({ "model": model })))
        .collect();
    text(json!({ "variants": variants }))
}

#[test]
fn items_get_a_definition_if_the_game_uses_another_model() {
    let mut new = Converted::new(
        &[
            mcmeta(34),
            (
                SWORD_MODEL,
                text(json!({"overrides": [], "textures": {"layer0": "item/sword"}})),
            ),
            ("assets/minecraft/models/item/axe.json", b"{}".to_vec()),
        ],
        &[
            ("item/sword", plain(16, 16, 0)),
            (SWORD, definition("minecraft:block/sword")),
            (
                "assets/minecraft/items/axe.json",
                definition("minecraft:item/axe"),
            ),
            ("assets/minecraft/models/item/axe.json", b"{}".to_vec()),
        ],
        55,
    );
    assert_eq!(
        new.json(SWORD),
        json!({"model": {"type": "minecraft:model", "model": "minecraft:item/sword"}})
    );
    assert!(!new.has("assets/minecraft/items/axe.json"));
    assert_eq!(new.issues(SWORD_MODEL), [] as [&Issue; 0]);
    let model = new.json(SWORD_MODEL);
    assert_eq!(model, json!({"textures": {"layer0": "item/sword"}}));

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
fn models_that_change_while_an_item_is_used_are_converted_in_both_directions() {
    let drawn = "assets/minecraft/models/item/bow_drawn.json";
    let mut model = json!({"parent": "item/generated", "textures": {"layer0": "item/bow"}});
    let overrides = json!([{"predicate": {"pulling": 1}, "model": "item/bow_drawn"}]);
    model["overrides"] = overrides.clone();
    let game = [
        (BOW, definition("minecraft:item/bow")),
        (BOW_MODEL, simple_model("item/bow")),
        ("item/bow", plain(16, 16, 0)),
        generated(),
    ];
    let files = [
        mcmeta(34),
        (BOW_MODEL, text(model)),
        (drawn, simple_model("item/bow")),
    ];
    let mut new = Converted::new(&files, &game, 55);
    let tree = new.json(BOW)["model"].clone();
    assert_eq!(tree["type"], "minecraft:condition");
    assert_eq!(tree["property"], "minecraft:using_item");
    assert_eq!(tree["on_true"], item_model("minecraft:item/bow_drawn"));
    assert_eq!(tree["on_false"], item_model("minecraft:item/bow"));
    assert_eq!(new.json(BOW_MODEL).get("overrides"), None);
    assert!(new.port.report().notes.is_empty());

    let files = [
        mcmeta(55),
        (BOW, text(json!({ "model": tree }))),
        (BOW_MODEL, simple_model("item/bow")),
        (drawn, simple_model("item/bow")),
    ];
    let mut old = Converted::new(&files, &game[1..], 34);
    assert!(!old.has(BOW));
    let list = &old.json(BOW_MODEL)["overrides"];
    assert_eq!(list[0]["predicate"], json!({"pulling": 1}));
    assert_eq!(list[0]["model"], "minecraft:item/bow_drawn");
    assert!(old.port.report().notes.is_empty());
}

#[test]
fn what_an_older_version_cannot_know_about_an_item_is_noted() {
    let tree = json!({
        "type": "minecraft:condition",
        "property": "minecraft:view_entity",
        "on_true": item_model("item/other"),
        "on_false": item_model("item/bow"),
    });
    let new = Converted::new(
        &[
            mcmeta(55),
            (BOW, text(json!({ "model": tree }))),
            (BOW_MODEL, simple_model("item/bow")),
            (
                "assets/minecraft/models/item/other.json",
                simple_model("item/bow"),
            ),
        ],
        &[
            (BOW_MODEL, simple_model("item/bow")),
            ("item/bow", plain(16, 16, 0)),
            generated(),
        ],
        34,
    );
    assert_eq!(new.issues(BOW_MODEL), [&Issue::ItemDefinition]);
}

const SLAB: &str = "assets/minecraft/blockstates/oak_slab.json";
const DOUBLE_SLAB: &str = "assets/minecraft/blockstates/oak_double_slab.json";

#[test]
fn blocks_that_1_13_put_together_are_converted_in_both_directions() {
    let new_slab = variants(&[
        ("type=bottom", "block/oak_slab"),
        ("type=double", "block/oak_planks"),
        ("type=top", "block/oak_slab_top"),
    ]);
    let models = [
        "models/block/oak_slab",
        "models/block/oak_slab_top",
        "models/block/oak_planks",
    ]
    .map(|name| format!("assets/minecraft/{name}.json"));
    let mut new_game = vec![(SLAB, new_slab.clone())];
    new_game.extend(models.iter().map(|path| (path.as_str(), b"{}".to_vec())));

    // The pack only has one of the two files, and the game knows the rest.
    let files = [
        mcmeta(3),
        (
            SLAB,
            variants(&[("half=bottom", "my_slab"), ("half=top", "upper_slab_oak")]),
        ),
        ("assets/minecraft/models/block/my_slab.json", b"{}".to_vec()),
    ];
    let mut new = Converted::new(&files, &new_game, 4);
    let slab = new.json(SLAB);
    assert_eq!(slab["variants"]["type=bottom"]["model"], "block/my_slab");
    assert_eq!(slab["variants"]["type=top"]["model"], "block/oak_slab_top");
    assert_eq!(slab["variants"]["type=double"]["model"], "block/oak_planks");
    assert_eq!(new.port.report().notes, []);

    let old_game = [
        (
            SLAB,
            variants(&[
                ("half=bottom", "half_slab_oak"),
                ("half=top", "upper_slab_oak"),
            ]),
        ),
        (DOUBLE_SLAB, variants(&[("normal", "oak_planks")])),
        (models[2].as_str(), b"{}".to_vec()),
        (
            "assets/minecraft/models/block/half_slab_oak.json",
            b"{}".to_vec(),
        ),
        (
            "assets/minecraft/models/block/upper_slab_oak.json",
            b"{}".to_vec(),
        ),
    ];
    let files = [
        mcmeta(4),
        (
            SLAB,
            variants(&[
                ("type=bottom", "block/oak_slab"),
                ("type=double", "block/my_block"),
                ("type=top", "block/oak_slab_top"),
            ]),
        ),
        (
            "assets/minecraft/models/block/my_block.json",
            b"{}".to_vec(),
        ),
    ];
    let mut old = Converted::new(&files, &old_game, 3);
    let slab = old.json(SLAB);
    assert_eq!(slab["variants"]["half=bottom"]["model"], "half_slab_oak");
    assert_eq!(slab["variants"]["half=top"]["model"], "upper_slab_oak");
    let double = old.json(DOUBLE_SLAB);
    assert_eq!(double["variants"]["normal"]["model"], "my_block");
    assert_eq!(old.port.report().notes, []);
}

#[test]
fn blocks_that_only_share_a_name_are_told_apart() {
    // Since 1.14, the slab with the name `stone_slab` is another one.
    let path = "assets/minecraft/blockstates/stone_slab.json";
    let smooth = "assets/minecraft/blockstates/smooth_stone_slab.json";
    let model = |name: &str| format!("assets/minecraft/models/block/{name}.json");
    let (plain, smooth_model, old_model) =
        (model("rough"), model("smooth"), model("half_slab_stone"));
    let game = [
        (path, variants(&[("half=bottom", "half_slab_stone")])),
        (old_model.as_str(), b"{}".to_vec()),
    ];
    let own = (path, variants(&[("type=bottom", "block/rough")]));
    let other = (smooth, variants(&[("type=bottom", "block/smooth")]));
    let models = [
        (plain.as_str(), b"{}".to_vec()),
        (smooth_model.as_str(), b"{}".to_vec()),
    ];

    let [rough, polished] = models;
    let files = [mcmeta(15), own.clone(), other, rough.clone(), polished];
    let mut both = Converted::new(&files, &game, 3);
    let states = both.json(path);
    assert_eq!(
        states["variants"],
        json!({"half=bottom": {"model": "smooth"}})
    );

    let one = Converted::new(&[mcmeta(15), own, rough], &game, 3);
    assert!(!one.has(path));
    assert_eq!(one.issues(path), [&Issue::Unused]);
}

#[test]
fn block_files_without_any_known_state_are_not_lost() {
    // This pack has the wrong format.
    let states = variants(&[("type=bottom", "block/oak_slab")]);
    let files = [mcmeta(3), (SLAB, states.clone())];
    let game = [
        (SLAB, states.clone()),
        (
            "assets/minecraft/models/block/oak_slab.json",
            b"{}".to_vec(),
        ),
    ];
    let mut new = Converted::new(&files, &game, 4);
    assert_eq!(text(new.json(SLAB)), states);
}

#[test]
fn walls_and_cauldrons_get_the_states_of_newer_versions() {
    let wall = "assets/minecraft/blockstates/stone_wall.json";
    let part = |value: &str| {
        text(json!({"multipart": [
            {"when": {"north": value}, "apply": {"model": "block/side"}},
        ]}))
    };
    let cauldron = "assets/minecraft/blockstates/cauldron.json";
    let water = "assets/minecraft/blockstates/water_cauldron.json";
    let model = "assets/minecraft/models/block/side.json";
    let mut new = Converted::new(
        &[
            mcmeta(5),
            (wall, part("true")),
            (
                cauldron,
                variants(&[("level=0", "block/side"), ("level=1", "block/mine")]),
            ),
            ("assets/minecraft/models/block/mine.json", b"{}".to_vec()),
        ],
        &[
            (wall, part("low")),
            (cauldron, variants(&[("", "block/side")])),
            (
                water,
                variants(&[("level=1", "block/side"), ("level=2", "block/side")]),
            ),
            (model, b"{}".to_vec()),
        ],
        7,
    );
    let parts = &new.json(wall)["multipart"];
    assert_eq!(parts[0]["when"], json!({"north": "low|tall"}));
    let states = new.json(water);
    assert_eq!(states["variants"]["level=1"]["model"], "block/mine");
    assert_eq!(states["variants"]["level=2"]["model"], "block/side");
    assert!(new.has(cauldron));
    assert_eq!(new.port.report().notes, []);
}

/// An image in which each pixel is different.
fn unique(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| Rgba([x as u8, y as u8, 7, 255]))
}

#[test]
fn beds_and_signs_are_taken_apart_and_put_together() {
    let bed = unique(128, 128);
    let new_textures = [
        "block/red_bed_head_up",
        "block/red_bed_foot_up",
        "block/bed_down",
        "block/oak_sign",
    ];
    let new_game = new_textures.map(|name| (name, plain(16, 16, 0)));
    let files = [
        mcmeta(75),
        ("entity/bed/red", png(&bed)),
        ("entity/signs/oak", png(&unique(64, 32))),
    ];
    let mut new = Converted::new(&files, &new_game, 88);
    assert!(!new.has(&texture("entity/bed/red")));
    // The pillow and the blanket start at 6, 6 in the smallest size.
    let top = new.image("block/red_bed_head_up");
    assert_eq!(top.dimensions(), (32, 32));
    assert_eq!(top.get_pixel(0, 0), bed.get_pixel(12, 12));
    assert_eq!(new.image("block/oak_sign").dimensions(), (32, 32));
    assert_eq!(new.port.report().notes, []);

    let files = [mcmeta(88), ("block/red_bed_head_up", png(&top))];
    let old_game = [("entity/bed/red", png(&unique(64, 64)))];
    let mut old = Converted::new(&files, &old_game, 75);
    let bed = old.image("entity/bed/red");
    assert_eq!(bed.dimensions(), (128, 128));
    assert_eq!(bed.get_pixel(12, 12), top.get_pixel(0, 0));
    // The pack has nothing for the rest, so that is still like in the game.
    assert_eq!(bed.get_pixel(127, 127).0[..2], [63, 63]);
    assert!(!old.has(&texture("block/red_bed_head_up")));
}

#[test]
fn light_gray_beds_were_silver_once() {
    let new = Converted::new(
        &[mcmeta(3), ("entity/bed/silver", png(&unique(64, 64)))],
        &[("block/light_gray_bed_head_up", plain(16, 16, 0))],
        88,
    );
    assert!(new.has(&texture("block/light_gray_bed_head_up")));
}

#[test]
fn chests_are_turned_only_if_the_version_changes() {
    let old = unique(64, 64);
    let game = [("entity/chest/normal", plain(64, 64, 0))];
    let chest = |format| [mcmeta(format), ("entity/chest/normal", png(&old))];
    let mut new = Converted::new(&chest(4), &game, 5);
    let turned = new.image("entity/chest/normal");
    // The top is where the bottom was, and upside down.
    assert_eq!(turned.get_pixel(14, 0), old.get_pixel(28, 13));
    assert_eq!(
        new.port.report().converted,
        [texture("entity/chest/normal")]
    );
    let mut same = Converted::new(&chest(5), &game, 15);
    assert_eq!(same.image("entity/chest/normal"), old);

    let files = [mcmeta(15), ("entity/chest/normal", png(&turned))];
    let mut back = Converted::new(&files, &game, 4);
    let back = back.image("entity/chest/normal");
    assert_eq!(back.get_pixel(28, 13), old.get_pixel(28, 13));
    assert_eq!(back.get_pixel(20, 40), old.get_pixel(20, 40));
}

#[test]
fn textures_that_got_larger_keep_their_contents() {
    let old = unique(64, 32);
    let cow = "entity/cow/red_mooshroom";
    let game = [(cow, plain(64, 64, 0))];
    let mut new = Converted::new(&[mcmeta(46), (cow, png(&old))], &game, 55);
    let image = new.image(cow);
    assert_eq!(image.dimensions(), (64, 64));
    assert_eq!(image.get_pixel(63, 31), old.get_pixel(63, 31));
    // The mouth is a part of its own now.
    assert_eq!(image.get_pixel(2, 34), old.get_pixel(7, 11));
    assert_eq!(new.port.report().notes, []);

    // Some packs are ahead of their format.
    let large = unique(64, 64);
    let mut done = Converted::new(&[mcmeta(46), (cow, png(&large))], &game, 55);
    assert_eq!(done.image(cow), large);
    assert_eq!(done.port.report().notes, []);
}

#[test]
fn banner_patterns_become_transparent() {
    let cloth = Rgba([200, 210, 220, 255]);
    let pattern = "entity/banner/circle";
    let mask = RgbaImage::from_fn(64, 64, |x, y| match (x, y) {
        (0..=20, _) => Rgba([255; 4]),
        (_, 0..=40) => Rgba([0, 0, 0, 255]),
        _ => Rgba([0; 4]),
    });
    let game = [
        ("entity/banner/banner_base", plain(64, 64, 0)),
        (pattern, plain(64, 64, 0)),
    ];
    let files = [
        mcmeta(4),
        (
            "entity/banner_base",
            png(&RgbaImage::from_pixel(64, 64, cloth)),
        ),
        (pattern, png(&mask)),
    ];
    let mut new = Converted::new(&files, &game, 75);
    let image = new.image(pattern);
    assert_eq!(*image.get_pixel(5, 5), cloth);
    assert_eq!(image.get_pixel(30, 5).0[3], 0);

    let game = [(pattern, png(&mask))];
    let mut old = Converted::new(&[mcmeta(75), (pattern, png(&image))], &game, 4);
    assert_eq!(old.image(pattern), mask);
}

#[test]
fn creative_tabs_become_narrower() {
    let name = "gui/container/creative_inventory/tabs";
    let tabs = |width: u32, count: u32| {
        RgbaImage::from_fn(256, 256, |x, y| {
            match (x % width, y < 128 && x < width * count) {
                (_, false) => Rgba([0; 4]),
                (0, _) => Rgba([255; 4]),
                (column, _) if column == width - 1 => Rgba([0, 0, 0, 255]),
                _ => Rgba([100, 100, 100, 255]),
            }
        })
    };
    let (wide, narrow) = (tabs(28, 6), tabs(26, 7));
    let game = [(name, plain(256, 256, 0))];
    let mut new = Converted::new(&[mcmeta(9), (name, png(&wide))], &game, 12);
    assert_eq!(new.image(name), narrow);
    let mut old = Converted::new(&[mcmeta(12), (name, png(&narrow))], &game, 9);
    assert_eq!(old.image(name), wide);
}

#[test]
fn the_overlay_for_the_version_becomes_part_of_the_pack() {
    let metadata = text(json!({
        "pack": {"description": "Test", "pack_format": 15, "supported_formats": [15, 34]},
        "overlays": {"entries": [
            {"formats": [18, 22], "directory": "older"},
            {"formats": {"min_inclusive": 32, "max_inclusive": 34}, "directory": "newer"},
        ]},
    }));
    let overlaid = |folder: &str| format!("{folder}/{}", texture("block/stone"));
    let files = [
        ("pack.mcmeta", metadata),
        ("block/stone", plain(16, 16, 1)),
        (&*overlaid("older"), plain(16, 16, 2)),
        (&*overlaid("newer"), plain(16, 16, 3)),
    ];
    let game = [("block/stone", plain(16, 16, 0))];
    for (format, shade) in [(15, 1), (22, 2), (34, 3), (75, 3)] {
        let mut new = Converted::new(&files, &game, format);
        let image = new.image("block/stone");
        assert_eq!(image.get_pixel(0, 0).0[0], shade, "{format}");
        assert_eq!(new.json("pack.mcmeta").get("overlays"), None);
        assert!(new.port.entries().all(|path| !path.contains("newer")));
    }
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
