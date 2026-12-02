//! C-compatible parsed URL types ([`Url`], [`UrlParseError`], [`ResultUrlUrlParseError`]).
//!
//! Core types live in `azul-core` without depending on `azul-layout`; `Url::parse` and
//! `Url::join` require the `url` feature (enabled by `azul_layout`'s `http` feature).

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
    /// # Errors
    ///
    /// Returns a `UrlParseError` carrying the parser's message if `s` is not a valid absolute URL.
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

    /// Opens this URL in the system's default browser, returning `true` if the opener launched (`false` when unavailable).
    ///
    /// - In `test-hooks` builds running headless or scripted (`AZ_BACKEND=headless`, `AZ_E2E_TEST`), skips launching a browser and returns `true`; release builds always invoke the system opener regardless of environment.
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

/// Return the platform program and arguments to open `target` (`is_path` selects file/folder opener).
///
/// Passes `target` as a single direct argument without shell interpolation: `rundll32` for URLs
/// and `explorer` for paths on Windows, `open` on macOS, and `xdg-open` on Linux/BSD.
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
        // Android starts no process either: the platform opens a link by starting an activity through the shell hook.
        // A path has no file manager to be shown in.
        "android" if !is_path => Some((ANDROID_OPEN_PROGRAM, alloc::vec![target])),
        "linux" | "freebsd" | "openbsd" | "netbsd" | "dragonfly" => {
            Some(("xdg-open", alloc::vec![target]))
        }
        _ => None,
    }
}

/// Launch [`opener_command`] for `os` via `spawn`, or return `true` immediately when `hooks.open_nothing` is set.
///
/// Prevents headless or scripted test runs from launching external browsers while shipped builds always spawn.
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

/// iOS shell URL opener (`UIApplication openURL:options:completionHandler:` on the main thread, defined in `dll/src/desktop/shell2/ios/open_url.rs`).
///
/// Returns `true` when the system accepts the open request; `app-settings:` (`UIApplicationOpenSettingsURLString`) opens the app's settings page.
#[cfg(all(feature = "std", target_os = "ios"))]
extern "Rust" {
    fn azul_ios_open_url(url: &str) -> bool;
}

/// The "program" [`opener_command`] names for Android: not a process but the activity the platform starts for a link.
#[cfg(feature = "std")]
const ANDROID_OPEN_PROGRAM: &str = "android:open-url";

/// Android shell URL opener (`AzulUrl.open` via an `ACTION_VIEW` intent, defined in `dll/src/desktop/extra/url_opener.rs`).
///
/// Returns `true` when an activity starts; `azul-settings:app` and `android-settings:app-details` open the app's settings page.
#[cfg(all(feature = "std", target_os = "android"))]
extern "Rust" {
    fn azul_android_open_url(url: &str) -> bool;
}

/// Spawns [`opener_command`] for the current platform via [`open_with`], returning `true` on launch.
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

    /// Builds [`TestHooks`] from key-value environment pairs.
    fn hooks(pairs: &'static [(&'static str, &'static str)]) -> TestHooks {
        TestHooks::from_env(&|name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(*value))
        })
    }

    /// Runs `open_with` with a recording spawner and returns `(opened, spawned_commands)`.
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

    /// Verifies that headless and scripted E2E runs skip spawning an external opener.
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

    /// Verifies that non-test runs (and builds without test hooks) spawn the platform opener and return its result.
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

    /// Verifies that an unsupported platform returns `false` unless test hooks suppress spawning.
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

    /// Verifies Windows passes URLs containing `&` as a single unparsed argument without shell splitting.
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
