//! The identity provider of the owner: OpenID Connect, the authorization code flow with PKCE. The browser goes to the provider with a
//! state, a nonce and the challenge of a verifier; it comes back with a code; the proxy trades the code for an ID token and checks it
//! ([`azlin_idtoken`]). The three secrets of a sign-in are sealed in a cookie of that browser, so a code that another browser got, or that
//! an attacker started, is worth nothing here.
//!
//! The addresses of the provider come from its discovery document, whose issuer must be the one that the owner entered, letter by letter. A document
//! that somebody else has written over must not make this server call a service of its own network: an inner address counts only when the owner entered
//! an inner issuer. A name that leads inside by its DNS record gains nothing, because the machine there has no certificate for it.

use std::{
    net::IpAddr,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use azdrive_cli::transport::UreqTransport;
use azlin_idtoken::{IdToken, IdTokenError, KeySet};
use azul_crypto::compat::pkce_s256_challenge;
use azul_storage::{CallLimits, ExpectedBody, HttpCall, Method, RequestTimeout, Transport};
use serde_json::{Map, Value};

use super::{
    access::{web_address, Idp, Member},
    people::MAX_CLAIM_BYTES,
};
use crate::{line::reach::is_public, sites::is_near_name};

/// How long the addresses and the keys of a provider are kept.
const KEEP_SECONDS: u64 = 3_600;
/// How soon the keys are asked for again when a token names one that is not in the set.
const AGAIN_SECONDS: u64 = 60;
/// The seconds one call to the provider may take.
const CALL_SECONDS: u64 = 15;
/// The most bytes of an answer of the provider.
const MOST_BYTES: u64 = 512 * 1024;

/// The addresses of a provider.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Addresses {
    authorize: String,
    token: String,
    keys: String,
}

#[derive(Clone)]
struct Held {
    at: u64,
    addresses: Addresses,
    keys: KeySet,
}

/// What a sign-in remembers in the browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flow {
    pub state: String,
    pub nonce: String,
    pub verifier: String,
}

/// The provider of a site with what is known of it.
#[derive(Default)]
pub struct Provider {
    held: Mutex<Option<Held>>,
}

/// The way out to a provider: every host with a post-quantum key exchange, and a classical one for the hosts that the owner allowed.
///
/// # Errors
///
/// A sentence for an address with no host.
pub fn transport(idp: &Idp, now: u64) -> Result<Box<dyn Transport>, String> {
    if !idp.classical {
        return Ok(Box::new(UreqTransport::new()));
    }
    UreqTransport::for_acme(&idp.issuer, now).map(|transport| Box::new(transport) as Box<dyn Transport>)
}

fn call(method: Method, url: &str, headers: Vec<(String, String)>, body: Vec<u8>, content_type: &str) -> HttpCall {
    HttpCall { method, url: url.to_string(), headers, body, content_type: content_type.to_string(), limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(CALL_SECONDS)), answer: ExpectedBody::Json { max: MOST_BYTES } } }
}

fn get(out: &dyn Transport, url: &str) -> Result<Vec<u8>, String> {
    let reply = out.send(&call(Method::Get, url, vec![("Accept".to_string(), "application/json".to_string())], Vec::new(), ""))?;
    if reply.status != 200 {
        return Err(format!("{url} answered {}", reply.status));
    }
    Ok(reply.body)
}

/// Percent encoding for a value in a query or a form.
#[must_use]
pub fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(name, value)| format!("{name}={}", encoded(value))).collect::<Vec<_>>().join("&")
}

impl Provider {
    fn fetch(idp: &Idp, out: &dyn Transport, now: u64) -> Result<Held, String> {
        let document: Value = serde_json::from_slice(&get(out, &format!("{}/.well-known/openid-configuration", idp.issuer.trim_end_matches('/')))?).map_err(|_| "the discovery document is no JSON".to_string())?;
        if document.get("issuer").and_then(Value::as_str) != Some(idp.issuer.as_str()) {
            return Err("the issuer in the discovery document is not the one in the settings".to_string());
        }
        let address = |name: &str| document.get(name).and_then(Value::as_str).filter(|address| address.len() <= 1_000 && web_address_with_query(address)).map(str::to_string).ok_or_else(|| format!("the discovery document has no {name}"));
        let address = |name: &str| address(name).and_then(|found| match (leads(&idp.issuer), leads(&found)) {
            (Leads::Outside, Leads::Inside) => Err(format!("the discovery document names an address in the network of this server as its {name}")),
            (Leads::Outside, Leads::Outside) | (Leads::Inside, _) => Ok(found),
        });
        let addresses = Addresses { authorize: address("authorization_endpoint")?, token: address("token_endpoint")?, keys: address("jwks_uri")? };
        let keys = KeySet::parse(&get(out, &addresses.keys)?).map_err(|error| error.to_string())?;
        Ok(Held { at: now, addresses, keys })
    }

    /// Whether the provider answers with its addresses and its keys.
    ///
    /// # Errors
    ///
    /// What was wrong.
    pub fn probe(idp: &Idp, out: &dyn Transport, now: u64) -> Result<(), String> {
        Provider::fetch(idp, out, now).map(|_| ())
    }

    fn held(&self, idp: &Idp, out: &dyn Transport, now: u64, newest: u64) -> Result<Held, String> {
        let known = self.held.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(held) = known.as_ref().filter(|held| now < held.at.saturating_add(newest)) {
            return Ok(held.clone());
        }
        // The call is made without the lock: a provider that is slow holds up its own sign-ins only.
        match Provider::fetch(idp, out, now) {
            Ok(fresh) => {
                *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Some(fresh.clone());
                Ok(fresh)
            }
            // A provider that is away for a moment does not stop a sign-in with keys that are a few hours old.
            Err(why) => known.filter(|held| now < held.at.saturating_add(24 * KEEP_SECONDS)).ok_or(why),
        }
    }

    /// The address at the provider that the browser is sent to.
    ///
    /// # Errors
    ///
    /// What the provider answered, for the log.
    pub fn start(&self, idp: &Idp, out: &dyn Transport, redirect: &str, flow: &Flow, now: u64) -> Result<String, String> {
        let held = self.held(idp, out, now, KEEP_SECONDS)?;
        let query = form(&[
            ("response_type", "code"),
            ("client_id", &idp.client_id),
            ("redirect_uri", redirect),
            ("scope", &idp.scopes),
            ("state", &flow.state),
            ("nonce", &flow.nonce),
            ("code_challenge", &pkce_s256_challenge(&flow.verifier)),
            ("code_challenge_method", "S256"),
        ]);
        let join = if held.addresses.authorize.contains('?') { '&' } else { '?' };
        Ok(format!("{}{join}{query}", held.addresses.authorize))
    }

    /// Trades the code for the ID token and checks it.
    ///
    /// # Errors
    ///
    /// What was wrong, for the log.
    pub fn finish(&self, idp: &Idp, out: &dyn Transport, redirect: &str, flow: &Flow, code: &str, now: u64) -> Result<IdToken, String> {
        let held = self.held(idp, out, now, KEEP_SECONDS)?;
        let mut pairs = vec![("grant_type", "authorization_code"), ("code", code), ("redirect_uri", redirect), ("code_verifier", flow.verifier.as_str())];
        let mut headers = vec![("Accept".to_string(), "application/json".to_string())];
        match &idp.client_secret {
            // RFC 6749, 2.3.1: both parts are form-encoded before they are joined.
            Some(secret) => headers.push(("Authorization".to_string(), format!("Basic {}", azlin_sdt::text::base64_std(format!("{}:{}", encoded(&idp.client_id), encoded(secret)).as_bytes())))),
            None => pairs.push(("client_id", &idp.client_id)),
        }
        let reply = out.send(&call(Method::Post, &held.addresses.token, headers, form(&pairs).into_bytes(), "application/x-www-form-urlencoded"))?;
        let answer: Value = serde_json::from_slice(&reply.body).map_err(|_| format!("the provider answered {} to the code, and no JSON", reply.status))?;
        if reply.status != 200 {
            let word = answer.get("error").and_then(Value::as_str).unwrap_or("no reason");
            return Err(format!("the provider refused the code: {}", azlin_sdt::text::plain_words(word, 80)));
        }
        let token = answer.get("id_token").and_then(Value::as_str).ok_or("the provider gave no ID token")?;
        let expected = azlin_idtoken::Expected { issuer: &idp.issuer, audience: &idp.client_id, nonce: &flow.nonce, now };
        match azlin_idtoken::verify(token, &held.keys, &expected) {
            // The provider may have changed its keys since they were read.
            Err(IdTokenError::UnknownKey) => azlin_idtoken::verify(token, &self.held(idp, out, now, AGAIN_SECONDS)?.keys, &expected),
            other => other,
        }
        .map_err(|error| error.to_string())
    }
}

/// Where an address leads, as far as its text says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leads {
    /// To this computer or its network: `http://127.0.0.1:9000`, `https://192.168.1.5/keys`, `https://box.lan`.
    Inside,
    Outside,
}

fn leads(address: &str) -> Leads {
    let authority = address.split_once("://").map_or(address, |(_, rest)| rest).split(['/', '?']).next().unwrap_or("");
    let host = match authority.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    // `127.1`, `0x7f.0.0.1` and `2130706433` are addresses too for the system that is asked: no name of the internet ends in a number.
    let is_number = |label: &str| label.starts_with("0x") || (!label.is_empty() && label.bytes().all(|byte| byte.is_ascii_digit()));
    let inside = match host.parse::<IpAddr>() {
        Ok(ip) => !is_public(ip),
        Err(_) => is_near_name(&host) || host.rsplit('.').next().is_some_and(is_number),
    };
    if inside { Leads::Inside } else { Leads::Outside }
}

/// An address of the discovery document: it may have a query.
fn web_address_with_query(address: &str) -> bool {
    let (plain, query) = address.split_once('?').unwrap_or((address, ""));
    web_address(plain) && query.bytes().all(|b| b.is_ascii_graphic() && !b"#\\\"<>".contains(&b))
}

/// Whether the claim `value` is `wanted` or a list that holds it.
fn holds(value: &Value, wanted: &str) -> bool {
    match value {
        Value::String(text) => text == wanted,
        Value::Bool(flag) => flag.to_string() == wanted,
        Value::Number(number) => number.to_string() == wanted,
        Value::Array(list) => list.iter().any(|item| !item.is_array() && holds(item, wanted)),
        _ => false,
    }
}

/// The claims of a token as the settings map them: `CLAIM` is its value (a list is joined with commas), `CLAIM=VALUE` is 1 when the claim
/// is or holds the value. A claim that is not there, or too long, is left out, and so is a mail address that the provider does not call
/// verified, unless the owner says that every address of this provider is ([`Idp::trust_email`]).
#[must_use]
pub fn mapped(idp: &Idp, given: &Map<String, Value>) -> Map<String, Value> {
    let mut claims = Map::new();
    let vouched = idp.trust_email || given.get("email_verified").is_some_and(|value| holds(value, "true"));
    for (name, from) in &idp.claims {
        // An address that nobody checked may be the one of another person: whoever types it at the provider would be that person here.
        if from.split('=').next() == Some("email") && !vouched {
            continue;
        }
        if let Some((claim, wanted)) = from.split_once('=') {
            if given.get(claim).is_some_and(|value| holds(value, wanted)) {
                claims.insert(name.clone(), Value::from(1));
            }
            continue;
        }
        let value = match given.get(from) {
            Some(Value::String(text)) => Some(text.clone()),
            Some(Value::Array(list)) => Some(list.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(",")),
            Some(Value::Number(number)) if number.is_i64() => {
                claims.insert(name.clone(), Value::Number(number.clone()));
                None
            }
            Some(Value::Bool(flag)) => Some(u8::from(*flag).to_string()),
            _ => None,
        };
        if let Some(text) = value.filter(|text| !text.is_empty() && text.len() <= MAX_CLAIM_BYTES) {
            claims.insert(name.clone(), Value::String(text));
        }
    }
    claims
}

/// The person of the team list whose address the provider has verified. An address that the provider does not call verified names nobody,
/// unless the owner says that every address of this provider is.
#[must_use]
pub fn member<'a>(idp: &Idp, team: &'a [Member], given: &Map<String, Value>) -> Option<&'a Member> {
    let verified = idp.trust_email || given.get("email_verified").is_some_and(|value| holds(value, "true"));
    let email = given.get("email").and_then(Value::as_str).filter(|_| verified)?.to_ascii_lowercase();
    team.iter().find(|member| member.email == email)
}

#[cfg(test)]
#[path = "idp_test.rs"]
mod tests;
