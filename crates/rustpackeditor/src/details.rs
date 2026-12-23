//! The panel on the right that shows the selected texture.

use std::time::Duration;

use egui::{Color32, Rect, RichText, ScrollArea, Slider, TextureId, Ui, pos2, vec2};
use packcore::{Animation, Texture};

use crate::{
    canvas,
    dialogs::Purpose,
    grid::MISSING,
    session::{Player, Preview, Session},
};

/// Something the user asked for that this panel can't do itself.
pub enum Request {
    Dialog(Purpose),
    Revert(String),
}

pub fn show(ui: &mut Ui, session: &mut Session) -> Option<Request> {
    let version = session.compared_with().map(|version| version.name.clone());
    let Some(preview) = &mut session.preview else {
        ui.centered_and_justified(|ui| ui.weak("Select a texture to see it here"));
        return None;
    };
    let modified = session.pack.is_modified(&preview.path);
    let read_only = session.pack.is_read_only();
    let missing = !session.pack.contains(&preview.path);
    let added = session.pack.is_added(&preview.path);

    ui.add_space(4.0);
    let name = preview.path.rsplit('/').next().unwrap_or(&preview.path);
    ui.heading(name);
    ui.label(RichText::new(&preview.path).small().weak());
    if missing {
        let version = version.unwrap_or_default();
        let text = format!("Missing from this pack. This is the texture of Minecraft {version}.");
        ui.colored_label(MISSING, text);
    }
    ui.add_space(4.0);

    match &preview.content {
        Ok((texture, handle)) => {
            let (view, player) = (&mut preview.view, &mut preview.player);
            show_image(ui, view, player, texture, handle.id());
        }
        Err(error) => {
            ui.colored_label(ui.visuals().error_fg_color, error.to_string());
        }
    }

    ui.add_space(4.0);
    let mut request = None;
    ui.horizontal(|ui| {
        let replace = ui
            .add_enabled(
                !read_only,
                egui::Button::new(if missing {
                    "Add to pack…"
                } else {
                    "Replace…"
                }),
            )
            .on_hover_text("Choose a PNG file to use. Nothing is written until you save.")
            .on_disabled_hover_text("The game's own files can only be viewed and exported.");
        if replace.clicked() {
            request = Some(Request::Dialog(Purpose::Replace(preview.path.clone())));
        }
        let undo = if added {
            "Undo adding"
        } else {
            "Undo replacement"
        };
        if modified && ui.button(undo).clicked() {
            request = Some(Request::Revert(preview.path.clone()));
        }
        if ui
            .button("Export…")
            .on_hover_text("Save a copy of this texture")
            .clicked()
        {
            request = Some(Request::Dialog(Purpose::Export(preview.path.clone())));
        }
    });
    ui.separator();

    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for warning in &preview.warnings {
            ui.colored_label(ui.visuals().warn_fg_color, warning.to_string());
        }
        let status = match (added, modified) {
            (true, _) => Some("Added, not saved yet"),
            (_, true) => Some("Replaced, not saved yet"),
            _ => None,
        };
        show_facts(ui, preview, status);
    });
    request
}

fn show_image(
    ui: &mut Ui,
    view: &mut canvas::View,
    player: &mut Player,
    texture: &Texture,
    id: TextureId,
) {
    let height = ui
        .available_width()
        .min(ui.available_height() * 0.5)
        .max(80.0);
    let (width, full_height) = texture.image.dimensions();
    let full_size = vec2(width as f32, full_height as f32);

    let animation = texture
        .animation
        .as_ref()
        .filter(|_| !player.show_all_frames);
    let zoom = if let Some(animation) = animation {
        player.advance(ui.input(|input| input.time));
        let playback = animation.at(player.position);
        let part = |frame: usize| {
            let (x, y) = animation.frame_origin(animation.frames[frame].index);
            let min = pos2(x as f32, y as f32);
            let size = vec2(animation.frame_width as f32, animation.frame_height as f32);
            let uv = Rect::from_min_size(min, size);
            Rect::from_min_max(
                (uv.min.to_vec2() / full_size).to_pos2(),
                (uv.max.to_vec2() / full_size).to_pos2(),
            )
        };
        if player.playing {
            let ticks_left = if animation.interpolate {
                1.0
            } else {
                animation.frames[playback.current].ticks as f32 * (1.0 - playback.progress)
            };
            let delay = Duration::from_secs_f32(ticks_left / 20.0) + Duration::from_millis(1);
            ui.ctx().request_repaint_after(delay);
        }
        let size = vec2(animation.frame_width as f32, animation.frame_height as f32);
        canvas::show(ui, view, size, height, |painter, rect| {
            painter.image(id, rect, part(playback.current), Color32::WHITE);
            if animation.interpolate {
                // Drawing the next frame on top blends opaque pixels exactly like the game.
                let tint = Color32::WHITE.gamma_multiply(playback.progress);
                painter.image(id, rect, part(playback.next), tint);
            }
        })
    } else {
        let everything = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        canvas::show(ui, view, full_size, height, |painter, rect| {
            painter.image(id, rect, everything, Color32::WHITE);
        })
    };

    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{zoom:.1}×")).small().weak());
        if let Some(animation) = &texture.animation {
            show_player(ui, view, player, animation);
        }
    });
}

fn show_player(ui: &mut Ui, view: &mut canvas::View, player: &mut Player, animation: &Animation) {
    ui.add_enabled_ui(!player.show_all_frames, |ui| {
        let label = if player.playing { "Pause" } else { "Play" };
        if ui.button(label).clicked() {
            player.playing = !player.playing;
        }
        let last = animation.frames.len() - 1;
        let mut frame = animation.at(player.position).current;
        ui.spacing_mut().slider_width = 90.0;
        let slider = Slider::new(&mut frame, 0..=last)
            .custom_formatter(|frame, _| format!("{} / {}", frame + 1.0, last + 1));
        if ui.add(slider).changed() {
            player.playing = false;
            player.position = animation.start_of(frame);
        }
    });
    if ui
        .checkbox(&mut player.show_all_frames, "All frames")
        .changed()
    {
        *view = canvas::View::default();
    }
}

fn show_facts(ui: &mut Ui, preview: &Preview, status: Option<&str>) {
    let Ok((texture, _)) = &preview.content else {
        return;
    };
    egui::Grid::new("facts").num_columns(2).show(ui, |ui| {
        let mut fact = |name: &str, value: String| {
            ui.weak(name);
            ui.label(value);
            ui.end_row();
        };
        let (width, height) = texture.image.dimensions();
        fact("Image", format!("{width} × {height} pixels"));
        fact("File size", format_size(preview.file_size));
        if let Some(animation) = &texture.animation {
            let blended = if animation.interpolate {
                ", blended"
            } else {
                ""
            };
            fact(
                "Animation",
                format!(
                    "{} frames, {:.2} s{blended}",
                    animation.frames.len(),
                    animation.duration()
                ),
            );
            fact(
                "Frame",
                format!(
                    "{} × {} pixels",
                    animation.frame_width, animation.frame_height
                ),
            );
        }
        if let Some(status) = status {
            fact("Status", status.to_owned());
        }
    });

    // Replacing a file repeats its metadata problem among the warnings.
    if let Some(problem) = texture
        .problem
        .as_ref()
        .filter(|_| preview.warnings.is_empty())
    {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!("Metadata problem: {problem}"),
        );
    }
    if let Some(metadata) = &texture.metadata {
        ui.collapsing("Metadata (.mcmeta)", |ui| {
            ui.monospace(format!("{metadata:#}"));
        });
    }
}

fn format_size(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MiB", bytes as f64 / 1_048_576.0),
    }
}
