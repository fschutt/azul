//! What the environment asks of a program that packs itself ([`crate::web_package`]), read once at the start of the app with everything else
//! (`AppSettings::from_lookup`).

use std::{ffi::OsString, path::PathBuf};

use azul_css::env::{EnvSource, NoEnv};

/// The library with the lifter, or the folder it is in, when it is not beside the program.
pub static LIFTER: &str = "AZ_LIFTER";
/// Set for the second start, the one with the lifter.
pub static RESTARTED: &str = "AZ_LIFTER_STARTED";
/// The libraries that Linux loads before all others.
pub static PRELOAD: &str = "LD_PRELOAD";
/// The folders in which macOS looks for a library first.
pub static LIBRARIES: &str = "DYLD_LIBRARY_PATH";

/// The environment of a program that packs itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSettings {
    /// `AZ_LIFTER`
    pub lifter: Option<PathBuf>,
    /// `AZ_LIFTER_STARTED`: this is the second start.
    pub restarted: bool,
    /// The folder for parts of Azul that were downloaded: `$XDG_CACHE_HOME`, `~/.cache`, `~/Library/Caches` or `%LOCALAPPDATA%`.
    pub cache: Option<PathBuf>,
    /// The search path, for `azproxy`.
    pub path: OsString,
    /// What `LD_PRELOAD` holds already.
    pub preload: Option<OsString>,
    /// What `DYLD_LIBRARY_PATH` holds already.
    pub libraries: Option<OsString>,
}

impl PackageSettings {
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        let set = |name: &str| env.var_os(name).filter(|value| !value.is_empty());
        let home = set("HOME").map(PathBuf::from);
        let cache = if cfg!(target_os = "windows") {
            set("LOCALAPPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            home.map(|home| home.join("Library/Caches"))
        } else {
            set("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| home.map(|home| home.join(".cache")))
        };
        Self {
            lifter: set(LIFTER).map(PathBuf::from),
            restarted: set(RESTARTED).is_some(),
            cache: cache.map(|cache| cache.join("azul").join("lifter").join(env!("CARGO_PKG_VERSION"))),
            path: set("PATH").unwrap_or_default(),
            preload: set(PRELOAD),
            libraries: set(LIBRARIES),
        }
    }
}

impl Default for PackageSettings {
    fn default() -> Self {
        Self::from_lookup(&NoEnv)
    }
}
