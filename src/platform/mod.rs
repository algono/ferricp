#[cfg(not(windows))]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(not(windows))]
pub use linux::*;
#[cfg(windows)]
pub use windows::*;
