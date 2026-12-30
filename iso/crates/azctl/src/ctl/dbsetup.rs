//! "Make and check the databases" (ARCH29 9.12.6; the owner's one check): make the databases of the set the environment lacks, a token each, put each in its provider
//! of a database type, apply each its own schema file, and check that no token opens a database it must not (`ctl::dbcheck`) and whether revoking the tokens of one
//! database reaches its group (`ctl::turso::group_revoke`). This module is the steps; the CLI (`azctl db setup`) and the Setup page call them in this order.
//!
//! Turso accepts nothing from AzCtl here without a Platform API token of the organization (a token that makes and deletes databases, which no Worker holds, 4PD-8):
//! `<env>/turso-platform-token` in the keychain, the organization's slug the token server's `turso_org` secret already names, and the group from the `turso_group`
//! secret beside it (else `default`). Without it there is nothing to make with and the page says so: the fallback of 9.12.6 is to make the three databases by hand in the web UI and
//! paste their addresses and tokens into their providers.

use std::collections::BTreeMap;

use azlin_proto::dbs::{Handle, Mode, Subject};
use azlin_proto::hrana::HttpPost;
use azlin_proto::q::Db;
use azlin_proto::Secret;

use super::config::{secret_name, CtlConfig};
use super::providers::configured;
use super::turso::Platform;

/// The databases of the set that do not exist yet in a fresh environment. The other four lie beside `ctl`, and `azctl db move` takes them out.
pub const NEW: [Db; 3] = [Db::Ops, Db::Accounts, Db::Biz];

/// How long a token of a new database lives (renewed by the token server for the token server's own, by `azctl` for AzCtl's).
pub const TOKEN_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(365);

/// The name of a database of the set at Turso: `azlin-<env>-<ops|accounts|biz>`.
#[must_use]
pub fn database_name(env: &str, db: Db) -> String {
    format!("azlin-{env}-{}", db.name())
}

/// The name of the provider that describes a database of the set: `db-<ops|accounts|biz>`.
#[must_use]
pub fn provider_name(db: Db) -> String {
    format!("db-{}", db.name())
}

/// The Platform API credentials AzCtl makes databases with, none where it has not been given any.
///
/// # Errors
/// The key store could not be read (a witnessed read: it says why, and nothing is guessed).
pub fn platform(cfg: &CtlConfig, env: &str) -> anyhow::Result<Option<Platform>> {
    let token = match super::keychain::seen(
        &secret_name(env, "turso-platform-token"),
        "the Turso Platform API token",
    )? {
        super::keychain::Seen::Found(token, _) => token,
        super::keychain::Seen::Absent(_) => return Ok(None),
    };
    let Some(org) = super::secrets::get(cfg, &format!("{env}/token-server.turso_org"))
        .ok()
        .filter(|o| !o.is_empty())
    else {
        return Ok(None);
    };
    let group = super::secrets::get(cfg, &format!("{env}/token-server.turso_group"))
        .ok()
        .filter(|g| !g.is_empty())
        .unwrap_or_else(|| "default".to_string());
    Ok(Some(Platform {
        api_token: Secret::new(token),
        org,
        group,
        base: None,
    }))
}

/// A database that was made: its address, AzCtl's own token of it and, for the databases the token server holds (`accounts`, `biz`), the token server's own.
pub struct Made {
    pub db: Db,
    pub name: String,
    pub url: String,
    pub token: Secret<String>,
    /// Each program its own key (9.12.3): the token server's token of this database, in the secrets repo as `token-server.<db>_token`.
    pub server_token: Option<Secret<String>>,
}

/// Makes each database of `which` at the Platform and mints AzCtl's token of it. Nothing is stored yet: a failure on the second database leaves the first for the
/// operator to see ([`store`] is the caller's next step, and a database made twice is Turso's refusal, in words).
///
/// # Errors
/// Turso's refusal, naming the database.
pub async fn make<W: super::turso::Wire>(
    p: &Platform,
    w: &W,
    env: &str,
    which: &[Db],
) -> anyhow::Result<Vec<Made>> {
    let mut made = Vec::new();
    for &db in which {
        let name = database_name(env, db);
        let refuse = |why: String| super::out::err(super::out::REFUSED, format!("{name}: {why}"));
        let url = p.create_database(w, &name).await.map_err(refuse)?;
        let token = p
            .mint_full(w, &name, TOKEN_DAYS)
            .await
            .map_err(|why| super::out::err(super::out::REFUSED, format!("{name}: {why}")))?;
        let server_token = if matches!(db, Db::Accounts | Db::Biz) {
            let minted = p
                .mint_full(w, &name, TOKEN_DAYS)
                .await
                .map_err(|why| super::out::err(super::out::REFUSED, format!("{name}: {why}")))?;
            Some(Secret::new(minted))
        } else {
            None
        };
        made.push(Made {
            db,
            name,
            url,
            token: Secret::new(token),
            server_token,
        });
    }
    Ok(made)
}

/// Puts each made database in its provider of a database type (`db-<name>`: ctl.toml for the address, the secrets repo for the token).
///
/// # Errors
/// A provider of that name exists already, or the secrets repo or ctl.toml does not take it.
pub fn store(cfg: &mut CtlConfig, env: &str, made: &[Made]) -> anyhow::Result<()> {
    for m in made {
        let values: BTreeMap<String, String> = [
            ("database".to_string(), m.db.name().to_string()),
            ("url".to_string(), m.url.clone()),
            ("token".to_string(), m.token.expose().clone()),
        ]
        .into_iter()
        .collect();
        let _plan = configured::add(
            cfg,
            env,
            &provider_name(m.db),
            "turso-database",
            &values,
            false,
        )?;
        if let Some(t) = &m.server_token {
            // the token server's own address and token of this database, as it holds ctl's (`token-server.control_url`, `control_token`)
            super::secrets::set_if_absent(
                cfg,
                &format!("{env}/token-server.{}_url", m.db.name()),
                &m.url,
            )?;
            super::secrets::set_if_absent(
                cfg,
                &format!("{env}/token-server.{}_token", m.db.name()),
                t.expose(),
            )?;
        }
    }
    Ok(())
}

/// The tokens the other roles hold, as the secrets repo has them: the token server's of `ctl`, `accounts` and `biz` and the watcher's of `ctl`. A token that is not stored is not tried (and is
/// not a failure of the check: the report names what it tried).
#[must_use]
pub fn role_subjects(cfg: &CtlConfig, env: &str) -> Vec<Subject> {
    let mut out = Vec::new();
    for (who, file, db, key) in [
        ("token server", "token-server", Db::Ctl, "control_token"),
        (
            "token server",
            "token-server",
            Db::Accounts,
            "accounts_token",
        ),
        ("token server", "token-server", Db::Biz, "biz_token"),
        ("watcher", "watcher", Db::Ctl, "control_token"),
    ] {
        if let Some(token) = super::secrets::get(cfg, &format!("{env}/{file}.{key}"))
            .ok()
            .filter(|t| !t.is_empty())
        {
            out.push(Subject {
                label: format!("{who} {}", db.name()),
                own: db,
                token: Secret::new(token),
            });
        }
    }
    out
}

/// The node-shaped and the export-shaped token of `ctl`, minted through the Platform API the token server uses (`azlin_token::upkeep::{mint, mint_export}`): the
/// evidence the launch gate is about, that a token a node holds reaches no private database. Empty where no Platform API is configured.
pub async fn minted_subjects(cfg: &CtlConfig, env: &str) -> Vec<Subject> {
    let Some(tp) = super::secrets::turso_platform(cfg, env) else {
        return Vec::new();
    };
    let http = azinit::util::http::Reqwest::turso_platform(std::time::Duration::from_secs(30));
    let life = azlin_proto::units::Days::new(1);
    let mut out = Vec::new();
    if let Ok(token) = azlin_token::upkeep::mint(&http, &tp, life).await {
        out.push(Subject {
            label: "node-shaped".to_string(),
            own: Db::Ctl,
            token: Secret::new(token),
        });
    }
    if let Ok(token) = azlin_token::upkeep::mint_export(&http, &tp, life).await {
        out.push(Subject {
            label: "export-shaped".to_string(),
            own: Db::Ctl,
            token: Secret::new(token),
        });
    }
    out
}

/// Applies the schema file of the handle's database (`common.sql` and its own) and records the schema's version in that database's own `schema_meta`. The handle
/// refuses a statement of another database, so a file that named one would stop here.
///
/// # Errors
/// The database does not take the schema.
pub async fn apply<H: HttpPost>(h: &Handle<H>) -> anyhow::Result<usize> {
    let n = h.apply_schema(azlin_proto::schema::alone(h.db())).await?;
    h.execute_many(&[super::schema::record_version(azinit::util::now())])
        .await?;
    Ok(n)
}

/// A handle of `db` at `url` with `token`, refusing what is not its database's.
#[must_use]
pub fn handle(db: Db, url: &str, token: &str) -> Handle<azinit::util::http::Reqwest> {
    Handle::new(
        db,
        azinit::util::http::control_client(url, Some(token.to_string())),
        Mode::Refuse,
    )
}

/// A handle of `db` at an address of its own, which takes the tables of `db` alone.
#[must_use]
pub fn handle_apart(db: Db, url: &str, token: &str) -> Handle<azinit::util::http::Reqwest> {
    Handle::apart(
        db,
        azinit::util::http::control_client(url, Some(token.to_string())),
    )
}

/// What "Make and check the databases" did, for the page and the CLI.
pub struct Outcome {
    /// What was made and applied, a line each (and what could not be: the page says so in words).
    pub lines: Vec<String>,
    /// The check of every stored token on every database: ONE verdict line.
    pub check: super::dbcheck::Report,
    /// The probe of 9.12.3 (X-DELTA-FACTS1-2): information, a line after the verdict.
    pub group: super::turso::GroupRevoke,
}

/// The page's and the CLI's document of a check or a setup: what was done, a line for each probe, the ONE verdict line and the group line.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DatabasesDoc {
    pub steps: Vec<String>,
    pub pairs: Vec<String>,
    /// `ALL GOOD`, `STOP: ..` or `NOT SPLIT: ..`.
    pub verdict: String,
    pub good: bool,
    /// `GROUP-REVOKE: yes|no|not tried (why)`: information, never part of `good`; none for a check that did not probe the group.
    pub group_revoke: Option<String>,
}

impl DatabasesDoc {
    /// The document of a check alone.
    #[must_use]
    pub fn of_check(report: &super::dbcheck::Report) -> DatabasesDoc {
        DatabasesDoc {
            steps: Vec::new(),
            pairs: report.pair_lines(),
            verdict: report.line(),
            good: report.good(),
            group_revoke: None,
        }
    }
}

impl Outcome {
    /// The document of the whole setup.
    #[must_use]
    pub fn doc(&self) -> DatabasesDoc {
        DatabasesDoc {
            steps: self.lines.clone(),
            group_revoke: Some(self.group.line()),
            ..DatabasesDoc::of_check(&self.check)
        }
    }
}

/// The steps, in order: make what is missing (when a Platform API token is configured), apply each database its schema, check the tokens, probe the group.
///
/// # Errors
/// A database the Platform refuses to make, a schema a database does not take, or an environment with no Turso URL.
pub async fn run(cfg: &mut CtlConfig, env: &str) -> anyhow::Result<Outcome> {
    use super::turso::GroupRevoke;
    let mut lines = Vec::new();
    let ds = super::dbcheck::descriptors(cfg, env)?;
    let missing: Vec<Db> = NEW
        .into_iter()
        .filter(|db| !ds.iter().any(|d| d.db == *db && d.described))
        .collect();
    let plat = platform(cfg, env)?;
    let wire = super::http::shared();
    if !missing.is_empty() {
        match &plat {
            Some(p) => {
                let made = make(p, &wire, env, &missing).await?;
                store(cfg, env, &made)?;
                for m in &made {
                    lines.push(format!("made {} for {}", m.name, m.db.name()));
                }
            }
            None => lines.push(format!(
                "no Platform API token for {env}, so nothing could be made: make azlin-{env}-ops, -accounts and -biz in the Turso web UI \
                 (a full-access DATABASE token each, never a group token) and add each as a provider of type turso-database, then press this again"
            )),
        }
    }
    let ds = super::dbcheck::descriptors(cfg, env)?;
    for d in ds.iter().filter(|d| d.described && d.db != Db::Ctl) {
        if let Some(t) = &d.token {
            let n = apply(&handle(d.db, &d.url, t.expose())).await?;
            lines.push(format!(
                "applied {n} statements of {}'s schema",
                d.db.name()
            ));
        }
    }
    let mut extra = role_subjects(cfg, env);
    extra.extend(minted_subjects(cfg, env).await);
    let check = super::dbcheck::check(cfg, env, extra).await?;
    let group = match &plat {
        Some(p) => {
            let http = azinit::util::http::control_client(&ds[0].url, None)
                .http()
                .clone();
            let suffix = azlin_proto::hex(&azlin_proto::random_vec(4));
            super::turso::group_revoke(p, &wire, &http, &suffix).await
        }
        None => GroupRevoke::NotTried(
            "no Platform API token to make throw-away databases with".to_string(),
        ),
    };
    Ok(Outcome {
        lines,
        check,
        group,
    })
}

#[cfg(test)]
#[path = "dbsetup_tests.rs"]
pub(crate) mod tests;
