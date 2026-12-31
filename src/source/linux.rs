//! Linux: a quiet second connection to the session bus that gets a copy of every call that shows a notification. The
//! desktop's own notifications work as before. The bus wakes this thread up, so it costs nothing while nothing happens.

use super::{Access, News, Raw, fingerprint, now, teams};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};
use zbus::MatchRule;
use zbus::blocking::{Connection, MessageIterator, connection::Builder, fdo::MonitoringProxy};
use zbus::message::{Message as Call, Type};
use zbus::zvariant::Value;

pub struct Source;

impl Source {
    pub fn start(tell: impl Fn(News) + Send + 'static) -> Self {
        std::thread::spawn(move || follow(None, tell));
        Self
    }
    /// For the demo, which reads nothing.
    pub fn none() -> Self {
        Self
    }
    /// Nothing to do: the source keeps trying by itself.
    pub fn check(&self) {}
    /// Linux keeps no list that we could take notifications from.
    pub fn remove(&self, _: Vec<String>) {}
}

/// Follows the bus for good. After a lost connection it waits a little longer each time. `address` is for tests.
fn follow(address: Option<String>, tell: impl Fn(News)) {
    let mut wait = 2;
    let mut number = 0u64;
    let mut last: VecDeque<(u64, Route, Instant)> = VecDeque::new();
    let mut state = None;
    let mut say = |new: Access| {
        if state.replace(new) != Some(new) {
            tell(News::Access(new));
        }
    };
    loop {
        if let Ok(calls) = listen(address.as_deref()) {
            say(Access::Allowed);
            wait = 2;
            for call in calls {
                let Ok(call) = call else { break };
                let Some((mut raw, route)) = read(&call) else { continue };
                number += 1;
                (raw.id, raw.time) = (number.to_string(), now());
                let Some(m) = teams::read(&raw) else { continue };
                let text = fingerprint(&[&m.who, &m.place, &m.text]);
                // A notification from a sandbox passes the bus up to three times on its way to the screen. And an app that
                // replaces its notification by the same one has nothing new to say. One with another text is shown: Teams
                // on the web can use one notification for all messages of a chat.
                let again = last.iter().any(|(t, r, at)| {
                    *t == text && at.elapsed() < Duration::from_secs(4) && (*r != route || route == Route::Replaced)
                });
                last.push_front((text, route, Instant::now()));
                last.truncate(50);
                if !again {
                    tell(News::Arrived(vec![m]));
                }
            }
        }
        say(Access::Broken);
        std::thread::sleep(Duration::from_secs(wait));
        wait = (wait * 2).min(60);
    }
}

/// Opens a connection that only listens.
fn listen(address: Option<&str>) -> zbus::Result<MessageIterator> {
    let bus = match address {
        Some(a) => Builder::address(a)?.build()?,
        None => Connection::session()?,
    };
    let rule = |interface: &'static str, member: &'static str| -> zbus::Result<MatchRule<'static>> {
        Ok(MatchRule::builder().msg_type(Type::MethodCall).interface(interface)?.member(member)?.build())
    };
    // Apps in a sandbox use the portal. Only its second call, to the desktop, says which app it was.
    let rules = [
        rule("org.freedesktop.Notifications", "Notify")?,
        rule("org.freedesktop.portal.Notification", "AddNotification")?,
        rule("org.freedesktop.impl.portal.Notification", "AddNotification")?,
    ];
    let calls = MessageIterator::from(&bus); // before the change, so nothing is missed
    MonitoringProxy::new(&bus)?.become_monitor(&rules, 0)?;
    Ok(calls)
}

type Details<'a> = HashMap<String, Value<'a>>;

/// The way a notification takes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    Direct,
    /// Direct, in the place of an earlier one
    Replaced,
    /// From a sandbox to the portal, which doesn't say which app it was
    Portal,
    /// From the portal to the desktop
    Desktop,
}

/// The notification in a call.
fn read(call: &Call) -> Option<(Raw, Route)> {
    let header = call.header();
    let body = call.body();
    if header.member()?.as_str() == "Notify" {
        type Notify<'a, N> = (String, N, String, String, String, Vec<String>, Details<'a>, i32);
        let (app, replaces, title, text, hints) = match body.deserialize::<Notify<u32>>() {
            Ok(n) => (n.0, n.1 != 0, n.3, n.4, n.6),
            // Some programs send the number that is replaced with a sign
            Err(_) => {
                let n = body.deserialize::<Notify<i32>>().ok()?;
                (n.0, n.1 != 0, n.3, n.4, n.6)
            }
        };
        let hint = |key: &str| words(hints.get(key));
        let id = hint("desktop-entry");
        let raw = Raw {
            app: if id.is_empty() { app.clone() } else { id },
            name: app,
            origin: hint("x-kde-origin-name"),
            title: plain(&title),
            lines: lines(&text),
            ..Default::default()
        };
        return Some((raw, if replaces { Route::Replaced } else { Route::Direct }));
    }
    let (app, details, route) = if header.interface()?.as_str().contains(".impl.") {
        let (app, _, details) = body.deserialize::<(String, String, Details)>().ok()?;
        (app, details, Route::Desktop)
    } else {
        ("portal".into(), body.deserialize::<(String, Details)>().ok()?.1, Route::Portal)
    };
    let (title, lines) = (words(details.get("title")), lines(&words(details.get("body"))));
    Some((Raw { app, title, lines, ..Default::default() }, route))
}

fn words(value: Option<&Value>) -> String {
    match value {
        Some(Value::Str(s)) => s.to_string(),
        Some(Value::Value(v)) => words(Some(v)),
        _ => String::new(),
    }
}

/// Browsers put the website first, in older versions as a link, and then the message after an empty line.
fn lines(body: &str) -> Vec<String> {
    let mut body = body.trim_start();
    let mut first = None;
    if body.starts_with("<a ")
        && let Some((link, rest)) = body.split_once("</a>")
        && let Some((_, site)) = link.split_once('>')
    {
        (first, body) = (Some(plain(site)), rest);
    } else if let Some((site, rest)) = body.split_once("\n\n")
        && is_host(site)
    {
        (first, body) = (Some(plain(site)), rest);
    }
    first.into_iter().chain([plain(body)]).collect()
}

/// Whether this can be the name of a website, and not the first words of a message.
fn is_host(text: &str) -> bool {
    let inner = text.trim_end_matches('/');
    inner.contains('.') && !inner.ends_with('.') && !text.contains(char::is_whitespace)
}

/// Turns the few signs that programs must write differently for the desktop back into themselves.
fn plain(text: &str) -> String {
    if !text.contains('&') {
        return text.into();
    }
    let pairs = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'"), ("&amp;", "&")];
    pairs.iter().fold(text.to_string(), |t, (from, to)| t.replace(from, to))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::teams::Message;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc;

    /// A session bus of our own, so the real desktop isn't touched.
    struct Bus(Child, String);
    impl Bus {
        fn start() -> Self {
            let mut child = Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address"])
                .stdout(Stdio::piped())
                .spawn()
                .expect("the tests need dbus-daemon (package dbus)");
            let mut address = String::new();
            BufReader::new(child.stdout.take().unwrap()).read_line(&mut address).unwrap();
            Self(child, address.trim().into())
        }
        fn connect(&self) -> Connection {
            Builder::address(self.1.as_str()).unwrap().build().unwrap()
        }
        fn follow(&self) -> mpsc::Receiver<News> {
            let (to, from) = mpsc::channel();
            let address = self.1.clone();
            std::thread::spawn(move || {
                follow(Some(address), move |n| {
                    let _ = to.send(n);
                })
            });
            assert_eq!(from.recv_timeout(Duration::from_secs(5)), Ok(News::Access(Access::Allowed)));
            from
        }
    }
    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    const NOTIFY: (&str, &str) = ("org.freedesktop.Notifications", "Notify");

    /// Sends a call without waiting for an answer: there is no desktop on this bus.
    fn send(
        c: &Connection,
        to: (&str, &str),
        body: &(impl zbus::export::serde::Serialize + zbus::zvariant::DynamicType),
    ) {
        let path = if to.1 == "Notify" { "/org/freedesktop/Notifications" } else { "/org/freedesktop/portal/desktop" };
        let name = if to.1 == "Notify" { "org.freedesktop.Notifications" } else { "org.freedesktop.portal.Desktop" };
        let call = Call::method_call(path, to.1).unwrap().destination(name).unwrap().interface(to.0).unwrap();
        c.send(&call.build(body).unwrap()).unwrap();
    }
    fn notify(c: &Connection, app: &str, title: &str, body: &str, hints: &[(&str, &str)]) {
        let hints: HashMap<&str, Value> = hints.iter().map(|(k, v)| (*k, Value::from(*v))).collect();
        let actions: Vec<&str> = vec!["default", "Activate", "settings", "Settings"];
        send(c, NOTIFY, &(app, 0u32, "", title, body, actions, hints, -1i32));
    }
    fn next(from: &mpsc::Receiver<News>) -> Message {
        match from.recv_timeout(Duration::from_secs(5)) {
            Ok(News::Arrived(mut all)) if all.len() == 1 => all.remove(0),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn notifications_arrive_from_every_kind_of_teams() {
        let bus = Bus::start();
        let from = bus.follow();
        let c = bus.connect();
        let check = |title: &str, text: &str| {
            let m = next(&from);
            assert_eq!((m.who.as_str(), m.text.as_str()), (title, text));
        };
        // Things that must not come through, and must not stop the source
        notify(&c, "Google Chrome", "Shop", "shop.example.com\n\nSale", &[("desktop-entry", "google-chrome")]);
        notify(&c, "Firefox", "Mail", "You have mail", &[("desktop-entry", "firefox")]);
        send(&c, NOTIFY, &("odd", 1u8));

        notify(
            &c,
            "Google Chrome",
            "Asha Rao",
            "teams.microsoft.com\n\nLunch at one?",
            &[("desktop-entry", "google-chrome")],
        );
        check("Asha Rao", "Lunch at one?");
        let link = "<a href=\"https://teams.cloud.microsoft/\">teams.cloud.microsoft</a>\n\nFish &amp; chips &lt;3";
        notify(&c, "Microsoft Edge", "Ben Ito", link, &[("desktop-entry", "microsoft-edge")]);
        check("Ben Ito", "Fish & chips <3");
        notify(&c, "Microsoft Edge", "Ben Ito", "On KDE", &[("x-kde-origin-name", "teams.microsoft.com")]);
        check("Ben Ito", "On KDE");
        let web_app = [("desktop-entry", "msedge-cifhbcnohmdccbgoicgdjpfamggdegmo-Default")];
        notify(&c, "Microsoft Teams", "Asha Rao", "From the installed web app", &web_app);
        check("Asha Rao", "From the installed web app");
        notify(&c, "Teams for Linux", "Asha Rao", "First\n\nSecond part", &[("desktop-entry", "teams-for-linux")]);
        check("Asha Rao", "First Second part");
        notify(&c, "teams-for-linux", "", "", &[]);
        notify(&c, "teams-for-linux", "मीरा", "नमस्ते 👋", &[]);
        check("मीरा", "नमस्ते 👋");
        // A number with a sign, as some programs send it
        let none: HashMap<&str, Value> = HashMap::new();
        send(&c, NOTIFY, &("teams-for-linux", 0i32, "", "Ben", "Signed", Vec::<&str>::new(), none, -1i32));
        check("Ben", "Signed");
        let details: HashMap<&str, Value> =
            [("title", "Asha Rao".into()), ("body", "teams.live.com\n\nThrough the portal".into())].into();
        send(&c, ("org.freedesktop.portal.Notification", "AddNotification"), &("abc", details));
        check("Asha Rao", "Through the portal");
        let details: HashMap<&str, Value> = [("title", "Asha Rao".into()), ("body", "From the sandbox".into())].into();
        let to = ("org.freedesktop.impl.portal.Notification", "AddNotification");
        send(&c, to, &("com.github.IsmaelMartinez.teams_for_linux", "abc", details));
        // Some desktops then pass it on once more as a usual one
        notify(
            &c,
            "Teams",
            "Asha Rao",
            "From the sandbox",
            &[("desktop-entry", "com.github.IsmaelMartinez.teams_for_linux")],
        );
        check("Asha Rao", "From the sandbox");
        // The same notification again, in the place of the first one, and then one with another text
        for text in ["Replaced", "Replaced", "Replaced by something new"] {
            let none: HashMap<&str, Value> = HashMap::new();
            send(&c, NOTIFY, &("teams-for-linux", 7u32, "", "Ben", text, Vec::<&str>::new(), none, -1i32));
        }
        check("Ben", "Replaced");
        check("Ben", "Replaced by something new");
        assert!(from.recv_timeout(Duration::from_millis(200)).is_err(), "nothing else came");
    }

    #[test]
    fn a_burst_arrives_whole_and_quickly() {
        let bus = Bus::start();
        let from = bus.follow();
        let c = bus.connect();
        let start = Instant::now();
        for i in 0..200 {
            notify(&c, "teams-for-linux", "Asha Rao", &format!("Message {i}"), &[]);
        }
        for i in 0..200 {
            assert_eq!(next(&from).text, format!("Message {i}"));
        }
        println!("200 notifications in {:?}", start.elapsed());
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_lost_bus_is_noticed() {
        let bus = Bus::start();
        let from = bus.follow();
        drop(bus);
        assert_eq!(from.recv_timeout(Duration::from_secs(5)), Ok(News::Access(Access::Broken)));
    }
}
