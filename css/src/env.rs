//! Boundary between process environment variables and engine settings.
//!
//! Library crates (`azul-css`, `azul-core`, `azul-layout`, `webrender`) avoid `std::env`
//! and accept `&dyn EnvSource`; only `azul_dll::env::ProcessEnv` and tool mains read the OS env.
//! Settings that only developers need carry a name like `AZ_SCROLL_DEBUG`, but no variable of that
//! name counts: `ProcessEnv` answers for it from `AZ_DEV="scroll-debug"`, in a build for developers
//! (`dll/src/dev_switches.rs`).
//! `Default` matches [`NoEnv`], [`EnvSource::var_os`] preserves non-UTF-8 paths (unavailable on
//! `no_std`), and web/wasm builds use [`NoEnv`].

use alloc::{collections::BTreeMap, string::String};

/// Environment variable source: process env (in `azul_dll`), [`MapEnv`] (in tests), [`NoEnv`],
/// or a `Fn(&str) -> Option<String>` closure.
///
/// `var` returns `None` when unset or non-UTF-8; [`EnvSource::var_os`] preserves non-UTF-8 paths.
pub trait EnvSource {
    /// The value of `name` as text, `None` when it is unset or not UTF-8.
    fn var(&self, name: &str) -> Option<String>;

    /// The value of `name` as an OS string (a path keeps its bytes), `None` when it is unset.
    ///
    /// The default answers what [`EnvSource::var`] answers.
    #[cfg(feature = "std")]
    fn var_os(&self, name: &str) -> Option<std::ffi::OsString> {
        self.var(name).map(std::ffi::OsString::from)
    }

    /// Whether `name` is set at all (also to an empty or a non-UTF-8 value), as
    /// `std::env::var_os(name).is_some()`.
    fn is_set(&self, name: &str) -> bool {
        #[cfg(feature = "std")]
        {
            self.var_os(name).is_some()
        }
        #[cfg(not(feature = "std"))]
        {
            self.var(name).is_some()
        }
    }
}

/// A closure is a source: `from_lookup(&|name: &str| ..)`.
impl<F: Fn(&str) -> Option<String>> EnvSource for F {
    fn var(&self, name: &str) -> Option<String> {
        self(name)
    }
}

/// Empty environment where every variable is unset (the `Default` baseline and web/wasm source).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoEnv;

impl EnvSource for NoEnv {
    fn var(&self, _name: &str) -> Option<String> {
        None
    }

    #[cfg(feature = "std")]
    fn var_os(&self, _name: &str) -> Option<std::ffi::OsString> {
        None
    }

    fn is_set(&self, _name: &str) -> bool {
        false
    }
}

/// A source backed by a map, for tests and for hosts that assemble their own configuration.
///
/// Values given with [`MapEnv::with`] answer both `var` and `var_os`; one given with
/// `MapEnv::with_os` (cargo feature `std`) answers `var_os` only, like a non-UTF-8 value of the
/// process.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MapEnv {
    text: BTreeMap<String, String>,
    #[cfg(feature = "std")]
    os_only: BTreeMap<String, std::ffi::OsString>,
}

impl MapEnv {
    /// An empty map (the same as [`NoEnv`] until a value is added).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            text: BTreeMap::new(),
            #[cfg(feature = "std")]
            os_only: BTreeMap::new(),
        }
    }

    /// The map with `name` set to `value` (text, answered by `var` and `var_os`).
    #[must_use]
    pub fn with(mut self, name: &str, value: &str) -> Self {
        self.set(name, value);
        self
    }

    /// Sets `name` to `value` (text, answered by `var` and `var_os`).
    pub fn set(&mut self, name: &str, value: &str) {
        #[cfg(feature = "std")]
        self.os_only.remove(name);
        self.text.insert(String::from(name), String::from(value));
    }

    /// The map with `name` set to an OS string that `var` does not see (a non-UTF-8 path).
    #[cfg(feature = "std")]
    #[must_use]
    pub fn with_os(mut self, name: &str, value: impl Into<std::ffi::OsString>) -> Self {
        self.text.remove(name);
        self.os_only.insert(String::from(name), value.into());
        self
    }

    /// Unsets `name`.
    pub fn remove(&mut self, name: &str) {
        self.text.remove(name);
        #[cfg(feature = "std")]
        self.os_only.remove(name);
    }
}

impl EnvSource for MapEnv {
    fn var(&self, name: &str) -> Option<String> {
        self.text.get(name).cloned()
    }

    #[cfg(feature = "std")]
    fn var_os(&self, name: &str) -> Option<std::ffi::OsString> {
        self.os_only
            .get(name)
            .cloned()
            .or_else(|| self.text.get(name).map(std::ffi::OsString::from))
    }
}

#[cfg(test)]
#[path = "env_test.rs"]
mod tests;
