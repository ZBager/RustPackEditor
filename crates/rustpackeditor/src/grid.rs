//! The grid of thumbnails in the middle.

use egui::{
    Align2, Color32, CornerRadius, FontId, Key, Modifiers, Rect, Response, Role, ScrollArea, Sense,
    Stroke, StrokeKind, TextStyle, Ui, Vec2, WidgetInfo, text::LayoutJob, vec2,
};

use crate::{
    canvas::fit,
    session::{Session, Show},
    thumbnails::Thumbnail,
};

const GAP: f32 = 6.0;
const PADDING: f32 = 6.0;
const LABEL_ROWS: usize = 2;

/// Marks textures that the pack is missing.
pub const MISSING: Color32 = Color32::from_rgb(230, 60, 60);

/// Marks textures that the game doesn't use.
pub const OUTDATED: Color32 = Color32::from_rgb(170, 110, 255);

pub fn show(ui: &mut Ui, session: &mut Session, thumbnail_side: f32) {
    let label_height = ui.text_style_height(&TextStyle::Small) * LABEL_ROWS as f32;
    let cell = vec2(
        thumbnail_side + 2.0 * PADDING,
        thumbnail_side + label_height + 3.0 * PADDING,
    );
    let width = ui.available_width() - ui.spacing().scroll.allocated_width();
    let columns = (((width + GAP) / (cell.x + GAP)) as usize).max(1);
    let rows = session.visible().len().div_ceil(columns);

    handle_keys(ui, session, columns);

    ui.spacing_mut().item_spacing = Vec2::splat(GAP);
    let mut scroll = ScrollArea::vertical()
        .id_salt(("grid", session.folder()))
        .auto_shrink(false);
    if std::mem::take(&mut session.reveal_selection)
        && let Some(position) = selected_position(session)
    {
        // Rows out of view don't exist as widgets, so the offset is calculated here.
        let row_top = (position / columns) as f32 * (cell.y + GAP);
        let state = egui::scroll_area::State::load(
            ui.ctx(),
            ui.make_persistent_id(("grid", session.folder())),
        );
        let top = state.map_or(0.0, |state| state.clamped_offset().y);
        let height = ui.available_height();
        if row_top < top {
            scroll = scroll.vertical_scroll_offset(row_top);
        } else if row_top + cell.y > top + height {
            scroll = scroll.vertical_scroll_offset(row_top + cell.y - height);
        }
    }

    session.begin_frame();
    let mut clicked = None;
    scroll.show_rows(ui, cell.y, rows, |ui, visible_rows| {
        for row in visible_rows {
            ui.horizontal(|ui| {
                let end = ((row + 1) * columns).min(session.visible().len());
                for position in row * columns..end {
                    if show_cell(ui, session, position, cell, thumbnail_side).clicked() {
                        clicked = Some(position);
                    }
                }
            });
        }
    });
    if let Some(position) = clicked {
        select(ui, session, position);
    }
}

fn show_cell(
    ui: &mut Ui,
    session: &mut Session,
    position: usize,
    size: Vec2,
    side: f32,
) -> Response {
    let path = session.visible()[position].clone();
    let selected = session.selected() == Some(&path);
    let modified = session.pack.is_modified(&path);
    let mark = if session.is_missing(&path) {
        Some((MISSING, "missing", "Missing from this pack"))
    } else if session.show() != Show::InPack && session.is_outdated(&path) {
        Some((
            OUTDATED,
            "outdated",
            "The game doesn't use a texture with this name",
        ))
    } else {
        None
    };
    let name = file_stem(&path);
    let spoken_name = match mark {
        Some((_, state, _)) => format!("{name} ({state})"),
        None => name.to_owned(),
    };

    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, &spoken_name));

    let visuals = ui.style().interact_selectable(&response, selected);
    if selected || response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), visuals.weak_bg_fill);
    }

    let frame = Rect::from_min_size(rect.min + Vec2::splat(PADDING), Vec2::splat(side));
    if let Some((color, ..)) = mark {
        let background = color.gamma_multiply(0.35);
        ui.painter().rect_filled(frame.expand(3.0), 3.0, background);
    }
    let weak = ui.visuals().weak_text_color();
    let painter = ui.painter().clone();
    let placeholder = |text: &str| {
        painter.text(
            frame.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(14.0),
            weak,
        );
    };
    match session.thumbnail(ui.ctx(), &path) {
        Thumbnail::Ready(texture) => {
            let size = texture.resolution_vec2();
            let image = Rect::from_center_size(frame.center(), size * fit(size, frame.size()));
            let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            painter.image(texture.id(), image, uv, Color32::WHITE);
        }
        Thumbnail::Loading => placeholder("…"),
        Thumbnail::Broken => placeholder("unreadable"),
    }

    if let Some((color, ..)) = mark {
        // Drawn over the texture, so that it is visible around images that fill the frame.
        let stroke = Stroke::new(2.0, color);
        ui.painter()
            .rect_stroke(frame.expand(3.0), 3.0, stroke, StrokeKind::Inside);
    }

    // Many names only differ at the end, so they get a second line before they are cut off.
    let mut label = LayoutJob::simple(
        name.to_owned(),
        TextStyle::Small.resolve(ui.style()),
        Color32::PLACEHOLDER,
        side + PADDING,
    );
    label.wrap.max_rows = LABEL_ROWS;
    label.wrap.break_anywhere = true;
    let text = ui.painter().layout_job(label);
    let text_pos = egui::pos2(
        rect.center().x - text.size().x / 2.0,
        frame.bottom() + PADDING,
    );
    let text_color = if modified {
        ui.visuals().warn_fg_color
    } else if let Some((color, ..)) = mark.filter(|_| !selected) {
        color
    } else {
        visuals.text_color()
    };
    ui.painter().galley(text_pos, text, text_color);
    if modified {
        ui.painter()
            .circle_filled(frame.right_top(), 4.0, ui.visuals().warn_fg_color);
    }

    response.on_hover_text(match mark {
        Some((_, _, explanation)) => format!("{path}\n{explanation}"),
        None => path,
    })
}

fn handle_keys(ui: &Ui, session: &mut Session, columns: usize) {
    let count = session.visible().len();
    if count == 0 || ui.ctx().text_edit_focused() {
        return;
    }
    let pressed = |key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
    let steps = [
        (Key::ArrowLeft, -1),
        (Key::ArrowRight, 1),
        (Key::ArrowUp, -(columns as isize)),
        (Key::ArrowDown, columns as isize),
    ];
    for (key, step) in steps {
        if pressed(key) {
            let target = match selected_position(session) {
                Some(position) => position.checked_add_signed(step).filter(|new| *new < count),
                None => Some(0),
            };
            if let Some(target) = target {
                select(ui, session, target);
            }
        }
    }
}

fn select(ui: &Ui, session: &mut Session, position: usize) {
    let path = session.visible()[position].clone();
    session.select(ui.ctx(), &path);
}

fn selected_position(session: &Session) -> Option<usize> {
    let selected = session.selected()?;
    session
        .visible()
        .binary_search_by(|path| path.as_str().cmp(selected))
        .ok()
}

pub fn file_stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".png").unwrap_or(name)
}
