//! Turns messages into what the interface shows. No rules about what is new or read in here; those are in `feed.rs`.

use crate::feed::{Card, Entry, Feed, short};
use crate::platform::Item;
use crate::settings::Show;
use crate::source::Access;
use crate::source::teams::{Kind, Message};
use crate::{CardData, Island, MenuRow, Paint, PillData, Row, SetupData, Theme, glass, paint};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::time::Duration;

/// How long the island takes to reach a new size. Afterwards the window can shrink to it.
pub const SETTLE: Duration = Duration::from_millis(440);

/// Connects the parts that Rust paints. Slint calls them again when a colour, the size or the scale changes.
pub fn connect(ui: &Island) {
    if cfg!(windows) {
        ui.global::<Theme>().set_font("Segoe UI".into());
    }
    let paint = ui.global::<Paint>();
    let weak = ui.as_weak();
    let scale = move || weak.upgrade().map_or(1.0, |ui| ui.window().scale_factor());
    let px = scale.clone();
    paint.on_glass(move |width, height, x, y, w, h, radius, dark| {
        glass::paint(width.round() as u32, height.round() as u32, glass::Shape { x, y, w, h, radius }, dark, px())
    });
    paint.on_sign(move |name, color, size| paint::sign(&name, color, size, scale()));
}

/// Changes only the rows that are different. With a new list the interface would make every row again, and the one under
/// the pointer would no longer know that it's pointed at.
fn update<T: Clone + PartialEq + 'static>(old: ModelRc<T>, new: Vec<T>, set: impl FnOnce(ModelRc<T>)) {
    let Some(rows) = old.as_any().downcast_ref::<VecModel<T>>() else {
        return set(ModelRc::new(VecModel::from(new)));
    };
    while rows.row_count() > new.len() {
        rows.remove(rows.row_count() - 1);
    }
    for (i, row) in new.into_iter().enumerate() {
        match rows.row_data(i) {
            Some(r) if r == row => {}
            Some(_) => rows.set_row_data(i, row),
            None => rows.push(row),
        }
    }
}

/// Starts a movement from its first value to its last.
fn run(ui: &Island, first: impl Fn(&Island), last: impl Fn(&Island)) {
    ui.set_moving(false);
    first(ui);
    ui.set_moving(!ui.global::<Theme>().get_calm());
    last(ui);
}
/// The text on the card has changed while it was on.
pub fn nudge(ui: &Island) {
    run(ui, |ui| ui.set_arrive(0.0), |ui| ui.set_arrive(1.0));
}
/// The app was opened again: show where the island is.
pub fn hop(ui: &Island) {
    run(ui, |ui| ui.set_hello(0.0), |ui| ui.set_hello(1.0));
}

// ---- Words

/// "now", "5 min", "3 h" or "2 d"
pub fn ago(time: i64, now: i64) -> String {
    match (now - time).max(0) / 60_000 {
        0 => "now".into(),
        m @ 1..=59 => format!("{m} min"),
        m @ 60..=1439 => format!("{} h", m / 60),
        m => format!("{} d", m / 1440),
    }
}

/// Up to two letters for the round picture. Empty for names without a word, such as phone numbers.
fn initials(name: &str) -> String {
    let name = name.split(['(', '|']).next().unwrap_or("");
    let words = name.split(|c: char| c.is_whitespace() || ",/".contains(c));
    let mut letters = words.filter_map(|w| w.chars().next().filter(|c| c.is_alphabetic()));
    let Some(first) = letters.next() else { return String::new() };
    let wide = |c: char| ('\u{1100}'..='\u{11ff}').contains(&c) || c >= '\u{2e80}';
    let last = letters.next_back().filter(|_| !wide(first));
    // One letter each for scripts whose letters join up, where two of them would look like a wrong word
    let joined = ('\u{590}'..='\u{e7f}').contains(&first);
    first.to_uppercase().chain(last.filter(|_| !joined).into_iter().flat_map(char::to_uppercase)).collect()
}

/// Always the same colour for the same name.
fn tone(name: &str) -> i32 {
    (name.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32) >> 3) as i32 % 8
}

/// Whether a text runs from right to left, by its first letter with a direction.
fn rtl(text: &str) -> bool {
    let right = |c: &char| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}');
    text.chars().find(|c| c.is_alphabetic()).is_some_and(|c| right(&c))
}

fn number(kind: Kind) -> i32 {
    match kind {
        Kind::Message => 0,
        Kind::Call => 1,
        Kind::MissedCall => 2,
        Kind::Meeting => 3,
    }
}
fn notice(kind: Kind) -> &'static str {
    match kind {
        Kind::Message => "New message",
        Kind::Call => "Incoming call",
        Kind::MissedCall => "Missed call",
        Kind::Meeting => "Meeting",
    }
}

/// A message as it may be shown.
fn data(m: &Message, show: Show, now: i64) -> CardData {
    let time = ago(m.time, now).into();
    let kind = number(m.kind);
    match show {
        Show::All => CardData {
            kind,
            who: m.who.as_str().into(),
            place: m.place.as_str().into(),
            text: if m.text.is_empty() && m.kind == Kind::Message { "Sent something without text" } else { &m.text }
                .into(),
            quiet: m.text.is_empty(),
            time,
            initials: initials(&m.who).into(),
            tone: tone(&m.who),
            rtl_who: rtl(&m.who),
            rtl_text: rtl(&m.text),
            ..Default::default()
        },
        Show::Sender => CardData {
            kind,
            who: m.who.as_str().into(),
            text: notice(m.kind).into(),
            quiet: true,
            time,
            initials: initials(&m.who).into(),
            tone: tone(&m.who),
            ..Default::default()
        },
        Show::Nothing => CardData { kind, who: notice(m.kind).into(), time, tone: 0, ..Default::default() },
    }
}

pub fn show_card(ui: &Island, card: &Card, show: Show, now: i64) {
    ui.set_card(match card {
        Card::One { message, count } => {
            let more = if *count > 1 { short(*count) } else { String::new() };
            CardData { more: more.into(), ..data(message, show, now) }
        }
        Card::Many { messages, chats } => CardData {
            who: format!("{messages} new messages").into(),
            text: format!("From {chats} conversations").into(),
            quiet: true,
            time: "now".into(),
            ..Default::default()
        },
    });
}

pub fn show_list(ui: &Island, feed: &Feed, show: Show, now: i64) {
    let row = |e: &Entry| {
        let chosen = feed.chosen().has(&e.message);
        Row {
            id: e.message.id.as_str().into(),
            card: data(&e.message, show, now),
            unread: !e.read,
            chosen,
            // The title of a call or a meeting need not be the name of somebody
            choosable: chosen || e.message.kind == Kind::Message,
        }
    };
    ui.set_only(feed.chosen().on);
    ui.set_choosing(feed.chosen().active());
    update(ui.get_rows(), feed.entries().map(row).collect(), |m| ui.set_rows(m));
    ui.set_unread(if feed.unread() > 0 { short(feed.unread()).into() } else { SharedString::new() });
}

pub fn show_pill(ui: &Island, feed: &Feed, show: Show, paused: bool, trouble: bool) {
    let last = feed.entries().find(|e| !e.read).filter(|_| show != Show::Nothing);
    let who = last.map_or("", |e| &e.message.who);
    ui.set_pill(PillData {
        count: if feed.unread() > 0 { short(feed.unread()).into() } else { SharedString::new() },
        initials: initials(who).into(),
        tone: if who.is_empty() { 0 } else { tone(who) },
        paused,
        trouble,
    });
}

pub fn show_setup(ui: &Island, access: Option<Access>, key: &str, login: bool) {
    let (title, text, button) = match access {
        Some(Access::Allowed) => ("Reading notifications works", ALLOWED, ""),
        Some(Access::Denied) => ("Let Message Island see notifications", DENIED, BUTTON),
        Some(Access::Broken) => ("Notifications can’t be read right now", BROKEN, ""),
        None => ("Checking the notifications", "This takes a moment.", ""),
    };
    ui.set_setup(SetupData {
        access: match access {
            Some(Access::Allowed) => 0,
            Some(Access::Denied) => 1,
            Some(Access::Broken) => 2,
            None => 3,
        },
        access_title: title.into(),
        access_text: text.into(),
        access_button: button.into(),
        style_title: STYLE_TITLE.into(),
        style_text: STYLE.into(),
        where_text: WHERE.into(),
        login_text: LOGIN.into(),
        login,
        keys_text: if key.is_empty() { "".into() } else { format!("{key} opens the last messages.").into() },
    });
}

const ALLOWED: &str =
    "It only keeps those from Teams. They stay in this computer’s memory and are never saved or sent.";
#[cfg(windows)]
mod words {
    pub const DENIED: &str = "The Teams app works without this. For Teams from Edge or Chrome, turn on Notification access in Windows’ settings, and below it the switch for desktop apps.";
    pub const BUTTON: &str = "Open Windows’ settings";
    pub const BROKEN: &str = "Windows doesn’t answer. The app keeps trying. If this stays, restart the computer.";
    pub const STYLE: &str = "In Teams, open Settings > Notifications and activity, and keep the banners on. The island reads the small banner that Teams shows in a corner.";
    pub const WHERE: &str =
        "The island comes when a message arrives. Its icon is next to the clock, maybe behind the small arrow.";
}
#[cfg(target_os = "macos")]
mod words {
    pub const DENIED: &str = "In System Settings > Privacy & Security > Accessibility, turn on Message Island. If it is on already, for example after an update, remove it with the minus button and add it again. The app only looks at Teams’ banners.";
    pub const BUTTON: &str = "Open System Settings";
    pub const BROKEN: &str = "Notification Centre doesn’t answer. The app keeps trying.";
    pub const STYLE: &str = "In Teams, open Settings > Notifications. If it offers a style, choose Mac and not Teams built-in. In System Settings > Notifications, allow Teams and choose Banners or Alerts.";
    pub const WHERE: &str =
        "Move the app to Applications first. The island comes when a message arrives, and its icon is in the menu bar.";
}
#[cfg(target_os = "linux")]
mod words {
    pub const DENIED: &str = "";
    pub const BUTTON: &str = "";
    pub const BROKEN: &str = "The desktop’s message bus (D-Bus) can’t be followed. The app keeps trying.";
    pub const STYLE: &str = "Use Teams in Edge or Chrome, or Teams for Linux, and allow its notifications. Firefox doesn’t say which website a notification is from, so that can’t work.";
    pub const WHERE: &str = "The island comes when a message arrives. A right click on it opens the menu.";
}
use words::*;

const STYLE_TITLE: &str =
    if cfg!(windows) { "Keep Teams’ banners on" } else { "Let Teams use the system’s notifications" };

/// The name of the choice to start with the system
pub const LOGIN: &str = if cfg!(windows) { "Start with Windows" } else { "Start when I log in" };

/// The menu inside the island.
pub fn show_menu(ui: &Island, items: &[Item]) {
    let row = |id: u32, label: &str, value: &str| MenuRow { id: id as i32, label: label.into(), value: value.into() };
    let rows = items.iter().map(|i| match i {
        Item::Line => row(0, "", ""),
        Item::Entry { id, label, .. } => row(*id, label, ""),
        Item::Tick { id, label, on } => row(*id, label, if *on { "On" } else { "Off" }),
        Item::Choice { label, options } => {
            let now = options.iter().position(|o| o.2).unwrap_or(0);
            let next = options[(now + 1) % options.len()].0;
            row(next, label, &options[now].1)
        }
    });
    update(ui.get_menu_rows(), rows.collect(), |m| ui.set_menu_rows(m));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_change_in_place() {
        let list = std::cell::RefCell::new(ModelRc::<i32>::default());
        let to = |new: Vec<i32>| {
            let old = list.borrow().clone();
            update(old, new.clone(), |m| *list.borrow_mut() = m);
            assert_eq!(list.borrow().iter().collect::<Vec<_>>(), new);
        };
        to(vec![1, 2, 3]);
        let first = list.borrow().clone();
        to(vec![4, 2]);
        to(vec![]);
        to(vec![5, 6, 7, 8]);
        assert!(*list.borrow() == first, "it's still the same list");
    }

    #[test]
    fn times_are_short() {
        let min = 60_000;
        for (age, text) in [(-5, "now"), (0, "now"), (59_999, "now"), (min, "1 min"), (59 * min, "59 min")] {
            assert_eq!(ago(0, age), text);
        }
        assert_eq!((ago(0, 90 * min).as_str(), ago(0, 3000 * min).as_str()), ("1 h", "2 d"));
    }

    #[test]
    fn initials_suit_the_script() {
        for (name, letters) in [
            ("Asha Rao", "AR"),
            ("ben", "B"),
            ("Anna Maria van Dijk", "AD"),
            ("Rao, Asha (External)", "RA"),
            ("+91 98765", ""),
            ("", ""),
            ("मीरा शाह", "म"),
            ("שרה לוי", "ש"),
            ("山田 太郎", "山"),
            ("👋 Team", "T"),
        ] {
            assert_eq!(initials(name).as_str(), letters, "{name}");
        }
        assert!((0..8).contains(&tone("Asha")) && (0..8).contains(&tone("")));
        assert_eq!(tone("Asha Rao"), tone("Asha Rao"));
    }

    #[test]
    fn direction_follows_the_first_letter() {
        assert!(rtl("שלום Asha") && rtl("123 مرحبا") && !rtl("Hello שלום") && !rtl("") && !rtl("123"));
    }

    #[test]
    fn hidden_texts_stay_hidden() {
        let m = Message { who: "Asha Rao".into(), place: "Launch".into(), text: "secret".into(), ..Default::default() };
        let d = data(&m, Show::Sender, 0);
        assert_eq!((d.who.as_str(), d.place.as_str(), d.text.as_str()), ("Asha Rao", "", "New message"));
        let d = data(&m, Show::Nothing, 0);
        assert_eq!((d.who.as_str(), d.place.as_str(), d.text.as_str()), ("New message", "", ""));
        assert_eq!((d.initials.as_str(), d.tone), ("", 0));
    }
}
