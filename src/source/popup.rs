//! Windows: finds the message in the banner that the Teams app draws itself. Its inside isn't documented and can change
//! with every version of Teams, so this works on a plain copy of what a screen reader would be told, goes by what is a
//! text and where it stands, and finds nothing when there is nothing to read.

/// The kinds of parts that matter here, with the numbers that Windows gives them
pub mod kind {
    pub const BUTTON: i32 = 50000;
    pub const COMBO_BOX: i32 = 50003;
    pub const EDIT: i32 = 50004;
    pub const IMAGE: i32 = 50006;
    pub const LIST_ITEM: i32 = 50007;
    pub const MENU_ITEM: i32 = 50011;
    pub const TEXT: i32 = 50020;
    pub const DOCUMENT: i32 = 50030;
    pub const SPLIT_BUTTON: i32 = 50031;
    pub const TITLE_BAR: i32 = 50037;
}

/// One part of the window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub kind: i32,
    pub name: String,
    pub id: String,
    pub class: String,
    /// Left, top, right and bottom on the screen
    pub area: [i32; 4],
    pub hidden: bool,
    pub children: Vec<Node>,
}

impl Node {
    fn width(&self) -> i32 {
        self.area[2].saturating_sub(self.area[0])
    }
    fn height(&self) -> i32 {
        self.area[3].saturating_sub(self.area[1])
    }
    /// Texts for screen readers alone are often a single pixel, or outside the window.
    fn is_seen(&self) -> bool {
        !self.hidden && self.width() > 2 && self.height() > 2
    }
    fn is_button(&self) -> bool {
        matches!(self.kind, kind::BUTTON | kind::SPLIT_BUTTON | kind::MENU_ITEM)
    }
}

/// What a banner says: the first line, and the lines below it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub title: String,
    pub lines: Vec<String>,
}

/// The messages in a banner, from top to bottom. Most have one.
pub fn read(root: &Node) -> Vec<Said> {
    // The parts around the page have names as well, such as its address.
    let page = document(root);
    let root = page.unwrap_or(root);
    let mut items = Vec::new();
    find_items(root, &mut items);
    let several: Vec<Said> = items.iter().filter_map(|i| said(i, false)).collect();
    if items.len() > 1 && !several.is_empty() { several } else { said(root, page.is_some()).into_iter().collect() }
}

fn document(node: &Node) -> Option<&Node> {
    if node.kind == kind::DOCUMENT { Some(node) } else { node.children.iter().find_map(document) }
}

fn find_items<'a>(node: &'a Node, items: &mut Vec<&'a Node>) {
    if node.kind == kind::LIST_ITEM {
        return items.push(node);
    }
    node.children.iter().for_each(|c| find_items(c, items));
}

fn said(node: &Node, names_count: bool) -> Option<Said> {
    let mut pieces = Vec::new();
    collect(node, false, &mut pieces);
    let mut rows = rows(pieces);
    if rows.is_empty() {
        // Perhaps the whole banner is one big button
        let mut pieces = Vec::new();
        for b in buttons(node).iter().filter(|b| b.width() > node.width() / 2 && b.height() > node.height() / 3) {
            collect(b, true, &mut pieces);
        }
        rows = self::rows(pieces);
    }
    if rows.is_empty() {
        // Or its text is only in the name of a part of the page
        let names = node.children.iter().map(longest_name);
        let name = names.max_by_key(|n| n.chars().count()).unwrap_or_default();
        return (names_count && !name.is_empty()).then(|| Said { title: String::new(), lines: vec![name] });
    }
    let title = rows.remove(0);
    Some(Said { title, lines: rows })
}

/// The pieces of text that can be seen, in reading order, without the buttons and the field for an answer.
fn collect<'a>(node: &'a Node, inside_button: bool, out: &mut Vec<&'a Node>) {
    if matches!(node.kind, kind::EDIT | kind::COMBO_BOX | kind::IMAGE | kind::TITLE_BAR)
        || node.is_button() && !inside_button
    {
        return;
    }
    // A text can have the same text once more inside, line by line.
    if node.kind == kind::TEXT && node.is_seen() && !node.name.trim().is_empty() {
        return out.push(node);
    }
    node.children.iter().for_each(|c| collect(c, inside_button, out));
}

fn buttons(node: &Node) -> Vec<&Node> {
    if node.is_button() {
        return vec![node];
    }
    node.children.iter().flat_map(buttons).collect()
}

fn longest_name(node: &Node) -> String {
    if matches!(node.kind, kind::EDIT | kind::COMBO_BOX | kind::TITLE_BAR | kind::IMAGE)
        || node.is_button() && !node.children.is_empty()
    {
        return String::new();
    }
    // A short name of a button is what it does, such as "Close".
    let own = node.name.trim();
    let counts = node.is_seen() && !is_header(own) && !(node.is_button() && own.chars().count() < 16);
    let own = if counts { own.to_string() } else { String::new() };
    let all = node.children.iter().map(longest_name).chain([own]);
    all.max_by_key(|n| n.chars().count()).unwrap_or_default()
}

/// Pieces next to each other are one line: a name in a message, a link and an emoji are pieces of their own.
fn rows(pieces: Vec<&Node>) -> Vec<String> {
    let mut rows: Vec<Vec<&Node>> = Vec::new();
    for piece in pieces {
        let same = rows.last().and_then(|r| r.last()).is_some_and(|last| {
            let shared = last.area[3].min(piece.area[3]).saturating_sub(last.area[1].max(piece.area[1]));
            shared.saturating_mul(2) > last.height().min(piece.height())
        });
        match rows.last_mut() {
            Some(row) if same => row.push(piece),
            _ => rows.push(vec![piece]),
        }
    }
    let count = rows.len();
    let mut lines: Vec<String> = Vec::new();
    for (i, mut row) in rows.into_iter().enumerate() {
        if i < 2 && count > 1 && row.len() > 1 {
            row.retain(|p| !is_time(&p.name)); // next to the sender, and never a message of its own
        }
        let mut line = String::new();
        let mut end = None;
        for p in row {
            // Pieces without a gap belong to one word, such as a name and the comma after it
            if end.is_some_and(|e: i32| p.area[0].abs_diff(e) > 1) {
                line.push(' ');
            }
            line += &p.name;
            end = Some(p.area[2]);
        }
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !line.is_empty() {
            lines.push(line);
        }
    }
    if lines.first().is_some_and(|l| is_header(l)) {
        lines.remove(0);
    }
    lines
}

/// The name of the app, which can stand above the message
fn is_header(line: &str) -> bool {
    ["", "microsoft teams", "teams", "microsoft teams notification", "notification", "notifications"]
        .contains(&line.trim().to_lowercase().as_str())
}

/// "10:42", "9.05 pm" or "now"
fn is_time(piece: &str) -> bool {
    let piece = piece.trim().to_lowercase();
    if ["now", "just now"].contains(&piece.as_str()) {
        return true;
    }
    let clock = piece.trim_end_matches(|c: char| c.is_whitespace() || "apm.".contains(c));
    let parts: Vec<&str> = clock.split([':', '.']).collect();
    parts.len() == 2 && parts.iter().all(|p| (1..=2).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
}

// ---- What is new

/// What a banner has shown so far, to tell each message once. Times are in milliseconds on any clock that only goes on.
#[derive(Default)]
pub struct Shown {
    /// What was there at the last look, and with which number
    now: Vec<(Said, u32)>,
    /// Read once, but it may still be changing
    pending: Option<Vec<Said>>,
    /// Told lately
    told: Vec<(Said, i64)>,
}

/// The same words within this time are the same message, for example because the banner moved or was drawn again.
const AGAIN: i64 = 1500;

impl Shown {
    /// Takes over what the banner says now. Returns messages that are new or have changed, with their numbers, and
    /// whether it should be looked at again at once.
    pub fn look(&mut self, said: Vec<Said>, at: i64, next: &mut u32) -> (Vec<(Said, u32)>, bool) {
        if said.is_empty() || said.iter().eq(self.now.iter().map(|n| &n.0)) {
            return (Vec::new(), false); // being drawn, or nothing has changed
        }
        // Parts of it can come one after the other, so it counts when it looks the same twice.
        if self.pending.as_ref() != Some(&said) {
            self.pending = Some(said);
            return (Vec::new(), true);
        }
        self.pending = None;
        self.told.retain(|t| at - t.1 < AGAIN);
        let mut before = std::mem::take(&mut self.now);
        let mut news = Vec::new();
        for s in said {
            let same = before.iter().position(|b| b.0 == s);
            let grown = || before.iter().position(|b| grew(&b.0, &s));
            let number = if let Some(i) = same {
                before.remove(i).1
            } else if let Some(i) = grown() {
                let number = before.remove(i).1;
                news.push((s.clone(), number));
                number
            } else {
                *next = next.wrapping_add(1);
                if !self.told.iter().any(|t| t.0 == s) {
                    news.push((s.clone(), *next));
                }
                *next
            };
            self.told.push((s.clone(), at));
            self.now.push((s, number));
        }
        (news, false)
    }

    /// The numbers of the messages that it shows now
    pub fn numbers(&self) -> impl Iterator<Item = u32> {
        self.now.iter().map(|n| n.1)
    }
    /// The banner has gone. If it comes back at once, it's the same one.
    pub fn closed(&mut self, at: i64) {
        self.pending = None;
        self.told.extend(self.now.drain(..).map(|n| (n.0, at)));
    }
}

/// Whether the second is the first with more text: the sender was there before the message.
fn grew(old: &Said, new: &Said) -> bool {
    let (a, b) = (old.lines.join("\n"), new.lines.join("\n"));
    old.title == new.title && b.len() > a.len() && a.is_empty()
}

// ---- For a report

/// A text with every letter and number blanked out, which shows its shape and not what it says. Words that belong to
/// Teams itself stay.
pub fn blank(text: &str) -> String {
    const OWN: [&str; 14] = [
        "microsoft teams",
        "close",
        "dismiss",
        "reply",
        "send",
        "accept",
        "decline",
        "more options",
        "notification",
        "notifications",
        "incoming call",
        "missed call",
        "now",
        "settings",
    ];
    let text = text.trim();
    if OWN.contains(&text.to_lowercase().as_str()) {
        return text.into();
    }
    let hide = |c: char| match c {
        _ if c.is_numeric() => '0',
        ' ' | '|' | ',' | '.' | ':' | '-' | '(' | ')' | '·' | '+' | '/' => c,
        _ => 'x',
    };
    let mut out: String = text.chars().take(60).map(hide).collect();
    if text.chars().count() > 60 {
        out.push_str("...");
    }
    out
}

/// The tree with its texts blanked out, one part on each line.
pub fn describe(root: &Node) -> String {
    fn add(n: &Node, depth: usize, corner: (i32, i32), out: &mut String) {
        use std::fmt::Write;
        if out.len() > 12_000 {
            return;
        }
        let (x, y) = (n.area[0].saturating_sub(corner.0), n.area[1].saturating_sub(corner.1));
        let name = blank(&n.name);
        // An id can have a name or an address in it, but its first word tells enough.
        let id: String = n.id.chars().take_while(char::is_ascii_alphabetic).take(28).collect();
        let class: String =
            n.class.chars().take_while(|c| c.is_ascii_alphabetic() || "-_".contains(*c)).take(40).collect();
        let _ = write!(out, "{:1$}{2} '{name}' at {x},{y} size {3}x{4}", "", depth, n.kind, n.width(), n.height());
        for (what, value) in [("id", id), ("class", class)] {
            if !value.is_empty() {
                let _ = write!(out, " {what}={value}");
            }
        }
        out.push_str(if n.hidden { " hidden\n" } else { "\n" });
        n.children.iter().for_each(|c| add(c, depth + 1, corner, out));
    }
    let mut out = String::new();
    add(root, 0, (root.area[0], root.area[1]), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GROUP: i32 = 50026;
    use kind::DOCUMENT;

    fn part(kind: i32, name: &str, area: [i32; 4], children: Vec<Node>) -> Node {
        Node { kind, name: name.into(), area, children, ..Default::default() }
    }
    fn text(name: &str, x: i32, y: i32) -> Node {
        part(kind::TEXT, name, [x, y, x + name.chars().count() as i32 * 7, y + 18], vec![])
    }
    fn button(name: &str, x: i32) -> Node {
        part(kind::BUTTON, name, [x, 10, x + 24, 34], vec![])
    }
    /// A banner as a window with a web page in it
    fn banner(parts: Vec<Node>) -> Node {
        let all = [0, 0, 360, 130];
        part(50032, "Microsoft Teams", all, vec![part(DOCUMENT, "Microsoft Teams", all, parts)])
    }
    fn lines(root: &Node) -> Vec<Vec<String>> {
        read(root).into_iter().map(|s| [vec![s.title], s.lines].concat()).collect()
    }

    #[test]
    fn a_message_has_its_sender_and_its_text() {
        let b = banner(vec![
            part(kind::IMAGE, "Profile picture of Asha Rao", [10, 40, 42, 72], vec![]),
            text("Asha Rao", 60, 40),
            text("10:42", 300, 41),
            text("Lunch at one?", 60, 62),
            button("Close", 330),
            part(kind::EDIT, "Type a quick reply", [10, 90, 350, 120], vec![text("Type a quick reply", 20, 95)]),
        ]);
        assert_eq!(lines(&b), [["Asha Rao", "Lunch at one?"]]);
    }

    #[test]
    fn a_group_has_three_lines_and_a_header_is_left_out() {
        let b = banner(vec![part(
            GROUP,
            "",
            [0, 0, 360, 130],
            vec![
                text("Microsoft Teams", 30, 10),
                button("Close", 330),
                text("Ben Ito", 60, 40),
                text("Launch plan", 60, 60),
                text("Can you look at page 3?", 60, 80),
            ],
        )]);
        assert_eq!(lines(&b), [["Ben Ito", "Launch plan", "Can you look at page 3?"]]);
    }

    #[test]
    fn names_and_links_inside_a_message_stay_in_their_line() {
        let b = banner(vec![
            text("Ben Ito", 60, 40),
            part(
                GROUP,
                "",
                [60, 60, 350, 78],
                vec![
                    text("Hi ", 60, 60),
                    part(50005, "Asha", [81, 60, 109, 78], vec![text("Asha", 81, 60)]),
                    text(", see", 109, 60),
                    text("this", 150, 60),
                ],
            ),
        ]);
        assert_eq!(lines(&b), [["Ben Ito", "Hi Asha, see this"]]);
    }

    #[test]
    fn a_time_can_be_the_message() {
        let b = banner(vec![text("Asha Rao", 60, 40), text("now", 300, 40), text("10:30", 60, 62)]);
        assert_eq!(lines(&b), [["Asha Rao", "10:30"]]);
        assert!(is_time("9:05 PM") && is_time("21.05") && !is_time("10:30 ok") && !is_time("3.5.1") && !is_time("am"));
    }

    #[test]
    fn hidden_hints_are_not_read() {
        let mut far = text("Press Enter to open", 60, 20);
        far.hidden = true;
        let tiny = part(kind::TEXT, "New notification", [0, 0, 1, 1], vec![]);
        let b = banner(vec![tiny, far, text("Asha Rao", 60, 40), text("Hi", 60, 62)]);
        assert_eq!(lines(&b), [["Asha Rao", "Hi"]]);
    }

    #[test]
    fn one_big_button_is_a_banner_too() {
        let inside = vec![text("Asha Rao", 60, 40), text("Hi", 60, 62)];
        let big = part(kind::BUTTON, "Asha Rao Hi", [0, 30, 360, 130], inside);
        let b = banner(vec![text("Microsoft Teams", 10, 8), button("Close", 330), big]);
        assert_eq!(lines(&b), [["Asha Rao", "Hi"]]);
        let b = banner(vec![part(GROUP, "Asha Rao: Lunch at one?", [0, 0, 360, 130], vec![button("Close", 330)])]);
        assert_eq!(lines(&b), [["", "Asha Rao: Lunch at one?"]]);
    }

    #[test]
    fn several_messages_in_one_banner_are_several() {
        let item = |who: &str, y| {
            part(kind::LIST_ITEM, "", [0, y, 360, y + 60], vec![text(who, 60, y), text("Hi", 60, y + 20)])
        };
        assert_eq!(lines(&banner(vec![item("Asha", 0), item("Ben", 60)])), [["Asha", "Hi"], ["Ben", "Hi"]]);
    }

    #[test]
    fn an_empty_or_odd_window_says_nothing() {
        // While the page is loading, only its address is there
        let all = [0, 0, 360, 130];
        let address = "https://teams.microsoft.com/v2/notification with a name";
        let frame = |inside| part(50033, "Microsoft Teams", all, vec![part(50033, address, all, inside)]);
        assert!(read(&frame(vec![])).is_empty());
        assert!(read(&frame(vec![part(DOCUMENT, address, all, vec![])])).is_empty());
        assert!(read(&Node::default()).is_empty());
        assert!(read(&banner(vec![button("Close", 330)])).is_empty());
        let turned = part(kind::TEXT, "x", [i32::MAX / 2, 50, 0, 0], vec![]);
        assert!(read(&banner(vec![turned])).is_empty());
    }

    fn one(title: &str, line: &str) -> Vec<Said> {
        vec![Said { title: title.into(), lines: if line.is_empty() { vec![] } else { vec![line.into()] } }]
    }
    fn told(s: &mut Shown, said: Vec<Said>, at: i64, next: &mut u32) -> Vec<(String, u32)> {
        let (mut news, again) = s.look(said.clone(), at, next);
        if again {
            news = s.look(said, at + 50, next).0;
        }
        news.into_iter().map(|(s, n)| (s.lines.join(" "), n)).collect()
    }

    #[test]
    fn each_message_is_told_once() {
        let (mut s, mut n) = (Shown::default(), 0);
        assert_eq!(told(&mut s, one("Asha", "Hi"), 0, &mut n), [("Hi".to_string(), 1)]);
        assert!(
            told(&mut s, one("Asha", "Hi"), 300, &mut n).is_empty() && told(&mut s, vec![], 400, &mut n).is_empty()
        );
        assert_eq!(told(&mut s, one("Asha", "Are you there?"), 900, &mut n), [("Are you there?".to_string(), 2)]);
        // Gone for a moment while it moves
        s.closed(1000);
        assert!(told(&mut s, one("Asha", "Are you there?"), 1200, &mut n).is_empty());
        assert_eq!(s.numbers().count(), 1);
        // The same words later are another message
        s.closed(6000);
        assert_eq!(told(&mut s, one("Asha", "Are you there?"), 9000, &mut n).len(), 1);
    }

    #[test]
    fn a_banner_that_fills_up_is_one_message() {
        let (mut s, mut n) = (Shown::default(), 0);
        assert!(s.look(one("Asha", ""), 0, &mut n).1, "half a banner waits for a second look");
        assert_eq!(told(&mut s, one("Asha", "Hi"), 40, &mut n), [("Hi".to_string(), 1)]);
        let mut s = Shown::default();
        assert_eq!(told(&mut s, one("Ben", ""), 0, &mut n), [(String::new(), 2)]);
        assert_eq!(told(&mut s, one("Ben", "Slow"), 500, &mut n), [("Slow".to_string(), 2)], "the same number again");
    }

    #[test]
    fn a_second_message_below_the_first_is_new() {
        let (mut s, mut n) = (Shown::default(), 0);
        told(&mut s, one("Asha", "Hi"), 0, &mut n);
        let both = [one("Ben", "Hello"), one("Asha", "Hi")].concat();
        assert_eq!(told(&mut s, both, 2000, &mut n), [("Hello".to_string(), 2)]);
        assert!(told(&mut s, one("Ben", "Hello"), 5000, &mut n).is_empty());
    }

    #[test]
    fn a_report_shows_no_text() {
        let mut b =
            banner(vec![text("Asha Rao", 60, 40), text("Call +49 30 123, ok? é 山", 60, 62), button("Close", 330)]);
        b.children[0].children[0].id = "author-asha.rao@example.com".into();
        b.children[0].children[1].id = "msg_1790".into();
        let d = describe(&b);
        assert!(d.contains("'xxxx xxx' at 60,40") && d.contains("'Close'") && d.contains("'Microsoft Teams'"), "{d}");
        assert!(d.contains("xxxx +00 00 000, xxx x x") && d.contains("id=msg\n"), "{d}");
        for secret in ["Asha", "asha", "Call", "49", "1790", "山"] {
            assert!(!d.contains(secret), "{secret} in {d}");
        }
    }
}
