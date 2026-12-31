//! The event loop and window that all systems share. `system` holds the calls for each of them.

use super::{Item, Signal, Stage, system::Native};
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType, SoftwareRenderer, TargetPixel,
};
use slint::platform::{EventLoopProxy, Platform, WindowAdapter, WindowEvent};
use slint::{EventLoopError, PhysicalSize, PlatformError};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// One pixel as every system wants it: blue, green, red, alpha, with the colours already multiplied by alpha.
#[derive(Clone, Copy, Default)]
#[repr(transparent)]
pub struct Bgra(pub u32);

impl Bgra {
    /// Red, green, blue and alpha, with the colours no longer multiplied by alpha.
    #[cfg(windows)]
    pub fn straight(self) -> [u8; 4] {
        let [b, g, r, a] = self.0.to_le_bytes();
        let part = |c: u8| if a == 0 { 0 } else { (c as u32 * 255 / a as u32).min(255) as u8 };
        [part(r), part(g), part(b), a]
    }
}

impl From<Bgra> for PremultipliedRgbaColor {
    fn from(p: Bgra) -> Self {
        let [blue, green, red, alpha] = p.0.to_le_bytes();
        Self { red, green, blue, alpha }
    }
}
impl TargetPixel for Bgra {
    fn blend(&mut self, color: PremultipliedRgbaColor) {
        let mut under = PremultipliedRgbaColor::from(*self);
        under.blend(color);
        self.0 = u32::from_le_bytes([under.blue, under.green, under.red, under.alpha]);
    }
    fn from_rgb(red: u8, green: u8, blue: u8) -> Self {
        Self(u32::from_le_bytes([blue, green, red, 255]))
    }
    fn background() -> Self {
        Self(0)
    }
}

type Listener = Rc<dyn Fn(Signal)>;
type Job = Box<dyn FnOnce() + Send>;

/// Work handed over by other threads.
#[derive(Default)]
struct Inbox {
    jobs: Mutex<VecDeque<Job>>,
    quit: AtomicBool,
}

struct Proxy {
    inbox: Arc<Inbox>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl EventLoopProxy for Proxy {
    fn quit_event_loop(&self) -> Result<(), EventLoopError> {
        self.inbox.quit.store(true, Ordering::SeqCst);
        (self.wake)();
        Ok(())
    }
    fn invoke_from_event_loop(&self, job: Job) -> Result<(), EventLoopError> {
        self.inbox.jobs.lock().unwrap_or_else(PoisonError::into_inner).push_back(job);
        (self.wake)();
        Ok(())
    }
}

/// The window on the screen. Cheap to clone.
#[derive(Clone)]
pub struct Desktop(Rc<Inner>);

pub struct Inner {
    pub window: Rc<MinimalSoftwareWindow>,
    pub native: Native,
    inbox: Arc<Inbox>,
    stage: Cell<Stage>,
    visible: Cell<bool>,
    /// Set while a frame is drawn or jobs run, because a menu's own message loop can call `turn` again.
    busy: Cell<bool>,
    placed: RefCell<Option<super::Area>>,
    listener: RefCell<Option<Listener>>,
}

impl Desktop {
    pub fn install() -> Result<Self, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        let native = Native::open(window.clone()).map_err(PlatformError::Other)?;
        window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: native.scale() });
        let desktop = Self(Rc::new(Inner {
            window,
            native,
            inbox: Arc::default(),
            stage: Cell::default(),
            visible: Cell::new(false),
            busy: Cell::new(false),
            placed: RefCell::default(),
            listener: RefCell::default(),
        }));
        desktop.0.native.attach(&desktop);
        slint::platform::set_platform(Box::new(desktop.clone())).map_err(|e| PlatformError::Other(e.to_string()))?;
        Ok(desktop)
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub fn native(&self) -> &Native {
        &self.0.native
    }

    /// Sets the size and the place of the window.
    pub fn set_stage(&self, stage: Stage) {
        self.0.stage.set(stage);
        self.place();
    }

    /// Puts the window where the stage says. Also called when the screen changed.
    pub fn place(&self) {
        let i = &self.0;
        let (free, scale) = (i.native.free_area(), i.native.scale());
        if (scale - i.window.scale_factor()).abs() > 0.001 {
            i.window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: scale });
            i.placed.replace(None);
        }
        let area = i.stage.get().place(free, scale);
        let old = i.placed.replace(Some(area));
        if old != Some(area) {
            if old.is_none_or(|o| (o.width, o.height) != (area.width, area.height)) {
                i.window.set_size(PhysicalSize::new(area.width as u32, area.height as u32));
            }
            let room = (i.stage.get().room * scale).round() as i32;
            i.native.set_touchable(super::Area {
                x: room,
                y: room,
                width: (area.width - room * 2).max(1),
                height: (area.height - room * 2).max(1),
            });
            i.window.request_redraw(); // moving and painting happen together, in `present`
        }
    }

    pub fn set_visible(&self, on: bool) {
        if self.0.visible.replace(on) != on {
            self.0.native.set_visible(on);
            if !on {
                // Not every system says that the pointer has left a window that went away under it.
                self.0.window.dispatch_event(WindowEvent::PointerExited);
            }
            self.0.window.request_redraw();
        }
    }

    pub fn listen(&self, to: impl Fn(Signal) + 'static) {
        self.0.listener.replace(Some(Rc::new(to)));
    }
    pub fn signal(&self, what: Signal) {
        let listener = self.0.listener.borrow().clone();
        if let Some(f) = listener {
            f(what);
        }
    }
    /// Adds the tray icon.
    pub fn set_tray(&self) {
        self.0.native.set_tray();
    }
    pub fn set_menu(&self, items: Vec<Item>) {
        self.0.native.set_menu(items);
    }
    pub fn set_tip(&self, text: &str) {
        self.0.native.set_tip(text);
    }
    /// Opens the menu at the pointer, a moment later.
    #[cfg(windows)]
    pub fn open_menu(&self) {
        self.0.native.open_menu();
    }
    /// Turns the shortcuts on or off. Returns those that work now: for the last messages, and for a pause.
    pub fn set_shortcuts(&self, on: bool) -> [&'static str; 2] {
        self.0.native.set_shortcuts(on)
    }
    /// Keeps the island out of screenshots and shared screens, where the system can do that.
    pub fn set_private(&self, on: bool) {
        self.0.native.set_private(on);
    }
    /// The free height of the island's screen, in logical pixels.
    pub fn free_height(&self) -> f32 {
        self.0.native.free_area().height as f32 / self.0.native.scale()
    }
    /// Whether a full-screen app, a game or a presentation is in front on the island's screen.
    pub fn full_screen(&self) -> bool {
        self.0.native.full_screen()
    }
    /// Moves to the screen with the pointer, or back to the main one.
    pub fn follow_pointer(&self, on: bool) {
        self.0.native.follow_pointer(on);
        self.place();
    }
    /// Puts the island above other windows that also want to stay on top.
    pub fn raise(&self) {
        self.0.native.raise();
    }

    /// Runs what is due: work from other threads, timers, animations, and a new frame if something changed.
    pub fn turn(&self) {
        let i = &self.0;
        if i.busy.replace(true) {
            return;
        }
        loop {
            let job = i.inbox.jobs.lock().unwrap_or_else(PoisonError::into_inner).pop_front();
            match job {
                Some(job) => job(),
                None => break,
            }
        }
        slint::platform::update_timers_and_animations();
        if i.visible.get() {
            let area = *i.placed.borrow();
            if let Some(area) = area {
                i.window.draw_if_needed(|r: &SoftwareRenderer| i.native.present(r, area));
            }
        }
        i.busy.set(false);
    }

    fn pause(&self) -> Option<Duration> {
        slint::platform::duration_until_next_timer_update()
    }
}

/// This loop stands in for macOS's own, which also frees what is left over after each round.
#[cfg(target_os = "macos")]
fn tidy(round: impl FnOnce() -> bool) -> bool {
    objc2::rc::autoreleasepool(|_| round())
}
#[cfg(not(target_os = "macos"))]
fn tidy(round: impl FnOnce() -> bool) -> bool {
    round()
}

impl Platform for Desktop {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.window.clone())
    }

    fn run_event_loop(&self) -> Result<(), PlatformError> {
        let i = &self.0;
        let round = || {
            if !i.native.handle_events(self) {
                return false;
            }
            self.turn();
            if i.inbox.quit.load(Ordering::SeqCst) {
                return false; // asked for in this turn, and the call that wakes us up has been handled already
            }
            if i.visible.get() && i.window.has_active_animations() {
                i.native.next_frame();
            } else if i.inbox.jobs.lock().unwrap_or_else(PoisonError::into_inner).is_empty() {
                i.native.wait(self.pause());
            }
            true
        };
        while !i.inbox.quit.load(Ordering::SeqCst) {
            if !tidy(round) {
                break;
            }
        }
        Ok(())
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(Proxy { inbox: self.0.inbox.clone(), wake: self.0.native.waker() }))
    }
}
