# RustPackEditor

A viewer and editor for Minecraft resource packs, written in Rust with
[egui](https://github.com/emilk/egui). It runs on Linux, Windows and macOS.

The project is at an early stage. At the moment it can:

- open packs from folders and zip files
- show the textures of any Minecraft version installed with the official launcher or Prism Launcher
- browse textures by folder, search them, zoom in and play animations
- replace textures with other PNG files, and export copies of them
- show which textures a pack is missing compared with an installed Minecraft version, and add them
- find textures that the game no longer uses under their name, and rename them if the new name is known

Replaced textures are kept in memory until you save. The game's own files are always read-only.

## Running

Install [Rust](https://rustup.rs), then:

```sh
cargo run --release
cargo run --release -- path/to/pack.zip
```

| Shortcut | Action |
| --- | --- |
| Ctrl+O | Open a pack folder |
| Ctrl+Shift+O | Open a pack file |
| Ctrl+S | Save |
| F5 | Reload the pack from disk |
| Arrow keys | Move through the textures |

You can also drop files onto the window: a PNG replaces the selected texture (or adds it, if
it is missing), anything else is opened as a pack. This doesn't work on Wayland yet.

## Structure

- `crates/packcore` reads and changes packs. It doesn't depend on the user interface.
- `crates/rustpackeditor` is the desktop app.

## Testing

```sh
cargo test
```

The game's files can't be included here. To also check against them, point this test at a game jar
or any other pack:

```sh
PACKCORE_TEST_PACK=path/to/client.jar cargo test -p packcore -- --ignored
```

## Texture names

`crates/packcore/src/renames.txt` lists how the game's textures were renamed over time. It is made
by comparing the images in different versions of the game. To extend it when a new version comes
out, see `crates/packcore/examples/find_renames.rs`.

This project is not affiliated with Mojang or Microsoft.
