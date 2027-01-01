//! Stands in for the Teams app in the tests: a window with the class and the program name that Teams has, and a web page
//! with a made-up banner in it, as Teams draws its own. What is inside the real banner isn't known, so this can only show
//! that such a window is noticed and read.
//! Usage: ms-teams <title> <width> <height> <top, twice or normal> <milliseconds on the screen> <file.html>

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
    use std::io::Write;
    use std::num::NonZeroIsize;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    struct Window(HWND);
    impl HasWindowHandle for Window {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let handle = Win32WindowHandle::new(NonZeroIsize::new(self.0 as isize).ok_or(HandleError::Unavailable)?);
            // SAFETY: the window lives until the end of the program.
            Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(handle)) })
        }
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [title, width, height, top, stay, file] = &args[..] else { panic!("six arguments, please") };
    let (width, height): (i32, i32) = (width.parse().unwrap(), height.parse().unwrap());
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let class = wide("TeamsWebView");
    let banner = top != "normal";
    // SAFETY: a plain window of our own.
    let window = unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let about = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&about);
        let (style, more) = if banner {
            (WS_POPUP, WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)
        } else {
            (WS_OVERLAPPEDWINDOW, 0)
        };
        let (x, y) = (GetSystemMetrics(SM_CXSCREEN) - width - 12, GetSystemMetrics(SM_CYSCREEN) - height - 60);
        CreateWindowExW(
            more,
            class.as_ptr(),
            wide(title).as_ptr(),
            style,
            x,
            y.max(0),
            width,
            height,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    assert!(!window.is_null());
    let page = std::fs::read_to_string(file).unwrap();
    let _view = wry::WebViewBuilder::new().with_html(page).build(&Window(window)).unwrap();
    let pump = |time: Duration| {
        let until = Instant::now() + time;
        while Instant::now() < until {
            // SAFETY: the usual loop for messages.
            unsafe {
                let mut m = std::mem::zeroed();
                while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            let left = until.saturating_duration_since(Instant::now()).as_millis() as u32 + 1;
            // SAFETY: waits for the next message, as every app does.
            unsafe { MsgWaitForMultipleObjectsEx(0, std::ptr::null(), left, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        }
    };
    pump(Duration::from_millis(2500)); // the page is ready before it is shown, as in Teams
    for again in [false, true] {
        if again && top != "twice" {
            break;
        }
        // SAFETY: our own window.
        unsafe { ShowWindow(window, if banner { SW_SHOWNOACTIVATE } else { SW_SHOW }) };
        println!("{}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis());
        std::io::stdout().flush().unwrap();
        pump(Duration::from_millis(stay.parse().unwrap()));
        // SAFETY: as above.
        unsafe { ShowWindow(window, SW_HIDE) };
        pump(Duration::from_millis(if top == "twice" { 4000 } else { 0 }));
    }
}

#[cfg(not(windows))]
fn main() {}
