//! Which notifications come from Teams, and what they say. The systems only hand over a few lines of text, and Teams
//! writes them in the language of the person, so nothing here depends on English words except the small sign for calls.

use super::Raw;

/// A message, a call or another notice from Teams.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Message {
    /// Stays the same as long as the system keeps the notification.
    pub id: String,
    /// Milliseconds since 1970
    pub time: i64,
    pub kind: Kind,
    pub who: String,
    /// The group chat, channel or meeting, if the notification has a line for it.
    pub place: String,
    pub text: String,
    /// The app that showed it. The same message can come from the Teams app and from a browser.
    pub app: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Message,
    Call,
    MissedCall,
    Meeting,
}

impl Message {
    /// Messages with the same value belong to one conversation.
    pub fn chat(&self) -> &str {
        if self.place.is_empty() { &self.who } else { &self.place }
    }
}

/// App ids that start with one of these are Teams itself: the new app with its work profile, the older app for private
/// use, the classic app, and "Teams for Linux".
const APPS: [&str; 7] = [
    "msteams_8wekyb3d8bbwe!",
    "microsoftteams_8wekyb3d8bbwe!",
    "com.squirrel.teams.teams",
    "com.microsoft.teams",
    "teams-for-linux",
    "teams_for_linux",
    "com.github.ismaelmartinez.teams_for_linux",
];

/// Teams installed as an app from Edge or Chrome: teams.microsoft.com and teams.cloud.microsoft. The id is made from the
/// address, so it's the same on every computer.
const WEB_APPS: [&str; 2] = ["cifhbcnohmdccbgoicgdjpfamggdegmo", "ompifgpmddkgmclendfeacglnodjjndh"];

/// The names that an installed web app or an older Linux app gives itself.
const NAMES: [&str; 6] = [
    "microsoft teams",
    "teams for linux",
    "microsoft teams classic",
    "microsoft teams (pwa)",
    "microsoft teams (work or school)",
    "microsoft teams - preview",
];

const SITES: [&str; 6] = [
    "teams.microsoft.com",
    "teams.cloud.microsoft",
    "teams.live.com",
    "gov.teams.microsoft.us",
    "dod.teams.microsoft.us",
    "teams.microsoftonline.cn",
];

/// Whether an app id belongs to a browser. Only then a website at the end of a notification can be trusted.
fn is_browser(app: &str) -> bool {
    // The last one is Firefox on Windows, which has a number for a name there.
    const BROWSERS: [&str; 18] = [
        "msedge",
        "microsoft-edge",
        "microsoft.edge",
        "microsoft edge",
        "edgemac",
        "chrome",
        "chromium",
        "brave",
        "vivaldi",
        "opera",
        "yandex",
        "thorium",
        "whale",
        "firefox",
        "librewolf",
        "zen browser",
        "company.thebrowser",
        "308046b0af4a39cb",
    ];
    BROWSERS.iter().any(|b| app.contains(b))
}

/// Whether this is exactly the website of Teams, such as "teams.microsoft.com" or "https://teams.live.com/". A link to a
/// meeting is not: anybody can send that, in any app.
fn is_site(word: &str) -> bool {
    let word = word.trim().to_lowercase();
    let host = word.strip_prefix("https://").unwrap_or(&word);
    let host = host.strip_suffix('/').unwrap_or(host);
    SITES.iter().any(|s| host == *s || host.strip_suffix(s).is_some_and(|sub| sub.ends_with('.') && !sub.contains('/')))
}

/// A last line that only says which website it is: "teams.microsoft.com" or "via teams.microsoft.com".
fn is_site_line(line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    words.len() <= 2 && words.last().is_some_and(|w| is_site(w))
}
/// Whether this can only be the name of a website.
fn is_host(line: &str) -> bool {
    let line = line.trim_end_matches('/');
    line.contains('.') && !line.ends_with('.') && !line.contains(char::is_whitespace)
}

/// Whether the system's own names for an app say that it is Teams. This needs no look at the text.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_teams(app: &str, name: &str) -> bool {
    let (app, name) = (app.trim().to_lowercase(), name.trim().to_lowercase());
    is_own(&app) || NAMES.contains(&name.as_str()) || is_web_app(&app)
}
fn is_own(app: &str) -> bool {
    APPS.iter().any(|a| app.starts_with(a) || app.split_once('_').is_some_and(|(_, rest)| rest.starts_with(a)))
}

/// Reads a notification. None: it isn't from Teams.
pub fn read(raw: &Raw) -> Option<Message> {
    let (app, name) = (raw.app.trim().to_lowercase(), raw.name.trim().to_lowercase());
    let mut lines: Vec<&str> = raw.lines.iter().map(|l| l.trim()).collect();

    let own = is_own(&app);
    let web_app = is_web_app(&app);
    let mut teams = own || web_app || NAMES.contains(&name.as_str()) || is_site(&raw.origin);
    // Browsers put the website before the message, or in a last line of its own. In any other app such a line is only
    // something that a person wrote. The web app may have the line or not, so there a text must be left over.
    let browser = is_browser(&app) || is_browser(&name) || web_app;
    let spare = !web_app || lines.len() > 1;
    if (browser || app == "portal") && !own && spare && lines.first().is_some_and(|l| is_site(l)) {
        teams = true;
        lines.remove(0);
    } else if browser
        && !own
        && lines.len() > 1
        && !lines.first().is_some_and(|l| is_host(l))
        && lines.last().is_some_and(|l| is_site_line(l))
    {
        teams = true;
        lines.pop();
    }
    if !teams {
        return None;
    }

    let title = clean(&raw.title, 120);
    let mut lines: Vec<String> = lines.into_iter().map(|l| clean(l, 400)).filter(|l| !l.is_empty()).collect();
    let kind = kind(std::iter::once(&title).chain(&lines));
    // With three parts, the one in the middle says where it was written.
    let place = if lines.len() > 1 && lines[0].chars().count() <= 80 { lines.remove(0) } else { String::new() };
    let text = clean(&lines.join(" "), 400);
    if title.is_empty() && text.is_empty() && place.is_empty() {
        return None; // nothing to show
    }
    let who = if title.is_empty() { "Teams".into() } else { title };
    Some(Message { id: raw.id.clone(), time: raw.time, kind, who, place, text, app })
}

/// Whether notifications of this app id can be from Teams. Used before reading them, so it says yes in doubt.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn may_be(app: &str) -> bool {
    let app = app.to_lowercase();
    app.contains("teams") || app.contains("_crx_")
}

fn is_web_app(app: &str) -> bool {
    // "MSEdge._crx_<id>.<profile>", "chrome-<id>-Default" or "com.google.Chrome.app.<id>". Windows can cut the id short.
    app.split(['.', '-', '_', '!']).any(|part| part.len() >= 20 && WEB_APPS.iter().any(|id| id.starts_with(part)))
}

/// Takes out what could upset the layout, makes every run of white space one space, and cuts the text to a safe length.
pub fn clean(text: &str, most: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut space = false;
    for c in text.chars() {
        // Marks that turn the direction of all text after them, invisible fillers, and control characters
        let hidden =
            matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{200b}' | '\u{2060}');
        if c.is_whitespace() || (c.is_control() && !hidden) {
            space = !out.is_empty();
            continue;
        }
        if hidden {
            continue;
        }
        if count + usize::from(space) >= most {
            // Don't leave half an emoji or a letter without its accent
            while out.ends_with(|c| matches!(c, '\u{200d}' | '\u{fe0f}' | '\u{300}'..='\u{36f}' | ' ')) {
                out.pop();
            }
            out.push('…');
            break;
        }
        if std::mem::take(&mut space) {
            out.push(' ');
            count += 1;
        }
        out.push(c);
        count += 1;
    }
    out
}

/// Recognises calls and meetings by the usual words in some languages. It only chooses the sign and how long the card
/// stays; the text itself is always shown as it came.
fn kind<'a>(lines: impl Iterator<Item = &'a String>) -> Kind {
    const MISSED: [&str; 16] = [
        "missed call",
        "you missed a call",
        "verpasster anruf",
        "entgangener anruf",
        "appel manqué",
        "llamada perdida",
        "chiamata persa",
        "chamada perdida",
        "gemiste oproep",
        "missat samtal",
        "ubesvart anrop",
        "ubesvaret opkald",
        "nieodebrane połączenie",
        "пропущенный звонок",
        "不在着信",
        "未接来电",
    ];
    const CALL: [&str; 27] = [
        "incoming call",
        "incoming video call",
        "incoming audio call",
        "incoming teams call",
        "is calling you",
        "is calling",
        "eingehender anruf",
        "ruft sie an",
        "ruft an",
        "appel entrant",
        "vous appelle",
        "llamada entrante",
        "te está llamando",
        "chiamata in arrivo",
        "ti sta chiamando",
        "chamada recebida",
        "chamada a chegar",
        "inkomende oproep",
        "inkomend gesprek",
        "inkommande samtal",
        "innkommende anrop",
        "indgående opkald",
        "połączenie przychodzące",
        "входящий звонок",
        "इनकमिंग कॉल",
        "着信",
        "来电",
    ];
    const MEETING: [&str; 14] = [
        "meeting started",
        "meeting has started",
        "meeting is starting",
        "meeting starting",
        "meeting now",
        "started a meeting",
        "invited you to a meeting",
        "is inviting you to a meeting",
        "besprechung hat begonnen",
        "réunion a commencé",
        "la reunión ha comenzado",
        "la riunione è iniziata",
        "a reunião começou",
        "vergadering is gestart",
    ];
    let mut found = Kind::Message;
    for line in lines.filter(|l| l.chars().count() <= 90) {
        let line = line.to_lowercase();
        let line = line.trim_end_matches(['.', '!', '…', '。']);
        // At the start or the end of a line, so that "I had a missed call from the bank yesterday" is only a message
        let says = |words: &[&str]| words.iter().any(|w| line.starts_with(w) || line.ends_with(w));
        if says(&MISSED) {
            return Kind::MissedCall;
        }
        if says(&CALL) {
            found = Kind::Call;
        } else if found == Kind::Message && says(&MEETING) {
            found = Kind::Meeting;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(app: &str, name: &str, title: &str, lines: &[&str]) -> Raw {
        Raw {
            id: "1".into(),
            app: app.into(),
            name: name.into(),
            title: title.into(),
            lines: lines.iter().map(|l| l.to_string()).collect(),
            ..Default::default()
        }
    }
    fn from(app: &str, name: &str) -> bool {
        read(&raw(app, name, "Asha Rao", &["Lunch at one?"])).is_some()
    }

    #[test]
    fn teams_is_recognised_on_every_system() {
        for app in [
            "MSTeams_8wekyb3d8bbwe!MSTeams",
            "MSTeams_8wekyb3d8bbwe!MSTeams.Work",
            "MicrosoftTeams_8wekyb3d8bbwe!MicrosoftTeams",
            "com.squirrel.Teams.Teams",
            "MSEdge._crx_cifhbcnohmdccbgoicgdjpfamggdegmo",
            "Chrome._crx_ompifgpmddkgmclendfeacglnodjjndh.Profile1",
            "MSEdge._crx__cifhbcnohmdccbgoicgdjpfa",
            "msedge-cifhbcnohmdccbgoicgdjpfamggdegmo-Default",
            "com.microsoft.edgemac.app.ompifgpmddkgmclendfeacglnodjjndh",
            "com.microsoft.teams2",
            "com.microsoft.teams",
            "teams-for-linux",
            "teams-for-linux_teams-for-linux",
            "com.github.IsmaelMartinez.teams_for_linux",
        ] {
            assert!(from(app, ""), "{app}");
        }
        assert!(from("", "Teams for Linux") && from("com.apple.Safari.WebApp.1", "Microsoft Teams"));
    }

    #[test]
    fn only_some_apps_are_worth_a_look() {
        assert!(may_be("MSTeams_8wekyb3d8bbwe!MSTeams") && may_be("MSEdge._crx_cifhbcnohmdccbgoicgdjpfamggdegmo"));
        assert!(!may_be("MSEdge") && !may_be("Microsoft.Outlook"));
        assert!(is_teams("MSTeams_8wekyb3d8bbwe!MSTeams", "") && is_teams("MSEdge._crx_abc", "Microsoft Teams"));
        assert!(
            !is_teams("MSEdge._crx_abcdefghijklmnopabcdefghijklmnop", "Gmail")
                && !is_teams("Contoso.MyTeams", "My Teams")
        );
    }

    #[test]
    fn other_apps_are_never_shown() {
        for (app, name) in [
            ("", ""),
            ("MSEdge", "Microsoft Edge"),
            ("Chrome", "Google Chrome"),
            ("firefox", "Firefox"),
            ("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", "WhatsApp"),
            ("Chrome._crx_abcdefghijklmnopabcdefghijklmnop", "Mail"),
            ("Chrome._crx_cifhbcno", ""),
            ("com.example.myteams", "My Teams"),
            ("org.gnome.Software", "Software"),
        ] {
            assert!(!from(app, name), "{app} {name}");
        }
        // Somebody writes about Teams in another app
        assert_eq!(read(&raw("WhatsApp", "", "Ben", &["Join at", "teams.microsoft.com"])), None);
        assert_eq!(read(&raw("Slack", "Slack", "Ben", &["teams.microsoft.com", "is down"])), None);
        let link = "https://teams.microsoft.com/l/meetup-join/19:x join now";
        for app in ["Slack", "Chrome", "portal"] {
            assert_eq!(read(&raw(app, "", "Ben", &["app.slack.com", "try teams.microsoft.com"])), None);
            assert_eq!(read(&raw(app, "", "Ben", &["teams.microsoft.com is down"])), None);
            assert_eq!(read(&raw(app, "", "Ben", &[link])), None);
            assert_eq!(read(&raw(app, "", "Ben", &["app.slack.com", link])), None);
            assert_eq!(read(&raw(app, "", "Ben", &["app.slack.com", "https://teams.microsoft.com/l/x"])), None);
        }
        assert_eq!(read(&raw("Chrome", "", "Ben", &["see teams.microsoft.com for it", "mail.example.com"])), None);
        assert_eq!(read(&raw("Chrome", "", "x", &["hello", "teams.microsoft.com.evil.example"])), None);
        assert_eq!(read(&raw("Chrome", "", "x", &["evilteams.microsoft.com", "hello"])), None);
    }

    #[test]
    fn browsers_name_the_website() {
        for lines in [
            vec!["teams.microsoft.com", "Slides are ready"],
            vec!["https://teams.cloud.microsoft/", "Slides are ready"],
            vec!["Slides are ready", "teams.live.com"],
            vec!["Slides are ready", "via teams.microsoft.com"],
        ] {
            let m = read(&raw("MSEdge", "Microsoft Edge", "Ben Ito", &lines)).unwrap();
            assert_eq!((m.who.as_str(), m.place.as_str(), m.text.as_str()), ("Ben Ito", "", "Slides are ready"));
        }
        let hint =
            Raw { origin: "teams.microsoft.com".into(), ..raw("google-chrome", "Google Chrome", "Ben", &["Hi"]) };
        assert_eq!(read(&hint).unwrap().text, "Hi");
    }

    #[test]
    fn every_name_of_edge_and_chrome_is_a_browser() {
        for (app, name) in [
            ("microsoft-edge", "Microsoft Edge"),
            ("", "Microsoft Edge"),
            ("com.microsoft.Edge", ""),
            ("google-chrome", "Google Chrome"),
            ("com.google.Chrome", ""),
            ("chromium-browser", "Chromium"),
            ("brave-browser", "Brave"),
            ("portal", ""),
        ] {
            assert!(read(&raw(app, name, "Ben", &["teams.microsoft.com", "Hi"])).is_some(), "{app} {name}");
        }
    }

    #[test]
    fn a_link_in_a_message_stays() {
        let link = "https://teams.microsoft.com/l/meetup-join/19:x";
        for text in [link, "teams.microsoft.com", "https://teams.microsoft.com/l/x join now"] {
            let m = read(&raw("MSTeams_8wekyb3d8bbwe!MSTeams", "Microsoft Teams", "Ben", &[text])).unwrap();
            assert_eq!((m.who.as_str(), m.text.as_str()), ("Ben", text));
        }
        let m = read(&raw("Chrome", "", "Ben", &["teams.microsoft.com", link])).unwrap();
        assert_eq!(m.text, link);
        for text in ["teams.microsoft.com is down", "teams.microsoft.com"] {
            let m = read(&raw("msedge-cifhbcnohmdccbgoicgdjpfamggdegmo-Default", "", "Ben", &[text])).unwrap();
            assert_eq!(m.text, text);
        }
    }

    #[test]
    fn three_parts_have_a_place() {
        let teams = |title: &str, lines: &[&str]| read(&raw("com.microsoft.teams2", "", title, lines)).unwrap();
        let m = teams("Asha Rao", &["Launch plan", "Can you look at page 3?"]);
        assert_eq!(
            (m.place.as_str(), m.text.as_str(), m.chat()),
            ("Launch plan", "Can you look at page 3?", "Launch plan")
        );
        let m = teams("Asha Rao", &["Hello"]);
        assert_eq!((m.place.as_str(), m.chat()), ("", "Asha Rao"));
        let long = "a long first paragraph ".repeat(6);
        let m = teams("Asha Rao", &[&long, "and a second one"]);
        assert!(m.place.is_empty() && m.text.ends_with("and a second one"));
    }

    #[test]
    fn odd_notifications_do_no_harm() {
        let teams = |title: &str, lines: &[&str]| read(&raw("com.microsoft.teams2", "", title, lines));
        assert_eq!(teams("", &[]), None);
        assert_eq!(teams(" \n", &["\u{200b}", "\t"]), None);
        assert_eq!(teams("", &["Only a text"]).unwrap().who, "Teams");
        assert_eq!(teams("Asha", &[]).unwrap().text, "");
        let m = teams("<b>Asha</b>", &["a\r\n\r\nb\0c <img src=x>"]).unwrap();
        assert_eq!((m.who.as_str(), m.text.as_str()), ("<b>Asha</b>", "a b c <img src=x>"));
        assert_eq!(teams("A\u{202e}bc", &["x"]).unwrap().who, "Abc");
        let huge = "é😀".repeat(100_000);
        let m = teams(&huge, &[&huge]).unwrap();
        assert!(m.who.chars().count() <= 121 && m.text.chars().count() <= 401);
        // Joined emoji keep their joiners
        assert_eq!(teams("Asha", &["👩‍💻 ok"]).unwrap().text, "👩‍💻 ok");
    }

    #[test]
    fn cutting_leaves_no_half_characters() {
        assert_eq!(clean("abc def", 4), "abc…");
        assert_eq!(clean("👩\u{200d}💻", 2), "👩…");
        assert_eq!(clean("  a  b ", 9), "a b");
        assert_eq!(clean("שלום עולם", 99), "שלום עולם");
    }

    #[test]
    fn calls_and_meetings_get_their_sign() {
        let kind = |title: &str, line: &str| read(&raw("com.microsoft.teams2", "", title, &[line])).unwrap().kind;
        assert_eq!(kind("Asha Rao", "Incoming call"), Kind::Call);
        assert_eq!(kind("Asha Rao is calling you", ""), Kind::Call);
        assert_eq!(kind("Asha Rao", "Eingehender Anruf"), Kind::Call);
        assert_eq!(kind("Missed call", "Asha Rao"), Kind::MissedCall);
        assert_eq!(kind("Weekly sync", "Meeting started"), Kind::Meeting);
        assert_eq!(kind("Asha Rao", "I had a missed call from the bank"), Kind::Message);
        assert_eq!(kind("Asha Rao", "call me"), Kind::Message);
    }
}
