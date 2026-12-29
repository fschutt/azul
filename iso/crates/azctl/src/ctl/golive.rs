//! The steps around the servers that a new environment takes before customers pay, as AzCtl's
//! go-live screens take them: the boot media of a new server (the system image's ISO and the
//! config disk with its node.toml), the servers' own certificates, the DNS records and reverse
//! DNS, and voucher sheets for cash by post. The cloud services are [`super::workers`], the
//! backups [`super::backup`], the restore drill [`super::drill`], the payment providers
//! [`super::paysetup`].
//!
//! Each step reads and writes what the CLI's own commands do; nothing here prints a secret, and
//! the voucher codes go into their PDF only.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::config::{config_dir, CtlConfig};
use super::control::Ctl;
use super::out::{self, Action};
use super::target::{Target, TargetKind, Targets};

// ---- boot media ------------------------------------------------------------------------------------

/// Where `server add` keeps a new server's node.toml and boot notes on this computer.
#[must_use]
pub fn server_dir(env: &str, name: &str) -> PathBuf {
    config_dir().join(env).join("servers").join(name)
}

/// A server whose node.toml this computer wrote: what its config disk is made from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigSource {
    /// The server's name (`s2`).
    pub server: String,
    pub node_toml: String,
    /// When the file was written (unix seconds).
    pub written_at: Option<i64>,
    /// Its node.toml names the off-site copy: without one the server keeps no copy.
    pub offsite: bool,
    /// It still waits for its first start (no hardware report yet).
    pub waiting: bool,
}

/// What the boot media screen offers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BootDoc {
    pub env: String,
    /// Every server with a node.toml on this computer, by name.
    pub sources: Vec<ConfigSource>,
    /// The servers that wait for their first start (the map draft's).
    pub waiting: Vec<String>,
}

/// Whether a node.toml's text names the off-site copy.
#[must_use]
pub fn names_offsite(node_toml: &str) -> bool {
    node_toml.lines().any(|l| l.trim() == "[offsite]")
}

/// The servers of `env` with a node.toml on this computer, and those waiting for their first
/// start. Reads files only.
#[must_use]
pub fn boot_doc(env: &str) -> BootDoc {
    let waiting: Vec<String> = super::map::load_draft(env)
        .ok()
        .flatten()
        .map(|d| d.pending.iter().map(|p| p.name.clone()).collect())
        .unwrap_or_default();
    let mut sources = Vec::new();
    if let Ok(rd) = std::fs::read_dir(config_dir().join(env).join("servers")) {
        for e in rd.flatten() {
            let path = e.path().join("node.toml");
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let server = e.file_name().to_string_lossy().to_string();
            let written_at = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            sources.push(ConfigSource {
                waiting: waiting.contains(&server),
                offsite: names_offsite(&text),
                node_toml: path.display().to_string(),
                written_at,
                server,
            });
        }
    }
    sources.sort_by(|a, b| a.server.cmp(&b.server));
    BootDoc {
        env: env.to_string(),
        sources,
        waiting,
    }
}

/// A medium saved where the operator chose.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedMedia {
    pub path: String,
    pub bytes: u64,
    /// Its SHA-256, to compare with what the management board shows after the upload.
    pub sha256: String,
}

fn saved(path: &Path) -> anyhow::Result<SavedMedia> {
    Ok(SavedMedia {
        path: path.display().to_string(),
        bytes: std::fs::metadata(path)?.len(),
        sha256: super::build::sha256_file(path)?,
    })
}

/// The image's `artifact` (`iso` or `disk`) of `image_slug` `version`, checked against its signed
/// manifest ([`super::image::media`]), copied to `dest`.
///
/// # Errors
/// No verified or active image of that version, a chunk that does not check out, `dest` not
/// writable.
pub async fn save_image_media(
    ctl: &Ctl,
    image_slug: &str,
    version: &str,
    artifact: &str,
    dest: &Path,
) -> anyhow::Result<SavedMedia> {
    let image = super::image::checked(ctl, image_slug, version, super::image::Wanted::File).await?;
    let cached = super::image::media(ctl, &image, artifact).await?;
    say!("{image_slug} {version}: {artifact} checked against its signed manifest");
    std::fs::copy(&cached, dest).map_err(|e| anyhow::anyhow!("{}: {e}", dest.display()))?;
    saved(dest)
}

/// The config disk of `server` ([`super::fatimg`]): its node.toml on a FAT volume labelled
/// `AZLINESP`, written to `dest` (readable by its owner only: node.toml holds the off-site
/// copy's login).
///
/// # Errors
/// No node.toml of that server on this computer, `dest` not writable.
pub fn save_config_disk(
    env: &str,
    server: &str,
    dest: &Path,
    now: i64,
) -> anyhow::Result<SavedMedia> {
    let path = server_dir(env, server).join("node.toml");
    let text = std::fs::read(&path).map_err(|_| {
        out::err(
            out::NOT_FOUND,
            format!("no node.toml of {server} on this computer: register the server here first"),
        )
    })?;
    let img = super::fatimg::config_disk(&text, azlin_proto::units::UnixSecs::new(now))?;
    super::config::write_private(dest, &img)?;
    saved(dest)
}

// ---- certificates -------------------------------------------------------------------------------------

/// The servers' own certificates as the environment has them set up.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CertState {
    /// The challenge zone the token server writes its records into (its Worker setting).
    pub zone: Option<String>,
    /// The renewal is on: the domains the servers get certificates for.
    pub enabled: Option<String>,
    /// The token for the challenge zone is in the secrets store.
    pub zone_token: bool,
    /// How many servers are registered.
    pub servers: usize,
}

/// The certificates' state of `env`. Changes nothing.
pub async fn cert_state(cfg: &CtlConfig, env: &str, ctl: &Ctl) -> anyhow::Result<CertState> {
    let zone = super::workers::config_of(cfg, env, super::workers::Worker::TokenServer)
        .ok()
        .and_then(|c| c.vars.get("CHALLENGE_ZONE").cloned())
        .map(|z| z.trim().to_string())
        .filter(|z| !z.is_empty());
    let enabled = ctl
        .client
        .query(
            "select value from node_config where key = ?",
            azlin_proto::args![azlin_proto::acme::node::TLS_DOMAINS_KEY],
        )
        .await?
        .first()
        .map(|r| r.str("value"))
        .filter(|v| !v.trim().is_empty());
    let zone_token = super::env::Env::of(env).is_dev()
        || super::secrets::provider(cfg, env, "token-server", "challenge_zone_token")
            .is_some_and(|t| !t.trim().is_empty());
    Ok(CertState {
        zone,
        enabled,
        zone_token,
        servers: ctl.nodes(None).await?.len(),
    })
}

/// Whether `zone` reads as a DNS zone's name.
#[must_use]
pub fn zone_ok(zone: &str) -> bool {
    let z = zone.trim().trim_end_matches('.');
    z.contains('.')
        && z.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// Keeps `zone` as the token server's challenge zone (its Worker setting) and, where Cloudflare
/// answers, the zone's id beside it. The id is the token server's to write records with.
pub async fn cert_zone_set(cfg: &mut CtlConfig, env: &str, zone: &str) -> anyhow::Result<()> {
    let zone = zone.trim().trim_end_matches('.').to_ascii_lowercase();
    if !zone_ok(&zone) {
        return Err(out::err(out::USAGE, format!("{zone:?} is no DNS zone")));
    }
    let key = |name: &str| format!("envs.{env}.worker_vars.token-server.{name}");
    cfg.set(&key("CHALLENGE_ZONE"), &zone)?;
    if !super::env::Env::of(env).is_dev() {
        let api = super::providers::Api::new(cfg.clone(), env.to_string(), false);
        let found = api
            .call(
                &super::providers::cloudflare(),
                "GET",
                &format!("/zones?name={zone}"),
                None,
            )
            .await
            .ok()
            .and_then(|v| v["result"][0]["id"].as_str().map(str::to_string));
        match found {
            Some(id) => cfg.set(&key("CHALLENGE_ZONE_ID"), &id)?,
            None => say!("Cloudflare named no zone {zone}: its id stays as it was"),
        }
    }
    cfg.save()
}

/// The records the certificates need, each checked over DNS (`cert setup` without `--enable`),
/// for the challenge zone `zone` (none: the one kept).
pub async fn cert_check(
    cfg: &mut CtlConfig,
    env: &str,
    ctl: &Ctl,
    zone: Option<&str>,
) -> anyhow::Result<super::cert_setup::SetupDoc> {
    if let Some(z) = zone.filter(|z| !z.trim().is_empty()) {
        cert_zone_set(cfg, env, z).await?;
    }
    // the zone kept as the token server's setting (no checkout of its source is read)
    let kept = super::workers::config_of(cfg, env, super::workers::Worker::TokenServer)
        .ok()
        .and_then(|c| c.vars.get("CHALLENGE_ZONE").cloned())
        .filter(|z| !z.trim().is_empty());
    let o = super::cert_setup::SetupOpts {
        zone: zone
            .map(|z| z.trim().trim_end_matches('.').to_ascii_lowercase())
            .filter(|z| !z.is_empty())
            .or(kept),
        ..Default::default()
    };
    super::cert_setup::setup(cfg, env, ctl, o).await
}

/// Switches the servers' own certificates on (`cert setup --enable`) once every record and
/// secret is in place; the plan (`dry_run`) checks them and names the domains.
pub async fn cert_enable(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let zone = super::workers::config_of(cfg, env, super::workers::Worker::TokenServer)
        .ok()
        .and_then(|c| c.vars.get("CHALLENGE_ZONE").cloned())
        .filter(|z| !z.trim().is_empty());
    let o = super::cert_setup::SetupOpts {
        zone,
        enable: true,
        dry_run,
        ..Default::default()
    };
    let d = super::cert_setup::setup(cfg, env, ctl, o).await?;
    if !d.all_ok {
        let missing = d.checks.iter().filter(|c| !c.ok).count()
            + d.secrets.iter().filter(|(_, s)| !s).count();
        return Err(out::err(
            out::REFUSED,
            format!(
                "{missing} of the records and secrets the certificates need are not in place yet"
            ),
        ));
    }
    let mut a = Action::new(
        "golive cert enable",
        dry_run,
        format!(
            "the servers get their own certificates for {}",
            d.domains.join(", ")
        ),
    );
    for dom in &d.domains {
        a.steps
            .push(format!("certificates for {dom} and its servers' names"));
    }
    a.steps.push(
        "the token server orders each one and renews it at two thirds of its life".to_string(),
    );
    a.steps
        .push("then send the token server its secrets again and deploy it".to_string());
    a.details = json!({ "domains": d.domains, "zone": d.zone });
    a.finish(json!({ "enabled": d.enabled }));
    Ok(a)
}

// ---- DNS -----------------------------------------------------------------------------------------------

/// The DNS records made to match the control database (`lb sync`): its plan lists every record
/// it would create, change or delete; the run does it. Without `yes` the person at the terminal sees
/// that plan first and is asked once, as in the window: a new address in it sends customers there.
pub async fn dns_sync(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    if !dry_run && !yes {
        let plan = Box::pin(dns_sync(cfg, env, ctl, true, true)).await?;
        for step in &plan.steps {
            say!("{step}");
        }
        anyhow::ensure!(
            plan.steps.is_empty()
                || super::config::confirm("make these changes at the DNS provider?", false)?,
            "cancelled"
        );
    }
    let api = super::providers::Api::new(cfg.clone(), env.to_string(), dry_run);
    let plan = super::providers::lb_sync(&api, ctl, true)
        .await
        .map_err(|err| api.halfway(err, "make the DNS records match again"))?;
    let logged = if dry_run {
        None
    } else {
        let detail = format!(
            "{} creates, {} updates, {} deletes",
            plan.creates.len(),
            plan.updates.len(),
            plan.deletes.len()
        );
        ctl.log_done("ctl", "lb-sync", Some(&detail)).await
    };
    let deleted = Targets::of(
        plan.deletes
            .iter()
            .map(|d| Target::new(TargetKind::Record, d.to_string())),
    );
    let mut a = Action::destroying(
        "lb sync",
        dry_run,
        format!(
            "Make Cloudflare match Turso: {} creates, {} updates, {} deletes",
            plan.creates.len(),
            plan.updates.len(),
            plan.deletes.len()
        ),
        deleted,
    );
    a.warnings.extend(logged);
    for c in &plan.creates {
        a.steps.push(format!("create {c}"));
    }
    for u in &plan.updates {
        a.steps.push(format!("update {u}"));
    }
    for d in &plan.deletes {
        a.steps.push(format!("delete {d}"));
    }
    let lists = json!({"creates": plan.creates, "updates": plan.updates, "deletes": plan.deletes});
    a.details = lists.clone();
    a.finish(lists);
    Ok(a)
}

/// The servers' reverse DNS (`dns rdns`): the plan names every address and its name, the run
/// sets them at the provider.
pub async fn dns_rdns(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let api = super::providers::Api::new(cfg.clone(), env.to_string(), dry_run);
    let records = super::providers::rdns_records(&api, ctl).await?;
    let mut a = Action::new(
        "dns rdns",
        dry_run,
        format!(
            "Set {} PTR records at the servers' providers",
            records.len()
        ),
    );
    for (ip, ptr) in &records {
        a.steps.push(format!("PTR {ip} -> {ptr}"));
    }
    a.details = json!({
        "records": records.iter().map(|(ip, ptr)| json!({"ip": ip, "ptr": ptr})).collect::<Vec<_>>(),
    });
    if !dry_run {
        let n = super::providers::rdns(&api, ctl)
            .await
            .map_err(|err| api.halfway(err, "set the reverse DNS again"))?;
        a.finish(json!({ "set": n }));
    }
    Ok(a)
}

// ---- vouchers -------------------------------------------------------------------------------------------

/// A sheet of vouchers to print.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoucherRequest {
    /// The tier months buy (`1TB`); none for a value.
    pub tier: Option<String>,
    /// Months of `tier`, or 0 for a value.
    pub months: i64,
    /// A value in cents, or 0 for months.
    pub value_cents: i64,
    pub count: u32,
}

/// The most vouchers one sheet makes.
pub const MAX_VOUCHERS: u32 = 500;

impl VoucherRequest {
    /// What is wrong with it, in the library's words (a window checks its fields first).
    ///
    /// # Errors
    /// Neither or both of months and a value, months without a tier, a count out of range.
    pub fn check(&self) -> Result<(), String> {
        if (self.months > 0) == (self.value_cents > 0) {
            return Err("a voucher is worth months of a tier or a value, one of them".to_string());
        }
        if self.months > 0 && self.tier.as_deref().is_none_or(|t| t.trim().is_empty()) {
            return Err("months need the tier they buy".to_string());
        }
        if !(1..=MAX_VOUCHERS).contains(&self.count) {
            return Err(format!("from 1 to {MAX_VOUCHERS} vouchers at a time"));
        }
        Ok(())
    }
}

/// What a sheet made: how many vouchers and where their PDF is. The codes are in the PDF only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoucherSheet {
    pub count: usize,
    pub pdf: String,
    pub warnings: Vec<String>,
}

/// Issues the vouchers of `r` for cash by post and writes their PDF to `pdf`: the codes go there
/// and nowhere else (the control database keeps their hashes). The folder is checked first, so a
/// sheet that cannot be written stops before a voucher exists.
pub async fn voucher_sheet(
    ctl: &Ctl,
    r: &VoucherRequest,
    pdf: &Path,
) -> anyhow::Result<VoucherSheet> {
    r.check().map_err(|why| out::err(out::USAGE, why))?;
    std::fs::write(pdf, b"").map_err(|e| anyhow::anyhow!("{}: {e}", pdf.display()))?;
    let issued = super::voucher::issue(
        ctl,
        super::voucher::IssueOpts {
            tier: r
                .tier
                .clone()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty()),
            months: r.months,
            value_cents: r.value_cents,
            count: r.count,
            channel: "cash".to_string(),
            pdf: Some(pdf.display().to_string()),
        },
    )
    .await?;
    let Some(path) = issued.pdf else {
        // the codes exist only in this run now: nobody holds them, so nobody can redeem them
        return Err(out::err(
            out::FAILED,
            format!(
                "{} vouchers were made but their sheet was not written: {}",
                issued.codes.len(),
                issued.warnings.join("; ")
            ),
        ));
    };
    Ok(VoucherSheet {
        count: issued.codes.len(),
        pdf: path,
        warnings: issued.warnings,
    })
}

#[cfg(test)]
#[path = "golive_tests.rs"]
mod tests;
