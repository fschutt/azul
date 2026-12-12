//! "Continue with Cloudflare": the sign-in with Cloudflare's own page, in place of a pasted key.
//!
//! It is dormant. The button stays hidden until the owner has made the OAuth client at Cloudflare
//! (README item 9) and its id is in the settings. An empty id means "not set up yet", and
//! [`SignInSetup::require_set_up`] says so in plain words. Everything else is built and tested
//! against a simulator of Cloudflare's consent page and token endpoint.
//!
//! Written from the public pages of Cloudflare (read 2026-12-09):
//!
//! - `developers.cloudflare.com/fundamentals/oauth/integrate-with-cloudflare`: the authorization
//!   endpoint `https://dash.cloudflare.com/oauth2/auth`, the token endpoint `.../oauth2/token` and
//!   the revoke endpoint `.../oauth2/revoke`.
//! - `developers.cloudflare.com/fundamentals/oauth/create-an-oauth-client`: only the
//!   Authorization Code flow with `response_type=code`; PKCE `S256` is required for an app that
//!   runs on a phone or a desktop; such a client is public (token endpoint authentication `none`,
//!   no secret); the scope names are the names of the API token permissions, and the list of them
//!   is `GET /client/v4/oauth/scopes`.
//!
//! What the pages do not say, and what this code therefore does not assume: whether a refresh
//! token is given (and with which scope), whether it rotates, how long the access token lives, and
//! which redirect addresses a native app may use. The code handles every answer. A refresh token
//! that comes with a refresh is stored in place of the old one (rotation). A sign-in that brings no
//! refresh token is used for this session only, and the user is told so.
//!
//! The browser part (the system browser sheet, the redirect back, the loopback address) is azul's
//! `AuthSession`. This module makes the address to open ([`SignInSetup::begin`]) and takes the
//! address that comes back ([`SignInSetup::finish`]). The code is traded at the token endpoint by
//! the OAuth layer of `azlin-storage`. The refresh token is kept in the key store as a versioned
//! record ([`CloudflareLogin`]); the access token is kept in memory only and is never written
//! anywhere.

use azul_crypto::{
    compat::{base64url_nopad, pkce_s256_challenge},
    ct::ct_eq,
    rng::{OsRng, Rng},
};
use azul_storage::{
    keyring::KeyringStore,
    oauth::{exchange_code, refresh, revoke, OAuthClient, OAuthError, OAuthProvider, Revocation, Revoked, Tokens},
    transport::Transport,
};
use serde::{Deserialize, Serialize};

use crate::{
    domain_connect::percent_encode,
    limits::cap_text,
    record::{Header, Kind as RecordKind, SUITE_PLAIN},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// Cloudflare as an OAuth provider (the pages named above). No scope is built in: the scopes come
/// from the settings, because their names are read from Cloudflare's own list.
pub static CLOUDFLARE_OAUTH: OAuthProvider = OAuthProvider {
    scheme: "cloudflare",
    id: "cloudflare",
    name: "Cloudflare",
    authorize_url: "https://dash.cloudflare.com/oauth2/auth",
    token_url: "https://dash.cloudflare.com/oauth2/token",
    scope: "",
    authorize_extras: &[],
    revocation: Revocation::Token { url: "https://dash.cloudflare.com/oauth2/revoke" },
};

/// The longest id of a client the app takes.
pub const MAX_CLIENT_ID_CHARS: usize = 128;
/// The longest address the sign-in returns to.
pub const MAX_REDIRECT_CHARS: usize = 512;
/// The most scopes, and the longest one.
pub const MAX_SCOPES: usize = 64;
pub const MAX_SCOPE_CHARS: usize = 128;
/// The longest answer the app reads back from the browser.
pub const MAX_RETURNED_CHARS: usize = 4096;

/// The settings of the sign-in: the id of the OAuth client the owner made, the address the browser
/// returns to, and the scopes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignInSetup {
    client_id: String,
    redirect_uri: String,
    scopes: Vec<String>,
}

impl SignInSetup {
    /// The settings as typed or read. A blank id is allowed: it is the state "not set up yet".
    ///
    /// # Errors
    ///
    /// `azworkspace-cfsign-setup-invalid` with the field, for a value that is too long, holds a
    /// control character or a space (the id and the scopes), or an address that is not `https` or
    /// a custom scheme or this computer.
    pub fn new(client_id: &str, redirect_uri: &str, scopes: &[&str]) -> Outcome<SignInSetup> {
        let invalid = |field: &str| Words::new("azworkspace-cfsign-setup-invalid").arg("field", field);
        let client_id = client_id.trim();
        let redirect_uri = redirect_uri.trim();
        let plain = |text: &str| !text.chars().any(|c| c.is_control() || c.is_whitespace());
        if client_id.chars().count() > MAX_CLIENT_ID_CHARS || !plain(client_id) {
            return Err(invalid("client_id"));
        }
        if redirect_uri.chars().count() > MAX_REDIRECT_CHARS || !plain(redirect_uri) || redirect_uri.contains('#') || (!client_id.is_empty() && !redirect_ok(redirect_uri)) {
            return Err(invalid("redirect_uri"));
        }
        if scopes.len() > MAX_SCOPES {
            return Err(invalid("scopes"));
        }
        let mut out = Vec::new();
        for scope in scopes.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            if scope.chars().count() > MAX_SCOPE_CHARS || !plain(scope) {
                return Err(invalid("scopes"));
            }
            if !out.iter().any(|s| s == scope) {
                out.push(scope.to_string());
            }
        }
        Ok(SignInSetup { client_id: client_id.to_string(), redirect_uri: redirect_uri.to_string(), scopes: out })
    }

    /// Whether the owner has made the client: the button may show.
    #[must_use]
    pub fn is_set_up(&self) -> bool {
        !self.client_id.is_empty()
    }

    /// The scopes the sign-in asks for.
    #[must_use]
    pub fn scopes(&self) -> &[String] {
        &self.scopes
    }

    /// Says in plain words that the sign-in is not set up.
    ///
    /// # Errors
    ///
    /// `azworkspace-cfsign-not-set-up` when the client id is empty.
    pub fn require_set_up(&self) -> Outcome<()> {
        if self.is_set_up() {
            Ok(())
        } else {
            Err(Words::new("azworkspace-cfsign-not-set-up"))
        }
    }

    fn client(&self) -> OAuthClient {
        OAuthClient::public(&self.client_id)
    }

    /// Starts a sign-in with the random numbers of the system.
    ///
    /// # Errors
    ///
    /// The sign-in is not set up, or the system has no random numbers.
    pub fn begin(&self) -> Outcome<Begin> {
        self.begin_with(&mut OsRng)
    }

    /// Starts a sign-in with `rng` (a test makes the numbers it wants).
    ///
    /// # Errors
    ///
    /// `azworkspace-cfsign-not-set-up`, or `azworkspace-cfsign-random-failed`.
    pub fn begin_with(&self, rng: &mut dyn Rng) -> Outcome<Begin> {
        self.require_set_up()?;
        let random = || Words::new("azworkspace-cfsign-random-failed");
        // the verifier: 43 characters, the shortest RFC 7636 allows, from 32 random bytes
        let mut verifier_bytes = [0u8; 32];
        rng.fill(&mut verifier_bytes).map_err(|_| random())?;
        let verifier = base64url_nopad(&verifier_bytes);
        let mut state_bytes = [0u8; 32];
        rng.fill(&mut state_bytes).map_err(|_| random())?;
        let state = base64url_nopad(&state_bytes);
        let mut url = format!(
            "{}?response_type=code&client_id={}&redirect_uri={}&code_challenge={}&code_challenge_method=S256&state={}",
            CLOUDFLARE_OAUTH.authorize_url,
            percent_encode(&self.client_id),
            percent_encode(&self.redirect_uri),
            pkce_s256_challenge(&verifier),
            state,
        );
        if !self.scopes.is_empty() {
            // a space is %20 here, not +: some servers read a plus as a plus
            url.push_str("&scope=");
            url.push_str(&percent_encode(&self.scopes.join(" ")).replace('+', "%20"));
        }
        Ok(Begin { url, state, verifier: Secret::new(&verifier) })
    }

    /// Takes the address the browser returned to, and trades the code for tokens. Nothing is
    /// traded when the answer is not for this sign-in.
    ///
    /// # Errors
    ///
    /// The words say what happened: the user said no (`azworkspace-cfsign-denied`), Cloudflare
    /// stopped (`...-error`), the answer is not ours (`...-redirect`, `...-state`, `...-no-code`),
    /// the code was refused (`...-code-refused`), or Cloudflare did not answer (`...-unreachable`).
    pub fn finish(&self, begin: &Begin, returned: &str, transport: &dyn Transport) -> Outcome<Signed> {
        self.require_set_up()?;
        let returned = returned.trim();
        if returned.chars().count() > MAX_RETURNED_CHARS {
            return Err(Words::new("azworkspace-cfsign-redirect"));
        }
        let (base, query) = returned.split_once('?').unwrap_or((returned, ""));
        if base != self.redirect_uri {
            return Err(Words::new("azworkspace-cfsign-redirect"));
        }
        let pairs = query_pairs(query);
        let get = |name: &str| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
        // the state first: an answer that is not for this sign-in is not read any further
        match get("state") {
            Some(state) if ct_eq(state.as_bytes(), begin.state.as_bytes()) => {}
            _ => return Err(Words::new("azworkspace-cfsign-state")),
        }
        if let Some(error) = get("error") {
            if error == "access_denied" {
                return Err(Words::new("azworkspace-cfsign-denied"));
            }
            let (reason, _) = cap_text(error, 80, "azworkspace-limit-name");
            return Err(Words::new("azworkspace-cfsign-error").arg("reason", reason));
        }
        let code = get("code").filter(|c| !c.is_empty()).ok_or_else(|| Words::new("azworkspace-cfsign-no-code"))?;
        let tokens = exchange_code(transport, CLOUDFLARE_OAUTH.token_url, &self.client(), code, begin.verifier.expose(), &self.redirect_uri).map_err(|e| signin_words(&e, "azworkspace-cfsign-code-refused"))?;
        Ok(Signed::from_tokens(tokens, &self.client_id))
    }

    /// A new access token from the saved sign-in. Cloudflare may hand out a new refresh token with
    /// it: that one is saved in place of the old one before the access token is returned.
    ///
    /// # Errors
    ///
    /// `azworkspace-cfsign-not-signed-in` when nothing is saved, `azworkspace-cfsign-expired` when
    /// Cloudflare refuses the saved sign-in (it is taken out of the key store then),
    /// `azworkspace-cfsign-unreachable` when Cloudflare does not answer (the sign-in stays), or a
    /// key store problem.
    pub fn access_token(&self, keyring: &dyn KeyringStore, transport: &dyn Transport) -> Outcome<Secret> {
        self.require_set_up()?;
        let login = CloudflareLogin::load(keyring)?.filter(|l| l.client_id == self.client_id).ok_or_else(|| Words::new("azworkspace-cfsign-not-signed-in"))?;
        match refresh(transport, CLOUDFLARE_OAUTH.token_url, &self.client(), &login.refresh_token) {
            Ok(tokens) => {
                if let Some(new) = tokens.refresh_token.as_deref().filter(|t| !t.is_empty() && *t != login.refresh_token) {
                    CloudflareLogin::new(&self.client_id, new, tokens.scope.as_deref()).save(keyring)?;
                }
                Ok(Secret::new(&tokens.access_token))
            }
            Err(error) if error.needs_sign_in() => {
                CloudflareLogin::forget(keyring)?;
                Err(Words::new("azworkspace-cfsign-expired"))
            }
            Err(error) => Err(signin_words(&error, "azworkspace-cfsign-expired")),
        }
    }

    /// Signs out: Cloudflare is told to end the sign-in, then the saved record goes. When
    /// Cloudflare cannot be reached the record stays, so the user can try again.
    ///
    /// # Errors
    ///
    /// `azworkspace-cfsign-revoke-failed` when Cloudflare did not end the sign-in, or a key store
    /// problem.
    pub fn sign_out(&self, keyring: &dyn KeyringStore, transport: &dyn Transport) -> Outcome<SignedOut> {
        let Some(login) = CloudflareLogin::load(keyring)? else { return Ok(SignedOut::WasNotSignedIn) };
        match revoke(transport, &CLOUDFLARE_OAUTH, CLOUDFLARE_OAUTH.token_url, &OAuthClient::public(&login.client_id), &login.refresh_token) {
            Ok(Revoked::Done | Revoked::InAccount(_)) => {
                CloudflareLogin::forget(keyring)?;
                Ok(SignedOut::Done)
            }
            Err(_) => Err(Words::new("azworkspace-cfsign-revoke-failed")),
        }
    }
}

/// A return address the app takes: https, a custom scheme (`io.azlin.workspace:/cb`) or this computer.
fn redirect_ok(uri: &str) -> bool {
    let lower = uri.to_ascii_lowercase();
    let Some((scheme, rest)) = lower.split_once(':') else { return false };
    match scheme {
        "https" => rest.starts_with("//") && rest.len() > 2,
        "http" => ["//127.0.0.1", "//localhost", "//[::1]"].iter().any(|h| rest.starts_with(h)),
        "javascript" | "data" | "file" | "ftp" | "about" | "blob" => false,
        // a custom scheme: letters, digits, dots, plus and minus, with a dot in it (reverse domain)
        other => other.contains('.') && other.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-')) && rest.len() > 1,
    }
}

/// The pairs of a query string, decoded.
fn query_pairs(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .take(32)
        .map(|part| {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

/// `%XX` and `+` decoded; a bad escape stays as it is.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if bytes.get(i + 1).zip(bytes.get(i + 2)).is_some_and(|(a, b)| a.is_ascii_hexdigit() && b.is_ascii_hexdigit()) => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("00");
                out.push(u8::from_str_radix(hex, 16).unwrap_or(b'%'));
                i += 2;
            }
            other => out.push(other),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The words for a failed token call. A refusal that only a new sign-in helps is `refused`.
fn signin_words(error: &OAuthError, refused: &str) -> Words {
    match error {
        OAuthError::Rejected { .. } if error.needs_sign_in() => Words::new(refused),
        // a server that is down is not a refusal: the sign-in stays, and the user tries again later
        OAuthError::Rejected { status, .. } if *status >= 500 => Words::new("azworkspace-cfsign-unreachable"),
        OAuthError::Rejected { status, error, .. } => {
            let said = if error.is_empty() { format!("answer {status}") } else { error.clone() };
            let (reason, _) = cap_text(&said, 80, "azworkspace-limit-name");
            Words::new("azworkspace-cfsign-error").arg("reason", reason)
        }
        OAuthError::Transport(_) => Words::new("azworkspace-cfsign-unreachable"),
        OAuthError::Protocol(_) => Words::new("azworkspace-cfsign-answer-unreadable"),
    }
}

/// A sign-in that was started: the address to open, and what the return is checked against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Begin {
    /// The address of Cloudflare's consent page. Opened in the system browser sheet.
    pub url: String,
    /// What the return must carry back (against a return that is not ours).
    pub state: String,
    /// The PKCE verifier. It never leaves the app: only its hash is in the address.
    pub verifier: Secret,
}

/// What a finished sign-in brought.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed {
    /// The token for the REST API. In memory only.
    pub access_token: Secret,
    /// Seconds the access token lives, as Cloudflare said (it did not say: `None`).
    pub expires_in: Option<u64>,
    /// The scopes granted. The user may have turned an optional one off.
    pub scope: Option<String>,
    /// The sign-in can be kept: Cloudflare gave a refresh token.
    pub login: Option<CloudflareLogin>,
}

impl Signed {
    fn from_tokens(tokens: Tokens, client_id: &str) -> Signed {
        let login = tokens.refresh_token.as_deref().filter(|t| !t.is_empty()).map(|t| CloudflareLogin::new(client_id, t, tokens.scope.as_deref()));
        Signed { access_token: Secret::new(&tokens.access_token), expires_in: tokens.expires_in, scope: tokens.scope, login }
    }

    /// The words that tell the user the sign-in is for this session only, when it is.
    #[must_use]
    pub fn note(&self) -> Option<Words> {
        self.login.is_none().then(|| Words::new("azworkspace-cfsign-no-refresh"))
    }
}

/// What a sign-out did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignedOut {
    /// Cloudflare ended the sign-in and the saved record is gone.
    Done,
    /// There was no sign-in.
    WasNotSignedIn,
}

/// The sign-in as the key store keeps it: the refresh token, with the id of the client it was made
/// for and the scopes. The version is in the record.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudflareLogin {
    pub header: Header,
    pub client_id: String,
    pub refresh_token: String,
    /// The scopes granted, as Cloudflare said.
    pub scope: Option<String>,
}

impl std::fmt::Debug for CloudflareLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudflareLogin").field("client_id", &self.client_id).field("refresh_token", &"***").field("scope", &self.scope).finish()
    }
}

/// The layout of [`CloudflareLogin`].
pub const LOGIN_VERSION: u8 = 1;
/// The name of the entry in the key store.
pub const LOGIN_ENTRY: &str = "azworkspace.cloudflare.oauth";

impl CloudflareLogin {
    /// The record of a refresh token.
    #[must_use]
    pub fn new(client_id: &str, refresh_token: &str, scope: Option<&str>) -> CloudflareLogin {
        CloudflareLogin { header: Header::plain(RecordKind::Token, LOGIN_VERSION), client_id: client_id.to_string(), refresh_token: refresh_token.to_string(), scope: scope.map(str::to_string) }
    }

    /// Keeps the record in the key store.
    ///
    /// # Errors
    ///
    /// `azworkspace-cfsign-keyring` when the store does not take it.
    pub fn save(&self, keyring: &dyn KeyringStore) -> Outcome<()> {
        let text = serde_json::to_string(self).map_err(|_| Words::new("azworkspace-cfsign-keyring"))?;
        keyring.set(LOGIN_ENTRY, &text).map_err(|_| Words::new("azworkspace-cfsign-keyring"))
    }

    /// The saved sign-in, or `None`.
    ///
    /// # Errors
    ///
    /// `azworkspace-cfsign-keyring` when the store cannot be read, `azworkspace-cfsign-stored-unreadable`
    /// when what it holds is not a record of this version.
    pub fn load(keyring: &dyn KeyringStore) -> Outcome<Option<CloudflareLogin>> {
        let Some(text) = keyring.get(LOGIN_ENTRY).map_err(|_| Words::new("azworkspace-cfsign-keyring"))? else { return Ok(None) };
        let unreadable = || Words::new("azworkspace-cfsign-stored-unreadable");
        let login: CloudflareLogin = serde_json::from_str(&text).map_err(|_| unreadable())?;
        login.header.accepted(RecordKind::Token, LOGIN_VERSION, &[SUITE_PLAIN]).map_err(|_| unreadable())?;
        Ok(Some(login))
    }

    /// Takes the record out of the key store.
    ///
    /// # Errors
    ///
    /// `azworkspace-cfsign-keyring` when the store does not remove it.
    pub fn forget(keyring: &dyn KeyringStore) -> Outcome<()> {
        keyring.delete(LOGIN_ENTRY).map_err(|_| Words::new("azworkspace-cfsign-keyring"))
    }
}

#[cfg(test)]
#[path = "cloudflare_signin_test.rs"]
mod cloudflare_signin_test;
