//! The proof over DNS (`dns-01`) on the server: what a server keeps to put the text record `_acme-challenge.HOST` in the zone by itself,
//! so that a certificate that is proven over DNS renews without a person. The only way to a wildcard name, and the way for a server
//! whose port 80 the authority does not reach.
//!
//! **The file.** `sites/HOST/acme-dns.txt` (mode 0600, the service user's): the provider and what it needs, a token of the zone at
//! Cloudflare or the command of the person with its variables, and the seconds to wait after the record is written. It holds a secret
//! that can change the zone: the token should be one for this zone with the one permission Zone DNS Edit. It arrives over ssh on the
//! standard input as the account key does, is on every server of the network (each asks by itself when no newer certificate came), is
//! never printed and never logged. `azproxy acme off HOST` deletes it, and so does the proxy itself for a site that was removed
//! ([`forget_removed`]): the folder of such a site is kept in `sites/.removed`, and the token is not.
//!
//! **Cloudflare.** Four kinds of calls and no more: the zone of the host by its name (one question for each name above it until one is a zone), one new text record with the comment [`COMMENT`], the text
//! records at that one name, and the deletion of the record that was made. A record that stands there already with the very same text is
//! another server's of the same network (they have one account, so an authority may give two of them the same proof): it is taken as it
//! is, and that server takes it away. What a proxy that was stopped in the middle left there is deleted by a later one, when it is a
//! proof with the comment and older than [`LEFT_BEHIND`]. No other record is read or changed. The connection has the hybrid groups only ([`crate::acme_serve::connect_real`]).

use std::{path::PathBuf, time::Duration};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azul_storage::{CallLimits, HttpCall, Method, RequestTimeout, Transport};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::{
    acme::{self, CommandHook, DnsHook},
    store::Store,
    strict::{self, Lines},
};

/// The first line of `sites/HOST/acme-dns.txt`.
pub const HEADER: &str = "azproxy-acme-dns 1";
/// The API of Cloudflare: what [`crate::acme_serve::Connect`] is asked for when a record is to be written there.
pub static CLOUDFLARE_API: &str = "https://api.cloudflare.com/client/v4";
/// The comment of the records that azproxy writes (AzWorkspace writes the same).
pub const COMMENT: &str = "azlin";
/// The seconds a record of a proof lives in the caches of resolvers: the least that Cloudflare takes.
pub const RECORD_TTL: u32 = 60;
/// The longest token.
pub const TOKEN_MAX: usize = 4096;
/// The seconds after which a record of a proof is one that nobody waits for any more: an order takes an hour at the most.
pub const LEFT_BEHIND: u64 = 86_400;
/// The length of the text of a proof: SHA-256 in base64url.
const PROOF_LEN: usize = 43;
/// The most seconds one call may take.
const CALL_SECONDS: u64 = 30;

/// The name of the file in the folder of a site.
const FILE: &str = "acme-dns.txt";

/// Who writes the record.
#[derive(Clone)]
pub enum Provider {
    /// Cloudflare, with a token of the zone.
    Cloudflare { token: Zeroizing<String> },
    /// The command of the person, on the computer the proxy runs on.
    Hook { program: PathBuf, vars: Vec<(String, Zeroizing<String>)> },
}

/// What a server needs to write the record.
#[derive(Clone)]
pub struct Config {
    /// The seconds between the record and the authority's look.
    pub wait: u64,
    pub provider: Provider,
}

/// The kind of the provider and never what it holds.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let provider = match self.provider {
            Provider::Cloudflare { .. } => "cloudflare",
            Provider::Hook { .. } => "hook",
        };
        f.debug_struct("Config").field("wait", &self.wait).field("provider", &provider).finish()
    }
}

/// The file of a site.
#[must_use]
pub fn file(site: &Store) -> PathBuf {
    site.root().join(FILE)
}

/// Deletes the token in the folder of every site that was removed (`sites/.removed/HOST-TIME`). The proxy does it when it starts, whether it
/// has HTTPS or not, and at every pass of the renewer. One line for each that was there; one that cannot be deleted is a line only when
/// `failures` is set (at the start), so that a pass every few seconds does not repeat it.
#[must_use]
pub fn forget_removed(proxy: &Store, failures: bool) -> Vec<String> {
    let mut said = Vec::new();
    let removed = std::fs::read_dir(proxy.sites_dir().join(".removed")).into_iter().flatten().flatten();
    // A link is no folder of a site: what it leads to is not ours.
    for folder in removed.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())) {
        let path = folder.path().join(FILE);
        match std::fs::remove_file(&path) {
            Ok(()) => said.push(format!("deleted {}: what changes the zone of a site that was removed", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) if failures => said.push(format!("{} holds what changes a DNS zone and cannot be deleted: {error}", path.display())),
            Err(_) => {}
        }
    }
    said
}

fn broken(why: &str) -> Failure {
    Failure::config("file-line", format!("the DNS settings of the site (acme-dns.txt): {why}"))
}

impl Config {
    /// The token of the zone at Cloudflare from the bytes of the standard input: one line of printable characters with no space.
    ///
    /// # Errors
    ///
    /// A usage failure (64) that never holds the token.
    pub fn cloudflare(bytes: Vec<u8>, wait: u64) -> Result<Config, Failure> {
        let bytes = Zeroizing::new(bytes);
        if bytes.len() > TOKEN_MAX {
            return Err(Failure::usage(format!("--token -: the standard input has more than {TOKEN_MAX} bytes; it holds the token of the zone and nothing else")));
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| Failure::usage("--token -: the standard input is not text"))?.trim();
        if text.is_empty() {
            return Err(Failure::usage("--token -: the standard input is empty: give the file of the token, --token - < FILE"));
        }
        if !text.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(Failure::usage("--token -: the standard input is not one token (one line of letters, digits and signs, no space)"));
        }
        Ok(Config { wait, provider: Provider::Cloudflare { token: Zeroizing::new(text.to_string()) } })
    }

    /// The command of the person for a proxy that runs on this computer.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a path or a variable that the file cannot hold.
    pub fn hook(hook: &CommandHook, wait: u64) -> Result<Config, Failure> {
        let config = Config { wait, provider: Provider::Hook { program: hook.program.clone(), vars: hook.vars.iter().map(|(name, value)| (name.clone(), Zeroizing::new(value.clone()))).collect() } };
        match Config::parse(&config.to_text()) {
            Ok(_) => Ok(config),
            Err(_) => Err(Failure::usage(format!("cert: the path of --dns-hook or a variable of --dns-hook-env is empty, has a line break, or all of them together are over {} bytes", strict::MAX_BYTES))),
        }
    }

    /// The file's text.
    #[must_use]
    pub fn to_text(&self) -> Zeroizing<String> {
        let mut text = Zeroizing::new(format!("{HEADER}\nwait {}\n", self.wait));
        match &self.provider {
            Provider::Cloudflare { token } => {
                text.push_str("provider cloudflare\ntoken ");
                text.push_str(token);
                text.push('\n');
            }
            Provider::Hook { program, vars } => {
                text.push_str("provider hook\nprogram ");
                text.push_str(&program.to_string_lossy());
                text.push('\n');
                for (name, value) in vars {
                    for part in ["var ", name, " ", value, "\n"] {
                        text.push_str(part);
                    }
                }
            }
        }
        text
    }

    /// Whether `other` writes the record the same way: the provider and all it needs, not the seconds that are waited.
    #[must_use]
    pub fn same_writer(&self, other: &Config) -> bool {
        Config { wait: 0, provider: self.provider.clone() }.to_text() == Config { wait: 0, provider: other.provider.clone() }.to_text()
    }

    /// Reads the file's text.
    ///
    /// # Errors
    ///
    /// A config failure (78) for text that is not the file. The words hold no value of it.
    pub fn parse(text: &str) -> Result<Config, Failure> {
        let mut lines = Lines::new("the DNS settings of the site", text, HEADER)?;
        let wait = lines.line("wait")?.parse::<u64>().ok().filter(|wait| *wait <= acme::DNS_WAIT_MAX).ok_or_else(|| broken("the wait is no number of seconds that is allowed"))?;
        let provider = match lines.line("provider")? {
            "cloudflare" => {
                let token = lines.line("token")?;
                if token.len() > TOKEN_MAX || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
                    return Err(broken("the token is not one word of printable characters"));
                }
                Provider::Cloudflare { token: Zeroizing::new(token.to_string()) }
            }
            "hook" => {
                let program = PathBuf::from(lines.line("program")?);
                if !program.is_absolute() {
                    return Err(broken("the program has no full path"));
                }
                let mut vars = Vec::new();
                while let Some(pair) = lines.optional("var")? {
                    let (name, value) = pair.split_once(' ').filter(|(name, value)| !name.is_empty() && !value.is_empty()).ok_or_else(|| broken("a variable has no name or no value"))?;
                    if vars.len() >= acme::HOOK_VARS_MAX {
                        return Err(broken("there are too many variables"));
                    }
                    vars.push((name.to_string(), Zeroizing::new(value.to_string())));
                }
                Provider::Hook { program, vars }
            }
            _ => return Err(broken("the provider is cloudflare or hook")),
        };
        lines.end()?;
        Ok(Config { wait, provider })
    }

    /// # Errors
    ///
    /// A failure for a site that has no such file, one that other users can read, or one that is not the file.
    pub fn load(site: &Store) -> Result<Config, Failure> {
        let path = file(site);
        perm::check_private(&path, "it holds what changes the zone of the host")?;
        let bytes = Zeroizing::new(perm::read_capped(&path, strict::MAX_BYTES as u64)?);
        Config::parse(std::str::from_utf8(&bytes).map_err(|_| broken("it is not text"))?)
    }

    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save(&self, site: &Store) -> Result<(), Failure> {
        perm::write_file(&file(site), self.to_text().as_bytes(), 0o600, true)
    }

    /// The address whose transport [`Config::hook_over`] needs: `None` for the command of the person, which connects by itself.
    #[must_use]
    pub fn api(&self) -> Option<&'static str> {
        matches!(self.provider, Provider::Cloudflare { .. }).then_some(CLOUDFLARE_API)
    }

    /// What puts the record in the zone; `transport` is the one to [`Config::api`], `now` the time in seconds since 1970.
    ///
    /// # Errors
    ///
    /// A failure (1) for a provider that needs a transport and got none.
    pub fn hook_over<'a>(&'a self, transport: Option<&'a dyn Transport>, now: u64) -> Result<Box<dyn DnsHook + 'a>, Failure> {
        match (&self.provider, transport) {
            (Provider::Cloudflare { token }, Some(transport)) => Ok(Box::new(Cloudflare { transport, token, now, made: Vec::new() })),
            (Provider::Cloudflare { .. }, None) => Err(Failure::new(exit::FAILED, "dns-unreachable", "there is no connection to the DNS host")),
            (Provider::Hook { program, vars }, _) => {
                let mut hook = CommandHook::new(program);
                hook.vars = vars.iter().map(|(name, value)| (name.clone(), value.to_string())).collect();
                Ok(Box::new(hook))
            }
        }
    }
}

/// The records of a proof at Cloudflare.
struct Cloudflare<'a> {
    transport: &'a dyn Transport,
    token: &'a str,
    now: u64,
    /// The records that were made here: the host, the text and the identifier.
    made: Vec<(String, String, Option<String>)>,
}

/// The codes of Cloudflare for a record that is there already with the same name and text.
static IDENTICAL: [u64; 2] = [81_057, 81_058];

/// An identifier of Cloudflare as a part of an address: letters and digits only.
fn id_of(value: &Value) -> Option<String> {
    value.get("id").and_then(Value::as_str).filter(|id| !id.is_empty() && id.len() <= 64 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())).map(str::to_string)
}

impl Cloudflare<'_> {
    fn call(&self, method: Method, path: &str, body: Option<&Value>, host: &str) -> Result<Value, Failure> {
        let call = HttpCall {
            method,
            url: format!("{CLOUDFLARE_API}{path}"),
            headers: vec![("Authorization".to_string(), format!("Bearer {}", self.token)), ("Accept".to_string(), "application/json".to_string())],
            body: body.map(|body| body.to_string().into_bytes()).unwrap_or_default(),
            content_type: if body.is_some() { "application/json".to_string() } else { String::new() },
            limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(CALL_SECONDS)), ..CallLimits::json() },
        };
        let reply = self.transport.send(&call).map_err(|_| Failure::new(exit::TRY_LATER, "dns-unreachable", "Cloudflare did not answer"))?;
        let value: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
        if (200..300).contains(&reply.status) && value.get("success").and_then(Value::as_bool) == Some(true) {
            return Ok(value);
        }
        if reply.status == 429 {
            return Err(Failure::new(exit::TRY_LATER, "dns-rate-limited", "Cloudflare asks to wait: too many calls"));
        }
        if matches!(reply.status, 401 | 403) {
            return Err(Failure::new(exit::DENIED, "dns-token-denied", format!("Cloudflare refused the token for the records of {host}: it needs the permission Zone DNS Edit on the zone")));
        }
        let codes = value.get("errors").and_then(Value::as_array).cloned().unwrap_or_default();
        if codes.iter().filter_map(|error| error.get("code")).filter_map(Value::as_u64).any(|code| IDENTICAL.contains(&code)) {
            return Err(Failure::new(exit::FAILED, "dns-identical", "the record is there already"));
        }
        let said = value.get("errors").and_then(|errors| errors.get(0)).and_then(|error| error.get("message")).and_then(Value::as_str).unwrap_or_default().replace(self.token, "...");
        Err(Failure::new(exit::FAILED, "dns-failed", format!("Cloudflare answered {}: {}", reply.status, azlin_sdt::text::plain_words(&said, 160))))
    }

    /// The id of the zone that holds `host`: the zone of the host itself or of the nearest name above it.
    fn zone(&self, host: &str) -> Result<String, Failure> {
        let labels: Vec<&str> = host.split('.').collect();
        for start in 0..labels.len().saturating_sub(1) {
            let name = labels[start..].join(".");
            let found = self.call(Method::Get, &format!("/zones?name={name}"), None, host)?;
            let zones = found.get("result").and_then(Value::as_array).cloned().unwrap_or_default();
            if let Some(id) = zones.iter().find(|zone| zone.get("name").and_then(Value::as_str) == Some(name.as_str())).and_then(id_of) {
                return Ok(id);
            }
        }
        Err(Failure::new(exit::REFUSED, "dns-no-zone", format!("no zone that this token sees at Cloudflare holds {host}")))
    }
}

impl DnsHook for Cloudflare<'_> {
    fn present(&mut self, host: &str, value: &str) -> Result<(), Failure> {
        let zone = self.zone(host)?;
        // The text of the record stands in quotes, as the zone file has it.
        let record = json!({ "type": "TXT", "name": acme::record_name(host), "content": format!("\"{value}\""), "ttl": RECORD_TTL, "comment": COMMENT });
        match self.call(Method::Post, &format!("/zones/{zone}/dns_records"), Some(&record), host) {
            Ok(made) => {
                self.made.push((host.to_string(), value.to_string(), made.get("result").and_then(id_of)));
                Ok(())
            }
            Err(failure) if failure.code == "dns-identical" => Ok(()),
            Err(failure) => Err(failure),
        }
    }

    fn cleanup(&mut self, host: &str, value: &str) -> Result<(), Failure> {
        let zone = self.zone(host)?;
        let name = acme::record_name(host);
        let mine: Vec<Option<String>> = self.made.iter().filter(|(on, text, _)| on == host && text == value).map(|(_, _, id)| id.clone()).collect();
        let found = self.call(Method::Get, &format!("/zones/{zone}/dns_records?type=TXT&name={name}&per_page=100"), None, host)?;
        let records = found.get("result").and_then(Value::as_array).cloned().unwrap_or_default();
        let text = |record: &Value, member: &str| record.get(member).and_then(Value::as_str).unwrap_or_default().to_string();
        for record in &records {
            let Some(id) = id_of(record) else { continue };
            let content = text(record, "content").trim_matches('"').to_string();
            if text(record, "type") != "TXT" || text(record, "name") != name || text(record, "comment") != COMMENT {
                continue;
            }
            // An answer without an identifier is known by its text.
            let made_here = mine.contains(&Some(id.clone())) || (mine.contains(&None) && content == value);
            let proof = content.len() == PROOF_LEN && content.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
            let left = proof && crate::der::rfc3339(&text(record, "created_on")).is_some_and(|made| made.saturating_add(LEFT_BEHIND) < self.now);
            if made_here || left {
                self.call(Method::Delete, &format!("/zones/{zone}/dns_records/{id}"), None, host)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "acme_dns_test.rs"]
mod tests;
