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
- port packs to any installed Minecraft version, newer or older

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

## Porting

*File → Port to another version…* converts the open pack and saves the result as a new one. The
original is never changed. Porting covers:

- textures, models and blockstates that have another name in the version, and the references to
  them in other files
- images such as `gui/icons.png` that were split into many small ones over time, in both directions
- the files that choose the model of an item since 1.21.4, if they always choose the same one
- the version in `pack.mcmeta`

The window lists what is left to do by hand. That includes textures whose layout changed, blocks
that were split into several in 1.13, and items that change their model with their state.
Overlays, language files and OptiFine rules are copied unchanged.

There is also a command line version: `cargo run --release --example port -- pack game.jar new-pack`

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

## Names in different versions

Three lists in `crates/packcore/src` describe how the game's files changed over time. They are made
by comparing the files of many versions, with the programs in `crates/packcore/examples`. Run
those again when a new version comes out.

| List | Contents | Made by |
| --- | --- | --- |
| `renames.txt` | Renamed textures | `find_renames.rs` |
| `model_renames.txt` | Renamed models and blockstates | `find_model_renames.rs` |
| `sprites.txt` | Images that were split into smaller ones | `find_sprites.rs` |

This project is not affiliated with Mojang or Microsoft.
