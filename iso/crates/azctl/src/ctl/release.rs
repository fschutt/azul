//! Releases from the laptop's side (§16.2, D34, D59): `release prepare` commits the release
//! decisions of a tag (its release file, which the image build copies into every manifest),
//! `release allow-downgrade` signs a permission for one older version, `rollout` sets
//! `desired_release` node by node, `rollback` all at once. The images themselves travel through
//! `azctl image ...` (ctl/image.rs): CI builds them, the owner reproduces, signs and uploads them,
//! a phone's approval puts them live, and nodes read them from the control database only.

use std::path::Path;
use std::time::Duration;

use azlin_proto::control::{Block, Node, NodeStatus};
use azlin_proto::pghealth::{PgHealth, SETTLED_FRESH};
use azlin_proto::release;
use azlin_proto::server_word::{NoWord, PlacedPieces, Word};
use serde::Serialize;
use serde_json::{json, Value};

use super::build::iso_dir;
use super::command_spec;
use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::operation::{require, Operation};
use super::out::{self, Action};
use super::signed::Signed;
use super::target::{Target, TargetKind, Targets};
use super::words::{speaker, Speaker};

mod patience;

use patience::{Patience, Shut, Then};

/// The release-signing public keys compiled into the image (§4.9: current and next). `AZLIN_RELEASE_PUBKEY`
/// at build time, comma-separated base64.
pub const RELEASE_PUBKEYS: Option<&str> = option_env!("AZLIN_RELEASE_PUBKEY");

/// The approver lists this azctl was built with (`AZLIN_APPROVERS_ANCHOR`), as the images of its
/// release: where it starts to read the chain of the lists of an environment.
pub fn approver_anchors() -> Vec<azlin_proto::approval::Anchor> {
    azlin_proto::approval::Anchor::compiled(option_env!("AZLIN_APPROVERS_ANCHOR"))
}

/// The keys this azctl verifies images and permissions with: the compiled-in ones and, in a dev
/// build only, the sealed dev key's public half and this environment's run key (ctl/relkey.rs).
pub fn trusted_pubkeys() -> Vec<String> {
    // a release build neither trusts nor makes the dev keys
    let dev_build = cfg!(feature = "dev");
    let state = super::dev::state_dir();
    let mut dev: Vec<String> = Vec::new();
    if dev_build {
        dev.extend(super::relkey::dev_public_key(&state));
        #[expect(
            clippy::disallowed_methods,
            reason = "ARCH30-3 B fails closed: a run key that cannot be looked at is left out of the trusted keys (dev builds only), and an image it signed is refused"
        )]
        if state.join(super::relkey::RUN_KEY).exists() {
            dev.extend(super::relkey::run_key(&state).ok().map(|k| k.public()));
        }
    }
    trusted_keys_from(RELEASE_PUBKEYS, dev, dev_build)
}

/// The release keys of `compiled` (`AZLIN_RELEASE_PUBKEY`, comma-separated; production keys only,
/// a test key among them counts nowhere), and in a dev build the local `dev` keys: only there may a
/// key from the state directory sign what azctl verifies.
pub fn trusted_keys_from(compiled: Option<&str>, dev: Vec<String>, dev_build: bool) -> Vec<String> {
    let compiled = compiled
        .unwrap_or("")
        .split(',')
        .map(|k| k.trim().to_string());
    let mut v = azlin_proto::relkey::release_only(compiled.collect());
    if dev_build {
        v.extend(dev);
    }
    v
}

/// The git program in the source checkout `iso`, for the release's commit and tag: a missing git
/// is named (ctl/git.rs).
fn git(iso: &Path, args: &[&str]) -> anyhow::Result<String> {
    super::git::run(
        Some(iso),
        args,
        "commit and tag the release in the source checkout",
    )
}

/// The release file of a tag (`iso/releases/<tag>/release.toml`): the release decisions every
/// manifest of the tag carries, so CI and the owner's rebuild write the same bytes.
pub fn release_file(floor: &str, min_from: &str, approvers_min: u64) -> String {
    let protocol = azlin_proto::raft::PROTOCOL;
    format!(
        "# The release decisions of this tag, copied into every image manifest built from it.\n\
         # floor: the lowest version a node that ran this release may ever run again (a downgrade\n\
         # permission cannot go below it). min_from: the lowest version that hands over to it directly.\n\
         # approvers_min: the lowest approver list a node running it accepts. protocol: the Raft\n\
         # protocol its source speaks; a later release's floor never goes below its first release.\n\
         floor = \"{floor}\"\nmin_from = \"{min_from}\"\napprovers_min = {approvers_min}\nprotocol = {protocol}\n"
    )
}

/// The lowest floor release `tag` may take (C06, ARCH27 RF4 f): the first release that speaks
/// `protocol` (this source's Raft protocol) among `earlier` (the releases committed before it,
/// each with the protocol its file names; none: a file from before the field, an older
/// protocol), or `tag` itself when it is the first. A node that ran a release of a protocol may
/// have logged entries of it, which a release of an older protocol cannot read: its state machine
/// stops at the first one. So no floor goes below the release that raised the protocol.
pub fn protocol_floor(earlier: &[(String, Option<u32>)], tag: &str, protocol: u32) -> String {
    earlier
        .iter()
        .filter(|(t, p)| {
            p.is_some_and(|p| p >= protocol)
                && release::version_key(t).is_some()
                && release::is_downgrade(t, tag)
        })
        .min_by_key(|(t, _)| release::version_key(t))
        .map(|(t, _)| t.clone())
        .unwrap_or_else(|| tag.to_string())
}

/// Refuses a `floor` for release `tag` below [`protocol_floor`] (C06).
pub fn check_protocol_floor(
    earlier: &[(String, Option<u32>)],
    tag: &str,
    floor: &str,
    protocol: u32,
) -> anyhow::Result<()> {
    let lowest = protocol_floor(earlier, tag, protocol);
    if release::is_downgrade(floor, &lowest) {
        return Err(out::err(
            out::USAGE,
            format!(
                "floor {floor} is below {lowest}, the first release that speaks Raft protocol \
                 {protocol}: a node that ran {tag} may have logged entries a release below \
                 {lowest} cannot read (its state machine would stop at the first one); take \
                 --floor {lowest} or later"
            ),
        ));
    }
    Ok(())
}

/// The releases committed under `iso/releases/` other than `tag`, each with the Raft protocol its
/// release file names (none: a file from before the field, or one that does not read).
fn committed_releases(iso: &Path, tag: &str) -> Vec<(String, Option<u32>)> {
    #[derive(serde::Deserialize)]
    struct Protocol {
        #[serde(default)]
        protocol: Option<u32>,
    }
    let Ok(dirs) = std::fs::read_dir(iso.join("releases")) else {
        return Vec::new();
    };
    dirs.filter_map(Result::ok)
        .filter_map(|d| {
            let name = d.file_name().to_str()?.to_string();
            (name != tag).then_some(())?;
            let text = std::fs::read_to_string(d.path().join("release.toml")).ok()?;
            let p = toml::from_str::<Protocol>(&text)
                .ok()
                .and_then(|p| p.protocol);
            Some((name, p))
        })
        .collect()
}

/// The release's commit and its tag: the commit holds the release file ONLY (a pathspec), so
/// whatever else is staged in the source checkout - a half-done change, a file `git add -p` left -
/// stays staged and is not in the commit the tag names and CI builds (REVIEW28 C1-14).
fn commit_and_tag(iso: &Path, tag: &str) -> anyhow::Result<()> {
    let path = format!("releases/{tag}");
    git(iso, &["add", &path])?;
    git(
        iso,
        &[
            "commit",
            "-q",
            "-m",
            &format!("release {tag}: the release decisions"),
            "--",
            &path,
        ],
    )?;
    git(
        iso,
        &["tag", "-a", tag, "-m", &format!("Azlin Storage {tag}")],
    )?;
    Ok(())
}

/// `release prepare <tag> --floor <v> --min-from <v> [--approvers-min <n>]`: the release file
/// committed and the tag set on that commit; CI builds the tag (`gh workflow run iso-image.yml`),
/// the owner's machine builds it again.
pub fn prepare(
    tag: &str,
    floor: &str,
    min_from: &str,
    approvers_min: u64,
    yes: bool,
) -> anyhow::Result<()> {
    prepare_at(&iso_dir()?, tag, floor, min_from, approvers_min, yes)
}

/// [`prepare`] in the source folder `iso`.
fn prepare_at(
    iso: &Path,
    tag: &str,
    floor: &str,
    min_from: &str,
    approvers_min: u64,
    yes: bool,
) -> anyhow::Result<()> {
    let iso = iso.to_path_buf();
    ordered_tag(tag)?;
    let text = release_file(floor, min_from, approvers_min);
    azlin_proto::image::ReleaseFile::parse(&text, tag).map_err(|e| out::err(out::USAGE, e))?;
    let protocol = azlin_proto::raft::PROTOCOL;
    check_protocol_floor(&committed_releases(&iso, tag), tag, floor, protocol)?;
    let dir = iso.join("releases").join(tag);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("release.toml"), &text)?;
    say!(
        "{}: floor {floor}, min_from {min_from}, approvers_min {approvers_min}",
        dir.display()
    );
    anyhow::ensure!(
        confirm(&format!("commit releases/{tag} and tag {tag}?"), yes)?,
        "cancelled"
    );
    commit_and_tag(&iso, tag)?;
    say!("committed and tagged {tag}; `git push origin {tag}`, then `gh workflow run iso-image.yml -f tag={tag}`");
    Ok(())
}

/// [`prepare`] from a window: the plan (`dry_run`) names the release file and the tag and
/// changes nothing; the run writes, commits and tags without a question (the confirm was the
/// window's). Sending the tag to GitHub is the build's first step (`setup::ci_build`).
///
/// # Errors
/// A tag that is no ordered version, release decisions that do not read, no source folder, git
/// refusing.
pub fn prepare_action(
    tag: &str,
    floor: &str,
    min_from: &str,
    approvers_min: u64,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let iso = iso_dir().map_err(|_| {
        out::err(
            out::NOT_CONFIGURED,
            "the system's source folder is not on this computer",
        )
    })?;
    prepare_action_at(&iso, tag, floor, min_from, approvers_min, dry_run)
}

/// [`prepare_action`] in the source folder `iso`.
fn prepare_action_at(
    iso: &Path,
    tag: &str,
    floor: &str,
    min_from: &str,
    approvers_min: u64,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let iso = iso.to_path_buf();
    let tag = tag.trim();
    ordered_tag(tag)?;
    let text = release_file(floor.trim(), min_from.trim(), approvers_min);
    azlin_proto::image::ReleaseFile::parse(&text, tag).map_err(|e| out::err(out::USAGE, e))?;
    let protocol = azlin_proto::raft::PROTOCOL;
    check_protocol_floor(&committed_releases(&iso, tag), tag, floor.trim(), protocol)?;
    let mut a = Action::new(
        "setup release-prepare",
        dry_run,
        format!("prepare the release {tag}"),
    );
    a.steps = vec![
        format!(
            "write the release decisions of {tag}: servers never go back below {}, a server on {} or newer updates to it directly, servers accept approver lists from number {approvers_min} on",
            floor.trim(),
            min_from.trim()
        ),
        format!("record them in the source folder and mark that state as {tag}"),
    ];
    if dry_run {
        a.finish(Value::Null);
        return Ok(a);
    }
    let dir = iso.join("releases").join(tag);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("release.toml"), &text)?;
    commit_and_tag(&iso, tag)?;
    a.finish(json!({ "tag": tag }));
    Ok(a)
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

/// A dev-channel image for the upgrade tests, live in the dev control database: a dummy kernel
/// for this machine's arch covering the VM profile of its arch (the profile the dev nodes run as),
/// signed with this run's key (ctl/relkey.rs) or, with `bad_signature`, with a key nobody trusts.
/// The process-mode nodes check its manifest and end, and the keeper starts them as the new release; nothing boots it.
pub async fn publish_test_image(
    ctl: &Ctl,
    version: &str,
    bad_signature: bool,
) -> anyhow::Result<()> {
    use azlin_proto::image::{Artifact, Channel, CoveredProfile, ImageManifest, FORMAT};
    let vm = super::vm::Target::native();
    let profile = super::profiles::get(vm.slug)?;
    let line = vm.image_slug();
    let kernel: Vec<u8> = (0..4096u32).map(|i| (i as u8).wrapping_mul(11)).collect();
    let m = ImageManifest {
        format: FORMAT.into(),
        image_slug: line.clone(),
        version: version.into(),
        arch: profile.arch.as_str().into(),
        cpu_baseline: profile.arch.baseline().as_str().into(),
        commit: "test".into(),
        source_date_epoch: 0,
        inputs: super::build::manifest_inputs(),
        channel: Channel::Dev,
        approvers_min: 0,
        trust: None,
        floor: None,
        min_from: None,
        drivers: profile.drivers(),
        firmware: vec![],
        profiles: vec![CoveredProfile {
            slug: profile.slug.clone(),
            devices_sha256: profile.devices_sha256(),
        }],
        artifacts: vec![Artifact::of("kernel", &kernel)],
    };
    let bytes = m.to_bytes();
    let key = if bad_signature {
        let mut seed = [0u8; 32];
        azlin_proto::random_bytes(&mut seed);
        azlin_proto::relkey::ReleaseKey::from_seed(azlin_proto::relkey::Purpose::Test, &seed)
            .map_err(anyhow::Error::msg)?
    } else {
        super::relkey::run_key(&super::dev::state_dir())?
    };
    let sig = azlin_proto::image::sign_image(&key, &bytes);
    let kid = key.key_id();
    super::profiles::register(ctl, std::slice::from_ref(&profile.slug), false).await?;
    for (seq, chunk) in kernel.chunks(release::BLOB_CHUNK).enumerate() {
        ctl.client
            .execute(
                "insert or replace into release_blobs(version, target, seq, bytes) values(?, ?, ?, ?)",
                vec![
                    version.into(),
                    azlin_proto::image::blob_target(&line, "kernel").into(),
                    azlin_proto::hrana::Value::Integer(seq as i64),
                    azlin_proto::hrana::Value::Blob(chunk.to_vec()),
                ],
            )
            .await?;
    }
    let now = azinit::util::now();
    let mut stmts = super::image::upload_rows(&m, &bytes, &sig, &kid, now);
    let id = "(select id from images where image_slug = ? and version = ?)";
    stmts.push(azlin_proto::hrana::Stmt::new(
        format!("update images set state = 'verified', verified_at = ? where id = {id}"),
        azlin_proto::args![now, line.clone(), version],
    ));
    stmts.push(azlin_proto::hrana::Stmt::new(
        format!("update images set state = 'active', activated_at = ? where id = {id}"),
        azlin_proto::args![now, line, version],
    ));
    // the upload, the verify and the activation of the image are one transaction (C2-8): a database
    // that refuses one writes none, so a test image is never left uploaded and not active
    ctl.client.transaction(&stmts).await?;
    Ok(())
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
    let images = ctl
        .rows(
            "select version, image_slug, activated_at from images where state = 'active' order by activated_at desc",
            vec![],
        )
        .await?;
    let mut published: Vec<ReleaseRow> = Vec::new();
    for r in &images {
        let version = r.get("version").cloned().unwrap_or_default();
        let slug = r.get("image_slug").cloned().unwrap_or_default();
        let at = r
            .get("activated_at")
            .and_then(|a| a.parse().ok())
            .unwrap_or(0);
        match published.iter_mut().find(|p| p.version == version) {
            Some(p) => p.targets.push(slug),
            None => published.push(ReleaseRow {
                version,
                created_at: at,
                targets: vec![slug],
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

/// A version with active images: what `rollout start` and `rollback` accept.
#[derive(Debug, Clone, Serialize)]
pub struct ReleaseRow {
    pub version: String,
    /// When its newest image went live.
    pub created_at: i64,
    /// The image lines active at this version (`generic-x86-v1`); the name is contract 1's.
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
    blocks: &[Signed<Block>],
    nodes: &[Signed<Node>],
    statuses: &[NodeStatus],
    version: &str,
) -> Vec<RolloutStep> {
    let mut out = Vec::new();
    for b in blocks {
        let mut bnodes: Vec<&Signed<Node>> = nodes.iter().filter(|n| n.block_id == b.id).collect();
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

/// The profiles an active image at `version` covers.
async fn covered_profiles(ctl: &Ctl, version: &str) -> anyhow::Result<Vec<String>> {
    Ok(ctl
        .rows(
            "select distinct p.slug from images i join image_profiles p on p.image_id = i.id \
             where i.version = ? and i.state = 'active'",
            azlin_proto::args![version],
        )
        .await?
        .iter()
        .filter_map(|r| r.get("slug").cloned())
        .collect())
}

/// The nodes of `targets` no active image at `version` covers (their profile, or none named):
/// a rollout or rollback naming them is refused before any row changes.
pub fn uncovered(targets: &[&Signed<Node>], covered: &[String]) -> Vec<String> {
    targets
        .iter()
        .filter(|n| n.profile.as_ref().is_none_or(|p| !covered.contains(p)))
        .map(|n| {
            format!(
                "{} ({})",
                n.name,
                n.profile.clone().unwrap_or_else(|| "no profile".into())
            )
        })
        .collect()
}

/// Refuses `version` when an active image does not cover every node of `targets`.
async fn image_gate(ctl: &Ctl, version: &str, targets: &[&Signed<Node>]) -> anyhow::Result<()> {
    let covered = covered_profiles(ctl, version).await?;
    let missing = uncovered(targets, &covered);
    if !missing.is_empty() {
        return Err(out::err(
            out::NOT_FOUND,
            format!(
                "no active image at {version} covers {}: `azctl image activate` first",
                missing.join(", ")
            ),
        ));
    }
    Ok(())
}

/// `release allow-downgrade <version>`: a downgrade permission for `version`, signed with the
/// release key and written to `out`. Nodes stage a release below their floor only with it, so it
/// is made where releases are signed, never by Turso or by a node.
pub fn allow_downgrade(
    version: &str,
    out: &Path,
    dev: bool,
    pass: super::relkey::Passphrase,
) -> anyhow::Result<String> {
    ordered_tag(version)?;
    let key = super::relkey::signer(&super::dev::state_dir(), dev, pass)?;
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
    image_gate(ctl, version, &targets).await?;
    let block_of = |n: &Node| {
        blocks
            .iter()
            .find(|b| b.id == n.block_id)
            .map(|b| b.name.clone())
            .unwrap_or_default()
    };
    let mut a = Action::destroying(
        "rollback",
        dry_run,
        format!("Roll {} node(s) back to {version} at once", targets.len()),
        Targets::of(targets.iter().map(|n| {
            Target::own(
                TargetKind::Node,
                format!(
                    "node {} of {}: rolled back to {version} at once",
                    n.name,
                    block_of(n)
                ),
            )
        })),
    );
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
    // a rollback does not wait for a rollout it is the way out of: it takes the lease over, and
    // the rollout stops at its next proof (ARCH28 RF22, X-AR1-7). The row's lease, taken here and
    // not by the admission: the take-over stops the rollout, so it comes after the question above
    // (`LeaseMode::TakesOverAfterConfirm`)
    let inner = command_spec::admit_inside(ctl, "rollback", "").await?;
    let op = inner.held()?;
    let done: anyhow::Result<Action> = async {
        if let (true, Some(permission)) = (ordered, permission) {
            for n in &targets {
                let body = json!({ "version": version, "permission": permission });
                match super::sites::admin_post(
                    ops,
                    n,
                    azlin_proto::admin_doc::Route::AllowDowngrade.path(),
                    body,
                )
                .await
                {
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
            // the proof, node by node: a run that lost the lease sets no more
            op.own(ctl, Vec::new()).await?;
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
    .await;
    inner.end().await;
    done
}

/// The operator's view of the environment `ctl` talks to (the admin endpoints, for the anchors).
fn rollout_ops(ctl: &Ctl) -> anyhow::Result<super::ops::Ops> {
    let cfg = CtlConfig::load().unwrap_or_default();
    super::ops::Ops::new(cfg, ctl.env.clone())
}

/// How a wait for a node ended. A halt and a time-out both stop the rollout, but only a time-out
/// takes the release off the node's row ([`clears_the_row`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waited {
    /// The node is where the wait wanted it.
    Reached,
    /// The time ran out before the node ran the release.
    TimedOut,
    /// The node ran the release, and was not ready and healthy for the soak before the time ran
    /// out (REVIEW28 X-AR6-40b8b0e7-3: this was `TimedOut` too, and the stop said "did not reach").
    Unhealthy,
    /// The operator halted rollouts while the wait ran.
    Halted,
}

/// Whether a rollout that stops after `waited` must clear the node's `desired_release`. A time-out
/// must (the node did not run the release, or did not stay healthy on it): the row keeps asking
/// for a release the node did not hold, and when init rolls the node back, or the node restarts,
/// the old release read the row and handed the node over to the same bad release again (REVIEW28
/// B2-2). A halt leaves the row as the operator's halt left it: the operator decides what the
/// nodes should do next (`azctl rollback`).
fn clears_the_row(waited: Waited) -> bool {
    matches!(waited, Waited::TimedOut | Waited::Unhealthy)
}

/// What became of the node's `desired_release` when a stopped rollout cleared it.
#[derive(Debug)]
enum Cleared {
    /// It named the release and is cleared.
    Done,
    /// It names another release now (a rollback, an operator): it was left as it is, and `String`
    /// says what the row held (X-AR1-1).
    Left(String),
    /// The write failed.
    Failed(anyhow::Error),
}

/// The error a stopped rollout ends with. `cleared` says what became of the node's row when it was
/// cleared (`None`: it was not); `waited` why it stopped.
fn rollout_stopped(
    block: &str,
    node: &str,
    version: &str,
    waited: Waited,
    cleared: Option<&Cleared>,
) -> String {
    let why = match waited {
        Waited::Unhealthy => format!("it ran {version} but was not ready and healthy in time"),
        _ => format!("it did not reach {version}"),
    };
    match cleared {
        None => format!("rollout stopped at {block}/{node}"),
        Some(Cleared::Done) => format!(
            "rollout stopped at {block}/{node}: {why}; its desired_release is cleared, so it is not handed over to {version} again"
        ),
        Some(Cleared::Left(held)) => format!(
            "rollout stopped at {block}/{node}: {why}; its desired_release names {held} now, not {version}, and was left as it is"
        ),
        Some(Cleared::Failed(e)) => format!(
            "rollout stopped at {block}/{node}: desired_release could NOT be cleared, the node still \
             asks for {version} ({e:#}); set it to the release the node runs (`azctl rollback`)"
        ),
    }
}

/// Waits until `node` reports `version`, ready or not (a release build without an anchor trusts no
/// generation until the rollout anchors it, AZLINSEC17 fix 6); how it ended otherwise.
async fn wait_for_release(
    ctl: &Ctl,
    op: &Operation,
    node_id: i64,
    name: &str,
    version: &str,
    wait_secs: u64,
) -> anyhow::Result<Waited> {
    let started = std::time::Instant::now();
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        op.checkpoint()?;
        if halted(ctl).await? {
            say!("{name}: rollout halted while waiting");
            return Ok(Waited::Halted);
        }
        let st = ctl.statuses().await?;
        let running = |s: &&NodeStatus| s.node_id == node_id;
        let release = st.iter().find(running).and_then(|s| s.release.clone());
        if release.as_deref() == Some(version) {
            return Ok(Waited::Reached);
        }
        if started.elapsed() > Duration::from_secs(wait_secs) {
            let shown = release.unwrap_or_else(|| "-".into());
            say!("{name}: not on {version} after {wait_secs} s (reports {shown})");
            return Ok(Waited::TimedOut);
        }
    }
}

/// Waits until `node` reports `version` and ready, then for `soak` healthy seconds (§7.6); how it
/// ended otherwise.
async fn wait_for_node(
    ctl: &Ctl,
    op: &Operation,
    node_id: i64,
    name: &str,
    version: &str,
    wait_secs: u64,
    soak_secs: u64,
) -> anyhow::Result<Waited> {
    let started = std::time::Instant::now();
    let mut healthy_since: Option<std::time::Instant> = None;
    loop {
        tokio::time::sleep(Duration::from_secs(if soak_secs < 30 { 1 } else { 5 })).await;
        op.checkpoint()?;
        if halted(ctl).await? {
            say!("{name}: rollout halted while waiting");
            return Ok(Waited::Halted);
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
                return Ok(Waited::Reached);
            }
        } else {
            healthy_since = None;
        }
        if started.elapsed() > Duration::from_secs(wait_secs) {
            say!(
                "{name}: not on {version}, ready and healthy for {soak_secs} s after {wait_secs} s (reports {}); stopping the rollout",
                mine.and_then(|s| s.release.clone())
                    .unwrap_or_else(|| "-".into())
            );
            return Ok(Waited::Unhealthy);
        }
    }
}

/// What a node says about its pieces in its last heartbeat.
#[derive(Debug, Clone, PartialEq)]
enum HomeReport {
    /// It has no placed storage, so nothing of it lies elsewhere.
    NoPlacedStorage,
    /// Nothing that says something about now.
    TooOldOrDamaged,
    Fresh(Box<PgHealth>),
}

/// The report of each of `nodes`, with its name.
async fn home_reports(ctl: &Ctl, nodes: &[&Node]) -> anyhow::Result<Vec<(String, HomeReport)>> {
    let speakers: Vec<Speaker> = nodes.iter().filter_map(|n| speaker(n)).collect();
    let words = ctl.words_by(&speakers).await?;
    Ok(nodes
        .iter()
        .map(|node| {
            let word = u64::try_from(node.id).ok().and_then(|id| words.get(&id));
            (node.name.clone(), home_report(word))
        })
        .collect())
}

/// What `word` says about the pieces. One that is old or that the server did not sign says nothing about now.
fn home_report(word: Option<&Result<Word, NoWord>>) -> HomeReport {
    match word {
        Some(Ok(word)) if word.within(SETTLED_FRESH) => match &word.facts().placed {
            PlacedPieces::NoneHere => HomeReport::NoPlacedStorage,
            PlacedPieces::Report(health) => HomeReport::Fresh(health.clone()),
        },
        Some(Ok(_) | Err(_)) | None => HomeReport::TooOldOrDamaged,
    }
}

/// The servers for whose pieces the next update has to wait, and why. A server's last look counts only if it knew the
/// newest change of who is away: one from before that knows nothing of what was written around the server that was away.
/// A server that is alone goes down whole, so nothing is waited for.
fn pieces_away(reports: &[(String, HomeReport)]) -> Vec<String> {
    let placed = reports
        .iter()
        .filter(|(_, r)| *r != HomeReport::NoPlacedStorage)
        .count();
    if placed < 2 {
        return Vec::new();
    }
    let newest = reports
        .iter()
        .filter_map(|(_, r)| match r {
            HomeReport::Fresh(h) => h.away,
            HomeReport::NoPlacedStorage | HomeReport::TooOldOrDamaged => None,
        })
        .max();
    let why = |r: &HomeReport| match r {
        HomeReport::NoPlacedStorage => None,
        HomeReport::TooOldOrDamaged => Some("no new word about its pieces"),
        HomeReport::Fresh(h) if !h.settled => Some("pieces on their way home"),
        HomeReport::Fresh(h) if h.away.is_none() || h.away != newest => {
            Some("has not looked at its pieces since somebody was away")
        }
        HomeReport::Fresh(_) => None,
    };
    reports
        .iter()
        .filter_map(|(name, r)| why(r).map(|why| format!("{name}: {why}")))
        .collect()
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
    command_spec::within(ctl, "rollout start", "", dry_run, |admitted| async move {
        rollout_held(ctl, version, block, dry_run, yes, wait, admitted.op()).await
    })
    .await
}

/// [`rollout`] under the lease of the run that calls it (`op`: none for a plan): `rollout start`
/// takes the lease of its row by its admission, before its arm runs, so one rollout runs at a time
/// and none beside a token-master rotation (ARCH28 RF22, X-AR1-6, X-AR1-7).
pub async fn rollout_held(
    ctl: &Ctl,
    version: &str,
    block: Option<&str>,
    dry_run: bool,
    yes: bool,
    wait: Option<(u64, u64)>,
    op: Option<&Operation>,
) -> anyhow::Result<Action> {
    if halted(ctl).await? {
        return Err(out::err(
            out::REFUSED,
            "rollouts are halted (`azctl rollout status`, `azctl rollout resume`)",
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
    let targets: Vec<&Signed<Node>> = nodes
        .iter()
        .filter(|n| order.iter().any(|s| s.node_id == n.id))
        .collect();
    image_gate(ctl, version, &targets).await?;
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
    // one rollout at a time, and none beside a token-master rotation: the signing below puts the
    // keychain's generation on every row, and a rotation that retires one meanwhile would leave
    // rows signed by the generation it retires (ARCH28 RF22, X-AR1-6, X-AR1-7): the row's lease
    let op = require(op)?;
    async {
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
            // the gate (§7.6): every node of the block ready and nothing repair can still rebuild,
            // by the rule the node's own gate uses (ARCH27 K1-5: a lost chunk held it for good);
            // heartbeats arrive every 30 s (10 s in dev), so the gate is polled for up to two minutes
            // The pieces of all servers must be at home too, which takes as long as the repair does, so for them the
            // rollout waits as long as for a node. The node asks the other servers itself before it goes down.
            let healthy_in = Duration::from_secs(120);
            let home_in = Duration::from_secs(wait.map_or(0, |(secs, _)| secs));
            let mut patience = Patience::new(std::time::Instant::now(), healthy_in, home_in);
            let mut said = false;
            let unhealthy = loop {
                op.checkpoint()?;
                let statuses = ctl.statuses().await?;
                let mut unhealthy: Vec<String> = nodes
                    .iter()
                    .filter(|x| x.block_id == b.id)
                    .filter_map(|x| {
                        // K5-2: only a reported 0 is "nothing missing"; an unread count (-1) or
                        // none keeps the gate closed
                        let blockers = statuses.iter().find(|s| s.node_id == x.id).map_or_else(
                            || vec!["no heartbeat".to_string()],
                            |s| s.rollout_blockers(),
                        );
                        (!blockers.is_empty())
                            .then(|| format!("{}: {}", x.name, blockers.join(", ")))
                    })
                    .collect();
                let shut = if unhealthy.is_empty() {
                    Shut::PiecesAway
                } else {
                    Shut::NotHealthy
                };
                let of_block: Vec<&Node> = nodes
                    .iter()
                    .filter(|x| x.block_id == b.id)
                    .map(|x| &**x)
                    .collect();
                unhealthy.extend(pieces_away(&home_reports(ctl, &of_block).await?));
                if unhealthy.is_empty() {
                    break unhealthy;
                }
                match patience.after(shut, std::time::Instant::now()) {
                    Then::LooksAgain => {}
                    Then::GivesUp => break unhealthy,
                }
                if !said {
                    said = true;
                    say!(
                        "{}: gate closed ({}); waiting",
                        b.name,
                        unhealthy.join(", ")
                    );
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            };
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
            // the proof, node by node: a run whose lease a rollback took sets no more
            op.own(ctl, Vec::new()).await?;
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
            let reached =
                wait_for_release(ctl, op, step.node_id, &step.node, version, wait_secs).await?;
            if reached == Waited::Reached {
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
            let waited = if reached == Waited::Reached {
                wait_for_node(
                    ctl,
                    op,
                    step.node_id,
                    &step.node,
                    version,
                    wait_secs,
                    soak_secs,
                )
                .await?
            } else {
                reached
            };
            if waited != Waited::Reached {
                // the row still asks for a release the node did not reach: when init rolls the node
                // back, the old release would read it and hand the node over to the same release
                // again (REVIEW28 B2-2). `--no-wait` rollouts cannot clear anything (azctl is gone
                // by then): the node's own memory of its hand-overs is what stops those.
                let cleared = if clears_the_row(waited) {
                    Some(clear_release(ctl, step.node_id, version).await)
                } else {
                    None
                };
                ctl.log_done(
                    "ctl",
                    "rollout-stopped",
                    Some(&format!(
                        "{} {}: {}{version}{}",
                        b.name,
                        step.node,
                        match waited {
                            Waited::Halted => "halted before it reached ",
                            Waited::Unhealthy => "was not ready and healthy on ",
                            _ => "did not reach ",
                        },
                        match &cleared {
                            None => String::new(),
                            Some(Cleared::Done) => "; desired_release cleared".to_string(),
                            Some(Cleared::Left(held)) => {
                                format!("; desired_release left as it is ({held})")
                            }
                            Some(Cleared::Failed(_)) => "; desired_release NOT cleared".to_string(),
                        }
                    )),
                )
                .await;
                anyhow::bail!(
                    "{}",
                    rollout_stopped(&b.name, &step.node, version, waited, cleared.as_ref())
                );
            }
        }
        ctl.log_done("ctl", "rollout-done", Some(version)).await;
        say!("rollout of {version} complete");
        a.finish(json!({ "set": set, "complete": true }));
        Ok(a)
    }
    .await
}

/// Takes the release off the node's row after a rollout stopped at it, only while the row still
/// names `version` (REVIEW28 X-AR1-1): a `rollback` that set the row to the release the node
/// should go back to, or an operator who set it by hand, between the rollout's wait and its
/// clear, is not undone by it. The check and the write are one transaction on the row's version.
async fn clear_release(ctl: &Ctl, node_id: i64, version: &str) -> Cleared {
    let mut with = azlin_proto::hrana::Tx::new();
    with.check(
        azlin_proto::hrana::Check::Exists(
            // gate:rows-of-servers allow: a condition of the write that follows it, which checks the row's signature itself; the answer goes nowhere else
            "select 1 from nodes where id = ? and desired_release = ?".into(),
            azlin_proto::args![node_id, version],
        ),
        "the row names another release now",
    );
    match ctl
        .node_change_with(node_id, &with, |row| row.desired_release = None)
        .await
    {
        Ok(azlin_proto::rowsig::NodeWrite::Written(_)) => Cleared::Done,
        Ok(azlin_proto::rowsig::NodeWrite::Refused(_)) => {
            // the check found another value; a failed read of it says so, it is not "no release"
            let held = match ctl.signed_node(node_id).await {
                Ok(node) => node
                    .desired_release
                    .clone()
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| "no release".to_string()),
                Err(e) => format!("a release that could not be read ({e:#})"),
            };
            Cleared::Left(held)
        }
        Ok(azlin_proto::rowsig::NodeWrite::NoNode) => {
            Cleared::Failed(anyhow::anyhow!("the node's row is gone"))
        }
        Err(e) => Cleared::Failed(e),
    }
}

#[cfg(test)]
mod tests {
    use super::trusted_keys_from;

    /// Server c was away and is back, and both others took pieces for it. RED when the rollout goes on after "settled"
    /// from a look that was before the return.
    #[test]
    fn the_rollout_waits_for_the_pieces_of_every_server() {
        use super::{pieces_away, HomeReport};
        use azlin_proto::pghealth::{AwayMark, PgHealth};
        let report = |settled: bool, knew: Option<u64>| {
            HomeReport::Fresh(Box::new(PgHealth {
                settled,
                away: knew.map(AwayMark::at),
                ..PgHealth::default()
            }))
        };
        let waits_for = |b: HomeReport| {
            let named = |name: &str, r: HomeReport| (name.to_string(), r);
            let a = report(true, Some(200));
            let c = report(true, Some(200));
            pieces_away(&[named("a", a), named("b", b), named("c", c)]).len()
        };
        assert_eq!(waits_for(report(true, Some(200))), 0);
        assert_eq!(waits_for(report(false, Some(200))), 1);
        assert_eq!(waits_for(report(true, Some(190))), 1);
        assert_eq!(waits_for(report(true, None)), 1);
        assert_eq!(waits_for(HomeReport::TooOldOrDamaged), 1);
        // b is the first that heard of the newest change
        assert_eq!(waits_for(report(true, Some(210))), 2);
        // one server alone goes down whole
        let alone = [("a".to_string(), report(false, None))];
        assert!(pieces_away(&alone).is_empty());
        let block = ("b".to_string(), HomeReport::NoPlacedStorage);
        assert!(pieces_away(&[block.clone(), block]).is_empty());
    }

    /// K5-2: the rollout gate takes only a reported 0 as "nothing missing". A node whose meta.db
    /// did not read reports -1 (unknown); before the fix it reported 0 and the gate opened, and a
    /// count read as `unwrap_or(0)` here opened it for a node that reported nothing.
    #[test]
    fn k5_2_an_unknown_missing_count_keeps_the_rollout_gate_closed() {
        use azlin_proto::control::{NodeStatus, MISSING_UNKNOWN};
        let status = |missing: Option<i64>| NodeStatus {
            node_id: 1,
            ready: true,
            missing_pieces: missing,
            ..Default::default()
        };
        assert!(
            status(Some(0)).rollout_blockers().is_empty(),
            "setup: a whole node passes"
        );
        assert!(!status(Some(3)).rollout_blockers().is_empty());
        assert!(
            !status(Some(MISSING_UNKNOWN)).rollout_blockers().is_empty(),
            "K5-2: an unread missing count opens the gate"
        );
        assert!(
            !status(None).rollout_blockers().is_empty(),
            "K5-2: a node that reported no count opens the gate"
        );
        let not_ready = NodeStatus {
            ready: false,
            ..status(Some(0))
        };
        assert!(!not_ready.rollout_blockers().is_empty(), "not ready");
    }

    /// ARCH27 K1-10 (RF6): the heartbeat reported the block store's missing pieces plus the
    /// placement groups short of shards as one `missing_pieces`; now the groups come from the
    /// node's `pg_health` report, and the release gate reads them as their own fact. A report
    /// that does not decode holds the gate (K5-2), a node without placed storage has none.
    #[test]
    fn k1_10_the_release_gate_counts_short_placement_groups_from_their_own_report() {
        use azlin_proto::control::{pg_short_groups, NodeStatus, MISSING_UNKNOWN};
        use azlin_proto::pghealth::PgHealth;
        let mut h = PgHealth::default();
        h.histogram.pgs[6] = 100;
        let whole = serde_json::to_string(&h).unwrap();
        h.histogram.pgs[5] = 2;
        let short = serde_json::to_string(&h).unwrap();
        assert_eq!(pg_short_groups(Some(&whole)), Some(0));
        assert_eq!(pg_short_groups(Some(&short)), Some(2));
        assert_eq!(pg_short_groups(Some("{")), Some(MISSING_UNKNOWN));
        assert_eq!(pg_short_groups(None), None, "block store: no groups");
        let status = |pg: Option<&str>| NodeStatus {
            node_id: 1,
            ready: true,
            missing_pieces: Some(0),
            pg_short_groups: pg_short_groups(pg),
            ..Default::default()
        };
        assert!(status(Some(&whole)).rollout_blockers().is_empty());
        assert!(status(None).rollout_blockers().is_empty());
        let held = status(Some(&short)).rollout_blockers();
        assert!(
            held.iter().any(|b| b.contains("2 placement group")),
            "K1-10: short groups hold the gate: {held:?}"
        );
        assert!(!status(Some("{")).rollout_blockers().is_empty());
        assert_eq!(
            status(Some(&short)).repair_left(),
            azlin_proto::control::Count::Known(2),
            "the repair-stuck alert's work"
        );
    }

    /// The local dev key signs test releases on a developer's machine. Only a dev build trusts it:
    /// a release-configured azctl that also trusted whatever key sits in its state directory
    /// would verify and publish a release signed by any process that wrote that file.
    #[test]
    fn only_a_dev_build_trusts_the_local_dev_key() {
        use azlin_proto::relkey::{fixture, Purpose};
        let key = |n: u8| fixture(Purpose::Release, n).1;
        let dev = vec![fixture(Purpose::Test, 9).1];
        let two = format!("{}, {}", key(1), key(2));
        assert_eq!(
            trusted_keys_from(Some(&two), dev.clone(), false),
            [key(1), key(2)]
        );
        // a test key that was compiled in by mistake counts nowhere
        let slipped = format!("{two},{}", dev[0]);
        assert_eq!(
            trusted_keys_from(Some(&slipped), dev.clone(), false),
            [key(1), key(2)]
        );
        assert_eq!(
            trusted_keys_from(Some(&key(1)), dev.clone(), true),
            [key(1), dev[0].clone()]
        );
        assert!(trusted_keys_from(None, dev, false).is_empty());
    }

    /// K10 (BuildKind): the keys this azctl verifies with, as the binary takes them: the state
    /// folder's dev key and run key count exactly in a dev build; a release build trusts the
    /// compiled-in keys only, whatever sits in that folder.
    #[test]
    fn k10_trusted_pubkeys_take_the_state_folder_s_keys_exactly_in_a_dev_build() {
        use super::super::relkey::{DEV_PUB, RUN_KEY};
        let dir = tempfile::tempdir().unwrap();
        let public = |b: u8| azlin_proto::relkey::fixture(azlin_proto::relkey::Purpose::Test, b).1;
        std::fs::write(dir.path().join(DEV_PUB), public(1)).unwrap();
        std::fs::write(dir.path().join(RUN_KEY), azlin_proto::b64(&[2u8; 32])).unwrap();
        let io = crate::Io::new(std::io::sink(), std::io::sink())
            .with_var("AZLIN_DEV_STATE", dir.path().display().to_string());
        let (_run, _entered) = crate::ctx::begin(io);
        let keys = super::trusted_pubkeys();
        let dev = cfg!(feature = "dev");
        assert_eq!(keys.contains(&public(1)), dev, "the dev key: {keys:?}");
        assert_eq!(keys.contains(&public(2)), dev, "the run key: {keys:?}");
    }

    /// K10 (BuildKind): `release key new --dev` (the Setup page's) makes the dev key exactly in a
    /// dev build of azctl; a release build refuses before it writes a file.
    #[test]
    fn k10_only_a_dev_build_makes_a_dev_key() {
        let dir = tempfile::tempdir().unwrap();
        let io = crate::Io::new(std::io::sink(), std::io::sink())
            .with_var("AZLIN_DEV_STATE", dir.path().display().to_string());
        let (_run, _entered) = crate::ctx::begin(io);
        let share_b = dir.path().join("b.sealed");
        let share_c = dir.path().join("c.txt");
        let made = super::super::setup::release_key_new(
            &share_b.display().to_string(),
            &share_c.display().to_string(),
            Some(r#"{"key": "the dev key's own words", "share": "share b has other words"}"#),
            false,
        );
        let dev = cfg!(feature = "dev");
        assert_eq!(made.is_ok(), dev, "{:?}", made.as_ref().err());
        assert_eq!(
            dir.path().join(super::super::relkey::DEV_SEALED).exists(),
            dev
        );
        assert_eq!(share_b.exists(), dev);
    }

    /// The release decisions are a file of the tag, which the build copies into the manifest.
    #[test]
    fn the_release_file_of_a_tag_parses_as_the_build_reads_it() {
        let text = super::release_file("v1.1.0", "v1.0.0", 1);
        let f = azlin_proto::image::ReleaseFile::parse(&text, "v1.2.0").unwrap();
        assert_eq!(
            (f.floor.as_str(), f.min_from.as_str(), f.approvers_min),
            ("v1.1.0", "v1.0.0", 1)
        );
        assert_eq!(f.protocol, Some(azlin_proto::raft::PROTOCOL));
    }

    /// C06 (ARCH27 RF4 f): the version gate covered an entry's encoding, not which releases a
    /// node may go back to. A release whose source raised the Raft protocol may log entries no
    /// release before it reads, so no later floor may go below it: `release prepare` refuses
    /// such a floor. The first release of a protocol takes itself as its floor; a release file
    /// from before the field counts as an older protocol.
    /// C06 (TESTREVIEW27 report 5, P3): `release prepare` itself, and the window's prepare, over a
    /// source folder whose v1.2.0 release speaks this source's protocol: a floor below it is
    /// refused before anything is written (a dry run too); a floor at it passes the dry run.
    #[test]
    fn c06_prepare_itself_refuses_a_floor_below_the_release_that_raised_the_protocol() {
        let dir = tempfile::tempdir().unwrap();
        let raised = dir.path().join("releases").join("v1.2.0");
        std::fs::create_dir_all(&raised).unwrap();
        std::fs::write(
            raised.join("release.toml"),
            format!(
                "floor = \"v1.2.0\"\nmin_from = \"v1.0.0\"\napprovers_min = 1\nprotocol = {}\n",
                azlin_proto::raft::PROTOCOL
            ),
        )
        .unwrap();
        let written = dir
            .path()
            .join("releases")
            .join("v1.3.0")
            .join("release.toml");
        let r = super::prepare_at(dir.path(), "v1.3.0", "v1.1.0", "v1.0.0", 1, true);
        assert!(r.is_err(), "C06: release prepare took a floor below v1.2.0");
        assert!(!written.exists(), "nothing written");
        let plan = super::prepare_action_at(dir.path(), "v1.3.0", "v1.1.0", "v1.0.0", 1, true);
        assert!(plan.is_err(), "C06: the window's plan took it");
        let ok = super::prepare_action_at(dir.path(), "v1.3.0", "v1.2.0", "v1.0.0", 1, true);
        assert!(ok.is_ok(), "{ok:?}");
        assert!(!written.exists(), "a dry run writes nothing");
    }

    #[test]
    fn c06_release_prepare_refuses_a_floor_below_the_release_that_raised_the_protocol() {
        let earlier = vec![
            ("v1.0.0".to_string(), None),
            ("v1.1.0".to_string(), Some(5)),
            ("v1.2.0".to_string(), Some(6)),
            ("v1.3.0".to_string(), Some(6)),
            ("v9.0.0".to_string(), Some(6)),
        ];
        assert_eq!(super::protocol_floor(&earlier, "v1.4.0", 6), "v1.2.0");
        assert!(
            super::check_protocol_floor(&earlier, "v1.4.0", "v1.1.0", 6).is_err(),
            "C06: a floor below the release that raised the protocol"
        );
        assert!(super::check_protocol_floor(&earlier, "v1.4.0", "v1.2.0", 6).is_ok());
        assert!(super::check_protocol_floor(&earlier, "v1.4.0", "v1.3.0", 6).is_ok());
        // the release that raises it takes itself as its floor
        let before = vec![
            ("v1.0.0".to_string(), None),
            ("v1.1.0".to_string(), Some(5)),
        ];
        assert_eq!(super::protocol_floor(&before, "v1.2.0", 6), "v1.2.0");
        assert!(super::check_protocol_floor(&before, "v1.2.0", "v1.1.0", 6).is_err());
        assert!(super::check_protocol_floor(&before, "v1.2.0", "v1.2.0", 6).is_ok());
        // releases after the tag do not count, nor unordered names
        let odd = vec![
            ("v-dev".to_string(), Some(6)),
            ("v2.0.0".to_string(), Some(6)),
        ];
        assert_eq!(super::protocol_floor(&odd, "v1.5.0", 6), "v1.5.0");
        // the files under iso/releases
        let dir = tempfile::tempdir().unwrap();
        for (tag, text) in [
            (
                "v1.0.0",
                "floor = \"v1.0.0\"\nmin_from = \"v1.0.0\"\napprovers_min = 1\n",
            ),
            (
                "v1.2.0",
                "floor = \"v1.2.0\"\nmin_from = \"v1.0.0\"\napprovers_min = 1\nprotocol = 6\n",
            ),
        ] {
            let d = dir.path().join("releases").join(tag);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("release.toml"), text).unwrap();
        }
        let mut got = super::committed_releases(dir.path(), "v1.3.0");
        got.sort();
        assert_eq!(
            got,
            vec![
                ("v1.0.0".to_string(), None),
                ("v1.2.0".to_string(), Some(6))
            ]
        );
    }

    /// A rollout names only nodes an active image covers: a node with another profile, or none,
    /// stops it before a row changes.
    #[test]
    fn every_target_node_needs_an_active_image_covering_its_profile() {
        let node = |name: &str, profile: Option<&str>| {
            crate::ctl::signed::Signed::for_test(azlin_proto::control::Node {
                id: 1,
                block_id: 1,
                slot: 0,
                name: name.into(),
                sign_pubkey: String::new(),
                mesh_id: String::new(),
                box_pubkey: String::new(),
                cluster_addr: String::new(),
                public_url: String::new(),
                desired_release: None,
                created_at: 0,
                ipv4: None,
                ipv6: None,
                site: None,
                profile: profile.map(String::from),
                datacenter: None,
            })
        };
        let (a, b, c) = (
            node("n1", Some("qemu-x86-v1-virtio")),
            node("n2", Some("t640-x86-v4-xfs12disk")),
            node("n3", None),
        );
        let covered = vec!["qemu-x86-v1-virtio".to_string()];
        assert!(super::uncovered(&[&a], &covered).is_empty());
        assert_eq!(super::uncovered(&[&a, &b, &c], &covered).len(), 2);
    }

    /// REVIEW28 B2-2: a rollout that stopped at a node that did not reach the release left the
    /// release on the node's row; init rolled the node back, the old release read the row and
    /// handed the node over to the same bad release again. A time-out takes the release off the
    /// row; a halt leaves the row as the operator's halt left it (the operator decides next).
    #[test]
    fn a_rollout_that_times_out_clears_the_row_and_one_that_is_halted_does_not() {
        use super::{clears_the_row, rollout_stopped, Cleared, Waited};
        assert!(clears_the_row(Waited::TimedOut));
        assert!(clears_the_row(Waited::Unhealthy));
        assert!(!clears_the_row(Waited::Halted));
        assert!(!clears_the_row(Waited::Reached));
        let halted = rollout_stopped("eu1", "n1", "v2", Waited::Halted, None);
        assert_eq!(halted, "rollout stopped at eu1/n1");
        let cleared = rollout_stopped("eu1", "n1", "v2", Waited::TimedOut, Some(&Cleared::Done));
        assert!(
            cleared.contains("did not reach v2") && cleared.contains("desired_release is cleared"),
            "{cleared}"
        );
        let failed = rollout_stopped(
            "eu1",
            "n1",
            "v2",
            Waited::TimedOut,
            Some(&Cleared::Failed(anyhow::anyhow!("turso is down"))),
        );
        assert!(
            failed.contains("NOT be cleared")
                && failed.contains("turso is down")
                && failed.contains("v2"),
            "{failed}"
        );
    }

    /// REVIEW28 X-AR6-40b8b0e7-3: `wait_for_node` also ends in `TimedOut`, when the node DID run
    /// the release and was not ready and healthy for the soak in time; the stop said "did not
    /// reach {version}", which is false. It says what happened now.
    #[test]
    fn x_ar6_40b8b0e7_3_a_node_that_ran_the_release_but_was_not_healthy_did_reach_it() {
        use super::{rollout_stopped, Cleared, Waited};
        let late = rollout_stopped("eu1", "n1", "v2", Waited::Unhealthy, Some(&Cleared::Done));
        assert!(
            !late.contains("did not reach"),
            "X-AR6-40b8b0e7-3: the node ran v2: {late}"
        );
        assert!(
            late.contains("ran v2") && late.contains("not ready and healthy"),
            "{late}"
        );
        let never = rollout_stopped("eu1", "n1", "v2", Waited::TimedOut, Some(&Cleared::Done));
        assert!(never.contains("did not reach v2"), "{never}");
        // a row that names another release is left, and the stop says so
        let left = rollout_stopped(
            "eu1",
            "n1",
            "v2",
            Waited::TimedOut,
            Some(&Cleared::Left("v1".to_string())),
        );
        assert!(
            left.contains("names v1 now, not v2") && left.contains("left as it is"),
            "{left}"
        );
    }

    /// REVIEW28 X-AR1-1: a rollout's time-out cleared `desired_release` without asking whether the
    /// row still named its release: a `rollback` that set it to the release the node should go back
    /// to, in the seconds between the wait and the clear, was undone. The clear is a compare-and-set
    /// on the row naming the version.
    #[test]
    fn x_ar1_1_a_timeout_clears_the_row_only_while_it_names_the_release() {
        use super::{clear_release, Cleared};
        use azlin_proto::node_toml::{Dev, Ports};
        let dir = tempfile::tempdir().unwrap();
        let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
        let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
        super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
            ctl.apply_schema().await.unwrap();
            let (block, key) = ctl
                .block_create("b1", "http://b1.test", 2, 1, "local")
                .await
                .unwrap();
            let (node, _) = ctl
                .node_add(
                    &block,
                    &key,
                    0,
                    "n1",
                    "10.0.0.1:7000",
                    "http://n1.test",
                    None,
                    None,
                    Some("a token".into()),
                    Ports::default(),
                    Vec::new(),
                    None,
                    Dev::default(),
                )
                .await
                .unwrap();
            let id = node.id;
            let held = |ctl: &super::super::control::Ctl| {
                let c = ctl.client.clone();
                async move {
                    c.query(
                        "select desired_release from nodes where id = ?",
                        azlin_proto::args![id],
                    )
                    .await
                    .unwrap()
                    .first()
                    .and_then(|r| r.opt_str("desired_release"))
                }
            };
            // the row names the release the rollout set: cleared
            ctl.node_change(node.id, |n| n.desired_release = Some("v2".into()))
                .await
                .unwrap();
            assert!(matches!(
                clear_release(&ctl, node.id, "v2").await,
                Cleared::Done
            ));
            assert_eq!(held(&ctl).await, None);
            // a rollback set it to v1 meanwhile: left as it is, and the stop says what it holds
            ctl.node_change(node.id, |n| n.desired_release = Some("v1".into()))
                .await
                .unwrap();
            match clear_release(&ctl, node.id, "v2").await {
                Cleared::Left(v) => assert_eq!(v, "v1"),
                other => panic!("X-AR1-1: the rollback's release was cleared: {other:?}"),
            }
            assert_eq!(
                held(&ctl).await.as_deref(),
                Some("v1"),
                "X-AR1-1: the rollback's release was cleared"
            );
            // a row that is gone is a failure, said
            assert!(matches!(
                clear_release(&ctl, 9_999, "v2").await,
                Cleared::Left(_) | Cleared::Failed(_)
            ));
        });
    }

    /// AR3-2 (`ar3_2_no_decision_read_is_defaulted`): after a refused clear, the stop read what the
    /// row holds with `.ok()` and said "no release" when that read failed - the operator was told
    /// the node asks for nothing when it was not known what it asks for. The read of the row fails
    /// here (the compare-and-set before it works): the stop says so.
    #[test]
    fn ar3_2_a_stop_that_cannot_read_what_the_row_holds_says_so_and_not_no_release() {
        use super::{clear_release, Cleared};
        use azlin_proto::node_toml::{Dev, Ports};
        let dir = tempfile::tempdir().unwrap();
        let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
        let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
        // the clear reads the row once; the second read is the stop's own
        let on = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fail = super::super::faulty_db_tests::armed(
            &on,
            super::super::faulty_db_tests::fail_from("select * from nodes where id = ?", 1),
        );
        super::super::faulty_db_tests::with_faulty_db(
            dir.path(),
            "trial",
            &vars,
            fail,
            |ctl| async move {
                ctl.apply_schema().await.unwrap();
                let (block, key) = ctl
                    .block_create("b1", "http://b1.test", 2, 1, "local")
                    .await
                    .unwrap();
                let (node, _) = ctl
                    .node_add(
                        &block,
                        &key,
                        0,
                        "n1",
                        "10.0.0.1:7000",
                        "http://n1.test",
                        None,
                        None,
                        Some("a token".into()),
                        Ports::default(),
                        Vec::new(),
                        None,
                        Dev::default(),
                    )
                    .await
                    .unwrap();
                // a rollback set the row to v1 meanwhile: the clear of v2 is refused
                ctl.node_change(node.id, |n| n.desired_release = Some("v1".into()))
                    .await
                    .unwrap();
                on.store(true, std::sync::atomic::Ordering::SeqCst);
                match clear_release(&ctl, node.id, "v2").await {
                    Cleared::Left(held) => {
                        assert!(held.contains("could not be read"), "{held}");
                        assert!(!held.contains("no release"), "{held}");
                    }
                    other => panic!("the refused clear was not left as it is: {other:?}"),
                }
            },
        );
    }

    /// REVIEW28 C1-14: `release prepare` committed with no pathspec, so anything else staged in the
    /// source checkout went into the commit the tag names - and CI builds that tag. The commit
    /// holds the release file only; the other file stays staged. Through both entries: the command's
    /// and the window's.
    #[test]
    fn c1_14_release_prepare_commits_the_release_file_and_nothing_else_that_is_staged() {
        use super::super::git;
        if super::super::tools::find(super::super::tools::Program::Git).is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let iso = dir.path();
        let run = |args: &[&str]| git::run(Some(iso), args, "the test").expect("git");
        git::init(iso).unwrap();
        run(&["config", "user.email", "test@example.invalid"]);
        run(&["config", "user.name", "test"]);
        run(&["config", "commit.gpgsign", "false"]);
        run(&["config", "tag.gpgsign", "false"]);
        std::fs::write(iso.join("base.txt"), "base").unwrap();
        run(&["add", "base.txt"]);
        run(&["commit", "-q", "-m", "base"]);
        // v1.3.0 is the first release of the Raft protocol this source speaks (the release file
        // writes protocol = 7), and no floor goes below the release that raised the protocol (C06):
        // its own floor is v1.3.0, and so is v1.4.0's, which comes after it
        for (tag, floor, window) in [("v1.3.0", "v1.3.0", false), ("v1.4.0", "v1.3.0", true)] {
            std::fs::write(iso.join(format!("staged-{tag}.txt")), "half done").unwrap();
            run(&["add", &format!("staged-{tag}.txt")]);
            if window {
                super::prepare_action_at(iso, tag, floor, "v1.0.0", 1, false).unwrap();
            } else {
                super::prepare_at(iso, tag, floor, "v1.0.0", 1, true).unwrap();
            }
            let shown = run(&["show", "--stat", "--format=", "HEAD"]);
            assert!(
                shown.contains(&format!("releases/{tag}/release.toml")),
                "{shown}"
            );
            assert!(
                !shown.contains("staged-"),
                "C1-14: the tagged release commit holds another staged file: {shown}"
            );
            let status = run(&["status", "--porcelain"]);
            assert!(
                status.contains(&format!("A  staged-{tag}.txt")),
                "the other file stays staged: {status}"
            );
            assert!(run(&["tag", "-l", tag]).contains(tag));
        }
    }
}
