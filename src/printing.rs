//! Printing through the computer's own print system.
#[cfg(not(windows))]
mod cups;
#[cfg(not(windows))]
pub use cups::{print, printers};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{print, printers};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Printers { pub names: Vec<String>, pub default: Option<String> }
