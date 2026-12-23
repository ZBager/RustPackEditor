//! Drives the whole app the way a user would, without opening a window.

use std::{
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use egui::{Key, Modifiers, Vec2, ViewportCommand, ViewportEvent, ViewportId};
use egui_kittest::{Harness, kittest::Queryable};
use packcore::{
    Pack, RgbaImage,
    minecraft::{InstalledVersion, installed_versions},
};
use rustpackeditor::App;
use tempfile::TempDir;

const DIRT: &str = "assets/minecraft/textures/block/dirt.png";

fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    RgbaImage::from_pixel(width, height, image::Rgba(color))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

/// A pack with a few named textures and enough others to need scrolling.
fn sample_pack() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Sample");
    let write = |path: &str, bytes: &[u8]| {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    };
    write(
        "pack.mcmeta",
        br#"{"pack": {"pack_format": 15, "description": "A sample"}}"#,
    );
    write(DIRT, &png(16, 16, [120, 80, 50, 255]));
    write(
        "assets/minecraft/textures/block/broken.png",
        b"not an image",
    );
    write(
        "assets/minecraft/textures/block/lava.png",
        &png(16, 64, [230, 90, 10, 255]),
    );
    write(
        "assets/minecraft/textures/block/lava.png.mcmeta",
        br#"{"animation": {"frametime": 2}}"#,
    );
    for i in 0..300 {
        write(
            &format!("assets/minecraft/textures/item/thing_{i:03}.png"),
            &png(16, 16, [i as u8, 90, 200, 255]),
        );
    }
    (dir, root)
}

fn start(pack: Option<&Path>) -> Harness<'static, App> {
    start_with(pack, Vec::new())
}

fn start_with(pack: Option<&Path>, versions: Vec<InstalledVersion>) -> Harness<'static, App> {
    let pack = pack.map(Path::to_owned);
    let mut harness = Harness::builder()
        .with_size(Vec2::new(1200.0, 760.0))
        .build_eframe(|_| App::with_versions(pack, versions));
    settle(&mut harness);
    harness
}

/// Animations never stop asking for new frames, so this runs a fixed number of them.
fn settle(harness: &mut Harness<'_, App>) {
    harness.run_steps(12);
}

fn click(harness: &mut Harness<'_, App>, label: &str) {
    harness.get_by_label(label).click();
    settle(harness);
}

fn drop_file(harness: &mut Harness<'_, App>, path: &Path) {
    #[derive(Debug)]
    struct Dropped(PathBuf);
    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            fs::read(&self.0).map_err(|error| error.to_string())
        }
    }
    harness
        .input_mut()
        .dropped_files
        .push(Arc::new(Dropped(path.to_owned())));
    settle(harness);
}

fn replace_dirt(harness: &mut Harness<'_, App>, dir: &TempDir, new: &[u8]) {
    let file = dir.path().join("new.png");
    fs::write(&file, new).unwrap();
    click(harness, "dirt");
    drop_file(harness, &file);
}

#[test]
fn shows_a_welcome_screen_without_a_pack() {
    let harness = start(None);
    harness.get_by_label("Open a resource pack");
}

#[test]
fn opens_a_pack_and_shows_the_selected_texture() {
    let (_dir, root) = sample_pack();
    let mut harness = start(Some(&root));
    harness.get_by_label("A sample");
    harness.get_by_label("Format 15");
    harness.get_by_label("303 textures");

    click(&mut harness, "dirt");
    harness.get_by_label("16 × 16 pixels");

    click(&mut harness, "lava");
    harness.get_by_label("4 frames, 0.40 s");
    harness.get_by_label("Pause");

    click(&mut harness, "broken");
    harness.get_by_label_contains("not a valid PNG image");
}

#[test]
fn folders_and_search_narrow_the_grid() {
    let (_dir, root) = sample_pack();
    let mut harness = start(Some(&root));
    click(&mut harness, "block");
    harness.get_by_label("3 textures");

    harness.get_by_role(egui::Role::TextInput).focus();
    settle(&mut harness);
    harness.get_by_role(egui::Role::TextInput).type_text("LAV");
    settle(&mut harness);
    harness.get_by_label("1 texture");
}

#[test]
fn arrow_keys_scroll_to_the_selection() {
    let (_dir, root) = sample_pack();
    let mut harness = start(Some(&root));
    assert!(
        harness.query_by_label("thing_299").is_none(),
        "rows out of view are not built"
    );
    for _ in 0..80 {
        harness.key_press(Key::ArrowDown);
        harness.run_steps(2);
    }
    settle(&mut harness);
    let last_row = harness.get_by_label("thing_299").rect();
    assert!(last_row.bottom() <= 760.0, "{last_row:?}");
}

#[test]
fn replaces_a_texture_and_saves_it() {
    let (dir, root) = sample_pack();
    let original = fs::read(root.join(DIRT)).unwrap();
    let new = png(32, 32, [0, 255, 0, 255]);
    let mut harness = start(Some(&root));
    replace_dirt(&mut harness, &dir, &new);

    harness.get_by_label("32 × 32 pixels");
    harness.get_by_label("Replaced, not saved yet");
    assert_eq!(
        fs::read(root.join(DIRT)).unwrap(),
        original,
        "nothing is written yet"
    );

    click(&mut harness, "Undo replacement");
    harness.get_by_label("16 × 16 pixels");

    replace_dirt(&mut harness, &dir, &new);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    settle(&mut harness);
    harness.get_by_label("Saved 1 texture");
    assert_eq!(fs::read(root.join(DIRT)).unwrap(), new);
}

#[test]
fn bad_replacements_are_refused_or_flagged() {
    let (dir, root) = sample_pack();
    let mut harness = start(Some(&root));
    replace_dirt(&mut harness, &dir, b"not an image");
    harness.get_by_label_contains("not a valid PNG image");
    harness.get_by_label("16 × 16 pixels");

    replace_dirt(&mut harness, &dir, &png(16, 48, [0, 0, 0, 255]));
    harness.get_by_label_contains("The shape is different");
}

#[test]
fn unsaved_changes_are_not_lost_silently() {
    let (dir, root) = sample_pack();
    let mut harness = start(Some(&root));
    let new = png(16, 16, [0, 255, 0, 255]);
    replace_dirt(&mut harness, &dir, &new);

    // The window's close button.
    let viewport = harness
        .input_mut()
        .viewports
        .entry(ViewportId::ROOT)
        .or_default();
    viewport.events.push(ViewportEvent::Close);
    harness.step();
    let commands = &harness.output().viewport_output[&ViewportId::ROOT].commands;
    assert!(
        commands.contains(&ViewportCommand::CancelClose),
        "{commands:?}"
    );
    settle(&mut harness);
    click(&mut harness, "Cancel");
    assert!(harness.query_by_label("Save your changes?").is_none());

    // Reloading would lose them too.
    harness.key_press(Key::F5);
    settle(&mut harness);
    click(&mut harness, "Save");
    assert_eq!(Pack::open(&root).unwrap().read(DIRT).unwrap(), new);
}

/// A game jar with one texture the sample pack has, and two it doesn't.
fn sample_game(dir: &TempDir, name: &str, format: u32) -> InstalledVersion {
    sample_game_with(dir, name, format, &[])
}

fn sample_game_with(
    dir: &TempDir,
    name: &str,
    format: u32,
    more_textures: &[&str],
) -> InstalledVersion {
    let jar = dir.path().join(format!("{name}.jar"));
    let mut zip = zip::ZipWriter::new(fs::File::create(&jar).unwrap());
    let files = [
        (
            "version.json",
            format!(r#"{{"pack_version": {{"resource": {format}}}}}"#).into_bytes(),
        ),
        ("pack.png", png(16, 16, [0, 0, 0, 255])),
        (DIRT, png(16, 16, [90, 60, 40, 255])),
        (
            "assets/minecraft/textures/block/fire.png",
            png(16, 64, [255, 120, 0, 255]),
        ),
        (
            "assets/minecraft/textures/block/fire.png.mcmeta",
            FIRE_METADATA.to_vec(),
        ),
        (
            "assets/minecraft/textures/mob/pig.png",
            png(64, 32, [240, 160, 160, 255]),
        ),
    ];
    for (path, bytes) in files {
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&bytes).unwrap();
    }
    for path in more_textures {
        zip.start_file(*path, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&png(16, 16, [9, 9, 9, 255])).unwrap();
    }
    zip.finish().unwrap();
    InstalledVersion {
        name: name.to_owned(),
        launcher: "Test",
        jar,
    }
}

const FIRE_METADATA: &[u8] = br#"{"animation": {"frametime": 3}}"#;

#[test]
fn missing_textures_can_be_shown_and_added() {
    let (dir, root) = sample_pack();
    let versions = vec![sample_game(&dir, "2.0", 99), sample_game(&dir, "1.0", 15)];
    let mut harness = start_with(Some(&root), versions);
    assert!(harness.query_by_label("fire (missing)").is_none());

    click(&mut harness, "Missing");
    // The sample pack is for format 15, so the older version is the right one.
    harness.get_by_label("Compared with Minecraft 1.0");
    harness.get_by_label("Missing (2)");
    harness.get_by_label("2 textures");
    harness.get_by_label("pig (missing)");
    assert!(harness.query_by_label("dirt").is_none());

    click(&mut harness, "All");
    harness.get_by_label("305 textures");
    harness.get_by_label("dirt");

    click(&mut harness, "Missing (2)");
    click(&mut harness, "fire (missing)");
    harness.get_by_label_contains("This is the texture of Minecraft 1.0");
    let new = png(32, 128, [0, 0, 255, 255]);
    let file = dir.path().join("new.png");
    fs::write(&file, &new).unwrap();
    drop_file(&mut harness, &file);
    harness.get_by_label("Added, not saved yet");
    harness.get_by_label("32 × 128 pixels");
    harness.get_by_label("4 frames, 0.60 s");
    harness.get_by_label("Missing (1)");

    click(&mut harness, "Undo adding");
    harness.get_by_label("Missing (2)");
    harness.get_by_label("16 × 64 pixels");

    drop_file(&mut harness, &file);
    click(&mut harness, "Save 1 change");
    harness.get_by_label("Saved 1 texture");
    let fire = root.join("assets/minecraft/textures/block/fire.png");
    assert_eq!(fs::read(&fire).unwrap(), new);
    assert_eq!(
        fs::read(fire.with_extension("png.mcmeta")).unwrap(),
        FIRE_METADATA
    );
}

#[test]
fn outdated_textures_can_be_renamed() {
    const OLD: &str = "assets/minecraft/textures/block/grass_path_top.png";
    const NEW: &str = "assets/minecraft/textures/block/dirt_path_top.png";
    let (dir, root) = sample_pack();
    let write = |path: &str, bytes: &[u8]| {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), bytes).unwrap();
    };
    let path_top = png(32, 32, [150, 130, 70, 255]);
    write(OLD, &path_top);
    // An older name of the same texture, which must not win.
    write(
        "assets/minecraft/textures/blocks/grass_path_top.png",
        &png(8, 8, [1, 1, 1, 255]),
    );
    write(
        "assets/minecraft/textures/block/used_by_model.png",
        &path_top,
    );
    write(
        "assets/minecraft/models/block/x.json",
        br#"{"textures": {"all": "block/used_by_model"}}"#,
    );
    write("assets/minecraft/optifine/ctm/0.png", &path_top);
    write("assets/some_mod/textures/block/thing.png", &path_top);

    let mut harness = start_with(Some(&root), vec![sample_game_with(&dir, "1.0", 15, &[NEW])]);
    // The things, `broken`, `lava` and the two old names.
    click(&mut harness, "Outdated");
    harness.get_by_label("Outdated (304)");
    click(&mut harness, "block");
    harness.get_by_label("3 textures");
    assert!(harness.query_by_label_contains("used_by_model").is_none());

    click(&mut harness, "lava (outdated)");
    harness.get_by_label_contains("It may have been removed");
    click(&mut harness, "grass_path_top (outdated)");
    harness.get_by_label("It is called block/dirt_path_top there.");
    click(&mut harness, "Rename to dirt_path_top");
    harness.get_by_label("Renamed from block/grass_path_top, not saved yet");
    harness.get_by_label("Outdated (303)");
    harness.get_by_label("Missing (2)");
    assert!(root.join(OLD).exists(), "nothing is written yet");

    click(&mut harness, "Undo renaming");
    harness.get_by_label("Outdated (304)");
    harness.get_by_label("Missing (3)");

    click(&mut harness, "Rename 1 texture to its new name");
    click(&mut harness, "Save 1 change");
    assert!(!root.join(OLD).exists());
    assert_eq!(
        fs::read(root.join(NEW)).unwrap(),
        path_top,
        "the latest of the old names wins"
    );
}

#[test]
fn ports_a_pack_to_another_version() {
    const OLD: &str = "assets/minecraft/textures/block/grass_path_top.png";
    const NEW: &str = "assets/minecraft/textures/block/dirt_path_top.png";
    let (dir, root) = sample_pack();
    let path_top = png(32, 32, [150, 130, 70, 255]);
    fs::write(root.join(OLD), &path_top).unwrap();
    let versions = vec![
        sample_game_with(&dir, "2.0", 34, &[NEW]),
        sample_game(&dir, "1.0", 15),
    ];
    let mut harness = start_with(Some(&root), versions);
    let open_window = |harness: &mut Harness<'_, App>| {
        click(harness, "File");
        click(harness, "Port to another version…");
    };

    open_window(&mut harness);
    harness.get_by_label("1 file renamed");
    // The things, `broken` and `lava`.
    harness.get_by_label("Not used by this version (302)");
    click(&mut harness, "Cancel");
    assert!(harness.query_by_label("1 file renamed").is_none());

    // The other version still has the old name.
    open_window(&mut harness);
    harness.get_by_role(egui::Role::ComboBox).click();
    settle(&mut harness);
    click(&mut harness, "1.0");
    harness.get_by_label("Only the version in pack.mcmeta changes");
    harness.get_by_role(egui::Role::ComboBox).click();
    settle(&mut harness);
    click(&mut harness, "2.0");

    click(&mut harness, "Save and open new pack");
    let new = fs::canonicalize(dir.path().join("Sample (2.0)")).unwrap();
    assert_eq!(fs::read(new.join(NEW)).unwrap(), path_top);
    assert!(!new.join(OLD).exists());
    assert!(root.join(OLD).exists(), "the original stays as it is");
    harness.get_by_label("Format 34");
    harness.get_by_label(&format!("Opened {}", new.display()));

    // Porting the original again finds another name instead of overwriting anything.
    let mut harness = start_with(Some(&root), vec![sample_game(&dir, "2.0", 34)]);
    open_window(&mut harness);
    harness.get_by_label_contains("Sample (2.0) 2");
}

#[test]
fn porting_a_changed_pack_keeps_the_changes() {
    let (dir, root) = sample_pack();
    let mut harness = start_with(Some(&root), vec![sample_game(&dir, "2.0", 34)]);
    let new = png(32, 32, [1, 2, 3, 255]);
    replace_dirt(&mut harness, &dir, &new);
    click(&mut harness, "File");
    click(&mut harness, "Port to another version…");
    click(&mut harness, "Save and open new pack");
    let ported = dir.path().join("Sample (2.0)");
    assert_eq!(fs::read(ported.join(DIRT)).unwrap(), new);
    // The original still has them unsaved, and opening the new pack would lose them.
    harness.get_by_label("Save your changes?");
    click(&mut harness, "Cancel");
    harness.get_by_label("Format 15");
    harness.get_by_label("Save 1 change");
}

#[test]
fn starts_in_the_main_texture_folder() {
    let (_dir, root) = sample_pack();
    let file = root.join("assets/minecraft/optifine/ctm/0.png");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, png(16, 16, [0, 0, 0, 255])).unwrap();
    let harness = start(Some(&root));
    harness.get_by_label("303 textures");
    harness.get_by_label("block");
}

#[test]
fn comparing_needs_an_installed_version() {
    let (_dir, root) = sample_pack();
    let mut harness = start(Some(&root));
    click(&mut harness, "Missing");
    harness.get_by_label("303 textures");
}

/// Renders the app to image files, to look at it or to update the documentation:
/// `UI_PACK=pack.zip UI_SELECT=dirt UI_OUT=shot.png cargo test screenshot -- --ignored`
#[test]
#[ignore = "only produces an image"]
fn screenshot() {
    let var = |name: &str| std::env::var(name).ok();
    let pack = var("UI_PACK").map(PathBuf::from);
    let mut harness = start_with(pack.as_deref(), installed_versions());
    // Labels of things to click on, separated by semicolons.
    for label in var("UI_CLICK").unwrap_or_default().split_terminator(';') {
        click(&mut harness, label);
    }
    if let Some(texture) = var("UI_SELECT") {
        // Searching first brings the texture into view.
        harness.get_by_role(egui::Role::TextInput).focus();
        settle(&mut harness);
        let search = var("UI_SEARCH").unwrap_or(texture.clone());
        harness
            .get_by_role(egui::Role::TextInput)
            .type_text(&search);
        settle(&mut harness);
        click(&mut harness, &texture);
    }
    if let Some(image) = var("UI_REPLACE") {
        drop_file(&mut harness, Path::new(&image));
    }
    // Leaves time for all visible thumbnails to load.
    harness.run_steps(60);
    let image = harness.render().unwrap();
    image
        .save(var("UI_OUT").expect("UI_OUT is not set"))
        .unwrap();
}
