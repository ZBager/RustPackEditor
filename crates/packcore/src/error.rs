use std::{io, path::PathBuf};

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },

    #[error("could not read the archive {}: {source}", path.display())]
    Archive {
        path: PathBuf,
        source: zip::result::ZipError,
    },

    #[error("{} is not a resource pack: it has no pack.mcmeta file and no assets folder", .0.display())]
    NotAPack(PathBuf),

    #[error("{} has its pack inside the folder \"{folder}\", where Minecraft can't load it", path.display())]
    NestedPack { path: PathBuf, folder: String },

    #[error("{0} is not in this pack")]
    MissingEntry(String),

    #[error("the pack already has {0}")]
    AlreadyExists(String),

    #[error("{} already exists", .0.display())]
    TargetExists(PathBuf),

    #[error("{0} is not a valid path for a file in a pack")]
    InvalidPath(String),

    #[error("{0} is too large to open")]
    TooLarge(String),

    #[error("this pack is read-only")]
    ReadOnly,

    #[error("{} was changed by another program since it was opened; reload it first", .0.display())]
    ChangedOnDisk(PathBuf),

    #[error(
        "could not replace {}. If another program has it open, such as Minecraft, close it there \
         and try again. ({source})",
        path.display()
    )]
    InUse { path: PathBuf, source: io::Error },

    #[error("not a valid PNG image: {0}")]
    Image(#[from] image::ImageError),

    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
}

impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Self {
        let path = path.into();
        move |source| Self::Io { path, source }
    }

    pub(crate) fn archive(path: impl Into<PathBuf>) -> impl FnOnce(zip::result::ZipError) -> Self {
        let path = path.into();
        move |source| Self::Archive { path, source }
    }
}
