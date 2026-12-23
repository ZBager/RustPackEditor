//! File dialogs that don't freeze the window while they are open.

use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use rfd::AsyncFileDialog;

/// What a chosen file is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Purpose {
    OpenFolder,
    OpenArchive,
    /// Replace the texture at this path in the pack.
    Replace(String),
    /// Copy the texture at this path out of the pack.
    Export(String),
    /// The folder in which to save a converted pack.
    PortTo,
    /// A program to edit the texture at this path with.
    ChooseEditor(String),
}

pub struct Dialogs {
    sender: Sender<(Purpose, Option<PathBuf>)>,
    receiver: Receiver<(Purpose, Option<PathBuf>)>,
    open: bool,
}

impl Default for Dialogs {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Self {
            sender,
            receiver,
            open: false,
        }
    }
}

impl Dialogs {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Must be called on the main thread, because macOS only allows dialogs to start there.
    pub fn show(&mut self, ctx: &egui::Context, frame: &eframe::Frame, purpose: Purpose) {
        if self.open {
            return;
        }
        self.open = true;

        let dialog = AsyncFileDialog::new().set_parent(frame);
        match &purpose {
            Purpose::OpenFolder => {
                let future = dialog.set_title("Open pack folder").pick_folder();
                self.wait(ctx, purpose, future);
            }
            Purpose::OpenArchive => {
                let future = dialog
                    .set_title("Open pack file")
                    .add_filter("Resource packs", &["zip", "jar"])
                    .pick_file();
                self.wait(ctx, purpose, future);
            }
            Purpose::Replace(_) => {
                let future = dialog
                    .set_title("Choose the new texture")
                    .add_filter("PNG images", &["png"])
                    .pick_file();
                self.wait(ctx, purpose, future);
            }
            Purpose::ChooseEditor(_) => {
                let mut dialog = dialog.set_title("Choose a program for editing textures");
                if cfg!(windows) {
                    dialog = dialog.add_filter("Programs", &["exe"]);
                } else if cfg!(target_os = "macos") {
                    dialog = dialog.set_directory("/Applications");
                } else {
                    dialog = dialog.set_directory("/usr/bin");
                }
                self.wait(ctx, purpose, dialog.pick_file());
            }
            Purpose::PortTo => {
                let future = dialog
                    .set_title("Choose the folder for the new pack")
                    .pick_folder();
                self.wait(ctx, purpose, future);
            }
            Purpose::Export(path) => {
                let name = path.rsplit('/').next().unwrap_or(path);
                let future = dialog
                    .set_title("Export texture")
                    .add_filter("PNG images", &["png"])
                    .set_file_name(name)
                    .save_file();
                self.wait(ctx, purpose, future);
            }
        }
    }

    fn wait(
        &self,
        ctx: &egui::Context,
        purpose: Purpose,
        future: impl Future<Output = Option<rfd::FileHandle>> + Send + 'static,
    ) {
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let file = pollster::block_on(future).map(|file| file.path().to_owned());
            // Sending only fails if the app has quit in the meantime.
            let _ = sender.send((purpose, file));
            ctx.request_repaint();
        });
    }

    /// Returns the file that was chosen since the last call, if any.
    pub fn poll(&mut self) -> Option<(Purpose, PathBuf)> {
        let (purpose, file) = self.receiver.try_recv().ok()?;
        self.open = false;
        Some((purpose, file?))
    }
}
