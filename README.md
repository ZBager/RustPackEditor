# RustPackEditor

A viewer and editor for Minecraft resource packs, written in Rust with
[egui](https://github.com/emilk/egui). It runs on Linux, Windows and macOS.

The project is at an early stage. At the moment it can:

- open packs from folders and zip files
- show the textures of any Minecraft version installed with the official launcher or Prism Launcher
- browse textures by folder, search them, zoom in and play animations
- replace textures with other PNG files, and export copies of them
- edit textures in programs like Krita, GIMP or Photoshop, including ones the pack is missing
- show which textures a pack is missing compared with an installed Minecraft version, and add them
- find textures that the game no longer uses under their name, and rename them if the new name is known
- port packs to any installed Minecraft version, newer or older

Changed textures are kept in memory until you save. The game's own files are always read-only.

## Downloading

GitHub builds the app for Linux, Windows and macOS (Apple silicon) after every change. Open the
latest successful run on the *Actions* tab and pick the file for your system under *Artifacts*. This
needs a GitHub account.

The builds aren't signed, so Windows and macOS warn about them. On macOS, allow the app under
*System Settings → Privacy & Security* after the first attempt to start it.

## Building

Install [Rust](https://rustup.rs), then run:

```sh
cargo run --release
cargo run --release -- path/to/pack.zip
```

## Shortcuts

| Shortcut | Action |
| --- | --- |
| Ctrl+O | Open a pack folder |
| Ctrl+Shift+O | Open a pack file |
| Ctrl+S | Save |
| F5 | Reload the pack from disk |
| Ctrl+E | Edit the selected texture in the program that was used last |
| Arrow keys | Move through the textures |

You can also drop files onto the window: a PNG replaces the selected texture (or adds it, if
it is missing), anything else is opened as a pack. This doesn't work on Wayland yet.

## Editing in other programs

*Edit in …* opens a copy of the selected texture in an image editor. Whenever you save it there, the
texture changes here too, as an unsaved change like any other. If the pack is missing the texture,
you get the game's version, and it is added to the pack when you save it in the editor.

The app looks for installed editors: through the start menu on Linux, and in the usual folders on
Windows and macOS. *Edit with… → Other program…* adds any other one.

- **GIMP** only saves its own format with Ctrl+S. Use *File → Overwrite* instead.
- **Layers** don't fit into a PNG file. Export the image as a PNG over the opened file to update the
  texture. You can keep the version with layers next to it.

The copies are in the app's data folder, in `editing` (on Linux
`~/.local/share/rustpackeditor/editing`). They are deleted when you quit, but other files that you
save there are kept.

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

## License

This project is available under the [MIT License](LICENSE).

It is not affiliated with Mojang or Microsoft.
