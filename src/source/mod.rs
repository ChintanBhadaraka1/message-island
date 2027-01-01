//! Where messages come from. Each system has its own file, which follows the notifications and hands over those from
//! Teams. Nothing here knows about the interface, and nothing here writes texts to the disk or to a log.

#[cfg(any(test, target_os = "macos"))]
mod banners;
#[cfg(any(test, windows))]
mod popup;
pub mod teams;
#[cfg(windows)]
mod teams_window;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;

pub use system::Source;
#[cfg(target_os = "macos")]
pub use system::ask;
use teams::Message;

/// A notification as the system gives it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Raw {
    /// Stays the same as long as the system keeps the notification.
    pub id: String,
    /// The app's id in the system
    pub app: String,
    pub name: String,
    /// The website, if the system says so apart from the text
    pub origin: String,
    pub title: String,
    pub lines: Vec<String>,
    /// Milliseconds since 1970
    pub time: i64,
}

/// What a source tells, from its own thread.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// Messages from before the start. Linux keeps no list that could be read.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Found(Vec<Message>),
    /// New ones, oldest first
    Arrived(Vec<Message>),
    /// Ids of notifications that the system no longer has
    #[cfg_attr(not(windows), allow(dead_code))]
    Gone(Vec<String>),
    Access(Access),
}

/// Whether the system lets us read notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Allowed,
    /// The person has to allow it in the system's settings.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Denied,
    /// It can't work right now. The source keeps trying.
    Broken,
}

/// Stands for a text that must be known again, without keeping the text itself.
#[cfg(any(test, not(windows)))]
fn fingerprint(parts: &[&str]) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    parts.hash(&mut h);
    h.finish()
}

/// Milliseconds since 1970
pub fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |d| d.as_millis() as i64)
}
