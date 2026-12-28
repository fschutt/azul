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

    /// Opens this address in the person's browser, mail program or phone, returning `true` if that program was started.
    ///
    /// Only `https:`, `http:`, `mailto:`, `tel:` and `azlin:` addresses are opened. Any other returns `false` and is named on stderr: a
    /// `file:` link in a text from somebody else could start a program. A run of tests starts no program and returns `true`.
    ///
    /// # Returns
    ///
    /// `true` when a program was started.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn open(&self) -> bool {
        match crate::opener::open_link(self.href.as_str()) {
            Ok(_kind) => true,
            Err(why) => {
                eprintln!("[azul][opener] {why}");
                false
            }
        }
    }

    /// Opens a file in its default application, or a folder in the file manager, returning `true` if that program was started.
    ///
    /// The path has to be absolute, on this computer and there; a Windows share (`\\server\share`) is not opened.
    ///
    /// # Arguments
    ///
    /// * `path` - Filesystem or resource path string (for example `"/home/me/report.pdf"`).
    ///
    /// # Returns
    ///
    /// `true` when a program was started.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn open_path(path: &str) -> bool {
        match crate::opener::open_file(path) {
            Ok(()) => true,
            Err(why) => {
                eprintln!("[azul][opener] {why}");
                false
            }
        }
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

#[cfg(test)]
#[path = "url_test.rs"]
mod url_test;
