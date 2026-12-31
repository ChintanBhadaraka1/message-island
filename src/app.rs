//! Puts the parts together.

use crate::platform::{Desktop, Stage};
use crate::{Island, view};
use slint::ComponentHandle;

pub fn run() -> crate::Outcome {
    let desktop = Desktop::install()?;
    let ui = Island::new()?;
    view::connect(&ui);
    ui.show()?;
    let room = ui.get_room();
    let (width, height) = (ui.get_want_w() + room * 2.0, ui.get_want_h() + room * 2.0);
    desktop.set_stage(Stage { width, height, room, ..Default::default() });
    desktop.set_visible(true);
    slint::run_event_loop_until_quit()?;
    Ok(())
}
