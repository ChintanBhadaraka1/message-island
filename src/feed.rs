//! What to show and what is unread: a plain list of rules without an interface, a clock of its own or anything from the
//! system. Texts live only here, in memory, and only the last 20 of them.

use crate::chosen::Chosen;
use crate::source::teams::{Kind, Message};
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Texts that are kept
pub const KEPT: usize = 20;
/// More unread messages than this are not counted one by one.
const COUNTED: usize = 999;
/// Notifications that are remembered, so none is shown twice
const REMEMBERED: usize = 1500;
/// More conversations than this are told in one card.
const IN_A_ROW: usize = 3;
/// The Teams app and a browser can both show the same message, at most this many milliseconds apart.
const ECHO: i64 = 10_000;
/// A notification that goes away sooner than this has only timed out. Later, somebody has read or closed it.
const TIMED_OUT: i64 = 30_000;

/// One message in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub message: Message,
    pub read: bool,
}

/// What the island grows for.
#[derive(Clone, Debug, PartialEq)]
pub enum Card {
    /// The newest message of a conversation, and how many came together
    One { message: Message, count: usize },
    /// Too many conversations at once
    Many { messages: usize, chats: usize },
}

/// A message as it is remembered: enough to know it again, without its text.
struct Seen {
    id: String,
    text: u64,
    app: String,
    time: i64,
}

#[derive(Default)]
pub struct Feed {
    /// Whose messages may be shown. The others are kept out of everything, but stay among the last 20 while there is room,
    /// so they can still be chosen.
    chosen: Chosen,
    entries: VecDeque<Entry>,
    /// Ids of unread messages with their time, also of those whose text is gone already; newest first
    unread: VecDeque<(String, i64)>,
    seen: VecDeque<Seen>,
    waiting: Vec<Card>,
    showing: Option<Card>,
}

fn print(m: &Message) -> u64 {
    let mut h = DefaultHasher::new();
    (&m.who, &m.place, &m.text).hash(&mut h);
    h.finish()
}

impl Feed {
    pub fn chosen(&self) -> &Chosen {
        &self.chosen
    }
    /// From now on, only messages from these names are shown. What the others wrote no longer counts as new.
    pub fn choose(&mut self, chosen: Chosen) {
        let before = self.chosen.active();
        self.chosen = chosen;
        let wants = |m: &Message| self.chosen.wants(m);
        for e in self.entries.iter_mut().filter(|e| !wants(&e.message)) {
            e.read = true;
        }
        if self.chosen.active() {
            // Nobody knows any more who wrote those that are not among the last 20
            let kept = |id: &str| self.entries.iter().find(|e| e.message.id == id).map_or(before, |e| !e.read);
            self.unread.retain(|(id, _)| kept(id));
            self.waiting.retain(|c| matches!(c, Card::One { message, .. } if wants(message)));
        }
    }

    /// Takes over messages that were there before the start: they are counted, but no card comes up for them.
    pub fn found(&mut self, messages: Vec<Message>) {
        for m in messages {
            self.take(m);
        }
    }

    /// New messages, oldest first. True: the card that is on now has changed.
    pub fn arrived(&mut self, messages: Vec<Message>, quiet: bool) -> bool {
        let mut changed = false;
        for m in messages {
            // A notification that the app has changed also changes in its card.
            let on = self.showing.is_some();
            for (i, card) in self.showing.iter_mut().chain(&mut self.waiting).enumerate() {
                if let Card::One { message, .. } = card
                    && message.id == m.id
                    && *message != m
                {
                    *message = m.clone();
                    changed |= i == 0 && on;
                    break;
                }
            }
            if self.take(m.clone()) && !quiet {
                changed |= self.queue(m);
            }
        }
        changed
    }

    /// Puts a made-up message in line for a card, without a place in the list.
    pub fn sample(&mut self, m: Message) {
        self.waiting.insert(0, Card::One { message: m, count: 1 });
    }

    /// Adds a message to the list. False: it was there already, or nobody wants to see it.
    fn take(&mut self, m: Message) -> bool {
        let text = print(&m);
        if let Some(old) = self.seen.iter_mut().find(|s| s.id == m.id) {
            // The app has changed its notification. The new text goes into the list, without another card.
            if old.text != text {
                old.text = text;
                if let Some(e) = self.entries.iter_mut().find(|e| e.message.id == m.id) {
                    e.message = m;
                }
            }
            return false;
        }
        let echo = self.seen.iter().any(|s| s.text == text && s.app != m.app && (s.time - m.time).abs() < ECHO);
        self.seen.push_front(Seen { id: m.id.clone(), text, app: m.app.clone(), time: m.time });
        self.seen.truncate(REMEMBERED);
        if echo {
            return false;
        }
        let wanted = self.chosen.wants(&m);
        if wanted {
            self.unread.push_front((m.id.clone(), m.time));
            self.unread.truncate(COUNTED + 1);
        }
        let at = self.entries.iter().position(|e| e.message.time <= m.time).unwrap_or(self.entries.len());
        self.entries.insert(at, Entry { message: m, read: !wanted });
        if self.entries.len() > KEPT {
            let other = self.entries.iter().rposition(|e| !self.chosen.wants(&e.message));
            self.entries.remove(other.unwrap_or(KEPT));
        }
        wanted
    }

    /// Puts a message in line for a card, together with others from the same conversation.
    fn queue(&mut self, m: Message) -> bool {
        let joins = |c: &Card| match c {
            Card::One { message, .. } => {
                message.chat() == m.chat() && (message.kind == Kind::Call) == (m.kind == Kind::Call)
            }
            Card::Many { .. } => false,
        };
        let in_card = self.showing.as_ref().is_some_and(joins);
        let slot = if in_card { self.showing.as_mut() } else { self.waiting.iter_mut().find(|c| joins(c)) };
        if let Some(Card::One { message, count }) = slot {
            (*message, *count) = (m, *count + 1);
            return in_card;
        }
        let card = Card::One { message: m, count: 1 };
        let call = |c: &Card| matches!(c, Card::One { message, .. } if message.kind == Kind::Call);
        if call(&card) {
            let after = self.waiting.iter().take_while(|c| call(c)).count();
            self.waiting.insert(after, card); // somebody is waiting for an answer
            return false;
        }
        self.waiting.push(card);
        // Too many: one card for all of them, instead of a long parade
        let calls = self.waiting.iter().take_while(|c| call(c)).count();
        if self.waiting.len() - calls > IN_A_ROW {
            let rest = self.waiting.split_off(calls);
            let (mut messages, mut chats) = (0, 0);
            for c in rest {
                let (m, n) = match c {
                    Card::One { count, .. } => (count, 1),
                    Card::Many { messages, chats } => (messages, chats),
                };
                (messages, chats) = (messages + m, chats + n);
            }
            self.waiting.push(Card::Many { messages, chats });
        }
        false
    }

    /// The system no longer has these notifications. Returns whether anything changed.
    pub fn gone(&mut self, ids: &[String], now: i64) -> bool {
        let read: Vec<String> = self
            .unread
            .iter()
            .filter(|(id, time)| now - time >= TIMED_OUT && ids.contains(id))
            .map(|(id, _)| id.clone())
            .collect();
        self.mark(|id| read.iter().any(|r| r == id))
    }

    fn mark(&mut self, which: impl Fn(&str) -> bool) -> bool {
        let before = self.unread.len();
        self.unread.retain(|(id, _)| !which(id));
        for e in self.entries.iter_mut().filter(|e| which(&e.message.id)) {
            e.read = true;
        }
        before != self.unread.len()
    }

    // ---- What the person does

    /// Opened in Teams, so its whole conversation counts as read.
    pub fn open(&mut self, id: &str) {
        let Some(e) = self.entries.iter().find(|e| e.message.id == id) else { return };
        let chat = e.message.chat().to_string();
        let of_chat: Vec<String> =
            self.entries.iter().filter(|e| e.message.chat() == chat).map(|e| e.message.id.clone()).collect();
        self.mark(|id| of_chat.iter().any(|c| c == id));
    }
    /// Takes one message off the list.
    pub fn dismiss(&mut self, id: &str) {
        self.mark(|i| i == id);
        self.entries.retain(|e| e.message.id != id);
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.unread.clear();
        self.drop_cards();
    }
    pub fn read_all(&mut self) {
        self.mark(|_| true);
    }

    // ---- Cards

    /// The next card, if one is waiting. It stays the current one until the next call.
    pub fn next_card(&mut self) -> Option<Card> {
        self.showing = if self.waiting.is_empty() { None } else { Some(self.waiting.remove(0)) };
        self.showing.clone()
    }
    pub fn card(&self) -> Option<&Card> {
        self.showing.as_ref()
    }
    pub fn is_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }
    /// Forgets all cards, for a pause or a full-screen app. The messages stay in the list.
    pub fn drop_cards(&mut self) {
        self.waiting.clear();
        self.showing = None;
    }

    // ---- The list

    /// Newest first
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| self.chosen.wants(&e.message))
    }
    pub fn unread(&self) -> usize {
        self.unread.len()
    }
}

/// The number for a small badge.
pub fn short(count: usize) -> String {
    if count > COUNTED { format!("{COUNTED}+") } else { count.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: usize, who: &str, text: &str) -> Message {
        Message {
            id: id.to_string(),
            time: 1_000_000 + id as i64,
            who: who.into(),
            text: text.into(),
            app: "teams".into(),
            ..Default::default()
        }
    }
    fn cards(f: &mut Feed) -> Vec<Card> {
        std::iter::from_fn(|| f.next_card()).collect()
    }

    #[test]
    fn a_message_is_shown_once() {
        let mut f = Feed::default();
        f.arrived(vec![message(1, "Asha", "Hi")], false);
        assert_eq!(f.next_card(), Some(Card::One { message: message(1, "Asha", "Hi"), count: 1 }));
        assert_eq!(f.next_card(), None);
        f.arrived(vec![message(1, "Asha", "Hi")], false);
        assert_eq!((f.next_card(), f.unread(), f.entries().count()), (None, 1, 1));
    }

    #[test]
    fn old_messages_are_only_counted() {
        let mut f = Feed::default();
        f.found(vec![message(1, "Asha", "Hi"), message(2, "Ben", "Hello")]);
        assert_eq!((f.unread(), f.next_card()), (2, None));
        // The system still has them the next time
        f.arrived(vec![message(1, "Asha", "Hi"), message(3, "Asha", "New")], false);
        assert_eq!((f.unread(), cards(&mut f).len()), (3, 1));
    }

    #[test]
    fn a_changed_notification_only_changes_the_list() {
        let mut f = Feed::default();
        f.arrived(vec![message(1, "Asha", "Hi")], false);
        f.next_card();
        assert!(f.arrived(vec![message(1, "Asha", "Hi there")], false), "the card changes as well");
        assert!(matches!(f.card(), Some(Card::One { message, count: 1 }) if message.text == "Hi there"));
        assert!(!f.arrived(vec![message(1, "Asha", "Hi there")], false));
        assert_eq!((f.unread(), f.next_card()), (1, None));
        assert_eq!(f.entries().next().unwrap().message.text, "Hi there");
    }

    #[test]
    fn the_same_message_from_app_and_browser_is_one() {
        let mut f = Feed::default();
        let twin = Message { app: "msedge".into(), ..message(2, "Asha", "Hi") };
        f.arrived(vec![message(1, "Asha", "Hi"), twin], false);
        assert_eq!((f.unread(), cards(&mut f).len()), (1, 1));
        // But two times the same words in one app are two messages
        f.arrived(vec![message(3, "Ben", "ok"), message(4, "Ben", "ok")], false);
        assert_eq!(f.unread(), 3);
    }

    #[test]
    fn one_conversation_is_one_card() {
        let mut f = Feed::default();
        f.arrived(vec![message(1, "Asha", "One"), message(2, "Asha", "Two")], false);
        assert_eq!(f.next_card(), Some(Card::One { message: message(2, "Asha", "Two"), count: 2 }));
        assert!(f.arrived(vec![message(3, "Asha", "Three")], false), "the card that is on changes");
        assert_eq!(f.card(), Some(&Card::One { message: message(3, "Asha", "Three"), count: 3 }));
        assert!(!f.arrived(vec![message(4, "Ben", "Hello")], false) && f.is_waiting());
    }

    #[test]
    fn a_group_chat_keeps_together() {
        let mut f = Feed::default();
        let group = |id, who: &str| Message { place: "Launch".into(), ..message(id, who, "x") };
        f.arrived(vec![group(1, "Asha"), group(2, "Ben"), message(3, "Asha", "private")], false);
        assert_eq!(cards(&mut f).len(), 2);
    }

    #[test]
    fn a_burst_becomes_one_card() {
        let mut f = Feed::default();
        f.arrived((0..100).map(|i| message(i, &format!("Person {}", i % 25), "x")).collect(), false);
        assert_eq!(f.unread(), 100);
        let all = cards(&mut f);
        assert!(all.len() <= IN_A_ROW, "{all:?}");
        let told: usize = all.iter().map(|c| if let Card::Many { messages, .. } = c { *messages } else { 1 }).sum();
        assert!(told > 90 && f.entries().count() == KEPT);
        assert_eq!(f.entries().next().unwrap().message.id, "99", "newest first");
    }

    #[test]
    fn a_call_goes_first_and_is_never_folded_away() {
        let mut f = Feed::default();
        let call = Message { kind: Kind::Call, ..message(50, "Asha", "Incoming call") };
        let mut all: Vec<Message> = (0..9).map(|i| message(i, &format!("Person {i}"), "x")).collect();
        all.insert(4, call.clone());
        f.arrived(all, false);
        assert_eq!(f.next_card(), Some(Card::One { message: call, count: 1 }));
    }

    #[test]
    fn a_pause_counts_without_cards() {
        let mut f = Feed::default();
        f.arrived(vec![message(1, "Asha", "Hi")], true);
        assert_eq!((f.unread(), f.next_card()), (1, None));
    }

    #[test]
    fn read_elsewhere_means_read_here() {
        let mut f = Feed::default();
        f.arrived(vec![message(1, "Asha", "Hi"), message(2, "Ben", "Hi")], false);
        assert!(!f.gone(&["1".into()], 1_005_000), "it only timed out");
        assert_eq!(f.unread(), 2);
        assert!(f.gone(&["1".into(), "77".into()], 1_100_000));
        assert_eq!(f.unread(), 1);
        assert!(f.entries().any(|e| e.message.id == "1" && e.read), "it stays in the list");
    }

    #[test]
    fn opening_dismissing_and_clearing() {
        let mut f = Feed::default();
        f.arrived(vec![message(1, "Asha", "1"), message(2, "Ben", "2"), message(3, "Asha", "3")], false);
        f.open("3");
        assert_eq!((f.unread(), f.entries().count()), (1, 3));
        f.dismiss("2");
        assert_eq!((f.unread(), f.entries().count()), (0, 2));
        f.dismiss("nothing");
        f.open("nothing");
        f.clear();
        assert_eq!((f.entries().count(), f.is_waiting(), f.card()), (0, false, None));
        // Cleared messages don't come back, even if the system still has them
        f.arrived(vec![message(1, "Asha", "1")], false);
        assert_eq!((f.unread(), f.entries().count()), (0, 0));
    }

    fn only(names: &str) -> Chosen {
        Chosen::new(names.into(), true)
    }

    #[test]
    fn others_leave_no_trace_once_somebody_is_chosen() {
        let mut f = Feed::default();
        f.choose(only("Asha"));
        let call = Message { kind: Kind::Call, ..message(3, "Ben", "Incoming call") };
        f.arrived(vec![message(1, "Ben", "x"), message(2, "Asha", "Hi"), call], false);
        assert_eq!((f.unread(), f.entries().count()), (1, 1));
        assert_eq!(cards(&mut f), [Card::One { message: message(2, "Asha", "Hi"), count: 1 }]);
        // Everybody again: what was left out can be seen, but it isn't new
        f.choose(Chosen::new("Asha".into(), false));
        assert_eq!((f.unread(), f.entries().count(), f.next_card()), (1, 3, None));
        f.arrived(vec![message(1, "Ben", "x"), message(4, "Ben", "y")], false);
        assert_eq!((f.unread(), cards(&mut f).len()), (2, 1));
    }

    #[test]
    fn choosing_later_takes_the_others_away() {
        let mut f = Feed::default();
        f.arrived(vec![message(1, "Ben", "x"), message(2, "Asha", "Hi"), message(3, "Omar", "y")], false);
        f.choose(only("Asha"));
        assert_eq!((f.unread(), f.entries().count(), cards(&mut f).len()), (1, 1, 1));
        f.choose(only("Omar"));
        assert_eq!((f.unread(), f.entries().count()), (0, 1));
        f.choose(only(""));
        assert_eq!(f.entries().count(), 3, "nobody is chosen, so everything is shown");
    }

    #[test]
    fn a_noisy_group_does_not_push_out_the_chosen() {
        let mut f = Feed::default();
        f.choose(only("Asha"));
        f.arrived(vec![message(0, "Asha", "Hi")], false);
        f.arrived((1..100).map(|i| message(i, "Ben", &i.to_string())).collect(), false);
        assert_eq!((f.unread(), f.entries().count(), f.entries.len()), (1, 1, KEPT));
        f.arrived((100..130).map(|i| message(i, "Asha", &i.to_string())).collect(), false);
        assert_eq!((f.unread(), f.entries().count(), f.entries.len()), (31, KEPT, KEPT));
        f.choose(only("Asha\nOmar"));
        assert_eq!(f.unread(), 31, "another name changes nothing for those that were there");
    }

    #[test]
    fn counting_has_an_end() {
        let mut f = Feed::default();
        f.arrived((0..3000).map(|i| message(i, "Asha", &i.to_string())).collect(), false);
        assert_eq!(short(f.unread()), "999+");
        assert_eq!(short(7), "7");
        f.read_all();
        assert_eq!(f.unread(), 0);
    }
}
