//! macOS: a panel that never becomes active, with the picture as the contents of its layer. The app lives in the menu
//! bar and has no Dock icon.

use super::{Area, Item, Signal, desktop::Bgra, desktop::Desktop};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObject};
use objc2::{AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::*;
use objc2_foundation::*;
use objc2_quartz_core::CATransaction;
use slint::LogicalPosition;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType, SoftwareRenderer};
use slint::platform::{PointerEventButton, WindowEvent};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

thread_local! {
    static ISLAND: RefCell<Option<Desktop>> = const { RefCell::new(None) };
}

/// Passes a signal on to the island in a turn of its own.
fn send(what: Signal) {
    let _ = slint::invoke_from_event_loop(move || {
        slint::Timer::single_shot(Duration::ZERO, move || {
            if let Some(d) = ISLAND.with_borrow(Clone::clone) {
                d.signal(what);
            }
        });
    });
}

// ---- The view that gets the pointer, and an object that gets everything else

struct Hands {
    window: Rc<MinimalSoftwareWindow>,
}

define_class!(
    // SAFETY: NSView has no special rules for subclasses, and this one has no Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MessageIslandView"]
    #[ivars = Hands]
    struct Picture;

    impl Picture {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }
        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            self.moved(e);
        }
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, e: &NSEvent) {
            self.moved(e);
        }
        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            self.moved(e);
        }
        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            self.ivars().window.dispatch_event(WindowEvent::PointerExited);
        }
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            self.press(e, PointerEventButton::Left);
        }
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            self.release(e, PointerEventButton::Left);
        }
        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, e: &NSEvent) {
            self.press(e, PointerEventButton::Right);
        }
        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, e: &NSEvent) {
            self.release(e, PointerEventButton::Right);
        }
        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            let step = if e.hasPreciseScrollingDeltas() { 1.0 } else { 20.0 };
            let delta_y = (e.scrollingDeltaY() * step) as f32;
            let position = self.at(e);
            self.ivars().window.dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y });
        }
    }
);

impl Picture {
    fn new(window: Rc<MinimalSoftwareWindow>, main: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(Hands { window });
        // SAFETY: the usual way to make a view.
        unsafe { msg_send![super(this), initWithFrame: CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(1.0, 1.0))] }
    }
    fn at(&self, e: &NSEvent) -> LogicalPosition {
        let p = self.convertPoint_fromView(e.locationInWindow(), None);
        LogicalPosition::new(p.x as f32, p.y as f32)
    }
    fn moved(&self, e: &NSEvent) {
        self.ivars().window.dispatch_event(WindowEvent::PointerMoved { position: self.at(e) });
    }
    fn press(&self, e: &NSEvent, button: PointerEventButton) {
        self.ivars().window.dispatch_event(WindowEvent::PointerPressed { position: self.at(e), button });
    }
    fn release(&self, e: &NSEvent, button: PointerEventButton) {
        self.ivars().window.dispatch_event(WindowEvent::PointerReleased { position: self.at(e), button });
    }
}

define_class!(
    // SAFETY: NSObject has no special rules for subclasses, and this one has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MessageIslandEars"]
    struct Ears;

    impl Ears {
        #[unsafe(method(pick:))]
        fn pick(&self, item: &NSMenuItem) {
            send(Signal::Menu(item.tag().max(0) as u32));
        }
        #[unsafe(method(woke:))]
        fn woke(&self, _: &NSNotification) {
            send(Signal::Woke);
        }
        #[unsafe(method(front:))]
        fn front(&self, _: &NSNotification) {
            send(Signal::Screen);
        }
        #[unsafe(method(screens:))]
        fn screens(&self, _: &NSNotification) {
            if let Some(d) = ISLAND.with_borrow(Clone::clone) {
                d.place();
            }
        }
        #[unsafe(method(theme:))]
        fn theme(&self, _: &NSNotification) {
            send(Signal::Theme);
        }
    }
);

impl Ears {
    fn new(main: MainThreadMarker) -> Retained<Self> {
        // SAFETY: the usual way to make an object.
        unsafe { msg_send![Self::alloc(main), init] }
    }
}

// ---- The window

pub struct Native {
    main: MainThreadMarker,
    app: Retained<NSApplication>,
    panel: Retained<NSPanel>,
    view: Retained<Picture>,
    ears: Retained<Ears>,
    pixels: RefCell<Vec<Bgra>>,
    size: Cell<(i32, i32)>,
    status: RefCell<Option<Retained<NSStatusItem>>>,
    /// The place whose screen the island is on. None: the main screen
    follow: Cell<Option<CGPoint>>,
}

impl Native {
    pub fn open(window: Rc<MinimalSoftwareWindow>) -> Result<Self, String> {
        let main = MainThreadMarker::new().ok_or("The island must start on the main thread")?;
        let app = NSApplication::sharedApplication(main);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        app.finishLaunching();
        let frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(1.0, 1.0));
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(main),
            frame,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        panel.setTitle(&NSString::from_str("Message Island"));
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false);
        panel.setLevel(NSStatusWindowLevel);
        panel.setHidesOnDeactivate(false);
        panel.setAcceptsMouseMovedEvents(true);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenNone
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        let view = Picture::new(window, main);
        view.setWantsLayer(true);
        let how = NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: the view owns the area and outlives it.
        unsafe {
            let area = NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                frame,
                how,
                Some(&view),
                None,
            );
            view.addTrackingArea(&area);
        }
        panel.setContentView(Some(&view));
        Ok(Self {
            main,
            app,
            panel,
            view,
            ears: Ears::new(main),
            pixels: RefCell::default(),
            size: Cell::default(),
            status: RefCell::default(),
            follow: Cell::default(),
        })
    }

    pub fn attach(&self, desktop: &Desktop) {
        ISLAND.set(Some(desktop.clone()));
        let to: &AnyObject = &self.ears;
        // SAFETY: the selectors belong to `Ears`, which lives as long as the app.
        unsafe {
            let awake = NSWorkspace::sharedWorkspace().notificationCenter();
            awake.addObserver_selector_name_object(to, sel!(woke:), Some(NSWorkspaceDidWakeNotification), None);
            let front = Some(NSWorkspaceDidActivateApplicationNotification);
            awake.addObserver_selector_name_object(to, sel!(front:), front, None);
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                to,
                sel!(screens:),
                Some(NSApplicationDidChangeScreenParametersNotification),
                None,
            );
            let theme = NSString::from_str("AppleInterfaceThemeChangedNotification");
            NSDistributedNotificationCenter::defaultCenter().addObserver_selector_name_object(
                to,
                sel!(theme:),
                Some(&theme),
                None,
            );
        }
    }

    /// The screen with the menu bar. Places on all screens are counted from its corner.
    fn main_screen(&self) -> Option<Retained<NSScreen>> {
        NSScreen::screens(self.main).firstObject()
    }
    fn screen(&self) -> Option<Retained<NSScreen>> {
        let on = |s: &NSScreen, p: CGPoint| {
            let f = s.frame();
            let (dx, dy) = (p.x - f.origin.x, p.y - f.origin.y);
            dx >= 0.0 && dy >= 0.0 && dx <= f.size.width && dy <= f.size.height
        };
        let chosen = self.follow.get().and_then(|p| NSScreen::screens(self.main).iter().find(|s| on(s, p)));
        chosen.or_else(|| self.main_screen())
    }
    /// Moves to the screen with the pointer and stays there until the next call, or back to the main screen.
    pub fn follow_pointer(&self, on: bool) {
        self.follow.set(on.then(NSEvent::mouseLocation));
    }
    /// Asks macOS to leave the island out of screenshots. Newer kinds of screen recording may ignore it.
    pub fn set_private(&self, on: bool) {
        self.panel.setSharingType(if on { NSWindowSharingType::None } else { NSWindowSharingType::ReadOnly });
    }
    /// Nothing to ask: macOS keeps the panel out of full-screen spaces by itself.
    pub fn full_screen(&self) -> bool {
        false
    }
    pub fn set_shortcuts(&self, on: bool) -> [&'static str; 2] {
        grab_keys(on);
        if on { ["Control+Option+M", "Control+Option+Shift+M"] } else { ["", ""] }
    }

    pub fn scale(&self) -> f32 {
        self.screen().map_or(2.0, |s| s.backingScaleFactor() as f32)
    }
    /// The screen without the menu bar, the notch and the Dock. macOS counts from the bottom, we from the top.
    pub fn free_area(&self) -> Area {
        let (Some(s), Some(main)) = (self.screen(), self.main_screen()) else {
            return Area { x: 0, y: 0, width: 1440, height: 900 };
        };
        let (whole, free, scale) = (main.frame(), s.visibleFrame(), s.backingScaleFactor());
        let px = |v: f64| (v * scale).round() as i32;
        Area {
            x: px(free.origin.x),
            y: px(whole.size.height - free.origin.y - free.size.height),
            width: px(free.size.width),
            height: px(free.size.height),
        }
    }

    pub fn set_visible(&self, on: bool) {
        if on { self.panel.orderFrontRegardless() } else { self.panel.orderOut(None) }
    }
    pub fn raise(&self) {
        self.panel.orderFrontRegardless();
    }
    /// Nothing to do: macOS lets clicks through wherever the picture is fully clear.
    pub fn set_touchable(&self, _: Area) {}

    /// Paints a frame, and moves the window along with it if needed.
    pub fn present(&self, renderer: &SoftwareRenderer, area: Area) {
        let (width, height) = (area.width.max(1) as usize, area.height.max(1) as usize);
        let mut pixels = self.pixels.borrow_mut();
        if self.size.replace((area.width, area.height)) != (area.width, area.height) {
            pixels.clear();
            pixels.resize(width * height, Bgra(0));
            renderer.set_repaint_buffer_type(RepaintBufferType::NewBuffer);
        }
        renderer.render(&mut pixels, width);
        renderer.set_repaint_buffer_type(RepaintBufferType::ReusedBuffer);
        let Some(image) = picture(&pixels, width, height) else { return };
        let Some(main) = self.main_screen() else { return };
        let scale = self.scale() as f64;
        let size = CGSize::new(width as f64 / scale, height as f64 / scale);
        let top = main.frame().size.height - area.y as f64 / scale;
        let frame = CGRect::new(CGPoint::new(area.x as f64 / scale, top - size.height), size);
        // One step for both, and without Core Animation's own fading
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.panel.setFrame_display(frame, false);
        if let Some(layer) = self.view.layer() {
            layer.setContentsScale(scale);
            let contents: &AnyObject = image.as_ref();
            // SAFETY: a CGImage is what a layer shows.
            unsafe { layer.setContents(Some(contents)) };
        }
        CATransaction::commit();
    }

    fn next_event(&self, until: &NSDate, take: bool) -> Option<Retained<NSEvent>> {
        // SAFETY: a constant of AppKit.
        let mode = unsafe { NSDefaultRunLoopMode };
        self.app.nextEventMatchingMask_untilDate_inMode_dequeue(NSEventMask::Any, Some(until), mode, take)
    }

    /// Handles everything that has arrived. False: time to quit.
    pub fn handle_events(&self, _: &Desktop) -> bool {
        let past = NSDate::distantPast();
        while let Some(e) = self.next_event(&past, true) {
            self.app.sendEvent(&e);
        }
        true
    }
    /// Sleeps until something happens.
    pub fn wait(&self, limit: Option<Duration>) {
        let until = limit.map_or_else(NSDate::distantFuture, |d| NSDate::dateWithTimeIntervalSinceNow(d.as_secs_f64()));
        self.next_event(&until, false);
    }
    pub fn next_frame(&self) {
        std::thread::sleep(Duration::from_millis(13));
    }

    /// Leaves an empty event for the loop, which AppKit allows from any thread.
    pub fn waker(&self) -> Arc<dyn Fn() + Send + Sync> {
        Arc::new(|| {
            let Some(class) = AnyClass::get(c"NSApplication") else { return };
            let zero = CGPoint::new(0.0, 0.0);
            // SAFETY: `postEvent:atStart:` may be called from any thread; the event has no window and no context.
            unsafe {
                let app: *mut AnyObject = msg_send![class, sharedApplication];
                let event: Option<Retained<NSEvent>> = msg_send![
                    NSEvent::class(),
                    otherEventWithType: NSEventType::ApplicationDefined,
                    location: zero,
                    modifierFlags: NSEventModifierFlags::empty(),
                    timestamp: 0.0f64,
                    windowNumber: 0isize,
                    context: std::ptr::null::<AnyObject>(),
                    subtype: 0i16,
                    data1: 0isize,
                    data2: 0isize
                ];
                if let Some(event) = event {
                    let _: () = msg_send![app, postEvent: &*event, atStart: false];
                }
            }
        })
    }

    // ---- Menu bar

    pub fn set_tray(&self) {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let size = 36;
        let pixels: Vec<Bgra> = crate::icon::tray(size)
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                let part = |v: u8| (v as u32 * c[3] as u32 / 255) as u8;
                Bgra(u32::from_le_bytes([part(c[2]), part(c[1]), part(c[0]), c[3]]))
            })
            .collect();
        if let (Some(button), Some(image)) = (item.button(self.main), picture(&pixels, size as usize, size as usize)) {
            let image = NSImage::initWithCGImage_size(NSImage::alloc(), &image, CGSize::new(16.0, 16.0));
            button.setImage(Some(&image));
        }
        self.status.replace(Some(item));
    }
    pub fn set_tip(&self, text: &str) {
        if let Some(button) = self.status.borrow().as_ref().and_then(|s| s.button(self.main)) {
            button.setToolTip(Some(&NSString::from_str(text)));
        }
    }
    pub fn set_menu(&self, items: Vec<Item>) {
        let entry = |id: u32, label: &str, on: bool| {
            // SAFETY: `pick:` belongs to `Ears`, which lives as long as the app.
            unsafe {
                let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(self.main),
                    &NSString::from_str(label),
                    Some(sel!(pick:)),
                    &NSString::new(),
                );
                item.setTarget(Some(&self.ears));
                item.setTag(id as isize);
                item.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
                item
            }
        };
        let menu = NSMenu::new(self.main);
        for item in &items {
            match item {
                Item::Line => menu.addItem(&NSMenuItem::separatorItem(self.main)),
                Item::Entry { id, label, .. } => menu.addItem(&entry(*id, label, false)),
                Item::Tick { id, label, on } => menu.addItem(&entry(*id, label, *on)),
                Item::Choice { label, options } => {
                    let sub = NSMenu::new(self.main);
                    for (id, label, on) in options {
                        sub.addItem(&entry(*id, label, *on));
                    }
                    let head = NSMenuItem::new(self.main);
                    head.setTitle(&NSString::from_str(label));
                    head.setSubmenu(Some(&sub));
                    menu.addItem(&head);
                }
            }
        }
        if let Some(s) = self.status.borrow().as_ref() {
            s.setMenu(Some(&menu));
        }
    }
}

/// A picture that macOS can show, with its own copy of the pixels.
fn picture(pixels: &[Bgra], width: usize, height: usize) -> Option<CFRetained<CGImage>> {
    unsafe extern "C-unwind" fn free(info: *mut c_void, _: std::ptr::NonNull<c_void>, _: usize) {
        // SAFETY: `info` is the box that was made below, handed back once.
        drop(unsafe { Box::from_raw(info.cast::<Vec<Bgra>>()) });
    }
    let copy = Box::new(pixels.to_vec());
    let (data, size) = (copy.as_ptr().cast::<c_void>(), copy.len() * 4);
    let space = CGColorSpace::new_device_rgb();
    let form = CGBitmapInfo(CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0);
    // SAFETY: the data stays in its box until `free` gets it back, and has the size given here.
    unsafe {
        let source = CGDataProvider::with_data(Box::into_raw(copy).cast(), data, size, Some(free))?;
        CGImage::new(
            width,
            height,
            8,
            32,
            width * 4,
            space.as_deref(),
            form,
            Some(&source),
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
}

// ---- Shortcuts. Only this old part of macOS offers them without extra permission.

#[repr(C)]
#[derive(Clone, Copy)]
struct KeyId {
    signature: u32,
    id: u32,
}
#[repr(C)]
struct EventKind {
    class: u32,
    kind: u32,
}
type Handler = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: Handler,
        count: usize,
        kinds: *const EventKind,
        data: *mut c_void,
        out: *mut *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(
        key: u32,
        modifiers: u32,
        id: KeyId,
        target: *mut c_void,
        options: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(key: *mut c_void) -> i32;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        kind: u32,
        actual: *mut u32,
        size: usize,
        actual_size: *mut usize,
        out: *mut c_void,
    ) -> i32;
}

const fn code(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}

unsafe extern "C" fn key_pressed(_: *mut c_void, event: *mut c_void, _: *mut c_void) -> i32 {
    let mut id = KeyId { signature: 0, id: 0 };
    // SAFETY: reads the id of the shortcut into a structure of that size.
    unsafe {
        let (name, kind) = (code(b"----"), code(b"hkid"));
        let none = std::ptr::null_mut();
        GetEventParameter(event, name, kind, none, size_of::<KeyId>(), none.cast(), (&raw mut id).cast());
    }
    match id.id {
        1 => send(Signal::OpenList),
        2 => send(Signal::PauseOrResume),
        _ => {}
    }
    0
}

thread_local! {
    /// The shortcuts that are on now
    static KEYS: Cell<[*mut c_void; 2]> = const { Cell::new([std::ptr::null_mut(); 2]) };
}

/// Turns Control+Option+M on or off, with and without Shift.
fn grab_keys(on: bool) {
    const CONTROL_OPTION: u32 = 1 << 12 | 1 << 11;
    const SHIFT: u32 = 1 << 9;
    const M: u32 = 46;
    static READY: std::sync::Once = std::sync::Once::new();
    // SAFETY: plain calls with data that lives through them; the handler is a function.
    unsafe {
        let target = GetApplicationEventTarget();
        READY.call_once(|| {
            let kind = EventKind { class: code(b"keyb"), kind: 5 };
            let mut out = std::ptr::null_mut();
            InstallEventHandler(target, key_pressed, 1, &kind, std::ptr::null_mut(), &mut out);
        });
        let mut keys = KEYS.take();
        if on != keys[0].is_null() {
            return KEYS.set(keys); // nothing to change
        }
        for key in keys.iter_mut().filter(|k| !k.is_null()) {
            UnregisterEventHotKey(*key);
            *key = std::ptr::null_mut();
        }
        if on {
            for (n, with) in [CONTROL_OPTION, CONTROL_OPTION | SHIFT].into_iter().enumerate() {
                let id = KeyId { signature: code(b"MSGI"), id: n as u32 + 1 };
                RegisterEventHotKey(M, with, id, target, 0, &mut keys[n]);
            }
        }
        KEYS.set(keys);
    }
}

// ---- Settings of macOS

pub fn dark() -> bool {
    let style = NSUserDefaults::standardUserDefaults().stringForKey(&NSString::from_str("AppleInterfaceStyle"));
    style.is_some_and(|s| s.to_string() == "Dark")
}
pub fn reduced_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

fn library() -> PathBuf {
    std::env::var_os("HOME").map_or_else(std::env::temp_dir, |h| PathBuf::from(h).join("Library"))
}
pub fn config_folder() -> PathBuf {
    library().join("Application Support")
}
pub fn open_page(url: &str) {
    if url.starts_with("https://") {
        let _ = std::process::Command::new("/usr/bin/open").arg(url).status();
    }
}

/// Opens one of our own text files in the person's editor.
pub fn open_file(file: &std::path::Path) {
    let _ = std::process::Command::new("/usr/bin/open").arg("-t").arg(file).status();
}

/// The page of System Settings where apps get the Accessibility permission.
pub fn open_permission() {
    crate::source::ask();
    let page = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
    let _ = std::process::Command::new("/usr/bin/open").arg(page).status();
}

/// Brings Teams to the front, or starts it. Without the app, opens the page in the browser.
pub fn bring_teams(_: &str) {
    std::thread::spawn(|| {
        let open = |id: &str| std::process::Command::new("/usr/bin/open").args(["-b", id]).status();
        let done = ["com.microsoft.teams2", "com.microsoft.teams"].iter().any(|id| open(id).is_ok_and(|s| s.success()));
        if !done {
            open_page("https://teams.microsoft.com/");
        }
    });
}

/// Whether the app in front is Teams.
pub fn teams_in_front() -> bool {
    let front = NSWorkspace::sharedWorkspace().frontmostApplication();
    let id = front.and_then(|a| a.bundleIdentifier()).map(|id| id.to_string());
    id.is_some_and(|id| id.starts_with("com.microsoft.teams"))
}

/// Minutes since midnight on this computer's clock.
pub fn minutes_today() -> u32 {
    // SAFETY: fills in one structure; `localtime_r` only reads the time that it gets.
    let now = unsafe {
        let mut now: libc::tm = std::mem::zeroed();
        let time = libc::time(std::ptr::null_mut());
        libc::localtime_r(&time, &mut now);
        now
    };
    (now.tm_hour.clamp(0, 23) * 60 + now.tm_min.clamp(0, 59)) as u32
}

/// macOS starts what has a file in this folder.
fn startup_file() -> PathBuf {
    library().join("LaunchAgents").join("local.message.island.plist")
}
pub fn starts_at_login() -> bool {
    startup_file().exists()
}
pub fn set_starts_at_login(on: bool) {
    let file = startup_file();
    let done = if on { write_startup(&file) } else { std::fs::remove_file(&file) };
    if let Err(e) = done {
        eprintln!("Can't change the start at login: {e}");
    }
}
fn write_startup(file: &std::path::Path) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    if exe.to_string_lossy().contains("/AppTranslocation/") {
        // macOS runs a downloaded app from a passing place until it was moved
        return Err(std::io::Error::other("move the app to Applications first"));
    }
    let exe = exe.to_string_lossy().replace('&', "&amp;").replace('<', "&lt;");
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let head = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">"#;
    std::fs::write(
        file,
        format!(
            "{head}\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>local.message.island</string>\n<key>ProgramArguments</key><array><string>{exe}</string></array>\n<key>RunAtLoad</key><true/>\n</dict></plist>\n"
        ),
    )
}
