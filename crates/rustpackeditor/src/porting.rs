//! The window that converts the opened pack to another version of the game.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use egui::{Color32, ComboBox, Context, Modal, RichText, ScrollArea, Ui};
use packcore::{
    Error, Pack, Result,
    minecraft::InstalledVersion,
    port::{Issue, Port, Report},
};

pub struct Porting {
    version: InstalledVersion,
    port: Result<Port>,
    /// The folder that the new pack will be in.
    parent: Option<PathBuf>,
    /// Why saving failed.
    error: Option<String>,
}

pub enum Request {
    Close,
    ChooseVersion(InstalledVersion),
    ChooseFolder,
    Save,
}

impl Porting {
    pub fn new(pack: &mut Pack, version: InstalledVersion) -> Self {
        // The folder of a jar belongs to a launcher or to the game.
        let parent = match pack.is_read_only() {
            true => None,
            false => pack.root().parent().map(Path::to_owned),
        };
        Self {
            port: convert(pack, &version),
            version,
            parent,
            error: None,
        }
    }

    pub fn set_version(&mut self, pack: &mut Pack, version: InstalledVersion) {
        self.port = convert(pack, &version);
        self.version = version;
        self.error = None;
    }

    pub fn set_parent(&mut self, folder: PathBuf) {
        self.parent = Some(folder);
        self.error = None;
    }

    /// Where the new pack will be: a name that isn't taken yet.
    fn target(&self, pack: &Pack) -> Option<PathBuf> {
        let parent = self.parent.as_ref()?;
        let is_folder = pack.root().is_dir();
        let names = (1..).map(|number| {
            let name = format!("{} ({})", pack.name(), self.version.name);
            let name = match number {
                1 => name,
                _ => format!("{name} {number}"),
            };
            if is_folder {
                name
            } else {
                format!("{name}.zip")
            }
        });
        names
            .map(|name| parent.join(name))
            .find(|path| path.symlink_metadata().is_err())
    }

    /// Writes the new pack and returns its path.
    pub fn save(&mut self, pack: &mut Pack) -> Option<PathBuf> {
        let target = self.target(pack)?;
        let port = self.port.as_ref().ok()?;
        match port.write(pack, &target) {
            Ok(()) => Some(target),
            Err(error) => {
                self.error = Some(format!("Saving failed: {error}"));
                None
            }
        }
    }

    pub fn show(
        &self,
        ctx: &Context,
        pack: &Pack,
        versions: &[InstalledVersion],
        can_open_dialog: bool,
    ) -> Option<Request> {
        let mut request = None;
        let modal = Modal::new(egui::Id::unique("porting")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading("Port to another version");
            ui.add_space(4.0);
            ui.label("This makes a new pack. The one that is open stays as it is.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Minecraft version");
                ComboBox::from_id_salt("target version")
                    .selected_text(&self.version.name)
                    .show_ui(ui, |ui| {
                        for version in versions {
                            let label = ui
                                .selectable_label(*version == self.version, &version.name)
                                .on_hover_text(version.launcher);
                            if label.clicked() {
                                request = Some(Request::ChooseVersion(version.clone()));
                            }
                        }
                    });
            });
            ui.separator();
            match &self.port {
                Ok(port) => show_report(ui, port.report()),
                Err(error) => {
                    let text = format!("This version can't be used: {error}");
                    ui.colored_label(ui.visuals().error_fg_color, text);
                }
            }
            ui.separator();

            let target = self.target(pack);
            ui.horizontal_wrapped(|ui| {
                match &target {
                    Some(target) => ui.label(format!("New pack: {}", target.display())),
                    None => ui.label("Choose a folder for the new pack"),
                };
                let button = egui::Button::new("Change folder…");
                if ui.add_enabled(can_open_dialog, button).clicked() {
                    request = Some(Request::ChooseFolder);
                }
            });
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let can_save = target.is_some() && self.port.is_ok();
                if ui
                    .add_enabled(can_save, egui::Button::new("Save and open new pack"))
                    .clicked()
                {
                    request = Some(Request::Save);
                }
                if ui.button("Cancel").clicked() {
                    request = Some(Request::Close);
                }
            });
        });
        // Escape also closes the list of versions, and shouldn't close the window with it.
        if modal.should_close() && request.is_none() {
            request = Some(Request::Close);
        }
        request
    }
}

fn convert(pack: &mut Pack, version: &InstalledVersion) -> Result<Port> {
    let mut game = Pack::open(&version.jar)?;
    let format = version
        .resource_format()
        .ok_or_else(|| Error::MissingEntry("version.json".to_owned()))?;
    Port::new(pack, &mut game, format)
}

fn show_report(ui: &mut Ui, report: &Report) {
    let lines = [
        (report.renamed.len(), "renamed", "file", "files"),
        (
            report.cut.len(),
            "cut out of larger images",
            "texture",
            "textures",
        ),
        (
            report.assembled.len(),
            "put together from single textures",
            "image",
            "images",
        ),
        (
            report.converted.len(),
            "converted to another layout",
            "texture",
            "textures",
        ),
        (
            report.adapted.len(),
            "adapted, such as models",
            "other file",
            "other files",
        ),
    ];
    let mut has_changes = false;
    for (count, what, one, many) in lines.into_iter().filter(|(count, ..)| *count > 0) {
        let unit = if count == 1 { one } else { many };
        ui.label(format!("{count} {unit} {what}"));
        has_changes = true;
    }
    if !has_changes {
        ui.label("Only the version in pack.mcmeta changes");
    }
    if !report.revived.is_empty() {
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "The pack has images that its own version doesn't use anymore. The new pack \
                 uses their contents again, so it can look different in the game.",
            )
            .weak(),
        );
    }
    if report.notes.is_empty() {
        return;
    }

    // Files without an effect are usually leftovers, so they don't hide the other notes.
    let (unused, problems): (Vec<_>, Vec<_>) = report
        .notes
        .iter()
        .partition(|note| note.issue == Issue::Unused);
    ui.add_space(4.0);
    ScrollArea::vertical()
        .max_height(260.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if !problems.is_empty() {
                let title = RichText::new(format!("Check by hand ({})", problems.len()));
                let color = warning_color(ui);
                egui::CollapsingHeader::new(title.color(color))
                    .id_salt("problems")
                    .default_open(true)
                    .show(ui, |ui| {
                        let mut by_issue: BTreeMap<String, Vec<&str>> = BTreeMap::new();
                        for note in problems {
                            let paths = by_issue.entry(note.issue.to_string()).or_default();
                            paths.push(short(&note.path));
                        }
                        for (issue, paths) in by_issue {
                            ui.label(paths.join("\n"));
                            ui.indent(&issue, |ui| ui.weak(&issue));
                        }
                    });
            }
            if !unused.is_empty() {
                let title = format!("Not used by this version ({})", unused.len());
                egui::CollapsingHeader::new(title)
                    .id_salt("unused")
                    .show(ui, |ui| {
                        for note in unused {
                            ui.label(short(&note.path));
                        }
                    });
            }
        });
}

fn warning_color(ui: &Ui) -> Color32 {
    ui.visuals().warn_fg_color
}

fn short(path: &str) -> &str {
    let path = path.strip_prefix("assets/minecraft/").unwrap_or(path);
    path.strip_prefix("textures/").unwrap_or(path)
}
