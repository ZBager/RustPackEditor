//! Everything that belongs to the currently opened pack.

use std::{collections::HashSet, path::Path};

use egui::{Context, TextureHandle};
use packcore::{
    Error, Pack, PackInfo, ReplacementWarning, Result, Texture,
    minecraft::InstalledVersion,
    names::{self, mentioned_textures},
};

use crate::{
    canvas::View,
    thumbnails::{Thumbnail, Thumbnails, upload},
    tree::Folder,
};

const ICON: &str = "pack.png";

pub struct Session {
    pub pack: Pack,
    pub info: Result<Option<PackInfo>>,
    pub icon: Option<TextureHandle>,
    pub tree: Folder,
    thumbnails: Thumbnails,
    pub preview: Option<Preview>,
    /// Set when the selection should be scrolled into view.
    pub reveal_selection: bool,
    /// The game version that shows which textures are missing.
    reference: Option<Reference>,
    show: Show,
    /// Textures that the pack's own files use. Filled in for the first comparison.
    mentioned: Option<HashSet<String>>,
    missing_count: usize,
    outdated_count: usize,
    /// Only textures whose path starts with this are shown.
    folder: String,
    search: String,
    visible: Vec<String>,
}

/// Which textures to show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    InPack,
    /// Textures that the game has and the pack doesn't.
    Missing,
    /// Textures that the pack has and the game doesn't use.
    Outdated,
    All,
}

struct Reference {
    version: InstalledVersion,
    pack: Pack,
    thumbnails: Thumbnails,
    /// The start of the paths of the game's textures, once per namespace.
    texture_folders: HashSet<String>,
}

impl Reference {
    /// The game's textures that a pack can replace. This leaves out the icon of the jar.
    fn textures(&self) -> impl Iterator<Item = &str> {
        self.pack
            .textures()
            .filter(|path| path.starts_with("assets/"))
    }
}

/// The selected texture.
pub struct Preview {
    pub path: String,
    pub file_size: usize,
    pub content: Result<(Texture, TextureHandle)>,
    pub warnings: Vec<ReplacementWarning>,
    pub view: View,
    pub player: Player,
}

/// The state of the animation controls.
pub struct Player {
    pub playing: bool,
    /// Show the image as it is stored, with all frames.
    pub show_all_frames: bool,
    /// The position in the animation, in seconds.
    pub position: f64,
    /// When the position was last updated.
    updated: Option<f64>,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            playing: true,
            show_all_frames: false,
            position: 0.0,
            updated: None,
        }
    }
}

impl Player {
    pub fn advance(&mut self, now: f64) {
        let elapsed = now - self.updated.replace(now).unwrap_or(now);
        if self.playing {
            self.position += elapsed;
        }
    }
}

impl Session {
    pub fn open(ctx: &Context, path: &Path) -> Result<Self> {
        let mut pack = Pack::open(path)?;
        let info = pack.info();
        let mut session = Self {
            info,
            icon: load_icon(ctx, &mut pack),
            tree: Folder::default(),
            thumbnails: Thumbnails::default(),
            preview: None,
            reveal_selection: false,
            reference: None,
            show: Show::default(),
            mentioned: None,
            missing_count: 0,
            outdated_count: 0,
            folder: String::new(),
            search: String::new(),
            visible: Vec::new(),
            pack,
        };
        session.refresh_tree();
        session.folder = session.tree.main_folder().to_owned();
        session.refresh_visible();
        Ok(session)
    }

    /// Reads the pack from disk again, staying at the same place in it.
    pub fn reload(&self, ctx: &Context) -> Result<Self> {
        let mut new = Self::open(ctx, self.pack.root())?;
        new.folder.clone_from(&self.folder);
        new.search.clone_from(&self.search);
        if let Some(reference) = &self.reference {
            new.compare_with(ctx, reference.version.clone())?;
        }
        new.set_show(self.show);
        if let Some(path) = self.selected() {
            new.select(ctx, path);
        }
        Ok(new)
    }

    /// The game version that the pack is compared with.
    pub fn compared_with(&self) -> Option<&InstalledVersion> {
        self.reference.as_ref().map(|reference| &reference.version)
    }

    pub fn compare_with(&mut self, ctx: &Context, version: InstalledVersion) -> Result<()> {
        let pack = Pack::open(&version.jar)?;
        self.reference = Some(Reference {
            texture_folders: pack
                .textures()
                .filter_map(texture_folder)
                .map(str::to_owned)
                .collect(),
            pack,
            version,
            thumbnails: Thumbnails::default(),
        });
        if self.mentioned.is_none() {
            self.mentioned = Some(mentioned_textures(&mut self.pack));
        }
        self.refresh_tree();
        self.refresh_visible();
        // The selected texture may look different in this version, or not exist.
        if let Some(path) = self.selected().map(str::to_owned)
            && self.is_missing(&path)
        {
            self.load_preview(ctx, &path);
        }
        Ok(())
    }

    pub fn show(&self) -> Show {
        self.show
    }

    /// Showing missing textures needs [`Session::compare_with`] to be called before.
    pub fn set_show(&mut self, show: Show) {
        self.show = show;
        self.refresh_tree();
        if !self
            .shown_textures()
            .iter()
            .any(|path| path.starts_with(&self.folder))
        {
            self.folder = self.tree.main_folder().to_owned();
        }
        self.refresh_visible();
    }

    /// Whether the game has a texture that the pack doesn't replace.
    pub fn is_missing(&self, path: &str) -> bool {
        !self.pack.contains(path)
    }

    /// Whether the pack has a texture that the game doesn't use, probably because it has another
    /// name in the version that the pack is compared with.
    pub fn is_outdated(&self, path: &str) -> bool {
        let (Some(reference), Some(mentioned)) = (&self.reference, &self.mentioned) else {
            return false;
        };
        // Textures of mods and OptiFine are left out, because the game's files say nothing
        // about them.
        texture_folder(path).is_some_and(|folder| reference.texture_folders.contains(folder))
            && self.pack.contains(path)
            && !reference.pack.contains(path)
            && !mentioned.contains(path)
    }

    /// What the game calls an outdated texture, if that is known.
    pub fn new_name(&self, path: &str) -> Option<String> {
        let reference = self.reference.as_ref()?;
        names::name_in_version(path, |name| reference.pack.contains(name))
    }

    /// The outdated textures that can be renamed, with their new names.
    pub fn renames(&self) -> Vec<(String, String)> {
        let mut renames: Vec<(String, String)> = self
            .outdated_textures()
            .filter_map(|path| Some((path.to_owned(), self.new_name(path)?)))
            .filter(|(_, new)| !self.pack.contains(new))
            .collect();
        // If a pack has the same texture under several old names, the latest one counts.
        renames.sort_by(|(a, new_a), (b, new_b)| {
            new_a
                .cmp(new_b)
                .then_with(|| names::age(b).cmp(&names::age(a)))
        });
        renames.dedup_by(|(_, a), (_, b)| a == b);
        renames
    }

    pub fn missing_count(&self) -> usize {
        self.missing_count
    }

    pub fn outdated_count(&self) -> usize {
        self.outdated_count
    }

    /// Reads a texture from the pack, or from the game if the pack is missing it.
    pub fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        self.source_of(path)?.read(path)
    }

    pub fn thumbnail(&mut self, ctx: &Context, path: &str) -> Thumbnail<'_> {
        match &mut self.reference {
            Some(reference) if !self.pack.contains(path) => {
                reference.thumbnails.get(ctx, &mut reference.pack, path)
            }
            _ => self.thumbnails.get(ctx, &mut self.pack, path),
        }
    }

    /// Must be called once per frame, before [`Session::thumbnail`].
    pub fn begin_frame(&mut self) {
        self.thumbnails.begin_frame();
        if let Some(reference) = &mut self.reference {
            reference.thumbnails.begin_frame();
        }
    }

    /// How many textures have unsaved changes. At least 1 if there is anything to save.
    pub fn unsaved_count(&self) -> usize {
        if !self.pack.has_unsaved_changes() {
            return 0;
        }
        let textures = self.pack.unsaved().filter(|path| path.ends_with(".png"));
        textures.count().max(1)
    }

    fn source_of(&mut self, path: &str) -> Result<&mut Pack> {
        if self.pack.contains(path) {
            return Ok(&mut self.pack);
        }
        match &mut self.reference {
            Some(reference) if reference.pack.contains(path) => Ok(&mut reference.pack),
            _ => Err(Error::MissingEntry(path.to_owned())),
        }
    }

    /// The textures for the current [`Show`], sorted.
    fn shown_textures(&self) -> Vec<&str> {
        match self.show {
            Show::InPack => self.pack.textures().collect(),
            Show::Missing => self.missing_textures().collect(),
            Show::Outdated => self.outdated_textures().collect(),
            Show::All => {
                let mut all: Vec<&str> = self.pack.textures().collect();
                all.extend(self.missing_textures());
                all.sort_unstable();
                all
            }
        }
    }

    fn outdated_textures(&self) -> impl Iterator<Item = &str> {
        self.pack.textures().filter(|path| self.is_outdated(path))
    }

    fn missing_textures(&self) -> impl Iterator<Item = &str> {
        let textures = self.reference.iter().flat_map(Reference::textures);
        textures.filter(|path| self.is_missing(path))
    }

    fn refresh_tree(&mut self) {
        let mut textures: Vec<(&str, bool)> =
            self.pack.textures().map(|path| (path, true)).collect();
        if self.show != Show::InPack {
            textures.extend(self.missing_textures().map(|path| (path, false)));
            textures.sort_unstable();
        }
        self.tree = Folder::build(&self.pack.name(), textures.into_iter());
        self.missing_count = self.missing_textures().count();
        self.outdated_count = self.outdated_textures().count();
    }

    pub fn folder(&self) -> &str {
        &self.folder
    }

    pub fn set_folder(&mut self, prefix: String) {
        self.folder = prefix;
        self.refresh_visible();
    }

    pub fn search(&self) -> &str {
        &self.search
    }

    pub fn set_search(&mut self, search: String) {
        self.search = search;
        self.refresh_visible();
    }

    /// The textures that match the current folder and search.
    pub fn visible(&self) -> &[String] {
        &self.visible
    }

    fn refresh_visible(&mut self) {
        let search = self.search.to_lowercase();
        let words: Vec<&str> = search.split_whitespace().collect();
        let matches = |path: &&str| {
            let Some(rest) = path.strip_prefix(self.folder.as_str()) else {
                return false;
            };
            let rest = rest.to_lowercase();
            words.iter().all(|word| rest.contains(word))
        };
        self.visible = self
            .shown_textures()
            .into_iter()
            .filter(matches)
            .map(str::to_owned)
            .collect();
        self.reveal_selection = true;
    }

    pub fn selected(&self) -> Option<&str> {
        self.preview.as_ref().map(|preview| preview.path.as_str())
    }

    pub fn select(&mut self, ctx: &Context, path: &str) {
        if self.selected() != Some(path) {
            self.load_preview(ctx, path);
        }
        self.reveal_selection = true;
    }

    /// Replaces a texture in memory, after checking that the new file is a readable image.
    /// If the pack is missing the texture, it is added.
    pub fn replace(&mut self, ctx: &Context, path: &str, png: Vec<u8>) -> Result<()> {
        let metadata = self.metadata_to_add(path)?;
        self.put(ctx, path, png, metadata)
    }

    /// The metadata that has to be added together with a texture, if the pack is missing it.
    ///
    /// The game ignores its own metadata for textures that come from a pack. Without a copy, an
    /// animated texture would stop moving and show all of its frames at once.
    pub fn metadata_to_add(&mut self, path: &str) -> Result<Option<Vec<u8>>> {
        if self.pack.contains(path) || self.pack.contains(&metadata_path(path)) {
            return Ok(None);
        }
        Texture::read_metadata(self.source_of(path)?, path)
    }

    /// Like [`Session::replace`], but with an earlier result of [`Session::metadata_to_add`].
    /// This also works if the pack isn't compared with that version of the game anymore.
    pub fn put(
        &mut self,
        ctx: &Context,
        path: &str,
        png: Vec<u8>,
        metadata_to_add: Option<Vec<u8>>,
    ) -> Result<()> {
        let metadata_path = metadata_path(path);
        let to_add = metadata_to_add.filter(|_| !self.pack.contains(&metadata_path));
        let texture = Texture::decode(&png, to_add.as_deref())?;
        self.pack.add(path, png)?;
        if texture.problem.is_none()
            && let Some(metadata) = to_add
        {
            self.pack.add(&metadata_path, metadata)?;
        }
        self.texture_changed(ctx, path);
        Ok(())
    }

    pub fn revert(&mut self, ctx: &Context, path: &str) {
        let was_added = self.pack.is_added(path);
        let old_name = self.pack.renamed_from(path).map(str::to_owned);
        if !self.pack.revert(path) {
            return;
        }
        if was_added {
            self.pack.revert(&metadata_path(path));
        }
        self.texture_changed(ctx, path);
        if was_added {
            self.refresh_visible();
        }
        if let Some(old_name) = old_name {
            self.thumbnails.invalidate(&old_name);
            self.select(ctx, &old_name);
        }
    }

    /// Gives textures new names, as found by [`Session::renames`]. Returns how many of them have
    /// a different shape than the game's textures of that name, and so may not look right.
    pub fn rename(&mut self, ctx: &Context, renames: &[(String, String)]) -> Result<usize> {
        let mut unusual = 0;
        let mut result = Ok(());
        for (from, to) in renames {
            match self.rename_files(from, to) {
                Ok(is_usual) => unusual += usize::from(!is_usual),
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
            // The texture stays in view under its new name.
            self.visible.retain(|path| path != from);
            if let Err(position) = self.visible.binary_search(to) {
                self.visible.insert(position, to.clone());
            }
            self.thumbnails.invalidate(from);
            self.thumbnails.invalidate(to);
        }
        self.refresh_tree();
        let new_name = renames
            .iter()
            .find(|(from, _)| self.selected() == Some(from));
        if let Some((_, to)) = new_name {
            self.select(ctx, to);
        }
        result.map(|()| unusual)
    }

    fn rename_files(&mut self, from: &str, to: &str) -> Result<bool> {
        self.pack.rename(from, to)?;
        let (old_metadata, new_metadata) = (metadata_path(from), metadata_path(to));
        if self.pack.contains(&new_metadata) {
            // The pack already describes the new name, and that is what the game reads.
        } else if self.pack.contains(&old_metadata) {
            self.pack.rename(&old_metadata, &new_metadata)?;
        } else if let Some(reference) = &mut self.reference
            && let Some(metadata) = Texture::read_metadata(&mut reference.pack, to)?
            && Texture::decode(&self.pack.read(to)?, Some(&metadata))
                .is_ok_and(|texture| texture.problem.is_none())
        {
            // See `replace` for why the pack needs its own copy.
            self.pack.add(&new_metadata, metadata)?;
        }
        let Ok(new) = Texture::load(&mut self.pack, to) else {
            return Ok(false);
        };
        let original = self.load_original(to);
        Ok(original.is_ok_and(|original| original.replacement_warnings(&new).is_empty()))
    }

    fn texture_changed(&mut self, ctx: &Context, path: &str) {
        self.thumbnails.invalidate(path);
        self.refresh_tree();
        if path == ICON {
            self.icon = load_icon(ctx, &mut self.pack);
        }
        if self.selected() == Some(path) {
            self.load_preview(ctx, path);
        }
    }

    fn load_preview(&mut self, ctx: &Context, path: &str) {
        let Ok(source) = self.source_of(path) else {
            self.preview = None;
            return;
        };
        let file_size = source.read(path).map_or(0, |bytes| bytes.len());
        let content = Texture::load(source, path).map(|texture| {
            let handle = upload(ctx, path, texture.image.clone());
            (texture, handle)
        });
        // Keeps the zoom and the position in an animation while a texture is being edited.
        let size = |content: &Result<(Texture, _)>| {
            let texture = content.as_ref().ok().map(|(texture, _)| texture);
            texture.map(|texture| texture.image.dimensions())
        };
        let (view, player) = self
            .preview
            .take()
            .filter(|old| old.path == path && size(&old.content) == size(&content))
            .map_or_else(Default::default, |old| (old.view, old.player));
        self.preview = Some(Preview {
            path: path.to_owned(),
            file_size,
            warnings: self.replacement_warnings(path, &content),
            content,
            view,
            player,
        });
    }

    fn replacement_warnings(
        &mut self,
        path: &str,
        new: &Result<(Texture, TextureHandle)>,
    ) -> Vec<ReplacementWarning> {
        let Ok((new, _)) = new else {
            return Vec::new();
        };
        if !self.pack.is_modified(path) {
            return Vec::new();
        }
        // A broken original can't be compared, and replacing it is a good idea anyway.
        let old = self.load_original(path);
        old.map_or(Vec::new(), |old| old.replacement_warnings(new))
    }

    /// Loads what a changed texture replaces: the saved one, or the game's if it was added.
    fn load_original(&mut self, path: &str) -> Result<Texture> {
        if self.pack.is_added(path) {
            let missing = || Error::MissingEntry(path.to_owned());
            let reference = self.reference.as_mut().ok_or_else(missing)?;
            return Texture::load(&mut reference.pack, path);
        }
        let metadata = Texture::read_metadata(&mut self.pack, path)?;
        Texture::decode(&self.pack.read_saved(path)?, metadata.as_deref())
    }
}

/// The part of a path up to and including `textures/`, if it is in such a folder.
fn texture_folder(path: &str) -> Option<&str> {
    let namespace = path.strip_prefix("assets/")?.split('/').next()?;
    let length = "assets/".len() + namespace.len() + "/textures/".len();
    path.get(..length)
        .filter(|folder| folder.ends_with("/textures/"))
}

fn metadata_path(path: &str) -> String {
    format!("{path}.mcmeta")
}

fn load_icon(ctx: &Context, pack: &mut Pack) -> Option<TextureHandle> {
    let icon = Texture::load(pack, ICON).ok()?;
    Some(upload(ctx, "pack icon", icon.thumbnail(128)))
}
