//! Textures that were opened in other programs.
//!
//! Editors get a copy of the texture, because it may be inside an archive or belong to the game.
//! Whenever that copy changes, its contents go back into the pack as an unsaved change.

use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use packcore::{Error, Result, Texture, encode_png, is_safe_path};

use crate::{editors::Editor, session::Session};

/// How often to look for changes.
pub const INTERVAL: Duration = Duration::from_millis(500);

pub struct Edits {
    /// Where the copies are. Editors that run in a sandbox can't see the system's folder for
    /// temporary files, and files that the user saves next to a copy have to survive a restart.
    folder: PathBuf,
    /// The copies of all packs, so that a pack can be closed and opened again while editing.
    edits: Vec<Edit>,
    last_check: Instant,
}

pub struct Edit {
    /// The pack that the texture belongs to, and its path in there.
    root: PathBuf,
    pub path: String,
    pub editor: Editor,
    /// The copy that the editor has opened.
    file: PathBuf,
    /// The state of the copy that the pack already knows.
    known: Option<Stamp>,
    /// A state of the copy that can't be used, and how often that was tried.
    refused: Option<(Stamp, u32)>,
    /// If the pack didn't have the texture: the metadata that the game has for it.
    pub metadata: Option<Vec<u8>>,
}

/// Something that happened to a copy.
pub struct Change {
    pub path: String,
    pub editor: String,
    pub result: Result<()>,
}

/// Identifies a state of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

impl Stamp {
    fn of(file: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(file)?;
        Ok(Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

impl Edit {
    /// Whether the copy holds nothing that would be lost with it.
    fn is_known(&self) -> bool {
        Stamp::of(&self.file).is_ok_and(|stamp| self.known == Some(stamp))
    }

    fn write(&mut self, png: &[u8]) -> io::Result<()> {
        fs::write(&self.file, png)?;
        self.known = Some(Stamp::of(&self.file)?);
        Ok(())
    }
}

impl Edits {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            edits: Vec::new(),
            last_check: Instant::now(),
        }
    }

    /// The edit of a texture in the pack with this root, if it was opened in an editor.
    pub fn get(&self, root: &Path, path: &str) -> Option<&Edit> {
        self.edits
            .iter()
            .find(|edit| edit.root == root && edit.path == path)
    }

    /// Makes a copy of a texture for an editor, or updates the one it already has.
    pub fn prepare(
        &mut self,
        session: &mut Session,
        path: &str,
        editor: &Editor,
    ) -> Result<PathBuf> {
        // The game accepts greyscale images and small palettes, but editors would limit the user
        // to those colours. They may also change colours to fit an embedded profile, which the
        // game ignores. A plain image avoids both.
        let image = Texture::decode(&session.read(path)?, None)?.image;
        let metadata = session.metadata_to_add(path)?;
        let root = session.pack.root().to_owned();

        let position = self
            .edits
            .iter()
            .position(|edit| edit.root == root && edit.path == path);
        if let Some(position) = position {
            let edit = &mut self.edits[position];
            if edit.is_known() {
                let copy = fs::read(&edit.file).map_err(at(&edit.file))?;
                // Writing it needlessly would make an editor ask whether to load it again.
                if Texture::decode(&copy, None).map_or(true, |copy| copy.image != image) {
                    let file = edit.file.clone();
                    edit.write(&encode_png(&image)?).map_err(at(&file))?;
                }
                edit.editor = editor.clone();
                edit.metadata = metadata;
                return Ok(edit.file.clone());
            }
            // The copy is gone or holds something unusable. That stays there, just in case.
            self.edits.remove(position);
        }

        if !is_safe_path(path) {
            return Err(Error::InvalidPath(path.to_owned()));
        }
        let wanted = self.folder.join(session.pack.name()).join(path);
        let file = create(&wanted).map_err(at(&wanted))?;
        let mut edit = Edit {
            root,
            path: path.to_owned(),
            editor: editor.clone(),
            file: file.clone(),
            known: None,
            refused: None,
            metadata,
        };
        edit.write(&encode_png(&image)?).map_err(at(&file))?;
        self.edits.push(edit);
        Ok(file)
    }

    /// Whether it is time for [`Edits::check`], or else how long to wait. There is nothing to
    /// wait for if no texture of the pack is being edited.
    pub fn next_check(&self, root: &Path) -> Option<Duration> {
        self.edits
            .iter()
            .any(|edit| edit.root == root)
            .then(|| INTERVAL.saturating_sub(self.last_check.elapsed()))
    }

    /// Passes the new contents of all copies that have changed to `take`.
    pub fn check(
        &mut self,
        root: &Path,
        mut take: impl FnMut(&Edit, Vec<u8>) -> Result<()>,
    ) -> Vec<Change> {
        self.last_check = Instant::now();
        let mut changes = Vec::new();
        for edit in self.edits.iter_mut().filter(|edit| edit.root == root) {
            // Some editors replace the file, so it can be missing for a moment.
            let Ok(stamp) = Stamp::of(&edit.file) else {
                continue;
            };
            let tries = match edit.refused {
                Some((refused, tries)) if refused == stamp => tries,
                _ => 0,
            };
            if edit.known == Some(stamp) || tries >= 2 {
                continue;
            }
            let result = fs::read(&edit.file)
                .map_err(at(&edit.file))
                .and_then(|png| take(edit, png));
            if result.is_ok() {
                edit.known = Some(stamp);
                edit.refused = None;
            } else {
                edit.refused = Some((stamp, tries + 1));
                // The editor may not have finished writing, so this only counts the second time.
                if tries == 0 {
                    continue;
                }
            }
            changes.push(Change {
                path: edit.path.clone(),
                editor: edit.editor.name.clone(),
                result,
            });
        }
        changes
    }

    /// Follows a texture that has got another name in its pack.
    pub fn rename(&mut self, root: &Path, from: &str, to: &str) {
        for edit in &mut self.edits {
            if edit.root == root && edit.path == from {
                to.clone_into(&mut edit.path);
            }
        }
    }

    /// Stops watching a copy, for example because the editor didn't start.
    pub fn forget(&mut self, root: &Path, path: &str) {
        let is_meant = |edit: &mut Edit| edit.root == root && edit.path == path;
        for edit in self.edits.extract_if(.., is_meant) {
            clean_up(&edit, &self.folder);
        }
    }
}

/// Later changes would never reach the pack, so the copies don't stay behind.
impl Drop for Edits {
    fn drop(&mut self) {
        for edit in &self.edits {
            clean_up(edit, &self.folder);
        }
    }
}

/// Deletes a copy, the backup that some editors make of it, and the folders that are empty
/// without them. Anything else in there belongs to the user, for example a version with layers.
fn clean_up(edit: &Edit, folder: &Path) {
    if !edit.is_known() || fs::remove_file(&edit.file).is_err() {
        return;
    }
    let mut backup = edit.file.clone().into_os_string();
    backup.push("~");
    // Most editors don't make one.
    let _ = fs::remove_file(backup);
    let folders = edit.file.ancestors().skip(1);
    for folder in folders.take_while(|parent| parent.starts_with(folder)) {
        if fs::remove_dir(folder).is_err() {
            break;
        }
    }
}

/// Creates an empty file, with a number in its name if there already is one.
fn create(wanted: &Path) -> io::Result<PathBuf> {
    if let Some(folder) = wanted.parent() {
        fs::create_dir_all(folder)?;
    }
    let stem = wanted.file_stem().unwrap_or_default().to_string_lossy();
    let mut file = wanted.to_owned();
    for number in 2.. {
        match OpenOptions::new().write(true).create_new(true).open(&file) {
            Ok(_) => break,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                file.set_file_name(format!("{stem} {number}.png"));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(file)
}

fn at(path: &Path) -> impl FnOnce(io::Error) -> Error {
    let path = path.to_owned();
    move |source| Error::Io { path, source }
}
