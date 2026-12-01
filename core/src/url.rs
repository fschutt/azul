//! URL types for the C API.
//!
//! Provides a C-compatible, parsed-URL type. Key types: [`Url`],
//! [`UrlParseError`], [`ResultUrlUrlParseError`].
//!
//! The POD type and the cheap accessors live here in `azul-core` (so consumers
//! like `crate::video::VideoSource` can hold a typed `Url` without an
//! `azul-layout` dependency). `Url::parse` / `Url::join`, which rely on the
//! `url` crate, are gated behind the `url` feature; `azul_layout`'s `http`
//! feature enables it. Re-exported as `azul_layout::url`.

use alloc::string::String;
#[cfg(not(feature = "std"))]
use alloc::string::ToString;
use core::fmt;

use azul_css::{impl_result, AzString};

/// A parsed URL
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[repr(C)]
pub struct Url {
    /// The full URL string
    pub href: AzString,
    /// The scheme (e.g., "https")
    pub scheme: AzString,
    /// The host (e.g., "example.com")
    pub host: AzString,
    /// The port number, or 0 if not specified (sentinel value; see `effective_port()`)
    pub port: u16,
    /// The path (e.g., "/path/to/resource")
    pub path: AzString,
    /// The query string without '?' (e.g., "key=value")
    pub query: AzString,
    /// The fragment without '#' (e.g., "section")
    pub fragment: AzString,
}

/// Error when parsing a URL
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct UrlParseError {
    /// Error message
    pub message: AzString,
}

impl fmt::Display for UrlParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message.as_str())
    }
}

#[cfg(feature = "std")]
impl std::error::Error for UrlParseError {}

// FFI-safe Result type for URL parsing
impl_result!(
    Url,
    UrlParseError,
    ResultUrlUrlParseError,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

impl Url {
    /// Parses a URL string, returning `Url` or a `UrlParseError`.
    ///
    /// # Arguments
    ///
    /// * `s` - S string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// `ResultUrlUrlParseError::Ok(...)` on success, or `Err(...)` describing what failed.
    #[cfg(feature = "url")]
    pub fn parse(s: &str) -> Result<Self, UrlParseError> {
        use ::url::Url as UrlParser;

        let parsed = UrlParser::parse(s).map_err(|e| UrlParseError {
            message: AzString::from(e.to_string()),
        })?;

        Ok(Self {
            href: AzString::from(parsed.as_str().to_string()),
            scheme: AzString::from(parsed.scheme().to_string()),
            host: AzString::from(parsed.host_str().unwrap_or("").to_string()),
            port: parsed.port().unwrap_or(0),
            path: AzString::from(parsed.path().to_string()),
            query: AzString::from(parsed.query().unwrap_or("").to_string()),
            fragment: AzString::from(parsed.fragment().unwrap_or("").to_string()),
        })
    }

    /// Create a URL from components
    ///
    /// # Arguments
    ///
    /// * `scheme` - Scheme string (for example `"Hello"`).
    /// * `host` - Hostname or domain string without scheme (for example `"api.example.com"`).
    /// * `port` - TCP or UDP port number (for example `8080`).
    /// * `path` - Filesystem or resource path string (for example `"./output/report.pdf"`).
    ///
    /// # Returns
    ///
    /// A new `Url` instance initialized via `from_parts` (for example `Url::from_parts(...)`).
    #[must_use]
    pub fn from_parts(scheme: &str, host: &str, port: u16, path: &str) -> Self {
        let port_str = if port == 0
            || (scheme == "http" && port == 80)
            || (scheme == "https" && port == 443)
        {
            String::new()
        } else {
            alloc::format!(":{port}")
        };

        let href = alloc::format!("{scheme}://{host}{port_str}{path}");

        Self {
            href: AzString::from(href),
            scheme: AzString::from(scheme.to_string()),
            host: AzString::from(host.to_string()),
            port,
            path: AzString::from(path.to_string()),
            query: AzString::from(String::new()),
            fragment: AzString::from(String::new()),
        }
    }

    /// Get the full URL as a string slice
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.href.as_str()
    }

    /// Check if this is an HTTPS URL
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_https(&self) -> bool {
        self.scheme.as_str() == "https"
    }

    /// Check if this is an HTTP URL
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_http(&self) -> bool {
        self.scheme.as_str() == "http"
    }

    /// Opens this URL in the system's default browser. `true` once the
    /// opener started (`false` where the platform has none). In a TEST build
    /// (the cargo feature `test-hooks`) a headless or scripted run
    /// (`AZ_BACKEND=headless`, `AZ_E2E_TEST`) starts nothing and answers
    /// `true`; a shipped build always starts the opener, whatever its
    /// environment says (`run_mode`).
    ///
    /// # Returns
    ///
    /// `true` if `open` succeeded or matched, or `false` otherwise.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn open(&self) -> bool {
        spawn_opener(self.href.as_str(), false)
    }

    /// Opens a file in its default application or reveals a folder in the system file manager, returning `true` if launched.
    ///
    /// # Arguments
    ///
    /// * `path` - Filesystem or resource path string (for example `"./output/report.pdf"`).
    ///
    /// # Returns
    ///
    /// `true` if `open_path` succeeded or matched, or `false` otherwise.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn open_path(path: &str) -> bool {
        spawn_opener(path, true)
    }

    /// Get the effective port (using default ports for http/https)
    ///
    /// # Returns
    ///
    /// Resulting `u16` value from `Url::effective_port`.
    #[must_use]
    pub fn effective_port(&self) -> u16 {
        if self.port != 0 {
            self.port
        } else if self.is_https() {
            443
        } else if self.is_http() {
            80
        } else {
            0
        }
    }

    /// Join a relative path to this URL
    ///
    /// # Errors
    ///
    /// Returns a `UrlParseError` if this URL's `href` is not parseable as a
    /// base, or if `path` cannot be resolved against it.
    ///
    /// # Arguments
    ///
    /// * `path` - Filesystem or resource path string (for example `"./output/report.pdf"`).
    ///
    /// # Returns
    ///
    /// `ResultUrlUrlParseError::Ok(...)` on success; see `# Errors` above for failure cases.
    #[cfg(feature = "url")]
    pub fn join(&self, path: &str) -> Result<Self, UrlParseError> {
        use ::url::Url as UrlParser;

        let base = UrlParser::parse(self.href.as_str()).map_err(|e| UrlParseError {
            message: AzString::from(e.to_string()),
        })?;

        let joined = base.join(path).map_err(|e| UrlParseError {
            message: AzString::from(e.to_string()),
        })?;

        Self::parse(joined.as_str())
    }

    /// Stub: `url` feature disabled (the `url` crate is gated behind it).
    #[cfg(not(feature = "url"))]
    /// # Errors
    ///
    /// Returns an error: the `url` feature is disabled, so URL parsing is unsupported.
    pub const fn parse(_s: &str) -> Result<Self, UrlParseError> {
        Err(UrlParseError {
            message: AzString::from_const_str("url feature not enabled"),
        })
    }

    /// Stub: `url` feature disabled (the `url` crate is gated behind it).
    #[cfg(not(feature = "url"))]
    /// # Errors
    ///
    /// Returns an error: the `url` feature is disabled, so URL joining is unsupported.
    pub const fn join(&self, _path: &str) -> Result<Self, UrlParseError> {
        Err(UrlParseError {
            message: AzString::from_const_str("url feature not enabled"),
        })
    }
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.href.as_str())
    }
}

/// The program and arguments that hand `target` - a URL, or a file / folder
/// path when `is_path` - to its default handler on `os`
/// (`std::env::consts::OS`), or `None` where there is no opener.
///
/// The target is always ONE argument and no shell runs in between. Windows
/// used `cmd /C start <url>`: cmd re-parses the line, so an `&` (every URL
/// with two query parameters) ended the command, and a quoted first argument
/// became the window title. A URL goes to `rundll32 url.dll,FileProtocolHandler`
/// (the shell's URL handler, no command-line parsing of the URL); a path goes
/// to `explorer`, which opens a file in its default app and a folder in a
/// window. Elsewhere `open` (macOS) and `xdg-open` (Linux and the BSDs) take
/// both.
#[cfg(feature = "std")]
fn opener_command<'a>(
    target: &'a str,
    is_path: bool,
    os: &str,
) -> Option<(&'static str, Vec<&'a str>)> {
    match os {
        "windows" if is_path => Some(("explorer", alloc::vec![target])),
        "windows" => Some((
            "rundll32",
            alloc::vec!["url.dll,FileProtocolHandler", target],
        )),
        "macos" => Some(("open", alloc::vec![target])),
        // iOS starts no process: the platform opens a URL (`UIApplication`), through the hook the shell provides. A
        // path has no file manager to be shown in.
        "ios" if !is_path => Some((IOS_OPEN_PROGRAM, alloc::vec![target])),
        // Android starts no process either: the platform opens a link by starting an ACTIVITY, through the hook the shell provides.
        // A path has no file manager to be shown in.
        "android" if !is_path => Some((ANDROID_OPEN_PROGRAM, alloc::vec![target])),
        "linux" | "freebsd" | "openbsd" | "netbsd" | "dragonfly" => {
            Some(("xdg-open", alloc::vec![target]))
        }
        _ => None,
    }
}

/// Starts [`opener_command`] for `os` through `spawn` (program, arguments; `true` once it
/// started), unless `hooks` say this run opens nothing; `true` once it started.
///
/// A headless or scripted TEST run (`hooks.open_nothing`, [`crate::run_mode`]) starts nothing
/// and answers `true`: there is no desktop to show a page or a file on, a test must never pop up
/// the browser of the machine it runs on, and the test plays the browser while the app goes on as
/// it would for its user. The keyring and the biometric prompt have stand-ins for the same
/// reason. A shipped build has no such hook, so `spawn` is asked whatever its environment holds.
#[cfg(feature = "std")]
fn open_with(
    hooks: &crate::run_mode::TestHooks,
    target: &str,
    is_path: bool,
    os: &str,
    spawn: &mut dyn FnMut(&str, &[&str]) -> bool,
) -> bool {
    if hooks.open_nothing {
        return true;
    }
    opener_command(target, is_path, os).is_some_and(|(program, args)| spawn(program, &args))
}

/// The "program" [`opener_command`] names for iOS: not a process but the platform's own opener.
#[cfg(feature = "std")]
const IOS_OPEN_PROGRAM: &str = "ios:open-url";

/// The iOS shell's opener (`UIApplication openURL:options:completionHandler:` on the main thread, which the shell
/// provides: `dll/src/desktop/shell2/ios/open_url.rs`). `true` once the system was asked. The settings page of the app
/// is the URL `app-settings:` (`UIApplicationOpenSettingsURLString`): what an app opens after the user refused a
/// permission.
#[cfg(all(feature = "std", target_os = "ios"))]
extern "Rust" {
    fn azul_ios_open_url(url: &str) -> bool;
}

/// The "program" [`opener_command`] names for Android: not a process but the activity the platform starts for a link.
#[cfg(feature = "std")]
const ANDROID_OPEN_PROGRAM: &str = "android:open-url";

/// The Android shell's opener (`AzulUrl.open`: an `ACTION_VIEW` intent in a new task; `azul-settings:app` and
/// `android-settings:app-details` are the app's own page in the system settings), which the shell provides:
/// `dll/src/desktop/extra/url_opener.rs`. `true` once an activity was started. The settings page is where an app sends a
/// person who refused a permission for good, since Android shows no dialog for it any more.
#[cfg(all(feature = "std", target_os = "android"))]
extern "Rust" {
    fn azul_android_open_url(url: &str) -> bool;
}

/// Spawns [`opener_command`] for this platform; `true` once it started ([`open_with`] of this
/// process's hooks).
#[cfg(feature = "std")]
fn spawn_opener(target: &str, is_path: bool) -> bool {
    open_with(
        crate::run_mode::test_hooks(),
        target,
        is_path,
        std::env::consts::OS,
        &mut |program, args| {
            #[cfg(target_os = "ios")]
            if program == IOS_OPEN_PROGRAM {
                // SAFETY: the shell defines the symbol (a safe `fn(&str) -> bool` of the same build).
                return args.first().is_some_and(|url| unsafe { azul_ios_open_url(url) });
            }
            #[cfg(target_os = "android")]
            if program == ANDROID_OPEN_PROGRAM {
                // SAFETY: the shell defines the symbol (a safe `fn(&str) -> bool` of the same build).
                return args.first().is_some_and(|url| unsafe { azul_android_open_url(url) });
            }
            std::process::Command::new(program)
                .args(args)
                .spawn()
                .is_ok()
        },
    )
}

#[cfg(test)]
#[path = "url_test.rs"]
mod url_test;

#[cfg(all(test, feature = "std"))]
mod opener_tests {
    use std::ffi::OsString;

    use super::{open_with, opener_command};
    use crate::run_mode::TestHooks;

    /// The hooks of a run whose environment is `pairs`.
    fn hooks(pairs: &'static [(&'static str, &'static str)]) -> TestHooks {
        TestHooks::from_env(&|name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(*value))
        })
    }

    /// What `open_with` asked its spawner for, and what it answered.
    fn opened(
        hooks: &TestHooks,
        target: &str,
        is_path: bool,
        os: &str,
        spawn_answers: bool,
    ) -> (bool, Vec<(String, Vec<String>)>) {
        let mut asked = Vec::new();
        let answer = open_with(hooks, target, is_path, os, &mut |program, args| {
            asked.push((
                program.to_string(),
                args.iter().map(ToString::to_string).collect(),
            ));
            spawn_answers
        });
        (answer, asked)
    }

    /// A headless or scripted run (an E2E test) starts no browser and no app: an app that
    /// opens a payment page there must not pop it up on the machine running the test.
    #[test]
    fn a_headless_or_scripted_run_starts_no_opener() {
        for pairs in [
            &[("AZ_BACKEND", "headless")][..],
            &[("AZ_E2E_TEST", "/tmp/scenario.json")][..],
        ] {
            let run = hooks(pairs);
            let (answer, asked) =
                opened(&run, "https://pay.example/checkout", false, "macos", false);
            assert!(answer, "the test plays the browser: opened");
            assert!(asked.is_empty(), "an opener was started: {asked:?}");
            let (answer, asked) = opened(&run, "/tmp/report.pdf", true, "linux", false);
            assert!(
                answer && asked.is_empty(),
                "a file opens nothing either: {asked:?}"
            );
        }
    }

    /// A run that is no test run opens for real, whatever its environment holds: `AZ_BACKEND`
    /// is a windowing choice, and a shipped build has no hook (`test_hooks()` is none there,
    /// whatever the variables say - `tests/run_mode_release.rs`). The opener is asked once, with
    /// the URL as one argument, and its answer is the answer.
    #[test]
    fn a_run_without_the_hooks_starts_the_opener_and_reports_what_it_did() {
        for run in [
            TestHooks::NONE,
            hooks(&[("AZ_BACKEND", "metal")]),
            hooks(&[]),
        ] {
            let url = "https://pay.example/checkout?a=1&b=2";
            let (answer, asked) = opened(&run, url, false, "macos", true);
            assert!(answer);
            assert_eq!(asked, vec![("open".to_string(), vec![url.to_string()])]);

            let (answer, asked) = opened(&run, url, false, "linux", false);
            assert!(!answer, "an opener that failed to start is no success");
            assert_eq!(asked.len(), 1);

            let (answer, asked) = opened(&run, "/tmp/report.pdf", true, "windows", true);
            assert!(answer);
            assert_eq!(asked[0].0, "explorer");
        }
    }

    /// A platform with no opener answers `false` without asking anyone, hooks or not.
    #[test]
    fn a_platform_without_an_opener_answers_false_unless_the_run_is_a_test_run() {
        let (answer, asked) = opened(
            &TestHooks::NONE,
            "https://example.com",
            false,
            "plan9",
            true,
        );
        assert!(!answer && asked.is_empty());
        let (answer, asked) = opened(
            &TestHooks::HEADLESS,
            "https://example.com",
            false,
            "plan9",
            true,
        );
        assert!(answer && asked.is_empty());
    }

    /// `cmd /C start <url>` re-parsed the line: an `&` (every URL with two
    /// query parameters) ended the command there, and a quoted first
    /// argument became the window title. The URL must reach the opener as
    /// ONE argument that no shell parses again.
    #[test]
    fn the_windows_open_command_keeps_an_ampersand_url_whole() {
        let url = "https://example.com/search?q=a&lang=en";
        let (program, args) = opener_command(url, false, "windows").expect("an opener");
        assert_ne!(program, "cmd", "cmd splits the URL at its `&`: {args:?}");
        assert_eq!(args.last(), Some(&url));
        assert_eq!(args.iter().filter(|a| a.contains("example.com")).count(), 1);
    }

    /// A file or folder opens in its default app on every desktop, the path
    /// whole as one argument (a space in it included).
    #[test]
    fn a_file_path_opens_in_its_default_app_on_every_desktop() {
        let path = r"C:\Users\me\My Documents\report & summary.pdf";
        assert_eq!(
            opener_command(path, true, "windows"),
            Some(("explorer", alloc::vec![path]))
        );
        let path = "/home/me/My Documents/report.pdf";
        assert_eq!(
            opener_command(path, true, "linux"),
            Some(("xdg-open", alloc::vec![path]))
        );
        assert_eq!(
            opener_command(path, true, "freebsd"),
            Some(("xdg-open", alloc::vec![path]))
        );
        assert_eq!(
            opener_command(path, true, "macos"),
            Some(("open", alloc::vec![path]))
        );
        assert_eq!(opener_command(path, true, "android"), None);
    }
}
