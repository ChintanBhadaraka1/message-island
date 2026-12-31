//! Everything that differs between systems: the window, its place, the event loop, the tray, and so on.
//!
//! The window is a small shell of our own around Slint's software renderer (`desktop.rs`). It moves, resizes and paints
//! in one step, so the island never jumps while it grows, and it lets clicks through outside the island.

pub mod headless;
pub mod single;

mod desktop;
pub use desktop::Desktop;

#[cfg(target_os = "linux")]
#[path = "linux_bus.rs"]
mod bus;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;

#[cfg(windows)]
pub use system::wide;
pub use system::{
    bring_teams, config_folder, dark, minutes_today, open_page, open_permission, reduced_motion, set_starts_at_login,
    starts_at_login,
};

/// Something that happened outside the island.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// An entry of the menu, by its number.
    Menu(u32),
    /// The tray icon was clicked, or Ctrl+Alt+M was pressed.
    OpenList,
    /// Ctrl+Alt+Shift+M
    PauseOrResume,
    /// A full-screen app opened, closed, or came to the front. macOS takes care of that itself.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Screen,
    /// The PC is awake again.
    Woke,
    /// The app was opened a second time.
    OpenedAgain,
    /// The system's theme, accent colour or movement setting changed.
    Theme,
}

/// One entry of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Entry {
        id: u32,
        label: String,
        keys: &'static str,
    },
    Tick {
        id: u32,
        label: String,
        on: bool,
    },
    /// A list in which one entry is chosen.
    Choice {
        label: String,
        options: Vec<(u32, String, bool)>,
    },
    Line,
}

/// The corner or edge of the screen that the island is attached to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Vertical {
    #[default]
    Top,
    Bottom,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Horizontal {
    Left,
    #[default]
    Center,
    Right,
}

/// Reads a position as it is saved in the settings, such as `top-center`.
pub fn position(name: &str) -> Option<(Vertical, Horizontal)> {
    let (v, h) = name.split_once('-')?;
    let v = match v {
        "top" => Vertical::Top,
        "bottom" => Vertical::Bottom,
        _ => return None,
    };
    let h = match h {
        "left" => Horizontal::Left,
        "center" => Horizontal::Center,
        "right" => Horizontal::Right,
        _ => return None,
    };
    Some((v, h))
}

/// Where the window goes, in logical pixels. The window is the island plus `room` on every side for its shadow.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Stage {
    pub width: f32,
    pub height: f32,
    pub room: f32,
    pub v: Vertical,
    pub h: Horizontal,
}

/// Space between the island and the edge of the screen.
const EDGE_X: f32 = 12.0;
const EDGE_Y: f32 = 8.0;

/// A rectangle in real pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Stage {
    /// The window's rectangle on a screen with this free area and scale.
    pub fn place(&self, free: Area, scale: f32) -> Area {
        let px = |v: f32| (v * scale).round() as i32;
        // An even width keeps the island in exactly the same place while it grows from its middle.
        let width = (px(self.width).max(2) + 1) & !1;
        let height = px(self.height).max(1);
        let x = match self.h {
            Horizontal::Left => free.x + px(EDGE_X - self.room),
            Horizontal::Center => free.x + (free.width - width) / 2,
            Horizontal::Right => free.x + free.width - width - px(EDGE_X - self.room),
        };
        let y = match self.v {
            Vertical::Top => free.y + px(EDGE_Y - self.room),
            Vertical::Bottom => free.y + free.height - height - px(EDGE_Y - self.room),
        };
        Area { x, y, width, height }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FREE: Area = Area { x: 0, y: 0, width: 1920, height: 1040 };

    #[test]
    fn the_island_keeps_its_distance_from_the_edge() {
        let s = Stage { width: 144.0, height: 78.0, room: 22.0, ..Default::default() };
        assert_eq!(s.place(FREE, 1.0), Area { x: 888, y: -14, width: 144, height: 78 });
        let s = Stage { v: Vertical::Bottom, h: Horizontal::Right, ..s };
        let a = s.place(FREE, 1.0);
        assert_eq!((a.x + a.width - 22, a.y + a.height - 22), (1920 - 12, 1040 - 8));
    }

    #[test]
    fn positions_are_read() {
        assert_eq!(position("top-center"), Some((Vertical::Top, Horizontal::Center)));
        assert_eq!(position("bottom-left"), Some((Vertical::Bottom, Horizontal::Left)));
        assert_eq!(position("middle"), None);
    }

    #[test]
    fn growing_does_not_move_the_middle() {
        for scale in [1.0, 1.25, 1.5, 2.25] {
            let middle = |w: f32| {
                let a = Stage { width: w, height: 80.0, room: 22.0, ..Default::default() }.place(FREE, scale);
                a.x * 2 + a.width
            };
            assert!((100..400).all(|w| middle(w as f32) == middle(100.0)));
        }
    }
}
