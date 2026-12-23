use std::{
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
};

use packcore::{
    Error, Pack, RgbaImage, Texture,
    minecraft::{InstalledVersion, best_match},
};
use tempfile::TempDir;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const MCMETA: &[u8] = br#"{"pack": {"pack_format": 15, "description": "Test"}}"#;
const DIRT: &str = "assets/minecraft/textures/block/dirt.png";
const STONE: &str = "assets/minecraft/textures/block/stone.png";

fn png(width: u32, height: u32, shade: u8) -> Vec<u8> {
    let image = RgbaImage::from_pixel(width, height, image::Rgba([shade, shade, shade, 255]));
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn sample_files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("pack.mcmeta", MCMETA.to_vec()),
        (DIRT, png(16, 16, 10)),
        (STONE, png(16, 16, 20)),
        ("assets/minecraft/lang/en_us.json", b"{}".to_vec()),
    ]
}

fn folder_pack() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("My.Pack");
    for (path, bytes) in sample_files() {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }
    (dir, root)
}

fn write_zip(path: &Path, files: &[(&str, Vec<u8>)]) {
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    zip.set_comment("made by a test").unwrap();
    zip.add_directory("assets/", SimpleFileOptions::default())
        .unwrap();
    for (i, (name, bytes)) in files.iter().enumerate() {
        let method = if i % 2 == 0 {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        zip.start_file(
            *name,
            SimpleFileOptions::default().compression_method(method),
        )
        .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

fn zip_pack() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("My.Pack.zip");
    write_zip(&path, &sample_files());
    (dir, path)
}

/// Reads an archive without going through `Pack`.
fn zip_contents(path: &Path) -> Vec<(String, Vec<u8>)> {
    let mut zip = ZipArchive::new(File::open(path).unwrap()).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut entry = zip.by_index(i).unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (entry.name().unwrap().into_owned(), bytes)
        })
        .collect()
}

#[test]
fn folder_and_zip_look_the_same() {
    let (_dir, folder) = folder_pack();
    let (_dir2, zip) = zip_pack();
    for path in [folder, zip] {
        let mut pack = Pack::open(path).unwrap();
        assert_eq!(pack.name(), "My.Pack");
        assert_eq!(pack.entries().len(), 4);
        assert_eq!(pack.textures().collect::<Vec<_>>(), [DIRT, STONE]);
        assert_eq!(pack.info().unwrap().unwrap().description, "Test");
        assert_eq!(pack.read(DIRT).unwrap(), png(16, 16, 10));
        assert!(matches!(pack.read("nope.png"), Err(Error::MissingEntry(_))));
    }
}

#[test]
fn changes_stay_in_memory_until_saved() {
    let (_dir, root) = folder_pack();
    let mut pack = Pack::open(&root).unwrap();
    pack.replace(DIRT, png(32, 32, 99)).unwrap();
    assert!(pack.is_modified(DIRT));
    assert_eq!(pack.read(DIRT).unwrap(), png(32, 32, 99));
    assert_eq!(pack.read_saved(DIRT).unwrap(), png(16, 16, 10));
    assert_eq!(fs::read(root.join(DIRT)).unwrap(), png(16, 16, 10));

    assert!(pack.revert(DIRT));
    assert_eq!(pack.read(DIRT).unwrap(), png(16, 16, 10));
    assert_eq!(pack.unsaved().len(), 0);
}

#[test]
fn saving_a_folder_only_touches_changed_files() {
    let (_dir, root) = folder_pack();
    let untouched = fs::metadata(root.join(STONE)).unwrap().modified().unwrap();
    let mut pack = Pack::open(&root).unwrap();
    pack.replace(DIRT, png(32, 32, 99)).unwrap();
    pack.save().unwrap();

    assert_eq!(pack.unsaved().len(), 0);
    assert_eq!(fs::read(root.join(DIRT)).unwrap(), png(32, 32, 99));
    assert_eq!(
        fs::metadata(root.join(STONE)).unwrap().modified().unwrap(),
        untouched
    );
    // No temporary files are left behind.
    assert_eq!(
        fs::read_dir(root.join(DIRT).parent().unwrap())
            .unwrap()
            .count(),
        2
    );
}

#[test]
fn saving_a_zip_keeps_everything_else() {
    let (dir, path) = zip_pack();
    let mut expected = zip_contents(&path);
    expected
        .iter_mut()
        .find(|(name, _)| name == DIRT)
        .unwrap()
        .1 = png(32, 32, 99);

    let mut pack = Pack::open(&path).unwrap();
    pack.replace(DIRT, png(32, 32, 99)).unwrap();
    pack.save().unwrap();

    assert_eq!(
        zip_contents(&path),
        expected,
        "same entries in the same order"
    );
    let zip = ZipArchive::new(File::open(&path).unwrap()).unwrap();
    assert_eq!(zip.comment(), b"made by a test");
    // Windows can't replace a file that is still open.
    drop(zip);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

    // The pack stays usable, and can be saved again.
    assert_eq!(pack.read(DIRT).unwrap(), png(32, 32, 99));
    pack.replace(STONE, png(8, 8, 1)).unwrap();
    pack.save().unwrap();
    assert_eq!(
        Pack::open(&path).unwrap().read(STONE).unwrap(),
        png(8, 8, 1)
    );
}

#[cfg(windows)]
#[test]
fn changes_survive_while_another_program_uses_the_pack() {
    let (dir, path) = zip_pack();
    let before = fs::read(&path).unwrap();
    let mut pack = Pack::open(&path).unwrap();
    pack.replace(DIRT, png(32, 32, 99)).unwrap();

    let other_program = File::open(&path).unwrap();
    assert!(matches!(pack.save(), Err(Error::InUse { .. })));
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    assert!(pack.is_modified(DIRT));
    assert_eq!(pack.read(DIRT).unwrap(), png(32, 32, 99));
    assert!(pack.read(STONE).is_ok());

    drop(other_program);
    pack.save().unwrap();
    assert_eq!(
        Pack::open(&path).unwrap().read(DIRT).unwrap(),
        png(32, 32, 99)
    );
}

#[test]
fn saving_does_not_overwrite_someone_elses_changes() {
    let (_dir, path) = zip_pack();
    let mut pack = Pack::open(&path).unwrap();
    pack.replace(DIRT, png(32, 32, 99)).unwrap();

    write_zip(&path, &[("pack.mcmeta", MCMETA.to_vec())]);
    let theirs = fs::read(&path).unwrap();
    assert!(matches!(pack.save(), Err(Error::ChangedOnDisk(_))));
    assert_eq!(fs::read(&path).unwrap(), theirs);
    assert_eq!(pack.unsaved().len(), 1, "the change is still pending");
}

#[cfg(unix)]
#[test]
fn saving_keeps_permissions_and_links() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let (dir, path) = zip_pack();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let link = dir.path().join("link.zip");
    symlink(&path, &link).unwrap();

    let mut pack = Pack::open(&link).unwrap();
    pack.replace(DIRT, png(32, 32, 99)).unwrap();
    pack.save().unwrap();

    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(
        Pack::open(&path).unwrap().read(DIRT).unwrap(),
        png(32, 32, 99)
    );
}

#[test]
fn added_files_are_saved_and_can_be_reverted() {
    const NEW: &str = "assets/minecraft/textures/entity/pig/pig.png";
    let (_dir, folder) = folder_pack();
    let (_dir2, zip) = zip_pack();
    for path in [folder, zip] {
        let mut pack = Pack::open(&path).unwrap();
        pack.add(NEW, png(8, 8, 5)).unwrap();
        assert!(pack.contains(NEW) && pack.is_added(NEW) && pack.is_modified(NEW));
        assert!(matches!(pack.read_saved(NEW), Err(Error::MissingEntry(_))));
        assert!(pack.revert(NEW));
        assert!(!pack.contains(NEW));

        pack.add(NEW, png(8, 8, 5)).unwrap();
        pack.replace(DIRT, png(8, 8, 6)).unwrap();
        pack.save().unwrap();
        assert!(!pack.is_added(NEW));
        assert_eq!(pack.unsaved().len(), 0);

        let mut reopened = Pack::open(&path).unwrap();
        assert_eq!(reopened.entries().len(), 5);
        assert_eq!(reopened.read(NEW).unwrap(), png(8, 8, 5));
        assert_eq!(reopened.read(DIRT).unwrap(), png(8, 8, 6));
        assert_eq!(reopened.read(STONE).unwrap(), png(16, 16, 20));
    }
}

#[test]
fn added_files_stay_inside_the_pack() {
    let (_dir, root) = folder_pack();
    let mut pack = Pack::open(&root).unwrap();
    for path in [
        "../evil.png",
        "assets/../../evil.png",
        "/evil.png",
        "C:/evil.png",
        "a\\b.png",
        "a//b.png",
        "",
    ] {
        assert!(
            matches!(pack.add(path, Vec::new()), Err(Error::InvalidPath(_))),
            "{path}"
        );
    }
}

#[test]
fn adding_does_not_overwrite_a_file_created_by_someone_else() {
    let (_dir, root) = folder_pack();
    let path = "assets/minecraft/textures/block/new.png";
    let mut pack = Pack::open(&root).unwrap();
    pack.add(path, png(8, 8, 5)).unwrap();
    fs::write(root.join(path), "theirs").unwrap();
    assert!(matches!(pack.save(), Err(Error::ChangedOnDisk(_))));
    assert_eq!(fs::read(root.join(path)).unwrap(), b"theirs");
}

#[cfg(unix)]
#[test]
fn added_files_are_not_private() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, root) = folder_pack();
    let path = "assets/minecraft/textures/block/new.png";
    let mut pack = Pack::open(&root).unwrap();
    pack.add(path, png(8, 8, 5)).unwrap();
    pack.save().unwrap();
    // The existing file was created the usual way, so the new one should match it.
    let mode = |path: &str| fs::metadata(root.join(path)).unwrap().permissions().mode();
    assert_eq!(mode(path), mode(DIRT));
}

#[test]
fn renamed_files_move_when_saved() {
    const NEW: &str = "assets/minecraft/textures/other/earth.png";
    let (_dir, folder) = folder_pack();
    let (_dir2, zip) = zip_pack();
    for path in [folder, zip] {
        let mut pack = Pack::open(&path).unwrap();
        pack.rename(DIRT, NEW).unwrap();
        assert!(pack.contains(NEW) && !pack.contains(DIRT));
        assert_eq!(pack.renamed_from(NEW), Some(DIRT));
        assert_eq!(pack.read(NEW).unwrap(), png(16, 16, 10));
        let mut on_disk = Pack::open(&path).unwrap();
        assert!(
            on_disk.read(DIRT).is_ok() && !on_disk.contains(NEW),
            "nothing is written yet"
        );
        // Windows can't replace a file that is still open.
        drop(on_disk);

        pack.save().unwrap();
        assert!(!pack.has_unsaved_changes());
        assert_eq!(pack.renamed_from(NEW), None);
        let mut on_disk = Pack::open(&path).unwrap();
        assert_eq!(on_disk.entries().len(), 4);
        assert!(!on_disk.contains(DIRT));
        assert_eq!(on_disk.read(NEW).unwrap(), png(16, 16, 10));
    }
}

#[test]
fn renaming_can_be_undone() {
    let (_dir, root) = folder_pack();
    let mut pack = Pack::open(&root).unwrap();
    let state = |pack: &mut Pack| {
        (
            pack.entries().map(str::to_owned).collect::<Vec<_>>(),
            pack.read(DIRT).unwrap(),
        )
    };
    let before = state(&mut pack);

    pack.rename(DIRT, "assets/a.png").unwrap();
    assert!(pack.revert("assets/a.png"));
    assert_eq!(state(&mut pack), before);
    assert!(!pack.has_unsaved_changes());

    // Several renames in a row are undone at once.
    pack.rename(DIRT, "assets/a.png").unwrap();
    pack.rename("assets/a.png", "assets/b.png").unwrap();
    assert_eq!(pack.renamed_from("assets/b.png"), Some(DIRT));
    pack.revert("assets/b.png");
    assert_eq!(state(&mut pack), before);

    // Going back to the old name is the same as undoing.
    pack.rename(DIRT, "assets/a.png").unwrap();
    pack.rename("assets/a.png", DIRT).unwrap();
    assert_eq!(state(&mut pack), before);
    assert!(!pack.has_unsaved_changes());

    // Changes from before the rename survive.
    pack.replace(DIRT, png(8, 8, 77)).unwrap();
    pack.rename(DIRT, "assets/a.png").unwrap();
    assert_eq!(pack.read("assets/a.png").unwrap(), png(8, 8, 77));
    pack.revert("assets/a.png");
    assert_eq!(pack.read(DIRT).unwrap(), png(8, 8, 77));
    pack.revert(DIRT);
    assert_eq!(state(&mut pack), before);
}

#[test]
fn renaming_never_overwrites() {
    let (_dir, root) = folder_pack();
    let mut pack = Pack::open(&root).unwrap();
    assert!(matches!(
        pack.rename(DIRT, STONE),
        Err(Error::AlreadyExists(_))
    ));
    assert!(matches!(
        pack.rename(DIRT, "../evil.png"),
        Err(Error::InvalidPath(_))
    ));
    // The old name of a renamed file is only free after saving.
    pack.rename(DIRT, "assets/a.png").unwrap();
    assert!(matches!(
        pack.rename(STONE, DIRT),
        Err(Error::AlreadyExists(_))
    ));

    // Adding a new file there keeps both.
    pack.add(DIRT, png(8, 8, 1)).unwrap();
    pack.save().unwrap();
    assert_eq!(
        fs::read(root.join("assets/a.png")).unwrap(),
        png(16, 16, 10)
    );
    assert_eq!(fs::read(root.join(DIRT)).unwrap(), png(8, 8, 1));
}

#[test]
fn renaming_does_not_delete_someone_elses_changes() {
    let (_dir, root) = folder_pack();
    let mut pack = Pack::open(&root).unwrap();
    pack.rename(DIRT, "assets/a.png").unwrap();
    fs::write(root.join(DIRT), "their longer and newer version").unwrap();
    assert!(matches!(pack.save(), Err(Error::ChangedOnDisk(_))));
    assert_eq!(
        fs::read(root.join(DIRT)).unwrap(),
        b"their longer and newer version"
    );
    assert!(root.join("assets/a.png").exists());
    assert!(pack.has_unsaved_changes(), "the old file still has to go");
}

#[test]
fn renaming_removes_folders_it_leaves_empty() {
    let (_dir, root) = folder_pack();
    let mut pack = Pack::open(&root).unwrap();
    pack.rename(DIRT, "assets/a.png").unwrap();
    pack.save().unwrap();
    assert!(root.join(STONE).exists());
    pack.rename(STONE, "assets/b.png").unwrap();
    pack.save().unwrap();
    assert!(!root.join("assets/minecraft/textures").exists());
    assert!(root.join("assets/minecraft/lang/en_us.json").exists());
}

#[test]
fn finds_textures_that_the_pack_itself_uses() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pack.zip");
    let json = |text: &str| text.as_bytes().to_vec();
    write_zip(
        &path,
        &[
            (
                "assets/minecraft/models/block/a.json",
                json(r#"{"textures": {"all": "block/a", "side": "minecraft:block/b"}}"#),
            ),
            (
                "assets/my/font/default.json",
                json(r#"{"providers": [{"file": "my:font/icons.png"}]}"#),
            ),
            (
                "assets/minecraft/particles/flame.json",
                json(r#"{"textures": ["minecraft:my_flame"]}"#),
            ),
            (
                "assets/minecraft/equipment/iron.json",
                json(r#"{"layers": {"humanoid": [{"texture": "steel"}]}}"#),
            ),
            (
                "assets/minecraft/optifine/cit/sword.properties",
                json("type=item\ntexture=textures/item/my_sword.png\n"),
            ),
            ("assets/minecraft/models/broken.json", json("{")),
        ],
    );
    let mentioned = packcore::names::mentioned_textures(&mut Pack::open(&path).unwrap());
    for path in [
        "minecraft/textures/block/a",
        "minecraft/textures/block/b",
        "my/textures/font/icons",
        "minecraft/textures/particle/my_flame",
        "minecraft/textures/entity/equipment/humanoid/steel",
        "minecraft/textures/item/my_sword",
    ] {
        assert!(mentioned.contains(&format!("assets/{path}.png")), "{path}");
    }
    assert!(!mentioned.contains("assets/minecraft/textures/block/c.png"));
}

#[test]
fn finds_the_version_a_pack_was_made_for() {
    let dir = tempfile::tempdir().unwrap();
    let version = |name: &str, pack_version: &str| {
        let jar = dir.path().join(format!("{name}.jar"));
        let json = format!(r#"{{"pack_version": {pack_version}}}"#);
        write_zip(
            &jar,
            &[(DIRT, png(16, 16, 0)), ("version.json", json.into_bytes())],
        );
        InstalledVersion {
            name: name.to_owned(),
            launcher: "Test",
            jar,
        }
    };
    let versions = [
        version("26.4.1", r#"{"resource_major": 104, "resource_minor": 0}"#),
        version("1.21.1", r#"{"resource": 34}"#),
        version("1.20.1", r#"{"resource": 15}"#),
    ];
    let best = |pack: &str| {
        let json = format!(r#"{{"pack": {pack}}}"#);
        let formats = packcore::PackInfo::parse(json.as_bytes())
            .unwrap()
            .formats
            .unwrap();
        best_match(&versions, &formats).map(|version| version.name.as_str())
    };
    assert_eq!(
        best(r#"{"min_format": 97, "max_format": 104}"#),
        Some("26.4.1")
    );
    assert_eq!(best(r#"{"supported_formats": [15, 40]}"#), Some("1.21.1"));
    assert_eq!(best(r#"{"pack_format": 15}"#), Some("1.20.1"));
    assert_eq!(best(r#"{"pack_format": 18}"#), None);
}

#[test]
fn jars_are_read_only() {
    let (dir, path) = zip_pack();
    let jar = dir.path().join("game.jar");
    fs::rename(path, &jar).unwrap();
    let mut pack = Pack::open(&jar).unwrap();
    assert!(pack.is_read_only());
    assert!(matches!(
        pack.replace(DIRT, Vec::new()),
        Err(Error::ReadOnly)
    ));
}

#[test]
fn rejects_things_that_are_not_packs() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(Pack::open(dir.path()), Err(Error::NotAPack(_))));

    let other = dir.path().join("other.zip");
    write_zip(&other, &[("readme.txt", Vec::new())]);
    assert!(matches!(Pack::open(&other), Err(Error::NotAPack(_))));

    let nested = dir.path().join("nested.zip");
    write_zip(&nested, &[("My Pack/pack.mcmeta", MCMETA.to_vec())]);
    assert!(
        matches!(Pack::open(&nested), Err(Error::NestedPack { folder, .. }) if folder == "My Pack")
    );

    let text = dir.path().join("text.zip");
    fs::write(&text, "not a zip").unwrap();
    assert!(matches!(Pack::open(&text), Err(Error::Archive { .. })));
}

fn texture(width: u32, height: u32, metadata: &str) -> Texture {
    Texture::decode(&png(width, height, 0), Some(metadata.as_bytes())).unwrap()
}

#[test]
fn animation_defaults_to_square_frames() {
    let animation = texture(16, 64, r#"{"animation": {}}"#).animation.unwrap();
    assert_eq!((animation.frame_width, animation.frame_height), (16, 16));
    assert_eq!(
        animation
            .frames
            .iter()
            .map(|frame| frame.index)
            .collect::<Vec<_>>(),
        [0, 1, 2, 3]
    );
    assert_eq!(animation.duration(), 4.0 / 20.0);
}

#[test]
fn animation_follows_the_frame_list() {
    let json = r#"{"animation": {"frametime": 2, "frames": [3, {"index": 1, "time": 6}, 9, 0]}}"#;
    let animation = texture(16, 64, json).animation.unwrap();
    // Frame 9 doesn't exist in the image and is skipped.
    let frames: Vec<_> = animation
        .frames
        .iter()
        .map(|frame| (frame.index, frame.ticks))
        .collect();
    assert_eq!(frames, [(3, 2), (1, 6), (0, 2)]);

    let playback = animation.at(5.0 / 20.0);
    assert_eq!((playback.current, playback.next), (1, 2));
    assert!((playback.progress - 0.5).abs() < 1e-6);
    // It loops.
    assert_eq!(animation.at(animation.duration() + 0.01).current, 0);
    assert_eq!(animation.start_of(2), 8.0 / 20.0);
}

#[test]
fn frames_can_form_a_grid() {
    let json = r#"{"animation": {"width": 16, "height": 8}}"#;
    let animation = texture(32, 16, json).animation.unwrap();
    assert_eq!((animation.columns, animation.rows), (2, 2));
    assert_eq!(animation.frame_origin(3), (16, 8));
}

#[test]
fn broken_metadata_still_shows_the_image() {
    for json in [
        "{",
        r#"{"animation": {"height": 5}}"#,
        r#"{"animation": {"frames": [99]}}"#,
        r#"{"animation": {"frametime": 0}}"#,
    ] {
        let texture = texture(16, 16, json);
        assert!(texture.problem.is_some(), "{json}");
        assert!(texture.animation.is_none());
    }
}

#[test]
fn warns_about_suspicious_replacements() {
    let animated = r#"{"animation": {}}"#;
    let old = texture(16, 64, animated);
    assert!(
        old.replacement_warnings(&texture(32, 128, animated))
            .is_empty(),
        "HD version"
    );
    assert_eq!(
        old.replacement_warnings(&texture(16, 32, animated)).len(),
        2
    );
}

/// Checks this crate against the real game. Run it with
/// `PACKCORE_TEST_PACK=/path/to/client.jar cargo test -- --ignored`.
#[test]
#[ignore = "needs a game jar"]
fn every_texture_in_a_real_pack_decodes() {
    let path = std::env::var_os("PACKCORE_TEST_PACK").expect("PACKCORE_TEST_PACK is not set");
    let mut pack = Pack::open(path).unwrap();
    let textures: Vec<String> = pack.textures().map(str::to_owned).collect();
    let mut animated = 0;
    let mut problems = Vec::new();
    for path in &textures {
        match Texture::load(&mut pack, path) {
            Ok(texture) => {
                animated += usize::from(texture.animation.is_some());
                problems.extend(texture.problem.map(|problem| format!("{path}: {problem}")));
            }
            Err(error) => problems.push(format!("{path}: {error}")),
        }
    }
    println!("{} textures, {animated} animated", textures.len());
    assert!(problems.is_empty(), "{problems:#?}");
}
