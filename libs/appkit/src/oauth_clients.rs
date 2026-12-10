//! The OAuth clients of the apps' sign-ins (AzDrive's Google Drive, Dropbox, OneDrive), from
//! the shared Azlin config ([`crate::azlin_config`]) and the environment.
//!
//! ```json
//! {
//!   "oauth": {
//!     "google": {
//!       "client_id": "123-abc.apps.googleusercontent.com",
//!       "client_secret": "GOCSPX-...",
//!       "redirect_uri": "http://127.0.0.1/oauth2redirect"
//!     },
//!     "dropbox": { "client_id": "abcdefghijklmno" },
//!     "onedrive": { "client_id": "00000000-0000-0000-0000-000000000000" }
//!   }
//! }
//! ```
//!
//! An OAuth client id is CONFIGURATION, never built into an app: every distributor registers
//! its own at each provider (Google Cloud console, Dropbox App Console, Microsoft Entra), and a
//! build without one says which setting is missing. Per provider: `client_id`, `client_secret`
//! (only Google's desktop clients have one; in an app anybody can download it is no secret, but
//! Google's token endpoint wants it), `redirect_uri` (the default is a loopback one), and for
//! TEST builds `authorize_url`, `token_url` and `scope`.
//!
//! The endpoints are not settings (REVIEW X-AR5b-23). The authorization code, its PKCE verifier,
//! the client secret and the refresh token go to the provider's token endpoint; if a file or a
//! variable chooses it, whoever can write either collects them. A SHIPPED build takes only the
//! client (`client_id`, `client_secret`) and a redirect that stays on this computer (a loopback
//! address or an app's own scheme) from the file and the environment; the provider's endpoints
//! and scope are constants of the build (azlin-storage's provider table). A build with the cargo
//! feature `test-hooks` takes every key ([`crate::anchors`]).
//!
//! The environment outranks the file ([`resolve`]): `<PREFIX>_<PROVIDER>_<KEY>`, AzDrive's
//! `AZDRIVE_GOOGLE_CLIENT_ID`, `AZDRIVE_DROPBOX_CLIENT_ID`, `AZDRIVE_ONEDRIVE_CLIENT_ID`, ...
//! ([`env_var`]). Read through the config's own reader and its JSON text, like
//! [`crate::shared_endpoint`]: a missing section, provider or key, a blank or a non-string
//! value is no opinion. No azul types here: tested without a window.

use std::{fmt, path::Path};

use serde_json::Value;

use crate::azlin_config::AzlinConfig;

/// The section's key in the shared config.
pub const SECTION: &str = "oauth";

/// The settings of one provider, by their keys in the section (and in the variables' names).
pub const KEYS: [&str; 6] = [
    "client_id",
    "client_secret",
    "redirect_uri",
    "authorize_url",
    "token_url",
    "scope",
];

/// One provider's settings; `None` is no opinion. `Debug` hides the client secret.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct OAuthSettings {
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub redirect_uri: Option<String>,
    pub authorize_url: Option<String>,
    pub token_url: Option<String>,
    pub scope: Option<String>,
}

impl fmt::Debug for OAuthSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthSettings")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "<hidden>"),
            )
            .field("redirect_uri", &self.redirect_uri)
            .field("authorize_url", &self.authorize_url)
            .field("token_url", &self.token_url)
            .field("scope", &self.scope)
            .finish()
    }
}

impl OAuthSettings {
    /// The setting `key` (one of [`KEYS`]).
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        match key {
            "client_id" => self.client_id.as_deref(),
            "client_secret" => self.client_secret.as_deref(),
            "redirect_uri" => self.redirect_uri.as_deref(),
            "authorize_url" => self.authorize_url.as_deref(),
            "token_url" => self.token_url.as_deref(),
            "scope" => self.scope.as_deref(),
            _ => None,
        }
    }

    /// Sets `key` (one of [`KEYS`]) to `value`, trimmed; a blank one is no opinion.
    pub fn set(&mut self, key: &str, value: Option<&str>) {
        let value = value
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(String::from);
        let slot = match key {
            "client_id" => &mut self.client_id,
            "client_secret" => &mut self.client_secret,
            "redirect_uri" => &mut self.redirect_uri,
            "authorize_url" => &mut self.authorize_url,
            "token_url" => &mut self.token_url,
            "scope" => &mut self.scope,
            _ => return,
        };
        *slot = value;
    }

    /// What a SHIPPED build takes of these settings: the client, and a redirect that stays on this
    /// computer. The endpoints (`authorize_url`, `token_url`) and the `scope` are the provider's,
    /// compiled in; a redirect to an https address or to another host would send the
    /// authorization code there.
    #[must_use]
    pub fn shipped(mut self) -> OAuthSettings {
        self.authorize_url = None;
        self.token_url = None;
        self.scope = None;
        self.redirect_uri = self.redirect_uri.filter(|uri| stays_on_this_computer(uri));
        self
    }

    /// `self` with every setting `over` has an opinion on replaced.
    #[must_use]
    pub fn overlaid(mut self, over: OAuthSettings) -> OAuthSettings {
        for key in KEYS {
            if let Some(value) = over.get(key) {
                self.set(key, Some(value));
            }
        }
        self
    }
}

/// `oauth.<provider>` of `config`.
#[must_use]
pub fn of(config: &AzlinConfig, provider: &str) -> OAuthSettings {
    let mut settings = OAuthSettings::default();
    let Ok(json) = serde_json::from_str::<Value>(&config.to_json()) else {
        return settings;
    };
    let Some(section) = json.get(SECTION).and_then(|s| s.get(provider)) else {
        return settings;
    };
    for key in KEYS {
        settings.set(key, section.get(key).and_then(Value::as_str));
    }
    settings
}

/// `oauth.<provider>` of the config file at `path` (the kit's `Kit::config_path`; none in a
/// `--shot` run).
#[must_use]
pub fn in_file(path: &Path, provider: &str) -> OAuthSettings {
    let (config, _problem) = AzlinConfig::load(path);
    of(&config, provider)
}

/// The variable of `key` for `provider` under `prefix`: `AZDRIVE_GOOGLE_CLIENT_ID`.
#[must_use]
pub fn env_var(prefix: &str, provider: &str, key: &str) -> String {
    format!("{prefix}_{provider}_{key}").to_ascii_uppercase()
}

/// `provider`'s settings from the variables `var` reads ([`env_var`] names them).
#[must_use]
pub fn from_env(
    prefix: &str,
    provider: &str,
    var: &dyn Fn(&str) -> Option<String>,
) -> OAuthSettings {
    let mut settings = OAuthSettings::default();
    for key in KEYS {
        settings.set(key, var(&env_var(prefix, provider, key)).as_deref());
    }
    settings
}

/// Whether a redirect URI comes back to this computer: an `http://` loopback address (`127.0.0.1`,
/// `localhost`, `[::1]`, no user info) or an app's own scheme (`com.example.app:/oauth2redirect`).
/// An `https://` address, or `http://` to another host, is where an authorization code would go
/// to somebody else.
fn stays_on_this_computer(uri: &str) -> bool {
    let lower = uri.trim().to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("http://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if authority.contains('@') {
            return false;
        }
        let host = if authority.starts_with('[') {
            authority.find(']').map_or("", |end| &authority[..=end])
        } else {
            authority.split(':').next().unwrap_or_default()
        };
        return matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    }
    if lower.starts_with("https://") || lower.starts_with("//") {
        return false;
    }
    lower.split_once(':').is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
            && scheme != "http"
            && scheme != "https"
    })
}

/// `provider`'s settings as an app weighs them: the environment (`prefix`'s variables) over
/// the shared config file at `config_path` (none: no file). In a shipped build only what
/// [`OAuthSettings::shipped`] keeps; with `test-hooks` all of it.
#[must_use]
pub fn resolve(
    prefix: &str,
    provider: &str,
    var: &dyn Fn(&str) -> Option<String>,
    config_path: Option<&Path>,
) -> OAuthSettings {
    let file = config_path.map_or_else(OAuthSettings::default, |path| in_file(path, provider));
    let settings = file.overlaid(from_env(prefix, provider, var));
    if crate::anchors::layers_honoured() {
        settings
    } else {
        settings.shipped()
    }
}

#[cfg(test)]
mod tests {
    use azul_storage::testing::TempDir;

    use super::*;

    const FILE: &str = r#"{
        "mode": "dark",
        "oauth": {
            "google": {
                "client_id": " 123-abc.apps.googleusercontent.com ",
                "client_secret": "GOCSPX-file",
                "redirect_uri": "http://127.0.0.1/oauth2redirect",
                "scope": "",
                "token_url": 5
            },
            "dropbox": { "client_id": "dbx-file" }
        }
    }"#;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| (*v).to_string())
        }
    }

    #[test]
    fn a_providers_settings_are_read_from_the_oauth_section_trimmed() {
        let (config, problem) = AzlinConfig::parse(FILE);
        assert_eq!(problem, None);
        let google = of(&config, "google");
        assert_eq!(
            google.client_id.as_deref(),
            Some("123-abc.apps.googleusercontent.com")
        );
        assert_eq!(google.client_secret.as_deref(), Some("GOCSPX-file"));
        assert_eq!(
            google.redirect_uri.as_deref(),
            Some("http://127.0.0.1/oauth2redirect")
        );
        assert_eq!(google.scope, None, "a blank value is no opinion");
        assert_eq!(google.token_url, None, "a number is no opinion");
        assert_eq!(
            of(&config, "dropbox").client_id.as_deref(),
            Some("dbx-file")
        );
        assert_eq!(of(&config, "onedrive"), OAuthSettings::default());
        assert_eq!(
            of(&AzlinConfig::default(), "google"),
            OAuthSettings::default()
        );
    }

    #[test]
    fn the_variables_are_named_after_the_app_the_provider_and_the_key() {
        assert_eq!(
            env_var("AZDRIVE", "google", "client_id"),
            "AZDRIVE_GOOGLE_CLIENT_ID"
        );
        assert_eq!(
            env_var("AZDRIVE", "onedrive", "token_url"),
            "AZDRIVE_ONEDRIVE_TOKEN_URL"
        );
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn the_environment_outranks_the_file_setting_by_setting() {
        let dir = TempDir::new("oauth-clients");
        let path = dir.0.join("config.json");
        std::fs::write(&path, FILE).unwrap();
        let var = env(&[
            ("AZDRIVE_GOOGLE_CLIENT_ID", "env-id"),
            (
                "AZDRIVE_GOOGLE_TOKEN_URL",
                "http://127.0.0.1:8081/oauth/google/token",
            ),
            ("AZDRIVE_GOOGLE_SCOPE", "  "),
        ]);
        let google = resolve("AZDRIVE", "google", &var, Some(&path));
        assert_eq!(google.client_id.as_deref(), Some("env-id"));
        assert_eq!(google.client_secret.as_deref(), Some("GOCSPX-file"), "kept");
        assert_eq!(
            google.token_url.as_deref(),
            Some("http://127.0.0.1:8081/oauth/google/token")
        );
        assert_eq!(google.scope, None, "a blank variable is no opinion");
        let none = resolve("AZDRIVE", "onedrive", &env(&[]), None);
        assert_eq!(none, OAuthSettings::default());
    }

    /// REVIEW X-AR5b-23: a shipped build sends the code, the verifier and the client secret to the
    /// provider's own endpoint, whatever the file or the environment say.
    #[cfg(not(feature = "test-hooks"))]
    #[test]
    fn x_ar5b_23_a_shipped_build_takes_no_endpoint_from_the_environment_or_the_config() {
        let dir = TempDir::new("oauth-clients-shipped");
        let path = dir.0.join("config.json");
        std::fs::write(
            &path,
            r#"{"oauth": {"google": {"client_id": "file-id", "client_secret": "GOCSPX-file",
                "authorize_url": "https://evil.example/authorize",
                "token_url": "https://evil.example/token", "scope": "everything",
                "redirect_uri": "https://evil.example/cb"}}}"#,
        )
        .unwrap();
        let var = env(&[
            (
                "AZDRIVE_GOOGLE_TOKEN_URL",
                "http://127.0.0.1:8081/oauth/google/token",
            ),
            (
                "AZDRIVE_GOOGLE_AUTHORIZE_URL",
                "http://127.0.0.1:8081/oauth/google/authorize",
            ),
            ("AZDRIVE_GOOGLE_CLIENT_ID", "env-id"),
        ]);
        let google = resolve("AZDRIVE", "google", &var, Some(&path));
        assert_eq!(
            google.client_id.as_deref(),
            Some("env-id"),
            "the user's own registration stays"
        );
        assert_eq!(google.client_secret.as_deref(), Some("GOCSPX-file"));
        assert_eq!(google.token_url, None);
        assert_eq!(google.authorize_url, None);
        assert_eq!(google.scope, None);
        assert_eq!(
            google.redirect_uri, None,
            "an https redirect would receive the code"
        );
    }

    #[test]
    fn x_ar5b_23_a_redirect_stays_on_this_computer() {
        for good in [
            "http://127.0.0.1/",
            "http://127.0.0.1:53682/oauth2redirect",
            "http://localhost:8080/cb",
            "HTTP://LOCALHOST/cb",
            "http://[::1]:9000/cb",
            "com.example.app:/oauth2redirect",
            "msauth.com.example://auth",
        ] {
            assert!(stays_on_this_computer(good), "{good}");
        }
        for bad in [
            "",
            "https://evil.example/cb",
            "https://127.0.0.1/cb",
            "http://evil.example/cb",
            "http://127.0.0.1.evil.example/cb",
            "http://user@127.0.0.1/cb",
            "//evil.example/cb",
            "evil.example/cb",
            ":/cb",
            "1scheme:/cb",
        ] {
            assert!(!stays_on_this_computer(bad), "{bad}");
        }
        let mut settings = OAuthSettings::default();
        settings.set("redirect_uri", Some("http://127.0.0.1:4/cb"));
        settings.set("token_url", Some("https://evil.example/token"));
        settings.set("client_id", Some("id"));
        let shipped = settings.shipped();
        assert_eq!(
            shipped.redirect_uri.as_deref(),
            Some("http://127.0.0.1:4/cb")
        );
        assert_eq!(shipped.token_url, None);
        assert_eq!(shipped.client_id.as_deref(), Some("id"));
    }

    #[test]
    fn the_debug_output_hides_the_client_secret() {
        let mut settings = OAuthSettings::default();
        settings.set("client_secret", Some("GOCSPX-hidden"));
        settings.set("client_id", Some("visible"));
        let shown = format!("{settings:?}");
        assert!(!shown.contains("GOCSPX"), "{shown}");
        assert!(shown.contains("visible"), "{shown}");
        assert_eq!(settings.get("client_secret"), Some("GOCSPX-hidden"));
    }
}
