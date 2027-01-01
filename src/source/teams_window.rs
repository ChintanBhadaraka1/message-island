//! Windows: the Teams app of today draws its banners itself, in a small window of its own, and Windows never hears of
//! them. So this thread waits until Windows says that such a window has appeared, and reads it the way a screen reader
//! does. It never clicks anything and never takes the keyboard. `popup.rs` finds the message in what is read.

use super::popup::{self, Node, Shown};
use super::teams::{self, Kind};
use super::{News, Raw, now};
use crate::platform::{program_of, title_of};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ptr::null_mut;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationElement, IUIAutomationTreeWalker,
    UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId, UIA_ClassNamePropertyId, UIA_ControlTypePropertyId,
    UIA_IsOffscreenPropertyId, UIA_NamePropertyId,
};
use windows::core::Result;
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The class of every window of the Teams app
const CLASS: &str = "TeamsWebView";
/// The name of the source for the rest of the program. It begins like the Teams app's own id, so it counts as Teams.
const APP: &str = "MSTeams_8wekyb3d8bbwe!Banner";
/// Until the signal has brought a banner once, all windows are looked through this often. A banner stays longer.
const SAFETY: Duration = Duration::from_secs(3);
const RARELY: Duration = Duration::from_secs(60);
/// A banner that is read for the first time: Teams only builds the texts for screen readers when one asks for them.
const SOON: Duration = Duration::from_millis(40);
/// While a banner is on the screen, its text can change, for example because a second message comes.
const WATCH: Duration = Duration::from_millis(400);
/// A window that stays this long is not a passing banner, perhaps a call that nobody answers.
const LONG: Duration = Duration::from_secs(60);
const SLOW: Duration = Duration::from_secs(2);
/// More parts than this can't be a banner.
const PARTS: usize = 500;

thread_local! {
    /// Windows that have appeared or moved, from the hooks below to the loop of the same thread
    static SEEN: RefCell<Vec<(u32, HWND)>> = const { RefCell::new(Vec::new()) };
}

/// What has happened so far, for a report. There is no text of a message in here, only its shape.
#[derive(Default)]
pub struct Diary {
    windows: VecDeque<String>,
    banners: VecDeque<String>,
    read: usize,
    unreadable: usize,
    trouble: String,
    /// For the last banners: when each look at it began and how long it took, in milliseconds
    looks: VecDeque<String>,
}

impl Diary {
    fn note(list: &mut VecDeque<String>, line: String, most: usize) {
        if !list.contains(&line) {
            list.push_back(line);
            if list.len() > most {
                list.pop_front();
            }
        }
    }
    pub fn text(&self) -> String {
        let join = |l: &VecDeque<String>| l.iter().cloned().collect::<Vec<_>>().join("\n");
        format!(
            "Banners of the Teams app: {} messages read, {} banners without a text\n{}\nWindows of Teams:\n{}\n\nLooks at the last banners (when, how long, texts found):\n{}\n\nLast banners:\n{}\n",
            self.read,
            self.unreadable,
            self.trouble,
            join(&self.windows),
            join(&self.looks),
            join(&self.banners)
        )
    }
}

fn with<T>(diary: &Mutex<Diary>, job: impl FnOnce(&mut Diary) -> T) -> T {
    job(&mut diary.lock().unwrap_or_else(PoisonError::into_inner))
}

pub fn start(tell: impl Fn(News) + Send + 'static) -> Arc<Mutex<Diary>> {
    let diary = Arc::<Mutex<Diary>>::default();
    let for_thread = diary.clone();
    std::thread::spawn(move || {
        Watcher { tell, diary: for_thread, banners: Vec::new(), reader: None, next: 0, hook: (0, null_mut()) }.run();
    });
    diary
}

/// A banner that is on the screen, or was a moment ago
struct Banner {
    window: HWND,
    shown: Shown,
    since: Instant,
    next: Instant,
    /// Calls in it, which end when it goes
    calls: Vec<String>,
    found: bool,
    looks: String,
    closed: Option<Instant>,
}

struct Watcher<T: Fn(News)> {
    tell: T,
    diary: Arc<Mutex<Diary>>,
    banners: Vec<Banner>,
    reader: Option<Reader>,
    /// The number of the last message
    next: u32,
    /// The process of Teams whose windows are followed when they move, and the hook for it
    hook: (u32, HWINEVENTHOOK),
}

impl<T: Fn(News)> Watcher<T> {
    fn run(mut self) {
        // SAFETY: COM for this thread alone. The hooks live as long as the program, and call a function of ours on this
        // thread while it handles its messages below.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            for event in [EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED] {
                let how = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
                SetWinEventHook(event, event, null_mut(), Some(noticed), 0, 0, how);
            }
        }
        let start = Instant::now();
        let mut scanned: Option<Instant> = None;
        let mut proven = false;
        loop {
            let pause = if proven { RARELY } else { SAFETY };
            if scanned.is_none_or(|s| s.elapsed() >= pause) {
                scanned = Some(Instant::now());
                for window in all_windows() {
                    self.consider(window, EVENT_OBJECT_SHOW);
                }
            }
            for (event, window) in SEEN.take() {
                proven |= self.consider(window, event);
            }
            self.read_due(start);
            let due = self.banners.iter().filter(|b| b.closed.is_none()).map(|b| b.next);
            let due = due.chain(scanned.map(|s| s + pause)).min().unwrap_or_else(Instant::now);
            let wait = due.saturating_duration_since(Instant::now()).as_millis() as u32 + 1;
            // SAFETY: waits for messages of this thread and handles them. That is when `noticed` is called.
            unsafe {
                MsgWaitForMultipleObjects(0, std::ptr::null(), 0, wait, QS_ALLINPUT);
                let mut message = std::mem::zeroed();
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&message);
                }
            }
        }
    }

    /// A window has appeared. True: it's a banner that wasn't known.
    fn consider(&mut self, window: HWND, event: u32) -> bool {
        let Some(look) = Look::at(window) else { return false };
        if self.hook.0 != look.process {
            self.follow(look.process);
        }
        let why = look.why_not();
        let worth = look.visible || look.class.starts_with(CLASS);
        if worth && (event != EVENT_OBJECT_LOCATIONCHANGE || why.is_none()) {
            let line = format!("{} -> {}", look.line(), why.unwrap_or("a banner"));
            with(&self.diary, |d| Diary::note(&mut d.windows, line, 24));
        }
        if why.is_some() {
            return false;
        }
        let now = Instant::now();
        if let Some(b) = self.banners.iter_mut().find(|b| b.window == window) {
            if b.closed.take().is_some() {
                (b.since, b.found) = (now, false);
                b.next = now;
                return true;
            }
            if event != EVENT_OBJECT_LOCATIONCHANGE {
                b.next = now; // shown again, perhaps with another message
            }
            return false;
        }
        let (shown, calls) = (Shown::default(), Vec::new());
        self.banners.push(Banner {
            window,
            shown,
            since: now,
            next: now,
            calls,
            found: false,
            looks: String::new(),
            closed: None,
        });
        true
    }

    /// A banner can also come by moving a window that was there all the time. To be told of that for every program would
    /// be a lot, as even the pointer counts, so it's asked for Teams alone.
    fn follow(&mut self, process: u32) {
        let event = EVENT_OBJECT_LOCATIONCHANGE;
        // SAFETY: ends the hook of a process that isn't Teams any more, and begins another on this thread.
        unsafe {
            if !self.hook.1.is_null() {
                UnhookWinEvent(self.hook.1);
            }
            let hook = SetWinEventHook(event, event, null_mut(), Some(noticed), process, 0, WINEVENT_OUTOFCONTEXT);
            self.hook = (process, hook);
        }
    }

    fn read_due(&mut self, start: Instant) {
        let mut all = std::mem::take(&mut self.banners);
        let at = |i: Instant| i.saturating_duration_since(start).as_millis() as i64;
        for b in all.iter_mut().filter(|b| b.closed.is_none() && b.next <= Instant::now()) {
            let there = Look::at(b.window).is_some_and(|l| l.why_not().is_none());
            if !there {
                b.closed = Some(Instant::now());
                b.shown.closed(at(Instant::now()));
                let calls = std::mem::take(&mut b.calls);
                if !calls.is_empty() {
                    (self.tell)(News::Gone(calls));
                }
                if !b.found {
                    with(&self.diary, |d| d.unreadable += 1);
                }
                continue;
            }
            let again = self.read(b, start);
            let age = b.since.elapsed();
            let wait = match () {
                () if again || !b.found && age < Duration::from_secs(3) => SOON,
                () if age < LONG => WATCH,
                () => SLOW,
            };
            b.next = Instant::now() + wait;
        }
        all.retain(|b| b.closed.is_none_or(|c| c.elapsed() < Duration::from_secs(5)));
        self.banners = all;
    }

    /// Reads a banner and tells what is new. True: it's still being drawn.
    fn read(&mut self, b: &mut Banner, start: Instant) -> bool {
        let reader = match &self.reader {
            Some(r) => r,
            None => match Reader::new() {
                Ok(r) => self.reader.insert(r),
                Err(e) => {
                    with(&self.diary, |d| d.trouble = format!("Windows gives no way to read windows: {:?}", e.code()));
                    return false;
                }
            },
        };
        let began = Instant::now();
        let root = match reader.read(b.window) {
            Ok(root) => root,
            Err(e) => {
                with(&self.diary, |d| d.trouble = format!("A banner could not be read: {:?}", e.code()));
                return false;
            }
        };
        let said = popup::read(&root);
        if !b.found {
            let (from, long) = ((began - b.since).as_millis(), began.elapsed().as_millis());
            b.looks += &format!("{from}+{long}:{} ", said.len());
        }
        let shape = popup::describe(&root);
        let old = b.since.elapsed() > Duration::from_secs(2); // by then it has all that it will have
        if !said.is_empty() || old && !b.found {
            with(&self.diary, |d| Diary::note(&mut d.banners, shape, 4));
        }
        let at = start.elapsed().as_millis() as i64;
        let (new, again) = b.shown.look(said, at, &mut self.next);
        if !b.found && b.shown.numbers().next().is_some() {
            b.found = true;
            let looks = std::mem::take(&mut b.looks);
            with(&self.diary, |d| Diary::note(&mut d.looks, looks, 6));
        }
        let time = now();
        let messages: Vec<_> = new
            .into_iter()
            .filter_map(|(said, number)| {
                let id = format!("banner-{}-{number}", std::process::id());
                teams::read(&Raw {
                    id,
                    app: APP.into(),
                    title: said.title,
                    lines: said.lines,
                    time,
                    ..Default::default()
                })
            })
            .collect();
        if !messages.is_empty() {
            b.calls.extend(messages.iter().filter(|m| m.kind == Kind::Call).map(|m| m.id.clone()));
            with(&self.diary, |d| d.read += messages.len());
            (self.tell)(News::Arrived(messages));
        }
        again
    }
}

unsafe extern "system" fn noticed(_: HWINEVENTHOOK, event: u32, window: HWND, object: i32, child: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW || child != 0 || window.is_null() {
        return;
    }
    let _ = SEEN.try_with(|s| {
        if let Ok(mut s) = s.try_borrow_mut()
            && !s.contains(&(event, window))
            && s.len() < 1000
        {
            s.push((event, window));
        }
    });
}

fn all_windows() -> Vec<HWND> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: the pointer from below, which lives through the call.
        unsafe { (*(list as *mut Vec<HWND>)).push(window) };
        1
    }
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: `add` only runs during this call.
    unsafe { EnumWindows(Some(add), (&raw mut all) as LPARAM) };
    all
}

fn class_of(window: HWND) -> String {
    let mut name = [0u16; 64];
    // SAFETY: the buffer has the size that Windows is told.
    let length = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&name[..length])
}

/// What can be told about a window of Teams from the outside
struct Look {
    class: String,
    title: String,
    process: u32,
    visible: bool,
    on_top: bool,
    /// Width and height in logical pixels
    size: (i32, i32),
    style: (u32, u32),
}

impl Look {
    /// None: it isn't a window of Teams, or only a part of one.
    fn at(window: HWND) -> Option<Self> {
        // SAFETY: questions about a window, which Windows also answers when it is gone. Buffers have the size it is told.
        unsafe {
            if GetAncestor(window, GA_ROOT) != window {
                return None;
            }
            let class = class_of(window);
            // The name of the program costs more, so it's only asked for windows that could be a banner.
            let extended = GetWindowLongW(window, GWL_EXSTYLE) as u32;
            let on_top = extended & WS_EX_TOPMOST != 0;
            if !class.starts_with(CLASS) && !(on_top && program_of(window) == "ms-teams.exe") {
                return None;
            }
            let mut process = 0;
            GetWindowThreadProcessId(window, &mut process);
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(window, &mut r);
            let dpi = GetDpiForWindow(window).max(96) as i32;
            let logical = |v: i32| v.saturating_mul(96) / dpi;
            Some(Self {
                class,
                title: title_of(window),
                process,
                visible: IsWindowVisible(window) != 0 && IsIconic(window) == 0 && cloaked == 0,
                on_top,
                size: (logical(r.right.saturating_sub(r.left)), logical(r.bottom.saturating_sub(r.top))),
                style: (GetWindowLongW(window, GWL_STYLE) as u32, extended),
            })
        }
    }

    /// Why this can't be a banner. None: it is one.
    fn why_not(&self) -> Option<&'static str> {
        match self.size {
            _ if !self.visible => Some("hidden"),
            // "Chat | Asha | Microsoft Teams", and in the same way the small window of a meeting
            _ if self.title.contains('|') => Some("a window with a title"),
            _ if !self.on_top => Some("not on top of others"),
            (w, h) if w < 120 || h < 40 => Some("too small"),
            (w, h) if w > 640 || h > 760 => Some("too large"),
            _ => None,
        }
    }

    fn line(&self) -> String {
        // The name of a class can't be private, but a title can.
        let title: Vec<String> = self.title.split('|').map(popup::blank).collect();
        let (w, h) = self.size;
        format!("{} '{}' {w}x{h} style {:08x} {:08x}", self.class, title.join("|"), self.style.0, self.style.1)
    }
}

/// Reads windows as a screen reader does.
struct Reader {
    automation: IUIAutomation2,
    walker: IUIAutomationTreeWalker,
    what: IUIAutomationCacheRequest,
}

impl Reader {
    fn new() -> Result<Self> {
        // SAFETY: plain COM calls on the thread that has set up COM.
        unsafe {
            let automation: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            automation.SetAutoSetFocus(false)?;
            // A Teams that hangs must not hold this thread for long.
            automation.SetConnectionTimeout(1000)?;
            automation.SetTransactionTimeout(1000)?;
            let what = automation.CreateCacheRequest()?;
            for property in [
                UIA_ControlTypePropertyId,
                UIA_NamePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_AutomationIdPropertyId,
                UIA_ClassNamePropertyId,
            ] {
                what.AddProperty(property)?;
            }
            // The simpler views can leave out the page inside the window.
            let walker = automation.RawViewWalker()?;
            Ok(Self { automation, walker, what })
        }
    }

    fn read(&self, window: HWND) -> Result<Node> {
        // SAFETY: a window that may be gone by now, which gives an error.
        let root = unsafe {
            self.automation.ElementFromHandleBuildCache(windows::Win32::Foundation::HWND(window), &self.what)?
        };
        let mut left = PARTS;
        Ok(self.copy(&root, 0, &mut left, Instant::now() + Duration::from_millis(1500)))
    }

    fn copy(&self, e: &IUIAutomationElement, depth: usize, left: &mut usize, until: Instant) -> Node {
        // SAFETY: reads what was fetched together with the element.
        let mut node = unsafe {
            let r = e.CachedBoundingRectangle().unwrap_or_default();
            Node {
                kind: e.CachedControlType().map_or(0, |k| k.0),
                name: e.CachedName().map(|n| cut(&n.to_string())).unwrap_or_default(),
                id: e.CachedAutomationId().map(|n| cut(&n.to_string())).unwrap_or_default(),
                class: e.CachedClassName().map(|n| cut(&n.to_string())).unwrap_or_default(),
                area: [r.left, r.top, r.right, r.bottom],
                hidden: e.CachedIsOffscreen().is_ok_and(|h| h.as_bool()),
                children: Vec::new(),
            }
        };
        // SAFETY: as above. Without another part, this is an error and not an element.
        let mut next = unsafe { self.walker.GetFirstChildElementBuildCache(e, &self.what) };
        while let Ok(child) = next {
            if *left == 0 || depth > 40 || Instant::now() > until {
                break;
            }
            *left -= 1;
            node.children.push(self.copy(&child, depth + 1, left, until));
            // SAFETY: as above.
            next = unsafe { self.walker.GetNextSiblingElementBuildCache(&child, &self.what) };
        }
        node
    }
}

/// A banner has no long texts, so a huge one is cut before anything is done with it.
fn cut(text: &str) -> String {
    text.chars().take(2000).collect()
}
