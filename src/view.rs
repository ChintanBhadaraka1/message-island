//! Fills the interface.

use crate::{Island, glass};
use slint::ComponentHandle;

/// Connects the parts that Rust paints. Slint calls them again when a colour, the size or the scale changes.
pub fn connect(ui: &Island) {
    let weak = ui.as_weak();
    ui.on_paint_glass(move |width, height, x, y, w, h, radius, dark| {
        let px = weak.upgrade().map_or(1.0, |ui| ui.window().scale_factor());
        glass::paint(width.round() as u32, height.round() as u32, glass::Shape { x, y, w, h, radius }, dark, px)
    });
}
