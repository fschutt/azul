//! The release pipeline from the laptop's side (§16.2, D34, D59, D60): `release prepare` commits the
//! local build's `SHA256SUMS` with the tag, `release sign [--offline]` signs them (CI's key from the
//! `release` environment, or its copy in the secrets repo), `release publish` uploads the artifacts and
//! writes the Turso release record, `test release <tag>` verifies a published release against the local
//! build and runs the suites, and `rollout` sets `desired_release` node by node (a stub until M7 makes
//! the nodes act on it).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use azlin_proto::release::{self, Manifest, SumEntry};
use azlin_proto::s3req::S3Client;

use super::build::{iso_dir, out_dir};
use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::secrets;

/// The release-signing public keys compiled into the image (§4.9: current and next). `AZLIN_RELEASE_PUBKEY`
/// at build time, comma-separated base64; the dev key of phase 0 otherwise.
pub const RELEASE_PUBKEYS: Option<&str> = option_env!("AZLIN_RELEASE_PUBKEY");

/// Phase 0's throwaway dev key pair (public half); the private half is generated into the dev state by
/// `release sign --dev` and never committed.
pub fn trusted_pubkeys() -> Vec<String> {
    let mut v: Vec<String> = RELEASE_PUBKEYS
        .map(|s| {
            s.split(',')
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if let Some(dev) = dev_key()
        .ok()
        .map(|k| azlin_proto::b64(k.verifying_key().as_bytes()))
    {
        v.push(dev);
    }
    v
}

fn dev_key_path() -> PathBuf {
    super::dev::state_dir().join("release-dev.key")
}

/// The phase-0 dev signing key, generated on first use under `dev/state/` (never committed).
pub fn dev_key() -> anyhow::Result<ed25519_dalek::SigningKey> {
    let p = dev_key_path();
    if let Ok(s) = std::fs::read_to_string(&p) {
        return azlin_proto::keys::ed::signing_key_from_b64(s.trim())
            .map_err(|e| anyhow::anyhow!("{e}"));
    }
    let mut seed = [0u8; 32];
    azlin_proto::random_bytes(&mut seed);
    let key = ed25519_dalek::SigningKey::from_bytes(&seed);
    std::fs::create_dir_all(p.parent().unwrap_or(Path::new(".")))?;
    std::fs::write(&p, azlin_proto::b64(&key.to_bytes()))?;
    Ok(key)
}

fn signing_key(
    cfg: &CtlConfig,
    env: &str,
    offline: bool,
    dev: bool,
) -> anyhow::Result<ed25519_dalek::SigningKey> {
    if dev {
        return dev_key();
    }
    if let Ok(k) = std::env::var("AZLIN_RELEASE_KEY") {
        return azlin_proto::keys::ed::signing_key_from_b64(k.trim())
            .map_err(|e| anyhow::anyhow!("AZLIN_RELEASE_KEY: {e}"));
    }
    anyhow::ensure!(offline, "the release key lives in CI's `release` environment (secret AZLIN_RELEASE_KEY); `--offline` takes the copy from the secrets repo (D60), `--dev` the phase-0 dev key");
    let k = secrets::provider(cfg, env, "release", "signing_key")
        .ok_or_else(|| anyhow::anyhow!("no {env}/release.signing_key in the secrets repo"))?;
    azlin_proto::keys::ed::signing_key_from_b64(k.trim())
        .map_err(|e| anyhow::anyhow!("release.signing_key: {e}"))
}

fn git(iso: &Path, args: &[&str]) -> anyhow::Result<String> {
    let out = Command::new("git").args(args).current_dir(iso).output()?;
    anyhow::ensure!(
        out.status.success(),
        "git {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `release prepare v2`: `releases/<tag>/SHA256SUMS` + `manifest.json` of the local build, committed and
/// tagged. CI rebuilds the commit and publishes only if its bytes match (D59).
pub fn prepare(tag: &str, yes: bool) -> anyhow::Result<()> {
    let iso = iso_dir()?;
    let out = out_dir()?;
    let sums = out.join("SHA256SUMS");
    anyhow::ensure!(sums.exists(), "no local build: `azctl build --all` first");
    let entries = release::parse_sums(&std::fs::read_to_string(&sums)?);
    anyhow::ensure!(
        entries.iter().any(|e| e.file.starts_with("azinit-")),
        "SHA256SUMS has no image binaries"
    );
    let dir = iso.join("releases").join(tag);
    std::fs::create_dir_all(&dir)?;
    std::fs::copy(&sums, dir.join("SHA256SUMS"))?;
    if out.join("manifest.json").exists() {
        std::fs::copy(out.join("manifest.json"), dir.join("manifest.json"))?;
    }
    println!("{}: {} artifacts", dir.display(), entries.len());
    anyhow::ensure!(
        confirm(&format!("commit releases/{tag} and tag {tag}?"), yes)?,
        "cancelled"
    );
    git(&iso, &["add", &format!("releases/{tag}")])?;
    git(
        &iso,
        &[
            "commit",
            "-q",
            "-m",
            &format!("release {tag}: SHA256SUMS of the local build"),
        ],
    )?;
    git(
        &iso,
        &["tag", "-a", tag, "-m", &format!("Azlin Storage {tag}")],
    )?;
    println!("committed and tagged {tag}; `git push origin main {tag}` starts iso-release.yml");
    Ok(())
}

/// `release sign [--offline|--dev]`: `SHA256SUMS.sig` next to the local build and `signer_key_id` in
/// the manifest.
pub fn sign(cfg: &CtlConfig, env: &str, offline: bool, dev: bool) -> anyhow::Result<String> {
    let out = out_dir()?;
    let sums =
        std::fs::read(out.join("SHA256SUMS")).map_err(|_| anyhow::anyhow!("no local build"))?;
    let key = signing_key(cfg, env, offline, dev)?;
    let sig = release::sign_sums(&key, &sums);
    std::fs::write(out.join("SHA256SUMS.sig"), &sig)?;
    let kid = release::key_id(&azlin_proto::b64(key.verifying_key().as_bytes()));
    if let Ok(m) = std::fs::read(out.join("manifest.json")) {
        if let Ok(mut m) = serde_json::from_slice::<Manifest>(&m) {
            m.signer_key_id = Some(kid.clone());
            std::fs::write(out.join("manifest.json"), serde_json::to_vec_pretty(&m)?)?;
        }
    }
    // the signature verifies against the keys this build trusts
    release::verify_sums(&trusted_pubkeys(), &sums, &sig).map_err(|e| anyhow::anyhow!("the signature does not verify against the compiled-in keys ({e}); set AZLIN_RELEASE_PUBKEY at build time"))?;
    if offline {
        println!("signed offline (D60): the emergency path; CI re-verifies the bytes once GitHub is back");
    }
    Ok(kid)
}

pub struct PublishOpts {
    pub tag: String,
    pub dry_run: bool,
    pub offline: bool,
    /// The artifacts to publish (default: the local build in `out/`).
    pub dir: Option<PathBuf>,
    /// Publish even when the signature does not verify here (the bad-release test only).
    pub allow_unverified: bool,
}

/// `release publish v2`: the artifacts, `SHA256SUMS` and the signature to the `azlin-releases` bucket
/// (our storage, through the release's block) and R2, then the Turso release record per target.
pub async fn publish(cfg: &CtlConfig, env: &str, ctl: &Ctl, o: PublishOpts) -> anyhow::Result<()> {
    let out = match &o.dir {
        Some(d) => d.clone(),
        None => out_dir()?,
    };
    let sums_text = std::fs::read_to_string(out.join("SHA256SUMS"))
        .map_err(|_| anyhow::anyhow!("no local build"))?;
    let sig = std::fs::read_to_string(out.join("SHA256SUMS.sig"))
        .map_err(|_| anyhow::anyhow!("not signed: `azctl release sign`"))?;
    if !o.allow_unverified {
        release::verify_sums(&trusted_pubkeys(), sums_text.as_bytes(), &sig)
            .map_err(|e| anyhow::anyhow!("signature: {e}"))?;
    }
    let entries = release::parse_sums(&sums_text);
    let targets: Vec<(String, String)> = vec![
        ("releases".into(), format!("azlin-releases/{}", o.tag)),
        ("r2".into(), format!("r2://azlin-releases/{}", o.tag)),
    ];
    let bucket = "azlin-releases";
    let block = ctl.blocks().await?.into_iter().next();
    // the releases bucket lives on the first block (D27); created on the first publish
    if let Some(b) = &block {
        if !o.dry_run
            && !ctl
                .buckets(Some(b.id))
                .await?
                .iter()
                .any(|x| x.name == bucket)
        {
            ctl.bucket_create(bucket, b, 50_000_000_000, false, 3650)
                .await?;
            // the nodes pick the bucket up on their next control poll
            tokio::time::sleep(Duration::from_secs(if super::dev::is_dev(env) {
                3
            } else {
                20
            }))
            .await;
        }
    }
    let master = ctl.token_master().ok();
    let r2 = secrets::provider(cfg, env, "release", "r2_endpoint")
        .zip(secrets::provider(cfg, env, "release", "r2_access_key"))
        .zip(secrets::provider(cfg, env, "release", "r2_secret_key"));
    let http = super::testing::http_client();
    let mut uploaded = 0;
    for e in entries.iter().chain(
        [
            SumEntry {
                sha256: String::new(),
                file: "SHA256SUMS".into(),
            },
            SumEntry {
                sha256: String::new(),
                file: "SHA256SUMS.sig".into(),
            },
            SumEntry {
                sha256: String::new(),
                file: "manifest.json".into(),
            },
        ]
        .iter(),
    ) {
        let p = out.join(&e.file);
        if !p.exists() {
            continue;
        }
        let key = format!("{}/{}", o.tag, e.file);
        let body = std::fs::read(&p)?;
        for (name, _) in &targets {
            if o.dry_run {
                println!("[dry-run] put {name}:{bucket}/{key} ({} bytes)", body.len());
                continue;
            }
            let client = match (name.as_str(), &block, &master, &r2) {
                ("releases", Some(b), Some(m), _) => {
                    let creds = ctl.issue_creds(
                        m,
                        b.id as u32,
                        bucket,
                        "d_release",
                        azlin_proto::creds::Perms::Rw,
                        Some("ctl".into()),
                    );
                    Some(S3Client::new(&b.endpoint, bucket, &creds))
                }
                ("r2", _, _, Some(((endpoint, ak), sk))) => {
                    Some(S3Client::with_static_keys(endpoint, bucket, ak, sk))
                }
                ("r2", ..) => {
                    if !o.offline {
                        println!("r2: no {env}/release.r2_* in the secrets repo; skipped");
                    }
                    None
                }
                _ => None,
            };
            let Some(client) = client else { continue };
            let (st, _, text) = super::testing::send(
                &http,
                client.put_object(
                    azinit::util::now(),
                    &key,
                    body.clone(),
                    "application/octet-stream",
                    vec![],
                ),
            )
            .await?;
            anyhow::ensure!(
                st == 200,
                "{name}: put {key}: {st} {}",
                String::from_utf8_lossy(&text)
            );
            uploaded += 1;
        }
    }
    // the release record: one row per target, pointing at the releases bucket
    let base = block
        .as_ref()
        .map(|b| format!("{}/{bucket}/{}", b.endpoint, o.tag))
        .unwrap_or_else(|| format!("s3://{bucket}/{}", o.tag));
    let mut stmts = Vec::new();
    for e in entries
        .iter()
        .filter(|e| e.file.ends_with(".bzImage") || e.file.ends_with(".Image"))
    {
        let target = e
            .file
            .rsplit_once('.')
            .map(|(t, _)| t.to_string())
            .unwrap_or_default();
        stmts.push(azlin_proto::hrana::Stmt::new("insert or replace into releases(version, target, url, sha256, sig, created_at) values(?,?,?,?,?,?)", azlin_proto::args![o.tag.clone(), target, format!("{base}/{}", e.file), e.sha256.clone(), sig.trim().to_string(), azinit::util::now()]));
    }
    if o.dry_run {
        println!("[dry-run] {} release rows", stmts.len());
    } else {
        ctl.client.execute_many(&stmts).await?;
        ctl.rollout_log(
            "ctl",
            "release-publish",
            Some(&format!(
                "{} ({} uploads{})",
                o.tag,
                uploaded,
                if o.offline { ", offline" } else { "" }
            )),
        )
        .await?;
    }
    println!(
        "published {}: {uploaded} uploads, {} release rows",
        o.tag,
        stmts.len()
    );
    Ok(())
}

/// A release for the upgrade tests: dummy artifacts (a `cloud-x86.bzImage` and an `azinit-x86_64`),
/// `SHA256SUMS` signed with the dev key (or, with `bad_signature`, with a key nobody trusts), published
/// to the dev cluster's releases bucket like a real one.
pub async fn publish_test_release(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    version: &str,
    bad_signature: bool,
) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut sums = String::new();
    for (file, seed) in [("cloud-x86.bzImage", 11u8), ("azinit-x86_64", 23u8)] {
        let body: Vec<u8> = (0..4096u32).map(|i| (i as u8).wrapping_mul(seed)).collect();
        std::fs::write(dir.path().join(file), &body)?;
        sums.push_str(&format!(
            "{}  {file}\n",
            azlin_proto::hex(&azlin_proto::sha256(&body))
        ));
    }
    std::fs::write(dir.path().join("SHA256SUMS"), &sums)?;
    let key = if bad_signature {
        let mut seed = [0u8; 32];
        azlin_proto::random_bytes(&mut seed);
        ed25519_dalek::SigningKey::from_bytes(&seed)
    } else {
        dev_key()?
    };
    std::fs::write(
        dir.path().join("SHA256SUMS.sig"),
        release::sign_sums(&key, sums.as_bytes()),
    )?;
    std::fs::write(
        dir.path().join("manifest.json"),
        serde_json::to_vec_pretty(&serde_json::json!({"version": version, "test": true}))?,
    )?;
    publish(
        cfg,
        env,
        ctl,
        PublishOpts {
            tag: version.to_string(),
            dry_run: false,
            offline: true,
            dir: Some(dir.path().to_path_buf()),
            allow_unverified: bad_signature,
        },
    )
    .await
}

/// `test release <tag>`: fetch `SHA256SUMS` and the signature of a published release, verify them
/// against the compiled-in keys, compare with the local build, and run the local suites against it.
pub async fn test_release(ctl: &Ctl, tag: &str, run_suites: bool) -> anyhow::Result<i32> {
    let rows = ctl
        .rows(
            "select url, sig from releases where version = ? limit 1",
            azlin_proto::args![tag],
        )
        .await?;
    let (url, sig) = rows
        .first()
        .map(|r| {
            (
                r.get("url").cloned().unwrap_or_default(),
                r.get("sig").cloned().unwrap_or_default(),
            )
        })
        .ok_or_else(|| anyhow::anyhow!("no release {tag} in Turso"))?;
    let base = url
        .rsplit_once('/')
        .map(|(b, _)| b.to_string())
        .unwrap_or(url);
    let http = super::testing::http_client();
    let sums_url = format!("{base}/SHA256SUMS");
    let remote_sums = match http.get(&sums_url).send().await {
        Ok(r) if r.status().is_success() => r.text().await?,
        _ => {
            // the releases bucket needs credentials: mint them
            let block = ctl
                .blocks()
                .await?
                .into_iter()
                .next()
                .ok_or_else(|| anyhow::anyhow!("no block"))?;
            let master = ctl.token_master()?;
            let creds = ctl.issue_creds(
                &master,
                block.id as u32,
                "azlin-releases",
                "d_release",
                azlin_proto::creds::Perms::Ro,
                Some("ctl".into()),
            );
            let c = S3Client::new(&block.endpoint, "azlin-releases", &creds);
            let (st, _, body) = super::testing::send(
                &http,
                c.get_object(
                    azinit::util::now(),
                    &format!("{tag}/SHA256SUMS"),
                    None,
                    vec![],
                ),
            )
            .await?;
            anyhow::ensure!(st == 200, "SHA256SUMS of {tag}: {st}");
            String::from_utf8_lossy(&body).to_string()
        }
    };
    let kid = release::verify_sums(&trusted_pubkeys(), remote_sums.as_bytes(), &sig)
        .map_err(|e| anyhow::anyhow!("signature of {tag}: {e}"))?;
    println!("{tag}: signature ok (key {kid})");
    let local = out_dir()?.join("SHA256SUMS");
    let mut code = 0;
    if local.exists() {
        let diff = release::diff_sums(
            &release::parse_sums(&std::fs::read_to_string(&local)?),
            &release::parse_sums(&remote_sums),
        );
        if diff.is_empty() {
            println!("{tag}: bytes match the local build (reproducible)");
        } else {
            println!("{tag}: DIFFERENT from the local build:");
            for d in &diff {
                println!("  {d}");
            }
            code = 1;
        }
    } else {
        println!("no local build to compare (`azctl build --all`)");
    }
    if run_suites && code == 0 {
        println!("== suites against the running environment");
        let status = Command::new(super::dev::self_exe())
            .args(["test", "e2e", "--processes"])
            .status()?;
        if !status.success() {
            code = 1;
        }
        let status = Command::new(super::dev::self_exe())
            .args(["test", "chaos", "--processes", "--quick"])
            .status()?;
        if !status.success() {
            code = 1;
        }
    }
    Ok(code)
}

/// `rollout <version> [--block b1] [--dry-run]` (§7.6, a stub until M7): canary first (test-drive
/// blocks' newest node), one node per block at a time; sets `desired_release`, waits for
/// `node_status.release` to follow (which no node does before M7), logs every step.
pub const HALT_KEY: &str = "rollout_halt";

/// `rollout halt`: freezes every rollout (§18.6). Nodes read the knob on their poll and stop picking up
/// `desired_release` changes; `rollout start` refuses to run while it is set.
pub async fn halt(ctl: &Ctl, reason: &str) -> anyhow::Result<()> {
    ctl.node_config_set(HALT_KEY, "1").await?;
    ctl.rollout_log("ctl", "rollout-halt", Some(reason)).await?;
    Ok(())
}

pub async fn resume(ctl: &Ctl) -> anyhow::Result<()> {
    ctl.node_config_set(HALT_KEY, "0").await?;
    ctl.rollout_log("ctl", "rollout-resume", None).await?;
    Ok(())
}

pub async fn halted(ctl: &Ctl) -> anyhow::Result<bool> {
    Ok(ctl
        .rows(
            "select value from node_config where key = ?",
            azlin_proto::args![HALT_KEY],
        )
        .await?
        .first()
        .and_then(|r| r.get("value"))
        .map(|v| v == "1")
        .unwrap_or(false))
}

/// `rollout status`: desired against running release per node, and the halt flag.
pub async fn status_text(ctl: &Ctl) -> anyhow::Result<String> {
    let blocks = ctl.blocks().await?;
    let nodes = ctl.nodes(None).await?;
    let statuses = ctl.statuses().await?;
    let mut out = String::new();
    if halted(ctl).await? {
        out.push_str("ROLLOUTS HALTED (`azctl rollout resume` lifts it)\n");
    }
    for b in &blocks {
        out.push_str(&format!("{}:\n", b.name));
        for n in nodes.iter().filter(|n| n.block_id == b.id) {
            let running = statuses
                .iter()
                .find(|s| s.node_id == n.id)
                .and_then(|s| s.release.clone())
                .unwrap_or_else(|| "-".into());
            let desired = n.desired_release.clone().unwrap_or_else(|| "-".into());
            out.push_str(&format!(
                "  {:<8} running {:<12} desired {:<12}{}\n",
                n.name,
                running,
                desired,
                if desired != "-" && desired != running {
                    "  <- pending"
                } else {
                    ""
                }
            ));
        }
    }
    let log = ctl
        .rows(
            "select at, action, detail from rollout_log where action like 'roll%' order by at desc limit 10",
            vec![],
        )
        .await?;
    if !log.is_empty() {
        out.push_str("recent:\n");
        for r in &log {
            out.push_str(&format!(
                "  {}  {:<16} {}\n",
                azlin_proto::time::rfc3339(r.get("at").and_then(|a| a.parse().ok()).unwrap_or(0)),
                r.get("action").cloned().unwrap_or_default(),
                r.get("detail").cloned().unwrap_or_default()
            ));
        }
    }
    Ok(out)
}

/// `rollback <version>`: every node (of one block) gets `desired_release = version` at once; a node that
/// already runs it does nothing. The halt flag stays as it is: a rollback is the way out of a halt.
pub async fn rollback(
    ctl: &Ctl,
    version: &str,
    block: Option<&str>,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<()> {
    let known = ctl
        .rows(
            "select count(*) as n from releases where version = ?",
            azlin_proto::args![version],
        )
        .await?
        .first()
        .and_then(|r| r.get("n"))
        .and_then(|n| n.parse::<i64>().ok())
        .unwrap_or(0);
    anyhow::ensure!(known > 0, "no published release {version}");
    let blocks: Vec<_> = ctl
        .blocks()
        .await?
        .into_iter()
        .filter(|b| block.map(|x| x == b.name).unwrap_or(true))
        .collect();
    let nodes = ctl.nodes(None).await?;
    let targets: Vec<_> = nodes
        .iter()
        .filter(|n| blocks.iter().any(|b| b.id == n.block_id))
        .collect();
    anyhow::ensure!(
        dry_run
            || confirm(
                &format!("roll {} node(s) back to {version} at once?", targets.len()),
                yes
            )?,
        "cancelled"
    );
    for n in targets {
        if dry_run {
            println!("[dry-run] {}: desired_release -> {version}", n.name);
            continue;
        }
        ctl.client
            .execute(
                "update nodes set desired_release = ? where id = ?",
                azlin_proto::args![version, n.id],
            )
            .await?;
        println!("{}: desired_release -> {version}", n.name);
    }
    if !dry_run {
        ctl.rollout_log(
            "ctl",
            "rollback",
            Some(&format!(
                "{} -> {version}",
                blocks
                    .iter()
                    .map(|b| b.name.clone())
                    .collect::<Vec<_>>()
                    .join(",")
            )),
        )
        .await?;
    }
    Ok(())
}

/// Waits until `node` reports `version` and ready, then for `soak` healthy seconds (§7.6); `false` on
/// a timeout or a halt.
async fn wait_for_node(
    ctl: &Ctl,
    node_id: i64,
    name: &str,
    version: &str,
    wait_secs: u64,
    soak_secs: u64,
) -> anyhow::Result<bool> {
    let started = std::time::Instant::now();
    let mut healthy_since: Option<std::time::Instant> = None;
    loop {
        tokio::time::sleep(Duration::from_secs(if soak_secs < 30 { 1 } else { 5 })).await;
        if halted(ctl).await? {
            println!("{name}: rollout halted while waiting");
            return Ok(false);
        }
        let st = ctl.statuses().await?;
        let mine = st.iter().find(|s| s.node_id == node_id);
        let on_version = mine
            .map(|s| s.release.as_deref() == Some(version) && s.ready)
            .unwrap_or(false);
        if on_version {
            let since = *healthy_since.get_or_insert_with(std::time::Instant::now);
            if since.elapsed() >= Duration::from_secs(soak_secs) {
                println!("{name}: on {version} and healthy for {soak_secs} s");
                return Ok(true);
            }
        } else {
            healthy_since = None;
        }
        if started.elapsed() > Duration::from_secs(wait_secs) {
            println!(
                "{name}: not on {version} after {wait_secs} s (reports {}); stopping the rollout",
                mine.and_then(|s| s.release.clone())
                    .unwrap_or_else(|| "-".into())
            );
            return Ok(false);
        }
    }
}

pub async fn rollout(
    ctl: &Ctl,
    version: &str,
    block: Option<&str>,
    dry_run: bool,
    yes: bool,
    wait: Option<(u64, u64)>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !halted(ctl).await?,
        "rollouts are halted (`azctl rollout status`, `azctl rollout resume`)"
    );
    let rel = ctl
        .rows(
            "select count(*) as n from releases where version = ?",
            azlin_proto::args![version],
        )
        .await?;
    anyhow::ensure!(
        rel.first()
            .and_then(|r| r.get("n"))
            .and_then(|n| n.parse::<i64>().ok())
            .unwrap_or(0)
            > 0,
        "no published release {version} (`azctl release publish`)"
    );
    let blocks = ctl
        .blocks()
        .await?
        .into_iter()
        .filter(|b| block.map(|x| x == b.name).unwrap_or(true))
        .collect::<Vec<_>>();
    let nodes = ctl.nodes(None).await?;
    let statuses = ctl.statuses().await?;
    anyhow::ensure!(
        dry_run
            || confirm(
                &format!(
                    "roll out {version} to {} block(s), one node at a time?",
                    blocks.len()
                ),
                yes
            )?,
        "cancelled"
    );
    for b in &blocks {
        let mut bnodes: Vec<_> = nodes.iter().filter(|n| n.block_id == b.id).collect();
        // canary order: the highest slot first (the test drives' node list starts there once it reports)
        bnodes.sort_by_key(|n| std::cmp::Reverse(n.slot));
        for n in bnodes {
            let running = statuses
                .iter()
                .find(|s| s.node_id == n.id)
                .and_then(|s| s.release.clone())
                .unwrap_or_default();
            if running == version {
                println!("{}/{}: already on {version}", b.name, n.name);
                continue;
            }
            // the gate (§7.6): every node of the block healthy and no missing pieces; heartbeats
            // arrive every 30 s (10 s in dev), so the gate is polled for up to two minutes
            let mut unhealthy: Vec<String> = Vec::new();
            for attempt in 0..24 {
                let statuses = ctl.statuses().await?;
                unhealthy = nodes
                    .iter()
                    .filter(|x| x.block_id == b.id)
                    .filter(|x| {
                        statuses
                            .iter()
                            .find(|s| s.node_id == x.id)
                            .map(|s| !s.ready || s.missing_pieces.unwrap_or(0) > 0)
                            .unwrap_or(true)
                    })
                    .map(|x| x.name.clone())
                    .collect();
                if unhealthy.is_empty() || dry_run {
                    break;
                }
                if attempt == 0 {
                    println!(
                        "{}: gate closed ({} not healthy or still repairing); waiting",
                        b.name,
                        unhealthy.join(", ")
                    );
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
            if !unhealthy.is_empty() && !dry_run {
                println!(
                    "{}: gate still closed ({}); stopping here",
                    b.name,
                    unhealthy.join(", ")
                );
                return Ok(());
            }
            if dry_run {
                println!(
                    "[dry-run] {}/{}: desired_release {running} -> {version}",
                    b.name, n.name
                );
                continue;
            }
            ctl.client
                .execute(
                    "update nodes set desired_release = ? where id = ?",
                    azlin_proto::args![version, n.id],
                )
                .await?;
            ctl.rollout_log(
                "ctl",
                "rollout",
                Some(&format!("{} {}: {running} -> {version}", b.name, n.name)),
            )
            .await?;
            println!(
                "{}/{}: desired_release set to {version}; the node verifies, drains and kexecs",
                b.name, n.name
            );
            let Some((wait_secs, soak_secs)) = wait else {
                return Ok(());
            };
            if !wait_for_node(ctl, n.id, &n.name, version, wait_secs, soak_secs).await? {
                ctl.rollout_log(
                    "ctl",
                    "rollout-stopped",
                    Some(&format!("{} {}: did not reach {version}", b.name, n.name)),
                )
                .await?;
                anyhow::bail!("rollout stopped at {}/{}", b.name, n.name);
            }
        }
    }
    ctl.rollout_log("ctl", "rollout-done", Some(version))
        .await?;
    println!("rollout of {version} complete");
    Ok(())
}
