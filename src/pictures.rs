//! Pictures of the interface with made-up messages, to check how it looks without a screen.

use crate::chosen::Chosen;
use crate::feed::{Card, Feed};
use crate::platform::Item;
use crate::platform::headless::{Headless, Picture};
use crate::settings::Show;
use crate::source::Access;
use crate::source::teams::{Kind, Message};
use crate::{Island, Outcome, Theme, View, view};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct Shot {
    pub file: PathBuf,
    pub view: String,
    pub scale: f32,
    pub dark: bool,
    pub backdrop: bool,
    pub hover: bool,
}

const NOW: i64 = 1_800_000_000_000;

fn message(kind: Kind, minutes: i64, who: &str, place: &str, text: &str) -> Message {
    Message {
        id: format!("{who}{minutes}"),
        time: NOW - minutes * 60_000,
        kind,
        who: who.into(),
        place: place.into(),
        text: text.into(),
        app: "teams".into(),
    }
}

fn messages() -> Vec<Message> {
    use Kind::*;
    vec![
        message(Message, 191, "Omar Haddad", "", "Thanks, that solved it!"),
        message(Message, 64, "נועה לוי", "", "נפגשים מחר בעשר? אביא קפה לכולם"),
        message(Meeting, 42, "Weekly check-in", "", "Meeting started"),
        message(Message, 26, "नेहा शाह", "", "कल सुबह दस बजे मिलते हैं।"),
        message(MissedCall, 12, "Mara Lindqvist", "", "Missed call"),
        message(
            Message,
            3,
            "Ben Ito",
            "Launch plan",
            "The new pictures are in the folder. Can you look at the second one before noon?",
        ),
        message(Message, 0, "Asha Rao", "", "Lunch at one? 🙂"),
    ]
}

pub fn take(shot: &Shot) -> Outcome {
    let screen = Headless::install(shot.scale)?;
    let ui = Island::new()?;
    ui.global::<Theme>().set_dark(shot.dark);
    view::connect(&ui);
    ui.show()?;
    let long = "Hello everyone, a short summary of this morning: the tests are done, the numbers look good, and we can start on Monday if nobody finds anything else until Friday evening. Please read the notes and write me what is missing.";
    let one = |message, count| Card::One { message, count };
    let card = |m: Kind, who: &str, place: &str, text: &str| one(message(m, 0, who, place, text), 1);
    let (view, show) = match shot.view.as_str() {
        "hidden" => ("chat", Show::Sender),
        "secret" => ("chat", Show::Nothing),
        v => (v, Show::All),
    };
    let shown = match view {
        "card" | "chat" => {
            Some(card(Kind::Message, "Asha Rao", "", "Lunch at one? The place by the river has a table for us."))
        }
        "group" => Some(one(messages().swap_remove(5), 3)),
        "call" => Some(card(Kind::Call, "Mara Lindqvist", "", "Incoming call")),
        "missed" => Some(card(Kind::MissedCall, "Mara Lindqvist", "", "Missed call")),
        "meeting" => Some(card(Kind::Meeting, "Weekly check-in", "", "Meeting started")),
        "many" => Some(Card::Many { messages: 97, chats: 22 }),
        "long" => Some(card(
            Kind::Message,
            "Maximiliane Konstantinopolsky-Featherstonehaugh (External)",
            "Quarterly planning for the northern region and everybody around it",
            long,
        )),
        "rtl" => Some(card(Kind::Message, "נועה לוי", "", "נפגשים מחר בעשר? אביא קפה לכולם, ואחר כך נעבור על התוכנית")),
        "plain" => Some(card(Kind::Message, "+49 30 1234567", "", "")),
        _ => None,
    };
    let mut feed = Feed::default();
    match view {
        "pill" | "list" | "choosing" | "only" | "paused" => feed.found(messages()),
        _ => {}
    }
    if view == "list" {
        feed.open("Omar Haddad191");
        feed.open("नेहा शाह26");
    }
    let only = matches!(view, "only" | "unchosen");
    if only || view == "choosing" {
        feed.choose(Chosen::new("Asha Rao\nLaunch plan\n".into(), only));
    }
    view::show_pill(&ui, &feed, show, view == "paused", view == "trouble");
    view::show_list(&ui, &feed, show, NOW);
    ui.set_paused(view == "empty");
    ui.set_note(match view {
        "empty" => "Paused until 8:00".into(),
        "choosing" => "+ Launch plan".into(),
        _ => Default::default(),
    });
    let access = match view {
        "denied" | "permission" => Access::Denied,
        _ => Access::Allowed,
    };
    view::show_setup(&ui, Some(access), "Ctrl+Alt+M", true);
    if view == "menu" {
        let tick = |id, label: &str, on| Item::Tick { id, label: label.into(), on };
        let entry = |id, label: &str| Item::Entry { id, label: label.into(), keys: "" };
        let choice =
            |label: &str, now: &str| Item::Choice { label: label.into(), options: vec![(9, now.into(), true)] };
        view::show_menu(
            &ui,
            &[
                entry(1, "Last messages"),
                entry(2, "Pause for 1 hour"),
                entry(3, "Pause until I resume"),
                Item::Line,
                choice("Messages from", "Only chosen"),
                entry(7, "Choose people and groups…"),
                Item::Line,
                choice("Show", "Sender and text"),
                choice("Position", "Top centre"),
                Item::Line,
                tick(4, "Keep a small pill when nothing is new", false),
                tick(5, "Shortcuts", true),
                Item::Line,
                entry(6, "Quit"),
            ],
        );
    }
    if let Some(card) = &shown {
        view::show_card(&ui, card, show, NOW);
    }
    ui.set_view(match view {
        _ if shown.is_some() => View::Card,
        "pill" | "rest" | "paused" | "trouble" => View::Pill,
        "list" | "choosing" | "only" | "unchosen" | "empty" => View::List,
        "setup" | "denied" => View::Setup,
        "permission" => View::Permission,
        "menu" => View::Menu,
        _ => return Err(format!("There is no view called {view}").into()),
    });
    let room = ui.get_room();
    let (mut w, mut h) = (0.0, 0.0);
    for _ in 0..3 {
        (w, h) = (ui.get_want_w(), ui.get_want_h()); // known for sure after the first layout
        screen.resize(w + room * 2.0, h + room * 2.0);
        screen.frame(&mut Vec::new());
        screen.advance(Duration::from_millis(500));
    }
    if shot.hover {
        let position = LogicalPosition::new(room + w * 0.5, room + h.min(90.0) * 0.6);
        screen.window.dispatch_event(WindowEvent::PointerMoved { position });
    }
    screen.advance(Duration::from_millis(1200));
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
