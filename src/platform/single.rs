//! Only one island at a time. A second copy tells the first one to show itself, and quits.

/// Held for as long as the app runs.
pub struct Only {
    #[cfg(windows)]
    _mutex: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(unix)]
    listener: std::os::unix::net::UnixListener,
}

/// Copies with different settings folders don't count as the same app.
fn name(folder: &std::path::Path) -> String {
    let hash = folder
        .to_string_lossy()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3));
    format!("message-island-{hash:016x}")
}

/// None: another copy is running and has been told.
#[cfg(windows)]
pub fn claim(folder: &std::path::Path) -> Option<Only> {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name = name(folder);
    let wide = super::system::wide(&format!("Local\\{name}"));
    // SAFETY: a named mutex, which Windows frees when the program ends.
    let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
    // SAFETY: reads the result of the call above.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        super::system::call_other_copy();
        return None;
    }
    Some(Only { _mutex: mutex })
}

#[cfg(unix)]
pub fn claim(folder: &std::path::Path) -> Option<Only> {
    use std::os::unix::net::{UnixListener, UnixStream};
    let name = name(folder);
    #[cfg(target_os = "linux")]
    let address = {
        use std::os::linux::net::SocketAddrExt;
        // An abstract name: it disappears with the program and leaves no file. The user is part of it.
        // SAFETY: getuid can't fail.
        std::os::unix::net::SocketAddr::from_abstract_name(format!("{name}-{}", unsafe { libc::getuid() })).ok()?
    };
    #[cfg(not(target_os = "linux"))]
    let address = {
        let file = std::env::temp_dir().join(name);
        let address = std::os::unix::net::SocketAddr::from_pathname(&file).ok()?;
        if UnixStream::connect_addr(&address).is_ok() {
            return None;
        }
        let _ = std::fs::remove_file(&file); // left over from a crash
        address
    };
    match UnixListener::bind_addr(&address) {
        Ok(listener) => Some(Only { listener }),
        Err(_) => {
            let _ = UnixStream::connect_addr(&address);
            None
        }
    }
}

impl Only {
    /// Calls this whenever the app is opened again. Windows sends a message to the window instead.
    pub fn listen(self, _again: impl Fn() + Send + 'static) -> Option<Self> {
        #[cfg(unix)]
        {
            std::thread::spawn(move || {
                for call in self.listener.incoming() {
                    if call.is_ok() {
                        _again();
                    }
                }
            });
            None
        }
        #[cfg(windows)]
        Some(self)
    }
}
