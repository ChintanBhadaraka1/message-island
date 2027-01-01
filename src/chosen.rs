//! The people and groups that the person wants to hear from. Their names are in a small text file, one on each line, which
//! can be changed by hand. Only names that the person has chosen go in there, never anything else from a message.

use crate::source::teams::{Kind, Message};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{fs, io};

/// More than this can't be a list of names that somebody wrote.
const MOST: u64 = 256 * 1024;
const HEAD: &str = "# Message Island: the people and groups that you want to hear from.
# Write one name on each line, as Teams shows it. Part of a name is enough: Ben also finds Ben Ito.
# In the island's menu, \"Messages from\" turns this on and off. Save this file, and it counts at once.
";
const END: &str = if cfg!(windows) { "\r\n" } else { "\n" };

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Chosen {
    /// Show only messages from the names below
    pub on: bool,
    /// The file as it is, with the person's own remarks
    text: String,
    names: Vec<Name>,
}

#[derive(Clone, Debug, PartialEq)]
struct Name {
    words: String,
    /// The whole name, for those without a letter or a number in them
    all: String,
}

/// The words of a name in small letters, with a space around each, so that only whole words are found in it.
fn words(name: &str) -> String {
    let name = name.to_lowercase();
    let words = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    words.fold(String::from(" "), |all, w| all + w + " ")
}

impl Name {
    /// None: a remark or an empty line
    fn read(line: &str) -> Option<Self> {
        let line = line.trim();
        let remark = line == "#" || line.starts_with("# ");
        (!line.is_empty() && !remark).then(|| Self { words: words(line), all: line.to_lowercase() })
    }
    fn is(&self, name: &str) -> bool {
        if self.words == " " { self.all == name.trim().to_lowercase() } else { words(name).contains(&self.words) }
    }
    fn fits(&self, m: &Message) -> bool {
        // Teams names a group without a name after its people: "Asha, Ben, +2". Such a group is not one of them.
        let group = |place: &str| if place.contains(',') { words(place) == self.words } else { self.is(place) };
        self.is(&m.who) || group(&m.place) || (m.kind != Kind::Message && self.is(&m.text)) // "Missed call", "Asha Rao"
    }
}

impl Chosen {
    pub fn new(text: String, on: bool) -> Self {
        let names = text.lines().filter_map(Name::read).collect();
        Self { on, text, names }
    }

    pub fn turned(self, on: bool) -> Self {
        Self { on, ..self }
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
    /// Without any name, everything is shown: an island that stays silent for ever would help nobody.
    pub fn active(&self) -> bool {
        self.on && !self.is_empty()
    }
    /// Whether the sender or the group is one of the chosen names.
    pub fn has(&self, m: &Message) -> bool {
        self.names.iter().any(|n| n.fits(m))
    }
    /// Whether the message may be shown.
    pub fn wants(&self, m: &Message) -> bool {
        !self.active() || self.has(m)
    }

    /// Chooses the group of a message, or its sender in a private chat. If it was chosen already, it no longer is.
    pub fn toggle(&mut self, m: &Message) {
        let mut text = if self.text.trim().is_empty() { HEAD.replace('\n', END) } else { self.text.clone() };
        if self.has(m) {
            let stays = |l: &&str| !Name::read(l).is_some_and(|n| n.fits(m));
            text = text.lines().filter(stays).map(|l| format!("{l}{END}")).collect();
        } else {
            if !text.ends_with('\n') {
                text += END;
            }
            // A name that looks like a remark would be read as one
            let name = m.chat().trim_start_matches(|c: char| c == '#' || c.is_whitespace());
            text = text + if name.is_empty() { m.chat() } else { name } + END;
        }
        *self = Self::new(text, self.on);
    }

    /// Writes a new file first and then swaps it in, as with the settings.
    pub fn save(&self, folder: &Path) -> io::Result<()> {
        fs::create_dir_all(folder)?;
        let fresh = folder.join("chosen.new");
        fs::write(&fresh, if self.text.is_empty() { HEAD.replace('\n', END) } else { self.text.clone() })?;
        fs::rename(fresh, file(folder))
    }
}

pub fn file(folder: &Path) -> PathBuf {
    folder.join("chosen.txt")
}

/// Changes whenever the file does. None: there is no file.
pub type Stamp = Option<(SystemTime, u64)>;
pub fn stamp(folder: &Path) -> Stamp {
    let about = fs::metadata(file(folder)).ok()?;
    Some((about.modified().unwrap_or(SystemTime::UNIX_EPOCH), about.len()))
}

/// The text of the file. An error means that there is one which can't be read right now.
pub fn read(folder: &Path) -> io::Result<String> {
    let file = file(folder);
    match fs::metadata(&file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
        Ok(about) if about.len() > MOST => return Err(io::Error::other("the list of names is too long")),
        _ => {}
    }
    Ok(decode(&fs::read(file)?))
}

/// Editors on Windows can also save text as "Unicode", which is UTF-16, or put a mark before it.
fn decode(bytes: &[u8]) -> String {
    let wide = |order: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|b| order(*b)).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into(),
        _ => String::from_utf8_lossy(bytes).into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(who: &str, place: &str, text: &str) -> Message {
        Message { who: who.into(), place: place.into(), text: text.into(), ..Default::default() }
    }
    fn only(names: &str) -> Chosen {
        Chosen::new(names.into(), true)
    }

    #[test]
    fn people_are_found_by_their_name() {
        let c = only("# a remark\n\n  asha RAO \nBen\n");
        for who in ["Asha Rao", "Asha Rao (External)", "ASHA  RAO", "Ben Ito", "ben"] {
            assert!(c.wants(&message(who, "", "x")), "{who}");
        }
        for who in ["Asha", "Asha Mehta", "Benjamin Ito", "Ruben", "Rao, Asha", "a remark", "", "Teams"] {
            assert!(!c.wants(&message(who, "", "x")), "{who}");
        }
        assert!(!c.wants(&message("Omar", "", "Ben said hi")), "a name in a message means nothing");
    }

    #[test]
    fn groups_are_found_whoever_writes() {
        let c = only("Launch plan\nAsha");
        assert!(c.wants(&message("Ben", "Launch plan", "x")) && c.wants(&message("Ben in Launch plan", "", "x")));
        assert!(c.wants(&message("Asha Rao", "Lunch", "x")), "a chosen person counts in every group");
        assert!(!c.wants(&message("Ben", "Launch", "x")) && !c.wants(&message("Ben", "", "Launch plan")));
        // A group that Teams names after its people
        assert!(!c.wants(&message("Ben", "Asha, Ben, +2", "x")));
        assert!(only("Asha, Ben, +2").wants(&message("Ben", "Asha, Ben, +2", "x")));
    }

    #[test]
    fn calls_can_have_the_name_in_the_second_line() {
        let c = only("Asha Rao");
        assert!(c.wants(&Message { kind: Kind::MissedCall, ..message("Missed call", "", "Asha Rao") }));
        assert!(c.wants(&Message { kind: Kind::Call, ..message("Asha Rao is calling you", "", "") }));
        assert!(!c.wants(&Message { kind: Kind::Call, ..message("Ben", "", "Incoming call") }));
    }

    #[test]
    fn every_script_works() {
        for name in ["नेहा शाह", "山田 太郎", "נועה לוי", "Ørsted Ångström", "👋🎉"] {
            assert!(only(name).wants(&message(name, "", "x")), "{name}");
            assert!(!only(name).wants(&message("Ben", "", "x")), "{name}");
        }
        assert!(!only("👋").wants(&message("👋 Team", "", "x")) && !only("👋").wants(&message("", "", "x")));
    }

    #[test]
    fn off_or_empty_shows_everything() {
        let m = message("Ben", "", "x");
        assert!(Chosen::new("Asha".into(), false).wants(&m));
        assert!(only("").wants(&m) && only("# nothing yet\n").wants(&m) && !only("#").active());
    }

    #[test]
    fn choosing_keeps_what_the_person_wrote() {
        let mut c = only("# mine\nBen");
        let group = message("Asha Rao", "#Launch", "x");
        c.toggle(&group);
        assert!(c.has(&group) && c.has(&message("Ben", "", "x")) && !c.has(&message("Asha Rao", "", "x")));
        assert!(c.text.starts_with("# mine\nBen"));
        c.toggle(&group);
        assert!(!c.has(&group) && c.has(&message("Ben", "", "x")) && c.text.starts_with("# mine"));
        let mut c = Chosen::default();
        c.toggle(&message("# ", "", "x"));
        c.toggle(&message("# Notes", "", "x"));
        assert!(c.has(&message("# Notes", "", "x")) && !c.on);
    }

    #[test]
    fn the_file_survives_a_restart_and_odd_editors() {
        let folder = std::env::temp_dir().join(format!("message-island-chosen-{}", std::process::id()));
        assert_eq!((read(&folder).unwrap().as_str(), stamp(&folder)), ("", None));
        Chosen::default().save(&folder).unwrap();
        assert!(only(&read(&folder).unwrap()).is_empty(), "the explanation is not a name");
        let (mut c, before) = (only(&read(&folder).unwrap()), stamp(&folder));
        c.toggle(&message("Neha Šah", "", "secret"));
        c.save(&folder).unwrap();
        assert!(stamp(&folder) != before);
        assert_eq!(only(&read(&folder).unwrap()), c);
        assert!(!c.text.contains("secret"));
        let utf16 =
            |order: fn(u16) -> [u8; 2]| "\u{feff}Neha Šah\r\n".encode_utf16().flat_map(order).collect::<Vec<u8>>();
        for bytes in [utf16(u16::to_le_bytes), utf16(u16::to_be_bytes), "\u{feff}Neha Šah".into()] {
            fs::write(file(&folder), bytes).unwrap();
            assert!(only(&read(&folder).unwrap()).has(&message("Neha Šah", "", "x")));
        }
        fs::write(file(&folder), [0xff, 0xfe, b'x']).unwrap();
        assert!(only(&read(&folder).unwrap()).is_empty());
        fs::write(file(&folder), vec![b'x'; MOST as usize + 1]).unwrap();
        assert!(read(&folder).is_err());
        fs::remove_dir_all(folder).unwrap();
    }
}
