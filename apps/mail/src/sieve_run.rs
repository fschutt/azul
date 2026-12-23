//! The rules on the server: after a Send / Receive the account's rules are put on the server as a Sieve script, so
//! that the server files new mail itself, before any program sees it ([`crate::rules::to_sieve`]).
//!
//! A JMAP server with Sieve takes the script over JMAP; an IMAP server takes it over ManageSieve (RFC 5804, port 4190,
//! STARTTLS first, never a sign-in in the clear). A server with neither is left alone: the rules run on this computer
//! ([`crate::rules_run`]), and nobody is told of an error. A script the server refuses is an error with its reason.
//!
//! Three rules keep the person's own work safe. The script has a name of its own ([`NAME`]); a script that another
//! program or the person has active on the server is never replaced (the rules then run here, and the person is told
//! why); and the script is put again only when the rules changed ([`State`] keeps what was put last), so a Send /
//! Receive that changes nothing does not even connect.

use std::{path::Path, sync::Arc};

use azul_storage::Transport;
use serde::{Deserialize, Serialize};

use crate::{
    account::{Account, AuthKind, Protocol, Secret},
    imap_client,
    jmap_source::JmapSource,
    managesieve::{ManageSieve, SieveError},
    rules::{self, RuleSet},
    store::MailStore,
};

/// The name of the script on the server.
pub const NAME: &str = "azmail";
/// The port of ManageSieve.
pub const PORT: u16 = 4190;
/// The file of what was put last, in the account's mail folder.
pub const STATE_FILE: &str = "sieve-state.json";
const STATE_FORMAT: &str = "azmail.sieve-state";

/// How a script reached the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Jmap,
    ManageSieve,
}

impl Via {
    fn word(self) -> &'static str {
        match self {
            Via::Jmap => "jmap",
            Via::ManageSieve => "managesieve",
        }
    }
}

/// What a pass did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing to do: no rule was ever on, or the server has this script.
    Current,
    /// The server has no Sieve: the rules run here.
    Unavailable,
    /// The script is on the server and active.
    Uploaded(Via),
    /// Another script is active on the server (its name): it is left as it is, and the rules run here.
    Declined(String),
}

/// What was put last: the script, and where.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    format: String,
    /// `jmap`, `managesieve`, `unavailable`, or `declined`.
    #[serde(default)]
    via: String,
    /// The script as it was put (or as it was left, when the server did not take it).
    #[serde(default)]
    script: String,
    /// The name of the script that kept ours from being put (`declined`).
    #[serde(default)]
    other: String,
}

impl State {
    /// The file in `store`; `None` when there is none or it is no file of this AzMail.
    #[must_use]
    pub fn read(store: &MailStore) -> Option<State> {
        let bytes = store.get(STATE_FILE).ok()?;
        let state: State = serde_json::from_slice(&bytes).ok()?;
        (state.format == STATE_FORMAT).then_some(state)
    }

    fn write(&self, store: &MailStore) -> Result<(), String> {
        let file = State {
            format: STATE_FORMAT.to_string(),
            ..self.clone()
        };
        let bytes = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
        store.put(STATE_FILE, &bytes).map_err(|e| e.to_string())
    }
}

/// Whether the server files new mail by `rules` itself: their script was put last, and the server took it.
#[must_use]
pub fn is_on_the_server(store: &MailStore, rules: &RuleSet) -> bool {
    State::read(store).is_some_and(|state| [Via::Jmap, Via::ManageSieve].iter().any(|via| via.word() == state.via) && state.script == rules::to_sieve(rules))
}

/// Where and how to reach the account's server.
pub struct Target<'a> {
    pub account: &'a Account,
    pub secret: &'a Secret,
    /// What TLS trusts (`ImapSource::connect`).
    pub roots: Option<&'a [String]>,
    pub extra_ca: Option<&'a Path>,
    /// The port of ManageSieve ([`PORT`]; a test's server has another).
    pub port: u16,
    /// The HTTP client of JMAP.
    pub transport: Arc<dyn Transport>,
}

/// Whether the account's server can have rules at all: IMAP and JMAP accounts have folders there, POP3 and Azlin
/// accounts have not.
#[must_use]
pub fn applies_to(account: &Account) -> bool {
    !account.is_azlin() && matches!(account.protocol, Protocol::Imap | Protocol::Jmap { .. })
}

/// Puts the account's rules on the server when they changed since the last time.
///
/// # Errors
///
/// The server has Sieve and refused the script or the sign-in, or the state file cannot be written.
pub fn after_sync(target: &Target<'_>, store: &MailStore, rules: &RuleSet) -> Result<Outcome, String> {
    if !applies_to(target.account) {
        return Ok(Outcome::Current);
    }
    let script = rules::to_sieve(rules);
    let state = State::read(store);
    let wanted = match &state {
        Some(state) => state.script != script,
        // Never put: the rules are put when there is something to put.
        None => rules.rules.iter().any(|rule| rule.enabled),
    };
    if !wanted {
        return Ok(Outcome::Current);
    }
    let (outcome, via, other) = match put(target, &script)? {
        Put::Done(via) => (Outcome::Uploaded(via), via.word().to_string(), String::new()),
        Put::Unavailable => (Outcome::Unavailable, String::from("unavailable"), String::new()),
        Put::Declined(name) => (Outcome::Declined(name.clone()), String::from("declined"), name),
    };
    State {
        format: String::new(),
        via,
        script,
        other,
    }
    .write(store)?;
    Ok(outcome)
}

enum Put {
    Done(Via),
    Unavailable,
    Declined(String),
}

/// The script on the server by the way the account's kind has.
fn put(target: &Target<'_>, script: &str) -> Result<Put, String> {
    if matches!(target.account.protocol, Protocol::Jmap { .. }) {
        if let Some(done) = put_jmap(target, script)? {
            return Ok(done);
        }
    }
    put_managesieve(target, script)
}

/// Over JMAP: `None` when the server has no Sieve over JMAP.
fn put_jmap(target: &Target<'_>, script: &str) -> Result<Option<Put>, String> {
    let client = JmapSource::connect_client(target.account, target.secret, target.transport.clone()).map_err(|e| e.to_string())?;
    if client.session.sieve_account.is_none() {
        return Ok(None);
    }
    let scripts = client.sieve_scripts().map_err(|e| e.to_string())?;
    if let Some(other) = scripts.iter().find(|s| s.active && s.name != NAME) {
        return Ok(Some(Put::Declined(other.name.clone())));
    }
    client.put_sieve_script(NAME, script).map_err(|e| e.to_string())?;
    Ok(Some(Put::Done(Via::Jmap)))
}

fn sieve_text(e: SieveError) -> String {
    e.to_string()
}

/// A ManageSieve connection over TLS.
pub type Session = ManageSieve<rustls::StreamOwned<rustls::ClientConnection, std::net::TcpStream>>;

/// A ManageSieve connection that is encrypted and signed in. `None`: the server has no ManageSieve to offer (nothing
/// listens, it does not offer STARTTLS, or it offers no way of signing in that AzMail knows).
///
/// # Errors
///
/// The server refused the encryption or the sign-in.
pub fn managesieve_session(target: &Target<'_>) -> Result<Option<Session>, String> {
    let host = target
        .account
        .imap
        .host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']');
    // Nothing listens: the server has no ManageSieve.
    let Ok(tcp) = imap_client::connect_tcp(host, target.port) else {
        return Ok(None);
    };
    let mut plain = ManageSieve::new(tcp);
    let Ok(capabilities) = plain.greeting() else {
        return Ok(None);
    };
    // The sign-in never goes over a connection that is not encrypted.
    if !capabilities.starttls {
        return Ok(None);
    }
    plain.starttls().map_err(sieve_text)?;
    let tcp = plain.into_inner().map_err(sieve_text)?;
    let tls = imap_client::tls_stream(host, tcp, target.roots, target.extra_ca).map_err(|e| e.to_string())?;
    let mut sieve = ManageSieve::new(tls);
    // The server tells what it offers again, now that the connection is encrypted (RFC 5804 section 2.2).
    let capabilities = sieve.greeting().map_err(sieve_text)?;
    let user = target.account.username.as_str();
    let signed_in = match target.account.auth {
        AuthKind::Xoauth2 if capabilities.sasl.iter().any(|m| m == "XOAUTH2") => {
            sieve.authenticate_xoauth2(user, &crate::oauth::access_token(target.secret.expose()))
        }
        AuthKind::Password if capabilities.sasl.iter().any(|m| m == "PLAIN") => {
            sieve.authenticate_plain(user, target.secret.expose())
        }
        // A server that offers neither way of signing in cannot be asked.
        _ => return Ok(None),
    };
    signed_in.map_err(sieve_text)?;
    Ok(Some(sieve))
}

/// Over ManageSieve, where the server listens for it and offers STARTTLS.
fn put_managesieve(target: &Target<'_>, script: &str) -> Result<Put, String> {
    let Some(mut sieve) = managesieve_session(target)? else {
        return Ok(Put::Unavailable);
    };
    let result = put_signed_in(&mut sieve, script);
    sieve.logout();
    result
}

/// The script over a connection that is signed in: not over another script that is active, checked by the server
/// before it is kept, then made the active one.
fn put_signed_in<S: std::io::Read + std::io::Write>(sieve: &mut ManageSieve<S>, script: &str) -> Result<Put, String> {
    let scripts = sieve.list().map_err(sieve_text)?;
    if let Some((other, _)) = scripts.iter().find(|(name, active)| *active && name != NAME) {
        return Ok(Put::Declined(other.clone()));
    }
    sieve.check(script).map_err(sieve_text)?;
    sieve.put(NAME, script).map_err(sieve_text)?;
    sieve.set_active(NAME).map_err(sieve_text)?;
    Ok(Put::Done(Via::ManageSieve))
}

#[cfg(test)]
#[path = "sieve_run_test.rs"]
mod sieve_run_test;
