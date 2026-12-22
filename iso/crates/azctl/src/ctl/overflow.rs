//! `azctl overflow up|drill` (§7.10, §7.13, D32): the overflow block on an external S3 (a provider
//! of type s3-compatible in production, `s3s-fs` or MinIO as the stand-in) and the weekly drill the
//! trial checklist wants.
//!
//! `overflow up` creates the block row with the `remote-s3` backend, seals the remote credentials into
//! `node_config` for its nodes, and provisions virtual servers of a provider that creates them into
//! its slots (`node provision --create`); in the dev environment it starts local `s3d` processes
//! instead. The remote's endpoint, bucket and keys come from the flags, else from the environment's
//! object-storage provider (`--storage`, or its only one: `endpoint`, `bucket`, `access_key`, and
//! `secret_key` from the secrets repo), so the secret key need not pass through a command line.
//! `--dry-run` is the plan.
//! `overflow drill` writes, reads back and deletes test objects through the overflow block and records the
//! result in `rollout_log` (`overflow-drill`), which `azctl trial report` reads.

use std::time::Instant;

use azlin_proto::creds::Perms;
use azlin_proto::s3req::S3Client;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::out::{self, Action};
use super::providers::{self, Api, Capability};
use super::{dev, fleet};
use azinit::util::now;

pub struct UpOpts {
    pub name: String,
    pub layout: String,
    pub endpoint: Option<String>,
    pub bucket: Option<String>,
    pub access_key: Option<String>,
    pub secret_key: Option<azlin_proto::Secret<String>>,
    /// The object-storage provider the flags fall back to (none: the environment's only one).
    pub storage: Option<String>,
    /// The provider that creates the block's servers (none: the environment's only one).
    pub provider: Option<String>,
    /// The servers' type and location (none: the provider's own).
    pub server_type: Option<String>,
    pub location: Option<String>,
    pub dry_run: bool,
    pub yes: bool,
}

/// The external S3 the overflow block stores on.
struct Remote {
    endpoint: String,
    bucket: String,
    access_key: String,
    secret_key: azlin_proto::Secret<String>,
    /// Where the secret key came from (never the key).
    secret_source: String,
}

/// The remote from the flags, else the environment's object-storage provider (its fields, its
/// `secret_key` from the secrets repo or `AZLIN_SECRET_<ENV>_PROVIDER_<NAME>_SECRET_KEY`).
fn remote(cfg: &CtlConfig, env: &str, o: &UpOpts) -> anyhow::Result<Remote> {
    let set = |f: &Option<String>| f.as_deref().is_some_and(|v| !v.is_empty());
    let all_given = set(&o.endpoint)
        && set(&o.bucket)
        && set(&o.access_key)
        && o.secret_key.as_ref().is_some_and(|v| !v.is_empty());
    // the provider only when a flag is missing: a run with every flag needs none
    let storage = if all_given {
        None
    } else {
        Some(providers::configured::pick(
            cfg,
            env,
            o.storage.as_deref(),
            Capability::ObjectStorage,
        )?)
    };
    let pick = |flag: &Option<String>, key: &str| -> anyhow::Result<(String, String)> {
        if let Some(v) = flag.clone().filter(|v| !v.is_empty()) {
            return Ok((v, "flag".into()));
        }
        let Some(p) = &storage else {
            return Err(out::err(out::USAGE, format!("no overflow {key}")));
        };
        let secret = p
            .kind
            .field(key)
            .is_some_and(|f| f.kind == providers::schema::FieldKind::Secret);
        let found = if secret {
            p.secret(cfg, key)
        } else {
            p.field(key)
        };
        found
            .map(|v| (v, format!("provider {} ({key})", p.name)))
            .ok_or_else(|| if secret { p.missing(key) } else { p.needs(key) })
    };
    let (endpoint, _) = pick(&o.endpoint, "endpoint")?;
    let (bucket, _) = pick(&o.bucket, "bucket")?;
    let (access_key, _) = pick(&o.access_key, "access_key")?;
    let given = o
        .secret_key
        .as_ref()
        .map(|v| super::config::secret_arg(v.expose(), "--secret-key"))
        .transpose()?;
    let (secret_key, secret_source) = pick(&given, "secret_key")?;
    Ok(Remote {
        endpoint,
        bucket,
        access_key,
        secret_key: secret_key.into(),
        secret_source,
    })
}

/// `overflow up`: the plan (`--dry-run`), or the overflow block created.
pub async fn up(cfg: &CtlConfig, env: &str, ctl: &Ctl, o: UpOpts) -> anyhow::Result<Action> {
    let r = remote(cfg, env, &o)?;
    let (k, m) = super::control::parse_layout(&o.layout)?;
    let in_dev = super::env::Env::of(env).is_dev();
    // the provider that creates the block's servers, with their type and location (the dev
    // environment starts local processes instead)
    let servers = if in_dev {
        None
    } else {
        let p = providers::configured::pick(cfg, env, o.provider.as_deref(), Capability::Create)?;
        let (kind, at) = providers::adapter_of(&p)?
            .create_spec(&p, o.server_type.as_deref(), o.location.as_deref())
            .map_err(|m| out::err(out::NOT_CONFIGURED, m))?;
        Some((p, kind, at))
    };
    let domain = cfg.domain(env);
    let block_endpoint = format!("https://{}.{domain}", o.name);
    let mut a = Action::new(
        "overflow up",
        o.dry_run,
        if in_dev {
            format!(
                "Create the overflow block {} ({k}+{m}) on {} bucket {}: {} local s3d processes",
                o.name,
                r.endpoint,
                r.bucket,
                k + m
            )
        } else {
            let (p, kind, at) = servers
                .as_ref()
                .map(|(p, t, l)| (p.name.as_str(), t.as_str(), l.as_str()))
                .unwrap_or_default();
            format!(
                "Create the overflow block {} ({k}+{m}) on {} bucket {}, with {} {kind} virtual servers at {p} in {at}",
                o.name,
                r.endpoint,
                r.bucket,
                k + m,
            )
        },
    );
    a.costs_money = !in_dev;
    a.steps.push(format!(
        "create the block {} ({k}+{m}, backend remote-s3) with its box key in the keychain",
        o.name
    ));
    a.steps.push(format!(
        "seal the remote credentials into node_config for its nodes (key id {}, secret from {})",
        r.access_key, r.secret_source
    ));
    if in_dev {
        a.steps.push(format!(
            "start {} local s3d processes for it (ports after the running nodes)",
            k + m
        ));
    } else {
        let (p, kind, at) = servers
            .as_ref()
            .map(|(p, t, l)| (p.name.as_str(), t.as_str(), l.as_str()))
            .unwrap_or_default();
        a.steps.push(format!(
            "create {} {kind} virtual servers at {p} in {at} and provision them into slots 0..{}",
            k + m,
            k + m - 1
        ));
        a.steps
            .push("`azctl lb sync` publishes the block; `azctl overflow drill` proves it".into());
        a.warnings.push(format!(
            "the {} virtual servers are billed by the hour, the remote bucket by what it stores",
            k + m
        ));
    }
    if ctl.block_by_name(&o.name).await.is_ok() {
        a.warnings.push(format!(
            "a block named {} exists already: the run fails",
            o.name
        ));
    }
    a.details = json!({
        "name": o.name,
        "layout": o.layout,
        "endpoint": r.endpoint,
        "bucket": r.bucket,
        "access_key": r.access_key,
        "secret_source": r.secret_source,
        "block_endpoint": if in_dev { "local processes".to_string() } else { block_endpoint.clone() },
        "servers": {
            "count": k + m,
            "type": servers.as_ref().map_or("process".to_string(), |(_, t, _)| t.clone()),
            "location": servers.as_ref().map_or("local".to_string(), |(_, _, l)| l.clone()),
            "provider": servers.as_ref().map_or("dev".to_string(), |(p, _, _)| p.name.clone()),
        },
    });
    if o.dry_run {
        return Ok(a);
    }
    if in_dev {
        let nodes = dev::add_block(
            &o.name,
            &o.layout,
            "remote-s3",
            Some((
                r.endpoint.clone(),
                r.bucket.clone(),
                r.access_key.clone(),
                r.secret_key.expose_owned(),
            )),
        )
        .await?;
        say!(
            "overflow block {} up: {} local nodes on {}",
            o.name,
            nodes.len(),
            r.endpoint
        );
        let block_id = ctl.block_by_name(&o.name).await.map(|b| b.id).ok();
        a.finish(json!({
            "block_id": block_id,
            "nodes": nodes.iter().map(|n| n.name.clone()).collect::<Vec<_>>(),
        }));
        return Ok(a);
    }
    let Some((provider, kind, at)) = servers else {
        anyhow::bail!("no provider creates the overflow block's servers");
    };
    anyhow::ensure!(
        confirm(
            &format!(
                "create overflow block {} ({}+{}, remote S3 {} bucket {}) and {} {kind} virtual servers at {} in {at}?",
                o.name,
                k,
                m,
                r.endpoint,
                r.bucket,
                k + m,
                provider.name,
            ),
            o.yes
        )?,
        "cancelled"
    );
    let (block, _) = ctl
        .block_create(&o.name, &block_endpoint, k, m, "remote-s3")
        .await?;
    let sealed =
        azlin_proto::keys::seal_to_b64(&block.box_pubkey, r.secret_key.expose().as_bytes())
            .map_err(|e| anyhow::anyhow!("seal: {e}"))?;
    let p = format!("remote_s3:{}:", block.id);
    let rows: Vec<(String, String)> = [
        ("endpoint", r.endpoint.clone()),
        ("bucket", r.bucket.clone()),
        ("access_key", r.access_key.clone()),
        ("secret_sealed", sealed),
    ]
    .into_iter()
    .map(|(key, v)| (format!("{p}{key}"), v))
    .collect();
    ctl.node_config_set_many(&rows).await?;
    ctl.log_done(
        "ctl",
        "overflow-up",
        Some(&format!("{}: block {} on {}", o.name, block.id, r.endpoint)),
    )
    .await;
    let api = Api::new(cfg.clone(), env.to_string(), false);
    let mut names = Vec::new();
    for slot in 0..(k + m) {
        let name = format!("{}n{slot}", o.name);
        fleet::provision(
            cfg,
            env,
            ctl,
            &api,
            fleet::ProvisionOpts {
                server: name.clone(),
                provider: Some(provider.name.clone()),
                create: Some(kind.clone()),
                location: Some(at.clone()),
                block: o.name.clone(),
                slot,
                name: None,
                ip: None,
                ipv6: None,
                data_disks: vec![],
                ssh_key: None,
                host_key: None,
                site: None,
                // the overflow VMs' profile: a draft until such a VM is captured, so no image
                // covers it yet and provisioning refuses (iso/kernel/profiles)
                profile: Some(VM_PROFILE.into()),
                boot_disk: None,
                no_boot_disk_data: false,
                meta_disk: None,
                // an overflow block has no certificate until `cert renew` gives it the others'
                plain_http: true,
                // its chunks live in the remote S3 target, so a missing off-site target does not
                // stop an overflow; a configured one is still written
                no_offsite: super::offsite::repo_target(cfg, env)?.is_none(),
                wipe_labelled: false,
                dry_run: false,
                yes: true,
                replacing: None,
            },
        )
        .await?;
        names.push(name);
    }
    say!(
        "overflow block {} up; `azctl lb sync` publishes it, `azctl overflow drill` proves it",
        o.name
    );
    a.finish(json!({ "block_id": block.id, "nodes": names }));
    Ok(a)
}

/// The hardware profile of the overflow block's virtual servers: a KVM virtual machine, x86-64-v3,
/// virtio devices.
pub const VM_PROFILE: &str = "kvm-x86-v3-virtio";

pub struct DrillOpts {
    pub block: Option<String>,
    pub objects: usize,
    pub size: usize,
}

/// What a drill came to.
#[derive(Debug, Clone, Serialize)]
pub struct DrillDoc {
    pub block: String,
    pub ok: bool,
    pub objects: usize,
    pub bytes: u64,
    pub write_secs: Option<f64>,
    pub read_secs: Option<f64>,
    pub detail: String,
}

/// The `rollout_log` action of a drill's audit row.
pub const DRILL_ACTION: &str = "overflow-drill";

/// The version of [`DrillRow`].
pub const DRILL_V: u32 = 1;

/// What a drill leaves in `rollout_log` (`detail`, JSON): the trial report reads `ok` from it. The
/// text row said `FAILED: ...` for a drill that failed and the report ticked on any row at all
/// (REVIEW28 X-AR3-NE7).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DrillRow {
    pub v: u32,
    pub block: String,
    pub ok: bool,
    pub objects: u64,
    pub bytes: azlin_proto::units::ByteSize,
    pub detail: String,
}

/// The audit row's `detail` for `doc`.
#[must_use]
pub fn drill_audit(doc: &DrillDoc) -> String {
    json!({
        "v": DRILL_V, "block": doc.block, "ok": doc.ok, "objects": doc.objects,
        "bytes": doc.bytes, "detail": doc.detail,
    })
    .to_string()
}

/// The drill in `detail`: the JSON row, else a text row: the one an older azctl wrote
/// (`<block>: ok: ...` or `<block>: FAILED: ...`) or the one the `azctl test overflow` suite writes
/// (`<what>: <n> checks failed`, passed when it is 0); none for anything else.
#[must_use]
pub fn read_drill(detail: &str) -> Option<DrillRow> {
    if let Ok(row) = serde_json::from_str::<DrillRow>(detail) {
        return (row.v == DRILL_V).then_some(row);
    }
    let (block, rest) = detail.split_once(": ")?;
    let failed_checks = rest
        .strip_suffix(" checks failed")
        .and_then(|n| n.parse::<u64>().ok());
    let ok = if rest.starts_with("ok: ") {
        Some(true)
    } else if rest.starts_with("FAILED: ") {
        Some(false)
    } else {
        failed_checks.map(|n| n == 0)
    }?;
    Some(DrillRow {
        v: 0,
        block: block.to_string(),
        ok,
        objects: 0,
        bytes: azlin_proto::units::ByteSize::ZERO,
        detail: rest.to_string(),
    })
}

/// Writes, reads and deletes `objects` test objects through the overflow block; the outcome goes to
/// `rollout_log` either way so the trial report sees failures too.
pub async fn drill(ctl: &Ctl, o: DrillOpts) -> anyhow::Result<DrillDoc> {
    let blocks = ctl.blocks().await?;
    let block = blocks
        .iter()
        .find(|b| match &o.block {
            Some(n) => &b.name == n,
            None => b.backend == "remote-s3",
        })
        .cloned()
        .ok_or_else(|| {
            out::err(
                out::NOT_FOUND,
                "no overflow block (backend remote-s3); `azctl overflow up`",
            )
        })?;
    let bucket = "azlin-drill".to_string();
    if !ctl
        .buckets(Some(block.id))
        .await?
        .iter()
        .any(|b| b.name == bucket)
    {
        ctl.bucket_create(
            &bucket,
            &block,
            azlin_proto::units::ByteSize::gb(10),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await?;
        tokio::time::sleep(std::time::Duration::from_secs(
            if super::env::Env::of(&ctl.env).is_dev() {
                3
            } else {
                20
            },
        ))
        .await;
    }
    let master = ctl.token_master()?;
    let creds = ctl.issue_creds(
        &master,
        block.id as u32,
        &bucket,
        "d_drill",
        Perms::Rw,
        Some("ctl".into()),
    );
    let c = S3Client::new(&block.endpoint, &bucket, &creds);
    let http = super::testing::http_client();
    let run_id = now();
    let keys: Vec<String> = (0..o.objects)
        .map(|i| format!("drill/{run_id}/{i:04}.bin"))
        .collect();
    let body_of = |i: usize| -> Vec<u8> {
        let mut x = (run_id as u64 ^ (i as u64 + 1)).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..o.size)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    };
    let result: Result<(f64, f64), String> = async {
        let t0 = Instant::now();
        for (i, k) in keys.iter().enumerate() {
            let (st, _, b) = super::testing::send(
                &http,
                c.put_object(now(), k, body_of(i), "application/octet-stream", vec![]),
            )
            .await
            .map_err(|e| e.to_string())?;
            if st != 200 {
                return Err(format!(
                    "put {k}: {st} {}",
                    String::from_utf8_lossy(&b)
                        .chars()
                        .take(100)
                        .collect::<String>()
                ));
            }
        }
        let wrote = t0.elapsed();
        let t1 = Instant::now();
        for (i, k) in keys.iter().enumerate() {
            let (st, _, b) = super::testing::send(&http, c.get_object(now(), k, None, vec![]))
                .await
                .map_err(|e| e.to_string())?;
            if st != 200 {
                return Err(format!("get {k}: {st}"));
            }
            if b != body_of(i) {
                return Err(format!("get {k}: wrong bytes"));
            }
        }
        let read = t1.elapsed();
        for k in &keys {
            let (st, _, _) = super::testing::send(&http, c.delete_object(now(), k))
                .await
                .map_err(|e| e.to_string())?;
            if st != 204 && st != 200 {
                return Err(format!("delete {k}: {st}"));
            }
        }
        for k in keys.iter().take(3) {
            let (st, _, _) = super::testing::send(&http, c.head_object(now(), k))
                .await
                .map_err(|e| e.to_string())?;
            if st != 404 {
                return Err(format!("head after delete {k}: {st}, expected 404"));
            }
        }
        Ok((wrote.as_secs_f64(), read.as_secs_f64()))
    }
    .await;
    let bytes = (o.objects * o.size) as u64;
    let detail = match &result {
        Ok((w, r)) => format!(
            "ok: {} objects, {} written in {w:.1} s, read back in {r:.1} s, deleted",
            o.objects,
            azinit::util::human_bytes(bytes)
        ),
        Err(e) => format!("FAILED: {e}"),
    };
    let doc = DrillDoc {
        block: block.name.clone(),
        ok: result.is_ok(),
        objects: o.objects,
        bytes,
        write_secs: result.as_ref().ok().map(|(w, _)| *w),
        read_secs: result.as_ref().ok().map(|(_, r)| *r),
        detail,
    };
    ctl.log_done("ctl", DRILL_ACTION, Some(&drill_audit(&doc)))
        .await;
    Ok(doc)
}

pub fn drill_text(d: &DrillDoc) -> String {
    format!("{}: {}\n", d.block, d.detail)
}
