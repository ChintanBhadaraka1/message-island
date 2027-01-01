//! Windows: a layered window. `UpdateLayeredWindow` moves, resizes and paints in one step, blends every pixel with what
//! is behind it, and lets clicks through where the window is fully clear.

use super::{Area, Item, Signal, desktop::Bgra, desktop::Desktop, headless::Picture};
use crate::icon;
use slint::LogicalPosition;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType, SoftwareRenderer};
use slint::platform::{PointerEventButton, WindowEvent};
use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmFlush, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    SetProcessWorkingSetSize,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WAKE: u32 = WM_APP + 1;
const TRAY: u32 = WM_APP + 2;
const MENU: u32 = WM_APP + 3;
/// Another copy of the app was started.
const AGAIN: u32 = WM_APP + 4;
/// Windows tells about full-screen apps with this.
const BAR: u32 = WM_APP + 5;
/// Test runs only: save the window's own picture, because the island is left out of screenshots.
const PICTURE: u32 = WM_APP + 6;
/// Test runs only: choose an entry of the menu by its number.
const CHOOSE: u32 = WM_APP + 7;
const CLASS: &str = "MessageIslandWindow";
const KEY_LIST: i32 = 1;
const KEY_PAUSE: i32 = 2;

thread_local! {
    /// The window procedure is a plain function, so it finds the island here.
    static ISLAND: RefCell<Option<Desktop>> = const { RefCell::new(None) };
}

pub struct Native {
    hwnd: HWND,
    window: Rc<MinimalSoftwareWindow>,
    /// What Slint painted
    canvas: RefCell<Option<Canvas>>,
    /// The place on the desktop whose screen the island is on. None: the main screen
    follow: Cell<Option<(i32, i32)>>,
    tracking: Cell<bool>,
    menu: RefCell<Vec<Item>>,
    menu_open: Cell<bool>,
    /// Whether the shortcuts are on, and whether AltGr+M writes a letter
    keys: Cell<Option<(bool, bool)>>,
    tray: RefCell<Option<NOTIFYICONDATAW>>,
    /// Explorer sends this message when it has started again and lost all tray icons.
    taskbar_back: u32,
}

/// The picture of the window, in memory that both we and Windows can use.
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    pixels: *mut Bgra,
    width: i32,
    height: i32,
}

impl Canvas {
    fn new(width: i32, height: i32) -> Option<Self> {
        // SAFETY: a top-down 32-bit bitmap of the given size; everything made here is freed in `drop`.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut pixels = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if bitmap.is_null() || pixels.is_null() {
                DeleteDC(dc);
                return None;
            }
            let before = SelectObject(dc, bitmap);
            Some(Self { dc, bitmap, before, pixels: pixels.cast(), width, height })
        }
    }

    fn pixels(&mut self) -> &mut [Bgra] {
        // SAFETY: the bitmap has exactly this many 32-bit pixels and lives as long as `self`.
        unsafe { std::slice::from_raw_parts_mut(self.pixels, (self.width * self.height) as usize) }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: made in `new` and not used after this.
        unsafe {
            SelectObject(self.dc, self.before);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

impl Native {
    pub fn open(window: Rc<MinimalSoftwareWindow>) -> Result<Self, String> {
        let (class, title) = (wide(CLASS), wide("Message Island"));
        // SAFETY: plain window creation; the strings outlive the calls.
        let hwnd = unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let app = GetModuleHandleW(null());
            let look = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(procedure),
                hInstance: app,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassExW(&look);
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                app,
                null(),
            )
        };
        if hwnd.is_null() {
            return Err(format!("Windows didn't open the window: {}", std::io::Error::last_os_error()));
        }
        let name = wide("TaskbarCreated");
        // SAFETY: registers a message by name.
        let taskbar_back = unsafe { RegisterWindowMessageW(name.as_ptr()) };
        Ok(Self {
            hwnd,
            window,
            canvas: RefCell::default(),
            follow: Cell::default(),
            tracking: Cell::new(false),
            menu: RefCell::default(),
            menu_open: Cell::new(false),
            keys: Cell::default(),
            tray: RefCell::default(),
            taskbar_back,
        })
    }

    pub fn attach(&self, desktop: &Desktop) {
        ISLAND.set(Some(desktop.clone()));
        self.watch_full_screen();
        // SAFETY: our own function, called in this thread.
        unsafe {
            // Other windows that stay on top can cover the island. Instead of looking every few seconds, claim the top
            // again when another window comes to the front.
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                null_mut(),
                Some(other_window),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
        }
    }

    /// Turns the shortcuts on or off. One that another app has taken simply doesn't work.
    pub fn set_shortcuts(&self, on: bool) -> [&'static str; 2] {
        // On some keyboards, such as the German one, AltGr+M writes a letter, and for Windows that is Ctrl+Alt+M.
        let taken = writes_with_altgr(b'M');
        if self.keys.replace(Some((on, taken))) != Some((on, taken)) {
            self.change_shortcuts(on, taken);
        }
        match (on, taken) {
            (false, _) => ["", ""],
            (true, true) => ["Ctrl+Alt+Shift+M", ""],
            (true, false) => ["Ctrl+Alt+M", "Ctrl+Alt+Shift+M"],
        }
    }
    fn change_shortcuts(&self, on: bool, taken: bool) {
        // SAFETY: our own window.
        unsafe {
            UnregisterHotKey(self.hwnd, KEY_LIST);
            UnregisterHotKey(self.hwnd, KEY_PAUSE);
            if on {
                let keys = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
                if taken {
                    RegisterHotKey(self.hwnd, KEY_LIST, keys | MOD_SHIFT, b'M' as u32);
                } else {
                    RegisterHotKey(self.hwnd, KEY_LIST, keys, b'M' as u32);
                    RegisterHotKey(self.hwnd, KEY_PAUSE, keys | MOD_SHIFT, b'M' as u32);
                }
            }
        }
    }

    /// An "app bar" without a place on the screen is told when a full-screen app opens or closes, so nobody has to ask.
    fn watch_full_screen(&self) {
        // SAFETY: a zeroed structure is valid; only the named fields are used.
        unsafe {
            let mut bar: APPBARDATA = std::mem::zeroed();
            bar.cbSize = size_of::<APPBARDATA>() as u32;
            bar.hWnd = self.hwnd;
            bar.uCallbackMessage = BAR;
            SHAppBarMessage(ABM_NEW, &mut bar);
        }
    }
    pub fn full_screen(&self) -> bool {
        let mut state = 0;
        // SAFETY: fills in one number.
        let known = unsafe { SHQueryUserNotificationState(&mut state) } >= 0;
        let busy = known
            && [QUNS_NOT_PRESENT, QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE].contains(&state);
        // The first is a locked screen. Windows doesn't say the others while "Do not disturb" is on
        busy || self.is_covered()
    }

    /// Whether the window in front has no frame and fills its whole screen, and that is the island's screen as well.
    fn is_covered(&self) -> bool {
        // SAFETY: asks about a window, which may be gone already, and fills in structures of the size they are told.
        unsafe {
            let front = GetForegroundWindow();
            let style = GetWindowLongW(front, GWL_STYLE) as u32;
            if front.is_null() || front == self.hwnd || style & WS_CAPTION == WS_CAPTION || IsWindowVisible(front) == 0
            {
                return false;
            }
            let mut class = [0u16; 32];
            let length = GetClassNameW(front, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
            let desktop =
                ["Progman", "WorkerW", "Shell_TrayWnd", "Windows.UI.Core.CoreWindow", "XamlExplorerHostIslandWindow"];
            if desktop.contains(&String::from_utf16_lossy(&class[..length]).as_str()) {
                return false;
            }
            let screen = MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            let mut r: RECT = std::mem::zeroed();
            if screen != self.screen() || GetMonitorInfoW(screen, &mut info) == 0 || GetWindowRect(front, &mut r) == 0 {
                return false;
            }
            let all = info.rcMonitor;
            r.left <= all.left && r.top <= all.top && r.right >= all.right && r.bottom >= all.bottom
        }
    }

    /// Leaves the island out of screenshots and shared screens. Windows can do that since version 2004; before, it would
    /// become a black box there, which is still better than showing a message.
    pub fn set_private(&self, on: bool) {
        // SAFETY: our own window.
        unsafe {
            if !on {
                SetWindowDisplayAffinity(self.hwnd, WDA_NONE);
            } else if SetWindowDisplayAffinity(self.hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 {
                SetWindowDisplayAffinity(self.hwnd, WDA_MONITOR);
            }
        }
    }

    pub fn raise(&self) {
        if self.menu_open.get() {
            return; // or the island would cover its own menu
        }
        let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        // SAFETY: our own window.
        unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, keep) };
    }

    // ---- Tray and menu

    pub fn set_tray(&self) {
        // SAFETY: a zeroed structure is valid; only the named fields are used.
        let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.hwnd;
        data.uID = 1;
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        data.uCallbackMessage = TRAY;
        data.hIcon = tray_icon();
        copy_text("Message Island", &mut data.szTip);
        // SAFETY: the structure is filled in above.
        unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
        self.tray.replace(Some(data));
    }
    pub fn set_tip(&self, text: &str) {
        if let Some(data) = self.tray.borrow_mut().as_mut() {
            copy_text(text, &mut data.szTip);
            // SAFETY: the structure from `set_tray` with another text.
            unsafe { Shell_NotifyIconW(NIM_MODIFY, data) };
        }
    }
    pub fn set_menu(&self, items: Vec<Item>) {
        self.menu.replace(items);
    }
    pub fn open_menu(&self) {
        // SAFETY: only leaves a message for our own window.
        unsafe { PostMessageW(self.hwnd, MENU, 0, 0) };
    }

    /// Shows the menu at the pointer and waits for a choice. Windows runs its own message loop meanwhile, so a timer
    /// keeps the island going.
    fn run_menu(&self) -> Option<u32> {
        let items = self.menu.borrow().clone();
        // SAFETY: the menu is made, shown and destroyed here; the texts live through each call.
        let chosen = unsafe {
            let menu = CreatePopupMenu();
            for item in &items {
                let mark = |on: bool| if on { MF_CHECKED } else { 0 };
                match item {
                    Item::Line => AppendMenuW(menu, MF_SEPARATOR, 0, null()),
                    Item::Entry { id, label, keys } => {
                        let text = if keys.is_empty() { label.clone() } else { format!("{label}\t{keys}") };
                        AppendMenuW(menu, MF_STRING, *id as usize, wide(&text).as_ptr())
                    }
                    Item::Tick { id, label, on } => {
                        AppendMenuW(menu, MF_STRING | mark(*on), *id as usize, wide(label).as_ptr())
                    }
                    Item::Choice { label, options } => {
                        let sub = CreatePopupMenu();
                        for (id, label, on) in options {
                            AppendMenuW(sub, MF_STRING, *id as usize, wide(label).as_ptr());
                            if *on {
                                let (first, last) = (options[0].0, options[options.len() - 1].0);
                                CheckMenuRadioItem(sub, first, last, *id, MF_BYCOMMAND);
                            }
                        }
                        AppendMenuW(menu, MF_POPUP, sub as usize, wide(label).as_ptr())
                    }
                };
            }
            let mut at = POINT { x: 0, y: 0 };
            GetCursorPos(&mut at);
            SetForegroundWindow(self.hwnd); // or the menu wouldn't close after a click elsewhere
            SetTimer(self.hwnd, 1, 30, None);
            let how = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
            let chosen = TrackPopupMenu(menu, how, at.x, at.y, 0, self.hwnd, null());
            KillTimer(self.hwnd, 1);
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            chosen
        };
        (chosen > 0).then_some(chosen as u32)
    }

    /// Moves to the screen with the pointer and stays there until the next call, or back to the main screen.
    pub fn follow_pointer(&self, on: bool) {
        let mut at = POINT { x: 0, y: 0 };
        // SAFETY: fills in a place.
        let known = on && unsafe { GetCursorPos(&mut at) } != 0;
        self.follow.set(known.then_some((at.x, at.y)));
    }
    fn screen(&self) -> HMONITOR {
        let (x, y) = self.follow.get().unwrap_or_default();
        let how = if self.follow.get().is_some() { MONITOR_DEFAULTTONEAREST } else { MONITOR_DEFAULTTOPRIMARY };
        // SAFETY: asks which screen a place is on.
        unsafe { MonitorFromPoint(POINT { x, y }, how) }
    }
    pub fn scale(&self) -> f32 {
        let (mut x, mut y) = (0, 0);
        // SAFETY: fills in two numbers.
        let known = unsafe { GetDpiForMonitor(self.screen(), MDT_EFFECTIVE_DPI, &mut x, &mut y) >= 0 };
        (if known { x as f32 / 96.0 } else { 1.0 }).clamp(0.75, 6.0)
    }

    /// The screen without the taskbar.
    pub fn free_area(&self) -> Area {
        // SAFETY: fills in one structure of the size it is told.
        unsafe {
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(self.screen(), &mut info) == 0 {
                return Area { x: 0, y: 0, width: 1280, height: 720 };
            }
            let r = info.rcWork;
            Area { x: r.left, y: r.top, width: r.right - r.left, height: r.bottom - r.top }
        }
    }

    /// Nothing to do: Windows lets clicks through wherever the picture is fully clear.
    pub fn set_touchable(&self, _: Area) {}

    pub fn set_visible(&self, on: bool) {
        // SAFETY: our own window.
        unsafe { ShowWindow(self.hwnd, if on { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
        if !on {
            // Nothing to do until the next message, so give back the memory that is only needed for painting.
            self.canvas.replace(None);
            // SAFETY: our own process; the two values mean "as little as possible for now".
            unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
        }
    }

    /// Paints a frame and puts it on the screen, at its new place and size if that changed.
    pub fn present(&self, renderer: &SoftwareRenderer, area: Area) {
        let mut slot = self.canvas.borrow_mut();
        if !slot.as_ref().is_some_and(|c| (c.width, c.height) == (area.width, area.height)) {
            *slot = Canvas::new(area.width, area.height);
            renderer.set_repaint_buffer_type(RepaintBufferType::NewBuffer);
        }
        let Some(canvas) = slot.as_mut() else { return };
        renderer.render(canvas.pixels(), area.width as usize);
        renderer.set_repaint_buffer_type(RepaintBufferType::ReusedBuffer);
        let source = canvas.dc;
        let (at, size, from) =
            (POINT { x: area.x, y: area.y }, SIZE { cx: area.width, cy: area.height }, POINT { x: 0, y: 0 });
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: our own window and bitmap; the structures live through the call.
        unsafe {
            GdiFlush();
            UpdateLayeredWindow(self.hwnd, null_mut(), &at, &size, source, &from, 0, &blend, ULW_ALPHA);
        }
    }

    fn save_picture(&self) {
        let Some(folder) = std::env::var_os("ISLAND_PROFILE").filter(|p| !p.is_empty()) else { return };
        if let Some(c) = self.canvas.borrow_mut().as_mut() {
            let (width, height) = (c.width as u32, c.height as u32);
            let rgba = c.pixels().iter().flat_map(|p| p.straight()).collect();
            let folder = std::path::Path::new(&folder);
            let saved = std::fs::create_dir_all(folder)
                .and_then(|()| Picture { width, height, rgba }.save(&folder.join("window.png")));
            if let Err(e) = saved {
                eprintln!("Can't save the picture: {e}");
            }
        }
    }

    /// Handles everything that has arrived. False: time to quit.
    pub fn handle_events(&self, _: &Desktop) -> bool {
        // SAFETY: the usual message loop.
        unsafe {
            let mut m: MSG = std::mem::zeroed();
            while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if m.message == WM_QUIT {
                    return false;
                }
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        true
    }

    /// Sleeps until something happens.
    pub fn wait(&self, limit: Option<Duration>) {
        let ms = limit.map_or(INFINITE_WAIT, |d| d.as_micros().div_ceil(1000).min(INFINITE_WAIT as u128 - 1) as u32);
        // SAFETY: waits for messages only, no handles.
        unsafe { MsgWaitForMultipleObjectsEx(0, null(), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
    }

    /// Waits until Windows has shown the last frame, so animations run at the screen's own pace.
    pub fn next_frame(&self) {
        // SAFETY: no arguments.
        if unsafe { DwmFlush() } < 0 {
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    pub fn waker(&self) -> Arc<dyn Fn() + Send + Sync> {
        let hwnd = self.hwnd as usize;
        // SAFETY: PostMessage may be called from any thread, also for a window that is gone.
        Arc::new(move || unsafe {
            PostMessageW(hwnd as HWND, WAKE, 0, 0);
        })
    }

    fn at(&self, l: LPARAM) -> LogicalPosition {
        let scale = self.window.scale_factor();
        LogicalPosition::new((l as i16) as f32 / scale, ((l >> 16) as i16) as f32 / scale)
    }

    /// Returns what the message asks for, or None for the default.
    fn message(&self, desktop: &Desktop, message: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let window = &self.window;
        if message == self.taskbar_back && message != 0 {
            self.set_tray();
            self.watch_full_screen();
            return Some(0);
        }
        let press = |button| WindowEvent::PointerPressed { position: self.at(l), button };
        let release = |button| WindowEvent::PointerReleased { position: self.at(l), button };
        match message {
            WAKE | WM_TIMER => desktop.turn(),
            WM_MOUSEACTIVATE => return Some(MA_NOACTIVATE as LRESULT),
            WM_MOUSEMOVE => {
                if !self.tracking.replace(true) {
                    let mut ask = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: asks for one WM_MOUSELEAVE.
                    unsafe { TrackMouseEvent(&mut ask) };
                }
                window.dispatch_event(WindowEvent::PointerMoved { position: self.at(l) });
            }
            WM_MOUSELEAVE => {
                self.tracking.set(false);
                window.dispatch_event(WindowEvent::PointerExited);
            }
            WM_LBUTTONDOWN => window.dispatch_event(press(PointerEventButton::Left)),
            WM_LBUTTONUP => window.dispatch_event(release(PointerEventButton::Left)),
            WM_RBUTTONDOWN => window.dispatch_event(press(PointerEventButton::Right)),
            WM_RBUTTONUP => window.dispatch_event(release(PointerEventButton::Right)),
            WM_MOUSEWHEEL => {
                let mut p = POINT { x: (l as i16) as i32, y: ((l >> 16) as i16) as i32 };
                // SAFETY: turns a place on the screen into one in our window.
                unsafe { ScreenToClient(self.hwnd, &mut p) };
                let scale = window.scale_factor();
                let delta_y = ((w >> 16) as i16) as f32 / WHEEL_DELTA as f32 * 60.0;
                let position = LogicalPosition::new(p.x as f32 / scale, p.y as f32 / scale);
                window.dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y });
            }
            WM_DPICHANGED | WM_DISPLAYCHANGE => desktop.place(),
            WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED => {
                desktop.place();
                desktop.signal(Signal::Theme);
                return None;
            }
            WM_HOTKEY if w as i32 == KEY_PAUSE => desktop.signal(Signal::PauseOrResume),
            WM_HOTKEY if w as i32 == KEY_LIST => desktop.signal(Signal::OpenList),
            WM_POWERBROADCAST => {
                if w as u32 == PBT_APMRESUMEAUTOMATIC {
                    desktop.place();
                    desktop.signal(Signal::Woke);
                }
                return Some(1);
            }
            AGAIN => desktop.signal(Signal::OpenedAgain),
            BAR if w as u32 == ABN_FULLSCREENAPP => desktop.signal(Signal::Screen),
            BAR => {}
            CHOOSE if std::env::var_os("ISLAND_PROFILE").is_some() => desktop.signal(Signal::Menu(w as u32)),
            PICTURE => self.save_picture(),
            TRAY if l as u32 == WM_LBUTTONUP => desktop.signal(Signal::OpenList),
            TRAY if l as u32 == WM_RBUTTONUP => self.open_menu(),
            TRAY => {}
            MENU => {
                if self.menu_open.replace(true) {
                    return Some(0);
                }
                let chosen = self.run_menu();
                self.menu_open.set(false);
                if let Some(id) = chosen {
                    desktop.signal(Signal::Menu(id));
                }
            }
            WM_ENDSESSION if w != 0 => {
                // Windows is shutting down: leave the event loop, which saves the settings.
                let _ = slint::quit_event_loop();
            }
            // The setup file asks a running island to quit this way.
            WM_CLOSE => {
                let _ = slint::quit_event_loop();
            }
            _ => return None,
        }
        Some(0)
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        if let Some(data) = self.tray.borrow().as_ref() {
            // SAFETY: the structure from `set_tray`.
            unsafe { Shell_NotifyIconW(NIM_DELETE, data) };
        }
        // SAFETY: takes back what `watch_full_screen` asked for.
        unsafe {
            let mut bar: APPBARDATA = std::mem::zeroed();
            bar.cbSize = size_of::<APPBARDATA>() as u32;
            bar.hWnd = self.hwnd;
            SHAppBarMessage(ABM_REMOVE, &mut bar);
        }
    }
}

/// Whether this key together with AltGr writes something on the keyboard that is in use.
fn writes_with_altgr(key: u8) -> bool {
    let mut state = [0u8; 256];
    (state[VK_CONTROL as usize], state[VK_MENU as usize]) = (0x80, 0x80);
    let mut text = [0u16; 8];
    // SAFETY: the buffers have the sizes that Windows is told. Flag 4 leaves the state of the keyboard as it is.
    let count = unsafe {
        // The layout belongs to the window that is written in.
        let layout = GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), null_mut()));
        let scan = MapVirtualKeyExW(key as u32, MAPVK_VK_TO_VSC, layout);
        ToUnicodeEx(key as u32, scan, state.as_ptr(), text.as_mut_ptr(), text.len() as i32, 4, layout)
    };
    count != 0 && text[0] >= 32
}

/// Another app came to the front.
unsafe extern "system" fn other_window(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    let island = ISLAND.try_with(|i| i.try_borrow().ok().and_then(|i| i.clone())).ok().flatten();
    if let Some(d) = island {
        d.raise();
        d.signal(Signal::Screen);
    }
}

/// Tells the copy that is already running to show itself.
pub fn call_other_copy() {
    let class = wide(CLASS);
    // SAFETY: looks for a window by its class and leaves a message for it.
    unsafe {
        let other = FindWindowW(class.as_ptr(), null());
        if !other.is_null() {
            PostMessageW(other, AGAIN, 0, 0);
        }
    }
}

fn copy_text(text: &str, to: &mut [u16]) {
    to.fill(0);
    let room = to.len() - 1;
    for (a, b) in to[..room].iter_mut().zip(text.encode_utf16()) {
        *a = b;
    }
}

fn tray_icon() -> HICON {
    // SAFETY: the bitmaps have the sizes given to Windows, which copies them into the icon.
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON).clamp(16, 128);
        let Some(mut canvas) = Canvas::new(size, size) else { return null_mut() };
        for (to, c) in canvas.pixels().iter_mut().zip(icon::tray(size as u32).as_chunks::<4>().0) {
            *to = Bgra(u32::from_le_bytes([c[2], c[1], c[0], c[3]]));
        }
        GdiFlush();
        let mask = CreateBitmap(size, size, 1, 1, null());
        let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: canvas.bitmap };
        let icon = CreateIconIndirect(&info);
        DeleteObject(mask);
        icon
    }
}

// ---- Settings of Windows

fn read_number(path: &str, name: &str) -> Option<u32> {
    let (path, name) = (wide(path), wide(name));
    let (mut value, mut size) = (0u32, 4u32);
    // SAFETY: reads at most four bytes into `value`.
    let done = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };
    (done == ERROR_SUCCESS).then_some(value)
}

/// Whether apps should be dark.
pub fn dark() -> bool {
    let theme = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    read_number(theme, "AppsUseLightTheme") == Some(0)
}

/// "Animation effects" is turned off in Windows.
pub fn reduced_motion() -> bool {
    let mut on = 1i32;
    // SAFETY: fills in one BOOL.
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) != 0 && on == 0 }
}

pub fn config_folder() -> std::path::PathBuf {
    std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, Into::into)
}

pub fn open_page(url: &str) {
    if url.starts_with("https://") {
        open(url);
    }
}
/// Opens one of our own text files in the person's editor.
pub fn open_file(file: &std::path::Path) {
    open(&file.to_string_lossy());
}
/// Opens an address or a program of ours, never something from a message.
fn open(what: &str) {
    let (verb, what) = (wide("open"), wide(what));
    // SAFETY: the texts live through the call.
    unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), what.as_ptr(), null(), null(), SW_SHOWNORMAL) };
}

/// The page of Windows' settings where apps get access to notifications.
pub fn open_permission() {
    open("ms-settings:privacy-notifications");
}

/// Minutes since midnight on this computer's clock.
pub fn minutes_today() -> u32 {
    // SAFETY: fills in one structure.
    let now = unsafe {
        let mut now = std::mem::zeroed();
        GetLocalTime(&mut now);
        now
    };
    now.wHour as u32 * 60 + now.wMinute as u32
}

// ---- Teams' own window

/// Brings Teams to the front, or starts it if it has no window. `app` is the id of the app that the message came from.
pub fn bring_teams(app: &str) {
    let mut found = Found::default();
    // SAFETY: the callback gets a pointer to `found`, which lives through the call.
    unsafe { EnumWindows(Some(look_at), (&raw mut found) as LPARAM) };
    let Some(hwnd) = found.app.or(found.page) else {
        // The web app has no address of its own, and without the Teams app Windows would ask what to open this with.
        let own = app.starts_with("msteams") || app.starts_with("com.squirrel");
        return if own { open("msteams:") } else { open_page("https://teams.microsoft.com/") };
    };
    // SAFETY: a window that existed a moment ago; if it's gone, the calls do nothing.
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
}

/// Whether the window in front shows Teams, the app or the website.
pub fn teams_in_front() -> bool {
    // SAFETY: asks for a window. The two functions below also handle one that is gone.
    let front = unsafe { GetForegroundWindow() };
    let program = program_of(front);
    let title = title_of(front);
    // As Teams on the web writes it. Other pages can also have the name in their title.
    is_teams(&program) || is_teams_page(&program, &title) && title.contains("| Microsoft Teams")
}
fn is_teams(program: &str) -> bool {
    program == "ms-teams.exe" || program == "teams.exe"
}
fn is_teams_page(program: &str, title: &str) -> bool {
    title.contains("Microsoft Teams") && ["msedge.exe", "chrome.exe", "firefox.exe"].contains(&program)
}
pub fn title_of(hwnd: HWND) -> String {
    let mut text = [0u16; 512];
    // SAFETY: the buffer has the size that Windows is told.
    let length = unsafe { GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&text[..length])
}

/// The first windows of the Teams app, and of Teams in a browser, from front to back.
#[derive(Default)]
struct Found {
    app: Option<HWND>,
    page: Option<HWND>,
}

unsafe extern "system" fn look_at(hwnd: HWND, found: LPARAM) -> windows_sys::core::BOOL {
    // SAFETY: `found` is the pointer from `bring_teams`; the buffers have the sizes that Windows is told.
    unsafe {
        let found = &mut *(found as *mut Found);
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
        if IsWindowVisible(hwnd) == 0 || cloaked == 1 {
            return 1; // Teams also keeps hidden windows. (2 is a window on another virtual desktop.)
        }
        let title = title_of(hwnd);
        if title.is_empty() {
            return 1;
        }
        let program = program_of(hwnd);
        if is_teams(&program) {
            found.app = found.app.or(Some(hwnd));
        } else if is_teams_page(&program, &title) {
            found.page = found.page.or(Some(hwnd));
        }
        found.app.is_none() as i32
    }
}

/// The file name of the program that a window belongs to, in small letters.
pub fn program_of(hwnd: HWND) -> String {
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    // SAFETY: the handle is closed again; the buffer has the size that Windows is told.
    let known = unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(hwnd, &mut id);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return String::new();
        }
        let known = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut length) != 0;
        CloseHandle(process);
        known
    };
    let path = if known { String::from_utf16_lossy(&path[..length as usize]) } else { String::new() };
    path.rsplit('\\').next().unwrap_or_default().to_lowercase()
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "local.message.island";

pub fn starts_at_login() -> bool {
    let (path, name) = (wide(RUN), wide(RUN_NAME));
    // SAFETY: only asks whether the value exists.
    let there = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), null_mut())
            == ERROR_SUCCESS
    };
    there && !is_switched_off()
}

/// Where Task Manager and Settings note that an app may not start with Windows
const RUN_OK: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

fn is_switched_off() -> bool {
    let (path, name) = (wide(RUN_OK), wide(RUN_NAME));
    let (mut note, mut size) = ([0u8; 64], 64u32);
    let to = (&raw mut note).cast();
    // SAFETY: reads at most 64 bytes into `note`.
    let done = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr(), RRF_RT_REG_BINARY, null_mut(), to, &mut size)
    };
    done == ERROR_SUCCESS && size > 0 && note[0] & 1 == 1
}

pub fn set_starts_at_login(on: bool) {
    let (path, name) = (wide(RUN), wide(RUN_NAME));
    let Ok(exe) = std::env::current_exe() else { return };
    let command = wide(&format!("\"{}\"", exe.display()));
    let noted = wide(RUN_OK);
    // SAFETY: the texts live through the calls, and the size is that of the text with its end.
    unsafe {
        RegDeleteKeyValueW(HKEY_CURRENT_USER, noted.as_ptr(), name.as_ptr());
        if on {
            let size = (command.len() * 2) as u32;
            RegSetKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr(), REG_SZ, command.as_ptr().cast(), size);
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr());
        }
    }
}

const INFINITE_WAIT: u32 = u32::MAX;

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Cloned, so that nothing stays borrowed while the message is handled: handling it can send another one.
    let island = ISLAND.try_with(|i| i.try_borrow().ok().and_then(|i| i.clone())).ok().flatten();
    let answer = island.and_then(|d| {
        let native = d.native();
        (native.hwnd == hwnd).then(|| native.message(&d, message, w, l)).flatten()
    });
    // SAFETY: passes on exactly what Windows gave us.
    answer.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, message, w, l) })
}
