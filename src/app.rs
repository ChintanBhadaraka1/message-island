//! Puts the parts together: a source tells what arrived, the feed decides what is new, the view shows it, and this file
//! chooses which view is on and for how long.

use crate::chosen::{self, Chosen};
use crate::feed::{Card, Feed};
use crate::platform::{self, Desktop, Item, Signal, Stage, Vertical};
use crate::settings::{self, HOLDS, LOOKS, Look, POSITIONS, Pause, SCREENS, SHOWS, Settings, Show};
use crate::source::teams::{Kind, Message};
use crate::source::{Access, News, Source, now};
use crate::view::{self, SETTLE};
use crate::{Island, Theme, View};
use slint::{ComponentHandle, Timer, TimerMode};
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Duration;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Why the list is open. Opened by pointing at the pill, it closes when the pointer leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    ByPointer,
    ByKey,
}

struct App {
    ui: Island,
    desktop: Desktop,
    source: Source,
    feed: Feed,
    folder: PathBuf,
    settings: Settings,
    /// The file with the chosen names, as it was when it was read
    stamp: chosen::Stamp,
    /// What a click on a star has done, as long as the list is open
    told: String,
    access: Option<Access>,
    /// The person has put the remark about missing access away.
    later: bool,
    setup: bool,
    /// The shortcuts that work here: for the last messages, and for a pause
    keys: [&'static str; 2],
    menu: bool,
    list: Option<Open>,
    hover: bool,
    /// A full-screen app is in front.
    covered: bool,
    /// The time of the card is over, but the pointer is on it.
    overdue: bool,
    view: View,
    stage: Stage,
    card: Timer,
    hovering: Timer,
    settle: Timer,
    clock: Timer,
    resume: Timer,
    uncover: Timer,
    demo: Timer,
}

/// Does something with the app. If the app is busy right now, it happens in the next turn of the event loop.
fn with(job: impl FnOnce(&mut App) + 'static) {
    let left = APP.with(|slot| match slot.try_borrow_mut() {
        Ok(mut app) => {
            if let Some(a) = app.as_mut() {
                job(a);
            }
            None
        }
        Err(_) => Some(job),
    });
    if let Some(job) = left {
        Timer::single_shot(Duration::ZERO, move || with(job));
    }
}

/// The same from another thread.
fn with_later(job: impl FnOnce(&mut App) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || with(job));
}

fn after(timer: &Timer, wait: Duration, job: impl Fn(&mut App) + Copy + 'static) {
    timer.start(TimerMode::SingleShot, wait, move || with(job));
}

impl App {
    // ---- What arrives

    fn news(&mut self, news: News) {
        match news {
            News::Access(access) => {
                if access == Access::Allowed {
                    self.later = false;
                }
                self.access = Some(access);
                self.show_setup();
                self.show_menu();
                self.arrange();
            }
            News::Found(messages) => {
                self.read_chosen();
                self.feed.found(messages);
                self.arrange();
            }
            News::Arrived(messages) => self.arrived(messages),
            News::Gone(ids) => {
                let ended = |c: &Card| matches!(c, Card::One { message, .. } if message.kind == Kind::Call && ids.contains(&message.id));
                if self.feed.card().is_some_and(ended) {
                    self.next_card(); // answered, or the other side gave up
                }
                if self.feed.gone(&ids, now()) {
                    self.arrange();
                }
            }
        }
    }

    fn arrived(&mut self, messages: Vec<Message>) {
        self.covered = self.desktop.full_screen();
        self.read_chosen();
        // Teams' own notification stays for those that the island doesn't show
        let wanted = || messages.iter().filter(|m| self.feed.chosen().wants(m));
        let ids: Vec<String> = wanted().filter(|m| m.kind != Kind::Call).map(|m| m.id.clone()).collect();
        let call = wanted().any(|m| m.kind == Kind::Call);
        let quiet = self.paused() || self.covered;
        let changed = self.feed.arrived(messages, quiet);
        if self.list.is_some() || self.menu || self.setup && !self.trying() {
            self.feed.drop_cards(); // it can be seen in the list
            return self.arrange();
        }
        if !quiet && self.settings.tidy {
            self.source.remove(ids);
        }
        if changed {
            self.show_card();
            view::nudge(&self.ui);
        } else if self.feed.card().is_none() {
            return self.next_card();
        } else if call && !self.hover && !self.on_a_call() {
            return self.next_card(); // somebody waits for an answer
        }
        self.arrange();
    }

    // ---- Chosen people and groups

    /// Takes over the chosen names if their file has changed since the last time.
    fn read_chosen(&mut self) -> bool {
        let stamp = chosen::stamp(&self.folder);
        if stamp == self.stamp {
            return false;
        }
        match chosen::read(&self.folder) {
            Ok(text) => {
                self.stamp = stamp;
                self.feed.choose(Chosen::new(text, self.settings.only));
                true
            }
            Err(e) => {
                eprintln!("Can't read the chosen names: {e}");
                false // the names from before still count
            }
        }
    }
    fn save_chosen(&mut self, names: Chosen) {
        if let Err(e) = names.save(&self.folder) {
            eprintln!("Can't save the chosen names: {e}");
        }
        self.stamp = chosen::stamp(&self.folder);
        self.feed.choose(names);
    }
    /// Shows everybody, or only the chosen ones.
    fn set_only(&mut self, on: bool) {
        self.read_chosen();
        self.told.clear();
        self.settings.only = on;
        self.feed.choose(self.feed.chosen().clone().turned(on));
        self.save();
        self.show_menu();
        self.arrange();
    }
    /// Opens the file with the names in an editor.
    fn edit_chosen(&mut self) {
        self.read_chosen();
        if self.stamp.is_none() {
            self.save_chosen(self.feed.chosen().clone());
        }
        platform::open_file(&chosen::file(&self.folder));
    }
    /// The star next to a message in the list
    fn star_clicked(&mut self, id: &str) {
        self.read_chosen();
        let Some(m) = self.feed.entries().find(|e| e.message.id == id).map(|e| e.message.clone()) else { return };
        let mut names = self.feed.chosen().clone();
        names.toggle(&m);
        let (sign, done) = if names.has(&m) { ("+", "Chosen") } else { ("−", "Removed") };
        self.told = if self.settings.show == Show::Nothing { done.into() } else { format!("{sign} {}", m.chat()) };
        self.save_chosen(names);
        self.arrange();
    }
    /// The remark at the top of the list
    fn note(&self) -> String {
        if !self.told.is_empty() {
            self.told.clone()
        } else if self.paused() {
            self.pause_note()
        } else if self.settings.only && self.feed.chosen().is_empty() {
            "Star somebody".into()
        } else {
            String::new()
        }
    }

    fn on_a_call(&self) -> bool {
        matches!(self.feed.card(), Some(Card::One { message, .. }) if message.kind == Kind::Call)
    }

    fn paused(&self) -> bool {
        match self.settings.pause {
            Pause::No => false,
            Pause::Always => true,
            Pause::Until(t) => now() < t,
        }
    }

    // ---- Cards

    /// Goes on with the next card, or back to rest.
    fn next_card(&mut self) {
        self.card.stop();
        self.overdue = false;
        let from_rest = self.feed.card().is_none();
        if self.feed.next_card().is_some() {
            if from_rest && self.view != View::Card {
                self.choose_screen();
            }
            self.show_card();
        }
        self.arrange();
    }

    fn show_card(&mut self) {
        let Some(card) = self.feed.card() else { return };
        view::show_card(&self.ui, card, self.settings.show, now());
        let seconds = if self.on_a_call() {
            25
        } else if self.feed.is_waiting() {
            self.settings.hold.min(4)
        } else {
            self.settings.hold
        };
        after(&self.card, Duration::from_secs(seconds.into()), Self::card_is_over);
    }
    fn card_is_over(&mut self) {
        if self.hover {
            self.overdue = true; // it goes when the pointer has left
        } else {
            self.next_card();
        }
    }

    // ---- Which view is on

    fn arrange(&mut self) {
        let unread = self.feed.unread() > 0;
        let trouble = self.access == Some(Access::Denied);
        let view = if self.menu {
            View::Menu
        } else if self.list.is_some() {
            View::List
        } else if self.setup && self.feed.card().is_none() {
            View::Setup
        } else if self.covered {
            View::Nothing
        } else if self.feed.card().is_some() {
            View::Card
        } else if trouble && !self.later {
            View::Permission
        } else if unread || self.settings.rest {
            View::Pill
        } else {
            View::Nothing
        };
        let paused = self.paused();
        view::show_pill(&self.ui, &self.feed, self.settings.show, paused, trouble);
        if view == View::List {
            view::show_list(&self.ui, &self.feed, self.settings.show, now());
            self.ui.set_paused(paused);
            self.ui.set_note(self.note().into());
        }
        // "5 min" only counts while someone can see it
        if (view == View::List) != self.clock.running() {
            if self.clock.running() {
                self.clock.stop();
            } else {
                self.clock.start(TimerMode::Repeated, Duration::from_secs(30), || with(Self::arrange));
            }
        }
        if view != self.view {
            let hidden = self.view == View::Nothing;
            self.view = view;
            if hidden {
                self.choose_screen();
                self.desktop.set_visible(true);
                self.desktop.raise();
            }
            self.ui.set_view(view);
            if view == View::Nothing || hidden {
                self.resized(); // also when the size stays the same
            }
        }
        // Nobody tells when a locked screen is open again, so look now and then while something waits behind it.
        let waits = unread || self.settings.rest || trouble && !self.later;
        if (self.covered && waits) != self.uncover.running() {
            if self.uncover.running() {
                self.uncover.stop();
            } else {
                self.uncover.start(TimerMode::Repeated, Duration::from_secs(4), || with(Self::look_if_covered));
            }
        }
        self.tip();
    }

    /// Goes out of the way of a full-screen app, or comes back afterwards.
    fn look_if_covered(&mut self) {
        let covered = self.desktop.full_screen();
        if covered != self.covered {
            self.covered = covered;
            if covered {
                self.feed.drop_cards();
                self.card.stop();
            }
            self.arrange();
        }
    }

    fn tip(&self) {
        let state = match self.access {
            Some(Access::Denied) => "No access to notifications".to_string(),
            Some(Access::Broken) => "Notifications can’t be read right now".into(),
            _ if self.paused() => self.pause_note(),
            _ if self.feed.unread() == 1 => "1 new message".into(),
            _ if self.feed.unread() > 1 => format!("{} new messages", crate::feed::short(self.feed.unread())),
            _ => "Nothing new".into(),
        };
        self.desktop.set_tip(&format!("Message Island\n{state}"));
    }

    fn choose_screen(&self) {
        self.desktop.follow_pointer(self.settings.follow);
        let tall = self.desktop.free_height() - 90.0;
        self.ui.set_most(tall.clamp(120.0, 372.0));
    }

    /// The island is going to another size: the window grows at once, and shrinks when the movement is over.
    fn resized(&mut self) {
        let want = self.wanted();
        let most =
            Stage { width: self.stage.width.max(want.width), height: self.stage.height.max(want.height), ..want };
        self.set_stage(most);
        after(&self.settle, SETTLE, |a| {
            let want = a.wanted();
            a.set_stage(want);
            if a.view == View::Nothing {
                a.desktop.set_visible(false);
                a.hovering.stop();
                (a.hover, a.overdue) = (false, false);
            }
        });
    }
    fn wanted(&self) -> Stage {
        let room = self.ui.get_room();
        Stage {
            width: self.ui.get_want_w() + room * 2.0,
            height: self.ui.get_want_h() + room * 2.0,
            room,
            v: self.settings.v,
            h: self.settings.h,
        }
    }
    fn set_stage(&mut self, stage: Stage) {
        self.stage = stage;
        self.desktop.set_stage(stage);
    }

    // ---- The pointer

    /// A short wait keeps the list from opening when the pointer only passes by.
    fn hovered(&mut self, on: bool) {
        if on == self.hover {
            return self.hovering.stop();
        }
        after(&self.hovering, Duration::from_millis(if on { 110 } else { 260 }), move |a| a.set_hover(on));
    }
    fn set_hover(&mut self, on: bool) {
        self.hover = on;
        if on {
            if self.view == View::Pill {
                self.open_list(Open::ByPointer);
            }
        } else {
            self.menu = false;
            self.close_list();
            if std::mem::take(&mut self.overdue) {
                after(&self.card, Duration::from_millis(900), Self::card_is_over);
            }
        }
        self.arrange();
    }

    fn open_list(&mut self, how: Open) {
        self.read_chosen();
        self.feed.drop_cards();
        self.card.stop();
        self.list = Some(how);
        if how == Open::ByKey {
            // Without a pointer on it, it closes by itself
            after(&self.card, Duration::from_secs(10), |a| {
                if !a.hover && a.list.is_some() {
                    a.close_list();
                    a.arrange();
                }
            });
        }
    }
    /// Whoever had the list open has seen what is new.
    fn close_list(&mut self) {
        self.told.clear();
        if self.list.take().is_some() {
            self.feed.read_all();
        }
    }
    fn toggle_list(&mut self) {
        self.menu = false;
        if self.list.is_some() {
            self.close_list();
        } else {
            self.open_list(Open::ByKey);
        }
        self.arrange();
    }

    /// Opens Teams for a message. No system lets an app open somebody else's chat from the outside, so Teams comes to the
    /// front as it was.
    fn open_teams(&mut self, id: Option<String>) {
        let from = self.feed.entries().find(|e| id.as_ref().is_none_or(|id| e.message.id == *id));
        let app = from.map(|e| e.message.app.clone()).unwrap_or_default();
        match id {
            Some(id) => self.feed.open(&id),
            None => self.feed.read_all(),
        }
        if !self.trying() {
            platform::bring_teams(&app);
        }
    }
    fn card_clicked(&mut self, open: bool) {
        let id = match self.feed.card() {
            Some(Card::One { message, .. }) => Some(message.id.clone()),
            _ => None,
        };
        if open {
            self.open_teams(id);
        } else if let Some(id) = id {
            self.feed.dismiss(&id);
        }
        self.next_card();
    }
    fn row_clicked(&mut self, id: &str, open: bool) {
        if open {
            self.open_teams(Some(id.into()));
            self.close_list();
        } else {
            self.feed.dismiss(id);
        }
        self.arrange();
    }

    // ---- Pause

    fn set_pause(&mut self, pause: Pause) {
        self.settings.pause = pause;
        if self.paused() {
            self.feed.drop_cards();
            self.card.stop();
        }
        self.keep_pause();
        self.save();
        self.show_menu();
        self.arrange();
    }
    /// Ends a pause in time. Also called after sleep, because timers can stand still meanwhile.
    fn keep_pause(&mut self) {
        self.resume.stop();
        if let Pause::Until(t) = self.settings.pause {
            let left = t - now();
            if left <= 0 {
                self.settings.pause = Pause::No;
                self.save();
                self.show_menu();
                self.arrange();
            } else {
                after(&self.resume, Duration::from_millis(left as u64 + 50), Self::keep_pause);
            }
        }
    }
    fn pause_note(&self) -> String {
        match self.settings.pause {
            Pause::Until(t) if t > now() => {
                let at = (platform::minutes_today() as i64 + (t - now() + 30_000) / 60_000) % 1440;
                format!("Paused until {}:{:02}", at / 60, at % 60)
            }
            Pause::Always => "Paused".into(),
            _ => String::new(),
        }
    }

    // ---- Signals, settings and the menu

    fn signal(&mut self, what: Signal) {
        match what {
            Signal::Menu(id) => self.chosen(id),
            Signal::OpenList => self.toggle_list(),
            Signal::PauseOrResume => self.set_pause(if self.paused() { Pause::No } else { Pause::Always }),
            Signal::Woke => {
                self.source.check();
                self.keep_pause();
                self.look_if_covered();
                self.arrange();
            }
            Signal::Theme => self.apply_look(),
            Signal::Screen => {
                if self.read_chosen() {
                    self.arrange(); // somebody comes back from the editor
                }
                if self.feed.unread() > 0 && platform::teams_in_front() {
                    // Whoever goes to Teams sees there what is new.
                    self.feed.read_all();
                    self.arrange();
                }
                self.look_if_covered();
                // Another keyboard layout can need its keys back.
                let keys = self.desktop.set_shortcuts(self.settings.shortcuts);
                if keys != self.keys {
                    self.keys = keys;
                    self.show_setup();
                    self.show_menu();
                }
            }
            Signal::OpenedAgain => {
                self.desktop.raise();
                if self.list.is_none() && !self.setup && !self.menu {
                    self.toggle_list();
                }
                view::hop(&self.ui);
            }
        }
    }

    fn save(&self) {
        if let Err(e) = self.settings.save(&self.folder) {
            eprintln!("Can't save the settings: {e}");
        }
    }

    fn show_setup(&self) {
        view::show_setup(&self.ui, self.access, self.keys[0], platform::starts_at_login());
    }

    /// Takes over the theme and the wish for less movement.
    fn apply_look(&self) {
        let theme = self.ui.global::<Theme>();
        theme.set_dark(match self.settings.look {
            Look::System => platform::dark(),
            Look::Dark => true,
            Look::Light => false,
        });
        theme.set_calm(platform::reduced_motion());
    }
    fn apply_place(&mut self) {
        self.ui.set_at_bottom(self.settings.v == Vertical::Bottom);
        self.choose_screen();
        let want = self.wanted();
        self.set_stage(want);
    }

    /// The menu as it should be now.
    fn show_menu(&self) {
        let entry = |id, label: &str, keys| Item::Entry { id, label: label.into(), keys };
        let tick = |id, label: &str, on| Item::Tick { id, label: label.into(), on };
        let choice = |label: &str, options| Item::Choice { label: label.into(), options };
        let s = &self.settings;
        let place = s.position();
        let mut items = vec![entry(menu::LIST, "Last messages", self.keys[0])];
        if self.access == Some(Access::Denied) {
            items.push(entry(menu::ALLOW, "Allow access to notifications…", ""));
        }
        if self.paused() {
            items.push(entry(menu::RESUME, "Resume", self.keys[1]));
        } else {
            items.extend([
                entry(menu::PAUSE_HOUR, "Pause for 1 hour", ""),
                entry(menu::PAUSE_DAY, "Pause until 8:00 tomorrow", ""),
                entry(menu::PAUSE, "Pause until I resume", self.keys[1]),
            ]);
        }
        let from = vec![(menu::FROM, "Everyone".into(), !s.only), (menu::FROM + 1, "Only chosen".into(), s.only)];
        items.extend([
            Item::Line,
            choice("Messages from", from),
            entry(menu::CHOOSE, "Choose people and groups…", ""),
            Item::Line,
            choice("Show", (menu::SHOW..).zip(SHOWS).map(|(id, c)| (id, c.2.into(), c.0 == s.show)).collect()),
            choice("Cards stay", (menu::HOLD..).zip(HOLDS).map(|(id, c)| (id, c.1.into(), c.0 == s.hold)).collect()),
            choice("Position", (menu::PLACE..).zip(POSITIONS).map(|(id, c)| (id, c.1.into(), c.0 == place)).collect()),
            choice("Screen", (menu::SCREEN..).zip(SCREENS).map(|(id, c)| (id, c.2.into(), c.0 == s.follow)).collect()),
            choice("Theme", (menu::LOOK..).zip(LOOKS).map(|(id, c)| (id, c.2.into(), c.0 == s.look)).collect()),
            Item::Line,
            tick(menu::REST, "Keep a small pill when nothing is new", s.rest),
        ]);
        #[cfg(not(target_os = "linux"))]
        items.push(tick(menu::PRIVATE, KEEP_OUT, s.private));
        #[cfg(windows)]
        items.push(tick(menu::TIDY, "Remove Teams’ own notification after showing it", s.tidy));
        items.extend([
            tick(menu::KEYS, "Shortcuts", s.shortcuts),
            tick(menu::LOGIN, view::LOGIN, platform::starts_at_login()),
            Item::Line,
            entry(menu::TRY, "Show a sample message", ""),
            entry(menu::SETUP, "Setup help", ""),
            #[cfg(windows)]
            entry(menu::REPORT, "Nothing shows up? Make a report", ""),
            entry(menu::GUIDE, "Guide on the web", ""),
            entry(menu::SLINT, "Made with Slint", ""),
            entry(menu::QUIT, "Quit", ""),
        ]);
        view::show_menu(&self.ui, &items);
        self.desktop.set_menu(items);
    }

    fn chosen(&mut self, id: u32) {
        let at = |from: u32| (id - from) as usize;
        match id {
            menu::LIST => {
                self.menu = false;
                self.open_list(Open::ByKey);
            }
            menu::ALLOW => platform::open_permission(),
            menu::RESUME => return self.set_pause(Pause::No),
            menu::PAUSE => return self.set_pause(Pause::Always),
            menu::PAUSE_HOUR => return self.set_pause(Pause::Until(now() + 3_600_000)),
            menu::PAUSE_DAY => {
                let minutes = 1440 - platform::minutes_today() as i64 + 8 * 60;
                return self.set_pause(Pause::Until(now() + minutes * 60_000));
            }
            menu::REST => self.settings.rest = !self.settings.rest,
            menu::PRIVATE => {
                self.settings.private = !self.settings.private;
                self.desktop.set_private(self.settings.private);
            }
            menu::TIDY => self.settings.tidy = !self.settings.tidy,
            menu::KEYS => {
                self.settings.shortcuts = !self.settings.shortcuts;
                self.keys = self.desktop.set_shortcuts(self.settings.shortcuts);
                self.show_setup();
            }
            menu::LOGIN => {
                platform::set_starts_at_login(!platform::starts_at_login());
                self.show_setup();
            }
            menu::CHOOSE => self.edit_chosen(),
            menu::TRY => return self.try_it(),
            menu::SETUP => (self.setup, self.list) = (true, None),
            #[cfg(windows)]
            menu::REPORT => self.make_report(),
            menu::GUIDE => platform::open_page("https://chintanbhadaraka1.github.io/message-island/guide.html"),
            menu::SLINT => platform::open_page("https://slint.dev/"),
            menu::QUIT => quit(),
            menu::SHOW..menu::HOLD => {
                if let Some(c) = SHOWS.get(at(menu::SHOW)) {
                    self.settings.show = c.0;
                    if let Some(card) = self.feed.card() {
                        view::show_card(&self.ui, card, c.0, now()); // at once, also on the card that is on
                    }
                }
            }
            menu::HOLD..menu::PLACE => {
                if let Some(c) = HOLDS.get(at(menu::HOLD)) {
                    self.settings.hold = c.0;
                }
            }
            menu::PLACE..menu::SCREEN => {
                if let Some((v, h)) = POSITIONS.get(at(menu::PLACE)).and_then(|p| platform::position(p.0)) {
                    (self.settings.v, self.settings.h) = (v, h);
                    self.apply_place();
                }
            }
            menu::SCREEN..menu::LOOK => {
                if let Some(c) = SCREENS.get(at(menu::SCREEN)) {
                    self.settings.follow = c.0;
                    self.apply_place();
                }
            }
            menu::FROM.. => {
                self.set_only(id != menu::FROM);
                if self.settings.only && self.feed.chosen().is_empty() {
                    self.edit_chosen(); // nobody is chosen yet
                }
            }
            menu::LOOK.. => {
                if let Some(c) = LOOKS.get(at(menu::LOOK)) {
                    self.settings.look = c.0;
                    self.apply_look();
                }
            }
            _ => {}
        }
        self.save();
        self.show_menu();
        self.arrange();
    }

    /// Writes down what was noticed, without any text of a message, and opens it.
    #[cfg(windows)]
    fn make_report(&self) {
        let file = self.folder.join("report.txt");
        let s = &self.settings;
        let text = format!(
            "Message Island {} report. Names and texts are blanked out: x is a letter, 0 a number.\n\nAccess to Windows' notifications: {:?}\nPaused: {}, full screen: {}, only chosen: {}\n{}",
            env!("CARGO_PKG_VERSION"),
            self.access,
            self.paused(),
            self.covered,
            s.only && !self.feed.chosen().is_empty(),
            self.source.report()
        );
        if let Err(e) =
            std::fs::create_dir_all(&self.folder).and_then(|()| std::fs::write(&file, text.replace('\n', "\r\n")))
        {
            eprintln!("Can't save the report: {e}");
        }
        platform::open_file(&file);
    }

    // ---- Samples

    /// Whether a sample is being shown right now.
    fn trying(&self) -> bool {
        matches!(self.feed.card(), Some(Card::One { message, .. }) if message.app == SAMPLE)
    }

    /// Plays a made-up message, also during a pause: the person has asked for it.
    fn try_it(&mut self) {
        (self.menu, self.list) = (false, None);
        self.ui.set_tried(true);
        self.feed.drop_cards();
        self.feed.sample(sample(0));
        self.next_card();
    }
}

const SAMPLE: &str = "sample";

/// Made-up messages, for "Try it" and for `--demo`.
pub fn sample(i: usize) -> Message {
    let (kind, who, place, text) = SAMPLES[i % SAMPLES.len()];
    Message {
        id: format!("{SAMPLE}-{i}"),
        time: now(),
        kind,
        who: who.into(),
        place: place.into(),
        text: text.into(),
        app: SAMPLE.into(),
    }
}
const SAMPLES: [(Kind, &str, &str, &str); 7] = [
    (Kind::Message, "Asha Rao", "", "Lunch at one? The place by the river has a table for us."),
    (
        Kind::Message,
        "Ben Ito",
        "Launch plan",
        "The new pictures are in the folder. Can you look at the second one before noon?",
    ),
    (Kind::Message, "Ben Ito", "Launch plan", "And the text for the front page 🙂"),
    (Kind::Call, "Mara Lindqvist", "", "Incoming call"),
    (Kind::Message, "नेहा शाह", "", "कल सुबह दस बजे मिलते हैं।"),
    (Kind::Meeting, "Weekly check-in", "", "Meeting started"),
    (Kind::Message, "Omar Haddad", "", "Thanks, that solved it!"),
];

/// Newer kinds of screen recording on the Mac don't care about this wish.
#[cfg(not(target_os = "linux"))]
const KEEP_OUT: &str = if cfg!(windows) {
    "Keep out of screenshots and screen sharing"
} else {
    "Ask macOS to keep it out of screenshots"
};

/// Numbers of the menu's entries. The choices start at a hundred.
mod menu {
    pub const LIST: u32 = 1;
    pub const ALLOW: u32 = 2;
    pub const RESUME: u32 = 3;
    pub const PAUSE_HOUR: u32 = 4;
    pub const PAUSE_DAY: u32 = 5;
    pub const PAUSE: u32 = 6;
    pub const TRY: u32 = 7;
    pub const SETUP: u32 = 8;
    pub const GUIDE: u32 = 9;
    pub const SLINT: u32 = 10;
    pub const QUIT: u32 = 11;
    pub const CHOOSE: u32 = 12;
    #[cfg(windows)]
    pub const REPORT: u32 = 13;
    pub const REST: u32 = 21;
    pub const PRIVATE: u32 = 22;
    pub const TIDY: u32 = 23;
    pub const KEYS: u32 = 24;
    pub const LOGIN: u32 = 25;
    pub const SHOW: u32 = 100;
    pub const HOLD: u32 = 200;
    pub const PLACE: u32 = 300;
    pub const SCREEN: u32 = 400;
    pub const LOOK: u32 = 500;
    pub const FROM: u32 = 600;
}

fn quit() {
    let _ = slint::quit_event_loop();
}

pub struct Options {
    /// Plays made-up messages. No real ones are read then.
    pub demo: bool,
}

pub fn run(options: Options) -> crate::Outcome {
    let folder = settings::folder();
    let Some(only) = platform::single::claim(&folder) else { return Ok(()) };
    let _only = only.listen(|| with_later(|a| a.signal(Signal::OpenedAgain)));
    let settings = Settings::load(&folder);
    // A program that was moved has left another path there.
    if std::env::var_os("ISLAND_PROFILE").is_none() && platform::starts_at_login() {
        platform::set_starts_at_login(true);
    }
    let desktop = Desktop::install()?;
    desktop.listen(|what| with(move |a| a.signal(what)));
    let ui = Island::new()?;
    view::connect(&ui);

    ui.on_hovered(|on| with(move |a| a.hovered(on)));
    ui.on_resized(|| with(App::resized));
    ui.on_pill_clicked(|| {
        with(|a| {
            a.open_list(Open::ByPointer);
            a.arrange();
        });
    });
    ui.on_card_clicked(|| with(|a| a.card_clicked(true)));
    ui.on_card_closed(|| with(|a| a.card_clicked(false)));
    ui.on_row_clicked(|id| with(move |a| a.row_clicked(&id, true)));
    ui.on_row_closed(|id| with(move |a| a.row_clicked(&id, false)));
    ui.on_row_starred(|id| with(move |a| a.star_clicked(&id)));
    ui.on_only_clicked(|| with(|a| a.set_only(!a.settings.only)));
    ui.on_clear(|| {
        with(|a| {
            a.feed.clear();
            a.arrange();
        });
    });
    ui.on_pause(|| with(|a| a.signal(Signal::PauseOrResume)));
    ui.on_gear(open_menu);
    ui.on_menu(open_menu);
    ui.on_chosen(|id| {
        with(move |a| {
            // Settings can be changed several times; everything else closes the menu.
            if id < menu::REST as i32 {
                a.menu = false;
            }
            a.chosen(id.max(0) as u32);
        });
    });
    ui.on_allow(platform::open_permission);
    ui.on_later(|| {
        with(|a| {
            a.later = true;
            a.arrange();
        });
    });
    ui.on_login(|| with(|a| a.chosen(menu::LOGIN)));
    ui.on_try_it(|| with(App::try_it));
    ui.on_done(|| {
        with(|a| {
            (a.setup, a.settings.ready) = (false, true);
            a.save();
            a.arrange();
        });
    });
    ui.on_credit(|| platform::open_page("https://slint.dev/"));

    ui.show()?;
    // The first news waits in the event loop until everything is ready.
    let source = if options.demo { Source::none() } else { Source::start(|n| with_later(move |a| a.news(n))) };
    let app = App {
        ui,
        desktop,
        source,
        feed: Feed::default(),
        folder,
        setup: !settings.ready && !options.demo,
        settings,
        stamp: None,
        told: String::new(),
        keys: ["", ""],
        access: options.demo.then_some(Access::Allowed),
        later: false,
        menu: false,
        list: None,
        hover: false,
        covered: false,
        overdue: false,
        view: View::Nothing,
        stage: Stage::default(),
        card: Timer::default(),
        hovering: Timer::default(),
        settle: Timer::default(),
        clock: Timer::default(),
        resume: Timer::default(),
        uncover: Timer::default(),
        demo: Timer::default(),
    };
    APP.set(Some(app));
    with(move |a| {
        a.feed.choose(Chosen::default().turned(a.settings.only));
        a.read_chosen();
        a.apply_look();
        a.apply_place();
        a.desktop.set_private(a.settings.private);
        a.keys = a.desktop.set_shortcuts(a.settings.shortcuts);
        a.covered = a.desktop.full_screen();
        a.show_setup();
        a.desktop.set_tray();
        a.keep_pause();
        a.show_menu();
        a.arrange();
        if options.demo {
            play_demo(0);
        }
    });
    slint::run_event_loop_until_quit()?;
    APP.set(None);
    Ok(())
}

fn open_menu() {
    #[cfg(windows)]
    with(|a| a.desktop.open_menu());
    #[cfg(not(windows))]
    with(|a| {
        a.menu = !a.menu;
        a.arrange();
    });
}

/// One made-up message after the other
fn play_demo(i: usize) {
    with(move |a| {
        a.news(News::Arrived(vec![sample(i)]));
        if i + 1 < SAMPLES.len() {
            let wait = Duration::from_millis(if i == 1 { 1500 } else { 7500 });
            a.demo.start(TimerMode::SingleShot, wait, move || play_demo(i + 1));
        }
    });
}
