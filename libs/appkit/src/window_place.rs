//! Where an app's main window opens: on the first start at the app's own size in the middle of the
//! screen, then where and as big as the user left it, also maximized if they left it so.
//!
//! The place is kept per computer, in the data root's own bookkeeping folder
//! (`<data root>/.azlin/windows/<app folder>.json`): the data root's files travel to the
//! user's S3 bucket and to computers with other screens, its `.azlin` folder does not (a drive
//! never lists it). A scripted run (`--size`, `--shot`) opens at its size and leaves the file
//! alone.
//!
//! [`startup`] decides the first frame - the engine puts it on a screen that is there and makes it
//! no larger than its usable part - and [`observe`] says what the window's state means for the file
//! while the app runs (a maximized or minimized window keeps the size un-maximizing returns to).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The version of the file. A file without one is of the time when every app opened maximized by
/// itself: it does not say what the user wanted, and is not read ([`WindowPlace::parse`]).
const VERSION: u32 = 1;

/// The window's place as the file keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    /// See [`VERSION`].
    #[serde(default)]
    pub version: u32,
    /// The window's width when it is not maximized (logical px): what un-maximizing returns to.
    pub width: f32,
    /// The window's height when it is not maximized (logical px).
    pub height: f32,
    /// The window's top-left on the screen (physical px); `None`: where the OS puts it.
    #[serde(default)]
    pub x: Option<i32>,
    /// See [`WindowPlace::x`].
    #[serde(default)]
    pub y: Option<i32>,
    /// The window was maximized.
    #[serde(default)]
    pub maximized: bool,
}

/// How the main window opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Startup {
    /// Its size (logical px), the restored size of a maximized window.
    pub size: (f32, f32),
    /// Its top-left on the screen (physical px); `None`: where the OS puts it.
    pub position: Option<(i32, i32)>,
    /// It opens maximized.
    pub maximized: bool,
}

/// What the window looked like when the app last asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seen {
    /// Neither maximized nor minimized: its size (logical px) and, where the OS tells it, its
    /// top-left (physical px).
    Normal {
        size: (f32, f32),
        position: Option<(i32, i32)>,
    },
    /// Maximized: its size is the screen's, not the user's.
    Maximized,
    /// Minimized or full screen: nothing to keep.
    Other,
}

/// The file of `app_folder`'s window place under `data_root`.
#[must_use]
pub fn place_path(data_root: &Path, app_folder: &str) -> PathBuf {
    data_root
        .join(azul_storage::names::BOOKKEEPING)
        .join("windows")
        .join(format!("{app_folder}.json"))
}

impl WindowPlace {
    /// Reads a place; `None` for a file that is not one, is of an earlier version or holds no
    /// usable size.
    #[must_use]
    pub fn parse(json: &str) -> Option<WindowPlace> {
        let place: WindowPlace = serde_json::from_str(json).ok()?;
        let usable = |v: f32| v.is_finite() && v >= 1.0;
        (place.version >= VERSION && usable(place.width) && usable(place.height)).then_some(place)
    }

    /// The file's text.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

/// How the main window opens: `scripted` (`--size`, `--shot`) at `size` (`--size`, else the
/// app's default); else where the user left it (`saved`); else, on the first start, at `size`.
#[must_use]
pub fn startup(saved: Option<WindowPlace>, scripted: bool, size: (f32, f32)) -> Startup {
    match saved {
        _ if scripted => Startup {
            size,
            position: None,
            maximized: false,
        },
        Some(place) => Startup {
            size: (place.width, place.height),
            position: place.x.zip(place.y),
            maximized: place.maximized,
        },
        None => Startup {
            size,
            position: None,
            maximized: false,
        },
    }
}

/// The place to keep after the window was `seen`, from the one kept before (`previous`);
/// `fallback` is the size un-maximizing returns to when no normal size was ever seen.
#[must_use]
pub fn observe(previous: Option<WindowPlace>, seen: Seen, fallback: (f32, f32)) -> Option<WindowPlace> {
    match seen {
        Seen::Normal { size, position } => {
            let usable = |v: f32| v.is_finite() && v >= 1.0;
            if !(usable(size.0) && usable(size.1)) {
                return previous;
            }
            Some(WindowPlace {
                version: VERSION,
                width: size.0,
                height: size.1,
                x: position.map(|p| p.0),
                y: position.map(|p| p.1),
                maximized: false,
            })
        }
        Seen::Maximized => Some(WindowPlace {
            maximized: true,
            ..previous.unwrap_or(WindowPlace {
                version: VERSION,
                width: fallback.0,
                height: fallback.1,
                x: None,
                y: None,
                maximized: true,
            })
        }),
        Seen::Other => previous,
    }
}

/// Reads the place kept at `path`, if any.
#[must_use]
pub fn load(path: &Path) -> Option<WindowPlace> {
    WindowPlace::parse(&std::fs::read_to_string(path).ok()?)
}

/// Keeps `place` at `path`: written beside it, then moved over it ([`azul_storage::durable::
/// replace_cache_private`]), so a crash never leaves half a file. A place is read back with a check
/// ([`WindowPlace::parse`]: a file that is no place is none), so it takes the rename only, not a
/// sync of the disk on every move of the window. The file is `rw-------` and the folders made on
/// the way are `rwx------`.
pub fn save(path: &Path, place: &WindowPlace) -> std::io::Result<()> {
    azul_storage::durable::replace_cache_private(path, place.to_json().as_bytes())
}

#[cfg(test)]
#[path = "window_place_test.rs"]
mod window_place_test;
