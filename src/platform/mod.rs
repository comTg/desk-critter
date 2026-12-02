mod actor;
mod common;
mod tray;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod update;

pub use common::AppResult;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::run;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::run;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn run() -> AppResult<()> {
    Err("the desktop overlay requires macOS or Windows".into())
}
