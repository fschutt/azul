//! `azctl cert setup`: the steps of the nodes' own certificates that only the operator can take,
//! as a checklist to run once and again after adding a node. It makes or reads the ACME account
//! (the keychain's `<env>/acme-account`), stores its key in the secrets repo for the token Worker
//! (`token-server.acme_account_key`), and then prints and checks the DNS records:
//!
//! - CAA `issue` and `issuewild` on every domain naming our account (RFC 8657 `accounturi`), so a
//!   stolen challenge-zone token alone gets no certificate from another account;
//! - per name a CNAME `_acme-challenge.<name>` into the challenge zone, where the Worker writes the
//!   TXT records with a token that can edit nothing else.
//!
//! Nothing in DNS is changed from here: each record is looked up over DNS over HTTPS, and the
//! renewal is switched on (the signed node_config `tls_domains`) only with `--enable` once every
//! check passed. `azctl lb sync` creates the challenge CNAMEs (in the main zone, and in the
//! failover domain's zone at its DNS provider); the CAA records are entered by hand.

use serde::{Deserialize, Serialize};

use azlin_proto::acme::node::{node_names, TLS_DOMAINS_KEY};
use azlin_proto::acme::{caa_value, delegated_name};

use super::config::CtlConfig;
use super::control::Ctl;

/// The resolver the checks ask by default (Cloudflare's DNS over HTTPS, JSON).
pub const DOH: &str = "https://cloudflare-dns.com/dns-query";

/// What a record is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordKind {
    Caa,
    Cname,
}

/// One DNS record the setup wants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub kind: RecordKind,
    /// The owner name, no trailing dot.
    pub name: String,
    /// CAA: `0 issue "..."`; CNAME: the target, no trailing dot.
    pub value: String,
}

impl Record {
    /// The record as a zone file line, what the operator enters at the DNS provider.
    pub fn zone_line(&self) -> String {
        match self.kind {
            RecordKind::Caa => format!("{}. 300 IN CAA {}", self.name, self.value),
            RecordKind::Cname => format!("{}. 300 IN CNAME {}.", self.name, self.value),
        }
    }
}

/// The records for `domains` and the nodes' `names`: CAA on each domain for the account
/// `account_url`, a challenge CNAME per name into `zone` (each name once).
pub fn expected_records(
    domains: &[String],
    names: &[String],
    zone: &str,
    account_url: &str,
) -> Vec<Record> {
    let mut out = Vec::new();
    let value = caa_value(account_url);
    for d in domains {
        for tag in ["issue", "issuewild"] {
            out.push(Record {
                kind: RecordKind::Caa,
                name: d.clone(),
                value: format!("0 {tag} \"{value}\""),
            });
        }
    }
    let mut seen: Vec<String> = Vec::new();
    for n in names {
        let n = n.trim_end_matches('.').to_ascii_lowercase();
        if seen.contains(&n) {
            continue;
        }
        out.push(Record {
            kind: RecordKind::Cname,
            name: format!("_acme-challenge.{n}"),
            value: delegated_name(&n, zone),
        });
        seen.push(n);
    }
    out
}

/// A CAA answer as `(flags, tag, value)`: presentation form (`0 issue "letsencrypt.org"`) or the
/// RFC 3597 form some resolvers answer with (`\# 22 00 05 6973...`).
pub fn caa_of(data: &str) -> Option<(u8, String, String)> {
    let data = data.trim();
    if let Some(rest) = data.strip_prefix("\\#") {
        let mut parts = rest.split_whitespace();
        let len: usize = parts.next()?.parse().ok()?;
        let hex: String = parts.collect();
        let bytes = azlin_proto::hex_decode(&hex)?;
        if bytes.len() != len {
            return None;
        }
        let flags = *bytes.first()?;
        let tag_len = usize::from(*bytes.get(1)?);
        let tag = std::str::from_utf8(bytes.get(2..2 + tag_len)?).ok()?;
        let value = std::str::from_utf8(bytes.get(2 + tag_len..)?).ok()?;
        return Some((flags, tag.to_ascii_lowercase(), value.to_string()));
    }
    let mut parts = data.splitn(3, ' ');
    let flags: u8 = parts.next()?.parse().ok()?;
    let tag = parts.next()?.to_ascii_lowercase();
    let value = parts.next()?.trim();
    let value = value.strip_prefix('"')?.strip_suffix('"')?;
    Some((flags, tag, value.to_string()))
}

/// Whether DNS answered `record` itself among `answers` - and, for a CAA record, nothing else
/// that lets another issuer in ([`other_issuers`]): under CAA every `issue` record authorises
/// its CA, so ours beside `0 issue "letsencrypt.org"` (any account) or another CA's is no lock.
pub fn present(record: &Record, answers: &[String]) -> bool {
    let norm = |s: &str| s.trim().trim_end_matches('.').to_ascii_lowercase();
    match record.kind {
        RecordKind::Cname => answers.iter().any(|a| norm(a) == norm(&record.value)),
        RecordKind::Caa => {
            let Some(want) = caa_of(&record.value) else {
                return false;
            };
            let ours = answers
                .iter()
                .filter_map(|a| caa_of(a))
                .any(|(f, t, v)| f == want.0 && t == want.1 && squash(&v) == squash(&want.2));
            ours && other_issuers(record, answers).is_empty()
        }
    }
}

/// A CAA value with its whitespace runs made one space.
fn squash(v: &str) -> String {
    v.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The CAA answers beside `record` (ours) that authorise someone else for the same tag (`issue`
/// or `issuewild`): another CA, or Let's Encrypt without our `accounturi` (any account). An
/// empty issuer (`0 issue ";"`) authorises nobody and is not one (TESTREVIEW27
/// cert_setup_tests.rs:64).
pub fn other_issuers(record: &Record, answers: &[String]) -> Vec<String> {
    if record.kind != RecordKind::Caa {
        return Vec::new();
    }
    let Some((_, tag, value)) = caa_of(&record.value) else {
        return Vec::new();
    };
    answers
        .iter()
        .filter(|a| match caa_of(a) {
            Some((_, t, v)) => {
                let issuer = v.split(';').next().unwrap_or("").trim();
                t == tag && !issuer.is_empty() && squash(&v) != squash(&value)
            }
            None => false,
        })
        .cloned()
        .collect()
}

/// One record and what DNS said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub record: Record,
    pub ok: bool,
    /// The answers of that type at that name.
    pub seen: Vec<String>,
}

/// `cert setup`'s result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupDoc {
    pub env: String,
    pub directory: String,
    /// What CAA `accounturi` names.
    pub account_url: String,
    pub zone: String,
    /// Where the records were looked up.
    pub resolver: String,
    pub domains: Vec<String>,
    /// The token Worker's secrets in `<env>/token-server.yaml`: `(key, set)`.
    pub secrets: Vec<(String, bool)>,
    pub checks: Vec<Check>,
    /// Every record and every secret is there.
    pub all_ok: bool,
    /// The renewal is on (`tls_domains` set by this run or before).
    pub enabled: bool,
}

/// Whether every record DNS answered is ours alone and every secret is set: what `--enable` waits
/// for.
pub fn all_in_place(checks: &[Check], secrets: &[(String, bool)]) -> bool {
    checks.iter().all(|c| c.ok) && secrets.iter().all(|(_, s)| *s)
}

/// Whether this run writes `tls_domains`: asked to (`--enable`), everything in place, not on
/// already, and not a dry run (TESTREVIEW27 cert_setup_tests.rs:92).
pub fn switches_on(enable: bool, all_ok: bool, enabled: bool, dry_run: bool) -> bool {
    enable && all_ok && !enabled && !dry_run
}

/// The `tls_domains` value for `domains`.
pub fn enable_value(domains: &[String]) -> String {
    domains.join(",")
}

pub fn setup_text(d: &SetupDoc) -> String {
    let mut out = format!(
        "ACME account   {}\n               at {}\n",
        d.account_url, d.directory
    );
    for (key, set) in &d.secrets {
        let what = if *set {
            "set".to_string()
        } else {
            format!(
                "MISSING: `azctl secrets set {}/token-server.{key} <value>`",
                d.env
            )
        };
        out.push_str(&format!("secret         token-server.{key}: {what}\n"));
    }
    out.push_str(&format!(
        "DNS            checked at {} (challenge zone {})\n",
        d.resolver, d.zone
    ));
    for c in &d.checks {
        let state = if c.ok { "ok     " } else { "MISSING" };
        out.push_str(&format!("  {state}  {}\n", c.record.zone_line()));
        let others = other_issuers(&c.record, &c.seen);
        if !others.is_empty() {
            out.push_str(&format!(
                "           another issuer is allowed too, remove: {}\n",
                others.join(" | ")
            ));
        }
        if !c.ok && !c.seen.is_empty() {
            out.push_str(&format!("           answered: {}\n", c.seen.join(" | ")));
        }
    }
    if d.enabled {
        out.push_str(&format!(
            "renewal        on: {TLS_DOMAINS_KEY} = {}; then `azctl secrets push token-server --env {}`\n",
            enable_value(&d.domains),
            d.env
        ));
    } else if d.all_ok {
        out.push_str("renewal        off: everything is in place, switch it on with `azctl cert setup --enable`\n");
    } else {
        out.push_str("renewal        off: create what is MISSING (`azctl lb sync` makes the challenge CNAMEs), then run `azctl cert setup --enable` again\n");
    }
    out
}

/// What `cert setup` was given.
#[derive(Debug, Clone, Default)]
pub struct SetupOpts {
    /// The DNS-over-HTTPS resolver (default [`DOH`]; the local stack's mock).
    pub resolver: Option<String>,
    /// The ACME directory (default Let's Encrypt's).
    pub directory: Option<String>,
    /// The challenge zone's name (default: the token Worker's `CHALLENGE_ZONE` for the env).
    pub zone: Option<String>,
    /// Switch the renewal on once every check passed.
    pub enable: bool,
    pub dry_run: bool,
}

/// The token Worker's `CHALLENGE_ZONE` for `env` in its wrangler.toml, if set.
fn worker_zone(env: &str) -> Option<String> {
    let path = super::build::iso_dir()
        .ok()?
        .join("azworker")
        .join("token")
        .join("wrangler.toml");
    let doc: toml::Table = toml::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let vars = doc
        .get("env")
        .and_then(|e| e.get(env))
        .and_then(|e| e.get("vars"))
        .or_else(|| doc.get("vars"))?;
    vars.get("CHALLENGE_ZONE")
        .and_then(|v| v.as_str())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// The answers of type `rtype` (`CNAME`, `CAA`) at `name` from the DoH resolver.
async fn doh(
    http: &reqwest::Client,
    resolver: &str,
    name: &str,
    rtype: &str,
) -> anyhow::Result<Vec<String>> {
    let code = match rtype {
        "CNAME" => 5,
        _ => 257,
    };
    let v: serde_json::Value = azinit::util::http::json_capped(
        http.get(resolver)
            .query(&[("name", name), ("type", rtype)])
            .header("accept", "application/dns-json")
            .send()
            .await?
            .error_for_status()?,
        azinit::util::http::ANSWER_MAX,
    )
    .await?;
    Ok(super::net::doh_answers(&v, code))
}

/// `azctl cert setup` (module docs).
pub async fn setup(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    o: SetupOpts,
) -> anyhow::Result<SetupDoc> {
    let zone = o.zone.clone().or_else(|| worker_zone(env)).ok_or_else(|| {
        super::out::err(
            super::out::NOT_CONFIGURED,
            "no challenge zone: `--challenge-zone <zone>` (and CHALLENGE_ZONE, CHALLENGE_ZONE_ID in iso/azworker/token/wrangler.toml)",
        )
    })?;
    let directory = o
        .directory
        .clone()
        .unwrap_or_else(|| azlin_proto::acme::LETS_ENCRYPT.to_string());
    let resolver = o.resolver.clone().unwrap_or_else(|| DOH.to_string());
    // the domains: the environment's, and the failover domain once it is on. A read that fails
    // stops the run: `--enable` writes the nodes' `tls_domains` from what is read here, and a
    // failover domain or a block left out of it ages its certificate out unrenewed (C2-20)
    let mut domains = vec![cfg.domain(env)];
    let failover = ctl
        .client
        .query(
            "select value from node_config where key = ?",
            azlin_proto::args![azlin_proto::control::FAILOVER_DOMAIN_KEY],
        )
        .await?
        .first()
        .map(|r| r.str("value"))
        .map(|v| v.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|v| azlin_proto::control::valid_domain(v));
    domains.extend(failover);
    // every node's names, as the nodes and the token server compute them
    let blocks = ctl.blocks().await?;
    let mut names = Vec::new();
    for n in ctl.nodes(None).await? {
        let block = blocks
            .iter()
            .find(|b| b.id == n.block_id)
            .map(|b| b.name.as_str());
        names.extend(node_names(&n.name, block, &domains));
    }
    // the account, and its key where the token Worker gets it from
    let key = super::cert::account(env)?;
    let http = super::testing::http_client();
    let live = super::acme::ca_http(&directory)?;
    let account_url = azlin_proto::acme::order::account_url(&live, &key, &directory)
        .await
        .map_err(|e| anyhow::anyhow!("the ACME account at {directory}: {e}"))?;
    let key_b64 = azlin_proto::b64(key.pkcs8());
    let stored = super::secrets::provider(cfg, env, "token-server", "acme_account_key");
    let mut key_set = stored.as_deref() == Some(key_b64.as_str());
    if !key_set && !o.dry_run && !super::env::Env::of(env).is_dev() {
        let path = format!("{env}/token-server.acme_account_key");
        match super::secrets::set(cfg, &path, &key_b64) {
            Ok(()) => {
                say!("stored the ACME account key as {path}");
                key_set = true;
            }
            Err(e) => say!("the ACME account key was not stored as {path}: {e:#}"),
        }
    }
    // the dev environment hands its secrets over itself
    if super::env::Env::of(env).is_dev() {
        key_set = true;
    }
    let token_set = super::env::Env::of(env).is_dev()
        || super::secrets::provider(cfg, env, "token-server", "challenge_zone_token")
            .is_some_and(|t| !t.trim().is_empty());
    let secrets = vec![
        ("acme_account_key".to_string(), key_set),
        ("challenge_zone_token".to_string(), token_set),
    ];
    let mut checks = Vec::new();
    for record in expected_records(&domains, &names, &zone, &account_url) {
        let rtype = match record.kind {
            RecordKind::Caa => "CAA",
            RecordKind::Cname => "CNAME",
        };
        let seen = match doh(&http, &resolver, &record.name, rtype).await {
            Ok(a) => a,
            Err(e) => vec![format!("(no answer: {e})")],
        };
        let ok = present(&record, &seen);
        checks.push(Check { record, ok, seen });
    }
    let all_ok = all_in_place(&checks, &secrets);
    let current = ctl
        .client
        .query(
            "select value from node_config where key = ?",
            azlin_proto::args![TLS_DOMAINS_KEY],
        )
        .await?
        .first()
        .map(|r| r.str("value"));
    let want = enable_value(&domains);
    let mut enabled = current.as_deref() == Some(want.as_str());
    if switches_on(o.enable, all_ok, enabled, o.dry_run) {
        ctl.node_config_set(TLS_DOMAINS_KEY, &want).await?;
        enabled = true;
    }
    Ok(SetupDoc {
        env: env.to_string(),
        directory,
        account_url,
        zone,
        resolver,
        domains,
        secrets,
        checks,
        all_ok,
        enabled,
    })
}

#[cfg(test)]
#[path = "cert_setup_tests.rs"]
mod tests;
