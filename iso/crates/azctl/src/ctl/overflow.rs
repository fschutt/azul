//! `azctl overflow up|drill` (§7.10, §7.13, D32): the overflow block on an external S3 (Backblaze B2 in
//! production, `s3s-fs` or MinIO as the stand-in) and the weekly drill the trial checklist wants.
//!
//! `overflow up` creates the block row with the `remote-s3` backend, seals the remote credentials into
//! `node_config` for its nodes, and provisions three Hetzner Cloud VMs into its slots (`node provision
//! --cloud`); in the dev environment it starts three local `s3d` processes instead.
//! `overflow drill` writes, reads back and deletes test objects through the overflow block and records the
//! result in `rollout_log` (`overflow-drill`), which `azctl trial report` reads.

use std::time::Instant;

use azlin_proto::creds::Perms;
use azlin_proto::s3req::S3Client;

use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::providers::Api;
use super::{dev, fleet};
use azinit::util::now;

pub struct UpOpts {
    pub name: String,
    pub layout: String,
    pub endpoint: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    pub server_type: String,
    pub location: String,
    pub dry_run: bool,
    pub yes: bool,
}

pub async fn up(cfg: &CtlConfig, env: &str, ctl: &Ctl, o: UpOpts) -> anyhow::Result<()> {
    if dev::is_dev(env) {
        let nodes = dev::add_block(
            &o.name,
            &o.layout,
            "remote-s3",
            Some((
                o.endpoint.clone(),
                o.bucket.clone(),
                o.access_key.clone(),
                o.secret_key.clone(),
            )),
        )
        .await?;
        println!(
            "overflow block {} up: {} local nodes on {}",
            o.name,
            nodes.len(),
            o.endpoint
        );
        return Ok(());
    }
    let (k, m) = super::control::parse_layout(&o.layout)?;
    let domain = cfg
        .envs
        .get(env)
        .and_then(|e| e.domain.clone())
        .unwrap_or_else(|| "s3.azlin.io".into());
    anyhow::ensure!(
        o.dry_run
            || confirm(
                &format!(
                    "create overflow block {} ({}+{}, remote S3 {} bucket {}) and {} {} cloud servers in {}?",
                    o.name,
                    k,
                    m,
                    o.endpoint,
                    o.bucket,
                    k + m,
                    o.server_type,
                    o.location
                ),
                o.yes
            )?,
        "cancelled"
    );
    if o.dry_run {
        println!(
            "[dry-run] block create {} --layout {} --backend remote-s3; block remote-set; {} x node provision --cloud {}",
            o.name,
            o.layout,
            k + m,
            o.server_type
        );
        return Ok(());
    }
    let endpoint = format!("https://{}.{domain}", o.name);
    let (block, _) = ctl
        .block_create(&o.name, &endpoint, k, m, "remote-s3")
        .await?;
    let sealed = azlin_proto::keys::seal_to_b64(&block.box_pubkey, o.secret_key.as_bytes())
        .map_err(|e| anyhow::anyhow!("seal: {e}"))?;
    let p = format!("remote_s3:{}:", block.id);
    for (key, v) in [
        ("endpoint", o.endpoint.clone()),
        ("bucket", o.bucket.clone()),
        ("access_key", o.access_key.clone()),
        ("secret_sealed", sealed),
    ] {
        ctl.node_config_set(&format!("{p}{key}"), &v).await?;
    }
    ctl.rollout_log(
        "ctl",
        "overflow-up",
        Some(&format!("{}: block {} on {}", o.name, block.id, o.endpoint)),
    )
    .await?;
    let api = Api::new(cfg.clone(), env.to_string(), false);
    for slot in 0..(k + m) {
        let name = format!("{}n{slot}", o.name);
        fleet::provision(
            cfg,
            env,
            ctl,
            &api,
            fleet::ProvisionOpts {
                server: name,
                cloud: Some(o.server_type.clone()),
                location: o.location.clone(),
                block: o.name.clone(),
                slot,
                name: None,
                ip: None,
                ipv6: None,
                image_url: None,
                data_disks: vec![],
                ssh_key: None,
                site: None,
                target: None,
                dry_run: false,
                yes: true,
            },
        )
        .await?;
    }
    println!(
        "overflow block {} up; `azctl lb sync` publishes it, `azctl overflow drill` proves it",
        o.name
    );
    Ok(())
}

pub struct DrillOpts {
    pub block: Option<String>,
    pub objects: usize,
    pub size: usize,
}

/// Writes, reads and deletes `objects` test objects through the overflow block; the outcome goes to
/// `rollout_log` either way so the trial report sees failures too.
pub async fn drill(ctl: &Ctl, o: DrillOpts) -> anyhow::Result<bool> {
    let blocks = ctl.blocks().await?;
    let block = blocks
        .iter()
        .find(|b| match &o.block {
            Some(n) => &b.name == n,
            None => b.backend == "remote-s3",
        })
        .cloned()
        .ok_or_else(|| {
            anyhow::anyhow!("no overflow block (backend remote-s3); `azctl overflow up`")
        })?;
    let bucket = "azlin-drill".to_string();
    if !ctl
        .buckets(Some(block.id))
        .await?
        .iter()
        .any(|b| b.name == bucket)
    {
        ctl.bucket_create(&bucket, &block, 10_000_000_000, false, 14)
            .await?;
        tokio::time::sleep(std::time::Duration::from_secs(if dev::is_dev(&ctl.env) {
            3
        } else {
            20
        }))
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
    let result: Result<String, String> = async {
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
        let bytes = (o.objects * o.size) as u64;
        Ok(format!(
            "ok: {} objects, {} written in {:.1} s, read back in {:.1} s, deleted",
            o.objects,
            azinit::util::human_bytes(bytes),
            wrote.as_secs_f64(),
            read.as_secs_f64()
        ))
    }
    .await;
    let detail = match &result {
        Ok(s) => format!("{}: {s}", block.name),
        Err(e) => format!("{}: FAILED: {e}", block.name),
    };
    ctl.rollout_log("ctl", "overflow-drill", Some(&detail))
        .await?;
    println!("{detail}");
    Ok(result.is_ok())
}
