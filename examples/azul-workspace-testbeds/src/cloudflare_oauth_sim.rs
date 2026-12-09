//! Cloudflare's sign-in on the virtual network: the consent page and the token endpoint of
//! `dash.cloudflare.com/oauth2/...`, for the dormant "Continue with Cloudflare" (WS-25).
//!
//! Written from the public pages of Cloudflare (read 2026-12-09):
//! `developers.cloudflare.com/fundamentals/oauth/integrate-with-cloudflare` (the endpoints) and
//! `.../create-an-oauth-client` (Authorization Code only, `response_type=code`, PKCE `S256`
//! required for a phone or desktop app, a public client has no secret, scope names are the names
//! of the API token permissions).
//!
//! What it does: [`CloudflareOAuthSim::consent`] plays the page and the user (approve, say no,
//! turn an optional scope off); the token endpoint takes a code with its verifier (PKCE checked
//! against the challenge, a code works once and its second use ends the grant) and a refresh
//! token (rotating by default: the old one is dead, and the use of a dead one ends the grant);
//! the revoke endpoint ends a grant. Knobs: no refresh token at all, no rotation, a short life of
//! the access token, a grant that is dropped, a token endpoint that answers 503.
//!
//! Known deviations from the real service: the pages do not say whether a refresh token is given
//! and whether it rotates (the simulator does both, and a test runs both), how long an access
//! token lives (3600 s is the number one third party measured), or which return addresses a native
//! app may use (the simulator takes the ones registered, exactly). The `state` must be at least
//! eight characters, as the servers of this family require (not verified). There is no consent
//! page to look at: the user is a parameter of [`CloudflareOAuthSim::consent`].

use std::sync::{Arc, Mutex, PoisonError};

use azul_crypto::compat::pkce_s256_challenge;
use azul_storage::transport::{HttpCall, HttpReply, Method};
use serde_json::json;

use crate::net::{json_reply, query_value, Site, VirtualNet};

/// The host of Cloudflare's sign-in.
pub const HOST: &str = "dash.cloudflare.com";

/// What the user does on the consent page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consent {
    Approve,
    Deny,
}

struct Client {
    id: String,
    redirects: Vec<String>,
    scopes: Vec<String>,
}

struct Code {
    code: String,
    client_id: String,
    redirect_uri: String,
    challenge: String,
    scope: String,
    used: bool,
    grant: Option<u64>,
}

struct Grant {
    id: u64,
    client_id: String,
    scope: String,
    refresh: Option<String>,
    /// Refresh tokens of this grant that were replaced: the use of one ends the grant.
    spent: Vec<String>,
    access: Vec<String>,
    alive: bool,
}

struct State {
    clients: Vec<Client>,
    codes: Vec<Code>,
    grants: Vec<Grant>,
    expired: Vec<String>,
    next: u64,
    refresh_tokens: bool,
    rotate: bool,
    access_ttl: u64,
    down: bool,
    token_calls: Vec<(String, String)>,
    revoked: u32,
    optional_off: Vec<String>,
}

/// The sign-in of Cloudflare.
pub struct CloudflareOAuthSim {
    state: Mutex<State>,
}

impl CloudflareOAuthSim {
    #[must_use]
    pub fn new() -> Arc<CloudflareOAuthSim> {
        Arc::new(CloudflareOAuthSim {
            state: Mutex::new(State {
                clients: Vec::new(),
                codes: Vec::new(),
                grants: Vec::new(),
                expired: Vec::new(),
                next: 1,
                refresh_tokens: true,
                rotate: true,
                access_ttl: 3600,
                down: false,
                token_calls: Vec::new(),
                revoked: 0,
                optional_off: Vec::new(),
            }),
        })
    }

    /// Puts the sign-in on `net` under its host.
    pub fn mount(self: &Arc<Self>, net: &VirtualNet) {
        net.add(HOST, self.clone());
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The owner made a client: its id, the return addresses it registered and the scopes it may ask for.
    pub fn register_client(&self, id: &str, redirects: &[&str], scopes: &[&str]) {
        self.with(|s| {
            s.clients.push(Client { id: id.to_string(), redirects: redirects.iter().map(|r| (*r).to_string()).collect(), scopes: scopes.iter().map(|r| (*r).to_string()).collect() });
        });
    }

    /// Whether the service hands out a refresh token at all.
    pub fn give_refresh_tokens(&self, on: bool) {
        self.with(|s| s.refresh_tokens = on);
    }

    /// Whether a refresh token is replaced by a new one at every refresh.
    pub fn rotate_refresh_tokens(&self, on: bool) {
        self.with(|s| s.rotate = on);
    }

    /// The life of the access tokens, in seconds (only said in the answer).
    pub fn access_ttl(&self, seconds: u64) {
        self.with(|s| s.access_ttl = seconds);
    }

    /// The token endpoint answers 503 while `down`.
    pub fn token_endpoint_down(&self, down: bool) {
        self.with(|s| s.down = down);
    }

    /// The access tokens expire now (the refresh tokens stay).
    pub fn expire_access_tokens(&self) {
        self.with(|s| {
            let all: Vec<String> = s.grants.iter().flat_map(|g| g.access.clone()).collect();
            s.expired.extend(all);
        });
    }

    /// Every grant ends (the user removed the app in the dashboard).
    pub fn drop_grants(&self) {
        self.with(|s| s.grants.iter_mut().for_each(|g| g.alive = false));
    }

    /// The user turns this optional scope off on the consent page.
    pub fn user_turns_off(&self, scope: &str) {
        self.with(|s| s.optional_off.push(scope.to_string()));
    }

    /// The consent page, with the user at it. `authorize_url` is the address the app opened.
    /// Returns the address the browser is sent to (the app's return address with a code, or with
    /// an error), or the text of the page when the page itself refuses (an unknown client, a
    /// return address that was not registered: the browser is never sent there).
    ///
    /// # Errors
    ///
    /// The text of the error page.
    pub fn consent(&self, authorize_url: &str, user: Consent) -> Result<String, String> {
        let (base, query) = authorize_url.split_once('?').unwrap_or((authorize_url, ""));
        if base != "https://dash.cloudflare.com/oauth2/auth" {
            return Err("not the authorization endpoint".to_string());
        }
        let get = |name: &str| query_value(query, name).unwrap_or_default();
        self.with(|s| -> Result<String, String> {
            let client = s.clients.iter().find(|c| c.id == get("client_id")).ok_or("The client is not known.")?;
            let redirect = get("redirect_uri");
            if !client.redirects.iter().any(|r| *r == redirect) {
                return Err("The return address is not registered for this client.".to_string());
            }
            let state = get("state");
            let back = |params: String| -> Result<String, String> { Ok(format!("{redirect}{}{params}", if redirect.contains('?') { '&' } else { '?' })) };
            if state.chars().count() < 8 {
                return back(format!("error=invalid_state&state={state}"));
            }
            if get("response_type") != "code" {
                return back(format!("error=unsupported_response_type&state={state}"));
            }
            if get("code_challenge_method") != "S256" || get("code_challenge").is_empty() {
                return back(format!("error=invalid_request&state={state}"));
            }
            let asked: Vec<String> = get("scope").split_whitespace().map(str::to_string).collect();
            if asked.iter().any(|a| !client.scopes.contains(a)) {
                return back(format!("error=invalid_scope&state={state}"));
            }
            if user == Consent::Deny {
                return back(format!("error=access_denied&state={state}"));
            }
            let granted: Vec<String> = asked.into_iter().filter(|a| !s.optional_off.contains(a)).collect();
            let code = format!("code_{:016x}", s.next);
            s.next += 1;
            let client_id = client.id.clone();
            s.codes.push(Code { code: code.clone(), client_id, redirect_uri: redirect.clone(), challenge: get("code_challenge"), scope: granted.join(" "), used: false, grant: None });
            back(format!("code={code}&state={state}"))
        })
    }

    /// The access tokens that work now.
    #[must_use]
    pub fn valid_access_tokens(&self) -> Vec<String> {
        self.with(|s| s.grants.iter().filter(|g| g.alive).flat_map(|g| g.access.iter().cloned()).filter(|a| !s.expired.contains(a)).collect())
    }

    /// Whether `token` is an access token that works.
    #[must_use]
    pub fn accepts(&self, token: &str) -> bool {
        self.valid_access_tokens().iter().any(|t| t == token)
    }

    /// The refresh tokens that work now.
    #[must_use]
    pub fn live_refresh_tokens(&self) -> Vec<String> {
        self.with(|s| s.grants.iter().filter(|g| g.alive).filter_map(|g| g.refresh.clone()).collect())
    }

    /// The calls the token endpoint took: `(grant_type, client_id)`.
    #[must_use]
    pub fn token_calls(&self) -> Vec<(String, String)> {
        self.with(|s| s.token_calls.clone())
    }

    /// How many grants the revoke endpoint ended.
    #[must_use]
    pub fn revoked(&self) -> u32 {
        self.with(|s| s.revoked)
    }

    fn error(status: u16, error: &str, description: &str) -> HttpReply {
        json_reply(status, &json!({ "error": error, "error_description": description }))
    }

    fn token(s: &mut State, form: &str) -> HttpReply {
        let get = |name: &str| query_value(form, name).unwrap_or_default();
        let (grant_type, client_id) = (get("grant_type"), get("client_id"));
        s.token_calls.push((grant_type.clone(), client_id.clone()));
        if s.down {
            return HttpReply { status: 503, headers: Vec::new(), body: b"unavailable".to_vec() };
        }
        if !s.clients.iter().any(|c| c.id == client_id) {
            return Self::error(401, "invalid_client", "Client authentication failed.");
        }
        match grant_type.as_str() {
            "authorization_code" => {
                let Some(at) = s.codes.iter().position(|c| c.code == get("code")) else { return Self::error(400, "invalid_grant", "The code is not valid.") };
                if s.codes[at].used {
                    // a code that is used twice ends what the first use made (RFC 6749, 4.1.2)
                    if let Some(grant) = s.codes[at].grant {
                        if let Some(g) = s.grants.iter_mut().find(|g| g.id == grant) {
                            g.alive = false;
                        }
                    }
                    return Self::error(400, "invalid_grant", "The code was used already.");
                }
                s.codes[at].used = true;
                let code = &s.codes[at];
                if code.client_id != client_id || code.redirect_uri != get("redirect_uri") {
                    return Self::error(400, "invalid_grant", "The code was not made for this client or address.");
                }
                if pkce_s256_challenge(&get("code_verifier")) != code.challenge {
                    return Self::error(400, "invalid_grant", "The code verifier does not match.");
                }
                let scope = code.scope.clone();
                let id = s.next;
                s.next += 1;
                let access = format!("cfat_{id:016x}");
                let refresh = s.refresh_tokens.then(|| format!("cfrt_{id:016x}"));
                s.grants.push(Grant { id, client_id: client_id.clone(), scope: scope.clone(), refresh: refresh.clone(), spent: Vec::new(), access: vec![access.clone()], alive: true });
                s.codes[at].grant = Some(id);
                Self::tokens(&access, refresh.as_deref(), s.access_ttl, &scope)
            }
            "refresh_token" => {
                let presented = get("refresh_token");
                let Some(at) = s.grants.iter().position(|g| g.client_id == client_id && (g.refresh.as_deref() == Some(presented.as_str()) || g.spent.contains(&presented))) else {
                    return Self::error(400, "invalid_grant", "The refresh token is not valid.");
                };
                if !s.grants[at].alive {
                    return Self::error(400, "invalid_grant", "The grant has ended.");
                }
                if s.grants[at].refresh.as_deref() != Some(presented.as_str()) {
                    // a token that was replaced: somebody holds a copy, so the whole grant ends
                    s.grants[at].alive = false;
                    return Self::error(400, "invalid_grant", "The refresh token was used already.");
                }
                let id = s.next;
                s.next += 1;
                let access = format!("cfat_{id:016x}");
                let new_refresh = s.rotate.then(|| format!("cfrt_{id:016x}"));
                let (ttl, rotate) = (s.access_ttl, s.rotate);
                let grant = &mut s.grants[at];
                grant.access.push(access.clone());
                if rotate {
                    grant.spent.push(presented);
                    grant.refresh.clone_from(&new_refresh);
                }
                let scope = grant.scope.clone();
                Self::tokens(&access, new_refresh.as_deref(), ttl, &scope)
            }
            _ => Self::error(400, "unsupported_grant_type", "Only the authorization code flow and the refresh token are supported."),
        }
    }

    fn tokens(access: &str, refresh: Option<&str>, ttl: u64, scope: &str) -> HttpReply {
        let mut body = json!({ "access_token": access, "token_type": "bearer", "expires_in": ttl, "scope": scope });
        if let Some(refresh) = refresh {
            body["refresh_token"] = json!(refresh);
        }
        json_reply(200, &body)
    }
}

impl Site for CloudflareOAuthSim {
    fn handle(&self, call: &HttpCall, path: &str, _query: &str) -> HttpReply {
        let form = String::from_utf8_lossy(&call.body).into_owned();
        self.with(|s| match (call.method, path) {
            (Method::Post, "/oauth2/token") => Self::token(s, &form),
            (Method::Post, "/oauth2/revoke") => {
                // RFC 7009: an answer of 200 whether or not the token was known
                let presented = query_value(&form, "token").unwrap_or_default();
                for grant in s.grants.iter_mut().filter(|g| g.alive && (g.refresh.as_deref() == Some(presented.as_str()) || g.access.contains(&presented))) {
                    grant.alive = false;
                    s.revoked += 1;
                }
                json_reply(200, &json!({}))
            }
            (Method::Get, "/oauth2/auth") => json_reply(200, &json!({ "page": "the consent page is played by `consent`" })),
            _ => json_reply(404, &json!({ "error": "not_found" })),
        })
    }
}

#[cfg(test)]
#[path = "cloudflare_oauth_sim_test.rs"]
mod cloudflare_oauth_sim_test;
