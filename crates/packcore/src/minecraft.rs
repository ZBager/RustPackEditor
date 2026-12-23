//! Finding the game versions that launchers have installed.
//!
//! The game's own textures can't be shipped with this project, so they are read from the
//! user's copy of the game.

use std::{
    cmp::Reverse,
    env, fs,
    path::{Path, PathBuf},
};

use crate::{Format, FormatRange, Pack};

/// Mod loaders install stub jars next to the real ones. They hold no assets and are tiny.
const SMALLEST_GAME_JAR: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledVersion {
    pub name: String,
    pub launcher: &'static str,
    pub jar: PathBuf,
}

impl InstalledVersion {
    /// The resource format this version uses.
    pub fn resource_format(&self) -> Option<Format> {
        let mut jar = Pack::open(&self.jar).ok()?;
        match jar.read("version.json") {
            Ok(json) => Format::from_version_json(&json),
            Err(_) => format_before_1_14(&self.name),
        }
    }
}

/// The first versions with resource packs don't say which format they use.
fn format_before_1_14(name: &str) -> Option<Format> {
    let mut numbers = name.strip_prefix("1.")?.split('.');
    let major = match numbers.next()?.parse().ok()? {
        6..=8 => 1,
        9 | 10 => 2,
        11 | 12 => 3,
        13 => 4,
        _ => return None,
    };
    Some(Format { major, minor: None })
}

/// Finds the newest version that a pack with these formats was made for.
/// `versions` must be sorted from newest to oldest.
pub fn best_match<'a>(
    versions: &'a [InstalledVersion],
    formats: &FormatRange,
) -> Option<&'a InstalledVersion> {
    versions.iter().find(|version| {
        version
            .resource_format()
            .is_some_and(|format| formats.contains(format))
    })
}

/// Lists the installed versions, newest first.
pub fn installed_versions() -> Vec<InstalledVersion> {
    let mut versions = Vec::new();
    for dir in prism_dirs() {
        let library = dir.join("libraries/com/mojang/minecraft");
        collect(
            &library,
            "Prism Launcher",
            |name| format!("minecraft-{name}-client.jar"),
            &mut versions,
        );
    }
    for dir in vanilla_dirs() {
        collect(
            &dir.join("versions"),
            "Minecraft Launcher",
            |name| format!("{name}.jar"),
            &mut versions,
        );
    }
    versions.sort_by_cached_key(|version| Reverse(version_key(&version.name)));
    versions
}

fn collect(
    dir: &Path,
    launcher: &'static str,
    jar_name: impl Fn(&str) -> String,
    versions: &mut Vec<InstalledVersion>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let jar = entry.path().join(jar_name(&name));
        if fs::metadata(&jar).is_ok_and(|jar| jar.is_file() && jar.len() >= SMALLEST_GAME_JAR) {
            versions.push(InstalledVersion {
                name,
                launcher,
                jar,
            });
        }
    }
}

fn prism_dirs() -> Vec<PathBuf> {
    if cfg!(target_os = "linux") {
        let data = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(env::home_dir()?.join(".local/share")));
        let flatpak =
            env::home_dir().map(|home| home.join(".var/app/org.prismlauncher.PrismLauncher/data"));
        [data, flatpak]
            .into_iter()
            .flatten()
            .map(|dir| dir.join("PrismLauncher"))
            .collect()
    } else {
        app_data()
            .map(|dir| dir.join("PrismLauncher"))
            .into_iter()
            .collect()
    }
}

fn vanilla_dirs() -> Vec<PathBuf> {
    let dir = if cfg!(target_os = "macos") {
        app_data().map(|dir| dir.join("minecraft"))
    } else if cfg!(windows) {
        app_data().map(|dir| dir.join(".minecraft"))
    } else {
        env::home_dir().map(|home| home.join(".minecraft"))
    };
    dir.into_iter().collect()
}

fn app_data() -> Option<PathBuf> {
    if cfg!(windows) {
        env::var_os("APPDATA").map(PathBuf::from)
    } else {
        Some(env::home_dir()?.join("Library/Application Support"))
    }
}

/// Orders names by the numbers in them, so that 1.21.10 comes after 1.21.9.
fn version_key(name: &str) -> (Vec<u64>, String) {
    let numbers = name
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|part| part.parse().ok())
        .collect();
    (numbers, name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_sort_by_number() {
        let mut names = ["1.21.10", "26.4.1", "1.8.9", "1.21.9", "26.4"];
        names.sort_by_key(|name| Reverse(version_key(name)));
        assert_eq!(names, ["26.4.1", "26.4", "1.21.10", "1.21.9", "1.8.9"]);
    }

    #[test]
    fn collect_skips_stub_jars() {
        let dir = tempfile::tempdir().unwrap();
        for (name, size) in [("1.21.4", SMALLEST_GAME_JAR), ("fabric-1.21.4", 10)] {
            fs::create_dir(dir.path().join(name)).unwrap();
            let jar = fs::File::create(dir.path().join(name).join(format!("{name}.jar"))).unwrap();
            jar.set_len(size).unwrap();
        }
        let mut versions = Vec::new();
        collect(
            dir.path(),
            "Test",
            |name| format!("{name}.jar"),
            &mut versions,
        );
        let names: Vec<_> = versions
            .iter()
            .map(|version| version.name.as_str())
            .collect();
        assert_eq!(names, ["1.21.4"]);
    }
}
