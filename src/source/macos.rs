//! macOS: written in item 2.3 of PLAN.md.

use super::{Access, News};

pub struct Source;

impl Source {
    pub fn start(tell: impl Fn(News) + Send + 'static) -> Self {
        tell(News::Access(Access::Broken));
        Self
    }
    pub fn none() -> Self {
        Self
    }
    pub fn check(&self) {}
    pub fn remove(&self, _: Vec<String>) {}
}
