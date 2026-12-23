//! A view of an image that can be zoomed and moved.

use egui::{Color32, Painter, Rect, Sense, Ui, Vec2, vec2};

const MAX_ZOOM: f32 = 128.0;
const MARGIN: f32 = 12.0;
const CHECKER_SIDE: f32 = 8.0;

#[derive(Default)]
pub struct View {
    /// Screen points per image pixel. `None` fits the image into the available space.
    zoom: Option<f32>,
    /// How far the image has been moved from the centre.
    offset: Vec2,
}

/// Shows an image of `size` pixels. `paint` draws it into the given rectangle.
/// Returns the zoom that was used.
pub fn show(
    ui: &mut Ui,
    view: &mut View,
    size: Vec2,
    height: f32,
    paint: impl FnOnce(&Painter, Rect),
) -> f32 {
    let (area, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
    if response.double_clicked() {
        *view = View::default();
    }
    let fit = fit(size, area.size() - Vec2::splat(2.0 * MARGIN));
    let mut zoom = view.zoom.unwrap_or(fit);
    if response.dragged() {
        view.offset += response.drag_delta();
    }
    if let Some(pointer) = response.hover_pos() {
        let factor =
            ui.input(|input| (input.smooth_scroll_delta().y * 0.005).exp() * input.zoom_delta());
        if factor != 1.0 {
            let new = (zoom * factor).clamp(fit.min(1.0), MAX_ZOOM);
            // Keeps the point under the cursor in place.
            let from_centre = pointer - (area.center() + view.offset);
            view.offset += from_centre * (1.0 - new / zoom);
            view.zoom = Some(new);
            zoom = new;
        }
    }

    let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    painter.rect_filled(area, 4.0, ui.visuals().extreme_bg_color);
    let image = Rect::from_center_size(area.center() + view.offset, size * zoom);
    checkerboard(&painter, image.intersect(area), image.min.to_vec2());
    paint(&painter, image);
    response.on_hover_text_at_pointer("Scroll to zoom, drag to move, double-click to fit");
    zoom
}

/// The largest zoom at which an image fits. Enlarged images use whole numbers, so that all
/// pixels are the same size.
pub fn fit(size: Vec2, available: Vec2) -> f32 {
    let zoom = (available / size).min_elem();
    if zoom >= 1.0 {
        zoom.floor().min(MAX_ZOOM)
    } else {
        zoom.max(0.01)
    }
}

/// Fills `area` with a pattern that shows where an image is transparent.
fn checkerboard(painter: &Painter, area: Rect, origin: Vec2) {
    if !area.is_positive() {
        return;
    }
    painter.rect_filled(area, 0.0, Color32::from_gray(90));
    let first = ((area.min - origin) / CHECKER_SIDE).to_vec2().floor();
    let last = ((area.max - origin) / CHECKER_SIDE).to_vec2().ceil();
    for y in first.y as i32..last.y as i32 {
        for x in first.x as i32..last.x as i32 {
            if (x + y) % 2 == 0 {
                let min = (origin + vec2(x as f32, y as f32) * CHECKER_SIDE).to_pos2();
                let square = Rect::from_min_size(min, Vec2::splat(CHECKER_SIDE));
                painter.rect_filled(square.intersect(area), 0.0, Color32::from_gray(115));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_uses_whole_numbers_when_enlarging() {
        assert_eq!(fit(vec2(16.0, 16.0), vec2(300.0, 200.0)), 12.0);
        assert_eq!(fit(vec2(400.0, 100.0), vec2(200.0, 200.0)), 0.5);
    }
}
