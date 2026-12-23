//! Programs that can edit images: finding the installed ones and starting them.

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// A program that fails this soon after its start probably never showed a window.
const EARLY: Duration = Duration::from_secs(10);

const PREFERRED_KEY: &str = "editor";
const OWN_KEY: &str = "editor_programs";

/// Well-known editors, in the order in which they are suggested. The paths are where installers
/// put them, with `*` for parts that differ between versions.
const KNOWN: &[Known] = &[
    Known {
        name: "Aseprite",
        windows: &[
            "Aseprite/Aseprite.exe",
            "Steam/steamapps/common/Aseprite/Aseprite.exe",
        ],
        macos: &[
            "Aseprite.app",
            "Steam/steamapps/common/Aseprite/Aseprite.app",
        ],
        linux: &["Steam/steamapps/common/Aseprite/aseprite"],
    },
    Known {
        name: "LibreSprite",
        windows: &["LibreSprite*/libresprite.exe"],
        macos: &["LibreSprite.app"],
        linux: &[],
    },
    Known {
        name: "Pixelorama",
        windows: &["Pixelorama*/Pixelorama.exe"],
        macos: &["Pixelorama.app"],
        linux: &[],
    },
    Known {
        name: "Krita",
        windows: &["Krita*/bin/krita.exe"],
        macos: &["Krita.app"],
        linux: &[],
    },
    Known {
        name: "GIMP",
        // The number leaves out the command line version and other tools.
        windows: &["GIMP*/bin/gimp-3*.exe", "GIMP*/bin/gimp-2*.exe"],
        macos: &["GIMP*.app"],
        linux: &[],
    },
    Known {
        name: "Photoshop",
        windows: &["Adobe/Adobe Photoshop*/Photoshop.exe"],
        macos: &["Adobe Photoshop*/Adobe Photoshop*.app"],
        linux: &[],
    },
    Known {
        name: "Affinity Photo",
        windows: &["AffinityPhoto2.exe", "Affinity/Photo*/Photo.exe"],
        macos: &["Affinity Photo*.app"],
        linux: &[],
    },
    Known {
        name: "Affinity",
        windows: &["Affinity/Affinity/Affinity.exe"],
        macos: &["Affinity.app"],
        linux: &[],
    },
    Known {
        name: "paint.net",
        windows: &["paint.net/paintdotnet.exe"],
        macos: &[],
        linux: &[],
    },
];

struct Known {
    name: &'static str,
    windows: &'static [&'static str],
    macos: &'static [&'static str],
    linux: &'static [&'static str],
}

/// A program that can open an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editor {
    pub name: String,
    program: PathBuf,
    arguments: Vec<Argument>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Argument {
    Text(String),
    /// The path of the image to open.
    File,
}

impl Editor {
    /// `arguments` come before the path of the image.
    pub fn new(name: &str, program: impl Into<PathBuf>, arguments: &[&str]) -> Self {
        let arguments = arguments.iter().map(|text| Argument::Text((*text).into()));
        Self {
            name: name.to_owned(),
            program: program.into(),
            arguments: arguments.chain([Argument::File]).collect(),
        }
    }

    /// An editor that the user has chosen: a program, a macOS app or a Linux menu entry.
    pub fn from_file(file: &Path) -> Result<Self, String> {
        let is = |wanted: &str| {
            file.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case(wanted))
        };
        if is("desktop") {
            let entry = fs::read_to_string(file).map_err(|error| error.to_string())?;
            return parse_desktop_entry(&entry)
                .and_then(|entry| entry.editor())
                .ok_or_else(|| "it doesn't say how to open a file".to_owned());
        }
        let name = file.file_stem().unwrap_or(file.as_os_str());
        Ok(Self::installed(&name.to_string_lossy(), file))
    }

    fn installed(name: &str, file: &Path) -> Self {
        let is_app = file.extension().is_some_and(|extension| extension == "app");
        match file.to_str().filter(|_| is_app) {
            // Apps on macOS are folders, which only the system knows how to start.
            Some(app) => Self::new(name, "/usr/bin/open", &["-a", app]),
            None => Self::new(name, file, &[]),
        }
    }

    /// Tells the user how changes get back into the pack.
    pub fn how_to_save(&self) -> &'static str {
        if self.name.contains("GIMP") {
            // Its normal way to save only writes its own format.
            "Choose File > Overwrite there to update it here."
        } else {
            "Save it there to update it here."
        }
    }

    /// Starts the program. `on_failure` is called from another thread, with an explanation, if
    /// the program stops with an error soon after.
    pub fn open(
        &self,
        file: &Path,
        on_failure: impl FnOnce(String) + Send + 'static,
    ) -> Result<(), String> {
        let mut command = Command::new(&self.program);
        for argument in &self.arguments {
            match argument {
                Argument::Text(text) => command.arg(text),
                Argument::File => command.arg(file),
            };
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // Otherwise Ctrl+C in the terminal that runs this app would also stop the editor.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);

        let name = self.name.clone();
        let started = Instant::now();
        let mut child = command
            .spawn()
            .map_err(|error| format!("Can't start {name}: {error}"))?;
        thread::spawn(move || {
            if let Ok(status) = child.wait()
                && !status.success()
                && started.elapsed() < EARLY
            {
                on_failure(format!("{name} stopped with an error ({status})"));
            }
        });
        Ok(())
    }
}

/// The editors to choose from.
#[derive(Default)]
pub struct Editors {
    found: Vec<Editor>,
    /// Programs that the user has added, with the files they chose.
    own: Vec<(PathBuf, Editor)>,
    /// The name of the editor that was used last.
    preferred: Option<String>,
}

impl Editors {
    pub fn new(found: Vec<Editor>) -> Self {
        Self {
            found,
            ..Self::default()
        }
    }

    /// Restores what [`Editors::save`] has stored.
    pub fn load(&mut self, storage: &dyn eframe::Storage) {
        self.preferred = storage.get_string(PREFERRED_KEY);
        let own = storage.get_string(OWN_KEY).unwrap_or_default();
        for file in own.lines().map(Path::new).filter(|file| file.exists()) {
            if let Ok(editor) = Editor::from_file(file) {
                self.add(file, editor);
            }
        }
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        if let Some(preferred) = &self.preferred {
            storage.set_string(PREFERRED_KEY, preferred.clone());
        }
        let own: Vec<&str> = self
            .own
            .iter()
            .filter_map(|(file, _)| file.to_str())
            .collect();
        storage.set_string(OWN_KEY, own.join("\n"));
    }

    /// All editors, and whether each of them was added by the user.
    pub fn iter(&self) -> impl Iterator<Item = (&Editor, bool)> {
        let found = self.found.iter().map(|editor| (editor, false));
        found.chain(self.own.iter().map(|(_, editor)| (editor, true)))
    }

    /// The editor to use unless the user chooses another one.
    pub fn preferred(&self) -> Option<&Editor> {
        let preferred = self
            .iter()
            .find(|(editor, _)| Some(&editor.name) == self.preferred.as_ref());
        preferred.or(self.iter().next()).map(|(editor, _)| editor)
    }

    pub fn prefer(&mut self, editor: &Editor) {
        self.preferred = Some(editor.name.clone());
    }

    /// Adds an editor that was made from this file.
    pub fn add(&mut self, file: &Path, editor: Editor) {
        if !self.iter().any(|(known, _)| *known == editor) {
            self.own.push((file.to_owned(), editor));
        }
    }

    /// Removes an editor that the user has added.
    pub fn remove(&mut self, editor: &Editor) {
        self.own.retain(|(_, own)| own != editor);
    }
}

/// Finds the image editors that are installed, the best known ones first.
pub fn installed_editors() -> Vec<Editor> {
    let home = env::home_dir().unwrap_or_default();
    let mut editors = if cfg!(windows) {
        let folder = |name: &str| env::var_os(name).map(PathBuf::from);
        let local = folder("LOCALAPPDATA");
        let roots = [
            folder("ProgramFiles"),
            folder("ProgramFiles(x86)"),
            local.as_ref().map(|local| local.join("Programs")),
            // Apps from the Microsoft Store can only be started from here.
            local.map(|local| local.join("Microsoft/WindowsApps")),
        ];
        let roots: Vec<PathBuf> = roots.into_iter().flatten().collect();
        known_editors(&roots, |known| known.windows)
    } else if cfg!(target_os = "macos") {
        let roots = [
            PathBuf::from("/Applications"),
            home.join("Applications"),
            home.join("Library/Application Support"),
        ];
        known_editors(&roots, |known| known.macos)
    } else {
        let data = data_folders(&home);
        let mut editors = menu_editors(&data);
        for known in known_editors(&data, |known| known.linux) {
            if !editors.iter().any(|editor| editor.name == known.name) {
                editors.push(known);
            }
        }
        editors
    };
    editors.sort_by_cached_key(|editor| {
        let name = editor.name.to_lowercase();
        let rank = KNOWN
            .iter()
            .position(|known| name.contains(&known.name.to_lowercase()));
        (rank.unwrap_or(KNOWN.len()), name)
    });
    editors
}

/// Looks for the well-known editors in the usual places.
fn known_editors(
    roots: &[PathBuf],
    paths: impl Fn(&Known) -> &'static [&'static str],
) -> Vec<Editor> {
    let find = |known: &Known| {
        let mut files = paths(known)
            .iter()
            .flat_map(|path| roots.iter().map(move |root| (root, path)));
        let file = files.find_map(|(root, path)| find_file(root, path))?;
        Some(Editor::installed(known.name, &file))
    };
    KNOWN.iter().filter_map(find).collect()
}

/// Finds a file by a path in which each part can contain one `*` for any text. If there are
/// several, the one with the highest version number wins.
fn find_file(root: &Path, path: &str) -> Option<PathBuf> {
    let (part, rest) = match path.split_once('/') {
        Some((part, rest)) => (part, Some(rest)),
        None => (path, None),
    };
    let candidates = match part.split_once('*') {
        None => vec![root.join(part)],
        Some((start, end)) => {
            let (start, end) = (start.to_lowercase(), end.to_lowercase());
            let mut found: Vec<(Vec<u64>, PathBuf)> = fs::read_dir(root)
                .ok()?
                .flatten()
                .filter_map(|entry| {
                    let name = entry.file_name().to_str()?.to_lowercase();
                    let middle = name.strip_prefix(&start)?.strip_suffix(&end)?;
                    let numbers = middle.split(|c: char| !c.is_ascii_digit());
                    let version = numbers.filter_map(|number| number.parse().ok()).collect();
                    Some((version, entry.path()))
                })
                .collect();
            found.sort_by_key(|entry| Reverse(entry.clone()));
            found.into_iter().map(|(_, path)| path).collect()
        }
    };
    candidates.into_iter().find_map(|file| match rest {
        Some(rest) => find_file(&file, rest),
        // Doesn't follow links, because those of the Microsoft Store can only be started.
        None => file.symlink_metadata().is_ok().then_some(file),
    })
}

/// The folders where Linux programs put their menu entries, most important first.
fn data_folders(home: &Path) -> Vec<PathBuf> {
    let user = env::var_os("XDG_DATA_HOME")
        .filter(|folder| !folder.is_empty())
        .map_or_else(|| home.join(".local/share"), PathBuf::from);
    let system = env::var_os("XDG_DATA_DIRS")
        .filter(|folders| !folders.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut folders = vec![user.clone()];
    folders.extend(env::split_paths(&system));
    // Some desktops only add these after the next login.
    folders.push(user.join("flatpak/exports/share"));
    folders.push("/var/lib/flatpak/exports/share".into());
    folders.push("/var/lib/snapd/desktop".into());
    folders
}

/// Finds image editors through their entries in the start menu.
fn menu_editors(data_folders: &[PathBuf]) -> Vec<Editor> {
    let mut seen = HashSet::new();
    let mut editors: Vec<Editor> = Vec::new();
    for folder in data_folders {
        let Ok(files) = fs::read_dir(folder.join("applications")) else {
            continue;
        };
        for file in files.flatten() {
            let is_entry = file.path().extension().is_some_and(|ext| ext == "desktop");
            // An entry hides those with the same file name in less important folders.
            if !is_entry || !seen.insert(file.file_name()) {
                continue;
            }
            let editor = fs::read_to_string(file.path())
                .ok()
                .and_then(|text| parse_desktop_entry(&text)?.image_editor());
            editors.extend(editor);
        }
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    for editor in &editors {
        *counts.entry(editor.name.clone()).or_default() += 1;
    }
    for editor in &mut editors {
        if counts[&editor.name] > 1 && editor.program.ends_with("flatpak") {
            editor.name.push_str(" (Flatpak)");
        }
    }
    editors
}

/// The `[Desktop Entry]` section of a menu entry, with escaped characters replaced.
/// The format is described at <https://specifications.freedesktop.org/desktop-entry-spec/>.
struct DesktopEntry(HashMap<String, String>);

fn parse_desktop_entry(text: &str) -> Option<DesktopEntry> {
    let entry = text
        .lines()
        .skip_while(|line| line.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim().to_owned(), unescape(value.trim())))
        .collect::<HashMap<_, _>>();
    (!entry.is_empty()).then_some(DesktopEntry(entry))
}

impl DesktopEntry {
    fn get(&self, key: &str) -> &str {
        self.0.get(key).map_or("", String::as_str)
    }

    /// The program, if it is installed, shown in menus and made for editing images.
    fn image_editor(&self) -> Option<Editor> {
        let categories: Vec<&str> = self.get("Categories").split(';').collect();
        let has = |category| categories.contains(&category);
        let edits_pixels = has("RasterGraphics") || (has("2DGraphics") && !has("VectorGraphics"));
        let is_hidden = ["NoDisplay", "Hidden"].map(|key| self.get(key) == "true");
        let try_exec = self.get("TryExec");
        if !edits_pixels
            || has("Viewer")
            || is_hidden.contains(&true)
            || (!try_exec.is_empty() && find_program(try_exec).is_none())
        {
            return None;
        }
        self.editor()
    }

    /// The program, if it is installed and can open files.
    fn editor(&self) -> Option<Editor> {
        let mut parts = split_command(self.get("Exec"))?.into_iter();
        let program = find_program(&parts.next()?)?;
        let mut arguments = Vec::new();
        for part in parts {
            match part.as_str() {
                "%f" | "%F" | "%u" | "%U" => arguments.push(Argument::File),
                "%c" => arguments.push(Argument::Text(self.get("Name").to_owned())),
                // The icon and the location of this entry only matter to desktops, and the rest
                // is obsolete.
                "%i" | "%k" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {}
                _ => arguments.push(Argument::Text(part.replace("%%", "%"))),
            }
        }
        let name = match self.get("Name") {
            "" => return None,
            "GNU Image Manipulation Program" => "GIMP",
            name => name,
        };
        arguments.contains(&Argument::File).then(|| Editor {
            name: name.to_owned(),
            program,
            arguments,
        })
    }
}

fn unescape(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            text.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => text.push(' '),
            Some('n') => text.push('\n'),
            Some('t') => text.push('\t'),
            Some('r') => text.push('\r'),
            Some('\\') => text.push('\\'),
            Some(other) => text.extend(['\\', other]),
            None => text.push('\\'),
        }
    }
    text
}

/// Splits the `Exec` line of a menu entry. Returns nothing if a quote isn't closed.
fn split_command(command: &str) -> Option<Vec<String>> {
    let mut parts = Vec::new();
    let mut part: Option<String> = None;
    let mut quoted = false;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                // An empty pair of quotes is an argument too.
                part.get_or_insert_default();
            }
            '\\' if quoted => part.get_or_insert_default().push(chars.next()?),
            c if c.is_whitespace() && !quoted => parts.extend(part.take()),
            c => part.get_or_insert_default().push(c),
        }
    }
    parts.extend(part);
    (!quoted).then_some(parts)
}

/// Finds a program by its name or path, like a shell does.
fn find_program(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        return Some(PathBuf::from(name)).filter(|path| path.is_file());
    }
    let folders = env::var_os("PATH")?;
    env::split_paths(&folders)
        .map(|folder| folder.join(name))
        .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create(root: &Path, path: &str, contents: &str) {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, contents).unwrap();
    }

    #[cfg(unix)]
    fn text(arguments: &[&str]) -> Vec<Argument> {
        let arguments = arguments.iter();
        arguments
            .map(|text| match *text {
                "FILE" => Argument::File,
                text => Argument::Text(text.to_owned()),
            })
            .collect()
    }

    #[test]
    fn splits_commands_like_the_specification_says() {
        let split = |command| split_command(command).unwrap();
        assert_eq!(split("krita  %F"), ["krita", "%F"]);
        assert_eq!(
            split(r#""/opt/My Editor/run" "" "a\"b\\c" %f"#),
            ["/opt/My Editor/run", "", r#"a"b\c"#, "%f"]
        );
        assert_eq!(split_command(r#"run "never closed"#), None);
    }

    #[cfg(unix)]
    #[test]
    fn finds_editors_in_the_start_menu() {
        let dir = tempfile::tempdir().unwrap();
        let (user, system) = (dir.path().join("user"), dir.path().join("system"));
        let program = dir.path().join("bin/flatpak");
        create(dir.path(), "bin/flatpak", "");
        let program = program.to_str().unwrap();
        let entry = |name: &str, categories: &str, more: &str| {
            format!(
                "# Comment\n[Desktop Entry]\nName={name}\nName[pl]=Inna\n\
                 Exec=\"{program}\" run --icon %i 100%% @@u %U @@\n\
                 Categories={categories}\n{more}\n[Desktop Action New]\nExec=nothing\n"
            )
        };
        let editor = "Qt;Graphics;2DGraphics;RasterGraphics;";
        let gimp = "GNU Image Manipulation Program";
        create(
            &user,
            "applications/a.desktop",
            &entry("Hidden", editor, "NoDisplay=true"),
        );
        for (file, contents) in [
            ("a", entry("Hidden by the user", editor, "")),
            ("b", entry(gimp, editor, "")),
            ("c", entry("Viewer", "Graphics;RasterGraphics;Viewer;", "")),
            (
                "d",
                entry("Draw", "Graphics;2DGraphics;VectorGraphics;", ""),
            ),
            ("e", entry("Gone", editor, "TryExec=/does/not/exist")),
            ("f", entry("No file", editor, "Exec=/bin/sh")),
            ("g", "broken".to_owned()),
        ] {
            create(&system, &format!("applications/{file}.desktop"), &contents);
        }
        // The same program from the distribution.
        let native = entry(gimp, editor, "Exec=/bin/sh %f");
        create(&system, "applications/gimp.desktop", &native);

        let mut editors = menu_editors(&[user, system]);
        editors.sort_by(|a, b| a.name.cmp(&b.name));
        let names: Vec<&str> = editors.iter().map(|editor| editor.name.as_str()).collect();
        assert_eq!(names, ["GIMP", "GIMP (Flatpak)"]);
        assert_eq!(editors[0].arguments, text(&["FILE"]));
        assert_eq!(editors[1].program, Path::new(program));
        assert_eq!(
            editors[1].arguments,
            text(&["run", "--icon", "100%", "@@u", "FILE", "@@"])
        );
    }

    #[test]
    fn finds_the_newest_version_of_known_editors() {
        let dir = tempfile::tempdir().unwrap();
        let (all, own) = (
            dir.path().join("Program Files"),
            dir.path().join("Programs"),
        );
        for file in [
            "Krita (x64)/bin/krita.exe",
            "Adobe/Adobe Photoshop CC 2019/Photoshop.exe",
            "Adobe/Adobe Photoshop 2026/Photoshop.exe",
            "Adobe/Adobe Photoshop Elements 2099/Other.exe",
            "GIMP 2/bin/gimp-2.10.exe",
        ] {
            create(&all, file, "");
        }
        for file in ["gimp-3.0.exe", "gimp-console-3.0.exe", "gimp-test-3.0.exe"] {
            create(&own, &format!("GIMP 3/bin/{file}"), "");
        }
        let editors = known_editors(&[all.clone(), own.clone()], |known| known.windows);
        let found: Vec<(&str, PathBuf)> = editors
            .iter()
            .map(|editor| (editor.name.as_str(), editor.program.clone()))
            .collect();
        assert_eq!(
            found,
            [
                ("Krita", all.join("Krita (x64)/bin/krita.exe")),
                ("GIMP", own.join("GIMP 3/bin/gimp-3.0.exe")),
                (
                    "Photoshop",
                    all.join("Adobe/Adobe Photoshop 2026/Photoshop.exe")
                ),
            ]
        );
    }

    #[test]
    fn starts_macos_apps_through_the_system() {
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), "GIMP-3.0.app/Contents/Info.plist", "");
        let editors = known_editors(&[dir.path().to_owned()], |known| known.macos);
        let app = dir.path().join("GIMP-3.0.app");
        let expected = Editor::new("GIMP", "/usr/bin/open", &["-a", app.to_str().unwrap()]);
        assert_eq!(editors, std::slice::from_ref(&expected));
        assert_eq!(
            Editor::from_file(&app).unwrap().arguments,
            expected.arguments
        );
    }

    #[test]
    fn remembers_the_users_choices() {
        #[derive(Default)]
        struct Memory(HashMap<String, String>);
        impl eframe::Storage for Memory {
            fn get_string(&self, key: &str) -> Option<String> {
                self.0.get(key).cloned()
            }
            fn set_string(&mut self, key: &str, value: String) {
                self.0.insert(key.to_owned(), value);
            }
            fn remove_string(&mut self, key: &str) {
                self.0.remove(key);
            }
            fn flush(&mut self) {}
        }

        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), "paint", "");
        create(dir.path(), "gone", "");
        let found = vec![Editor::new("Krita", "krita", &[])];
        let mut editors = Editors::new(found.clone());
        assert_eq!(editors.preferred().unwrap().name, "Krita");
        for name in ["paint", "gone", "paint"] {
            let file = dir.path().join(name);
            let editor = Editor::from_file(&file).unwrap();
            editors.prefer(&editor);
            editors.add(&file, editor);
        }
        assert_eq!(editors.iter().count(), 3);
        let mut storage = Memory::default();
        editors.save(&mut storage);

        fs::remove_file(dir.path().join("gone")).unwrap();
        let mut restored = Editors::new(found);
        restored.load(&storage);
        assert_eq!(restored.iter().count(), 2);
        let paint = restored.preferred().unwrap().clone();
        assert_eq!(paint.name, "paint");
        restored.remove(&paint);
        assert_eq!(restored.preferred().unwrap().name, "Krita");
    }
}
