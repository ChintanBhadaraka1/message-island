//! macOS: there is no way for an app to be told about the notifications of others, so this watches the banners that
//! Notification Center shows, through the Accessibility interface. macOS tells us when something changes there. The
//! notification database is never read.

use super::banners::{self, Node};
use super::{Access, News, now, teams};
use objc2_app_kit::NSRunningApplication;
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFRetained, CFRunLoop, CFRunLoopSource, CFString, CFType,
};
use objc2_core_foundation::{ConcreteType, kCFRunLoopDefaultMode};
use objc2_foundation::NSString;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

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
        std::thread::spawn(move || follow(tell));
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

fn follow(tell: impl Fn(News)) {
    let mut state = None;
    let mut say = |new: Access| {
        if state.replace(new) != Some(new) {
            tell(News::Access(new));
        }
    };
    let mut number = 0u64;
    loop {
        // SAFETY: only asks.
        if unsafe { AXIsProcessTrusted() } == 0 {
            say(Access::Denied);
            std::thread::sleep(Duration::from_secs(2));
            continue;
        }
        let Some(center) = Center::open() else {
            say(Access::Broken);
            std::thread::sleep(Duration::from_secs(5));
            continue;
        };
        say(Access::Allowed);
        // Banners that are on right now belong to the time before the start.
        let mut on: HashMap<String, String> = HashMap::new();
        let mut first = true;
        while center.lives() {
            let mut new = Vec::new();
            let mut now_on = HashMap::new();
            for banner in banners::find(&center.tree()) {
                let id = on.remove(&banner.key).unwrap_or_else(|| {
                    number += 1;
                    let id = number.to_string();
                    let raw = super::Raw { id: id.clone(), time: now(), ..banner.raw };
                    new.extend(teams::read(&raw).filter(|_| !first));
                    id
                });
                now_on.insert(banner.key, id);
            }
            on = now_on;
            first = false;
            if !new.is_empty() {
                tell(News::Arrived(new));
            }
            // A banner that just came can get its texts a moment later, so look again soon after each change.
            if !wait(Duration::from_secs(30)) {
                continue;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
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
    use super::*;
    use std::process::Command;
    use std::sync::mpsc::channel;
    use std::time::Instant;

    fn show(node: &Node, depth: usize) {
        let Node { subrole, id, description, value, stack, .. } = node;
        println!("{:depth$}[{subrole}] id={id:?} desc={description:?} value={value:?} stack={stack:?}", "");
        node.children.iter().for_each(|c| show(c, depth + 2));
    }

    #[test]
    #[ignore = "shows real notifications"]
    fn real_banners_are_read() {
        assert!(std::env::var_os("CI").is_some(), "this only runs on GitHub");
        // SAFETY: only asks.
        if unsafe { AXIsProcessTrusted() } == 0 {
            return println!(
                "::warning::This Mac gives no Accessibility permission, so the banners could not be tried"
            );
        }
        let run = |program: &str, args: &[&str]| {
            let out = Command::new(program).args(args).output().unwrap();
            println!("{program}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        };
        run("pgrep", &["-fl", "otification"]);
        run("osascript", &["-e", "display notification \"First\" with title \"Microsoft Teams\""]);
        std::thread::sleep(Duration::from_secs(3));
        run("pgrep", &["-fl", "otification"]);
        run(
            "launchctl",
            &["print", &format!("gui/{}/com.apple.notificationcenterui.agent", unsafe { libc::getuid() })],
        );
        let id = NSString::from_str(CENTER);
        println!("listed: {}", NSRunningApplication::runningApplicationsWithBundleIdentifier(&id).len());
        let pid = process();
        println!("process: {pid:?}");
        if let Some(pid) = pid {
            // SAFETY: as in `of`.
            unsafe {
                let app = CFRetained::from_raw(NonNull::new(AXUIElementCreateApplication(pid)).unwrap());
                let mut observer = null_mut();
                println!("observer: {}", AXObserverCreate(pid, changed, &mut observer));
                for name in ["AXWindowCreated", "AXLayoutChanged", "AXCreated", "AXUIElementsChanged"] {
                    let done = AXObserverAddNotification(observer, &*app, &*CFString::from_str(name), null_mut());
                    println!("{name}: {done}");
                }
                let mut out = null_mut();
                println!(
                    "windows: {}",
                    AXUIElementCopyAttributeValue(&*app, &*CFString::from_str("AXWindows"), &mut out)
                );
            }
        }
        let (to, from) = channel();
        let _source = Source::start(move |n| {
            let _ = to.send(n);
        });
        assert_eq!(from.recv_timeout(Duration::from_secs(10)), Ok(News::Access(Access::Allowed)));
        std::thread::sleep(Duration::from_secs(1));
        let script = "display notification \"Lunch at one?\" with title \"Asha Rao\" subtitle \"Launch plan\"";
        let sent = Instant::now();
        let done = Command::new("osascript").args(["-e", script]).status().unwrap();
        println!("sent: {done}");
        let center = Center::open().expect("Notification Center runs");
        for _ in 0..50 {
            let tree = center.tree();
            if !tree.children.is_empty() {
                println!("something on the screen after {:?}", sent.elapsed());
                std::thread::sleep(Duration::from_millis(700));
                show(&center.tree(), 0);
                println!("::notice::Banners found on this Mac: {}", banners::find(&center.tree()).len());
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        println!("::warning::No banner came up on this Mac in 5 seconds");
    }
}
