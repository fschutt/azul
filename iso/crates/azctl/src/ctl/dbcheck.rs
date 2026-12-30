//! `azctl db check-scope` (ARCH29 9.12.3, 4PD-6; planning/architecture.md 4.1, the launch gate): the one check that a token of one database of the control
//! plane's set is refused on the others, and the one question the owner's check asks (9.12.6).
//!
//! The databases of the set are `ctl` (the environment's Turso URL and token, as ever), `ops`, `accounts` and `biz`, and each of the other four that `azctl db move`
//! gave an address of its own ([`moved`]), each a provider of a database type
//! (`turso-database`, `sqld-database`: the `database` field says which, `url` where it is, `token` AzCtl's own full-access token of it in the secrets repo).
//! A database with no provider is `ctl`'s own (the logical split: all four descriptors may name one physical database), and a set like that is never `ALL GOOD`: the
//! verdict says `NOT SPLIT` ([`azlin_proto::dbs::Verdict::line`]). [`azlin_proto::dbs::check_scope`] does the probing; this module reads the environment, adds the
//! tokens other roles hold (the token server's, the watcher's, the node-shaped and export-shaped ones the Platform API mints) and says the result.

use std::collections::BTreeMap;

use azlin_proto::dbs::{self, Moved, Place, Probe, Subject, Target, Verdict};
use azlin_proto::hrana::HttpPost;
use azlin_proto::q::Db;
use azlin_proto::Secret;

use super::config::CtlConfig;
use super::providers::configured;
use super::providers::schema::Capability;

/// The databases that every environment has at an address of their own, in the order of the check. The others lie beside `ctl`.
pub const SET: [Db; 4] = [Db::Ctl, Db::Ops, Db::Accounts, Db::Biz];

/// One database of the set as the environment describes it.
pub struct Descriptor {
    pub db: Db,
    pub url: String,
    /// AzCtl's own token of it, when one is stored.
    pub token: Option<Secret<String>>,
    /// Whether the environment has a provider for it. A database that has none is `ctl`'s: not a database of its own to check.
    pub described: bool,
}

impl std::fmt::Debug for Descriptor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Descriptor")
            .field("db", &self.db)
            .field("url", &self.url)
            .field("token", &self.token.as_ref().map(|_| "(stored)"))
            .field("described", &self.described)
            .finish()
    }
}

/// The databases of the set in `env`: `ctl` from the environment's Turso URL and token, the others from their providers of a database type. One that lies beside
/// `ctl` and has no provider is not in the list: it has no address and no token of its own to check.
///
/// # Errors
/// No Turso URL for the environment, or a database provider without a `url`.
pub fn descriptors(cfg: &CtlConfig, env: &str) -> anyhow::Result<Vec<Descriptor>> {
    let url = cfg.turso_url(env).ok_or_else(|| {
        super::out::err(
            super::out::NOT_CONFIGURED,
            format!("no Turso URL for env {env}: run `azctl init`"),
        )
    })?;
    let mut out = vec![Descriptor {
        db: Db::Ctl,
        url: url.clone(),
        token: cfg.turso_token(env).map(Secret::new),
        described: true,
    }];
    let providers = configured::able(cfg, env, Capability::Database);
    for db in Db::ALL.into_iter().filter(|db| *db != Db::Ctl) {
        let own = providers
            .iter()
            .find(|p| p.field("database").as_deref() == Some(db.name()));
        if own.is_none() && !SET.contains(&db) {
            continue;
        }
        out.push(match own {
            Some(p) => Descriptor {
                db,
                url: p.field("url").ok_or_else(|| p.needs("url"))?,
                token: p.secret(cfg, "token").map(Secret::new),
                described: true,
            },
            None => Descriptor {
                db,
                url: url.clone(),
                token: None,
                described: false,
            },
        });
    }
    Ok(out)
}

/// Whether the environment has a provider for any database of the set besides `ctl`: its `ctl` then holds `ctl`'s tables alone. Reads the configuration only, no secret.
#[must_use]
pub fn is_split(cfg: &CtlConfig, env: &str) -> bool {
    configured::able(cfg, env, Capability::Database)
        .iter()
        .any(|p| {
            matches!(
                p.field("database").as_deref(),
                Some("ops" | "accounts" | "biz")
            )
        })
}

/// The databases of `env` that lay beside `ctl` and have an address of their own now, with AzCtl's token of each: the environment's connection sends what is
/// about their tables there.
///
/// # Errors
/// The address or the token of one is missing. Without them its statements would go to the place where its tables were before.
pub fn moved(cfg: &CtlConfig, env: &str) -> anyhow::Result<Moved> {
    let mut places = BTreeMap::new();
    for p in configured::able(cfg, env, Capability::Database) {
        let named = p.field("database");
        let db = Db::ALL
            .into_iter()
            .find(|db| azlin_proto::schema::beside_ctl(*db) && named.as_deref() == Some(db.name()));
        let Some(db) = db else { continue };
        let url = p.field("url").ok_or_else(|| p.needs("url"))?;
        let token = p.secret(cfg, "token").ok_or_else(|| p.missing("token"))?;
        places.insert(db, Place::new(&url, Secret::new(token)));
    }
    Ok(Moved::new(places))
}

/// What a check found: the verdict of the probes and what AzCtl could not even try.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub verdict: Verdict,
    /// Things that stop a check before any probe says anything: a database of the set whose token is not stored.
    pub problems: Vec<String>,
}

impl Report {
    /// The ONE verdict line (the owner's check): `ALL GOOD`, `STOP: ..` or `NOT SPLIT: ..`.
    #[must_use]
    pub fn line(&self) -> String {
        match self.problems.first() {
            Some(p) => format!("STOP: {p}"),
            None => self.verdict.line(),
        }
    }

    /// Whether the check passed.
    #[must_use]
    pub fn good(&self) -> bool {
        self.problems.is_empty() && self.verdict.good()
    }

    /// A line for each probe, for the log: who, on which database, what was expected and what was found. No token is in any of them.
    #[must_use]
    pub fn pair_lines(&self) -> Vec<String> {
        self.verdict
            .pairs
            .iter()
            .map(|p| {
                let found = match &p.found {
                    Probe::Opens => "opens".to_string(),
                    Probe::Refused(said) => format!("refused ({said})"),
                    Probe::Unreachable(why) => format!("could not be tried: {why}"),
                };
                let verdict = if p.stop().is_none() { "ok  " } else { "STOP" };
                format!(
                    "{verdict} {} on {}: {found} (expected: {})",
                    p.who,
                    p.on.name(),
                    match p.expected {
                        dbs::Expect::Opens => "opens",
                        dbs::Expect::Refused => "refused",
                    }
                )
            })
            .collect()
    }
}

/// The check over `descriptors` through `http`, with `extra` subjects beside AzCtl's own tokens (the token server's, the watcher's, the Platform API's minted ones).
pub async fn check_with<H: HttpPost + Clone>(
    http: &H,
    descriptors: &[Descriptor],
    extra: Vec<Subject>,
) -> Report {
    let targets: Vec<Target> = descriptors
        .iter()
        .map(|d| Target {
            db: d.db,
            url: d.url.clone(),
        })
        .collect();
    let mut subjects = Vec::new();
    let mut problems = Vec::new();
    for d in descriptors.iter().filter(|d| d.described) {
        match &d.token {
            Some(t) => subjects.push(Subject {
                label: format!("azctl {}", d.db.name()),
                own: d.db,
                token: Secret::new(t.expose().clone()),
            }),
            None => problems.push(format!(
                "azctl has no stored token for {} (`azctl providers set <the {} provider> --set token=-`)",
                d.db.name(),
                d.db.name()
            )),
        }
    }
    subjects.extend(extra);
    Report {
        verdict: dbs::check_scope(http, &targets, &subjects).await,
        problems,
    }
}

/// The check of environment `env`: its descriptors, over the control plane's own transport.
///
/// # Errors
/// As [`descriptors`].
pub async fn check(cfg: &CtlConfig, env: &str, extra: Vec<Subject>) -> anyhow::Result<Report> {
    let ds = descriptors(cfg, env)?;
    // the transport of the control plane (the Hrana client's own), cloned for every probe
    let http = azinit::util::http::control_client(&ds[0].url, None)
        .http()
        .clone();
    Ok(check_with(&http, &ds, extra).await)
}

#[cfg(test)]
#[path = "dbcheck_tests.rs"]
mod tests;
