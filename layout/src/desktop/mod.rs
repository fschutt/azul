//! Desktop-specific APIs (native dialogs). File operations live in
//! `crate::file` (`FilePath`), which is the one file API on every target.

pub mod dialogs;
/// The file picker a `FileDialog` request prefers (a registered provider,
/// AzDrive's, else the system's dialog).
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod file_picker;
/// Asks the registered picker or the system for a file.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod ask;
/// Message boxes.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod message_box;
/// The system's dialogs for files and colours, which the dll installs.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod native_dialog;
