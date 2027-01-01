//! What is kept over a restart: one small file with a line for each choice. No message ever goes in there. A missing or
//! damaged file means the usual settings.

use crate::platform::{self, Horizontal, Vertical};
use std::path::{Path, PathBuf};
use std::{fs, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Look {
    #[default]
    System,
    Dark,
    Light,
}

/// How much of a message can be seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Show {
    #[default]
    All,
    /// "New message from Asha"
    Sender,
    /// "New message"
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Pause {
    #[default]
    No,
    /// Until this time, in milliseconds since 1970
    Until(i64),
    /// Until the person resumes
    Always,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub v: Vertical,
    pub h: Horizontal,
    /// On the screen with the pointer, instead of the main screen
    pub follow: bool,
    pub look: Look,
    pub show: Show,
    /// How long a card stays, in seconds
    pub hold: u32,
    /// Keep the small pill when nothing is unread
    pub rest: bool,
    /// Leave the island out of screenshots and shared screens
    pub private: bool,
    /// Take Teams' own notification away after the card was shown (Windows only)
    pub tidy: bool,
    pub shortcuts: bool,
    /// Show only the people and groups in the list of `chosen.rs`
    pub only: bool,
    pub pause: Pause,
    /// The setup view was finished
    pub ready: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            v: Vertical::Top,
            h: Horizontal::Center,
            follow: false,
            look: Look::System,
            show: Show::All,
            hold: 6,
            rest: false,
            private: true,
            tidy: false,
            shortcuts: true,
            only: false,
            pause: Pause::No,
            ready: false,
        }
    }
}

/// Choices with their names in the file and in the menu.
pub const POSITIONS: [(&str, &str); 6] = [
    ("top-center", "Top centre"),
    ("top-left", "Top left"),
    ("top-right", "Top right"),
    ("bottom-center", "Bottom centre"),
    ("bottom-left", "Bottom left"),
    ("bottom-right", "Bottom right"),
];
pub const LOOKS: [(Look, &str, &str); 3] = [
    (Look::System, "system", if cfg!(windows) { "Same as Windows" } else { "Same as the system" }),
    (Look::Dark, "dark", "Dark"),
    (Look::Light, "light", "Light"),
];
pub const SHOWS: [(Show, &str, &str); 3] = [
    (Show::All, "all", "Sender and text"),
    (Show::Sender, "sender", "Only the sender"),
    (Show::Nothing, "nothing", "Neither"),
];
pub const HOLDS: [(u32, &str); 4] = [(4, "4 seconds"), (6, "6 seconds"), (10, "10 seconds"), (20, "20 seconds")];
pub const SCREENS: [(bool, &str, &str); 2] =
    [(false, "main", "Main screen"), (true, "pointer", "Screen with the pointer")];

/// The folder for the settings. `ISLAND_PROFILE` chooses another one, for tests.
pub fn folder() -> PathBuf {
    if let Some(own) = std::env::var_os("ISLAND_PROFILE").filter(|p| !p.is_empty()) {
        return own.into();
    }
    platform::config_folder().join("message-island")
}
fn file(folder: &Path) -> PathBuf {
    folder.join("settings.txt")
}

impl Settings {
    pub fn position(&self) -> &'static str {
        POSITIONS.iter().map(|p| p.0).find(|p| platform::position(p) == Some((self.v, self.h))).unwrap_or("top-center")
    }

    pub fn load(folder: &Path) -> Self {
        Self::read(&fs::read_to_string(file(folder)).unwrap_or_default())
    }

    fn read(text: &str) -> Self {
        let mut s = Self::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let value = value.trim();
            let switch = |old: bool| match value {
                "on" => true,
                "off" => false,
                _ => old,
            };
            match key.trim() {
                "position" => (s.v, s.h) = platform::position(value).unwrap_or((s.v, s.h)),
                "screen" => s.follow = SCREENS.iter().find(|c| c.1 == value).map_or(s.follow, |c| c.0),
                "theme" => s.look = LOOKS.iter().find(|c| c.1 == value).map_or(s.look, |c| c.0),
                "show" => s.show = SHOWS.iter().find(|c| c.1 == value).map_or(s.show, |c| c.0),
                "seconds" => s.hold = value.parse().ok().filter(|v| HOLDS.iter().any(|h| h.0 == *v)).unwrap_or(s.hold),
                "always-visible" => s.rest = switch(s.rest),
                "private" => s.private = switch(s.private),
                "tidy" => s.tidy = switch(s.tidy),
                "shortcuts" => s.shortcuts = switch(s.shortcuts),
                "only-chosen" => s.only = switch(s.only),
                "ready" => s.ready = switch(s.ready),
                "pause" => {
                    s.pause = match value {
                        "always" => Pause::Always,
                        _ => value.parse().map_or(Pause::No, Pause::Until),
                    }
                }
                _ => {} // from a newer version, perhaps
            }
        }
        s
    }

    fn write(&self) -> String {
        let switch = |on: bool| if on { "on" } else { "off" };
        let pause = match self.pause {
            Pause::No => "no".into(),
            Pause::Always => "always".into(),
            Pause::Until(t) => t.to_string(),
        };
        let lines = [
            ("position", self.position()),
            ("screen", SCREENS.iter().find(|c| c.0 == self.follow).map_or("", |c| c.1)),
            ("theme", LOOKS.iter().find(|c| c.0 == self.look).map_or("", |c| c.1)),
            ("show", SHOWS.iter().find(|c| c.0 == self.show).map_or("", |c| c.1)),
            ("seconds", &self.hold.to_string()),
            ("always-visible", switch(self.rest)),
            ("private", switch(self.private)),
            ("tidy", switch(self.tidy)),
            ("shortcuts", switch(self.shortcuts)),
            ("only-chosen", switch(self.only)),
            ("pause", &pause),
            ("ready", switch(self.ready)),
        ];
        lines.map(|(key, value)| format!("{key} = {value}\n")).concat()
    }

    /// Writes a new file first and then swaps it in, so a crash never leaves half a file.
    pub fn save(&self, folder: &Path) -> io::Result<()> {
        fs::create_dir_all(folder)?;
        let fresh = folder.join("settings.new");
        fs::write(&fresh, self.write())?;
        fs::rename(fresh, file(folder))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_survives_a_restart() {
        let folder = std::env::temp_dir().join(format!("message-island-test-{}", std::process::id()));
        assert_eq!(Settings::load(&folder), Settings::default());
        let s = Settings {
            v: Vertical::Bottom,
            h: Horizontal::Right,
            follow: true,
            look: Look::Light,
            show: Show::Sender,
            hold: 10,
            rest: true,
            private: false,
            tidy: true,
            shortcuts: false,
            only: true,
            pause: Pause::Until(1_800_000_000_000),
            ready: true,
        };
        s.save(&folder).unwrap();
        s.save(&folder).unwrap(); // over an existing file
        assert_eq!(Settings::load(&folder), s);
        fs::write(file(&folder), [0xff, 0xfe, b'x']).unwrap();
        assert_eq!(Settings::load(&folder), Settings::default());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn odd_values_fall_back_to_the_usual_ones() {
        let odd = "position = middle\nscreen=\ntheme = pink\nseconds = 99999999999\nprivate = maybe\npause = x\nnew = 1\n===\n";
        assert_eq!(Settings::read(odd), Settings::default());
        assert_eq!(Settings::read("pause = always").pause, Pause::Always);
        for p in POSITIONS {
            assert_eq!(Settings::read(&format!("position = {}", p.0)).position(), p.0);
        }
    }
}
