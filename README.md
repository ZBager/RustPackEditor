# RustPackEditor

A viewer and editor for Minecraft resource packs, written in Rust with
[egui](https://github.com/emilk/egui). It runs on Linux, Windows and macOS.

It can:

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

The [releases](https://github.com/ZBager/RustPackEditor/releases) have a file for each system:

| System | File |
| --- | --- |
| Linux (x86-64) | `rustpackeditor-linux-x64.tar.gz` |
| Windows (x86-64) | `rustpackeditor-windows-x64.zip` |
| macOS (Apple silicon) | `rustpackeditor-macos-arm64.tar.gz` |

Unpack it and start the program inside. There is nothing to install.

- **Linux** needs glibc 2.39 or newer, as in Ubuntu 24.04, Fedora 40 and Debian 13. On older
  systems, [build it yourself](#building).
- **Windows and macOS** warn about the app, because it isn't signed. On macOS, allow it under
  *System Settings → Privacy & Security* after the first attempt to start it.

GitHub also builds the app after every change. Those builds are on the *Actions* tab, under
*Artifacts* of each run, and need a GitHub account.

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
- images such as `gui/icons.png` that were split into many small ones over time
- textures that show the same in another layout: chests, banners and shields (1.15), creative tabs
  (1.19.3), magma cubes (1.21.4), cows and pigs (1.21.5), beds and signs (26.2)
- blocks whose states are in other files, such as slabs, torches and buttons (1.13), walls (1.16) and
  cauldrons (1.17)
- items that change their model, such as bows and clocks. Until 1.21.3, their models had
  `overrides`, and since 1.21.4 there is a separate file for each item
- overlays: the one for the closest version becomes part of the new pack
- the version in `pack.mcmeta`

All of this works in both directions, except that a pack can't bring along what the other version
doesn't have. The window lists what needs attention. Some things have to be done by hand:

- textures that Mojang drew again for another 3D model, such as horses (1.13), villagers (1.14) and
  rabbits (26.1)
- items that depend on something an older version doesn't know
- language files and OptiFine rules, which are copied unchanged. The game doesn't read language files
  from before 1.13 anymore

Look at the new pack in the game before you publish it.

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

The lists in `crates/packcore/src` describe how the game's files changed over time. Most are made
by comparing the files of many versions, with the programs in `crates/packcore/examples`. Run
those again when a new version comes out.

| List | Contents | Made by |
| --- | --- | --- |
| `renames.txt` | Renamed textures | `find_renames.rs` |
| `model_renames.txt` | Renamed models and blockstates | `find_model_renames.rs` |
| `sprites.txt` | Images that were split into smaller ones | `find_sprites.rs` |
| `layouts.txt` | Textures whose parts were arranged in another way | Hand |
| `block_states.txt` | Block states that moved to other files | Hand |

## License

This project is available under the [MIT License](LICENSE).

The downloads contain libraries and fonts by others. Their licenses are in
`THIRD-PARTY-LICENSES.txt`, which `cargo run --example licenses -- THIRD-PARTY-LICENSES.txt` makes.

It is not affiliated with Mojang or Microsoft.
