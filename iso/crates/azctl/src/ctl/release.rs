//! The release pipeline from the laptop's side (§16.2, D34, D59, D60): `release prepare` commits the
//! local build's `SHA256SUMS` with the tag, `release sign <tag> [--offline]` signs them for that tag (CI's key from the
//! `release` environment, or its copy in the secrets repo), `release publish` uploads the artifacts and
//! writes the Turso release record, `test release <tag>` verifies a published release against the local
//! build and runs the suites, and `rollout` sets `desired_release` node by node (a stub until M7 makes
//! the nodes act on it).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use azlin_proto::control::{Block, Node, NodeStatus};
use azlin_proto::release::{self, Manifest, SumEntry};
use azlin_proto::s3req::S3Client;
use serde::Serialize;
use serde_json::{json, Value};

use super::build::{iso_dir, out_dir};
use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::out::{self, Action};
use super::secrets;

/// The release-signing public keys compiled into the image (§4.9: current and next). `AZLIN_RELEASE_PUBKEY`
/// at build time, comma-separated base64; the dev key of phase 0 otherwise.
pub const RELEASE_PUBKEYS: Option<&str> = option_env!("AZLIN_RELEASE_PUBKEY");

/// Phase 0's throwaway dev key pair (public half); the private half is generated into the dev state by
/// `release sign <tag> --dev` and never committed.
pub fn trusted_pubkeys() -> Vec<String> {
    // a release build neither trusts nor makes the dev key
    let dev_build = cfg!(feature = "dev");
    let dev = dev_build
        .then(|| dev_key().ok())
        .flatten()
        .map(|k| azlin_proto::b64(k.verifying_key().as_bytes()));
    trusted_keys_from(RELEASE_PUBKEYS, dev, dev_build)
}

/// The release keys of `compiled` (`AZLIN_RELEASE_PUBKEY`, comma-separated), and in a dev build
/// the local `dev` key: only there may a key from the state directory sign a release azctl
/// verifies and publishes.
pub fn trusted_keys_from(
    compiled: Option<&str>,
    dev: Option<String>,
    dev_build: bool,
) -> Vec<String> {
    let mut v: Vec<String> = compiled
        .map(|s| {
            s.split(',')
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if dev_build {
        v.extend(dev);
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
    ordered_tag(tag)?;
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
    say!("{}: {} artifacts", dir.display(), entries.len());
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
    say!("committed and tagged {tag}; `git push origin main {tag}` starts iso-release.yml");
    Ok(())
}

/// A release tag the nodes can order (F17: their downgrade guard compares versions).
fn ordered_tag(tag: &str) -> anyhow::Result<()> {
    if release::version_key(tag).is_none() {
        return Err(out::err(
            out::USAGE,
            format!("release tag {tag}: an ordered version (v1, v1.2, v1.2.3), so nodes can refuse a downgrade"),
        ));
    }
    Ok(())
}

/// `release sign <tag> [--offline|--dev]`: `SHA256SUMS.sig` for release `tag` next to the local
/// build (the signature names the version, F17) and `signer_key_id` in the manifest.
pub fn sign(
    cfg: &CtlConfig,
    env: &str,
    tag: &str,
    offline: bool,
    dev: bool,
) -> anyhow::Result<String> {
    ordered_tag(tag)?;
    let out = out_dir()?;
    let sums =
        std::fs::read(out.join("SHA256SUMS")).map_err(|_| anyhow::anyhow!("no local build"))?;
    let key = signing_key(cfg, env, offline, dev)?;
    let sig = release::sign_release(&key, tag, &sums);
    std::fs::write(out.join("SHA256SUMS.sig"), &sig)?;
    let kid = release::key_id(&azlin_proto::b64(key.verifying_key().as_bytes()));
    if let Ok(m) = std::fs::read(out.join("manifest.json")) {
        if let Ok(mut m) = serde_json::from_slice::<Manifest>(&m) {
            m.signer_key_id = Some(kid.clone());
            std::fs::write(out.join("manifest.json"), serde_json::to_vec_pretty(&m)?)?;
        }
    }
    // the signature verifies against the keys this build trusts
    release::verify_release(&trusted_pubkeys(), tag, &sums, &sig).map_err(|e| anyhow::anyhow!("the signature does not verify against the compiled-in keys ({e}); set AZLIN_RELEASE_PUBKEY at build time"))?;
    if offline {
        say!("signed offline (D60): the emergency path; CI re-verifies the bytes once GitHub is back");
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

/// The release rows of a publish (D27): `(target, url, sha256)` for every kernel (`<target>`, what a
/// node upgrades to) and every disk image (`<target>.img`, what `node provision` writes), under
/// `base` (where the bytes went).
pub fn release_rows(entries: &[SumEntry], base: &str) -> Vec<(String, String, String)> {
    entries
        .iter()
        .filter_map(|e| {
            let kernel = e
                .file
                .strip_suffix(".bzImage")
                .or_else(|| e.file.strip_suffix(".Image"));
            let target = match (e.file.strip_suffix(".img.zst"), kernel) {
                (Some(t), _) if t.starts_with("data-blank") => return None,
                (Some(t), _) => format!("{t}.img"),
                (None, Some(t)) => t.to_string(),
                (None, None) => return None,
            };
            Some((target, format!("{base}/{}", e.file), e.sha256.clone()))
        })
        .collect()
}

/// Where the rows of a publish point: the releases bucket of the first block when the upload there
/// worked, else R2's when that worked, else nowhere (no rows: nothing could fetch them).
pub fn publish_base(
    tag: &str,
    block: Option<(&str, bool)>,
    r2: Option<(&str, bool)>,
) -> Option<String> {
    let at = |endpoint: &str| format!("{}/azlin-releases/{tag}", endpoint.trim_end_matches('/'));
    match (block, r2) {
        (Some((b, true)), _) => Some(at(b)),
        (_, Some((r, true))) => Some(at(r)),
        _ => None,
    }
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
        release::verify_release(&trusted_pubkeys(), &o.tag, sums_text.as_bytes(), &sig).map_err(
            |e| {
                anyhow::anyhow!(
                    "signature for {}: {e} (`azctl release sign {}`)",
                    o.tag,
                    o.tag
                )
            },
        )?;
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
    // a target that refused a file gets no more of them (the first server: no block serves yet)
    let mut failed: std::collections::BTreeMap<String, String> = Default::default();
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
            if failed.contains_key(name) {
                continue;
            }
            if o.dry_run {
                say!("[dry-run] put {name}:{bucket}/{key} ({} bytes)", body.len());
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
                        say!("r2: no {env}/release.r2_* in the secrets repo; skipped");
                    }
                    None
                }
                _ => None,
            };
            let Some(client) = client else { continue };
            let put = client.put_object(
                azinit::util::now(),
                &key,
                body.clone(),
                "application/octet-stream",
                vec![],
            );
            match super::testing::send(&http, put).await {
                Ok((200, _, _)) => uploaded += 1,
                Ok((st, _, text)) => {
                    let why = format!("put {key}: {st} {}", String::from_utf8_lossy(&text));
                    say!("{name}: {why}; nothing more goes there");
                    failed.insert(name.clone(), why);
                }
                Err(e) => {
                    say!("{name}: put {key}: {e:#}; nothing more goes there");
                    failed.insert(name.clone(), format!("{e:#}"));
                }
            }
        }
    }
    // the release record: one row per kernel and per disk image, where the bytes went (D27)
    let block_ok = block.is_some() && master.is_some() && !failed.contains_key("releases");
    let r2_ok = r2.is_some() && !failed.contains_key("r2");
    let base = publish_base(
        &o.tag,
        block.as_ref().map(|b| (b.endpoint.as_str(), block_ok)),
        r2.as_ref()
            .map(|((endpoint, _), _)| (endpoint.as_str(), r2_ok)),
    );
    let Some(base) = base else {
        let why: Vec<String> = failed.iter().map(|(t, w)| format!("{t}: {w}")).collect();
        if o.dry_run {
            say!("[dry-run] no release rows: no serving block and no R2 to point them at");
            return Ok(());
        }
        anyhow::bail!(
            "{}: no copy anywhere a node or a rescue system can fetch it (no serving block, no R2){}",
            o.tag,
            if why.is_empty() { String::new() } else { format!(": {}", why.join("; ")) }
        );
    };
    // the control database serves the kernels and SHA256SUMS first (the nodes check them against
    // the signed sums as from any source); stored before the rows name the release, one chunk per
    // request, and the files of versions no node can go back to without a permission retired
    if o.dry_run {
        say!("[dry-run] the kernels and SHA256SUMS into release_blobs");
    } else {
        let mut files = vec![(release::SUMS_TARGET.to_string(), "SHA256SUMS".to_string())];
        for e in &entries {
            let kernel = e
                .file
                .strip_suffix(".bzImage")
                .or_else(|| e.file.strip_suffix(".Image"));
            if let Some(target) = kernel {
                files.push((target.to_string(), e.file.clone()));
            }
        }
        for (target, file) in files {
            let bytes =
                std::fs::read(out.join(&file)).map_err(|e| anyhow::anyhow!("{file}: {e}"))?;
            for stmt in release::blob_stmts(&o.tag, &target, &bytes) {
                ctl.client.execute_many(std::slice::from_ref(&stmt)).await?;
            }
        }
        retire_blobs(ctl).await?;
    }
    let mut stmts = Vec::new();
    for (target, url, sha256) in release_rows(&entries, &base) {
        stmts.push(azlin_proto::hrana::Stmt::new("insert or replace into releases(version, target, url, sha256, sig, created_at) values(?,?,?,?,?,?)", azlin_proto::args![o.tag.clone(), target, url, sha256, sig.trim().to_string(), azinit::util::now()]));
    }
    if o.dry_run {
        say!("[dry-run] {} release rows", stmts.len());
    } else {
        ctl.client.execute_many(&stmts).await?;
        ctl.log_done(
            "ctl",
            "release-publish",
            Some(&format!(
                "{} ({} uploads{})",
                o.tag,
                uploaded,
                if o.offline { ", offline" } else { "" }
            )),
        )
        .await;
    }
    say!(
        "published {}: {uploaded} uploads, {} release rows under {base}",
        o.tag,
        stmts.len()
    );
    Ok(())
}

/// Deletes the stored files of every version below the lowest release a node runs or is told
/// to run, keeping each one's rollback target ([`release::blobs_to_retire`]), so
/// `release_blobs` holds a few releases, not all of them.
async fn retire_blobs(ctl: &Ctl) -> anyhow::Result<()> {
    let stored: Vec<String> = ctl
        .rows("select distinct version from release_blobs", vec![])
        .await?
        .iter()
        .filter_map(|r| r.get("version").cloned())
        .collect();
    // what runs, and what the nodes are told to run next: both keep their rollback target
    let mut running: Vec<String> = ctl
        .statuses()
        .await?
        .into_iter()
        .filter_map(|s| s.release)
        .collect();
    running.extend(
        ctl.nodes(None)
            .await?
            .into_iter()
            .filter_map(|n| n.desired_release),
    );
    for version in release::blobs_to_retire(&stored, &running) {
        ctl.client
            .execute(
                "delete from release_blobs where version = ?",
                azlin_proto::args![version.clone()],
            )
            .await?;
        say!("release_blobs: {version} retired (below every node's release)");
    }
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
        release::sign_release(&key, version, sums.as_bytes()),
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
    let kid = release::verify_release(&trusted_pubkeys(), tag, remote_sums.as_bytes(), &sig)
        .map_err(|e| anyhow::anyhow!("signature of {tag}: {e}"))?;
    say!("{tag}: signature ok (key {kid})");
    let local = out_dir()?.join("SHA256SUMS");
    let mut code = 0;
    if local.exists() {
        let diff = release::diff_sums(
            &release::parse_sums(&std::fs::read_to_string(&local)?),
            &release::parse_sums(&remote_sums),
        );
        if diff.is_empty() {
            say!("{tag}: bytes match the local build (reproducible)");
        } else {
            say!("{tag}: DIFFERENT from the local build:");
            for d in &diff {
                say!("  {d}");
            }
            code = 1;
        }
    } else {
        say!("no local build to compare (`azctl build --all`)");
    }
    if run_suites && code == 0 {
        say!("== suites against the running environment");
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

/// `rollout <version> [--block b1] [--dry-run]` (§7.6): canary first (the highest slot of each block),
/// one node per block at a time; sets `desired_release`, waits for `node_status.release` to follow,
/// logs every step.
pub const HALT_KEY: &str = "rollout_halt";

/// `rollout halt`: freezes every rollout (§18.6). Nodes read the knob on their poll and stop picking up
/// `desired_release` changes; `rollout start` refuses to run while it is set.
pub async fn halt(ctl: &Ctl, reason: &str) -> anyhow::Result<()> {
    ctl.node_config_set(HALT_KEY, "1").await?;
    ctl.log_done("ctl", "rollout-halt", Some(reason)).await;
    Ok(())
}

pub async fn resume(ctl: &Ctl) -> anyhow::Result<()> {
    ctl.node_config_set(HALT_KEY, "0").await?;
    ctl.log_done("ctl", "rollout-resume", None).await;
    Ok(())
}

/// `rollout halt [--dry-run]` as an action.
pub async fn halt_action(ctl: &Ctl, reason: &str, dry_run: bool) -> anyhow::Result<Action> {
    let mut a = Action::new(
        "rollout halt",
        dry_run,
        format!("Halt every rollout: {reason}"),
    );
    a.steps.push(format!(
        "set the knob {HALT_KEY} = 1; the nodes stop picking up desired_release changes on their next poll"
    ));
    a.steps
        .push("`rollout start` refuses to run until `rollout resume`".into());
    if halted(ctl).await? {
        a.warnings.push("rollouts are halted already".into());
    }
    a.details = json!({ "reason": reason });
    if !dry_run {
        halt(ctl, reason).await?;
        a.finish(json!({ "halted": true }));
    }
    Ok(a)
}

/// `rollout resume [--dry-run]` as an action.
pub async fn resume_action(ctl: &Ctl, dry_run: bool) -> anyhow::Result<Action> {
    let mut a = Action::new("rollout resume", dry_run, "Lift the rollout halt");
    a.steps.push(format!(
        "set the knob {HALT_KEY} = 0; the nodes follow desired_release again"
    ));
    if !halted(ctl).await? {
        a.warnings.push("rollouts are not halted".into());
    }
    if !dry_run {
        resume(ctl).await?;
        a.finish(json!({ "halted": false }));
    }
    Ok(a)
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

/// `rollout status`: desired against running release per node, the halt flag, the recent rollout
/// actions, and the published releases.
pub async fn status_doc(ctl: &Ctl) -> anyhow::Result<RolloutStatusDoc> {
    let blocks = ctl.blocks().await?;
    let nodes = ctl.nodes(None).await?;
    let statuses = ctl.statuses().await?;
    let log = ctl
        .rows(
            "select at, action, detail from rollout_log where action like 'roll%' order by at desc limit 10",
            vec![],
        )
        .await?;
    let releases = ctl
        .rows(
            "select version, target, created_at from releases order by created_at desc",
            vec![],
        )
        .await?;
    let mut published: Vec<ReleaseRow> = Vec::new();
    for r in &releases {
        let version = r.get("version").cloned().unwrap_or_default();
        let target = r.get("target").cloned().unwrap_or_default();
        let at = r
            .get("created_at")
            .and_then(|a| a.parse().ok())
            .unwrap_or(0);
        match published.iter_mut().find(|p| p.version == version) {
            Some(p) => p.targets.push(target),
            None => published.push(ReleaseRow {
                version,
                created_at: at,
                targets: vec![target],
            }),
        }
    }
    Ok(RolloutStatusDoc {
        halted: halted(ctl).await?,
        blocks: blocks
            .iter()
            .map(|b| RolloutBlock {
                name: b.name.clone(),
                nodes: nodes
                    .iter()
                    .filter(|n| n.block_id == b.id)
                    .map(|n| {
                        let running = statuses
                            .iter()
                            .find(|s| s.node_id == n.id)
                            .and_then(|s| s.release.clone());
                        let desired = n.desired_release.clone();
                        RolloutNode {
                            name: n.name.clone(),
                            pending: desired.is_some() && desired != running,
                            running,
                            desired,
                        }
                    })
                    .collect(),
            })
            .collect(),
        recent: log
            .iter()
            .map(|r| LogRow {
                at: r.get("at").and_then(|a| a.parse().ok()).unwrap_or(0),
                action: r.get("action").cloned().unwrap_or_default(),
                detail: r.get("detail").cloned().unwrap_or_default(),
            })
            .collect(),
        releases: published,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct RolloutStatusDoc {
    pub halted: bool,
    pub blocks: Vec<RolloutBlock>,
    pub recent: Vec<LogRow>,
    pub releases: Vec<ReleaseRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RolloutBlock {
    pub name: String,
    pub nodes: Vec<RolloutNode>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RolloutNode {
    pub name: String,
    pub running: Option<String>,
    pub desired: Option<String>,
    pub pending: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogRow {
    pub at: i64,
    pub action: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReleaseRow {
    pub version: String,
    pub created_at: i64,
    pub targets: Vec<String>,
}

pub fn status_text(doc: &RolloutStatusDoc) -> String {
    let mut out = String::new();
    if doc.halted {
        out.push_str("ROLLOUTS HALTED (`azctl rollout resume` lifts it)\n");
    }
    for b in &doc.blocks {
        out.push_str(&format!("{}:\n", b.name));
        for n in &b.nodes {
            out.push_str(&format!(
                "  {:<8} running {:<12} desired {:<12}{}\n",
                n.name,
                n.running.clone().unwrap_or_else(|| "-".into()),
                n.desired.clone().unwrap_or_else(|| "-".into()),
                if n.pending { "  <- pending" } else { "" }
            ));
        }
    }
    if !doc.recent.is_empty() {
        out.push_str("recent:\n");
        for r in &doc.recent {
            out.push_str(&format!(
                "  {}  {:<16} {}\n",
                azlin_proto::time::rfc3339(r.at),
                r.action,
                r.detail
            ));
        }
    }
    out
}

/// One node's step of a rollout.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RolloutStep {
    pub block: String,
    pub node: String,
    #[serde(skip)]
    pub node_id: i64,
    pub from: Option<String>,
    pub to: String,
}

/// The order a rollout of `version` goes in: block by block, each block's highest slot first (the
/// canary: the test drives' node list starts there once it reports), skipping the nodes already on
/// `version`.
pub fn rollout_order(
    blocks: &[Block],
    nodes: &[Node],
    statuses: &[NodeStatus],
    version: &str,
) -> Vec<RolloutStep> {
    let mut out = Vec::new();
    for b in blocks {
        let mut bnodes: Vec<&Node> = nodes.iter().filter(|n| n.block_id == b.id).collect();
        bnodes.sort_by_key(|n| std::cmp::Reverse(n.slot));
        for n in bnodes {
            let running = statuses
                .iter()
                .find(|s| s.node_id == n.id)
                .and_then(|s| s.release.clone());
            if running.as_deref() == Some(version) {
                continue;
            }
            out.push(RolloutStep {
                block: b.name.clone(),
                node: n.name.clone(),
                node_id: n.id,
                from: running,
                to: version.to_string(),
            });
        }
    }
    out
}

async fn known_release(ctl: &Ctl, version: &str) -> anyhow::Result<bool> {
    Ok(ctl
        .rows(
            "select count(*) as n from releases where version = ?",
            azlin_proto::args![version],
        )
        .await?
        .first()
        .and_then(|r| r.get("n"))
        .and_then(|n| n.parse::<i64>().ok())
        .unwrap_or(0)
        > 0)
}

/// `release allow-downgrade <version>`: a downgrade permission for `version`, signed with the
/// release key and written to `out`. Nodes stage a release below their floor only with it, so it
/// is made where releases are signed, never by Turso or by a node.
pub fn allow_downgrade(
    cfg: &CtlConfig,
    env: &str,
    version: &str,
    out: &Path,
    offline: bool,
    dev: bool,
) -> anyhow::Result<String> {
    ordered_tag(version)?;
    let key = signing_key(cfg, env, offline, dev)?;
    let permission = release::sign_downgrade(&key, version);
    let kid = release::verify_downgrade(&trusted_pubkeys(), version, &permission).map_err(|e| {
        anyhow::anyhow!("the permission does not verify against the compiled-in keys ({e})")
    })?;
    std::fs::write(out, &permission)?;
    Ok(kid)
}

/// `rollback <version>`: every node (of one block) gets `desired_release = version` at once; a node that
/// already runs it does nothing. The halt flag stays as it is: a rollback is the way out of a halt.
/// A version below a node's floor needs `permission` (`release allow-downgrade`), which the
/// node's admin port takes and its init checks again.
pub async fn rollback(
    ops: &super::ops::Ops,
    version: &str,
    block: Option<&str>,
    permission: Option<&str>,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    let ctl = &ops.ctl;
    // nodes refuse a version below the highest they ran unless a release key allowed it (F17)
    let ordered = release::version_key(version).is_some();
    if !known_release(ctl, version).await? {
        return Err(out::err(
            out::NOT_FOUND,
            format!("no published release {version}"),
        ));
    }
    let blocks: Vec<_> = ctl
        .blocks()
        .await?
        .into_iter()
        .filter(|b| block.map(|x| x == b.name).unwrap_or(true))
        .collect();
    let nodes = ctl.nodes(None).await?;
    let statuses = ctl.statuses().await?;
    let targets: Vec<_> = nodes
        .iter()
        .filter(|n| blocks.iter().any(|b| b.id == n.block_id))
        .collect();
    let block_of = |n: &Node| {
        blocks
            .iter()
            .find(|b| b.id == n.block_id)
            .map(|b| b.name.clone())
            .unwrap_or_default()
    };
    let mut a = Action::new(
        "rollback",
        dry_run,
        format!("Roll {} node(s) back to {version} at once", targets.len()),
    );
    a.destructive = true;
    if ordered && permission.is_none() {
        a.warnings.push(format!(
            "no --permission: a node whose floor is above {version} refuses it (azctl release \
             allow-downgrade {version} --out <file>)"
        ));
    }
    for n in &targets {
        if ordered && permission.is_some() {
            a.steps.push(format!(
                "{}/{}: POST /admin/allow-downgrade {version} (the admin token)",
                block_of(n),
                n.name
            ));
        }
        a.steps.push(format!(
            "{}/{}: desired_release -> {version}",
            block_of(n),
            n.name
        ));
    }
    a.warnings
        .push("every node restarts on the release at once, not one at a time".into());
    a.details = json!({
        "version": version,
        "nodes": targets.iter().map(|n| json!({
            "block": block_of(n),
            "node": n.name,
            "from": statuses.iter().find(|s| s.node_id == n.id).and_then(|s| s.release.clone()),
        })).collect::<Vec<_>>(),
    });
    if dry_run {
        for s in &a.steps {
            say!("[dry-run] {s}");
        }
        return Ok(a);
    }
    anyhow::ensure!(
        confirm(
            &format!("roll {} node(s) back to {version} at once?", targets.len()),
            yes
        )?,
        "cancelled"
    );
    if let (true, Some(permission)) = (ordered, permission) {
        for n in &targets {
            let body = json!({ "version": version, "permission": permission });
            match super::sites::admin_post(ops, n, "/admin/allow-downgrade", body).await {
                Ok(_) => say!("{}: allows {version}", n.name),
                Err(e) => a.warnings.push(format!(
                    "{}: the downgrade was not allowed ({e:#}); it stays where it is",
                    n.name
                )),
            }
        }
    }
    let mut set = Vec::new();
    for n in &targets {
        // signed (AZLINSEC17 fix 5): a node takes no desired release no generation signed
        let wanted = Some(version.to_string());
        ctl.node_change(n.id, |row| row.desired_release = wanted.clone())
            .await?;
        say!("{}: desired_release -> {version}", n.name);
        set.push(json!({"block": block_of(n), "node": n.name}));
    }
    ctl.log_done(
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
    .await;
    a.finish(json!({ "set": set }));
    Ok(a)
}

/// The operator's view of the environment `ctl` talks to (the admin endpoints, for the anchors).
fn rollout_ops(ctl: &Ctl) -> anyhow::Result<super::ops::Ops> {
    let cfg = CtlConfig::load().unwrap_or_default();
    super::ops::Ops::new(cfg, ctl.env.clone())
}

/// Waits until `node` reports `version`, ready or not (a release build without an anchor trusts no
/// generation until the rollout anchors it, AZLINSEC17 fix 6); `false` on a timeout or a halt.
async fn wait_for_release(
    ctl: &Ctl,
    node_id: i64,
    name: &str,
    version: &str,
    wait_secs: u64,
) -> anyhow::Result<bool> {
    let started = std::time::Instant::now();
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if halted(ctl).await? {
            say!("{name}: rollout halted while waiting");
            return Ok(false);
        }
        let st = ctl.statuses().await?;
        let running = |s: &&NodeStatus| s.node_id == node_id;
        let release = st.iter().find(running).and_then(|s| s.release.clone());
        if release.as_deref() == Some(version) {
            return Ok(true);
        }
        if started.elapsed() > Duration::from_secs(wait_secs) {
            let shown = release.unwrap_or_else(|| "-".into());
            say!("{name}: not on {version} after {wait_secs} s (reports {shown})");
            return Ok(false);
        }
    }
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
            say!("{name}: rollout halted while waiting");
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
                say!("{name}: on {version} and healthy for {soak_secs} s");
                return Ok(true);
            }
        } else {
            healthy_since = None;
        }
        if started.elapsed() > Duration::from_secs(wait_secs) {
            say!(
                "{name}: not on {version} after {wait_secs} s (reports {}); stopping the rollout",
                mine.and_then(|s| s.release.clone())
                    .unwrap_or_else(|| "-".into())
            );
            return Ok(false);
        }
    }
}

/// `rollout start <version>`: the plan (`dry_run`: the order, the gate as it stands), or the rollout
/// node by node behind the health gate; with `wait` (wait, soak seconds) each node must come back on
/// the version and stay healthy before the next one.
pub async fn rollout(
    ctl: &Ctl,
    version: &str,
    block: Option<&str>,
    dry_run: bool,
    yes: bool,
    wait: Option<(u64, u64)>,
) -> anyhow::Result<Action> {
    if halted(ctl).await? {
        return Err(out::err(
            out::REFUSED,
            "rollouts are halted (`azctl rollout status`, `azctl rollout resume`)",
        ));
    }
    if !known_release(ctl, version).await? {
        return Err(out::err(
            out::NOT_FOUND,
            format!("no published release {version} (`azctl release publish`)"),
        ));
    }
    let blocks = ctl
        .blocks()
        .await?
        .into_iter()
        .filter(|b| block.map(|x| x == b.name).unwrap_or(true))
        .collect::<Vec<_>>();
    let nodes = ctl.nodes(None).await?;
    let statuses = ctl.statuses().await?;
    let order = rollout_order(&blocks, &nodes, &statuses, version);
    let mut a = Action::new(
        "rollout start",
        dry_run,
        format!(
            "Roll out {version} to {} node(s) of {} block(s), one node at a time, canary first",
            order.len(),
            blocks.len()
        ),
    );
    for s in &order {
        a.steps.push(format!(
            "{}/{}: desired_release {} -> {}{}",
            s.block,
            s.node,
            s.from.clone().unwrap_or_else(|| "-".into()),
            s.to,
            if wait.is_some() {
                "; wait until it runs the release and stays healthy"
            } else {
                ""
            }
        ));
    }
    if order.is_empty() {
        a.warnings
            .push(format!("every node runs {version} already"));
    }
    if wait.is_none() {
        a.warnings
            .push("--no-wait: only the first node is set; run it again for the next".into());
    }
    a.details = json!({
        "version": version,
        "blocks": blocks.iter().map(|b| b.name.clone()).collect::<Vec<_>>(),
        "order": order,
    });
    if dry_run {
        for s in &a.steps {
            say!("[dry-run] {s}");
        }
        return Ok(a);
    }
    anyhow::ensure!(
        confirm(
            &format!(
                "roll out {version} to {} block(s), one node at a time?",
                blocks.len()
            ),
            yes
        )?,
        "cancelled"
    );
    // AZLINSEC17: every row the nodes act on is signed by the keychain's generation before a
    // node runs a release that refuses unsigned rows (fix 5); every upgraded node is anchored (fix 6)
    let master = ctl.token_master()?;
    if let Some(note) = ctl.ensure_generations(&master).await? {
        say!("{note}");
    }
    let signed = ctl.resign().await?;
    let gen = master.gen;
    say!("{} rows signed by generation {gen}", signed.total());
    let ops = rollout_ops(ctl)?;
    let mut set: Vec<Value> = Vec::new();
    for b in &blocks {
        for n in nodes.iter().filter(|n| n.block_id == b.id) {
            if !order.iter().any(|s| s.node_id == n.id) {
                say!("{}/{}: already on {version}", b.name, n.name);
            }
        }
    }
    for step in &order {
        let Some(b) = blocks.iter().find(|b| b.name == step.block) else {
            continue;
        };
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
            if unhealthy.is_empty() {
                break;
            }
            if attempt == 0 {
                say!(
                    "{}: gate closed ({} not healthy or still repairing); waiting",
                    b.name,
                    unhealthy.join(", ")
                );
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        if !unhealthy.is_empty() {
            say!(
                "{}: gate still closed ({}); stopping here",
                b.name,
                unhealthy.join(", ")
            );
            a.warnings.push(format!(
                "{}: the gate stayed closed ({}); stopped before {}",
                b.name,
                unhealthy.join(", "),
                step.node
            ));
            a.result = json!({ "set": set, "complete": false });
            return Ok(a);
        }
        let running = step.from.clone().unwrap_or_default();
        // signed (AZLINSEC17 fix 5): a node takes no desired release no generation signed
        let wanted = Some(version.to_string());
        ctl.node_change(step.node_id, |row| row.desired_release = wanted.clone())
            .await?;
        ctl.log_done(
            "ctl",
            "rollout",
            Some(&format!("{} {}: {running} -> {version}", b.name, step.node)),
        )
        .await;
        say!(
            "{}/{}: desired_release set to {version}; the node verifies, drains and kexecs",
            b.name,
            step.node
        );
        set.push(json!({"block": b.name, "node": step.node}));
        let Some((wait_secs, soak_secs)) = wait else {
            a.finish(json!({ "set": set, "complete": false }));
            return Ok(a);
        };
        // the node runs the release (ready or not: a release build without an anchor trusts
        // nothing yet), then its anchor, then the soak
        let reached = wait_for_release(ctl, step.node_id, &step.node, version, wait_secs).await?;
        if reached {
            let row = nodes.iter().find(|n| n.id == step.node_id);
            let anchored = match row {
                Some(n) => super::node_admin::anchor_after_upgrade(&ops, n).await,
                None => Err("no nodes row".to_string()),
            };
            match anchored {
                Ok(what) => say!("{}/{}: {what}", b.name, step.node),
                Err(why) => {
                    let line = format!("{}/{}: not anchored: {why}", b.name, step.node);
                    say!("{line}");
                    a.warnings.push(line);
                }
            }
        }
        let healthy = reached
            && wait_for_node(ctl, step.node_id, &step.node, version, wait_secs, soak_secs).await?;
        if !healthy {
            ctl.log_done(
                "ctl",
                "rollout-stopped",
                Some(&format!(
                    "{} {}: did not reach {version}",
                    b.name, step.node
                )),
            )
            .await;
            anyhow::bail!("rollout stopped at {}/{}", b.name, step.node);
        }
    }
    ctl.log_done("ctl", "rollout-done", Some(version)).await;
    say!("rollout of {version} complete");
    a.finish(json!({ "set": set, "complete": true }));
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::trusted_keys_from;

    /// The local dev key signs test releases on a developer's machine. Only a dev build trusts it:
    /// a release-configured azctl that also trusted whatever key sits in its state directory
    /// would verify and publish a release signed by any process that wrote that file.
    #[test]
    fn only_a_dev_build_trusts_the_local_dev_key() {
        let dev = Some("devkey".to_string());
        assert_eq!(
            trusted_keys_from(Some("k1, k2"), dev.clone(), false),
            ["k1", "k2"]
        );
        assert_eq!(
            trusted_keys_from(Some("k1"), dev.clone(), true),
            ["k1", "devkey"]
        );
        assert!(trusted_keys_from(None, dev, false).is_empty());
    }
}
