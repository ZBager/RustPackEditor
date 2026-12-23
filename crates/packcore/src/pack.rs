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
    read_only: bool,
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
        if self.entries.insert(path.to_owned()) {
            self.added.insert(path.to_owned());
        }
        self.pending.insert(path.to_owned(), bytes);
        Ok(())
    }

    /// Drops the unsaved change to a file. Returns whether there was one.
    /// A file that was added disappears again.
    pub fn revert(&mut self, path: &str) -> bool {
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
        if self.pending.is_empty() {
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
                    change.remove();
                }
            }
            Source::Archive(archive) => {
                archive.save(&self.root, &self.pending, &self.added)?;
                self.pending.clear();
                self.added.clear();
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

    fn save(
        &mut self,
        path: &Path,
        changes: &BTreeMap<String, Vec<u8>>,
        added: &BTreeSet<String>,
    ) -> Result<()> {
        let on_disk = fs::metadata(path).map_err(Error::io(path))?;
        if Stamp::of(&on_disk) != self.stamp {
            return Err(Error::ChangedOnDisk(path.to_owned()));
        }

        let zip = self.zip(path)?;
        let staged = stage(path, |out| write_archive(zip, changes, added, out, path))?;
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

/// Copies an archive with some entries replaced and new ones at the end. The others are copied without recompressing
/// them, which is fast and keeps them identical.
fn write_archive(
    zip: &mut ZipArchive<BufReader<File>>,
    changes: &BTreeMap<String, Vec<u8>>,
    added: &BTreeSet<String>,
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
        match name.and_then(|name| changes.get_key_value(&name)) {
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
    for name in added {
        writer
            .start_file(name.as_str(), SimpleFileOptions::default())
            .map_err(Error::archive(path))?;
        writer.write_all(&changes[name]).map_err(Error::io(path))?;
    }
    let mut out = writer.finish().map_err(Error::archive(path))?;
    out.flush().map_err(Error::io(path))
}

/// Writes the new version of `target` to a temporary file next to it.
fn stage(target: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<NamedTempFile> {
    let dir = target.parent().unwrap_or(Path::new("."));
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
        Err(error) => Err(Error::io(target)(error.error)),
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

/// Rejects paths that could lead outside the pack or don't work on every system. Paths of new
/// files can come from other archives, which may be malicious.
fn is_safe_path(path: &str) -> bool {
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
