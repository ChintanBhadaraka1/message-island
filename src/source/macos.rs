//! macOS: there is no way for an app to be told about the notifications of others, so this watches the banners that
//! Notification Center shows, through the Accessibility interface. macOS tells us when something changes there. The
//! notification database is never read.

use super::banners::{self, Banner, Node};
use super::teams::{self, Message};
use super::{Access, News, Raw, now};
use objc2_app_kit::NSRunningApplication;
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFRetained, CFRunLoop, CFRunLoopSource, CFString, CFType,
};
use objc2_core_foundation::{ConcreteType, kCFRunLoopDefaultMode};
use objc2_foundation::NSString;
use std::collections::{HashSet, VecDeque};
use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

type Observer = *mut CFType;
type Callback = unsafe extern "C" fn(Observer, *const CFType, *const CFString, *mut c_void);

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: *const CFDictionary) -> u8;
    static kAXTrustedCheckOptionPrompt: &'static CFString;
    fn AXUIElementCreateApplication(pid: i32) -> *mut CFType;
    fn AXUIElementSetMessagingTimeout(element: *const CFType, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(element: *const CFType, name: *const CFString, out: *mut *mut CFType) -> i32;
    fn AXObserverCreate(pid: i32, callback: Callback, out: *mut Observer) -> i32;
    fn AXObserverAddNotification(o: Observer, element: *const CFType, name: *const CFString, data: *mut c_void) -> i32;
    fn AXObserverGetRunLoopSource(o: Observer) -> *const CFRunLoopSource;
}

const CENTER: &str = "com.apple.notificationcenterui";

/// Something changed in Notification Center's window.
static CHANGED: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn changed(_: Observer, _: *const CFType, _: *const CFString, _: *mut c_void) {
    CHANGED.store(true, Ordering::SeqCst);
}

/// Asks for the Accessibility permission. This also puts the app in the list of System Settings.
pub fn ask() {
    let yes = CFBoolean::new(true);
    // SAFETY: a constant of macOS, and a dictionary that lives through the call.
    unsafe {
        let options = CFDictionary::<CFString, CFBoolean>::from_slices(&[kAXTrustedCheckOptionPrompt], &[yes]);
        AXIsProcessTrustedWithOptions((&raw const *options).cast());
    }
}

pub struct Source;

impl Source {
    pub fn start(tell: impl Fn(News) + Send + 'static) -> Self {
        std::thread::spawn(move || follow(tell, teams::read));
        Self
    }
    /// For the demo, which reads nothing.
    pub fn none() -> Self {
        Self
    }
    /// Nothing to do: only banners can be seen, and they come by themselves.
    pub fn check(&self) {}
    pub fn remove(&self, _: Vec<String>) {}
}

/// `read` says what a notification means; the tests use another one.
fn follow(tell: impl Fn(News), read: impl Fn(&Raw) -> Option<Message>) {
    let mut state = None;
    let mut say = |new: Access| {
        if state.replace(new) != Some(new) {
            tell(News::Access(new));
        }
    };
    let mut memory = Memory::default();
    let mut missing = 0;
    loop {
        // SAFETY: only asks.
        if unsafe { AXIsProcessTrusted() } == 0 {
            say(Access::Denied);
            std::thread::sleep(Duration::from_secs(2));
            continue;
        }
        let Some(center) = objc2::rc::autoreleasepool(|_| Center::open()) else {
            // It can take a moment after the login until Notification Center runs.
            missing += 1;
            if missing > 5 {
                say(Access::Broken);
            }
            std::thread::sleep(Duration::from_secs(2));
            continue;
        };
        missing = 0;
        say(Access::Allowed);
        let mut first = true; // what is on the screen now belongs to the time before the start
        while center.lives() {
            let tree = objc2::rc::autoreleasepool(|_| center.tree());
            let new: Vec<Message> = memory.new_ones(banners::find(&tree)).iter().filter_map(&read).collect();
            // Several at once are old ones: somebody has opened Notification Center.
            if first || new.len() > 2 {
                if !new.is_empty() {
                    tell(News::Found(new));
                }
            } else if !new.is_empty() {
                tell(News::Arrived(new));
            }
            first = false;
            // A banner that just came can get its texts a moment later, so look again soon after each change.
            if wait(Duration::from_secs(30)) {
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }
}

/// A banner as it is remembered, without its text
struct Seen {
    key: String,
    text: u64,
    /// Our number for the message
    id: String,
    since: Instant,
}

/// Knows which banners were there before.
#[derive(Default)]
struct Memory {
    number: u64,
    /// Those with an id of their own. They come up again when Notification Center is opened.
    seen: VecDeque<Seen>,
    /// Those without one, as long as they stay
    on: HashSet<String>,
}

impl Memory {
    /// The banners that are new or have another text than before.
    fn new_ones(&mut self, banners: Vec<Banner>) -> Vec<Raw> {
        let before = std::mem::take(&mut self.on);
        let mut new = Vec::new();
        for Banner { key, text, lasting, raw } in banners {
            let old = self.seen.iter_mut().find(|s| lasting && s.key == key);
            let id = match old {
                Some(s) if s.text == text => continue,
                // The texts can come a moment after the banner itself. A later change is another message.
                Some(s) if s.since.elapsed() < Duration::from_secs(2) => {
                    s.text = text;
                    s.id.clone()
                }
                old => {
                    self.number += 1;
                    let id = self.number.to_string();
                    if let Some(s) = old {
                        (s.text, s.id, s.since) = (text, id.clone(), Instant::now());
                    } else if lasting {
                        self.seen.push_front(Seen { key, text, id: id.clone(), since: Instant::now() });
                        self.seen.truncate(1000);
                    } else if !self.on.insert(key.clone()) || before.contains(&key) {
                        continue;
                    }
                    id
                }
            };
            new.push(Raw { id, time: now(), ..raw });
        }
        new
    }
}

/// Sleeps until something changes in the window. After a change, the next two calls return soon.
fn wait(most: Duration) -> bool {
    thread_local!(static AGAIN: std::cell::Cell<u8> = const { std::cell::Cell::new(0) });
    let again = AGAIN.get();
    let limit = match again {
        2 => Duration::from_millis(80),
        1 => Duration::from_millis(300),
        _ => most,
    };
    AGAIN.set(again.saturating_sub(1));
    // SAFETY: a constant of macOS.
    let mode = unsafe { kCFRunLoopDefaultMode };
    CFRunLoop::run_in_mode(mode, limit.as_secs_f64(), true);
    let changed = CHANGED.swap(false, Ordering::SeqCst);
    if changed {
        AGAIN.set(2);
    }
    changed
}

/// The number of the process that shows the banners.
fn process() -> Option<i32> {
    let id = NSString::from_str(CENTER);
    let known = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id).firstObject();
    if let Some(app) = known.filter(|a| a.processIdentifier() > 0) {
        return Some(app.processIdentifier());
    }
    // It isn't always listed among the apps, so look through all processes of this person.
    let mut all = vec![0i32; 8192];
    // SAFETY: the buffers have the sizes that macOS is told.
    unsafe {
        let count = libc::proc_listallpids(all.as_mut_ptr().cast(), (all.len() * 4) as i32).max(0) as usize;
        all.into_iter().take(count).find(|pid| {
            let mut path = [0u8; 4096];
            let length = libc::proc_pidpath(*pid, path.as_mut_ptr().cast(), path.len() as u32).max(0) as usize;
            path[..length].ends_with(b"/NotificationCenter.app/Contents/MacOS/NotificationCenter")
        })
    }
}

/// The process that shows the banners.
struct Center {
    pid: i32,
    app: CFRetained<CFType>,
    observer: CFRetained<CFType>,
}

impl Center {
    fn open() -> Option<Self> {
        Self::of(process()?)
    }

    fn of(pid: i32) -> Option<Self> {
        // SAFETY: both objects are ours after "Create". The callback is a function and gets no data.
        unsafe {
            let app = CFRetained::from_raw(NonNull::new(AXUIElementCreateApplication(pid))?);
            AXUIElementSetMessagingTimeout(&*app, 1.0);
            let mut observer = null_mut();
            if AXObserverCreate(pid, changed, &mut observer) != 0 {
                return None;
            }
            let observer = CFRetained::from_raw(NonNull::new(observer)?);
            let to = (&raw const *observer).cast_mut();
            // New banners come in a new window, or in the one that is there already.
            let mut any = false;
            for name in ["AXWindowCreated", "AXLayoutChanged", "AXCreated", "AXUIElementsChanged"] {
                any |= AXObserverAddNotification(to, &*app, &*CFString::from_str(name), null_mut()) == 0;
            }
            if !any {
                return None;
            }
            CFRunLoop::current()?.add_source(AXObserverGetRunLoopSource(to).as_ref(), kCFRunLoopDefaultMode);
            Some(Self { pid, app, observer })
        }
    }

    /// It starts again now and then. The permission can also be taken away.
    fn lives(&self) -> bool {
        // SAFETY: only asks. Signal 0 is never delivered.
        unsafe { AXIsProcessTrusted() != 0 && (libc::kill(self.pid, 0) == 0 || *libc::__error() == libc::EPERM) }
    }

    fn tree(&self) -> Node {
        let mut left = 600;
        let windows = parts(&self.app, "AXWindows");
        Node { children: windows.iter().map(|w| copy(w, 0, &mut left)).collect(), ..Default::default() }
    }
}

impl Drop for Center {
    fn drop(&mut self) {
        // SAFETY: the source belongs to our observer.
        unsafe {
            let from = (&raw const *self.observer).cast_mut();
            if let Some(this) = CFRunLoop::current() {
                this.remove_source(AXObserverGetRunLoopSource(from).as_ref(), kCFRunLoopDefaultMode);
            }
        }
    }
}

/// Copies a part and what is in it, up to a safe depth and number.
fn copy(element: &CFType, depth: usize, left: &mut usize) -> Node {
    if depth > 24 || *left == 0 {
        return Node::default();
    }
    *left -= 1;
    Node {
        subrole: words(element, "AXSubrole"),
        id: words(element, "AXIdentifier"),
        description: words(element, "AXDescription"),
        value: words(element, "AXValue"),
        stack: words(element, "AXStackingIdentifier"),
        children: parts(element, "AXChildren").iter().map(|c| copy(c, depth + 1, left)).collect(),
    }
}

fn attribute<T: ConcreteType>(element: &CFType, name: &str) -> Option<CFRetained<T>> {
    let mut out = null_mut();
    // SAFETY: an element that lives through the call. What comes back is ours after "Copy".
    let value = unsafe {
        let done = AXUIElementCopyAttributeValue(element, &*CFString::from_str(name), &mut out);
        let value = CFRetained::from_raw(NonNull::new(out)?);
        (done == 0).then_some(value)?
    };
    value.downcast::<T>().ok()
}
fn words(element: &CFType, name: &str) -> String {
    attribute::<CFString>(element, name).map(|s| s.to_string()).unwrap_or_default()
}
fn parts(element: &CFType, name: &str) -> Vec<CFRetained<CFType>> {
    let Some(list) = attribute::<CFArray>(element, name) else { return Vec::new() };
    // SAFETY: arrays of elements hold Core Foundation objects.
    let list: CFRetained<CFArray<CFType>> = unsafe { CFRetained::cast_unchecked(list) };
    list.to_vec()
}

/// These show real notifications, so they only run on GitHub's Macs: `cargo test -- --ignored`.
#[cfg(test)]
mod tests {
    use super::super::fingerprint;
    use super::*;
    use std::process::Command;
    use std::sync::mpsc::channel;

    fn show(node: &Node, depth: usize) {
        let Node { subrole, id, description, value, stack, .. } = node;
        println!("{:depth$}[{subrole}] id={id:?} desc={description:?} value={value:?} stack={stack:?}", "");
        node.children.iter().for_each(|c| show(c, depth + 2));
    }

    #[test]
    fn banners_come_once() {
        let banner = |key: &str, text: &str, lasting| Banner {
            key: key.into(),
            text: fingerprint(&[text]),
            lasting,
            raw: Raw::default(),
        };
        let both = || vec![banner("a", "Hi", true), banner("b", "b", false)];
        let mut m = Memory::default();
        assert_eq!(m.new_ones(both()).len(), 2);
        assert_eq!(m.new_ones(both()).len(), 0);
        assert_eq!(m.new_ones(vec![]).len(), 0);
        // One with an id is the same for good; one without can only be known while it stays.
        assert_eq!(m.new_ones(both()).len(), 1);
        // Another text comes under the same number
        let changed = m.new_ones(vec![banner("a", "Hi there", true)]);
        assert_eq!((changed.len(), changed[0].id.as_str()), (1, "1"));
    }

    #[test]
    #[ignore = "shows real notifications"]
    fn real_banners_are_read() {
        assert!(std::env::var_os("CI").is_some(), "this only runs on GitHub");
        // SAFETY: only asks.
        if unsafe { AXIsProcessTrusted() } == 0 || process().is_none() {
            return println!("\n::warning::This Mac has no Accessibility permission or no Notification Center");
        }
        // They come from the Script Editor here, so it takes the place of Teams.
        let read = |raw: &Raw| {
            let name = if raw.name == "Script Editor" { "Microsoft Teams" } else { &raw.name };
            teams::read(&Raw { name: name.into(), ..raw.clone() })
        };
        let show_one = |text: &str| {
            let script = format!("display notification \"{text}\" with title \"Asha Rao\" subtitle \"Launch plan\"");
            assert!(Command::new("osascript").args(["-e", &script]).status().unwrap().success());
        };
        // macOS swallows the very first one of an app.
        show_one("To warm up");
        std::thread::sleep(Duration::from_secs(8));
        let (to, from) = channel();
        std::thread::spawn(move || {
            follow(
                move |n| {
                    let _ = to.send(n);
                },
                read,
            )
        });
        assert_eq!(from.recv_timeout(Duration::from_secs(20)), Ok(News::Access(Access::Allowed)));
        std::thread::sleep(Duration::from_secs(1));
        let mut delays = Vec::new();
        for i in 0..6 {
            show_one(&format!("Lunch at one? {i}"));
            let sent = Instant::now();
            let news = from.recv_timeout(Duration::from_secs(10));
            delays.push(sent.elapsed().as_millis());
            let Ok(News::Arrived(all)) = news else {
                let tree = Center::open().unwrap().tree();
                show(&tree, 0);
                if i == 0 && !banners::find(&tree).iter().any(|b| b.raw.name == "Script Editor") {
                    return println!("\n::warning::This Mac did not show the notification, so it could not be read");
                }
                panic!("{news:?}");
            };
            assert_eq!((all.len(), all[0].who.as_str(), all[0].place.as_str()), (1, "Asha Rao", "Launch plan"));
            assert_eq!(all[0].text, format!("Lunch at one? {i}"));
            std::thread::sleep(Duration::from_millis(if i == 2 { 7000 } else { 900 }));
        }
        assert!(from.recv_timeout(Duration::from_secs(7)).is_err(), "nothing comes twice");
        delays.sort();
        println!("\n::notice::From notification to message: median {} ms, slowest {} ms, of 6", delays[3], delays[5]);
    }
}
