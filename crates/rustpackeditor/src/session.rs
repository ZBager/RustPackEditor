//! Everything that belongs to the currently opened pack.

use std::path::Path;

use egui::{Context, TextureHandle};
use packcore::{
    Error, Pack, PackInfo, ReplacementWarning, Result, Texture, minecraft::InstalledVersion,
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
    Missing,
    All,
}

struct Reference {
    version: InstalledVersion,
    pack: Pack,
    thumbnails: Thumbnails,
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
            folder: String::new(),
            search: String::new(),
            visible: Vec::new(),
            pack,
        };
        session.refresh_tree();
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
        self.reference = Some(Reference {
            pack: Pack::open(&version.jar)?,
            version,
            thumbnails: Thumbnails::default(),
        });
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
            .any(|path| path.starts_with(&self.folder))
        {
            self.folder.clear();
        }
        self.refresh_visible();
    }

    /// Whether the game has a texture that the pack doesn't replace.
    pub fn is_missing(&self, path: &str) -> bool {
        !self.pack.contains(path)
    }

    /// How many textures the pack is missing.
    pub fn missing_count(&self) -> usize {
        self.tree.total - self.tree.present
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

    /// How many textures have unsaved changes.
    pub fn unsaved_count(&self) -> usize {
        self.pack
            .unsaved()
            .filter(|path| path.ends_with(".png"))
            .count()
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
    fn shown_textures(&self) -> impl Iterator<Item = &str> {
        let in_pack = (self.show != Show::Missing).then(|| self.pack.textures());
        let missing = (self.show != Show::InPack).then(|| self.missing_textures());
        let mut paths: Vec<&str> = in_pack.into_iter().flatten().collect();
        paths.extend(missing.into_iter().flatten());
        paths.sort_unstable();
        paths.into_iter()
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
        let is_new = self.is_missing(path);
        let metadata = Texture::read_metadata(self.source_of(path)?, path)?;
        let texture = Texture::decode(&png, metadata.as_deref())?;
        self.pack.add(path, png)?;
        // The game ignores its own metadata for textures that come from a pack. Without a copy,
        // an animated texture would stop moving and show all of its frames at once.
        if is_new
            && texture.problem.is_none()
            && let Some(metadata) = metadata
        {
            self.pack.add(&metadata_path(path), metadata)?;
        }
        self.texture_changed(ctx, path);
        Ok(())
    }

    pub fn revert(&mut self, ctx: &Context, path: &str) {
        let was_added = self.pack.is_added(path);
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
        self.preview = Some(Preview {
            path: path.to_owned(),
            file_size,
            warnings: self.replacement_warnings(path, &content),
            content,
            view: View::default(),
            player: Player::default(),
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

fn metadata_path(path: &str) -> String {
    format!("{path}.mcmeta")
}

fn load_icon(ctx: &Context, pack: &mut Pack) -> Option<TextureHandle> {
    let icon = Texture::load(pack, ICON).ok()?;
    Some(upload(ctx, "pack icon", icon.thumbnail(128)))
}
