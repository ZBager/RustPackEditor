use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    time::Duration,
};

use egui::{
    CentralPanel, Context, Key, KeyboardShortcut, MenuBar, Modal, Modifiers, Panel, RichText,
    ScrollArea, Slider, TextEdit, Ui, ViewportCommand,
};
use packcore::minecraft::{InstalledVersion, best_match, installed_versions};

use crate::{
    APP_ID, details,
    dialogs::{Dialogs, Purpose},
    editing::{Edits, INTERVAL},
    editors::{Editor, Editors, installed_editors},
    grid,
    porting::{Porting, Request},
    session::{Session, Show},
    tree,
};

const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const OPEN_FOLDER: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const OPEN_ARCHIVE: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::O);
const RELOAD: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F5);
const EDIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::E);

pub struct App {
    session: Option<Session>,
    versions: Vec<InstalledVersion>,
    dialogs: Dialogs,
    status: Status,
    thumbnail_side: f32,
    /// A command that waits until the user decides what to do with unsaved changes.
    awaiting_confirmation: Option<Leave>,
    porting: Option<Porting>,
    editors: Editors,
    edits: Edits,
    /// Explanations from editors that didn't start.
    failures: (Sender<String>, Receiver<String>),
    may_quit: bool,
    title: String,
    /// The pack from the command line, opened in the first frame.
    initial: Option<PathBuf>,
}

/// What the app finds on the computer it runs on.
pub struct Setup {
    /// The installed versions of the game, from newest to oldest.
    pub versions: Vec<InstalledVersion>,
    /// The installed image editors. The first one is suggested.
    pub editors: Vec<Editor>,
    /// Where to put the textures that are open in an editor.
    pub edits_folder: PathBuf,
}

impl Setup {
    fn detect() -> Self {
        let data = eframe::storage_dir(APP_ID).unwrap_or_else(|| env::temp_dir().join(APP_ID));
        Self {
            versions: installed_versions(),
            editors: installed_editors(),
            edits_folder: data.join("editing"),
        }
    }
}

enum Command {
    Dialog(Purpose),
    Leave(Leave),
    Save,
    Revert(String),
    /// Rename textures, from the first path to the second one.
    Rename(Vec<(String, String)>),
    Show(Show),
    CompareWith(InstalledVersion),
    /// Show the window for porting.
    Port,
    /// Open the texture at this path in an editor.
    Edit(String, Editor),
    /// Open the selected texture in the editor that was used last.
    EditSelected,
    ForgetEditor(Editor),
}

/// Commands that drop the current session, and with it any unsaved changes.
#[derive(Clone)]
enum Leave {
    Open(PathBuf),
    Reload,
    Close,
    Quit,
}

#[derive(Default)]
struct Status {
    text: String,
    is_error: bool,
}

impl Status {
    fn info(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.is_error = false;
    }

    fn error(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.is_error = true;
    }
}

impl App {
    /// `pack` is opened at the start.
    pub fn new(pack: Option<PathBuf>, storage: Option<&dyn eframe::Storage>) -> Self {
        let mut app = Self::with_setup(pack, Setup::detect());
        if let Some(storage) = storage {
            app.editors.load(storage);
        }
        app
    }

    /// Like [`App::new`], but independent of what is installed on this computer.
    pub fn with_setup(pack: Option<PathBuf>, setup: Setup) -> Self {
        Self {
            session: None,
            versions: setup.versions,
            dialogs: Dialogs::default(),
            status: Status::default(),
            thumbnail_side: 64.0,
            awaiting_confirmation: None,
            porting: None,
            editors: Editors::new(setup.editors),
            edits: Edits::new(setup.edits_folder),
            failures: channel(),
            may_quit: false,
            title: String::new(),
            initial: pack,
        }
    }

    fn has_unsaved_changes(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.unsaved_count() > 0)
    }

    fn run(&mut self, ctx: &Context, frame: &eframe::Frame, command: Command) {
        // These depend on the latest changes, including those that were just saved in an editor.
        if matches!(
            command,
            Command::Leave(_) | Command::Save | Command::Port | Command::Edit(..)
        ) {
            self.take_edits(ctx);
        }
        match command {
            Command::Dialog(purpose) => self.dialogs.show(ctx, frame, purpose),
            Command::Leave(leave) if self.has_unsaved_changes() => {
                self.awaiting_confirmation = Some(leave);
            }
            Command::Leave(leave) => self.leave(ctx, leave),
            Command::Save => {
                self.save();
            }
            Command::Revert(path) => {
                if let Some(session) = &mut self.session {
                    let was_added = session.pack.is_added(&path);
                    let was_renamed = session.pack.renamed_from(&path).is_some();
                    if let Some(old_name) = session.pack.renamed_from(&path) {
                        self.edits.rename(session.pack.root(), &path, old_name);
                    }
                    session.revert(ctx, &path);
                    self.status.info(if was_renamed {
                        "Restored the old name"
                    } else if was_added {
                        "Removed the added texture"
                    } else {
                        "Restored the original texture"
                    });
                }
            }
            Command::Rename(renames) => self.rename(ctx, &renames),
            Command::Show(show) => self.show(ctx, show),
            Command::CompareWith(version) => {
                self.compare_with(ctx, version);
            }
            Command::Port => {
                if let (Some(session), Some(version)) = (&mut self.session, self.versions.first()) {
                    self.porting = Some(Porting::new(&mut session.pack, version.clone()));
                }
            }
            Command::Edit(path, editor) => {
                self.edit(ctx, &path, &editor);
            }
            Command::EditSelected => {
                let selected = self.session.as_ref().and_then(Session::selected);
                match (selected.map(str::to_owned), self.editors.preferred()) {
                    (None, _) => self.status.error("Select the texture to edit first"),
                    (Some(path), Some(editor)) => {
                        let editor = editor.clone();
                        self.run(ctx, frame, Command::Edit(path, editor));
                    }
                    (Some(path), None) => {
                        self.dialogs.show(ctx, frame, Purpose::ChooseEditor(path));
                    }
                }
            }
            Command::ForgetEditor(editor) => self.editors.remove(&editor),
        }
    }

    /// Opens a texture in an editor. Returns whether the editor could be started.
    fn edit(&mut self, ctx: &Context, path: &str, editor: &Editor) -> bool {
        let Some(session) = &mut self.session else {
            return false;
        };
        if session.pack.is_read_only() {
            self.status
                .error("The game's own files can only be viewed and exported");
            return false;
        }
        let name = grid::file_stem(path);
        let file = match self.edits.prepare(session, path, editor) {
            Ok(file) => file,
            Err(error) => {
                self.status.error(format!("Can't edit {name}: {error}"));
                return false;
            }
        };
        let (failures, ctx) = (self.failures.0.clone(), ctx.clone());
        let started = editor.open(&file, move |failure| {
            // Sending only fails if the app has quit in the meantime.
            let _ = failures.send(failure);
            ctx.request_repaint();
        });
        if let Err(error) = started {
            self.edits.forget(session.pack.root(), path);
            self.status.error(error);
            return false;
        }
        self.editors.prefer(editor);
        self.status.info(format!(
            "Opened {name} in {}. {}",
            editor.name,
            editor.how_to_save()
        ));
        true
    }

    /// Edits a texture with a program that the user has just chosen.
    fn edit_with(&mut self, ctx: &Context, path: &str, program: &Path) {
        match Editor::from_file(program) {
            Ok(editor) => {
                if self.edit(ctx, path, &editor) {
                    self.editors.add(program, editor);
                }
            }
            Err(error) => self
                .status
                .error(format!("Can't use {}: {error}", program.display())),
        }
    }

    /// Takes over textures that were saved in an editor.
    fn take_edits(&mut self, ctx: &Context) {
        // The window for porting shows what happens to the pack as it is.
        let (Some(session), None) = (&mut self.session, &self.porting) else {
            return;
        };
        let root = session.pack.root().to_owned();
        let changes = self.edits.check(&root, |edit, png| {
            session.put(ctx, &edit.path, png, edit.metadata.clone())
        });
        for change in changes {
            let name = grid::file_stem(&change.path);
            let editor = change.editor;
            match change.result {
                Ok(()) => self.status.info(format!(
                    "Updated {name} from {editor}. Save to write it to the pack."
                )),
                Err(error) => self
                    .status
                    .error(format!("Can't use {name} from {editor}: {error}")),
            }
        }
    }

    fn show_porting(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let (Some(porting), Some(session)) = (&mut self.porting, &mut self.session) else {
            self.porting = None;
            return;
        };
        // The question about unsaved changes comes first.
        if self.awaiting_confirmation.is_some() {
            return;
        }
        let can_open_dialog = !self.dialogs.is_open();
        match porting.show(ctx, &session.pack, &self.versions, can_open_dialog) {
            Some(Request::Close) => self.porting = None,
            Some(Request::ChooseVersion(version)) => {
                porting.set_version(&mut session.pack, version);
            }
            Some(Request::ChooseFolder) => self.dialogs.show(ctx, frame, Purpose::PortTo),
            Some(Request::Save) => {
                if let Some(path) = porting.save(&mut session.pack) {
                    self.porting = None;
                    self.status
                        .info(format!("Saved the new pack to {}", path.display()));
                    self.run(ctx, frame, Command::Leave(Leave::Open(path)));
                }
            }
            None => {}
        }
    }

    fn show(&mut self, ctx: &Context, show: Show) {
        let Some(session) = &self.session else {
            return;
        };
        if show != Show::InPack && session.compared_with().is_none() {
            let formats = match &session.info {
                Ok(Some(info)) => info.formats,
                _ => None,
            };
            let best = formats.and_then(|formats| best_match(&self.versions, &formats));
            let Some(version) = best.or(self.versions.first()).cloned() else {
                return;
            };
            let has_match = best.is_some();
            let name = version.name.clone();
            if !self.compare_with(ctx, version) {
                return;
            }
            if let Some(formats) = formats.filter(|_| !has_match) {
                self.status.info(format!(
                    "No installed Minecraft version uses format {formats}, so the pack is compared with {name}"
                ));
            }
        }
        if let Some(session) = &mut self.session {
            session.set_show(show);
        }
    }

    fn rename(&mut self, ctx: &Context, renames: &[(String, String)]) {
        let Some(session) = &mut self.session else {
            return;
        };
        let renamed = count_textures(renames.len());
        let result = session.rename(ctx, renames);
        for (from, to) in renames {
            if session.pack.renamed_from(to).is_some() {
                self.edits.rename(session.pack.root(), from, to);
            }
        }
        match result {
            Ok(0) => self.status.info(format!("Renamed {renamed}. Save to write this to the pack.")),
            Ok(unusual) => self.status.info(format!(
                "Renamed {renamed}. Check how they look: {unusual} had a different shape in the game."
            )),
            Err(error) => self.status.error(format!("Renaming failed: {error}")),
        }
    }

    /// Returns whether the version could be opened.
    fn compare_with(&mut self, ctx: &Context, version: InstalledVersion) -> bool {
        let Some(session) = &mut self.session else {
            return false;
        };
        let name = version.name.clone();
        match session.compare_with(ctx, version) {
            Ok(()) => {
                self.status.info(format!("Compared with Minecraft {name}"));
                true
            }
            Err(error) => {
                self.status
                    .error(format!("Can't compare with Minecraft {name}: {error}"));
                false
            }
        }
    }

    fn leave(&mut self, ctx: &Context, leave: Leave) {
        match leave {
            Leave::Open(path) => self.open(ctx, &path),
            Leave::Reload => {
                if let Some(session) = &self.session {
                    match session.reload(ctx) {
                        Ok(session) => {
                            self.session = Some(session);
                            self.status.info("Reloaded the pack from disk");
                        }
                        Err(error) => self.status.error(error.to_string()),
                    }
                }
            }
            Leave::Close => {
                self.session = None;
                self.status = Status::default();
            }
            Leave::Quit => {
                self.may_quit = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn open(&mut self, ctx: &Context, path: &Path) {
        match Session::open(ctx, path) {
            Ok(session) => {
                self.status
                    .info(format!("Opened {}", session.pack.root().display()));
                self.session = Some(session);
            }
            Err(error) => self.status.error(error.to_string()),
        }
    }

    /// Returns whether everything is saved now.
    fn save(&mut self) -> bool {
        let Some(session) = &mut self.session else {
            return true;
        };
        let count = session.unsaved_count();
        match session.pack.save() {
            Ok(()) => {
                if let Some(preview) = &mut session.preview {
                    preview.warnings.clear();
                }
                self.status.info(format!("Saved {}", count_textures(count)));
                true
            }
            Err(error) => {
                self.status.error(format!("Saving failed: {error}"));
                false
            }
        }
    }

    fn replace(&mut self, ctx: &Context, target: &str, file: &Path) {
        let Some(session) = &mut self.session else {
            return;
        };
        let was_missing = session.is_missing(target);
        let result = match fs::read(file) {
            Ok(png) => session
                .replace(ctx, target, png)
                .map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        match result {
            Ok(()) => self.status.info(if was_missing {
                "Added the texture. Save to write it to the pack."
            } else {
                "Replaced the texture. Save to write it to the pack."
            }),
            Err(error) => self
                .status
                .error(format!("Can't use {}: {error}", file.display())),
        }
    }

    fn export(&mut self, source: &str, file: &Path) {
        let Some(session) = &mut self.session else {
            return;
        };
        let result = match session.read(source) {
            Ok(bytes) => fs::write(file, bytes).map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        match result {
            Ok(()) => self.status.info(format!("Exported to {}", file.display())),
            Err(error) => self.status.error(format!("Exporting failed: {error}")),
        }
    }

    fn handle_chosen_files(&mut self, ctx: &Context, frame: &eframe::Frame) {
        while let Some((purpose, file)) = self.dialogs.poll() {
            match purpose {
                Purpose::OpenFolder | Purpose::OpenArchive => {
                    self.run(ctx, frame, Command::Leave(Leave::Open(file)));
                }
                Purpose::Replace(target) => self.replace(ctx, &target, &file),
                Purpose::Export(source) => self.export(&source, &file),
                Purpose::ChooseEditor(path) => {
                    self.take_edits(ctx);
                    self.edit_with(ctx, &path, &file);
                }
                Purpose::PortTo => {
                    if let Some(porting) = &mut self.porting {
                        porting.set_parent(file);
                    }
                }
            }
        }
    }

    /// Dropping an image replaces the selected texture, dropping anything else opens it.
    fn handle_dropped_files(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let dropped = ctx.input(|input| input.raw.dropped_files.first().cloned());
        let Some(file) = dropped else {
            return;
        };
        let path = file.path().to_owned();
        let is_image = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
        if !is_image {
            self.run(ctx, frame, Command::Leave(Leave::Open(path)));
            return;
        }
        let selected = self
            .session
            .as_ref()
            .and_then(Session::selected)
            .map(str::to_owned);
        match selected {
            Some(target) => self.replace(ctx, &target, &path),
            None => self.status.error("Select the texture to replace first"),
        }
    }

    fn handle_close_button(&mut self, ctx: &Context) {
        let close_requested = ctx.input(|input| input.viewport().close_requested());
        if !close_requested || self.may_quit {
            return;
        }
        self.take_edits(ctx);
        if self.has_unsaved_changes() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.awaiting_confirmation = Some(Leave::Quit);
        }
    }

    fn handle_shortcuts(&self, ctx: &Context) -> Option<Command> {
        // The longer shortcut comes first, because the shorter one also matches it.
        let commands = [
            (OPEN_ARCHIVE, Command::Dialog(Purpose::OpenArchive)),
            (OPEN_FOLDER, Command::Dialog(Purpose::OpenFolder)),
            (SAVE, Command::Save),
            (RELOAD, Command::Leave(Leave::Reload)),
            (EDIT, Command::EditSelected),
        ];
        commands
            .into_iter()
            .find(|(shortcut, _)| ctx.input_mut(|input| input.consume_shortcut(shortcut)))
            .map(|(_, command)| command)
            .filter(|_| self.awaiting_confirmation.is_none() && self.porting.is_none())
    }

    fn update_title(&mut self, ctx: &Context) {
        let title = match &self.session {
            Some(session) => {
                let marker = if session.unsaved_count() > 0 {
                    "• "
                } else {
                    ""
                };
                format!("{marker}{} – RustPackEditor", session.pack.name())
            }
            None => "RustPackEditor".to_owned(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn show_menu(&self, ui: &mut Ui) -> Option<Command> {
        let mut command = None;
        let has_session = self.session.is_some();
        let can_open = !self.dialogs.is_open();
        MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                let mut item = |ui: &mut Ui,
                                enabled,
                                label: &str,
                                shortcut: Option<&KeyboardShortcut>,
                                new| {
                    let mut button = egui::Button::new(label);
                    if let Some(shortcut) = shortcut {
                        button = button.shortcut_text(ui.ctx().format_shortcut(shortcut));
                    }
                    if ui.add_enabled(enabled, button).clicked() {
                        command = Some(new);
                    }
                };
                item(
                    ui,
                    can_open,
                    "Open pack folder…",
                    Some(&OPEN_FOLDER),
                    Command::Dialog(Purpose::OpenFolder),
                );
                item(
                    ui,
                    can_open,
                    "Open pack file…",
                    Some(&OPEN_ARCHIVE),
                    Command::Dialog(Purpose::OpenArchive),
                );
                ui.menu_button("Open Minecraft's textures", |ui| {
                    if self.versions.is_empty() {
                        ui.weak("No installed versions found");
                    }
                    ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                        for version in &self.versions {
                            let label = format!("{} ({})", version.name, version.launcher);
                            item(
                                ui,
                                true,
                                &label,
                                None,
                                Command::Leave(Leave::Open(version.jar.clone())),
                            );
                        }
                    });
                });
                ui.separator();
                item(
                    ui,
                    self.has_unsaved_changes(),
                    "Save",
                    Some(&SAVE),
                    Command::Save,
                );
                item(
                    ui,
                    has_session && !self.versions.is_empty(),
                    "Port to another version…",
                    None,
                    Command::Port,
                );
                item(
                    ui,
                    has_session,
                    "Reload from disk",
                    Some(&RELOAD),
                    Command::Leave(Leave::Reload),
                );
                item(
                    ui,
                    has_session,
                    "Close pack",
                    None,
                    Command::Leave(Leave::Close),
                );
                ui.separator();
                item(ui, true, "Quit", None, Command::Leave(Leave::Quit));
            });
            ui.menu_button("View", egui::widgets::global_theme_preference_buttons);
            if let Some(session) = &self.session
                && session.unsaved_count() > 0
            {
                let count = session.unsaved_count();
                let changes = if count == 1 { "change" } else { "changes" };
                if ui.button(format!("Save {count} {changes}")).clicked() {
                    command = Some(Command::Save);
                }
            }
        });
        command
    }

    fn show_status(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if self.status.is_error {
                ui.colored_label(ui.visuals().error_fg_color, &self.status.text);
            } else {
                ui.label(&self.status.text);
            }
        });
    }

    fn show_welcome(&self, ui: &mut Ui) -> Option<Command> {
        let mut command = None;
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.2);
            ui.heading("Open a resource pack");
            ui.add_space(8.0);
            ui.add_enabled_ui(!self.dialogs.is_open(), |ui| {
                if ui.button("Open pack folder…").clicked() {
                    command = Some(Command::Dialog(Purpose::OpenFolder));
                }
                if ui.button("Open pack file…").clicked() {
                    command = Some(Command::Dialog(Purpose::OpenArchive));
                }
            });
            if self.versions.is_empty() {
                return;
            }
            ui.add_space(24.0);
            ui.label("Or look at the textures of an installed Minecraft version");
            ui.add_space(4.0);
            ScrollArea::vertical().show(ui, |ui| {
                for version in &self.versions {
                    if ui
                        .button(&version.name)
                        .on_hover_text(version.launcher)
                        .clicked()
                    {
                        command = Some(Command::Leave(Leave::Open(version.jar.clone())));
                    }
                }
            });
        });
        command
    }

    fn show_confirmation(&mut self, ctx: &Context) {
        let Some(leave) = self.awaiting_confirmation.clone() else {
            return;
        };
        let modal = Modal::new(egui::Id::unique("unsaved changes")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading("Save your changes?");
            ui.add_space(4.0);
            ui.label("Replaced textures that you don't save will be lost.");
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    self.awaiting_confirmation = None;
                    if self.save() {
                        self.leave(ctx, leave.clone());
                    }
                }
                if ui.button("Don't save").clicked() {
                    self.awaiting_confirmation = None;
                    self.leave(ctx, leave.clone());
                }
                if ui.button("Cancel").clicked() {
                    self.awaiting_confirmation = None;
                }
            });
        });
        if modal.should_close() {
            self.awaiting_confirmation = None;
        }
    }
}

impl eframe::App for App {
    /// Runs before every frame, and also while the window is hidden behind an editor.
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        while let Ok(failure) = self.failures.1.try_recv() {
            self.status.error(failure);
        }
        let Some(session) = &self.session else {
            return;
        };
        match self.edits.next_check(session.pack.root()) {
            Some(Duration::ZERO) => {
                self.take_edits(ctx);
                ctx.request_repaint_after(INTERVAL);
            }
            Some(wait) => ctx.request_repaint_after(wait),
            None => {}
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.editors.save(storage);
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(path) = self.initial.take() {
            self.open(&ctx, &path);
        }
        self.handle_chosen_files(&ctx, frame);
        self.handle_dropped_files(&ctx, frame);
        self.handle_close_button(&ctx);
        let mut command = self.handle_shortcuts(&ctx);

        let from_menu = Panel::top("menu").show(ui, |ui| self.show_menu(ui)).inner;
        command = command.or(from_menu);
        Panel::bottom("status").show(ui, |ui| self.show_status(ui));

        if let Some(session) = &mut self.session {
            Panel::left("folders")
                .default_size(290.0)
                .show(ui, |ui| show_sidebar(ui, session));
            let request = Panel::right("details")
                .default_size(340.0)
                .min_size(260.0)
                .show(ui, |ui| {
                    let selected = session.selected();
                    let edit = selected.and_then(|path| self.edits.get(session.pack.root(), path));
                    details::show(ui, session, &self.editors, edit)
                })
                .inner;
            command = command.or(request.map(|request| match request {
                details::Request::Dialog(purpose) => Command::Dialog(purpose),
                details::Request::Revert(path) => Command::Revert(path),
                details::Request::Rename(from, to) => Command::Rename(vec![(from, to)]),
                details::Request::Edit(path, editor) => Command::Edit(path, editor),
                details::Request::ForgetEditor(editor) => Command::ForgetEditor(editor),
            }));
            let browser = CentralPanel::default().show(ui, |ui| {
                show_browser(ui, session, &self.versions, &mut self.thumbnail_side)
            });
            command = command.or(browser.inner);
        } else {
            let welcome = CentralPanel::default()
                .show(ui, |ui| self.show_welcome(ui))
                .inner;
            command = command.or(welcome);
        }

        if let Some(command) = command {
            self.run(&ctx, frame, command);
        }
        self.show_porting(&ctx, frame);
        self.show_confirmation(&ctx);
        self.update_title(&ctx);
    }
}

fn show_sidebar(ui: &mut Ui, session: &mut Session) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if let Some(icon) = &session.icon {
            ui.add(egui::Image::new(icon).fit_to_exact_size(egui::Vec2::splat(48.0)));
        }
        ui.vertical(|ui| {
            ui.strong(session.pack.name());
            match &session.info {
                Ok(Some(info)) => {
                    if !info.description.is_empty() {
                        ui.label(&info.description);
                    }
                    if let Some(formats) = &info.formats {
                        ui.label(RichText::new(format!("Format {formats}")).weak().small());
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    let text = format!("pack.mcmeta: {error}");
                    ui.colored_label(ui.visuals().error_fg_color, text);
                }
            }
            if session.pack.is_read_only() {
                ui.label(RichText::new("Read-only").weak().small());
            }
        });
    });
    ui.separator();
    ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        if let Some(prefix) = tree::show(ui, &session.tree, session.folder()) {
            session.set_folder(prefix);
        }
    });
}

fn show_browser(
    ui: &mut Ui,
    session: &mut Session,
    versions: &[InstalledVersion],
    thumbnail_side: &mut f32,
) -> Option<Command> {
    ui.horizontal(|ui| {
        let mut search = session.search().to_owned();
        let edit = TextEdit::singleline(&mut search)
            .hint_text("Search")
            .desired_width(200.0);
        if ui.add(edit).changed() {
            session.set_search(search);
        }
        ui.add(
            Slider::new(thumbnail_side, 32.0..=128.0)
                .show_value(false)
                .text("Size"),
        );
        ui.weak(count_textures(session.visible().len()));
    });
    let command = show_comparison(ui, session, versions);
    ui.separator();
    if !session.visible().is_empty() {
        grid::show(ui, session, *thumbnail_side);
    } else {
        let text = match session.show() {
            Show::Missing if session.search().is_empty() => "Nothing is missing here",
            Show::Outdated if session.search().is_empty() => "Nothing is outdated here",
            _ => "No textures match",
        };
        ui.centered_and_justified(|ui| ui.weak(text));
    }
    command
}

/// The row that switches between the pack's textures and those it is missing.
fn show_comparison(
    ui: &mut Ui,
    session: &Session,
    versions: &[InstalledVersion],
) -> Option<Command> {
    let mut command = None;
    ui.horizontal_wrapped(|ui| {
        ui.label("Show");
        for (show, label) in [
            (Show::InPack, "In pack"),
            (Show::Missing, "Missing"),
            (Show::Outdated, "Outdated"),
            (Show::All, "All"),
        ] {
            let is_current = session.show() == show;
            let count = match show {
                Show::Missing => Some((session.missing_count(), grid::MISSING)),
                Show::Outdated => Some((session.outdated_count(), grid::OUTDATED)),
                Show::InPack | Show::All => None,
            };
            let text = match count.filter(|_| session.compared_with().is_some()) {
                Some((0, _)) => RichText::new(format!("{label} (0)")),
                // Coloured text would be hard to read on the background of the current button.
                Some((count, _)) if is_current => RichText::new(format!("{label} ({count})")),
                Some((count, color)) => RichText::new(format!("{label} ({count})")).color(color),
                None => RichText::new(label),
            };
            let button = egui::Button::selectable(is_current, text);
            let response = ui
                .add_enabled(show == Show::InPack || !versions.is_empty(), button)
                .on_disabled_hover_text("Needs an installed Minecraft version to compare with");
            if response.clicked() {
                command = Some(Command::Show(show));
            }
        }
        let Some(current) = session
            .compared_with()
            .filter(|_| session.show() != Show::InPack)
        else {
            return;
        };
        ui.weak("compared with");
        egui::ComboBox::from_id_salt("compared version")
            .selected_text(&current.name)
            .show_ui(ui, |ui| {
                for version in versions {
                    let label = ui
                        .selectable_label(version == current, &version.name)
                        .on_hover_text(version.launcher);
                    if label.clicked() {
                        command = Some(Command::CompareWith(version.clone()));
                    }
                }
            });
    });
    if session.show() == Show::Outdated && !session.pack.is_read_only() {
        let renames = session.renames();
        if !renames.is_empty() {
            let label = match renames.len() {
                1 => "Rename 1 texture to its new name".to_owned(),
                count => format!("Rename {count} textures to their new names"),
            };
            if ui.button(label).clicked() {
                command = Some(Command::Rename(renames));
            }
        }
    }
    command
}

fn count_textures(count: usize) -> String {
    match count {
        1 => "1 texture".to_owned(),
        _ => format!("{count} textures"),
    }
}
