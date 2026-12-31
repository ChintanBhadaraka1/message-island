//! Pictures of the interface with made-up messages, to check how it looks without a screen.

use crate::platform::headless::{Headless, Picture};
use crate::{Island, Outcome, Theme, view};
use slint::ComponentHandle;
use std::path::{Path, PathBuf};

pub struct Shot {
    pub file: PathBuf,
    pub view: String,
    pub scale: f32,
    pub dark: bool,
    pub backdrop: bool,
}

pub fn take(shot: &Shot) -> Outcome {
    let screen = Headless::install(shot.scale)?;
    let ui = Island::new()?;
    ui.global::<Theme>().set_dark(shot.dark);
    ui.show()?;
    view::connect(&ui);
    if shot.view != "pill" {
        return Err(format!("There is no view called {}", shot.view).into());
    }
    let room = ui.get_room();
    screen.resize(ui.get_want_w() + room * 2.0, ui.get_want_h() + room * 2.0);
    let mut picture = screen.picture();
    if shot.backdrop {
        picture.on_desktop(shot.dark);
    }
    picture.save(&shot.file)?;
    Ok(())
}

pub fn save_icon(file: &Path, size: u32) -> Outcome {
    Picture { width: size, height: size, rgba: crate::icon::draw(size, true) }.save(file)?;
    Ok(())
}
