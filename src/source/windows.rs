//! Windows: two ways to a message. The Teams app draws its banners itself; `teams_window.rs` reads those. Teams as a web
//! app uses Windows' notifications, and so did older versions of the app, and those are read here.
//!
//! Reads the notification list through `UserNotificationListener`, the part of Windows made for this.
//!
//! A program without package identity isn't told about new notifications, and asking again and again would keep the PC
//! busy. But Windows notes the time of the last notification of each app in the registry, and it can wake us up when
//! something changes there. So this thread sleeps until then, and reads the list only when the app was Teams. PLAN.md has
//! the measurements.

use super::teams_window::{self, Diary};
use super::{Access, News, Raw, teams};
use crate::platform::wide;
use std::collections::{BTreeMap, HashMap};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{NotificationKinds, UserNotification};
use windows::core::Result;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};

const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
/// This often it looks whether access is still allowed, and reads the list until the signal has worked once.
const SAFETY: Duration = Duration::from_secs(300);
/// After that, everything is read again only this often: each read makes Windows write some megabytes to the disk.
const RARELY: Duration = Duration::from_secs(3600);
/// Without the signal from the registry, the list has to be read this often.
const BLIND: Duration = Duration::from_secs(4);
/// While access is denied, this looks whether it was allowed.
const DENIED: Duration = Duration::from_secs(2);
/// In a burst, the list is read at most this often.
const CALM: Duration = Duration::from_millis(150);

/// What the app asks the thread to do.
#[derive(Default)]
struct Asked {
    check: bool,
    remove: Vec<String>,
}

/// A handle that any thread can use. Windows allows that for events.
#[derive(Clone, Copy)]
struct Event(HANDLE);
// SAFETY: an event handle is only a number, and `SetEvent` may be called from any thread.
unsafe impl Send for Event {}
// SAFETY: as above.
unsafe impl Sync for Event {}

impl Event {
    /// Goes back to sleep by itself after it has woken someone.
    fn new() -> Self {
        // SAFETY: an event without a name. It lives as long as the program.
        Self(unsafe { CreateEventW(null(), 0, 0, null()) })
    }
    fn set(self) {
        // SAFETY: an event from `new`.
        unsafe { SetEvent(self.0) };
    }
}

pub struct Source {
    asked: Arc<Mutex<Asked>>,
    call: Event,
    diary: Arc<Mutex<Diary>>,
    signals: Arc<AtomicUsize>,
}

impl Source {
    pub fn start(tell: impl Fn(News) + Send + Sync + 'static) -> Self {
        let tell = Arc::new(tell);
        let for_banners = tell.clone();
        let diary = teams_window::start(move |n| for_banners(n));
        let source = Self { asked: Arc::default(), call: Event::new(), diary, signals: Arc::default() };
        let (asked, call) = (source.asked.clone(), source.call);
        let signals = source.signals.clone();
        std::thread::spawn(move || Reader::new(move |n| tell(n), signals).run(&asked, call));
        source
    }
    /// For the demo, which reads nothing.
    pub fn none() -> Self {
        Self { asked: Arc::default(), call: Event::new(), diary: Arc::default(), signals: Arc::default() }
    }
    /// What has been noticed so far, for a person who looks for the reason why nothing comes. No text of a message is in it.
    pub fn report(&self) -> String {
        let signals = self.signals.load(Ordering::Relaxed);
        let apps = teams_times().into_keys().collect::<Vec<_>>().join(", ");
        let diary = self.diary.lock().unwrap_or_else(PoisonError::into_inner).text();
        format!("Windows' own notifications from Teams: {signals} since the start; apps: {apps}\n\n{diary}")
    }
    fn ask(&self, change: impl FnOnce(&mut Asked)) {
        change(&mut self.asked.lock().unwrap_or_else(PoisonError::into_inner));
        self.call.set();
    }
    /// Reads the list soon, for example because Teams came to the front and may have taken notifications away.
    pub fn check(&self) {
        self.ask(|a| a.check = true);
    }
    /// Takes notifications of Teams out of Windows' list. Only ids that this source has handed out can be meant.
    pub fn remove(&self, ids: Vec<String>) {
        self.ask(|a| a.remove.extend(ids));
    }
}

/// Notifications by id, and whether each is from Teams
type Known = HashMap<String, bool>;

struct Reader<T: Fn(News)> {
    tell: T,
    state: Option<Access>,
    listener: Option<UserNotificationListener>,
    /// The notifications that Windows has now, by id, and whether each is from Teams
    known: Known,
    /// Whether the list was read since access was allowed
    fresh: bool,
    /// When to read once more, because a notification can come into the list after its signal
    later: Vec<Instant>,
    /// A signal has brought a new message, so they work on this PC.
    proven: bool,
    /// When the list was read last for any reason
    looked_at: Instant,
    /// When it was read last because of a signal
    read_at: Instant,
    signals: Arc<AtomicUsize>,
}

impl<T: Fn(News)> Reader<T> {
    fn new(tell: T, signals: Arc<AtomicUsize>) -> Self {
        Self {
            tell,
            state: None,
            listener: None,
            known: Known::new(),
            fresh: false,
            later: Vec::new(),
            proven: false,
            looked_at: Instant::now(),
            read_at: Instant::now().checked_sub(CALM).unwrap_or_else(Instant::now),
            signals,
        }
    }

    fn say(&mut self, new: Access) {
        if self.state.replace(new) != Some(new) {
            (self.tell)(News::Access(new));
        }
    }

    fn run(mut self, asked: &Mutex<Asked>, call: Event) {
        let changed = Event::new();
        let mut watch = Watch::open(changed);
        let mut times = teams_times();
        self.look();
        loop {
            // Ask for the next signal first and look afterwards, so nothing falls in between.
            let signal = watch.as_mut().is_some_and(Watch::arm);
            let now = teams_times();
            if now != times {
                times = now;
                self.look_for_new();
                continue;
            }
            let limit = match self.state {
                Some(Access::Allowed) if signal => SAFETY,
                Some(Access::Allowed) => BLIND,
                _ => DENIED,
            };
            self.later.sort();
            let next = self.later.first().map(|t| t.saturating_duration_since(Instant::now()));
            let limit = next.map_or(limit, |n| n.min(limit));
            let events = [call.0, changed.0];
            // SAFETY: two handles that live as long as the program.
            let woken = unsafe { WaitForMultipleObjects(2, events.as_ptr(), 0, limit.as_millis() as u32) };
            if woken == WAIT_OBJECT_0 + 1 {
                continue; // the loop looks at the times
            }
            let todo = std::mem::take(&mut *asked.lock().unwrap_or_else(PoisonError::into_inner));
            self.remove(&todo.remove);
            let before = self.later.len();
            self.later.retain(|t| *t > Instant::now());
            if self.later.len() < before {
                self.look();
                continue;
            }
            let due = !signal || !self.proven || self.looked_at.elapsed() >= RARELY || !self.may_read();
            if todo.check || self.state != Some(Access::Allowed) || woken != WAIT_OBJECT_0 && due {
                self.look();
            }
            if watch.is_none() {
                watch = Watch::open(changed);
            }
        }
    }

    /// Teams has a new notification. It can take a moment until it's in the list.
    fn look_for_new(&mut self) {
        self.signals.fetch_add(1, Ordering::Relaxed);
        std::thread::sleep(CALM.saturating_sub(self.read_at.elapsed()));
        self.read_at = Instant::now();
        let after = |ms| Instant::now() + Duration::from_millis(ms);
        for wait in [0, 15, 30, 60, 120, 250] {
            std::thread::sleep(Duration::from_millis(wait));
            let found = self.look();
            self.proven |= found;
            if found || self.state != Some(Access::Allowed) {
                self.later = vec![after(700)]; // a second one that came together with this one, perhaps
                return;
            }
        }
        self.later = vec![after(1500), after(5000)];
    }

    /// Whether access is still allowed. This costs next to nothing.
    fn may_read(&self) -> bool {
        let status = self.listener.as_ref().and_then(|l| l.GetAccessStatus().ok());
        status == Some(UserNotificationListenerAccessStatus::Allowed)
    }

    /// Reads the list and tells what is different. True: there was something new.
    fn look(&mut self) -> bool {
        self.looked_at = Instant::now();
        let (now, new) = match self.read_all() {
            Ok(Some(all)) => all,
            other => {
                self.say(if other.is_ok() { Access::Denied } else { Access::Broken });
                self.fresh = false;
                self.listener = None;
                return false;
            }
        };
        self.say(Access::Allowed);
        let gone = self.known.iter().filter(|(id, teams)| **teams && !now.contains_key(*id));
        let mut gone: Vec<String> = gone.map(|(id, _)| id.clone()).collect();
        // Windows keeps 20 for each app. When it's full, the oldest ones make room for the new ones, without anybody having
        // read them.
        let room = if now.values().filter(|teams| **teams).count() >= 19 { new.len() } else { 0 };
        gone.sort_by_key(|id| id.split_once('-').and_then(|(_, time)| time.parse::<i64>().ok()));
        gone.drain(..room.min(gone.len()));
        if !gone.is_empty() {
            (self.tell)(News::Gone(gone));
        }
        let mut new: Vec<_> = new.iter().filter_map(teams::read).collect();
        new.sort_by_key(|m| m.time);
        self.known = now;
        let found = !new.is_empty();
        let first = !std::mem::replace(&mut self.fresh, true);
        if first || found {
            (self.tell)(if first { News::Found(new) } else { News::Arrived(new) });
        }
        found
    }

    /// The notifications that Windows has, and the new ones that can be from Teams. None: we may not read them.
    fn read_all(&mut self) -> Result<Option<(Known, Vec<Raw>)>> {
        let listener = match &self.listener {
            Some(l) => l,
            None => self.listener.insert(UserNotificationListener::Current()?),
        };
        // Without access the list can be empty instead of an error, so this comes first.
        let mut status = listener.GetAccessStatus()?;
        if status == UserNotificationListenerAccessStatus::Unspecified {
            status = listener.RequestAccessAsync()?.join()?; // nobody has decided yet
        }
        if status != UserNotificationListenerAccessStatus::Allowed {
            return Ok(None);
        }
        let (mut all, mut new) = (Known::new(), Vec::new());
        for n in listener.GetNotificationsAsync(NotificationKinds::Toast)?.join()? {
            // Every question goes to another process, so what is known already isn't asked again. A notification that
            // can't be read, for example because its app was just removed, doesn't stop the others.
            let Ok((id, time)) = id(&n) else { continue };
            if let Some(teams) = self.known.get(&id) {
                all.insert(id, *teams);
                continue;
            }
            let Ok((app, name)) = app_of(&n) else { continue };
            let teams = teams::is_teams(&app, &name); // texts of other apps are never read
            all.insert(id.clone(), teams);
            if teams {
                let mut texts = texts(&n).unwrap_or_default().into_iter();
                new.push(Raw {
                    id,
                    app,
                    name,
                    title: texts.next().unwrap_or_default(),
                    lines: texts.collect(),
                    time: time / 10_000 - 11_644_473_600_000, // from 1601 in steps of 100 ns to 1970 in milliseconds
                    ..Default::default()
                });
            }
        }
        Ok(Some((all, new)))
    }

    fn remove(&mut self, ids: &[String]) {
        let Some(listener) = &self.listener else { return };
        for id in ids {
            let number = id.split('-').next().and_then(|n| n.parse().ok());
            if let Some(n) = number.filter(|_| self.known.get(id) == Some(&true)) {
                let _ = listener.RemoveNotification(n);
                // Windows takes a moment. From now on this one is none of ours, so it neither comes again nor looks as if
                // somebody had read it.
                self.known.insert(id.clone(), false);
            }
        }
    }
}

/// The id of a notification. Windows' own numbers start again after a restart, so the time is a part of it.
fn id(n: &UserNotification) -> Result<(String, i64)> {
    let time = n.CreationTime()?.UniversalTime;
    Ok((format!("{}-{time}", n.Id()?), time))
}

fn app_of(n: &UserNotification) -> Result<(String, String)> {
    let info = n.AppInfo()?;
    let name = info.DisplayInfo().and_then(|d| d.DisplayName()).map(|n| n.to_string()).unwrap_or_default();
    Ok((info.AppUserModelId()?.to_string(), name))
}

fn texts(n: &UserNotification) -> Result<Vec<String>> {
    for binding in n.Notification()?.Visual()?.Bindings()? {
        let texts: Vec<_> =
            binding.GetTextElements()?.into_iter().filter_map(|t| Some(t.Text().ok()?.to_string())).collect();
        if !texts.is_empty() {
            return Ok(texts);
        }
    }
    Ok(Vec::new())
}

/// Wakes us up when Windows writes to the notification settings.
struct Watch {
    key: HKEY,
    event: Event,
}

impl Watch {
    fn open(event: Event) -> Option<Self> {
        let path = wide(SETTINGS);
        let mut key = null_mut();
        // SAFETY: opens a key, which is closed in `drop`.
        let done = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_NOTIFY, &mut key) };
        (done == ERROR_SUCCESS).then_some(Self { key, event })
    }
    /// Asks for one more signal. Asking again while one is due does no harm.
    fn arm(&mut self) -> bool {
        let what = REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME;
        // SAFETY: the key and the event are open. This thread stays, which Windows needs for this.
        unsafe { RegNotifyChangeKeyValue(self.key, 1, what, self.event.0, 1) == ERROR_SUCCESS }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: opened in `open`.
        unsafe { RegCloseKey(self.key) };
    }
}

/// When each app that can be Teams showed its last notification, as Windows noted it.
fn teams_times() -> BTreeMap<String, u64> {
    let mut times = BTreeMap::new();
    let (path, value) = (wide(SETTINGS), wide("LastNotificationAddedTime"));
    let mut key = null_mut();
    // SAFETY: the key is closed below, and every buffer has the size that Windows is told.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut key) != ERROR_SUCCESS {
            return times;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut length = name.len() as u32;
            let done =
                RegEnumKeyExW(key, i, name.as_mut_ptr(), &mut length, null(), null_mut(), null_mut(), null_mut());
            if done != ERROR_SUCCESS {
                break;
            }
            let app = String::from_utf16_lossy(&name[..length as usize]);
            if !teams::may_be(&app) {
                continue;
            }
            let (mut time, mut size) = (0u64, 8u32);
            let to = (&raw mut time).cast();
            RegGetValueW(key, name.as_ptr(), value.as_ptr(), RRF_RT_REG_QWORD, null_mut(), to, &mut size);
            times.insert(app, time);
        }
        RegCloseKey(key);
    }
    times
}

/// These send real toasts, so they only run on GitHub's PCs: `cargo test -- --ignored`.
#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::sync::mpsc::{Receiver, channel};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::core::HSTRING;

    const TEAMS: &str = "MSTeams_8wekyb3d8bbwe!MSTeams";
    const WEB_APP: &str = "MSEdge._crx_ompifgpmddkgmclendfeacglnodjjndh";
    const OTHER: &str = "Example.Mail";
    const CONSENT: &str =
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\userNotificationListener";

    fn set(path: &str, name: &str, kind: &str, value: &str) {
        let done = Command::new("reg").args(["add", path, "/v", name, "/t", kind, "/d", value, "/f"]).output();
        assert!(done.unwrap().status.success());
    }
    fn toast(app: &str, texts: &[&str]) {
        let texts: String = texts.iter().map(|t| format!("<text>{t}</text>")).collect();
        let xml = format!("<toast><visual><binding template=\"ToastGeneric\">{texts}</binding></visual></toast>");
        let doc = XmlDocument::new().unwrap();
        doc.LoadXml(&HSTRING::from(xml)).unwrap();
        let toast = ToastNotification::CreateToastNotification(&doc).unwrap();
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app)).unwrap().Show(&toast).unwrap();
    }
    fn next(from: &Receiver<News>) -> News {
        from.recv_timeout(Duration::from_secs(10)).expect("the source tells something in time")
    }
    fn arrived(from: &Receiver<News>) -> Vec<teams::Message> {
        loop {
            match next(from) {
                News::Arrived(all) => return all,
                News::Gone(_) => {}
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    #[ignore = "sends real toasts"]
    fn real_toasts_arrive() {
        assert!(std::env::var_os("CI").is_some(), "this changes settings of Windows, so it only runs on GitHub");
        for (app, name) in [(TEAMS, "Microsoft Teams"), (WEB_APP, "Microsoft Teams"), (OTHER, "Mail")] {
            set(&format!(r"HKCU\Software\Classes\AppUserModelId\{app}"), "DisplayName", "REG_SZ", name);
        }
        set(CONSENT, "Value", "REG_SZ", "Allow");
        toast(TEAMS, &["Old Friend", "From before the start"]);
        std::thread::sleep(Duration::from_secs(2));

        let (to, from) = channel();
        let source = Source::start(move |n| {
            let _ = to.send(n);
        });
        assert_eq!(next(&from), News::Access(Access::Allowed));
        let News::Found(old) = next(&from) else { panic!("old messages come first") };
        assert!(old.iter().any(|m| m.who == "Old Friend"));

        // One at a time, and how long each takes
        let mut delays = Vec::new();
        for i in 0..20 {
            std::thread::sleep(Duration::from_millis(400));
            toast(OTHER, &["Shop", "Not for the island"]);
            let start = Instant::now();
            toast(TEAMS, &["Asha Rao", "Launch plan", &format!("Message {i}")]);
            let all = arrived(&from);
            delays.push(start.elapsed().as_millis());
            assert_eq!(all.len(), 1);
            assert_eq!((all[0].who.as_str(), all[0].place.as_str()), ("Asha Rao", "Launch plan"));
            assert_eq!(all[0].text, format!("Message {i}"));
        }
        delays.sort();
        println!("\n::notice::From toast to message: median {} ms, slowest {} ms, of 20", delays[10], delays[19]);
        assert!(delays[19] < 500, "{delays:?}");

        toast(WEB_APP, &["Ben Ito", "नमस्ते 👋"]);
        assert_eq!(arrived(&from)[0].text, "नमस्ते 👋");

        // Banners off, as many people have it
        set(&format!(r"HKCU\{SETTINGS}\{TEAMS}"), "ShowBanner", "REG_DWORD", "0");
        toast(TEAMS, &["Asha Rao", "Without a banner"]);
        let all = arrived(&from);
        assert_eq!(all[0].text, "Without a banner");

        // Windows keeps at most 20 for one app, so a burst can lose some; the last one must always come
        let start = Instant::now();
        (0..100).for_each(|i| toast(TEAMS, &["Asha Rao", &format!("Burst {i}")]));
        let mut seen = std::collections::HashSet::new();
        while !seen.contains("Burst 99") {
            for m in arrived(&from) {
                assert!(seen.insert(m.text), "no message comes twice");
            }
        }
        println!("::notice::A burst of 100 toasts: {} arrived in {} ms", seen.len(), start.elapsed().as_millis());

        // Taking one out of Windows' list
        toast(TEAMS, &["Asha Rao", "To be removed"]);
        let id = arrived(&from)[0].id.clone();
        let there = || {
            let all = UserNotificationListener::Current().unwrap().GetNotificationsAsync(NotificationKinds::Toast);
            all.unwrap().join().unwrap().into_iter().any(|n| super::id(&n).unwrap().0 == id)
        };
        assert!(there());
        source.remove(vec![id.clone()]);
        let start = Instant::now();
        while there() {
            assert!(start.elapsed() < Duration::from_secs(10), "Windows has let it go");
            std::thread::sleep(Duration::from_millis(100));
        }
        println!("Windows needed {} ms to take it out", start.elapsed().as_millis());
        source.check();
        std::thread::sleep(Duration::from_secs(2));
        assert!(
            !from.try_iter().any(|n| matches!(n, News::Gone(ids) if ids.contains(&id))),
            "nobody has read it, so it doesn't count as gone"
        );
        // Cleared by the person or by Teams
        toast(TEAMS, &["Asha Rao", "To be cleared"]);
        let id = arrived(&from)[0].id.clone();
        ToastNotificationManager::History().unwrap().ClearWithId(&HSTRING::from(TEAMS)).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        source.check();
        loop {
            if let News::Gone(ids) = next(&from)
                && ids.contains(&id)
            {
                break;
            }
        }

        // Access taken away and given back. Windows 11 allows it always, so there this can't be tried.
        set(CONSENT, "Value", "REG_SZ", "Deny");
        std::thread::sleep(Duration::from_secs(1));
        source.check();
        match from.recv_timeout(Duration::from_secs(5)) {
            Ok(News::Access(Access::Denied | Access::Broken)) => {
                set(CONSENT, "Value", "REG_SZ", "Allow");
                assert_eq!(next(&from), News::Access(Access::Allowed));
                assert!(
                    matches!(next(&from), News::Found(_)),
                    "messages from the time without access are only counted"
                );
                toast(TEAMS, &["Asha Rao", "Back again"]);
                assert_eq!(arrived(&from)[0].text, "Back again");
                println!("::notice::Losing and getting back access works");
            }
            other => println!("::warning::Taking away access did nothing: {other:?}"),
        }
    }
}
