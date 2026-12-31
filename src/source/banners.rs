//! macOS: finds the notifications in Notification Center's window. That window is only known as a tree of parts, and Apple
//! changes it from version to version, so this works on a plain copy of the tree, knows several shapes, and finds nothing
//! when it knows none.

use super::{Raw, fingerprint};

/// One part of the window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub subrole: String,
    pub id: String,
    /// What a screen reader would say: "App, Title, Subtitle, Text"
    pub description: String,
    pub value: String,
    /// Contains the bundle id of the app
    pub stack: String,
    pub children: Vec<Node>,
}

/// A banner on the screen, or an old notification when Notification Center is open. Both look the same.
#[derive(Clone, Debug, PartialEq)]
pub struct Banner {
    /// Tells it from the others
    pub key: String,
    /// The fingerprint of its text
    pub text: u64,
    /// macOS gave it an id of its own, which it keeps for good.
    pub lasting: bool,
    pub raw: Raw,
}

pub fn find(node: &Node) -> Vec<Banner> {
    let mut found = Vec::new();
    look(node, &mut found, 0);
    found
}

fn look(node: &Node, found: &mut Vec<Banner>, depth: usize) {
    if depth > 24 {
        return;
    }
    let is_banner = node.subrole.starts_with("AXNotificationCenter")
        && (node.subrole.contains("Banner") || node.subrole.contains("Alert"));
    let before = found.len();
    if is_banner && !node.subrole.ends_with("Stack") {
        found.extend(read(node));
        return;
    }
    for child in &node.children {
        look(child, found, depth + 1);
    }
    // A stack has its texts in itself, or in the banners inside
    if is_banner && found.len() == before {
        found.extend(read(node));
    }
}

fn read(node: &Node) -> Option<Banner> {
    let part = |name: &str| text(node, name, 0).unwrap_or_default();
    let (title, subtitle, body) = (part("title"), part("subtitle"), part("body"));
    let mut raw = Raw { app: app(node), ..Default::default() };
    if title.is_empty() && body.is_empty() {
        // Some versions keep the texts to themselves, and only the description is left.
        let mut parts = node.description.split(", ");
        raw.name = parts.next()?.trim().into();
        raw.title = parts.next()?.trim().into();
        let rest = parts.collect::<Vec<_>>().join(", ");
        raw.lines = vec![rest];
    } else {
        raw.name = node.description.split(", ").next().unwrap_or_default().trim().into();
        raw.title = title;
        raw.lines = [subtitle, body].into_iter().filter(|t| !t.is_empty()).collect();
    }
    let text = fingerprint(&[&raw.title, &raw.lines.join("\n")]);
    let lasting = !node.id.is_empty();
    Some(Banner { key: if lasting { node.id.clone() } else { text.to_string() }, text, lasting, raw })
}

/// The text of the part with this name.
fn text(node: &Node, name: &str, depth: usize) -> Option<String> {
    if depth > 12 {
        return None;
    }
    for child in &node.children {
        if child.id == name {
            let text = if child.value.is_empty() { &child.description } else { &child.value };
            return Some(text.clone());
        }
        if let Some(found) = text(child, name, depth + 1) {
            return Some(found);
        }
    }
    None
}

/// The bundle id, which stands behind some other letters, here or in a part inside.
fn app(node: &Node) -> String {
    let own = node.stack.find("com.").map(|at| node.stack[at..].to_string());
    own.or_else(|| node.children.iter().map(app).find(|a| !a.is_empty())).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::teams;

    fn node(subrole: &str, id: &str, children: Vec<Node>) -> Node {
        Node { subrole: subrole.into(), id: id.into(), children, ..Default::default() }
    }
    fn words(id: &str, value: &str) -> Node {
        Node { id: id.into(), value: value.into(), ..Default::default() }
    }
    fn window(children: Vec<Node>) -> Node {
        let area = node("", "", children);
        node("AXSystemDialog", "", vec![node("AXHostingView", "", vec![node("", "", vec![area])])])
    }
    const STACK: &str = "0123456789ABCDEF-com.microsoft.teams2";

    #[test]
    fn a_banner_with_named_texts() {
        let banner = Node {
            description: "Microsoft Teams, Asha Rao, Launch plan, Page 3, please".into(),
            stack: STACK.into(),
            ..node(
                "AXNotificationCenterBanner",
                "5C2B",
                vec![words("title", "Asha Rao"), words("subtitle", "Launch plan"), words("body", "Page 3, please")],
            )
        };
        let found = find(&window(vec![banner]));
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].raw.app.as_str(), found[0].raw.name.as_str()),
            ("com.microsoft.teams2", "Microsoft Teams")
        );
        let m = teams::read(&found[0].raw).unwrap();
        assert_eq!((m.who.as_str(), m.place.as_str(), m.text.as_str()), ("Asha Rao", "Launch plan", "Page 3, please"));
    }

    /// Saved from macOS 26.7.3 on 31 Dec 2026, with the name of the app that showed it changed to Teams.
    #[test]
    fn the_real_tree_of_macos_26() {
        let banner = Node {
            description: "Microsoft Teams, Asha Rao, Launch plan, Lunch at one?".into(),
            ..node(
                "AXNotificationCenterBanner",
                "3F7DC66A-25D1-48DA-85AA-A6F7202869C6",
                vec![words("title", "Asha Rao"), words("subtitle", "Launch plan"), words("body", "Lunch at one?")],
            )
        };
        let alert = Node {
            description: "Login Items, App Background Activity, “x.sh” can run in the background.".into(),
            ..node(
                "AXNotificationCenterAlert",
                "12707F51-1ABE-4E13-9267-BD051FFADA21",
                vec![words("title", "App Background Activity"), words("body", "“x.sh” can run in the background.")],
            )
        };
        let list = node("", "AXNotificationListItems", vec![alert, banner]);
        let widgets = node("", "widgets-overlay-view", vec![]);
        let weather = Node { description: "Weather".into(), ..node("", "widget-local:com.apple.weather", vec![]) };
        let tree = node(
            "",
            "",
            vec![
                node(
                    "AXSystemDialog",
                    "",
                    vec![node("AXHostingView", "", vec![node("", "", vec![node("", "", vec![list]), widgets])])],
                ),
                node("AXUnknown", "", vec![node("AXHostingView", "", vec![weather])]),
            ],
        );
        let found = find(&tree);
        assert_eq!(found.len(), 2);
        assert_eq!(teams::read(&found[0].raw), None);
        let m = teams::read(&found[1].raw).unwrap();
        assert_eq!((m.who.as_str(), m.place.as_str(), m.text.as_str()), ("Asha Rao", "Launch plan", "Lunch at one?"));
    }

    #[test]
    fn a_banner_with_only_a_description() {
        let banner = Node {
            description: "Microsoft Teams, Asha Rao, Lunch at one, or later?".into(),
            ..node("AXNotificationCenterAlert", "", vec![])
        };
        let found = find(&window(vec![banner]));
        let m = teams::read(&found[0].raw).unwrap();
        assert_eq!((m.who.as_str(), m.text.as_str()), ("Asha Rao", "Lunch at one, or later?"));
    }

    #[test]
    fn the_app_is_found_when_the_title_says_the_same() {
        let banner = |description: &str, parts| Node {
            description: description.into(),
            ..node("AXNotificationCenterBanner", "1", parts)
        };
        let same = banner(
            "Microsoft Teams, Microsoft Teams, You are in",
            vec![words("title", "Microsoft Teams"), words("body", "You are in")],
        );
        let none = banner("Microsoft Teams, You are in", vec![words("body", "You are in")]);
        for b in [same, none] {
            assert!(teams::read(&find(&window(vec![b]))[0].raw).is_some());
        }
    }

    #[test]
    fn stacks_count_once() {
        let inner = |id: &str, text: &str| Node {
            stack: STACK.into(),
            ..node("AXNotificationCenterAlert", id, vec![words("title", "Asha Rao"), words("body", text)])
        };
        let full = node("AXNotificationCenterAlertStack", "", vec![inner("1", "One"), inner("2", "Two")]);
        assert_eq!(find(&window(vec![full])).len(), 2);
        let flat = Node {
            stack: STACK.into(),
            ..node(
                "AXNotificationCenterAlertStack",
                "9",
                vec![words("header", "Teams"), words("title", "Asha Rao"), words("body", "Three")],
            )
        };
        let found = find(&window(vec![flat]));
        assert_eq!((found.len(), found[0].raw.title.as_str()), (1, "Asha Rao"));
    }

    #[test]
    fn other_notifications_are_left_out() {
        let banner = |app: &str| Node {
            description: format!("{app}, Ben, Hello"),
            ..node("AXNotificationCenterBanner", "", vec![words("title", "Ben"), words("body", "Hello")])
        };
        let other = find(&window(vec![banner("Mail")]));
        assert_eq!(teams::read(&other[0].raw), None);
    }

    #[test]
    fn unknown_shapes_are_quiet() {
        assert!(find(&Node::default()).is_empty());
        assert!(find(&window(vec![node("AXNotificationCenterBanner", "", vec![])])).is_empty());
        let odd =
            Node { description: "ü".into(), ..node("AXNotificationCenterBanner", "", vec![words("title", "x")]) };
        assert_eq!(find(&window(vec![odd])).len(), 1);
        let deep = (0..500).fold(Node::default(), |n, _| node("", "", vec![n]));
        assert!(find(&deep).is_empty());
    }
}
