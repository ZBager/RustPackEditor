use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use tempfile::NamedTempFile;
use walkdir::WalkDir;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::{Error, PackInfo, Result};

/// No sensible pack file comes close to this. It guards against decompression bombs.
const LARGEST_ENTRY: u64 = 256 * 1024 * 1024;

/// An opened resource pack.
///
/// Changes are kept in memory until [`Pack::save`] is called. Paths inside a pack always use
/// `/` and are relative to the pack's root, for example `assets/minecraft/textures/block/dirt.png`.
#[derive(Debug)]
pub struct Pack {
    root: PathBuf,
    source: Source,
    entries: BTreeSet<String>,
    pending: BTreeMap<String, Vec<u8>>,
    /// Pending files that don't exist on disk yet. They are part of `entries` too.
    added: BTreeSet<String>,
    /// Files that were renamed and not saved yet, by their new path. All of them are `added`.
    moved: BTreeMap<String, Moved>,
    /// Files that exist on disk until the next save deletes them. They aren't in `entries`.
    /// In folders, the stamp shows whether another program has changed them since.
    removed: BTreeMap<String, Option<Stamp>>,
    read_only: bool,
}

/// What a renamed file was before, to be able to undo it.
#[derive(Debug)]
struct Moved {
    from: String,
    pending: Option<Vec<u8>>,
    was_added: bool,
}

#[derive(Debug)]
enum Source {
    Folder,
    Archive(Archive),
}

#[derive(Debug)]
struct Archive {
    /// `None` only while the file is being replaced, because Windows can't replace an open file.
    zip: Option<ZipArchive<BufReader<File>>>,
    index: HashMap<String, usize>,
    stamp: Stamp,
}

/// Identifies a state of a file on disk, to notice changes made by other programs.
#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

impl Pack {
    /// Opens a pack folder, a zipped pack, or the assets of a game or mod jar.
    ///
    /// Jars are always read-only: changing one would break the installed game or mod.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        // Resolving links makes saving replace the real file and not the link to it.
        let root = fs::canonicalize(&path).map_err(Error::io(&path))?;
        let is_jar = root
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"));

        let (source, entries) = if root.is_dir() {
            (Source::Folder, list_folder(&root)?)
        } else {
            let archive = Archive::open(&root)?;
            let entries = archive.index.keys().cloned().collect();
            (Source::Archive(archive), entries)
        };
        check_layout(&root, &entries)?;

        Ok(Self {
            root,
            source,
            entries,
            pending: BTreeMap::new(),
            added: BTreeSet::new(),
            moved: BTreeMap::new(),
            removed: BTreeMap::new(),
            read_only: is_jar,
        })
    }

    /// The folder or archive this pack was opened from.
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn name(&self) -> String {
        let name = match self.source {
            Source::Folder => self.root.file_name(),
            Source::Archive(_) => self.root.file_stem(),
        };
        name.unwrap_or(self.root.as_os_str())
            .to_string_lossy()
            .into_owned()
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// The paths of all files in the pack, sorted.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &str> {
        self.entries.iter().map(String::as_str)
    }

    /// The paths of all images in the pack, sorted.
    pub fn textures(&self) -> impl Iterator<Item = &str> {
        self.entries().filter(|path| path.ends_with(".png"))
    }

    pub fn contains(&self, path: &str) -> bool {
        self.entries.contains(path)
    }

    /// Reads `pack.mcmeta`. Game and mod jars may not have one.
    pub fn info(&mut self) -> Result<Option<PackInfo>> {
        if !self.contains("pack.mcmeta") {
            return Ok(None);
        }
        PackInfo::parse(&self.read("pack.mcmeta")?).map(Some)
    }

    /// Reads a file, including changes that are not saved yet.
    pub fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        match self.pending.get(path) {
            Some(bytes) => Ok(bytes.clone()),
            None => self.read_saved(path),
        }
    }

    /// Reads a file as it is on disk, ignoring unsaved changes.
    pub fn read_saved(&mut self, path: &str) -> Result<Vec<u8>> {
        if !self.contains(path) || self.is_added(path) {
            return Err(Error::MissingEntry(path.to_owned()));
        }
        match &mut self.source {
            Source::Folder => {
                let file = self.root.join(path);
                let reader = File::open(&file).map_err(Error::io(&file))?;
                read_limited(reader, path)?.map_err(Error::io(file))
            }
            Source::Archive(archive) => archive.read(path, &self.root),
        }
    }

    /// Replaces the contents of an existing file. Nothing is written until [`Pack::save`].
    pub fn replace(&mut self, path: &str, bytes: Vec<u8>) -> Result<()> {
        if self.read_only {
            return Err(Error::ReadOnly);
        }
        if !self.contains(path) {
            return Err(Error::MissingEntry(path.to_owned()));
        }
        self.pending.insert(path.to_owned(), bytes);
        Ok(())
    }

    /// Adds a file, or replaces it if it exists. Nothing is written until [`Pack::save`].
    pub fn add(&mut self, path: &str, bytes: Vec<u8>) -> Result<()> {
        if self.read_only {
            return Err(Error::ReadOnly);
        }
        if !is_safe_path(path) {
            return Err(Error::InvalidPath(path.to_owned()));
        }
        // A file under the old name of a renamed one replaces that one on disk.
        let is_on_disk = self.removed.remove(path).is_some();
        if self.entries.insert(path.to_owned()) && !is_on_disk {
            self.added.insert(path.to_owned());
        }
        self.pending.insert(path.to_owned(), bytes);
        Ok(())
    }

    /// Renames a file. Nothing is written until [`Pack::save`].
    pub fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        if self.read_only {
            return Err(Error::ReadOnly);
        }
        if !is_safe_path(to) {
            return Err(Error::InvalidPath(to.to_owned()));
        }
        if self.moved.get(from).is_some_and(|moved| moved.from == to) && !self.contains(to) {
            self.revert(from);
            return Ok(());
        }
        if self.contains(to) || self.removed.contains_key(to) {
            return Err(Error::AlreadyExists(to.to_owned()));
        }
        let bytes = self.read(from)?;
        let stamp = match self.source {
            Source::Folder if !self.is_added(from) => {
                let file = self.root.join(from);
                Some(Stamp::of(&fs::metadata(&file).map_err(Error::io(file))?))
            }
            _ => None,
        };

        self.entries.remove(from);
        let pending = self.pending.remove(from);
        let was_added = self.added.remove(from);
        // Undoing always goes back to the name on disk, even after several renames.
        let moved = self.moved.remove(from).unwrap_or_else(|| {
            if !was_added {
                self.removed.insert(from.to_owned(), stamp);
            }
            Moved {
                from: from.to_owned(),
                pending,
                was_added,
            }
        });
        self.add(to, bytes)?;
        self.moved.insert(to.to_owned(), moved);
        Ok(())
    }

    /// The name on disk of a file that was renamed and not saved yet.
    pub fn renamed_from(&self, path: &str) -> Option<&str> {
        self.moved.get(path).map(|moved| moved.from.as_str())
    }

    /// Drops the unsaved change to a file. Returns whether there was one.
    /// A file that was added disappears again, and a renamed one gets its old name back.
    pub fn revert(&mut self, path: &str) -> bool {
        if let Some(moved) = self.moved.remove(path)
            && !self.contains(&moved.from)
        {
            self.removed.remove(&moved.from);
            if moved.was_added {
                self.added.insert(moved.from.clone());
            }
            if let Some(bytes) = moved.pending {
                self.pending.insert(moved.from.clone(), bytes);
            }
            self.entries.insert(moved.from);
        }
        if self.added.remove(path) {
            self.entries.remove(path);
        }
        self.pending.remove(path).is_some()
    }

    /// Whether a file was added and not saved yet.
    pub fn is_added(&self, path: &str) -> bool {
        self.added.contains(path)
    }

    pub fn is_modified(&self, path: &str) -> bool {
        self.pending.contains_key(path)
    }

    pub fn has_unsaved_changes(&self) -> bool {
        !self.pending.is_empty() || !self.removed.is_empty()
    }

    /// The paths of all files with unsaved changes, sorted.
    pub fn unsaved(&self) -> impl ExactSizeIterator<Item = &str> {
        self.pending.keys().map(String::as_str)
    }

    /// Writes all changes to disk.
    ///
    /// Every file is written next to its destination first and then moved into place, so a
    /// crash or a full disk can't leave a damaged pack behind. If saving fails, the changes
    /// that were not written stay pending.
    pub fn save(&mut self) -> Result<()> {
        if !self.has_unsaved_changes() {
            return Ok(());
        }
        if self.read_only {
            return Err(Error::ReadOnly);
        }
        match &mut self.source {
            Source::Folder => {
                while let Some(change) = self.pending.first_entry() {
                    let file = self.root.join(change.key());
                    let is_new = self.added.contains(change.key());
                    if is_new && let Some(folder) = file.parent() {
                        fs::create_dir_all(folder).map_err(Error::io(folder))?;
                    }
                    let staged = stage(&file, |out| {
                        out.write_all(change.get()).map_err(Error::io(&file))
                    })?;
                    if is_new {
                        commit_new(staged, &file)?;
                    } else {
                        commit(staged, &file)?;
                    }
                    self.added.remove(change.key());
                    self.moved.remove(change.key());
                    change.remove();
                }
                // Old names go last, so that a failure can leave a file twice but never lose it.
                while let Some(old) = self.removed.first_entry() {
                    let file = self.root.join(old.key());
                    delete_unchanged(&file, old.get().as_ref())?;
                    delete_empty_folders(&file, &self.root);
                    old.remove();
                }
            }
            Source::Archive(archive) => {
                let changes = Changes {
                    pending: &self.pending,
                    added: &self.added,
                    removed: &self.removed,
                };
                archive.save(&self.root, &changes)?;
                self.pending.clear();
                self.added.clear();
                self.moved.clear();
                self.removed.clear();
            }
        }
        Ok(())
    }
}

impl Archive {
    fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).map_err(Error::io(path))?;
        let stamp = Stamp::of(&file.metadata().map_err(Error::io(path))?);
        let zip = ZipArchive::new(BufReader::new(file)).map_err(Error::archive(path))?;
        let index = (0..zip.len())
            .filter_map(|i| Some((zip.name_for_index(i)?.ok()?.into_owned(), i)))
            .filter(|(name, _)| !name.ends_with('/'))
            .collect();
        Ok(Self {
            zip: Some(zip),
            index,
            stamp,
        })
    }

    fn zip(&mut self, path: &Path) -> Result<&mut ZipArchive<BufReader<File>>> {
        // Reached with `None` only if reopening failed after an earlier save.
        if self.zip.is_none() {
            *self = Self::open(path)?;
        }
        Ok(self.zip.as_mut().expect("the archive was just opened"))
    }

    fn read(&mut self, name: &str, path: &Path) -> Result<Vec<u8>> {
        let missing = || Error::MissingEntry(name.to_owned());
        let index = *self.index.get(name).ok_or_else(missing)?;
        let entry = self
            .zip(path)?
            .by_index(index)
            .map_err(Error::archive(path))?;
        read_limited(entry, name)?.map_err(Error::io(path))
    }

    fn save(&mut self, path: &Path, changes: &Changes) -> Result<()> {
        let on_disk = fs::metadata(path).map_err(Error::io(path))?;
        if Stamp::of(&on_disk) != self.stamp {
            return Err(Error::ChangedOnDisk(path.to_owned()));
        }

        let zip = self.zip(path)?;
        let staged = stage(path, |out| write_archive(zip, changes, out, path))?;
        self.zip = None;
        let committed = commit(staged, path);
        // Reopen even after a failure, so that the pack stays readable.
        *self = Self::open(path)?;
        committed
    }
}

impl Stamp {
    fn of(metadata: &fs::Metadata) -> Self {
        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        }
    }
}

/// The unsaved changes of a pack, as in the fields of [`Pack`].
struct Changes<'a> {
    pending: &'a BTreeMap<String, Vec<u8>>,
    added: &'a BTreeSet<String>,
    removed: &'a BTreeMap<String, Option<Stamp>>,
}

/// Copies an archive with the changes applied. Unchanged entries are copied without
/// recompressing them, which is fast and keeps them identical.
fn write_archive(
    zip: &mut ZipArchive<BufReader<File>>,
    changes: &Changes,
    out: &mut File,
    path: &Path,
) -> Result<()> {
    let mut writer = ZipWriter::new(BufWriter::new(out));
    writer
        .set_raw_comment(zip.comment().into())
        .map_err(Error::archive(path))?;
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(Error::archive(path))?;
        let name = entry.name().ok().map(|name| name.into_owned());
        let is_removed = |name: &String| changes.removed.contains_key(name);
        if name.as_ref().is_some_and(is_removed) {
            continue;
        }
        match name.and_then(|name| changes.pending.get_key_value(&name)) {
            Some((name, bytes)) => {
                let options = entry.options();
                writer
                    .start_file(name.as_str(), options)
                    .map_err(Error::archive(path))?;
                writer.write_all(bytes).map_err(Error::io(path))?;
            }
            None => writer.raw_copy_file(entry).map_err(Error::archive(path))?,
        }
    }
    for name in changes.added {
        writer
            .start_file(name.as_str(), SimpleFileOptions::default())
            .map_err(Error::archive(path))?;
        writer
            .write_all(&changes.pending[name])
            .map_err(Error::io(path))?;
    }
    let mut out = writer.finish().map_err(Error::archive(path))?;
    out.flush().map_err(Error::io(path))
}

/// Writes a new pack to a folder, or to an archive if the path ends with `.zip`. It appears
/// there only once it is complete, and never replaces anything.
pub(crate) fn write_new<'a>(
    path: &Path,
    files: impl Iterator<Item = Result<(&'a str, Vec<u8>)>>,
) -> Result<()> {
    let exists = || Error::TargetExists(path.to_owned());
    if fs::symlink_metadata(path).is_ok() {
        return Err(exists());
    }
    let is_zip = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"));
    if is_zip {
        let staged = stage(path, |out| {
            let mut writer = ZipWriter::new(BufWriter::new(out));
            for file in files {
                let (name, bytes) = file?;
                writer
                    .start_file(name, SimpleFileOptions::default())
                    .map_err(Error::archive(path))?;
                writer.write_all(&bytes).map_err(Error::io(path))?;
            }
            let mut out = writer.finish().map_err(Error::archive(path))?;
            out.flush().map_err(Error::io(path))
        })?;
        return commit_new(staged, path);
    }

    let parent = path.parent().unwrap_or(Path::new("."));
    // Only Unix has permissions to set.
    #[cfg_attr(not(unix), expect(unused_mut))]
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o777));
    let staged = builder.tempdir_in(parent).map_err(Error::io(parent))?;
    for file in files {
        let (name, bytes) = file?;
        if !is_safe_path(name) {
            return Err(Error::InvalidPath(name.to_owned()));
        }
        let file = staged.path().join(name);
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder).map_err(Error::io(folder))?;
        }
        fs::write(&file, bytes).map_err(Error::io(&file))?;
    }
    if fs::symlink_metadata(path).is_ok() {
        return Err(exists());
    }
    fs::rename(staged.path(), path).map_err(Error::io(path))?;
    // The folder has moved, so there is nothing left to clean up.
    let _ = staged.keep();
    Ok(())
}

/// Writes the new version of `target` to a temporary file next to it.
fn stage(target: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<NamedTempFile> {
    let dir = target.parent().unwrap_or(Path::new("."));
    // Only Unix has permissions to set.
    #[cfg_attr(not(unix), expect(unused_mut))]
    let mut builder = tempfile::Builder::new();
    // Temporary files are private to the user by default. This gives new files the same
    // permissions as those of any other program, and existing files keep theirs.
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    let mut staged = builder.tempfile_in(dir).map_err(Error::io(dir))?;
    write(staged.as_file_mut())?;
    match fs::metadata(target) {
        Ok(existing) => staged
            .as_file()
            .set_permissions(existing.permissions())
            .map_err(Error::io(target))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(Error::io(target)(error)),
    }
    staged.as_file().sync_all().map_err(Error::io(target))?;
    Ok(staged)
}

/// Moves a new file into place, unless another program has created it in the meantime.
fn commit_new(staged: NamedTempFile, target: &Path) -> Result<()> {
    match staged.persist_noclobber(target) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            Err(Error::ChangedOnDisk(target.to_owned()))
        }
        Err(error) => Err(Error::io(target)(error.error)),
    }
}

fn commit(staged: NamedTempFile, target: &Path) -> Result<()> {
    match staged.persist(target) {
        Ok(_) => Ok(()),
        // Windows doesn't replace files that are open, and only says that access is denied.
        Err(error) if cfg!(windows) && error.error.kind() == io::ErrorKind::PermissionDenied => {
            Err(Error::InUse {
                path: target.to_owned(),
                source: error.error,
            })
        }
        Err(error) => Err(Error::io(target)(error.error)),
    }
}

/// Deletes a file, unless another program has changed it since the stamp was taken.
fn delete_unchanged(file: &Path, stamp: Option<&Stamp>) -> Result<()> {
    match fs::metadata(file) {
        Ok(now) if stamp.is_none_or(|stamp| Stamp::of(&now) == *stamp) => {
            fs::remove_file(file).map_err(Error::io(file))
        }
        Ok(_) => Err(Error::ChangedOnDisk(file.to_owned())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(Error::io(file)(error)),
    }
}

/// Deletes the folders that a deleted file leaves empty.
fn delete_empty_folders(file: &Path, root: &Path) {
    let folders = file
        .ancestors()
        .skip(1)
        .take_while(|folder| *folder != root);
    for folder in folders {
        // This fails for folders that still contain something, which is the point.
        if fs::remove_dir(folder).is_err() {
            break;
        }
    }
}

fn read_limited(reader: impl Read, name: &str) -> Result<io::Result<Vec<u8>>> {
    let mut bytes = Vec::new();
    match reader.take(LARGEST_ENTRY + 1).read_to_end(&mut bytes) {
        Ok(_) if bytes.len() as u64 > LARGEST_ENTRY => Err(Error::TooLarge(name.to_owned())),
        Ok(_) => Ok(Ok(bytes)),
        Err(error) => Ok(Err(error)),
    }
}

fn list_folder(root: &Path) -> Result<BTreeSet<String>> {
    // Checked before walking, so that picking a home folder by mistake fails at once.
    if !root.join("pack.mcmeta").is_file() && !root.join("assets").is_dir() {
        return Err(Error::NotAPack(root.to_owned()));
    }
    let is_hidden = |name: &std::ffi::OsStr| name.as_encoded_bytes().starts_with(b".");
    let walk = WalkDir::new(root)
        .min_depth(1)
        .into_iter()
        // Skips `.git` and the like.
        .filter_entry(|entry| !is_hidden(entry.file_name()));

    let mut entries = BTreeSet::new();
    for entry in walk {
        let entry = entry.map_err(|error| {
            let path = error.path().unwrap_or(root).to_owned();
            let source = error
                .into_io_error()
                .unwrap_or_else(|| io::Error::other("folder loop"));
            Error::Io { path, source }
        })?;
        if entry.file_type().is_file()
            && let Ok(relative) = entry.path().strip_prefix(root)
            && let Some(parts) = relative
                .iter()
                .map(|part| part.to_str())
                .collect::<Option<Vec<_>>>()
        {
            entries.insert(parts.join("/"));
        }
    }
    Ok(entries)
}

/// Whether a path from a pack can be used as part of a real one. Others could lead outside the
/// folder or don't work on every system, and archives from the internet may be malicious.
pub fn is_safe_path(path: &str) -> bool {
    !path.contains(['\\', ':', '\0'])
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

fn check_layout(root: &Path, entries: &BTreeSet<String>) -> Result<()> {
    if entries.contains("pack.mcmeta") || entries.iter().any(|path| path.starts_with("assets/")) {
        return Ok(());
    }
    // A common mistake is zipping the pack's folder instead of its contents.
    let nested = entries
        .iter()
        .find_map(|path| path.strip_suffix("/pack.mcmeta"));
    Err(match nested {
        Some(folder) => Error::NestedPack {
            path: root.to_owned(),
            folder: folder.to_owned(),
        },
        None => Error::NotAPack(root.to_owned()),
    })
}
