//! Process environment reader for `azul-dll` implementing [`azul_css::env::EnvSource`].
//!
//! Construct [`ProcessEnv::new`] once at startup (e.g., `App::create`) and pass it down to
//! settings `from_lookup` builders. `libs/srcgate/tests/env_gate.rs` enforces that
//! no other file in `azul-dll` calls `std::env::var` or `var_os`.
//!
//! The library that ships answers for the variables in [`dev_switches::OPEN`]. For the other names of ours the answer comes from
//! `AZ_DEV`, in a build for developers: see [`dev_switches`].
//!
//! On Android, [`ProcessEnv::new`] also reads `debug.az.*` system properties once via bionic:
//! - `debug.az.env`: semicolon-separated `KEY=VALUE` pairs (overrides process env).
//! - `debug.az.<name>`: mapped to `AZ_<NAME>` (fallback when process env is unset; empty values ignored).

use std::collections::BTreeMap;

use azul_css::env::EnvSource;

use crate::dev_switches::{self, Build, DevSwitches, Door};

/// Process environment reader (plus Android `debug.az.*` system properties captured at creation).
///
/// Create once via [`ProcessEnv::new`] and pass as `&dyn EnvSource` to `from_lookup` builders.
#[derive(Debug, Clone)]
pub struct ProcessEnv {
    properties: AndroidProperties,
    switches: Switches,
}

/// Where the names come from that [`dev_switches::door`] closes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Switches {
    /// From `AZ_DEV`: an app.
    Dev(DevSwitches),
    /// From the environment, name by name: a program for developers only, [`ProcessEnv::of_a_tool`].
    Tool,
}

impl ProcessEnv {
    /// Creates a process environment reader (reads Android `debug.az.*` properties once on Android).
    #[must_use]
    pub fn new() -> Self {
        Self::with(AndroidProperties::read(), Build::THIS)
    }

    /// The reader of a tool that developers start by hand, such as the lifter of the web build: each of its variables counts, by its
    /// own name. An app uses [`ProcessEnv::new`].
    #[must_use]
    pub fn of_a_tool() -> Self {
        Self { properties: AndroidProperties::read(), switches: Switches::Tool }
    }

    fn with(properties: AndroidProperties, build: Build) -> Self {
        let mut env = Self { properties, switches: Switches::Dev(DevSwitches::default()) };
        env.switches = Switches::Dev(DevSwitches::parse(&env.dev(), build));
        env
    }

    /// Says on stderr which switches in the environment have no effect ([`dev_switches::without_effect`]). Once, at the start of an app.
    pub fn tell_without_effect(&self) {
        for line in dev_switches::without_effect(&self.dev(), |name| self.asked(name).is_some(), Build::THIS) {
            eprintln!("[azul] {line}");
        }
    }

    /// The text of `AZ_DEV`, empty when it is not set. Bytes that are no text become `\u{FFFD}`: such a word is no switch, and the
    /// start of the app names it.
    fn dev(&self) -> String {
        self.asked(dev_switches::DEV).map_or_else(String::new, |text| text.to_string_lossy().into_owned())
    }

    /// The value of `name` in the environment and the properties, whoever may read it.
    fn asked(&self, name: &str) -> Option<std::ffi::OsString> {
        self.properties
            .pair(name)
            .map(std::ffi::OsString::from)
            .or_else(|| std::env::var_os(name))
            .or_else(|| self.properties.named(name).map(std::ffi::OsString::from))
    }
}

impl Default for ProcessEnv {
    fn default() -> Self {
        Self::new()
    }
}

impl EnvSource for ProcessEnv {
    fn var(&self, name: &str) -> Option<String> {
        match (&self.switches, dev_switches::door(name)) {
            (Switches::Dev(switches), Door::Developers) => switches.value(name).map(str::to_owned),
            (Switches::Dev(_), Door::Open) | (Switches::Tool, _) => self
                .properties
                .pair(name)
                .map(str::to_owned)
                .or_else(|| std::env::var(name).ok())
                .or_else(|| self.properties.named(name).map(str::to_owned)),
        }
    }

    fn var_os(&self, name: &str) -> Option<std::ffi::OsString> {
        match (&self.switches, dev_switches::door(name)) {
            (Switches::Dev(switches), Door::Developers) => switches.value(name).map(std::ffi::OsString::from),
            (Switches::Dev(_), Door::Open) | (Switches::Tool, _) => self.asked(name),
        }
    }
}

/// Creates an `AppConfig` for the `azul` crate and C API, initializing `text_antialiasing` from `AZ_TEXT_AA` and `AZ_LCD_*` via [`ProcessEnv::new`], and `system_style.language` from the platform.
///
/// - Unlike `azul_core::resources::AppConfig::create` (which reads no environment variables), reads process environment variables once before `App::create`; caller overrides applied afterward take precedence.
/// - The language is the one the system reports now, so the words an app says in `start()`, before a window exists, are in it. Linux reads `LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG`. Windows and macOS ask the system. iOS reads `NSLocale.preferredLanguages`. Android reads the tag its Java shell put in the environment before the library loaded (`AZ_SYSTEM_LANGUAGE`). `App::create` or the shell discovers the whole style later and replaces it.
#[must_use]
pub fn app_config_create() -> azul_core::resources::AppConfig {
    app_config_with(&ProcessEnv::new())
}

/// The variable the Android Java shell (`AzulActivity.prepareLanguage`) fills with the first language of the phone as a BCP 47 tag (`de-DE`,
/// `zh-Hans-CN`) before `System.loadLibrary`. The app's load-time constructor, which runs `start()`, comes before the first JNI call of the Rust
/// side and before the activity is known to it, so this is the one way the words of a start say the phone's language.
#[cfg(any(target_os = "android", test))]
pub(crate) const SYSTEM_LANGUAGE_VAR: &str = "AZ_SYSTEM_LANGUAGE";

/// The first of `tags` that names a language, resolved against `known`: the languages a phone lists in the person's order (iOS
/// `NSLocale.preferredLanguages`) or the one tag Android reports. A tag that names none (`und`, empty) is passed over.
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub(crate) fn first_language<S: AsRef<str>>(
    tags: &[S],
    known: &[azul_css::system::SystemLanguage],
) -> Option<azul_css::system::SystemLanguage> {
    tags.iter()
        .find_map(|tag| azul_css::system::SystemLanguage::from_platform_tag(tag.as_ref(), known))
}

/// The language the Android Java shell handed over in [`SYSTEM_LANGUAGE_VAR`], or `None` where it handed none (an app with no Java shell, a
/// phone that lists no language): the first window tells it later.
#[cfg(any(target_os = "android", test))]
pub(crate) fn language_from_shell(env: &dyn EnvSource) -> Option<azul_css::system::SystemLanguage> {
    first_language(&[env.var(SYSTEM_LANGUAGE_VAR)?], &[])
}

/// [`app_config_create`] with the environment `env` (a test makes its own).
#[must_use]
pub(crate) fn app_config_with(env: &dyn EnvSource) -> azul_core::resources::AppConfig {
    let mut config = azul_core::resources::AppConfig::create();
    config.text_antialiasing = azul_core::resources::TextAntialiasing::from_lookup(env);
    #[cfg(az_desktop)]
    {
        if let Some(language) = crate::desktop::app::system_language_at_start(env) {
            config.system_style.language = language;
        }
    }
    config
}

/// Parsed Android `debug.az.*` system properties as environment-variable maps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AndroidProperties {
    /// `debug.az.env`: the `KEY=VALUE` pairs. They override the process environment.
    pairs: BTreeMap<String, String>,
    /// `debug.az.<name>` as the variable `AZ_<NAME>`: asked when the environment has no value.
    named: BTreeMap<String, String>,
}

impl AndroidProperties {
    /// Reads `debug.az.*` system properties directly through bionic without spawning `getprop`.
    #[cfg(target_os = "android")]
    #[must_use]
    pub fn read() -> Self {
        let entries = bionic::debug_az_entries();
        Self::from_entries(entries.iter().map(|(name, value)| (name.as_str(), value.as_str())))
    }

    /// No properties: only Android has them.
    #[cfg(not(target_os = "android"))]
    #[must_use]
    pub fn read() -> Self {
        Self::default()
    }

    /// The `debug.az.*` entries of what `getprop` prints, one `[name]: [value]` per line. Every
    /// other line, an entry with an empty value and a name that is only the prefix are skipped.
    #[must_use]
    pub fn from_listing(listing: &str) -> Self {
        Self::from_entries(listing.lines().filter_map(split_property))
    }

    /// Builds [`AndroidProperties`] from `(name, value)` pairs, keeping only non-empty `debug.az.*` entries.
    #[must_use]
    pub fn from_entries<'a>(entries: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut properties = Self::default();
        for (name, value) in entries {
            let Some(suffix) = name.strip_prefix("debug.az.") else {
                continue;
            };
            if value.is_empty() || suffix.is_empty() {
                continue;
            }
            if suffix == "env" {
                properties.pairs = parse_pairs(value);
            } else {
                properties
                    .named
                    .insert(format!("AZ_{}", suffix.to_ascii_uppercase()), value.to_owned());
            }
        }
        properties
    }

    /// The value `debug.az.env` gives `name`, which outranks the environment.
    fn pair(&self, name: &str) -> Option<&str> {
        self.pairs.get(name).map(String::as_str)
    }

    /// The value of the property `debug.az.<name>` for the variable `name`, which the environment
    /// outranks.
    fn named(&self, name: &str) -> Option<&str> {
        self.named.get(name).map(String::as_str)
    }
}

/// `[debug.az.e2e]: [/data/local/tmp/x.json]` as the name and the value.
fn split_property(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim().strip_prefix('[')?;
    let (name, value) = rest.split_once("]: [")?;
    Some((name, value.strip_suffix(']')?))
}

/// `KEY=VALUE;KEY=VALUE`: a pair with no `=` or an empty key is skipped, not turned into a
/// nonsense variable; blanks around either side are dropped.
fn parse_pairs(raw: &str) -> BTreeMap<String, String> {
    raw.split(';')
        .filter_map(|pair| pair.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .filter(|(key, _)| !key.is_empty())
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

/// Reads Android system properties via bionic (`<sys/system_properties.h>`) using
/// `__system_property_foreach` and `__system_property_read` (buffers: `PROP_NAME_MAX` = 32,
/// `PROP_VALUE_MAX` = 92).
#[cfg(target_os = "android")]
mod bionic {
    use core::ffi::{c_char, c_int, c_void, CStr};

    /// `struct prop_info`: opaque, only ever passed back to bionic.
    #[repr(C)]
    pub struct PropInfo {
        _opaque: [u8; 0],
    }

    const PROP_NAME_MAX: usize = 32;
    const PROP_VALUE_MAX: usize = 92;
    /// The prefix of the properties the engine reads.
    const PREFIX: &str = "debug.az.";

    extern "C" {
        fn __system_property_foreach(
            callback: unsafe extern "C" fn(*const PropInfo, *mut c_void),
            cookie: *mut c_void,
        ) -> c_int;
        fn __system_property_read(
            info: *const PropInfo,
            name: *mut c_char,
            value: *mut c_char,
        ) -> c_int;
    }

    /// Called by bionic once per property: keeps the `debug.az.*` ones.
    unsafe extern "C" fn collect(info: *const PropInfo, cookie: *mut c_void) {
        let mut name = [0 as c_char; PROP_NAME_MAX];
        let mut value = [0 as c_char; PROP_VALUE_MAX];
        // SAFETY: `info` comes from bionic, the buffers have the sizes it documents.
        let length = unsafe { __system_property_read(info, name.as_mut_ptr(), value.as_mut_ptr()) };
        if length < 0 {
            return;
        }
        // SAFETY: bionic NUL-terminates both buffers.
        let (name, value) = unsafe {
            (
                CStr::from_ptr(name.as_ptr()).to_string_lossy().into_owned(),
                CStr::from_ptr(value.as_ptr()).to_string_lossy().into_owned(),
            )
        };
        if name.starts_with(PREFIX) {
            // SAFETY: `cookie` is the `&mut Vec` of `debug_az_entries`, alive for the whole walk.
            let entries = unsafe { &mut *cookie.cast::<Vec<(String, String)>>() };
            entries.push((name, value));
        }
    }

    /// The `debug.az.*` properties as `(name, value)`; empty when the walk fails.
    pub fn debug_az_entries() -> Vec<(String, String)> {
        let mut entries: Vec<(String, String)> = Vec::new();
        // SAFETY: the callback only reads what bionic hands it and pushes into `entries`, which
        // outlives the call.
        unsafe {
            __system_property_foreach(collect, core::ptr::addr_of_mut!(entries).cast::<c_void>());
        }
        entries
    }
}

#[cfg(test)]
#[path = "env_test.rs"]
mod tests;
