//! Fleet operations that combine Turso with the providers (§7.3, §7.4, §7.9, §7.10): `node provision`,
//! `node reset`, `node rescue`, `node replace`, `bucket move`.

use std::net::{IpAddr, SocketAddr};
use std::path::Path;

use azlin_proto::args;
use azlin_proto::control::{Block, Bucket, Node};
use azlin_proto::hrana::{Check, Stmt, Tx};
use azlin_proto::node_toml::{Dev, Ports, Tls};
use azlin_proto::outcome::{Classified, Failure, MayHaveApplied};
use azlin_proto::s3req::{xml_all, xml_text, xml_unescape, S3Client};
use azlin_proto::units::{ByteSize, Days, OperatorClock, PartPlan, Secs, UnixSecs};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::command_spec;
use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::operation::{self, Operation, Owned};
use super::out::{self, Action, Progress};
use super::providers::{self, Api, Capability, Configured, RentedServer, ServerKind};
use super::rescue::Answer;
use super::signed::Signed;
use super::target::{self, Claim, Claimed, Intent, Target, TargetKind, Targets};
use super::two_places::{self, Apart, Place};

pub struct ProvisionOpts {
    /// The provider's id of the server (a dedicated server's number), or with `create` the name
    /// of the virtual server to create.
    pub server: String,
    /// The provider whose server it is (its name in the environment); none: the environment's
    /// only server provider (with `create`: the only one that creates servers).
    pub provider: Option<String>,
    /// A server type: the provider creates a virtual server of it first (§7.9, the test block).
    pub create: Option<String>,
    /// Where a created server goes; none: the provider's own `location`.
    pub location: Option<String>,
    pub block: String,
    pub slot: u32,
    pub name: Option<String>,
    pub ip: Option<String>,
    pub ipv6: Option<String>,
    pub data_disks: Vec<String>,
    pub ssh_key: Option<String>,
    /// `--host-key`: the rescue system's SSH host key fingerprint (`SHA256:...`) as the provider's
    /// console shows it; node.toml goes over only to a rescue system that shows it (ARCH27 C43).
    pub host_key: Option<String>,
    /// §7.14: the site the server stands at (its profile is the default) and the server's hardware
    /// profile, which decides the image.
    pub site: Option<String>,
    pub profile: Option<String>,
    /// `--boot-disk`: required for a dedicated server (§7.5; never a silent `/dev/sda`).
    pub boot_disk: Option<String>,
    /// `--no-boot-disk-data`: the boot disk holds only the image.
    pub no_boot_disk_data: bool,
    /// `--meta-disk`: the server's SSD for the metadata group (REVIEW27 R01): formatted
    /// `azlin-meta`, mounted by init at [`META_MOUNT`], node.toml's `[meta]`. None: the metadata
    /// stays on the data disks, mirrored on a second one.
    pub meta_disk: Option<String>,
    /// `--plain-http`: plain HTTP on 9000 until the block's certificate is loaded (D13 fallback).
    pub plain_http: bool,
    /// `--no-offsite`: node.toml gets no `[offsite]`; without it the secrets repo's target is
    /// required ([`super::offsite::for_new_node`]).
    pub no_offsite: bool,
    /// `--wipe-labelled`: the server held an azlin node before, so a disk that carries a node's
    /// label is formatted too (see [`Labelled`]); the node's own server needs no flag.
    pub wipe_labelled: bool,
    pub dry_run: bool,
    pub yes: bool,
    /// `node replace`: the node whose slot this one takes (its slot counts as free in the plan).
    pub replacing: Option<String>,
}

/// The disk the image goes to (§7.5), and whether the rest of it becomes the data partition
/// `azlin-data0`: a server whose disks are all HDDs boots from one of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootDisk {
    pub device: String,
    /// The boot disk past its first GiB is a data partition (GPT partition 3, label azlin-data0).
    pub data: bool,
    /// The metadata SSD (`--meta-disk`, R01), formatted `azlin-meta` beside the image; none: the
    /// server has none.
    pub meta: Option<String>,
}

/// Where init mounts the metadata SSD (XFS label `azlin-meta`, R01): node.toml's `[meta] dir`.
pub const META_MOUNT: &str = azlin_proto::node_toml::META_MOUNT;
/// The data disk the Raft log is mirrored on when the SSD holds the metadata: data0 by its label,
/// never the disk that mounts first.
pub const META_MIRROR: &str = "/data/azlin-data0";

/// node.toml's `[meta]` for a server provisioned with `boot`: the SSD and data0's mirror when it
/// has a metadata SSD, else none (the metadata stays on the data disks, mirrored).
pub fn provisioned_meta(boot: &BootDisk) -> azlin_proto::node_toml::MetaToml {
    match boot.meta {
        Some(_) => azlin_proto::node_toml::MetaToml {
            dir: Some(META_MOUNT.to_string()),
            mirror: Some(META_MIRROR.to_string()),
        },
        None => azlin_proto::node_toml::MetaToml::default(),
    }
}

/// `--boot-disk` / `--no-boot-disk-data`: a dedicated server must name its boot disk (the rescue
/// system's disk order is not stable; never a silent `/dev/sda`); a virtual server has one disk,
/// `/dev/sda`. The data partition is the default on dedicated servers, never on virtual ones.
pub fn boot_disk(server: &Server, given: Option<&str>, no_data: bool) -> anyhow::Result<BootDisk> {
    let device = match (server.kind, given) {
        (_, Some(d)) => d.to_string(),
        (ServerKind::Virtual, None) => "/dev/sda".to_string(),
        (ServerKind::Dedicated, None) => {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "{server}: name the disk the image goes to with --boot-disk (`azctl node \
                     rescue`, then `lsblk` there; \
                     /dev/disk/by-id/... names stay the same across boots)"
                ),
            ))
        }
    };
    anyhow::ensure!(
        device.starts_with("/dev/"),
        "--boot-disk {device}: a device path under /dev"
    );
    Ok(BootDisk {
        device,
        data: server.kind == ServerKind::Dedicated && !no_data,
        meta: None,
    })
}

/// The data disks unless `--data-disk` names them: a virtual server's `/dev/sdb` (its one
/// volume). A dedicated server has no default (M59): its disks are named, every one (12 on the
/// storage server), or the run refuses; a guess formats the wrong disks or leaves most of them out.
pub fn default_data_disks(server: &Server, boot: &BootDisk) -> anyhow::Result<Vec<String>> {
    match server.kind {
        ServerKind::Virtual => Ok(["/dev/sdb"]
            .iter()
            .filter(|d| **d != boot.device)
            .map(|d| d.to_string())
            .collect()),
        ServerKind::Dedicated => Err(out::err(
            out::REFUSED,
            format!(
                "{server}: name every data disk with --data-disk, once per disk (`azctl node \
                 rescue`, then `lsblk` there; /dev/disk/by-id/... names stay the same across \
                 boots)"
            ),
        )),
    }
}

/// The boot disk must not be a data disk too (the script would format what it just wrote), and
/// the metadata SSD neither of them.
pub fn check_disks(boot: &BootDisk, data: &[String]) -> anyhow::Result<()> {
    if data.contains(&boot.device) {
        return Err(out::err(
            out::REFUSED,
            format!(
                "{} is the boot disk and a data disk: name the data disks with --data-disk",
                boot.device
            ),
        ));
    }
    if let Some(m) = &boot.meta {
        if !m.starts_with("/dev/") || *m == boot.device || data.contains(m) {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "--meta-disk {m}: a device path under /dev that is neither the boot disk nor a data disk"
                ),
            ));
        }
    }
    Ok(())
}

/// `s` in single quotes for a POSIX shell.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// What the provisioning script does with a disk that carries a node's label (an XFS label or a
/// partition name of the node's volumes, `azlin_proto::node_toml::labels`). The registry cannot see
/// another environment's node or one nobody registered, so the script has a wall of its own
/// (REVIEW28 C2-4): the one value keeps `--keep-data` and `--wipe-labelled` from being set at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Labelled {
    /// The default: disks without a label are formatted; the first disk that carries one stops the
    /// run before anything is written.
    Stop,
    /// `node move --keep-data`: the node's volumes are kept, only a blank disk is formatted.
    Keep,
    /// The server held an azlin node before: every disk is formatted. Asked for with
    /// `--wipe-labelled`, and implied for the server a node the command acts on already sits on
    /// ([`Claimed::own`]).
    Wipe,
}

impl Labelled {
    /// What a command's two flags ask for.
    ///
    /// # Errors
    /// Both: `--keep-data` keeps the disks that carry a node's labels and `--wipe-labelled`
    /// formats them.
    pub fn of(keep_data: bool, wipe_labelled: bool) -> anyhow::Result<Labelled> {
        match (keep_data, wipe_labelled) {
            (true, true) => Err(out::err(
                out::REFUSED,
                "--keep-data keeps the disks that carry a node's labels and --wipe-labelled formats them: not both",
            )),
            (true, false) => Ok(Labelled::Keep),
            (false, true) => Ok(Labelled::Wipe),
            (false, false) => Ok(Labelled::Stop),
        }
    }

    /// What `--wipe-labelled` alone asks for (a command that has no `--keep-data`).
    #[must_use]
    pub fn wiping(wipe_labelled: bool) -> Labelled {
        if wipe_labelled {
            Labelled::Wipe
        } else {
            Labelled::Stop
        }
    }

    /// The same, for the server a registered node sits on: its own disks may go.
    #[must_use]
    pub fn on(self, server: &Claimed<Server>) -> Labelled {
        match self {
            Labelled::Stop if server.own() => Labelled::Wipe,
            other => other,
        }
    }
}

/// The provisioning script's environment: `BOOT_DISK`, `BOOT_DATA`, `KEEP_DATA`, `IMAGE_SHA256`,
/// `BOOT_ARGS`, `META_DISK` when the server has a metadata SSD, and `WIPE_LABELLED` when the
/// labelled disks go too ([`Labelled::Wipe`]), shell-quoted.
pub fn script_env(
    boot: &BootDisk,
    labelled: Labelled,
    foreign: &[(String, String)],
    image_sha256: &str,
    boot_args: &str,
) -> String {
    let mut env = format!(
        "BOOT_DISK={} BOOT_DATA={} KEEP_DATA={} IMAGE_SHA256={} BOOT_ARGS={}",
        sh_quote(&boot.device),
        u8::from(boot.data),
        u8::from(labelled == Labelled::Keep),
        sh_quote(image_sha256),
        sh_quote(boot_args)
    );
    if let Some(m) = &boot.meta {
        env.push_str(&format!(" META_DISK={}", sh_quote(m)));
    }
    if !foreign.is_empty() {
        let pairs: Vec<String> = foreign
            .iter()
            .map(|(node, serial)| format!("{node}|{serial}"))
            .collect();
        env.push_str(&format!(" FOREIGN_SERIALS={}", sh_quote(&pairs.join(" "))));
    }
    if labelled == Labelled::Wipe {
        env.push_str(" WIPE_LABELLED=1");
    }
    env
}

/// The plan's line about the serials (X-AR4-24): a plan unlocks no key, so the comparison is the run's.
pub const DISKS_COMPARED: &str = "before it writes, the script compares the disks' serials with the other nodes' reports (this computer's inventory key opens them): a disk another node reported stops it, whatever the labels say; the run says when it could not compare";

/// The disks of other nodes the script must not write, for a server it is about to format (REVIEW28
/// X-AR4-24): `(node, serial)` from those nodes' sealed reports ([`super::servers::serials_of_other_nodes`]),
/// and what could not be compared, in words. None for a virtual server - its disks' serials are the
/// hypervisor's and two servers share them - and nothing for a plan, which unlocks no key. Never
/// fails: the check is one wall among several and says what it could not do.
pub async fn disks_of_other_nodes(
    ctl: &Ctl,
    env: &str,
    kind: ServerKind,
    own: &[&str],
) -> (Vec<(String, String)>, Vec<String>) {
    if kind != ServerKind::Dedicated {
        return (Vec::new(), Vec::new());
    }
    let others = super::servers::serials_of_other_nodes(ctl, env, own).await;
    (others.serials, others.unchecked)
}

/// What the provisioning script is told about the disks it must not write, decided in ONE place for
/// the two commands that flash a server (`node provision` and `node replace`, `node move`;
/// X-DELTA-OPS-CMD-9): the label wall ([`Labelled`], as the command asked for it, lifted for the
/// server a node of the command sits on, [`Labelled::on`]) and the serial wall (the disks the other
/// nodes reported, [`disks_of_other_nodes`], and what could not be compared, in words).
///
/// [`flash`] takes this and nothing else, and the only way to make one is [`Walls::read`]: a call
/// site cannot hand the script an empty list of serials, and the label wall is lifted in one place
/// ([`Labelled::on`]), whatever the call site asked for. The two call sites passed `&foreign` and a
/// `Labelled` of their own before, and no test ran them past the claim, so `&[]` or `Labelled::Wipe`
/// in either would have passed every test. What the flags ask for (`asked`) is the one thing a call
/// site still decides: [`Labelled::of`] and [`Labelled::wiping`] derive it.
#[derive(Debug)]
pub struct Walls {
    /// The label wall the script is run with (already lifted for the server's own node).
    labelled: Labelled,
    /// `(node, serial)` of every disk another node reported.
    foreign: Vec<(String, String)>,
    /// Why some disks were not compared, in words (the run says it).
    uncompared: Vec<String>,
}

impl Walls {
    /// The walls for the server `claim` was made for, read now (before the reset, with the nodes'
    /// sealed reports and this computer's inventory key): `intent` names the nodes whose own disks
    /// may be on the server (the one the command makes and the one it may act on), `asked` is what
    /// the command's flags ask of the label wall.
    pub async fn read(
        ctl: &Ctl,
        env: &str,
        claim: &Claimed<Server>,
        intent: Intent<'_>,
        asked: Labelled,
    ) -> Walls {
        let own: Vec<&str> = std::iter::once(intent.name).chain(intent.allowed).collect();
        let (foreign, uncompared) = disks_of_other_nodes(ctl, env, claim.get().kind, &own).await;
        Walls::of(asked, claim, foreign, uncompared)
    }

    fn of(
        asked: Labelled,
        claim: &Claimed<Server>,
        foreign: Vec<(String, String)>,
        uncompared: Vec<String>,
    ) -> Walls {
        Walls {
            labelled: asked.on(claim),
            foreign,
            uncompared,
        }
    }

    /// The label wall the script is run with.
    #[must_use]
    pub fn labelled(&self) -> Labelled {
        self.labelled
    }

    /// The disks of other nodes the script must not write: `(node, serial)`.
    #[must_use]
    pub fn foreign(&self) -> &[(String, String)] {
        &self.foreign
    }

    /// What could not be compared, in words: said among the warnings or the steps of the run.
    #[must_use]
    pub fn uncompared(&self) -> &[String] {
        &self.uncompared
    }
}

/// A provisioned node's S3 ports and `[tls]` (D13): TLS on 443; with `--plain-http` also plain
/// HTTP on 9000 until the block's certificate is loaded (the first-boot fallback).
pub fn provisioned_tls(plain_http: bool) -> (Ports, Tls) {
    let ports = Ports {
        s3: 443,
        ..Ports::default()
    };
    let tls = Tls {
        enabled: true,
        plain_port: plain_http.then_some(PLAIN_PORT),
        plain_after_cert: false,
        extra_roots: Vec::new(),
        control_roots: Vec::new(),
    };
    (ports, tls)
}

/// The first boot's plain-HTTP port (`--plain-http`, D13).
pub const PLAIN_PORT: u16 = 9000;

/// Before the block has a certificate: refused without `--plain-http`, a warning with it.
pub fn tls_preflight(has_cert: bool, plain_http: bool) -> Result<Option<String>, String> {
    match (has_cert, plain_http) {
        (true, _) => Ok(None),
        (false, true) => Ok(Some(format!(
            "the block has no certificate yet: the node serves plain HTTP on :{PLAIN_PORT} until \
             `azctl cert issue` has run; TLS handshakes on 443 fail until then"
        ))),
        (false, false) => Err(format!(
            "the block has no certificate in tls_certs: run `azctl cert issue` first, or pass \
             --plain-http for a node that serves plain HTTP on :{PLAIN_PORT} until then"
        )),
    }
}

/// Where `/health` of a freshly provisioned node answers before DNS names it (`lb sync` comes
/// after): the node's https URL resolved to its IP (TLS still checks the name), or the plain
/// port on the IP while it has no certificate. `(url, Some((host, address)))` pins the name.
pub fn health_probe(
    public_url: &str,
    ip: &str,
    tls: &Tls,
    has_cert: bool,
) -> (String, Option<(String, SocketAddr)>) {
    let base = public_url.trim_end_matches('/');
    let url = format!("{base}/health");
    if !tls.enabled {
        return (url, None);
    }
    let addr = |port: u16| match ip.parse::<IpAddr>() {
        Ok(a) => SocketAddr::new(a, port).to_string(),
        Err(_) => format!("{ip}:{port}"),
    };
    if let (false, Some(port)) = (has_cert, tls.plain_port) {
        return (format!("http://{}/health", addr(port)), None);
    }
    let host = base
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(base)
        .split(['/', ':'])
        .next()
        .unwrap_or("")
        .to_string();
    let pin = ip
        .parse::<IpAddr>()
        .ok()
        .map(|a| (host, SocketAddr::new(a, 443)));
    (url, pin)
}

/// Where a new node's Turso token comes from (§4.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenSource {
    /// Turso's Platform API (Turso Cloud): a 30-day token, recorded in `node_tokens`.
    Platform,
    /// The environment's JWT seed (a local sqld with `--auth-jwt-key-file`).
    LocalSeed,
}

/// Turso Cloud accepts only tokens it minted itself; without a platform and a local seed there is
/// no token at all (never an empty one in node.toml).
pub fn node_token_source(has_platform: bool, has_seed: bool) -> Result<TokenSource, String> {
    match (has_platform, has_seed) {
        (true, _) => Ok(TokenSource::Platform),
        (false, true) => Ok(TokenSource::LocalSeed),
        (false, false) => Err(
            "no way to mint the node's Turso token: `azctl secrets set <env>/token-server.turso_api_token`, \
             turso_org and turso_database (Turso Cloud), or a local sqld's JWT seed (`azctl init`)"
                .into(),
        ),
    }
}

/// Whether `url` is a local sqld (the dev environment, the local stack): only there does the
/// environment's JWT seed mint tokens anyone accepts. Turso Cloud accepts only its own. Decided by
/// the host alone: `tls=0` on a remote host makes no local sqld (K10).
pub fn local_sqld(url: Option<&str>) -> bool {
    let Some(url) = url else { return false };
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split(['/', ':', '?']).next().unwrap_or("");
    matches!(host, "127.0.0.1" | "localhost" | "10.0.2.2" | "::1")
}

/// A node token from Turso's Platform API, `days` long.
pub async fn mint_node_token(p: &azlin_token::upkeep::TursoPlatform) -> anyhow::Result<String> {
    let http = azinit::util::http::Reqwest::turso_platform(std::time::Duration::from_secs(30));
    azlin_token::upkeep::mint(&http, p, azlin_token::upkeep::NODE_TOKEN_DAYS)
        .await
        .map_err(|e| anyhow::anyhow!(e))
}

/// `node token renew`: every node whose newest Turso token ends within 4 days (or that has none
/// on record) gets a fresh one, sealed to it in `node_tokens` - what the token server's upkeep does
/// hourly; the nodes take it within 10 minutes.
pub async fn token_renew(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    dry_run: bool,
) -> anyhow::Result<Action> {
    use azlin_token::upkeep;
    let platform = super::secrets::turso_platform(cfg, env).ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            format!(
                "no Turso platform: `azctl secrets set {env}/token-server.turso_api_token`, \
                 turso_org and turso_database"
            ),
        )
    })?;
    let now = azinit::util::now();
    let nodes: Vec<(i64, String)> = ctl
        .nodes(None)
        .await?
        .into_iter()
        .map(|n| (n.id, n.box_pubkey.clone()))
        .collect();
    let newest: Vec<(i64, i64)> = ctl
        .rows(
            "select node_id, max(not_after) as not_after from node_tokens group by node_id",
            vec![],
        )
        .await?
        .iter()
        .filter_map(|r| {
            Some((
                r.get("node_id")?.parse().ok()?,
                r.get("not_after")?.parse().ok()?,
            ))
        })
        .collect();
    let due = upkeep::due_nodes(&nodes, &newest, now, upkeep::RENEW_BEFORE_SECS.to_i64());
    let mut a = Action::new(
        "node token renew",
        dry_run,
        format!("Renew the Turso token of {} node(s)", due.len()),
    );
    for id in &due {
        a.steps.push(format!(
            "node {id}: a {}-day token from {} for {}, sealed into node_tokens",
            upkeep::NODE_TOKEN_DAYS.get(),
            upkeep::mint_url(&platform, upkeep::NODE_TOKEN_DAYS)
                .split('?')
                .next()
                .unwrap_or(""),
            platform.database
        ));
    }
    a.details = json!({ "due": due, "nodes": nodes.len() });
    if dry_run {
        return Ok(a);
    }
    let http = azinit::util::http::Reqwest::turso_platform(std::time::Duration::from_secs(30));
    // only nodes (and blocks) a master signed get a token (RCONTROL17 RC2)
    let signers = ctl.row_signers().await?;
    let done = upkeep::renew_node_tokens(&ctl.client, &http, &platform, &signers, now)
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
    for id in &done.refused {
        say!("node {id}: no token: its row (or its block's) carries no signature of this keychain's master");
    }
    for (id, e) in &done.failed {
        say!("node {id}: {e}");
    }
    let renewed = done.renewed;
    if !renewed.is_empty() {
        let detail = format!("nodes {renewed:?}");
        ctl.log_done("ctl", "node-token-renew", Some(&detail)).await;
    }
    a.finish(json!({ "renewed": renewed }));
    Ok(a)
}

/// `node token give <node>` (M10): a fresh token for one node, handed to it over its admin API
/// and signed with the token master, for a node whose own token is refused (a database made
/// again, its tokens rotated) and that can no longer read `node_tokens`: no config disk, no
/// hand-edited node.toml. The token is also sealed into `node_tokens`, and never printed.
pub async fn token_give(
    cfg: &CtlConfig,
    env: &str,
    ops: &super::ops::Ops,
    node: &str,
    dry_run: bool,
) -> anyhow::Result<Action> {
    use azlin_token::upkeep;
    let ctl = &ops.ctl;
    let n = ctl.node_by_name(node).await?;
    let local = local_sqld(Some(ctl.url.as_str()));
    let mut a = Action::new(
        "node token give",
        dry_run,
        format!("Give {} a fresh Turso token over its admin API", n.name),
    );
    a.steps = vec![
        if local {
            format!(
                "a {}-day token of the nodes' tables from the environment's JWT seed",
                upkeep::NODE_TOKEN_DAYS.get()
            )
        } else {
            format!(
                "a {}-day token of the nodes' tables from Turso's Platform API",
                upkeep::NODE_TOKEN_DAYS.get()
            )
        },
        format!("sealed to {} into node_tokens", n.name),
        format!(
            "POST /admin/control-token to {}, signed with the token master: it takes the token once it answers and keeps it in node.toml",
            n.name
        ),
    ];
    if dry_run {
        return Ok(a);
    }
    let master = ctl.token_master()?;
    let token = if local {
        let seed = super::control::jwt_seed(env)
            .ok_or_else(|| out::err(out::NOT_CONFIGURED, format!("no JWT seed for env {env}")))?;
        let days = super::control::seed_token_days(&ctl.url);
        let ends = azinit::util::now().saturating_add(days.secs().to_i64());
        // the node's tables alone, as the Platform API mints it (C04)
        super::control::mint_node_jwt(&seed, ends, n.name.as_str())?
    } else {
        let platform = super::secrets::turso_platform(cfg, env).ok_or_else(|| {
            out::err(
                out::NOT_CONFIGURED,
                format!(
                    "no Turso platform: `azctl secrets set {env}/token-server.turso_api_token`, \
                     turso_org and turso_database"
                ),
            )
        })?;
        mint_node_token(&platform).await?
    };
    let mut p = Progress::new();
    // only while the node is still there with its key (K2-11): a node fenced meanwhile gets none
    let tx = upkeep::node_token_tx(n.id, &n.box_pubkey, &token, azinit::util::now())
        .map_err(|e| anyhow::anyhow!(e))?;
    match ctl.client.commit(&tx).await {
        Ok(_) => p.did(format!(
            "sealed a fresh token to {} into node_tokens",
            n.name
        )),
        Err(azlin_proto::hrana::TxError::Refused(why)) => {
            return Err(out::err(out::REFUSED, format!("{}: {why}", n.name)))
        }
        Err(e) => a.warnings.push(format!(
            "node_tokens did not take it ({e}); the node gets it directly"
        )),
    }
    let msg = azlin_proto::master::control_token_message(n.id, &token);
    // the node's own type for it (X-DELTA-NODE-DATA-18): a key one side renames does not compile
    let body = serde_json::to_value(azlin_proto::admin_doc::ControlTokenRequest {
        token: token.clone().into(),
        gen: master.gen,
        sig: master.sign_row(&msg),
    })?;
    let answer = p.check(
        super::sites::admin_post(
            ops,
            &n,
            azlin_proto::admin_doc::Route::ControlToken.path(),
            body,
        )
        .await,
    )?;
    p.did(format!("{} took the token", n.name));
    let logged = ctl.log_done("ctl", "node-token-give", Some(&n.name)).await;
    a.warnings.extend(logged);
    // the node took it; an answer that does not read is said, never shown as no end
    let until = match serde_json::from_str::<azlin_proto::admin_doc::ControlTokenAnswer>(&answer) {
        Ok(t) => t.until,
        Err(e) => {
            a.warnings.push(format!(
                "{}: its answer does not read ({e}): {}",
                n.name,
                answer.trim()
            ));
            None
        }
    };
    a.finish(json!({ "node": n.name, "until": until }));
    Ok(a)
}

/// The server behind `--create` (created at `p`) or `p`'s id for it (looked up), claimed for this
/// command with its IPv4: the provider's own list and the registry are read now and must agree
/// that no other node lives on it (REVIEW28 C2-4, [`target::claim_server`]). A server this run
/// creates is the run's own.
#[allow(clippy::too_many_arguments)]
pub async fn resolve_server(
    api: &Api,
    ctl: &Ctl,
    p: &Configured,
    server: &str,
    create: Option<&str>,
    location: Option<&str>,
    ip: Option<String>,
    intent: Intent<'_>,
) -> anyhow::Result<Claimed<Server>> {
    match create {
        Some(t) => {
            let adapter = providers::adapter_of(p)?;
            let s = adapter
                .create(api, p, server, Some(t), location)
                .await
                .map_err(|e| after_create(p, server, e))?;
            let ip = ip
                .or_else(|| (!s.ip.is_empty()).then(|| s.ip.clone()))
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "{}: no IPv4 in the answer to the create (pass --ip)",
                        p.name
                    )
                })?;
            Ok(target::claim_created(p, &s, ip))
        }
        None => target::claim_server(api, ctl, p, server, ip.as_deref(), intent).await,
    }
}

/// A create of a billed virtual server that ended without the provider saying it refused: no
/// answer, a 5xx, a dropped connection. The server may exist and bill by the hour, so the error
/// says it, and the run that stops lists it among what may have been done (REVIEW28 C2-10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateUnknown {
    pub provider: String,
    pub name: String,
}

impl std::fmt::Display for CreateUnknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the create of virtual server {} at {} may have been done though it failed: look for it in `azctl providers status` (a server of ours shows `ours: -`) and delete it there before creating again",
            self.name, self.provider
        )
    }
}

/// The error of a failed create: as it came when the provider judged the request or the caller
/// (a 4xx: nothing was created), else with [`CreateUnknown`] as its context.
fn after_create(p: &Configured, name: &str, e: anyhow::Error) -> anyhow::Error {
    let refused = e.downcast_ref::<providers::StatusError>().is_some_and(|s| {
        matches!(
            s.failure(),
            Failure::Rejected | Failure::Denied | Failure::Busy
        )
    }) || out::kind_of(&e) == out::DENIED;
    if refused {
        return e;
    }
    e.context(CreateUnknown {
        provider: p.name.clone(),
        name: name.to_string(),
    })
}

/// A run's error after a create that may have been done: the create is listed with the run's
/// steps (and is in the error's record when the run stops), the error is returned as it is.
pub fn note_create_unknown(p: &mut Progress, e: anyhow::Error) -> anyhow::Error {
    if let Some(u) = e.downcast_ref::<CreateUnknown>() {
        p.maybe(u.to_string());
    }
    e
}

/// A provisioned node's network: a dedicated server's static /32 (and /64) with its provider's
/// gateway on-link (IPv6: the link-local `fe80::1`); a virtual server takes DHCP.
pub fn node_net(
    server: &Server,
    ip: &str,
    ipv6: Option<&str>,
    gateway: &str,
) -> azlin_proto::node_toml::Net {
    match server.kind {
        ServerKind::Virtual => azlin_proto::node_toml::Net {
            iface: "eth0".into(),
            dhcp: true,
            ..Default::default()
        },
        ServerKind::Dedicated => azlin_proto::node_toml::Net {
            iface: "eth0".into(),
            dhcp: false,
            addr: vec![format!("{ip}/32")]
                .into_iter()
                .chain(ipv6.iter().map(|v| format!("{v}/64")))
                .collect(),
            gateway4: Some(gateway.to_string()),
            gateway6: ipv6.map(|_| "fe80::1".into()),
        },
    }
}

/// The network of a node on `server` at `p`: a dedicated server's gateway as its provider names
/// it (else the first address of the /26 its IP sits in), a virtual server's from DHCP.
pub async fn server_net(
    api: &Api,
    p: &Configured,
    server: &Server,
    ip: &str,
    ipv6: Option<&str>,
) -> azlin_proto::node_toml::Net {
    let gateway = match (server.kind, p.adapter()) {
        (ServerKind::Virtual, _) => String::new(),
        (ServerKind::Dedicated, Some(a)) => a
            .gateway(api, p, ip)
            .await
            .unwrap_or_else(|| gateway_of(ip)),
        (ServerKind::Dedicated, None) => gateway_of(ip),
    };
    node_net(server, ip, ipv6, &gateway)
}

/// The refusal when no active image covers a profile.
pub fn no_image(profile: &str) -> String {
    format!("no active image with a disk image covers profile {profile}: `azctl image activate` one first")
}

/// The script a rescue system runs to provision a server (iso/image/provision-rescue.sh), built
/// into azctl: provisioning needs no checkout of the source.
pub const PROVISION_SCRIPT: &str = include_str!("../../../../image/provision-rescue.sh");

/// Runs [`PROVISION_SCRIPT`] on the rescue system of the claimed `server` (it formats the disks it
/// is given, so it takes only a server the registry and the provider agreed on, REVIEW28 C2-4):
/// the disk image (copied over SSH from this machine's verified copy, `image media`, and checked
/// there against `image_sha256` before a byte is written) onto `boot`, node.toml into the ESP,
/// the profile's `boot_args` into the ESP's
/// limine.conf, XFS on the boot disk's data partition and the data disks (kept under
/// [`Labelled::Keep`] when they already carry `azlin-data*` labels; under [`Labelled::Stop`] the
/// script stops at such a disk before it writes, unless a node of the command sits on the server).
/// What it must not write comes as the one [`Walls`] the command read for this server: the label
/// wall and the disks of the other nodes.
/// The rescue system fetches nothing. SSH takes only
/// the `host_keys` the provider named for the rescue system and refuses any other (n10); when it
/// named none, the first key the rescue system shows holds for the rest of the run ([`rescue_ssh_opts`]),
/// and node.toml (its secrets) goes over only with a person's `answer` to that key
/// ([`super::rescue::check`]). OpenSSH's `scp` and `ssh` do the copying and the running
/// (ctl/tools.rs finds them, and names them when they are missing before anything waits for the
/// server).
#[allow(clippy::too_many_arguments)]
pub fn flash(
    server: &Claimed<Server>,
    image: &Path,
    image_sha256: &str,
    boot_args: &str,
    toml_path: &Path,
    boot: &BootDisk,
    disks: &[String],
    walls: &Walls,
    password: &str,
    host_keys: &[String],
    answer: Answer<'_>,
    dry_run: bool,
) -> anyhow::Result<()> {
    use super::tools::{self, Program};

    let ip = server.ip();
    check_disks(boot, disks)?;
    // nothing starts for a run that was told to stop (REVIEW28 RF31): not the wait, not a copy, and
    // least of all the script that formats the disks
    crate::ctx::checkpoint()?;
    let quoted: Vec<String> = disks.iter().map(|d| sh_quote(d)).collect();
    let remote = format!(
        "{} bash -s -- /tmp/azlin-image.img.zst /tmp/node.toml {}",
        script_env(
            boot,
            walls.labelled(),
            walls.foreign(),
            image_sha256,
            boot_args
        ),
        quoted.join(" ")
    );
    if dry_run {
        say!(
            "[dry-run] wait for the rescue system (password {}, {}), then:\n  scp {} root@{ip}:/tmp/azlin-image.img.zst\n  scp {} root@{ip}:/tmp/node.toml\n  ssh root@{ip} \"{remote}\" < (the provisioning script built into azctl)",
            if password.is_empty() { "<one-time>" } else { "<set>" },
            host_key_words(host_keys),
            image.display(),
            toml_path.display(),
        );
        return Ok(());
    }
    // both programs before the wait: a missing one is said at once, not after ten minutes
    let copy = "copy the disk image and node.toml to the rescue system";
    let run = "run the provisioning script on the rescue system";
    let mut copy_image = tools::command(Program::Scp, copy)?;
    let mut copy_toml = tools::command(Program::Scp, copy)?;
    let mut provision = tools::command(Program::Ssh, run)?;
    let known = std::env::temp_dir().join(format!(
        "azlin-rescue-{ip}-{}.known_hosts",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&known);
    let pinned = !host_keys.is_empty();
    if pinned {
        std::fs::write(&known, known_hosts_text(ip, host_keys))?;
    }
    let ssh_opts = |pinned: bool| {
        let mut opts = rescue_ssh_opts(&known, pinned);
        // a run nobody sits at (the GUI, `--json`, a script) never waits for a password prompt
        if !crate::ctx::terminal() {
            opts.extend(["-o".to_string(), "BatchMode=yes".to_string()]);
        }
        opts
    };
    let mut opts = ssh_opts(pinned);
    // what a refused or failed copy says: a key other than the named ones is one reason
    let why = if pinned {
        format!(
            " (it takes only the rescue system's host keys the provider named: {}; a different key is refused)",
            fingerprints(host_keys).join(", ")
        )
    } else {
        String::new()
    };
    say!("waiting for the rescue system on {ip} ...");
    wait_ssh(ip, Secs::new(600))?;
    crate::ctx::checkpoint()?;
    copy_image
        .args(&opts)
        .arg(image)
        .arg(format!("root@{ip}:/tmp/azlin-image.img.zst"));
    let sent = tools::run(&mut copy_image, Program::Scp, copy, COPY_IMAGE)?.finished(
        Program::Scp,
        "of the disk image",
        COPY_IMAGE,
    )?;
    anyhow::ensure!(
        sent.status.success(),
        "scp of the disk image failed{why}{}",
        tools::said(&sent)
    );
    if !pinned {
        // the key the first copy took, checked before node.toml (its secrets) goes over
        let seen: Vec<String> = std::fs::read_to_string(&known)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once(' ').map(|(_, key)| key.to_string()))
            .collect();
        let confirmed = match super::rescue::check(server, &seen, answer) {
            Ok(keys) => keys,
            Err(why) => {
                let _ = std::fs::remove_file(&known);
                return Err(why);
            }
        };
        // from here on ssh takes the confirmed key and no other one
        std::fs::write(&known, known_hosts_text(ip, &confirmed))?;
        opts = ssh_opts(true);
    }
    crate::ctx::checkpoint()?;
    copy_toml
        .args(&opts)
        .arg(toml_path)
        .arg(format!("root@{ip}:/tmp/node.toml"));
    let sent = tools::run(&mut copy_toml, Program::Scp, copy, COPY_TOML)?.finished(
        Program::Scp,
        "of node.toml",
        COPY_TOML,
    )?;
    anyhow::ensure!(
        sent.status.success(),
        "scp node.toml failed{why}{}",
        tools::said(&sent)
    );
    // the last place to give up: past it the script formats disks
    crate::ctx::checkpoint()?;
    provision.args(&opts).arg(format!("root@{ip}")).arg(&remote);
    // the script goes on ssh's stdin, which `bash -s` reads; its output is the person's (or the
    // GUI's log) while it runs
    let feed = tools::Feed {
        stdin: Some(PROVISION_SCRIPT.as_bytes()),
        echo: true,
    };
    let ran = tools::run_fed(&mut provision, Program::Ssh, run, PROVISION, feed);
    let _ = std::fs::remove_file(&known);
    let done = ran?.finished(Program::Ssh, "(the provisioning script)", PROVISION)?;
    anyhow::ensure!(done.status.success(), "provisioning script failed{why}");
    // the script ended with the restart into the new image
    super::rescue::forget(server)
}

/// `flash` ended in a program that the run's Stop cut in the middle (the copy of the image, the
/// provisioning script over ssh): the disks of the server may be partly written, which no record
/// said (X-DELTA-STRUCT-KIT-5: "booted into the rescue system" was the last step listed, and the
/// script had formatted disks). A stop at one of `flash`'s checkpoints cuts nothing and adds nothing.
pub(crate) fn note_cut_flash(p: &mut Progress, e: &anyhow::Error, device: &str, ip: &str) {
    if super::tools::was_ended(e) {
        p.maybe(format!(
            "wrote the image of the profile to {device} on {ip}: the stop ended the copy or the script while it ran, so the disks may be partly written; the server is still in the rescue system"
        ));
    }
}

/// How long the copy of the disk image to the rescue system may take (a few hundred megabytes;
/// ssh ends a dead link by itself, after [`rescue_ssh_opts`]' alive checks).
const COPY_IMAGE: super::tools::Limits =
    super::tools::Limits::overall(std::time::Duration::from_secs(60 * 60));

/// node.toml is a few kilobytes.
const COPY_TOML: super::tools::Limits =
    super::tools::Limits::overall(std::time::Duration::from_secs(5 * 60));

/// The provisioning script: the image onto the boot disk (`dd` reports every second), XFS on every
/// data disk (a big disk takes minutes), the reboot. It prints a line at every step, so a quarter
/// of an hour without a byte is a script that hangs behind a session that still answers ssh's
/// alive checks (an `apt-get` that waits for a lock), not a slow disk.
const PROVISION: super::tools::Limits =
    super::tools::Limits::overall(std::time::Duration::from_secs(90 * 60))
        .silent_for(std::time::Duration::from_secs(15 * 60));

/// The SSH options of a rescue session, its known_hosts file at `known`: `pinned` (the file holds
/// the host keys the provider named), any other key is refused; else the first key the rescue
/// system shows is taken and holds for the run.
pub fn rescue_ssh_opts(known: &Path, pinned: bool) -> Vec<String> {
    let check = if pinned { "yes" } else { "accept-new" };
    let mut opts = vec![
        "-o".to_string(),
        format!("StrictHostKeyChecking={check}"),
        "-o".to_string(),
        format!("UserKnownHostsFile={}", known.display()),
        // ssh would otherwise write down every further key that the server names after the login, and
        // nobody has seen those
        "-o".to_string(),
        "UpdateHostKeys=no".to_string(),
    ];
    // a server that stops answering ends the session in a minute, instead of holding the run
    // (REVIEW28 X-AR4-18)
    for o in SSH_TIMEOUTS {
        opts.push("-o".to_string());
        opts.push(o.to_string());
    }
    opts
}

/// The options that keep ssh and scp from waiting for ever: twenty seconds to connect, and a
/// session that gets no answer to four checks fifteen seconds apart is over.
pub const SSH_TIMEOUTS: [&str; 3] = [
    "ConnectTimeout=20",
    "ServerAliveInterval=15",
    "ServerAliveCountMax=4",
];

/// A known_hosts file that lets `ip` in with `host_keys` alone.
pub fn known_hosts_text(ip: &str, host_keys: &[String]) -> String {
    host_keys.iter().map(|k| format!("{ip} {k}\n")).collect()
}

/// OpenSSH's fingerprints (`SHA256:` and the unpadded base64 of the key blob's SHA-256) of key
/// lines (`<type> <base64>`), as `ssh-keygen -l` and a provider's console show them.
pub fn fingerprints(host_keys: &[String]) -> Vec<String> {
    use base64::Engine;
    use sha2::Digest;
    host_keys
        .iter()
        .filter_map(|k| {
            let blob = azlin_proto::b64_decode(k.split_whitespace().nth(1)?)?;
            let d: [u8; 32] = sha2::Sha256::digest(&blob).into();
            Some(format!(
                "SHA256:{}",
                base64::engine::general_purpose::STANDARD_NO_PAD.encode(d)
            ))
        })
        .collect()
}

/// The host keys of a rescue session in words: the named ones' fingerprints, or none named.
fn host_key_words(host_keys: &[String]) -> String {
    if host_keys.is_empty() {
        "no host key named: the first one holds for the run".to_string()
    } else {
        format!("host keys {}", fingerprints(host_keys).join(", "))
    }
}

/// Waits until `url` answers 200, with `pin` resolving the node's name to its IP before DNS has it
/// ([`health_probe`]).
pub async fn wait_health_at(
    url: &str,
    pin: Option<(String, SocketAddr)>,
    secs: u64,
) -> anyhow::Result<()> {
    let mut builder = super::http::builder(std::time::Duration::from_secs(10));
    if let Some((host, addr)) = &pin {
        builder = builder.resolve(host, *addr);
    }
    let http = builder.build()?;
    for _ in 0..secs / 5 {
        // up to ten minutes: a Stop ends the wait at the next round, and a run that was stopped
        // before it began opens no connection (X-DELTA-STRUCT-KIT-5)
        crate::ctx::checkpoint()?;
        if let Ok(r) = http.get(url).send().await {
            if r.status().is_success() {
                return Ok(());
            }
        }
        // a Stop ends the five seconds at once; the checkpoint of the next round says so
        crate::ctx::sleep(std::time::Duration::from_secs(5)).await;
    }
    let at = pin.map(|(_, a)| format!(" at {a}")).unwrap_or_default();
    anyhow::bail!(
        "{url}{at} did not answer within {} minutes; `azctl node rescue` for a look (the provider's \
         remote console shows the boot)",
        secs / 60
    )
}

/// Whether `block` has a certificate in `tls_certs` (D13).
pub async fn has_cert(ctl: &Ctl, block: &Signed<Block>) -> bool {
    ctl.rows(
        "select block_id from tls_certs where block_id = ?",
        args![block.id],
    )
    .await
    .map(|r| !r.is_empty())
    .unwrap_or(false)
}

/// Cancels the server that `node` stood on at the next possible date (after a confirmation), at the
/// provider that lists it; a provider that takes no cancellation through its API is said. The
/// address comes out of the node's own signed row, and no other node of ours may stand on it.
pub async fn cancel_server_of(
    ctl: &Ctl,
    api: &Api,
    node: &Signed<Node>,
    yes: bool,
) -> anyhow::Result<()> {
    let Some(ip) = node.ipv4.as_deref() else {
        say!("{} has no IPv4 in its row; no server cancelled", node.name);
        return Ok(());
    };
    let others = ctl.all_nodes(None).await?;
    if let Some(n) = others.iter().find(|n| n.ipv4.as_deref() == Some(ip)) {
        return Err(out::err(
            out::REFUSED,
            format!(
                "{ip} is the address of {} now: its server is not cancelled",
                n.name
            ),
        ));
    }
    let listed = providers::servers_by_provider(api).await;
    let Some((p, s)) = providers::server_at(&listed, ip) else {
        say!("no provider lists a server with IP {ip}; nothing cancelled");
        return Ok(());
    };
    let server = Server::of(p, s);
    if !p.can(Capability::Order) {
        say!("{server}: cancel or delete it in the provider's own console (its API takes no cancellation)");
        return Ok(());
    }
    if confirm(
        &format!("cancel the old {server} at the next possible date?"),
        yes,
    )? {
        providers::adapter_of(p)?.cancel(api, p, s, "now").await?;
    }
    Ok(())
}

/// A server at a provider: the provider (its name in the environment), the provider's id for it,
/// and whether it is a dedicated machine or a virtual one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub provider: String,
    pub kind: ServerKind,
    pub id: String,
}

impl Server {
    /// A dedicated server `id` at `provider`.
    pub fn dedicated(provider: &str, id: &str) -> Server {
        Server {
            provider: provider.to_string(),
            kind: ServerKind::Dedicated,
            id: id.to_string(),
        }
    }

    /// A virtual server `id` at `provider`.
    pub fn vm(provider: &str, id: &str) -> Server {
        Server {
            kind: ServerKind::Virtual,
            ..Server::dedicated(provider, id)
        }
    }

    /// `s` as `p` lists it.
    pub fn of(p: &Configured, s: &RentedServer) -> Server {
        Server {
            provider: p.name.clone(),
            kind: s.kind,
            id: s.id.clone(),
        }
    }

    /// As the provider's calls take it.
    pub fn rented(&self) -> RentedServer {
        RentedServer {
            id: self.id.clone(),
            kind: self.kind,
            ..RentedServer::default()
        }
    }
}

impl std::fmt::Display for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.kind {
            ServerKind::Dedicated => write!(f, "server #{} at {}", self.id, self.provider),
            ServerKind::Virtual => write!(f, "virtual server {} at {}", self.id, self.provider),
        }
    }
}

/// The server behind a node's IP, with its provider: whichever provider lists it.
async fn find_server(api: &Api, ip: &str) -> anyhow::Result<(Configured, Server)> {
    let listed = providers::servers_by_provider(api).await;
    providers::server_at(&listed, ip)
        .map(|(p, s)| (p.clone(), Server::of(p, s)))
        .ok_or_else(|| {
            out::err(
                out::NOT_FOUND,
                format!(
                    "no provider of {} lists a server with IP {ip} (`azctl providers status`)",
                    api.env
                ),
            )
        })
}

/// Boots a claimed server into its provider's rescue system (a reset included): the one-time
/// password, if any, and the host keys the provider names for it. It power-cycles the machine, so
/// it takes only a server the registry and the provider agreed on (REVIEW28 C2-4).
pub async fn boot_rescue(
    api: &Api,
    p: &Configured,
    server: &Claimed<Server>,
    ssh_key: Option<&str>,
) -> anyhow::Result<providers::adapter::Rescue> {
    providers::adapter_of(p)?
        .rescue(api, p, &server.get().rented(), ssh_key)
        .await
}

/// `node provision <server-number> --block b2 --slot 0`: `node add` (seed, token, node.toml), rescue
/// system with a one-time key, reset, the provisioning script over SSH into the rescue system (the
/// image has no SSH), reboot, wait for `/health`. With `--create <type>` the provider creates a
/// virtual server first and the positional is its name. With `--dry-run` the plan: which server
/// (its IP from the provider's server list, a read), the node it becomes, the provider calls, the
/// image and the disks - nothing is registered, ordered or written.
///
/// A run holds the node's lease (`node-provision:<name>`, shared with `node move`: the finish of a
/// stopped provision is a move of the same node) from its first read to its end, so two operators
/// never register, reset and format for one node at once (X-AR1-7); a plan holds none. The command
/// line's run takes it by its admission and calls [`provision_held`]; this is the run of a caller
/// that is no arm (`overflow up` provisions each node of its block): the lease of the row
/// `node provision`, taken by [`command_spec::within`].
pub async fn provision(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    api: &Api,
    o: ProvisionOpts,
) -> anyhow::Result<Action> {
    let (node, plan) = (node_name(&o), o.dry_run);
    command_spec::within(ctl, "node provision", &node, plan, |admitted| async move {
        provision_held(cfg, env, ctl, api, o, admitted.op()).await
    })
    .await
}

/// [`provision`] under the lease of the run that calls it (`op`: none for a plan).
pub async fn provision_held(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    api: &Api,
    o: ProvisionOpts,
    op: Option<&Operation>,
) -> anyhow::Result<Action> {
    let mut p = Progress::new();
    let r = provision_steps(cfg, env, ctl, api, o, &mut p, op).await;
    p.check(r)
}

/// The name the node gets: `--name`, else the virtual server's name, else `n<server number>`.
fn node_name(o: &ProvisionOpts) -> String {
    provision_node(o.name.as_deref(), o.create.is_some(), &o.server)
}

/// [`node_name`] from the three things that decide it: the one derivation, which the command's
/// admission keys the node's lease on as the run does (`command_spec::lease_target`).
pub(super) fn provision_node(name: Option<&str>, create: bool, server: &str) -> String {
    name.map(str::to_string).unwrap_or_else(|| {
        if create {
            server.to_string()
        } else {
            format!("n{server}")
        }
    })
}

/// Who holds `slot` of block `block_id`, except the node `replacing` names (`node replace`: its
/// slot is free once it leaves).
pub fn slot_holder(
    nodes: &[Signed<Node>],
    block_id: i64,
    slot: u32,
    replacing: Option<&str>,
) -> Option<String> {
    nodes
        .iter()
        .filter(|n| n.block_id == block_id && n.slot == slot)
        .find(|n| Some(n.name.as_str()) != replacing)
        .map(|n| n.name.clone())
}

/// What stops a provision registering `name` in `slot` of block `block_id`: the node holding the
/// slot, and whether a node of that name (`exists`) is in the way. A node this computer is
/// finishing (`resuming`: its seed kept, [`Ctl::kept_seed`]) is in neither's way in its own slot.
pub fn registration(
    nodes: &[Signed<Node>],
    block_id: i64,
    slot: u32,
    name: &str,
    exists: bool,
    resuming: bool,
    replacing: Option<&str>,
) -> (Option<String>, bool) {
    let in_its_slot = nodes
        .iter()
        .any(|n| n.name == name && n.block_id == block_id && n.slot == slot);
    let resuming = resuming && in_its_slot;
    let holder = slot_holder(nodes, block_id, slot, replacing).filter(|n| !(resuming && n == name));
    (holder, exists && !resuming)
}

/// What makes a provision plan's run refuse (`details.refuses`); none when the plan has no list.
pub fn refusals(plan: &Action) -> Vec<String> {
    plan.details["refuses"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// The command that finishes a provision stopped after the registration: the registered node
/// moved onto the same (dedicated) server at `provider`, which flashes it with its node.toml.
pub fn finish_provision_command(
    name: &str,
    provider: &str,
    server: &str,
    ip: &str,
    boot: &BootDisk,
    data_disks: &[String],
) -> String {
    let mut c = format!(
        "azctl node move {name} {server} --provider {provider} --ip {ip} --boot-disk {}",
        boot.device
    );
    if !boot.data {
        c.push_str(" --no-boot-disk-data");
    }
    if let Some(m) = &boot.meta {
        c.push_str(&format!(" --meta-disk {m}"));
    }
    for d in data_disks {
        c.push_str(&format!(" --data-disk {d}"));
    }
    c.push_str(" --yes");
    c
}

/// Whether node `name`'s node.toml (azctl's copy) has no off-site target: `node replace` gives
/// the newcomer the same. Unknown (no copy here) counts as having one, so the replace needs the
/// secrets repo's target or refuses.
pub fn keeps_no_offsite(name: &str) -> bool {
    let path = super::config::config_dir()
        .join("nodes")
        .join(format!("{name}.toml"));
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| azlin_proto::node_toml::NodeToml::parse(&t).ok())
        .is_some_and(|t| t.offsite.url.is_none())
}

/// The old node's rows, removed together (`node replace`): its sealed block key first.
pub fn remove_node_stmts(node_id: i64) -> Vec<Stmt> {
    vec![
        Stmt::new("delete from block_keys where node_id = ?", args![node_id]),
        Stmt::new("delete from nodes where id = ?", args![node_id]),
        // M10: no renewal waits for it (Turso revokes no single token: the one it holds ends
        // at its not_after, and reaches only the nodes' tables)
        Stmt::new("delete from node_tokens where node_id = ?", args![node_id]),
    ]
}

/// The fence of a node that leaves its slot, as `node replace` and `server add --replace` both
/// run it (REVIEW27 R03, ARCH27 K3-6). [`Fence::read`] learns, while the node's rows are still
/// there, which of the cluster's other blocks it holds the key of, and checks that the token
/// master and every key the rekeys need are in this keychain and sealable; [`Fence::run`] then
/// removes its rows in one transaction and gives its own block and each of those a new box key,
/// sealed to the holders left. Read after the removal, nothing says which blocks it held.
#[derive(Debug, Clone)]
pub struct Fence {
    pub node: Signed<Node>,
    /// The node's own block, rekeyed first.
    pub block: Signed<Block>,
    /// The cluster's other blocks whose key the node holds.
    pub others: Vec<Signed<Block>>,
}

/// The error of a removal whose COMMIT's answer was lost: the node's rows may be gone
/// (X-DELTA-OPS-CMD-18). It is the root of the error ([`removal_unknown`] asks); a refusal (the
/// lease check of the removal's own transaction) or any failure that surely rolled back is not
/// this, and carries the database's own error.
#[derive(Debug)]
pub struct RemovalUnknown(azlin_proto::hrana::TxError);

impl std::fmt::Display for RemovalUnknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the answer of the removal's commit was lost, so the node's rows may be gone: {}",
            self.0
        )
    }
}

impl std::error::Error for RemovalUnknown {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

/// Whether `e` ended a removal whose outcome is unknown ([`RemovalUnknown`]), whatever context the
/// run put around it.
#[must_use]
pub fn removal_unknown(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<RemovalUnknown>())
}

impl Fence {
    /// Before anything changes: the blocks `node` holds the key of, and every key checked.
    pub async fn read(
        ctl: &Ctl,
        node: &Signed<Node>,
        block: &Signed<Block>,
    ) -> anyhow::Result<Fence> {
        let others = ctl.held_cluster_blocks(node).await?;
        ctl.token_master()?;
        for b in std::iter::once(block).chain(others.iter()) {
            ctl.block_key(&b.name)?;
            ctl.check_sealing_key(b).await?;
        }
        Ok(Fence {
            node: node.clone(),
            block: block.clone(),
            others,
        })
    }

    /// The rekeys that finish a run stopped after the removal, own block first.
    pub fn rekey_commands(&self) -> Vec<String> {
        std::iter::once(&self.block)
            .chain(self.others.iter())
            .map(|b| format!("azctl block rekey {}", b.name))
            .collect()
    }

    /// The node's rows gone in one transaction, then every block it held rekeyed.
    pub async fn run(&self, ctl: &Ctl, p: &mut Progress) -> anyhow::Result<()> {
        self.run_under(ctl, p, None).await
    }

    /// [`Fence::run`] of a replace that holds its lease (`op`).
    pub async fn run_under(
        &self,
        ctl: &Ctl,
        p: &mut Progress,
        op: Option<&Operation>,
    ) -> anyhow::Result<()> {
        self.remove_under(ctl, p, op).await?;
        self.rekey(ctl, p).await
    }

    /// The node's rows gone in one transaction, with the signed word that it was removed: the other
    /// nodes keep that for good, so the row put back lets nobody in. The removal is the replace's point of no return:
    /// it is written only while the replace's lease is this run's, checked in the removal's own
    /// transaction. An error here means the rows are still there, except a [`RemovalUnknown`]: the
    /// COMMIT was sent and its answer did not come back, so they may be gone, and nothing that
    /// puts the node back may run (X-DELTA-OPS-CMD-18).
    pub async fn remove_under(
        &self,
        ctl: &Ctl,
        p: &mut Progress,
        op: Option<&Operation>,
    ) -> anyhow::Result<()> {
        let master = ctl.token_master()?;
        let mut removal = Tx::new();
        if let Some(op) = op {
            removal.check(op.held(), "the replace's lease is not this run's any more");
        }
        removal.extend(remove_node_stmts(self.node.id));
        removal.push(azlin_proto::rowsig::node_removed_stmt(
            &master,
            self.node.id,
            azlin_proto::units::UnixSecs::new(azinit::util::now()),
        ));
        if let Err(e) = ctl.client.commit(&removal).await {
            return Err(if e.may_have_applied() {
                anyhow::Error::new(RemovalUnknown(e))
            } else {
                e.into()
            });
        }
        // azctl's own memory of it: the signed word can be deleted from the database, this cannot
        let id = self.node.id;
        if let Err(e) = ctl.seen.change(|seen| seen.remove(id)).await {
            say!("{}: its removal is not remembered on this computer ({e:#}); the signed word in the database says it", self.node.name);
        }
        p.did(format!(
            "fenced {}: removed from block {} slot {}, its rows are gone (it refuses S3 and stops copying; the peers drop it from Raft on their next poll)",
            self.node.name, self.block.name, self.node.slot
        ));
        Ok(())
    }

    /// Every block the node held rekeyed, its own first (after [`Fence::remove_under`]).
    pub async fn rekey(&self, ctl: &Ctl, p: &mut Progress) -> anyhow::Result<()> {
        // M11: the fenced node keeps the old box key; the block gets a new one first
        let r = p.check(ctl.block_rekey(&self.block).await)?;
        p.did(format!(
            "block {}: a new box key, sealed to its {} node(s), its secrets sealed again",
            self.block.name, r.nodes
        ));
        for b in &self.others {
            let r = p.check(ctl.block_rekey(b).await)?;
            p.did(format!(
                "block {} of the cluster: a new box key (the fenced node held it too), sealed to its {} holder(s), its secrets sealed again",
                b.name, r.nodes
            ));
        }
        Ok(())
    }
}

/// The command that finishes a replace stopped after the old node left: the provisioning it was
/// running, into the freed slot.
#[allow(clippy::too_many_arguments)]
pub fn finish_replace_command(
    provider: &str,
    server: &str,
    block: &str,
    slot: u32,
    name: &str,
    boot: &BootDisk,
    data_disks: &[String],
    plain_http: bool,
    wipe_labelled: bool,
) -> String {
    let mut c = format!(
        "azctl node provision {server} --provider {provider} --block {block} --slot {slot} --name {name} --boot-disk {}",
        boot.device
    );
    for d in data_disks {
        c.push_str(&format!(" --data-disk {d}"));
    }
    if !boot.data {
        c.push_str(" --no-boot-disk-data");
    }
    if let Some(m) = &boot.meta {
        c.push_str(&format!(" --meta-disk {m}"));
    }
    if plain_http {
        c.push_str(" --plain-http");
    }
    // the old node's own server carries its labels: the finishing run is no longer shown that
    if wipe_labelled {
        c.push_str(" --wipe-labelled");
    }
    c.push_str(" --yes");
    c
}

/// Whether a provisioning plan formats the disks that carry a node's label
/// (`details.server.wipe_labelled`): the operator said so, or the server is the node's own.
///
/// # Errors
/// The plan does not say.
fn plan_wipes_labelled(plan: &Action) -> anyhow::Result<bool> {
    plan.details["server"]["wipe_labelled"]
        .as_bool()
        .ok_or_else(|| {
            anyhow::anyhow!(
                "the plan does not say whether the disks that carry a node's label are formatted"
            )
        })
}

/// The new server of a provisioning plan in words (the provider's record and the registry's, as
/// the plan read them), else as the command named it.
fn server_words(plan: &Action, named: &Server) -> String {
    plan.details["server"]["words"]
        .as_str()
        .map_or_else(|| named.to_string(), String::from)
}

/// `node replace`'s document: the old node leaves first (one transaction), then the
/// provisioning's steps, then (`--cancel-old`) the old server's cancellation.
pub fn replace_plan(
    prov: Action,
    old: &str,
    block: &str,
    slot: u32,
    new_server: &Server,
    cancel_old: bool,
) -> Action {
    // the new server in the provider's and the registry's words, as the provisioning plan read it
    let words = server_words(&prov, new_server);
    let leaving = Target::own(
        TargetKind::Node,
        format!("node {old} (block {block}, slot {slot}): removed from its slot"),
    );
    let mut a = Action::destructive(
        "node replace",
        prov.dry_run,
        format!(
            "Replace {old} (block {block}, slot {slot}) with {words}: the new node rebuilds every piece of the slot from its peers"
        ),
        Targets::first_and(leaving, prov.targets().iter().cloned()),
    );
    a.costs_money = prov.costs_money;
    a.steps.push(format!(
        "remove {old} from block {block} slot {slot}: its nodes and block_keys rows in one transaction (the peers drop it from Raft on their next poll)"
    ));
    a.steps.push(format!(
        "a new box key for block {block} ({old} keeps the old one), sealed to its nodes, its secrets sealed again (`block rekey`)"
    ));
    a.steps.extend(prov.steps);
    if cancel_old {
        a.steps.push(format!(
            "cancel {old}'s server at its provider (asks first)"
        ));
    }
    a.warnings = prov.warnings;
    a.details = json!({
        "old": old,
        "block": block,
        "slot": slot,
        "new_server": new_server.id,
        "provider": new_server.provider,
        "cancel_old": cancel_old,
        "provision": prov.details,
    });
    a
}

/// [`provision`]'s steps, each change recorded in `p` (a replace passes its own record, so a
/// stop anywhere lists the removal and the provisioning's steps together).
async fn provision_steps(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    api: &Api,
    o: ProvisionOpts,
    p: &mut Progress,
    op: Option<&Operation>,
) -> anyhow::Result<Action> {
    let block = ctl.block_by_name(&o.block).await?;
    // RC11: refused before anything is ordered or wiped
    anyhow::ensure!(
        block.has_slot(o.slot),
        "block {} is {}+{}: slot {} does not exist (its slots are 0..{}); more servers are a new block (`block create`)",
        block.name,
        block.k,
        block.m,
        o.slot,
        block.slots().saturating_sub(1)
    );
    // the provider: named, else the environment's only one that can do what this needs
    let need = if o.create.is_some() {
        Capability::Create
    } else {
        Capability::Servers
    };
    let provider = providers::configured::pick(&api.cfg, &api.env, o.provider.as_deref(), need)?;
    let adapter = providers::adapter_of(&provider)?;
    let created = match &o.create {
        Some(t) => Some(
            adapter
                .create_spec(&provider, Some(t.as_str()), o.location.as_deref())
                .map_err(|m| out::err(out::NOT_CONFIGURED, m))?,
        ),
        None => None,
    };
    let name = node_name(&o);
    // a provision that stopped after the node's row (its seed kept, before its node.toml) is
    // run again into the same slot and finished from the kept seed (TESTREVIEW27 rf5_tests.rs:940:
    // the run again was refused - its name and slot taken - and `node move` needs a node.toml)
    // (whether the row is there is read three ways: a read that failed stops the run, it is not
    // "no such node" - X-DELTA-OPS-CMD-6)
    let existing = ctl.node_row(&name).await?;
    let resuming = match existing.as_ref() {
        Some(n) => ctl.kept_seed(n)?.is_some(),
        None => false,
    };
    // the node that may already sit on the server: the one a replace replaces, or the one this
    // provision registered before it stopped
    let allowed: Option<String> = o.replacing.clone().or_else(|| {
        existing
            .as_ref()
            .filter(|_| resuming)
            .map(|n| n.name.clone())
    });
    let intent = Intent {
        name: &name,
        allowed: allowed.as_deref(),
    };
    // the server named on the command line against the provider's own record and the registry
    // (REVIEW28 C2-4): a number typed for another node's server, an address that is not the
    // server's, a list that could not be read. Its refusals stop the run before anything is
    // asked, registered, reset or formatted; `--yes` and the GUI's confirm do not pass them.
    let (checked, listed) = match &o.create {
        Some(_) => (None, None),
        None => {
            let all = target::list_for_check(api, &provider).await;
            let nodes = ctl.all_nodes(None).await?;
            let check = target::check_server(
                &provider.name,
                &o.server,
                all.as_deref().map_err(String::as_str),
                &nodes,
                o.ip.as_deref(),
                intent,
            );
            let row = all
                .ok()
                .and_then(|rows| rows.into_iter().find(|s| s.id == o.server));
            (Some(check), row)
        }
    };
    if let (false, Some(c)) = (o.dry_run, &checked) {
        if !c.refuses.is_empty() {
            return Err(out::err(
                out::REFUSED,
                format!("{}: {}", c.words, c.refuses.join("; ")),
            ));
        }
    }
    let domain = cfg.domain(env);
    let hostname = format!("https://{name}.{domain}");
    let site = match &o.site {
        Some(name) => Some(super::sites::site_by_name(ctl, name).await?),
        None => None,
    };
    // the server's IP and kind: --ip, else the provider's server list (a read); a created
    // server's once it exists
    let planned = match (&o.create, &listed) {
        (Some(_), _) => Server::vm(&provider.name, &o.server),
        (None, Some(s)) => Server::of(&provider, s),
        (None, None) => Server::dedicated(&provider.name, &o.server),
    };
    let target = super::profiles::resolve(o.profile.as_deref(), site.as_ref(), None)?;
    if !o.dry_run {
        super::profiles::require_registered(ctl, &target).await?;
    }
    // checked before the plan is shown: it names the image and the version of the signed manifest
    let image = super::image::for_profile(ctl, &target).await;
    let boot = boot_disk(&planned, o.boot_disk.as_deref(), o.no_boot_disk_data).map(|mut b| {
        b.meta = o.meta_disk.clone();
        b
    });
    let disks = match (&boot, o.data_disks.is_empty()) {
        (_, false) => Ok(o.data_disks.clone()),
        (Ok(b), true) => default_data_disks(&planned, b),
        (Err(_), true) => Ok(Vec::new()),
    };
    let disks_refused = disks.as_ref().err().map(|e| e.to_string());
    let disks = disks.unwrap_or_default();
    let cert = has_cert(ctl, &block).await;
    let tls_check = tls_preflight(cert, o.plain_http);
    let (ports, tls) = provisioned_tls(o.plain_http);
    let (slot_taken_by, name_taken) = registration(
        &ctl.all_nodes(Some(block.id)).await?,
        block.id,
        o.slot,
        &name,
        existing.is_some(),
        resuming,
        o.replacing.as_deref(),
    );
    let ip = match (&o.ip, &o.create) {
        (Some(ip), _) => Some(ip.clone()),
        (None, Some(_)) => None,
        (None, None) => listed
            .as_ref()
            .map(|s| s.ip.clone())
            .filter(|ip| !ip.is_empty()),
    };
    // the server in the provider's and the registry's words: the question and the summary name
    // whose it is, not the number the operator typed (REVIEW28 C2-4 step B)
    let words = checked
        .as_ref()
        .map_or_else(|| planned.to_string(), |c| c.words.clone());
    let what = match &created {
        Some((t, at)) => format!(
            "create a {t} virtual server {} at {} in {at} and provision it as {name} in block {} slot {}?",
            o.server, provider.name, block.name, o.slot
        ),
        None => format!(
            "provision {words} as {name} in block {} slot {} (wipes its disks)?",
            block.name, o.slot
        ),
    };
    let summary = match &created {
        Some((t, at)) => format!(
            "Create a {t} virtual server {} at {} in {at} and provision it as {name} into block {} slot {}",
            o.server, provider.name, block.name, o.slot
        ),
        None => format!(
            "Provision {words} as {name} into block {} slot {} (wipes its disks)",
            block.name, o.slot
        ),
    };
    let server_target = match (&created, &checked) {
        (Some((t, at)), _) => Target::new(
            TargetKind::Server,
            format!(
                "a new {t} virtual server {} at {} in {at}",
                o.server, provider.name
            ),
        )
        .claimed(Claim::Free),
        (None, Some(c)) => c.target(),
        (None, None) => Target::new(TargetKind::Server, planned.to_string()),
    };
    let mut a = Action::destructive(
        "node provision",
        o.dry_run,
        summary,
        Targets::one(server_target),
    );
    a.costs_money = created.is_some();
    if let Some((t, at)) = &created {
        a.steps.push(format!(
            "create the virtual server {} ({t}) at {} in {at}",
            o.server, provider.name
        ));
    }
    a.steps.push(format!(
        "register node {name} in block {} slot {} (seed, node.toml, sealed block key, admin token in the keychain)",
        block.name, o.slot
    ));
    a.steps.push(format!(
        "boot {planned} into {}'s rescue system (a reset into it)",
        provider.name
    ));
    let boot_text = match &boot {
        Ok(b) if b.data => format!("{} (its rest: the data partition azlin-data0)", b.device),
        Ok(b) => b.device.clone(),
        Err(_) => "(no --boot-disk)".into(),
    };
    // the disks that carry a node's label: formatted when the server's own node sat on it or the
    // operator said the server held one that is gone; else the script stops at the first
    let wipe_labelled = o.wipe_labelled || checked.as_ref().is_some_and(|c| c.own);
    a.steps.push(format!(
        "over SSH into the rescue system: write the disk image of {} {} (profile {target}, checked against its signed manifest) to {boot_text}, node.toml and the profile's boot arguments to the ESP, XFS on {}; {}",
        image.as_ref().map_or("(no image)", |i| i.slug()),
        image.as_ref().map_or("", |i| i.version()),
        if disks.is_empty() { "nothing else".to_string() } else { disks.join(", ") },
        if wipe_labelled {
            "a disk that carries a node's label is formatted too"
        } else {
            "a disk that carries a node's label stops the script before it writes (--wipe-labelled when the server held a node that is gone)"
        }
    ));
    if planned.kind == ServerKind::Dedicated {
        a.steps.push(DISKS_COMPARED.to_string());
    }
    a.steps.push(format!(
        "node.toml: S3 over TLS on 443 with the block's certificate{}",
        if o.plain_http {
            format!(", plain HTTP on :{PLAIN_PORT} until it is loaded")
        } else {
            String::new()
        }
    ));
    a.steps.push(format!(
        "reboot and wait up to 10 minutes for {hostname}/health (at the server's IP: DNS comes with `azctl lb sync`)"
    ));
    if let Err(e) = &boot {
        a.warnings.push(format!("{e}: the run refuses"));
    }
    if let Some(e) = &disks_refused {
        a.warnings.push(format!("{e}: the run refuses"));
    }
    if let (Ok(b), false) = (&boot, disks.is_empty()) {
        if let Err(e) = check_disks(b, &disks) {
            a.warnings.push(format!("{e}: the run refuses"));
        }
    }
    match &tls_check {
        Ok(Some(w)) => a.warnings.push(w.clone()),
        Ok(None) => {}
        Err(e) => a.warnings.push(format!("{e}: the run refuses")),
    }
    if let Err(e) = &image {
        a.warnings.push(format!("{e:#}: the run refuses"));
    }
    if let Some(c) = &checked {
        for r in &c.refuses {
            a.warnings.push(format!("{r}: the run refuses"));
        }
        a.warnings.extend(c.notes.iter().cloned());
    }
    if let Some(n) = &slot_taken_by {
        a.warnings.push(format!(
            "slot {} of {} is taken by {n}: the run refuses (`azctl node replace {n} <server>` swaps a node)",
            o.slot, block.name
        ));
    }
    if name_taken {
        a.warnings.push(format!(
            "a node named {name} exists already: the run refuses"
        ));
    }
    if ip.is_none() && listed.is_some() {
        a.warnings.push(format!(
            "{} lists server {} without an IPv4: pass --ip, or wait until it is delivered",
            provider.name, o.server
        ));
    }
    if created.is_some() {
        a.warnings
            .push("a virtual server is billed by the hour from its creation".into());
    }
    let disk_sha256 = image
        .as_ref()
        .ok()
        .and_then(|i| i.artifact("disk").ok())
        .map(|disk| disk.sha256.clone());
    a.details = json!({
        "block": block.name,
        "slot": o.slot,
        "name": name,
        "hostname": hostname,
        "server": match &created {
            Some((t, at)) => json!({"provider": provider.name, "provider_type": provider.kind.id, "kind": "virtual", "name": o.server, "type": t, "location": at, "ip": ip, "wipe_labelled": wipe_labelled}),
            None => json!({
                "provider": provider.name, "provider_type": provider.kind.id, "kind": planned.kind, "id": o.server, "type": Value::Null, "location": Value::Null, "ip": ip,
                "words": words,
                "provider_name": checked.as_ref().map(|c| c.provider_name.clone()),
                "held_by": checked.as_ref().and_then(|c| c.held_by.clone()),
                "own": checked.as_ref().is_some_and(|c| c.own),
                "wipe_labelled": wipe_labelled,
            }),
        },
        "site": o.site,
        "profile": target,
        // contract 1 keeps `target` (now the profile) and `image_url` (always null: no URL is handed out)
        "target": target,
        "image_url": Value::Null,
        "image_sha256": disk_sha256,
        "image": image.as_ref().ok().map(|i| json!({"image_slug": i.slug(), "version": i.version(), "sha256": disk_sha256})),
        "boot_disk": boot.as_ref().ok().map(|b| json!({"device": b.device, "data_partition": b.data, "meta_disk": b.meta})),
        "data_disks": disks,
        "tls": {"port": ports.s3, "plain_port": tls.plain_port, "certificate": cert},
        "slot_taken_by": slot_taken_by,
    });
    // N-22: the node's only backup at the one-server stage, from the secrets repo or refused
    let offsite =
        super::offsite::for_new_node(super::offsite::repo_target(cfg, env)?, o.no_offsite);
    match &offsite {
        Ok(t) => match &t.url {
            Some(u) => a.steps.push(format!("node.toml [offsite]: the off-site copy to {u}")),
            None => a.warnings.push(
                "--no-offsite: this node keeps no off-site copy and pages offsite-missing while it leads its metadata group".into(),
            ),
        },
        Err(e) => a.warnings.push(format!("{e}: the run refuses")),
    }
    // what makes the run refuse, known before anything changes (`node replace` reads it)
    let mut refuses: Vec<String> = checked
        .as_ref()
        .map(|c| c.refuses.clone())
        .unwrap_or_default();
    if let Err(e) = &offsite {
        refuses.push(e.clone());
    }
    if let Some(n) = &slot_taken_by {
        refuses.push(format!("slot {} of {} is taken by {n}", o.slot, block.name));
    }
    if name_taken {
        refuses.push(format!("a node named {name} exists already"));
    }
    if let Err(e) = &boot {
        refuses.push(e.to_string());
    }
    if let Some(e) = &disks_refused {
        refuses.push(e.clone());
    }
    if let (Ok(b), false) = (&boot, disks.is_empty()) {
        if let Err(e) = check_disks(b, &disks) {
            refuses.push(e.to_string());
        }
    }
    if let Err(e) = &tls_check {
        refuses.push(e.clone());
    }
    if let Err(e) = &image {
        refuses.push(format!("{e:#}"));
    }
    if ip.is_none() && listed.is_some() {
        refuses.push(format!(
            "{} lists server {} without an IPv4: pass --ip, or wait until it is delivered",
            provider.name, o.server
        ));
    }
    a.details["refuses"] = json!(refuses);
    if o.dry_run {
        return Ok(a);
    }
    if let Some(n) = &slot_taken_by {
        return Err(out::err(
            out::REFUSED,
            format!("slot {} of {} is taken by {n}", o.slot, block.name),
        ));
    }
    if name_taken {
        return Err(out::err(
            out::REFUSED,
            format!("a node named {name} exists already"),
        ));
    }
    // the run that stopped created its server before it registered the node: another
    // --create would order (and bill) a second one
    if resuming && o.create.is_some() {
        return Err(out::err(
            out::REFUSED,
            format!("{name} was registered by a run that created its server already: run it again with that server (--server <id> --ip <ip>), not --create"),
        ));
    }
    let offsite = offsite.map_err(|e| out::err(out::REFUSED, e))?;
    let boot = boot?;
    if let Some(e) = disks_refused {
        return Err(out::err(out::REFUSED, e));
    }
    check_disks(&boot, &disks)?;
    tls_check.map_err(|e| out::err(out::REFUSED, e))?;
    let image = image?;
    let media = super::image::media(ctl, &image, "disk").await?;
    anyhow::ensure!(confirm(&what, o.yes)?, "cancelled");
    // the question may have waited for hours: the run goes on only while its lease is its own,
    // here and before each step that cannot be taken back
    operation::checkpoint(op)?;
    // the server is claimed again on what the destructive calls below act on: the plan's read
    // may be minutes old
    let claim = resolve_server(
        api,
        ctl,
        &provider,
        &o.server,
        o.create.as_deref(),
        o.location.as_deref(),
        o.ip.clone(),
        intent,
    )
    .await
    .map_err(|e| note_create_unknown(p, e))?;
    let server = claim.get().clone();
    let ip = claim.ip().to_string();
    if let Some((t, _)) = &created {
        p.did(format!(
            "created {server} ({}, {t}, IP {ip}; billed by the hour until it is deleted)",
            o.server
        ));
    }
    operation::checkpoint(op)?;
    let box_key = ctl.block_key(&block.name)?;
    let net = server_net(api, &provider, &server, &ip, o.ipv6.as_deref()).await;
    // Turso Cloud takes only tokens it minted (§4.9); a local sqld the environment's JWT seed
    let platform = super::secrets::turso_platform(cfg, env);
    let local = local_sqld(cfg.turso_url(env).as_deref()) || super::env::Env::of(env).is_dev();
    let has_seed = local && super::control::jwt_seed(env).is_some();
    let node_token = match node_token_source(platform.is_some(), has_seed) {
        Ok(TokenSource::Platform) => match &platform {
            Some(p) => Some(mint_node_token(p).await?),
            None => None,
        },
        Ok(TokenSource::LocalSeed) => None,
        Err(e) => return Err(out::err(out::NOT_CONFIGURED, e)),
    };
    let (node, mut toml) = ctl
        .node_add(
            &block,
            &box_key,
            o.slot,
            &name,
            &format!("{ip}:7000"),
            &hostname,
            Some(&ip),
            o.ipv6.as_deref(),
            node_token.clone(),
            ports,
            vec![],
            None,
            Dev::default(),
        )
        .await?;
    p.did(format!(
        "registered node {name} (id {}) in block {} slot {}",
        node.id, block.name, o.slot
    ));
    if server.kind == ServerKind::Dedicated {
        p.next(finish_provision_command(
            &name,
            &provider.name,
            &o.server,
            &ip,
            &boot,
            &disks,
        ));
    }
    toml.net = vec![net];
    toml.tls = tls.clone();
    // the metadata on the SSD, mirrored on data0, both by label (R01); none: on the data disks
    toml.meta = provisioned_meta(&boot);
    if let Some(jwt) = &node_token {
        // its end on record, so the upkeep renews it in time
        let now = azinit::util::now();
        let tx = azlin_token::upkeep::node_token_tx(node.id, &node.box_pubkey, jwt, now)
            .map_err(|e| anyhow::anyhow!(e))?;
        ctl.client.commit(&tx).await?;
    }
    let env_cfg = cfg.env_config(env);
    toml.dns = env_cfg.node_dns();
    // the node firewall is on unless the environment turns it off; the admin port opens to
    // admin_from, the cluster port to the block's other nodes until s3d's first poll names them
    let peers = ctl
        .nodes(Some(block.id))
        .await?
        .into_iter()
        .filter(|n| n.id != node.id)
        .filter_map(|n| n.ipv4.clone())
        .collect();
    toml.firewall = provision_firewall(env, env_cfg.node_firewall_on(), &env_cfg.admin_from, peers)
        .map_err(|e| anyhow::anyhow!(e))?;
    toml.ntp = env_cfg.ntp;
    toml.offsite = super::offsite::complete_for_node(cfg, env, offsite)?;
    // the building the server stands in, from the provider (the failure domain of `block
    // placement`); a provider that does not answer leaves it for `node sync-datacenters`
    let datacenter = adapter
        .servers(api, &provider)
        .await
        .unwrap_or_default()
        .into_iter()
        .find(|s| s.ip == ip)
        .and_then(|s| s.datacenter)
        .filter(|d| !d.is_empty());
    if datacenter.is_none() {
        say!("  {name}: no datacenter known for {ip} yet: `azctl node sync-datacenters` later");
    }
    // signed (AZLINSEC17 fix 5)
    ctl.node_change(node.id, |row| {
        row.site = o.site.clone();
        row.profile = Some(target.clone());
        row.datacenter = datacenter.clone();
    })
    .await?;
    let toml_path = super::config::config_dir()
        .join("nodes")
        .join(format!("{name}.toml"));
    super::config::write_private(&toml_path, toml.to_toml().as_bytes())?;
    ctl.node_toml_written(&name);
    p.did(format!("wrote {} (0600)", toml_path.display()));
    say!(
        "node {} ({name}) registered; node.toml at {}",
        node.id,
        toml_path.display()
    );
    operation::checkpoint(op)?;
    // what the script must not write, read before the reset (the other nodes' disks, and the label
    // wall as the flags ask for it): what cannot be compared is said among the warnings of the run
    // (X-AR4-24, X-DELTA-OPS-CMD-9)
    let walls = Walls::read(ctl, env, &claim, intent, Labelled::wiping(o.wipe_labelled)).await;
    for why in walls.uncompared() {
        say!("  {why}");
        a.warnings.push(why.clone());
    }
    let answer = Answer::of(o.host_key.as_deref(), o.yes);
    let rescue =
        super::rescue::session(api, &provider, &claim, o.ssh_key.as_deref(), answer).await?;
    p.did(format!("booted {server} into the rescue system"));
    let detail = format!("{name}: {} rescue + reset", claim.words());
    if let Some(w) = ctl.log_done("ctl", "node-provision", Some(&detail)).await {
        a.warnings.push(w);
    }
    operation::checkpoint(op)?;
    let boot_args = super::profiles::get(&target)?.boot_args;
    let flashed = flash(
        &claim,
        &media,
        &image.artifact("disk")?.sha256,
        &boot_args,
        &toml_path,
        &boot,
        &disks,
        &walls,
        rescue.password.expose(),
        &rescue.host_keys,
        answer,
        false,
    );
    if let Err(e) = flashed {
        note_cut_flash(p, &e, &boot.device, &ip);
        return Err(e);
    }
    p.did(format!(
        "wrote the image of profile {target} to {} on {ip} and rebooted",
        boot.device
    ));
    p.next(format!("azctl status {}", block.name));
    operation::checkpoint(op)?;
    let (probe, pin) = health_probe(&hostname, &ip, &tls, has_cert(ctl, &block).await);
    say!("provisioned; waiting for {probe} ...");
    wait_health_at(&probe, pin, 600).await?;
    say!("{name} is healthy");
    a.finish(json!({
        "node_id": node.id,
        "node_toml": toml_path.display().to_string(),
        "healthy": true,
    }));
    Ok(a)
}

fn gateway_of(ip: &str) -> String {
    // the guess when the provider names no gateway: the first address of the /26 the IP sits in
    let parts: Vec<u8> = ip.split('.').filter_map(|p| p.parse().ok()).collect();
    if parts.len() == 4 {
        return format!(
            "{}.{}.{}.{}",
            parts[0],
            parts[1],
            parts[2],
            (parts[3] & 0xC0) + 1
        );
    }
    ip.to_string()
}

fn wait_ssh(ip: &str, wait: Secs) -> anyhow::Result<()> {
    wait_port(ip, 22, "SSH", wait)
}

/// Waits up to `wait` for `ip:port` to accept a connection (`what` is the service, for the words).
/// Each try is a place to give up ([`crate::ctx::checkpoint`]): no connection is opened for a run
/// that was told to stop, and the wait between two ends at once with it.
fn wait_port(ip: &str, port: u16, what: &str, wait: Secs) -> anyhow::Result<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(wait.get());
    while std::time::Instant::now() < deadline {
        crate::ctx::checkpoint()?;
        if std::net::TcpStream::connect_timeout(
            &format!("{ip}:{port}").parse()?,
            std::time::Duration::from_secs(3),
        )
        .is_ok()
        {
            return Ok(());
        }
        // a cancelled run stops waiting at once, not after the minutes it would have waited
        if crate::ctx::sleep_blocking(std::time::Duration::from_secs(5)) {
            // the typed stop, not a sentence that says so (X-DELTA-STRUCT-KIT-4)
            return Err(anyhow::Error::new(crate::ctx::Cancelled)
                .context(format!("while waiting for {what} on {ip}")));
        }
    }
    anyhow::bail!("no {what} on {ip} after {} s", wait.get())
}

/// `node reset <node> [--hard]`: a reset (software, or hardware) at the provider whose server has
/// the node's IP. The plan (`dry_run`) reads the provider's list and sends nothing; the run asks,
/// resets, and answers with what it did (REVIEW28 WO-6).
pub async fn reset(
    ctl: &Ctl,
    api: &Api,
    node: &str,
    hard: bool,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    let n = ctl.node_by_name(node).await?;
    let ip = n
        .ipv4
        .clone()
        .ok_or_else(|| anyhow::anyhow!("{node} has no IPv4 in Turso"))?;
    let (provider, server) = find_server(api, &ip).await?;
    // the node's own server, found by the address its row names: right by construction
    let claim = target::claim_of_node(&n, server, ip.clone());
    let kind = if hard { "hardware" } else { "software" };
    let mut a = Action::destructive(
        "node reset",
        dry_run,
        format!(
            "{} reset of {node} ({})",
            if hard { "Hardware" } else { "Software" },
            claim.words()
        ),
        Targets::one(Target::own(TargetKind::Server, claim.words())),
    );
    a.steps = vec![
        format!(
            "send a {kind} reset to {} at {}",
            claim.words(),
            provider.name
        ),
        format!("{node} restarts; it serves again when `azctl status` shows it healthy"),
    ];
    a.details = json!({
        "node": node,
        "server": claim.get().id,
        "provider": provider.name,
        "ip": ip,
        "hard": hard,
    });
    if dry_run {
        return Ok(a);
    }
    anyhow::ensure!(
        confirm(&format!("{kind} reset of {node} ({})?", claim.words()), yes)?,
        "cancelled"
    );
    providers::adapter_of(&provider)?
        .reset(api, &provider, &claim.get().rented(), hard)
        .await?;
    if let Some(w) = ctl
        .log_done(
            "ctl",
            "node-reset",
            Some(&format!("{node}: {}", if hard { "hw" } else { "sw" })),
        )
        .await
    {
        a.warnings.push(w);
    }
    a.finish(json!({
        "node": node,
        "server": claim.get().id,
        "provider": provider.name,
        "hard": hard,
    }));
    Ok(a)
}

/// `node rescue <node>`: boots the node's server into the provider's rescue system. The plan
/// (`dry_run`) sends nothing; the run's result is [`rescue_doc`] - the address, the one-time root
/// password and the host keys - because the password is the operator's to use, so it is the
/// command's document and never a progress line (ARCH27 K11-2, REVIEW28 WO-6).
pub async fn rescue(
    ctl: &Ctl,
    api: &Api,
    node: &str,
    ssh_key: Option<&str>,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    let n = ctl.node_by_name(node).await?;
    let ip = n
        .ipv4
        .clone()
        .ok_or_else(|| anyhow::anyhow!("{node} has no IPv4 in Turso"))?;
    let (provider, server) = find_server(api, &ip).await?;
    let claim = target::claim_of_node(&n, server, ip.clone());
    let mut a = Action::destructive(
        "node rescue",
        dry_run,
        format!(
            "Boot {node} ({}) into the provider's rescue system",
            claim.words()
        ),
        Targets::one(Target::own(TargetKind::Server, claim.words())),
    );
    a.steps = vec![
        format!(
            "boot {} into {}'s rescue system (a reset into it)",
            claim.words(),
            provider.name
        ),
        format!("{node} leaves the block until it boots the image again"),
        "the one-time root password and the rescue system's host keys are this command's answer"
            .to_string(),
    ];
    a.details = json!({
        "node": node,
        "server": claim.get().id,
        "provider": provider.name,
        "ip": ip,
        "ssh_key": ssh_key.is_some(),
    });
    if dry_run {
        return Ok(a);
    }
    anyhow::ensure!(confirm(&format!("boot {node} ({}) into the rescue system? It leaves the block until it boots the image again", claim.words()), yes)?, "cancelled");
    let rescue = boot_rescue(api, &provider, &claim, ssh_key).await?;
    if let Some(w) = ctl.log_done("ctl", "node-rescue", Some(node)).await {
        a.warnings.push(w);
    }
    a.finish(rescue_doc(&ip, &rescue));
    Ok(a)
}

/// What `node rescue` answers: the address, the one-time root password (none when the SSH key
/// alone lets in) and the fingerprints of the host keys to check a manual login against. The
/// password is the operator's to use, so it is the command's document (stdout), never a progress
/// line: those go through the scrubber and into the AzCtl GUI's job log (ARCH27 K11-2).
pub fn rescue_doc(ip: &str, rescue: &providers::adapter::Rescue) -> Value {
    let password = Some(rescue.password.expose().as_str()).filter(|p| !p.is_empty());
    json!({
        "ip": ip,
        "password": password,
        "host_keys": fingerprints(&rescue.host_keys),
    })
}

/// The text of [`rescue_doc`].
pub fn rescue_text(d: &Value) -> String {
    let how = match d["password"].as_str() {
        Some(p) => format!(" (password {p})"),
        None => " (your SSH key)".to_string(),
    };
    let keys: Vec<&str> = d["host_keys"]
        .as_array()
        .map(|k| k.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let keys = if keys.is_empty() {
        String::new()
    } else {
        format!("; its SSH host keys: {}", keys.join(", "))
    };
    format!(
        "rescue system on {}{how}{keys}\n",
        d["ip"].as_str().unwrap_or("")
    )
}

/// `node replace <old> <new-server>`: provisions the new server into the old slot, changes the Raft
/// membership (the nodes re-read `nodes` on their next poll and reconfigure), starts the refill; the old
/// server is cancelled only with `--cancel-old`. The plan comes first (the provisioning's, with the
/// old slot counted free) and the old node leaves only when nothing in it refuses; it leaves in one
/// transaction, and a stop after that names the provisioning that finishes the replace.
///
/// One run per old node at a time (RF5): a run holds the lease `node-replace:<old>`, so two
/// operators never remove, rekey and provision into one slot at once. The command line's run takes
/// it by its admission and calls [`replace_held`]; the tests drive this standalone form, which takes
/// the lease of the row `node replace` by [`command_spec::within`].
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub async fn replace(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    api: &Api,
    old: &str,
    new_server: &str,
    provider: Option<&str>,
    boot: Option<String>,
    data_disks: Vec<String>,
    meta_disk: Option<String>,
    wipe_labelled: bool,
    cancel_old: bool,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    command_spec::within(ctl, "node replace", old, dry_run, |admitted| async move {
        replace_held(
            cfg,
            env,
            ctl,
            api,
            old,
            new_server,
            provider,
            boot,
            data_disks,
            meta_disk,
            wipe_labelled,
            cancel_old,
            dry_run,
            yes,
            admitted.op(),
        )
        .await
    })
    .await
}

/// [`replace`] under the lease of the run that calls it (`op`: none for a plan).
#[allow(clippy::too_many_arguments)]
pub async fn replace_held(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    api: &Api,
    old: &str,
    new_server: &str,
    provider: Option<&str>,
    boot: Option<String>,
    data_disks: Vec<String>,
    meta_disk: Option<String>,
    wipe_labelled: bool,
    cancel_old: bool,
    dry_run: bool,
    yes: bool,
    op: Option<&Operation>,
) -> anyhow::Result<Action> {
    let o = ctl.node_by_name(old).await?;
    let block = ctl
        .blocks()
        .await?
        .into_iter()
        .find(|b| b.id == o.block_id)
        .ok_or_else(|| anyhow::anyhow!("block of {old}"))?;
    let provider = providers::configured::pick(&api.cfg, &api.env, provider, Capability::Servers)?;
    let new = Server::dedicated(&provider.name, new_server);
    let mut boot = boot_disk(&new, boot.as_deref(), false)?;
    boot.meta = meta_disk.clone();
    let cert = has_cert(ctl, &block).await;
    let new_name = format!("{old}r");
    let opts = |dry_run: bool, wipe_labelled: bool| ProvisionOpts {
        server: new_server.into(),
        provider: Some(provider.name.clone()),
        create: None,
        location: None,
        block: block.name.clone(),
        slot: o.slot,
        name: Some(new_name.clone()),
        ip: None,
        ipv6: None,
        data_disks: data_disks.clone(),
        ssh_key: None,
        host_key: None,
        site: o.site.clone(),
        profile: o.profile.clone(),
        boot_disk: Some(boot.device.clone()),
        no_boot_disk_data: !boot.data,
        meta_disk: meta_disk.clone(),
        // a block without a certificate runs on the plain port: so does the newcomer
        plain_http: !cert,
        // the newcomer keeps the old node's choice: no copy only when the old one had none
        no_offsite: keeps_no_offsite(old),
        wipe_labelled,
        dry_run,
        yes: true,
        replacing: Some(old.to_string()),
    };
    // the plan: reads only, the old node still in place
    let planned = provision(cfg, env, ctl, api, opts(true, wipe_labelled)).await?;
    // whether the disks that carry a node's label are formatted: the flag, or the new server is
    // the old node's own. The plan answers, the run cannot: the old node's rows are gone by then
    let wipe_labelled = plan_wipes_labelled(&planned)?;
    let refuses = refusals(&planned);
    if dry_run {
        let mut a = replace_plan(planned, old, &block.name, o.slot, &new, cancel_old);
        for r in &refuses {
            a.warnings.push(format!("{r}: the run refuses"));
        }
        return Ok(a);
    }
    if !refuses.is_empty() {
        return Err(out::err(
            out::REFUSED,
            format!("{old} stays in its slot: {}", refuses.join("; ")),
        ));
    }
    anyhow::ensure!(confirm(&format!("replace {old} (block {}, slot {}) with {}? The new node rebuilds every piece of the slot from its peers", block.name, o.slot, server_words(&planned, &new)), yes)?, "cancelled");
    let mut p = Progress::new();
    // the cluster's other blocks whose key the old node holds (REVIEW27 R03), read before its
    // rows go; ARCH27 K3-6: everything the steps after the removal need is checked before it,
    // so a missing key or a cancelled unlock stops the run while the old node is still in place
    // - and before the drain, so a failed read leaves the node serving, not drained with no undo
    // (REVIEW28 C1-6)
    let fence = Fence::read(ctl, &o, &block).await?;
    // and the command that finishes the run is known before the first step that cannot be
    // undone: a failure after the removal names the rekeys (and the blocks the old node held,
    // which nothing could read again) and the provisioning into the freed slot
    let rekeys = fence.rekey_commands();
    let finish = finish_replace_command(
        &provider.name,
        new_server,
        &block.name,
        o.slot,
        &new_name,
        &boot,
        &data_disks,
        !cert,
        wipe_labelled,
    );
    p.next(format!("{} && {finish}", rekeys.join(" && ")));
    // RC32: a live old node is drained first (the balancer stops sending it clients); a dead one
    // does not answer, which is fine
    let ops = super::ops::Ops::new(cfg.clone(), env.to_string());
    let drained = match &ops {
        Ok(ops) => match super::sites::admin_post(
            ops,
            &o,
            azlin_proto::admin_doc::Route::Drain.path(),
            json!({}),
        )
        .await
        {
            Ok(_) => {
                say!("{old}: drained");
                true
            }
            Err(e) => {
                say!("{old}: not drained ({e:#}); replaced anyway");
                false
            }
        },
        Err(e) => {
            say!("{old}: not drained ({e:#}); replaced anyway");
            false
        }
    };
    // the old rows leave together so the slot is free; the nodes' poll turns this into a Raft
    // membership change (old out, new in) once the new row fills the slot again (RC12). M11: the
    // old node keeps the block's box key; the block gets a new one before the newcomer. Until
    // the removal is written the old node is the node: a stop before it undrains it again.
    let removed = match operation::checkpoint(op) {
        Ok(()) => fence.remove_under(ctl, &mut p, op).await,
        Err(e) => Err(e),
    };
    if let Err(e) = removed {
        if removal_unknown(&e) {
            // the COMMIT's answer was lost: the rows may be gone, and a node told to serve again
            // would be a node with no row. It stays drained until the registry says (OPS-CMD-18)
            p.maybe(format!(
                "removed {old} from block {} slot {} (the answer of the removal's commit was lost: `azctl node list` shows whether its rows are gone; {old} stays drained meanwhile - if it is still listed, run the replace again)",
                block.name, o.slot
            ));
        } else if let (true, Ok(ops)) = (drained, &ops) {
            // only a run whose lease is still its own puts the node back: one that lost it leaves
            // the node to the run that has the replace now
            let mine = match op {
                Some(op) => op.own(ctl, Vec::new()).await.is_ok(),
                None => true,
            };
            if !mine {
                p.next(format!(
                    "{old} stays drained: another run holds the replace of {old} now"
                ));
            } else {
                match super::sites::admin_post(ops, &o, azlin_proto::admin_doc::Route::Undrain.path(), json!({})).await {
                    Ok(_) => p.did(format!("undid the drain: {old} serves again")),
                    Err(u) => p.next(format!(
                        "{old} stays drained ({u:#}): run the replace again, or POST /admin/undrain at its admin port"
                    )),
                }
            }
        }
        return Err(p.fail(e));
    }
    fence.rekey(ctl, &mut p).await?;
    p.next(finish);
    let r = provision_steps(cfg, env, ctl, api, opts(false, wipe_labelled), &mut p, op).await;
    let provisioned = p.check(r)?;
    let mut cancelled = false;
    if cancel_old {
        let r = cancel_server_of(ctl, api, &o, yes).await;
        p.check(r)?;
        cancelled = o.ipv4.is_some();
    }
    let detail = format!("{old} -> {new_name} (server {new_server})");
    let logged = ctl.log_done("ctl", "node-replace", Some(&detail)).await;
    let result = json!({
        "removed": old,
        "node": new_name,
        "provision": provisioned.result.clone(),
        "old_server_cancelled": cancelled,
    });
    let mut a = replace_plan(provisioned, old, &block.name, o.slot, &new, cancel_old);
    a.warnings.extend(logged);
    a.finish(result);
    Ok(a)
}

/// The datacenter of the server at `ip` as its provider names the building; `None` for an
/// address that is no provider's server, or one whose provider names none.
pub fn datacenter_of(listed: &[providers::Listed], ip: &str) -> Option<String> {
    providers::server_at(listed, ip)
        .and_then(|(_, s)| s.datacenter.clone())
        .filter(|d| !d.is_empty())
}

/// `node sync-datacenters`: every node's datacenter from the providers' server lists, by its IPv4.
/// Returns `(node, old, new)` for every node whose datacenter changes.
pub async fn sync_datacenters(
    ctl: &Ctl,
    api: &Api,
    dry_run: bool,
) -> anyhow::Result<Vec<(String, Option<String>, Option<String>)>> {
    let listed = providers::servers_by_provider(api).await;
    if listed.is_empty() {
        return Err(out::err(
            out::NOT_CONFIGURED,
            format!(
                "no server provider with an API in {} (`azctl providers list`)",
                api.env
            ),
        ));
    }
    for (p, r) in &listed {
        if let Err(e) = r {
            say!("{}: not read ({e})", p.name);
        }
    }
    let mut changed = Vec::new();
    for n in ctl.nodes(None).await? {
        let Some(ip) = n.ipv4.as_deref() else {
            continue;
        };
        let Some(dc) = datacenter_of(&listed, ip) else {
            continue;
        };
        if n.datacenter.as_deref() == Some(dc.as_str()) {
            continue;
        }
        if !dry_run {
            let set = Some(dc.clone());
            ctl.node_change(n.id, |row| row.datacenter = set.clone())
                .await?;
        }
        changed.push((n.name.clone(), n.datacenter.clone(), Some(dc)));
    }
    Ok(changed)
}

/// The production placement (planning/architecture.md §2.10): 4+2 over 3 datacenters, 2 pieces each.
pub const PRODUCTION_LAYOUT: &str = "4+2 over 3 datacenters, 2 pieces each";

/// `block placement <block>`'s document: where the block's pieces live and the loud warnings
/// (it does not survive the loss of a datacenter; live off the production rule).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlockPlacement {
    pub block: String,
    pub k: u32,
    pub m: u32,
    pub slots: Vec<azlin_proto::control::SlotPlace>,
    pub per_datacenter: std::collections::BTreeMap<String, u32>,
    pub max_per_datacenter: u32,
    /// The slot layout's verdict (one piece of every chunk per slot).
    pub survives_datacenter_loss: bool,
    /// What the watcher claims about losing one datacenter ([`azlin_proto::control::dc_loss_claim`]):
    /// `true` it certainly survives, `false` it certainly does not, none when the rows do not say.
    /// For a block with no parity of its own this, not the slot layout, is the statement
    /// (REVIEW28 LANE-3-2).
    pub dc_loss_claim: Option<bool>,
    pub verdict: String,
    pub production_rule: String,
    pub follows_production_rule: bool,
    pub warnings: Vec<String>,
}

/// `block placement` without a block: every block's placement.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlacementDoc {
    pub blocks: Vec<BlockPlacement>,
}

/// What `block placement` says of a block with no parity of its own (stage 0's 1+0 that a
/// cluster's servers join past its slots): its slot is no statement about it, the cluster map
/// places 4+2 over all of its servers ([`azlin_proto::control::dc_loss_claim`]).
fn no_parity_verdict(block: &Block, nodes: &[Signed<Node>], claim: Option<bool>) -> String {
    let servers: Vec<&Signed<Node>> = nodes.iter().filter(|n| n.block_id == block.id).collect();
    let unknown: Vec<&str> = servers
        .iter()
        .filter(|n| azlin_proto::control::failure_domain(n).is_none())
        .map(|n| n.name.as_str())
        .collect();
    let domains: std::collections::BTreeSet<String> = servers
        .iter()
        .filter_map(|n| azlin_proto::control::failure_domain(n))
        .collect();
    let (data, parity) = (
        azlin_proto::placement::DATA_SHARDS,
        azlin_proto::placement::PARITY_SHARDS,
    );
    let needed = azlin_proto::placement::SHARDS.div_ceil(parity);
    if servers.is_empty() {
        format!("a {}+0 block without a server: nothing to claim", block.k)
    } else if claim == Some(false) {
        format!(
            "{} server(s) in {} datacenter(s): the cluster map places {}+{parity} over all of them, at most {parity} pieces of a chunk in one datacenter, so fewer than {needed} datacenters cannot survive the loss of one",
            servers.len(),
            domains.len(),
            data
        )
    } else if !unknown.is_empty() {
        format!(
            "datacenter unknown for {}: no claim of datacenter redundancy (`azctl node sync-datacenters`)",
            unknown.join(", ")
        )
    } else {
        format!(
            "{} server(s) in {} datacenter(s): the cluster map places {}+{parity} over all of them under its own rule, which this command does not read: no claim",
            servers.len(),
            domains.len(),
            data
        )
    }
}

/// `block placement <block>`: the placement and the loud warnings (wrong layout, unknown
/// datacenters, too many pieces in one). A block with parity is judged by its slots, as always; a
/// block with no parity of its own is judged by the watcher's claim, which looks at all its
/// servers: the slot verdict of a 1+0 block said "does NOT survive" of a cluster of three
/// servers in three datacenters, while the watcher (rightly) made no such claim
/// (REVIEW28 LANE-3-2, P2-2).
pub fn placement_doc(block: &Block, nodes: &[Signed<Node>], trial: bool) -> BlockPlacement {
    let p = azlin_proto::control::placement(block, nodes);
    let claim = azlin_proto::control::dc_loss_claim(block, nodes);
    let laid_out = block.m > 0;
    let verdict = if laid_out {
        p.verdict.clone()
    } else {
        no_parity_verdict(block, nodes, claim)
    };
    let mut warnings = Vec::new();
    if (laid_out && !p.survives_datacenter_loss) || (!laid_out && claim == Some(false)) {
        warnings.push(format!(
            "block {} does NOT survive the loss of one datacenter: {verdict}",
            p.block
        ));
    }
    let domains = p
        .per_datacenter
        .keys()
        .filter(|d| d.as_str() != "unknown")
        .count();
    let production = p.k == 4 && p.m == 2 && domains == 3 && p.max_per_datacenter == 2;
    if !production && !trial {
        warnings.push(format!(
            "block {} is {}+{} over {domains} datacenter(s): the production rule is {PRODUCTION_LAYOUT}",
            p.block, p.k, p.m
        ));
    }
    BlockPlacement {
        block: p.block.clone(),
        k: p.k,
        m: p.m,
        slots: p.slots.clone(),
        per_datacenter: p.per_datacenter.clone(),
        max_per_datacenter: p.max_per_datacenter,
        survives_datacenter_loss: p.survives_datacenter_loss,
        dc_loss_claim: claim,
        verdict,
        production_rule: PRODUCTION_LAYOUT.to_string(),
        follows_production_rule: production,
        warnings,
    }
}

/// The text of `block placement`.
pub fn placement_text(d: &BlockPlacement) -> String {
    let mut t = if d.m > 0 {
        format!(
            "block {} ({}+{}): one piece of every chunk per slot\n",
            d.block, d.k, d.m
        )
    } else {
        format!(
            "block {} ({}+{}): no parity of its own; the cluster map places chunks over all its servers\n",
            d.block, d.k, d.m
        )
    };
    for s in &d.slots {
        t.push_str(&format!(
            "  slot {:<2} {:<10} site {:<10} datacenter {}\n",
            s.slot,
            s.node.as_deref().unwrap_or("(no node)"),
            s.site.as_deref().unwrap_or("?"),
            s.datacenter.as_deref().unwrap_or("UNKNOWN")
        ));
    }
    t.push_str("pieces per datacenter:\n");
    for (dc, c) in &d.per_datacenter {
        t.push_str(&format!("  {dc:<24} {c}\n"));
    }
    // a block with parity answers yes or no from its slots; one without, from the claim
    let answer = if d.m > 0 {
        if d.survives_datacenter_loss {
            "yes"
        } else {
            "NO"
        }
    } else {
        match d.dc_loss_claim {
            Some(true) => "yes",
            Some(false) => "NO",
            None => "no claim",
        }
    };
    t.push_str(&format!(
        "survives the loss of one datacenter: {answer}\n  {}\n",
        d.verdict
    ));
    for w in &d.warnings {
        t.push_str(&format!("WARNING: {w}\n"));
    }
    t
}

/// `bucket move <bucket> --finish` with the node admin tokens at hand (RC31): the old block's leader
/// purges its moved-away copy through Raft (`/admin/purge-moved`; tombstones under the retention would
/// stay for ever on a block that stops loading the row), then [`bucket_move`]'s finish deletes what
/// is left through S3 and removes the knob. All of it under the bucket's lease, and the purge only
/// after the old copy's time is over (or `--yes`), the blocks are not served by one cluster, and the
/// proof of the run (REVIEW28 C1-1, C1-16, X-AR1-5): it used to purge first, with no lease and no
/// look at the 7 days, which the later deletion checked.
pub async fn bucket_move_finish(
    ops: &super::ops::Ops,
    bucket: &str,
    yes: bool,
) -> anyhow::Result<()> {
    bucket_finish_action(ops, bucket, yes).await.map(|_| ())
}

/// [`bucket_move_finish`], answering with the action document (REVIEW28 WO-6): its result is the
/// bucket and the old copy that went.
pub async fn bucket_finish_action(
    ops: &super::ops::Ops,
    bucket: &str,
    yes: bool,
) -> anyhow::Result<Action> {
    command_spec::within(
        &ops.ctl,
        "bucket move",
        bucket,
        false,
        |admitted| async move { bucket_finish_held(ops, bucket, yes, admitted.held()?).await },
    )
    .await
}

/// [`bucket_finish_action`] under the lease of the run that calls it: `bucket move --finish` takes
/// it by its admission, the move of a drained site by [`command_spec::within`].
pub async fn bucket_finish_held(
    ops: &super::ops::Ops,
    bucket: &str,
    yes: bool,
    op: &Operation,
) -> anyhow::Result<Action> {
    match finish_purging(ops, bucket, yes, op).await? {
        MoveDone::Finished { block, objects } => {
            let mut a = finish_action(bucket, &block, false);
            a.finish(json!({ "bucket": bucket, "old_block": block, "deleted_objects": objects }));
            Ok(a)
        }
        // `--finish` ends in a finish or in an error; any other end is a bug, not a document
        other => anyhow::bail!("bucket move --finish of {bucket} ended as {other:?}"),
    }
}

/// What the finish of `bucket`'s move acts on, for the plan and the run: the old copy on `old`.
fn finish_action(bucket: &str, old: &str, dry_run: bool) -> Action {
    let mut a = Action::destructive(
        "bucket move",
        dry_run,
        format!("Delete the old copy of bucket {bucket} on block {old}"),
        Targets::one(Target::own(
            TargetKind::Bucket,
            format!("the old copy of bucket {bucket} on block {old}"),
        )),
    );
    a.steps = vec![format!(
        "the old block purges its moved-away copy of {bucket} through Raft, then what is left is deleted through S3 and the move's knob goes"
    )];
    a
}

/// What a `--finish` of `bucket` acts on, with every refusal that comes before anything is asked
/// or deleted: there is a finished move whose old copy is on another block than the bucket's row
/// names, its time is over (or `--yes`), and the two blocks are not one cluster's (REVIEW28 C1-16,
/// X-AR1-5). The run and the plan ask this one function; `raw` is the move's knob as the database
/// has it now, the text a cleanup compares against.
struct FinishState {
    old: Signed<Block>,
    /// The block the bucket is on now.
    live: Signed<Block>,
    raw: String,
    /// What the maps do not say ([`refuse_one_group`]).
    open: Vec<String>,
}

async fn finish_state(ctl: &Ctl, bucket: &str, yes: bool) -> anyhow::Result<FinishState> {
    let knob = format!("bucket_move:{bucket}");
    let text = ctl
        .rows(
            "select value from node_config where key = ?",
            args![knob.clone()],
        )
        .await?
        .first()
        .and_then(|r| r.get("value"))
        .cloned();
    let row = ctl
        .buckets(None)
        .await?
        .into_iter()
        .find(|x| x.name == bucket)
        .ok_or_else(|| anyhow::anyhow!("no bucket {bucket}"))?;
    let (old_block, moved_at, raw) = match (
        text.as_deref()
            .and_then(azlin_proto::control::parse_bucket_move),
        &text,
    ) {
        (Some((old, at, _)), Some(raw)) if old != row.block_id => (old, at, raw.clone()),
        _ => anyhow::bail!("no finished move of {bucket} to clean up"),
    };
    ensure_old_copy_may_go(&row, UnixSecs::new(moved_at), yes)?;
    let blocks = ctl.blocks().await?;
    let find = |id: i64| {
        blocks
            .iter()
            .find(|x| x.id == id)
            .ok_or_else(|| anyhow::anyhow!("block {id} of {bucket}'s move"))
    };
    let (old, live) = (find(old_block)?, find(row.block_id)?);
    let open = refuse_one_group(ctl, old, live).await?;
    Ok(FinishState {
        old: old.clone(),
        live: live.clone(),
        raw,
        open,
    })
}

/// How a `bucket move` run ended, for the action document (REVIEW28 WO-6).
#[derive(Debug)]
enum MoveDone {
    /// A switched move's pending sweep ran, and nothing else was asked.
    Swept,
    /// The bucket moved: what the passes carried.
    Moved {
        from: String,
        to: String,
        objects: u64,
        bytes: u64,
        deleted: u64,
    },
    /// The old copy on `block` went: `objects` of them deleted through S3.
    Finished { block: String, objects: u64 },
}

/// [`bucket_move_finish`] under its lease.
async fn finish_purging(
    ops: &super::ops::Ops,
    bucket: &str,
    yes: bool,
    op: &Operation,
) -> anyhow::Result<MoveDone> {
    let ctl = &ops.ctl;
    // the old copy is what a pending sweep reads: it runs first, and the old copy stays while it
    // is still pending (the old block refuses the purge then too)
    run_pending_sweep(ctl, bucket, op).await?;
    let st = finish_state(ctl, bucket, yes).await?;
    let (old_block, raw) = (st.old.id, st.raw);
    let knob = format!("bucket_move:{bucket}");
    let master = ctl.token_master()?;
    let http = super::testing::http_client();
    let live = move_client(ctl, &master, &st.live, bucket);
    let old = move_client(ctl, &master, &st.old, bucket);
    two_places::old_copy(&http, &live, &old).await?;
    // the purge goes through Raft on the old block and cannot be taken back: under the proof
    let _proof = op
        .own(ctl, old_copy_checks(bucket, old_block, &knob, &raw))
        .await?;
    let mut last = String::from("no node of the old block");
    let mut purged = None;
    for n in ctl.nodes(Some(old_block)).await? {
        // the purge goes to the server itself and not to the address of its cluster
        let server = S3Client {
            endpoint: n.public_url.trim_end_matches('/').to_string(),
            ..old.clone()
        };
        match two_places::place_of(&http, &live, &server).await {
            Ok(Place::Another) => {}
            Ok(Place::Same) => return Err(two_places::one_place(&live, &server)),
            Err(e) => {
                last = format!("{e:#}");
                continue;
            }
        }
        let body = json!({ "bucket": bucket, "early": yes });
        match super::sites::admin_post(
            ops,
            &n,
            azlin_proto::admin_doc::Route::PurgeMoved.path(),
            body,
        )
        .await
        {
            Ok(text) => {
                purged = Some(text);
                break;
            }
            // a follower answers 503 "not the leader": the next node
            Err(e) => last = format!("{e:#}"),
        }
    }
    match purged {
        Some(t) => say!("  the old block purged its copy of {bucket}: {}", t.trim()),
        None => say!("  the old block's leader did not purge the copy of {bucket} ({last}); it is deleted through S3 (its tombstones stay under the retention there)"),
    }
    bucket_move_held(ctl, bucket, "", true, yes, op).await
}

/// One object as a listing names it (the move's copy passes, RC4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub key: String,
    pub etag: String,
    pub size: u64,
    /// The source node's clock (`LastModified`); `i64::MAX` when it does not parse (copied again).
    pub last_modified: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveStep {
    /// The source's object to the destination, as the mover's copy (its mark, [`moved_mark`]).
    Copy,
    /// Gone from the source: deleted on the destination (before the switch only the mover
    /// writes there).
    Delete,
    /// After the switch, a late write of the source over the destination's object: only while
    /// that is the mover's copy, which the destination checks in the write's own entry
    /// (PutIfMoved, [`azlin_proto::raft::IF_MOVED_HEADER`]).
    CopyOverMoved,
    /// After the switch, a key the source no longer has: the destination's DeleteMoved deletes
    /// its current version only while it is the mover's copy ([`azlin_proto::raft::IF_MOVED_HEADER`]).
    DeleteMoved,
}

/// The mark every copy of the mover carries (the contract's
/// [`azlin_proto::raft::MOVED_HEADER`]: `x-amz-meta-azlin-moved: <the move's knob>`), as a header
/// of its PUT or multipart upload. Only the operator's credential writes it (the S3 front drops
/// the service's metadata from anyone else's write), so the destination knows the mover's copies
/// exactly: [`azlin_proto::raft::RaftRequest::DeleteMoved`] deletes nothing else (OD21).
pub fn moved_mark(knob: &str) -> (String, String) {
    (
        azlin_proto::raft::MOVED_HEADER.to_string(),
        knob.to_string(),
    )
}

/// What a copy pass does with one key (RC4): `src` / `dst` = the key in each block's listing,
/// `since` = the source's time when the previous pass began (`None` on the first pass). Before the
/// switch only the mover writes to the destination, so it follows the source: a key the source
/// lost is deleted there. The first pass copies every key, also one that an earlier run left there:
/// at the switch, this run has read back every object of the destination ([`copy_object`]).
pub fn move_step(
    src: Option<&Listed>,
    dst: Option<&Listed>,
    since: Option<i64>,
) -> Option<MoveStep> {
    match (src, dst) {
        (Some(_), None) => Some(MoveStep::Copy),
        (None, Some(_)) => Some(MoveStep::Delete),
        (None, None) => None,
        (Some(s), Some(d)) => match since {
            Some(t) if s.last_modified < t && s.size == d.size => None,
            Some(_) | None => Some(MoveStep::Copy),
        },
    }
}

/// What the sweep after the switch does with one key: `frozen` = the freeze on the source's
/// clock. A write the source committed after the freeze is carried over, only over the mover's
/// copy (PutIfMoved, [`MoveStep::CopyOverMoved`]) or where the destination has nothing
/// (`If-None-Match: *`). A key the source no longer has was deleted there after the final pass copied it (an
/// operator's freeze takes its owner's deletes, RODEL25, OD21): the destination's DeleteMoved
/// deletes it there too, only while its current version is the mover's copy. The mover's copy is
/// known by its mark, never by the destination's clock: a client's write there always stays.
pub fn sweep_step(
    src: Option<&Listed>,
    dst: Option<&Listed>,
    frozen: i64,
) -> Option<(MoveStep, Vec<(String, String)>)> {
    match (src, dst) {
        (Some(x), None) if x.last_modified >= frozen => Some((
            MoveStep::Copy,
            vec![("if-none-match".to_string(), "*".to_string())],
        )),
        (Some(x), Some(_)) if x.last_modified >= frozen => {
            Some((MoveStep::CopyOverMoved, if_moved()))
        }
        (None, Some(_)) => Some((MoveStep::DeleteMoved, if_moved())),
        _ => None,
    }
}

/// The header that makes a PUT, a CompleteMultipartUpload or a DELETE on the destination a
/// move's own (PutIfMoved, DeleteMoved): applied only while the key's current version is the
/// mover's copy, else 412.
fn if_moved() -> Vec<(String, String)> {
    vec![(
        azlin_proto::raft::IF_MOVED_HEADER.to_string(),
        "1".to_string(),
    )]
}

/// The headers a moved object keeps (RC4): its content type (returned apart), and
/// `x-amz-meta-*`, `cache-control`, `content-disposition`, `content-encoding` as extra `PUT`
/// headers, lower case. An earlier move's mark is not one: the copy gets this move's.
pub fn copied_headers(got: &[(String, String)]) -> (String, Vec<(String, String)>) {
    let mut ct = String::new();
    let mut extra = Vec::new();
    let old_mark = moved_mark("").0;
    for (k, v) in got {
        let k = k.to_ascii_lowercase();
        if k == "content-type" {
            ct = v.clone();
        } else if k == old_mark {
            continue;
        } else if k.starts_with("x-amz-meta-")
            || k == "cache-control"
            || k == "content-disposition"
            || k == "content-encoding"
        {
            extra.push((k, v.clone()));
        }
    }
    (ct, extra)
}

/// How long the source stays read-only before the final pass (RC4): past two control polls of its
/// nodes (their own interval: [`super::dev::DEV_POLL_SECS`] in the dev environment, the node's
/// default elsewhere), so every node refuses writes, plus the time a write that began before may
/// take to commit. ARCH27 K1-7: it said 30 s for "two polls of 10 s" while nodes poll every 30 s.
pub fn freeze_secs(env: &str) -> u64 {
    if super::env::Env::of(env).is_dev() {
        2 * super::dev::DEV_POLL_SECS.get() + 2
    } else {
        azlin_proto::cadence::move_freeze(azlin_proto::cadence::POLL).get()
    }
}

/// Objects up to this size are copied in one request; bigger ones as a multipart of parts of
/// this size, larger ones past 625 GiB ([`part_plan`]). One part is the mover's memory.
const MOVE_PART: ByteSize = ByteSize::mib(64);

/// The parts a multipart copy of an object of `size` bytes is sent in: `preferred` bytes each
/// while that keeps to S3's 10,000 parts, larger past it (ARCH27 K8-4: a fixed 64 MiB part made
/// an object over 625 GiB need part 10,001, so its bucket could never move and an archive holding
/// it could never be imported). An object past 5 TiB has none.
pub fn part_plan(key: &str, size: ByteSize, preferred: ByteSize) -> anyhow::Result<PartPlan> {
    PartPlan::s3(size, preferred).ok_or_else(|| {
        anyhow::anyhow!(
            "{key:?}: {} is past the largest object S3 takes in parts (5 TiB)",
            size.iec()
        )
    })
}
/// How far two nodes' clocks may be apart as the copy passes judge them: a key's `LastModified` is
/// stamped by the leader that took the write, and "when the pass began" is the `Date` of whichever
/// node answered the probe. Nodes keep SNTP time to the second with 0-1 s of error (ARCH27 K8-7), so
/// two of them are up to 2 s apart, the `Date` header has whole seconds (1 s more), and 5 s leaves
/// slack. A write stamped in the margin before a pass began is copied again, which is harmless: the
/// copy is idempotent (REVIEW28 C1-15).
const COPY_CLOCK_MARGIN: Secs = Secs::new(5);

/// `t`, a time on the source's clock, less [`COPY_CLOCK_MARGIN`]: from where a pass looks for
/// writes since `t`.
fn earlier_by_skew(t: i64) -> i64 {
    t.saturating_sub(COPY_CLOCK_MARGIN.to_i64())
}

/// Copy passes while the source stays writable; a pass that changes at most
/// [`MOVE_SMALL_DELTA`] objects lets the final, frozen pass begin.
const MOVE_MAX_PASSES: usize = 6;
const MOVE_SMALL_DELTA: u64 = 200;
/// Objects copied at once.
const MOVE_PARALLEL: usize = 8;

/// One block's listing of the bucket, page by page.
struct Lister<'a> {
    http: &'a reqwest::Client,
    c: &'a S3Client,
    token: Option<String>,
    buf: std::collections::VecDeque<Listed>,
    done: bool,
}

impl<'a> Lister<'a> {
    fn new(http: &'a reqwest::Client, c: &'a S3Client) -> Self {
        Lister {
            http,
            c,
            token: None,
            buf: Default::default(),
            done: false,
        }
    }

    /// Fetches the next page when the buffer ran empty.
    async fn ensure(&mut self) -> anyhow::Result<()> {
        if !self.buf.is_empty() || self.done {
            return Ok(());
        }
        let req = self.c.list_v2(
            azinit::util::now(),
            "",
            None,
            1000,
            self.token.as_deref(),
            None,
        );
        let (st, _, body) = super::testing::send(self.http, req).await?;
        anyhow::ensure!(st == 200, "list on {}: {st}", self.c.endpoint);
        let page = azlin_proto::s3req::parse_list_v2(&String::from_utf8_lossy(&body));
        for o in page.contents {
            self.buf.push_back(Listed {
                last_modified: azlin_proto::time::parse_iso(&o.last_modified).unwrap_or(i64::MAX),
                key: o.key,
                etag: o.etag,
                size: o.size,
            });
        }
        self.done = !page.is_truncated || page.next_token.is_none();
        self.token = page.next_token;
        Ok(())
    }
}

/// The source's own clock (its `Date` header): `LastModified` comes from it, not from this machine.
async fn server_time(http: &reqwest::Client, c: &S3Client) -> i64 {
    let local = azinit::util::now();
    let req = c.list_v2(local, "", None, 1, None, None);
    match super::testing::send(http, req).await {
        Ok((_, h, _)) => super::testing::header(&h, "date")
            .and_then(azlin_proto::time::parse_http_date)
            .unwrap_or(local - 300),
        Err(_) => local - 300,
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct PassStats {
    copied: u64,
    bytes: u64,
    deleted: u64,
    /// Changed on the source while copied: the next pass looks again.
    skipped: u64,
    /// Deleted on the source while copied (an operator's freeze takes its owner's deletes): the
    /// next pass, or the sweep after the switch, deletes the destination's copy.
    gone: u64,
    /// After the switch: the destination already held a newer write (kept).
    conflicts: u64,
}

enum Copied {
    Bytes(u64),
    /// Deleted on the destination (the source no longer has it).
    Deleted,
    /// Overwritten on the source meanwhile.
    Changed,
    /// Deleted on the source meanwhile.
    Gone,
    /// The destination refused a conditional write: it holds a newer one.
    Conflict,
}

/// A stretch of a file: its length and its hash.
#[derive(Debug, PartialEq, Eq)]
struct Piece {
    len: ByteSize,
    hash: blake3::Hash,
}

impl Piece {
    fn of(data: &[u8]) -> Piece {
        Piece {
            len: ByteSize::of_len(data.len()),
            hash: blake3::hash(data),
        }
    }
}

/// What the destination holds, read back after a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadBack {
    /// The bytes that were sent.
    Same,
    /// Other bytes.
    Differs,
    /// No copy of the mover any more: somebody wrote or deleted the key meanwhile.
    Replaced,
}

/// Who writes to the destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Writers {
    /// Before the switch: the mover alone.
    Mover,
    /// After it: the bucket's own users too.
    Everyone,
}

/// Reads the mover's copy of `key` on the destination to its end and compares it with what was sent
/// there: `sent`, piece by piece in order. Memory: one piece.
async fn read_back(
    http: &reqwest::Client,
    dst: &S3Client,
    key: &str,
    sent: &[Piece],
) -> anyhow::Result<ReadBack> {
    use super::testing::{header, send};
    let now = azinit::util::now;
    let (st, h, _) = send(http, dst.head_object(now(), key)).await?;
    if st == 404 {
        return Ok(ReadBack::Replaced);
    }
    anyhow::ensure!(st == 200, "{key}: HEAD on the destination answered {st}");
    if header(&h, &moved_mark("").0).is_none() {
        return Ok(ReadBack::Replaced);
    }
    let version = header(&h, "etag").unwrap_or("").to_string();
    let mut start = 0u64;
    for (i, piece) in sent.iter().enumerate() {
        let next = start.saturating_add(piece.len.get());
        // the last piece is read to the end of the file, so a copy that is too long is seen
        let range = match (i, i + 1 == sent.len()) {
            (0, true) => None,
            (_, true) => Some((start, None)),
            (_, false) => Some((start, Some(next.saturating_sub(1)))),
        };
        let same = vec![("if-match".to_string(), version.clone())];
        let (st, _, data) = send(http, dst.get_object(now(), key, range, same)).await?;
        if st == 404 || st == 412 {
            return Ok(ReadBack::Replaced);
        }
        anyhow::ensure!(
            st == 200 || st == 206,
            "{key}: reading the copy back answered {st}: {}",
            snippet(&data)
        );
        if Piece::of(&data) != *piece {
            return Ok(ReadBack::Differs);
        }
        start = next;
    }
    Ok(ReadBack::Same)
}

/// How a copy of a file of `size` ended, from what was read back.
///
/// # Errors
/// The destination does not hold what was sent there. After the switch a write or delete of the
/// bucket's users is no error: theirs is the newer one and stays.
fn copy_ended(
    back: ReadBack,
    writers: Writers,
    dst: &S3Client,
    key: &str,
    size: ByteSize,
) -> anyhow::Result<Copied> {
    match (back, writers) {
        (ReadBack::Same, _) => Ok(Copied::Bytes(size.get())),
        (ReadBack::Replaced, Writers::Everyone) => Ok(Copied::Conflict),
        (ReadBack::Replaced, Writers::Mover) => anyhow::bail!(
            "{key}: the copy on {} was gone or replaced when it was read back, and nobody but this run writes there",
            dst.endpoint
        ),
        (ReadBack::Differs, _) => anyhow::bail!(
            "{key}: {} holds other bytes than were sent there",
            dst.endpoint
        ),
    }
}

fn snippet(b: &[u8]) -> String {
    String::from_utf8_lossy(b).chars().take(200).collect()
}

/// Copies one object from `src` to `dst` with its headers and the move's `mark`
/// ([`moved_mark`]), and reads the copy back from `dst` to compare it with what was sent: after the
/// switch the old copy is deleted, so the new one must hold every byte. `cond` are the
/// destination's conditions (`If-None-Match: *` / `If-Match`), empty before the switch. Memory: one
/// part.
async fn copy_object(
    http: &reqwest::Client,
    src: &S3Client,
    dst: &S3Client,
    o: &Listed,
    cond: Vec<(String, String)>,
    mark: &(String, String),
    part: ByteSize,
) -> anyhow::Result<Copied> {
    use super::testing::{header, send};
    let now = azinit::util::now;
    let writers = if cond.is_empty() {
        Writers::Mover
    } else {
        Writers::Everyone
    };
    if ByteSize::new(o.size) <= part {
        let (st, h, data) = send(http, src.get_object(now(), &o.key, None, vec![])).await?;
        if st == 404 {
            return Ok(Copied::Gone);
        }
        anyhow::ensure!(
            st == 200,
            "{}: GET on the source answered {st}: {}",
            o.key,
            snippet(&data)
        );
        let (ct, mut extra) = copied_headers(&h);
        extra.push(mark.clone());
        extra.extend(cond);
        let size = ByteSize::of_len(data.len());
        let sent = [Piece::of(&data)];
        let (pst, _, body) = send(http, dst.put_object(now(), &o.key, data, &ct, extra)).await?;
        if pst == 412 {
            return Ok(Copied::Conflict);
        }
        anyhow::ensure!(
            pst == 200,
            "{}: PUT on the destination answered {pst}: {}",
            o.key,
            snippet(&body)
        );
        let back = read_back(http, dst, &o.key, &sent).await?;
        return copy_ended(back, writers, dst, &o.key, size);
    }
    // a big object: its headers, then ranges of this one version (If-Match) as parts
    let plan = part_plan(&o.key, ByteSize::new(o.size), part)?;
    let (hst, h, _) = send(http, src.head_object(now(), &o.key)).await?;
    if hst == 404 {
        return Ok(Copied::Gone);
    }
    anyhow::ensure!(hst == 200, "{}: HEAD on the source answered {hst}", o.key);
    let version = header(&h, "etag").unwrap_or("").to_string();
    let (ct, mut extra) = copied_headers(&h);
    if !ct.is_empty() {
        extra.push(("content-type".into(), ct));
    }
    extra.push(mark.clone());
    let create = dst.build(
        now(),
        "POST",
        dst.object_path(&o.key),
        vec![("uploads".into(), String::new())],
        extra,
        vec![],
        "",
    );
    let (cst, _, body) = send(http, create).await?;
    anyhow::ensure!(
        cst == 200,
        "{}: CreateMultipartUpload answered {cst}: {}",
        o.key,
        snippet(&body)
    );
    let text = String::from_utf8_lossy(&body).to_string();
    let upload_id = azlin_proto::s3req::xml_text(&text, "UploadId")
        .map(String::from)
        .ok_or_else(|| anyhow::anyhow!("{}: no UploadId", o.key))?;
    let mut sent = Vec::new();
    let parts: anyhow::Result<Result<Vec<(u32, String)>, Copied>> = async {
        let mut parts = Vec::new();
        for i in 0..plan.parts {
            let Some((start, len)) = plan.range(i) else {
                break;
            };
            let (off, n) = (start.get(), i + 1);
            let end = off.saturating_add(len.get()).saturating_sub(1);
            let same = vec![("if-match".to_string(), version.clone())];
            let get = src.get_object(now(), &o.key, Some((off, Some(end))), same);
            let (gst, _, data) = send(http, get).await?;
            if gst == 404 {
                return Ok(Err(Copied::Gone));
            }
            if gst == 412 {
                return Ok(Err(Copied::Changed));
            }
            anyhow::ensure!(
                gst == 206 || gst == 200,
                "{}: range GET answered {gst}",
                o.key
            );
            anyhow::ensure!(
                data.len() as u64 == end - off + 1,
                "{}: a short range",
                o.key
            );
            sent.push(Piece::of(&data));
            let (ust, uh, ubody) =
                send(http, dst.upload_part(now(), &o.key, &upload_id, n, data)).await?;
            anyhow::ensure!(
                ust == 200,
                "{}: UploadPart answered {ust}: {}",
                o.key,
                snippet(&ubody)
            );
            parts.push((
                n,
                header(&uh, "etag")
                    .unwrap_or("")
                    .trim_matches('"')
                    .to_string(),
            ));
        }
        Ok(Ok(parts))
    }
    .await;
    let abort = |why: &str| {
        let why = why.to_string();
        let req = dst.abort_multipart(now(), &o.key, &upload_id);
        async move {
            if let Err(e) = send(http, req).await {
                say!("  {}: aborting the upload after {why}: {e}", o.key);
            }
        }
    };
    match parts {
        Ok(Ok(parts)) => {
            let complete = dst.complete_multipart(now(), &o.key, &upload_id, &parts, cond);
            let (st, _, body) = send(http, complete).await?;
            if st == 412 {
                abort("a newer write on the destination").await;
                return Ok(Copied::Conflict);
            }
            anyhow::ensure!(
                st == 200,
                "{}: CompleteMultipartUpload answered {st}: {}",
                o.key,
                snippet(&body)
            );
            let back = read_back(http, dst, &o.key, &sent).await?;
            copy_ended(back, writers, dst, &o.key, ByteSize::new(o.size))
        }
        Ok(Err(changed)) => {
            abort("a change on the source").await;
            Ok(changed)
        }
        Err(e) => {
            abort("an error").await;
            Err(e)
        }
    }
}

/// One merge of both listings (key order on both sides). Before the switch (`sweep` none) the
/// destination follows the source per [`move_step`]. After it, `sweep` = the freeze on the
/// source's clock, per [`sweep_step`]: writes the source committed after the freeze are carried
/// over and its deletes since the final pass are made here, each only over the mover's copy (its
/// mark); a client's write on the destination always stays. Every copy carries `mark`.
async fn copy_pass(
    http: &reqwest::Client,
    src: &S3Client,
    dst: &S3Client,
    since: Option<i64>,
    sweep: Option<i64>,
    mark: &(String, String),
    op: Option<&Operation>,
) -> anyhow::Result<PassStats> {
    use futures::StreamExt;
    let mut a = Lister::new(http, src);
    let mut b = Lister::new(http, dst);
    let mut stats = PassStats::default();
    let mut batch: Vec<(MoveStep, Listed, Vec<(String, String)>)> = Vec::new();
    loop {
        a.ensure().await?;
        b.ensure().await?;
        let order = match (a.buf.front(), b.buf.front()) {
            (None, None) => None,
            (Some(_), None) => Some(std::cmp::Ordering::Less),
            (None, Some(_)) => Some(std::cmp::Ordering::Greater),
            (Some(x), Some(y)) => Some(x.key.cmp(&y.key)),
        };
        if let Some(order) = order {
            let (s, d) = match order {
                std::cmp::Ordering::Less => (a.buf.pop_front(), None),
                std::cmp::Ordering::Greater => (None, b.buf.pop_front()),
                std::cmp::Ordering::Equal => (a.buf.pop_front(), b.buf.pop_front()),
            };
            let step = match sweep {
                None => move_step(s.as_ref(), d.as_ref(), since).map(|st| (st, vec![])),
                Some(frozen) => sweep_step(s.as_ref(), d.as_ref(), frozen),
            };
            if let Some((st, cond)) = step {
                let o = match (s, d) {
                    (Some(o), _) | (None, Some(o)) => o,
                    (None, None) => continue,
                };
                batch.push((st, o, cond));
            }
        }
        if batch.len() >= 64 || (order.is_none() && !batch.is_empty()) {
            // a run that stalled past its lease writes no further batch on the destination: the
            // run that took over would find its objects deleted and overwritten (REVIEW28 C1-1);
            // and a run that was told to stop writes none either: one pass over a bucket of a
            // terabyte takes hours, and the Stop must be seen at the next batch, not at the end
            // of the pass (X-DELTA-STRUCT-KIT-1). The failure arm that cleans up after a stop
            // does not come through here: it deletes to its end ([`delete_all`])
            operation::checkpoint(op)?;
            let work = std::mem::take(&mut batch);
            let results = futures::stream::iter(work)
                .map(|(st, o, cond)| async move {
                    match st {
                        MoveStep::Copy => {
                            copy_object(http, src, dst, &o, cond, mark, MOVE_PART).await
                        }
                        // a late write over the mover's copy only (PutIfMoved): a client's
                        // write or delete on the destination since the switch stays (412)
                        MoveStep::CopyOverMoved => {
                            copy_object(http, src, dst, &o, cond, mark, MOVE_PART).await
                        }
                        // before the switch a plain delete; the sweep's names the mover's copy
                        // (DeleteMoved): a client's write there stays (412)
                        MoveStep::Delete | MoveStep::DeleteMoved => {
                            let path = dst.object_path(&o.key);
                            let now = azinit::util::now();
                            let req = dst.build(now, "DELETE", path, vec![], cond, vec![], "");
                            let (code, _, body) = super::testing::send(http, req).await?;
                            if code == 412 {
                                return Ok(Copied::Conflict);
                            }
                            anyhow::ensure!(
                                code == 204 || code == 200 || code == 404,
                                "{}: DELETE on the destination answered {code}: {}",
                                o.key,
                                snippet(&body)
                            );
                            Ok(Copied::Deleted)
                        }
                    }
                })
                .buffer_unordered(MOVE_PARALLEL)
                .collect::<Vec<_>>()
                .await;
            for r in results {
                match r? {
                    Copied::Deleted => stats.deleted += 1,
                    Copied::Bytes(n) => {
                        stats.copied += 1;
                        stats.bytes += n;
                    }
                    Copied::Changed => stats.skipped += 1,
                    Copied::Gone => stats.gone += 1,
                    Copied::Conflict => stats.conflicts += 1,
                }
            }
        }
        if order.is_none() {
            return Ok(stats);
        }
    }
}

/// The operator credentials of a move on one block (`ctl:move`: a moved-away copy takes deletes
/// from operators only, RS3D17).
fn move_client(
    ctl: &Ctl,
    master: &azlin_proto::master::MasterKey,
    block: &Signed<Block>,
    bucket: &str,
) -> S3Client {
    let creds = ctl.issue_creds(
        master,
        block.id as u32,
        bucket,
        "d_move",
        azlin_proto::creds::Perms::Rw,
        Some("ctl:move".into()),
    );
    S3Client::new(&block.endpoint, bucket, &creds)
}

/// Waits until the destination takes the incoming bucket (its nodes polled the knob, RC4).
async fn wait_incoming(http: &reqwest::Client, dst: &S3Client, secs: u64) -> anyhow::Result<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    loop {
        // a Stop ends the wait at the next try; the move's failure arm cleans up as for any error
        crate::ctx::checkpoint()?;
        let req = dst.list_v2(azinit::util::now(), "", None, 1, None, None);
        let st = super::testing::send(http, req)
            .await
            .map(|r| r.0)
            .unwrap_or(0);
        if st == 200 {
            return Ok(());
        }
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "the destination does not take the bucket yet (answered {st}): are its nodes on a release with RC4?"
        );
        crate::ctx::sleep(std::time::Duration::from_secs(2)).await;
    }
}

/// The bucket row at a move's switch: its block, nothing else. The move's write freeze is its own
/// knob ([`azlin_proto::control::bucket_freeze_key`]), never the row's read-only state, so the
/// row keeps whatever it says at that moment: an operator's own freeze, a recovery lockdown and
/// its delete pause, an unpaid drive's reason, a ban, a lock (OD21).
pub fn switch_row(x: &mut azlin_proto::control::Bucket, block_id: i64) {
    x.block_id = block_id;
}

/// How long a move waits for every node of both blocks to speak
/// [`azlin_proto::raft::MOVE_PROTOCOL`] before it gives up, nothing changed.
const MOVE_PROTOCOL_WAIT_SECS: u64 = 30 * 60;
/// A heartbeat older than this says nothing about its node's protocol
/// ([`azlin_proto::cadence::HEARTBEAT_FRESH`]); nor does one stamped further ahead (a clock
/// ahead: it would count as fresh long after its node went quiet).
const HEARTBEAT_FRESH_SECS: u64 = azlin_proto::cadence::HEARTBEAT_FRESH.get();
/// The sweep's tries after a switch, this far apart; one not done after them stays pending.
const SWEEP_TRIES: u32 = 10;
const SWEEP_RETRY_SECS: u64 = 30;

/// Whether every node of `members` speaks what a move needs ([`azlin_proto::raft::MOVE_PROTOCOL`]:
/// DeleteMoved and PutIfMoved), by META27's [`azlin_proto::raft::protocol_gate`] over what their
/// heartbeats said (`said`: node -> its protocol, when it said it): a node behind, one whose
/// heartbeat names none or is older than [`HEARTBEAT_FRESH_SECS`], and one without a heartbeat
/// count as the base protocol and hold the move. Why not, naming the nodes, otherwise.
pub fn blocks_speak(
    members: &[i64],
    said: &std::collections::BTreeMap<i64, (Option<u32>, i64)>,
    now: i64,
) -> Result<(), String> {
    let members = members.iter().map(|m| u64::try_from(*m).unwrap_or(0));
    azlin_proto::raft::protocol_gate(azlin_proto::raft::MOVE_PROTOCOL, members, |id| {
        let id = i64::try_from(id).ok()?;
        said.get(&id)
            .filter(|(_, at)| now.abs_diff(*at) <= HEARTBEAT_FRESH_SECS)
            .and_then(|(p, _)| *p)
    })
}

/// The servers of a cluster map's metadata group: its voters (`meta_voters`, every server when it
/// names none, as the nodes form the group) and every server it lists but a removed one: each applies the group's entries, and each takes a request for any bucket of
/// the cluster, so each must read a move's entries and honour its freeze's knob.
pub fn map_group(map: &azlin_proto::placement::map::ClusterMap) -> Vec<i64> {
    let mut out: Vec<i64> = map.meta_voters.iter().map(|v| i64::from(*v)).collect();
    out.extend(map.members().map(|s| i64::from(s.id)));
    out.sort_unstable();
    out.dedup();
    out
}

/// The nodes a move waits for: every node of the metadata groups its entries go through - the
/// group ([`map_group`]) of each published cluster map that lists a node of either block - and
/// the blocks' own nodes (a block no map lists yet).
pub fn move_members(
    maps: &[azlin_proto::placement::map::ClusterMap],
    block_nodes: &[i64],
) -> Vec<i64> {
    let mut out: Vec<i64> = block_nodes.to_vec();
    for m in maps {
        if map_lists(m, block_nodes) {
            out.extend(map_group(m));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Whether the cluster map `m` lists one of `nodes` (node ids) among its servers.
fn map_lists(m: &azlin_proto::placement::map::ClusterMap, nodes: &[i64]) -> bool {
    m.servers.iter().any(|s| nodes.contains(&i64::from(s.id)))
}

/// The cluster whose published map lists a node of both blocks (`a` and `b`: their nodes' ids):
/// one metadata group serves both. Every server of a map fronts S3 for every bucket of the cluster
/// (REVIEW27 R03), so a bucket "moved" from one of its blocks to the other is copied onto itself,
/// and the cleanup of its "old" copy deletes the only one (REVIEW28 C1-N1, X-AR1-5).
pub fn shared_cluster<'a>(
    maps: &'a [azlin_proto::placement::map::ClusterMap],
    a: &[i64],
    b: &[i64],
) -> Option<&'a str> {
    maps.iter()
        .find(|m| map_lists(m, a) && map_lists(m, b))
        .map(|m| m.cluster.as_str())
}

/// Refuses a move of a bucket between blocks one published cluster map serves, and `--finish` of
/// such a move: the published maps are read now, and a map that cannot be read is a refusal, not
/// "no map" (nothing is moved or deleted on a guess).
///
/// The answer names each of the two blocks that no published map lists. That is no sign of two
/// clusters: the map may have been deleted. The run asks the servers in any case ([`two_places`]), before it
/// copies or deletes anything, and the lines say that only their answer counts here.
async fn refuse_one_group(
    ctl: &Ctl,
    a: &Signed<Block>,
    b: &Signed<Block>,
) -> anyhow::Result<Vec<String>> {
    let maps = published_maps(ctl).await.map_err(|why| {
        out::err(
            out::REFUSED,
            format!(
                "{why}: whether blocks {} and {} are served by one cluster is not known, and nothing is moved or deleted on a guess",
                a.name, b.name
            ),
        )
    })?;
    let na = ctl.all_nodes(Some(a.id)).await?;
    let nb = ctl.all_nodes(Some(b.id)).await?;
    // which map serves a cluster is read off its servers
    for (block, nodes) in [(a, &na), (b, &nb)] {
        if nodes.is_empty() {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "the control database names no server of block {}, so whether blocks {} and {} are served by one cluster is not known, and nothing is moved or deleted on a guess",
                    block.name, a.name, b.name
                ),
            ));
        }
    }
    let [na, nb] = [na, nb].map(|nodes| nodes.iter().map(|n| n.id).collect::<Vec<i64>>());
    match shared_cluster(&maps, &na, &nb) {
        Some(cluster) => Err(out::err(
            out::REFUSED,
            format!(
                "blocks {} and {} are both listed by cluster {cluster}'s published map: one metadata group serves both, so the \"destination\" of a copy between them is the source itself, and deleting the \"old\" copy would delete the only one. A bucket of one cluster is not moved between its blocks (refused, not rebuilt)",
                a.name, b.name
            ),
        )),
        None => Ok([(a, &na), (b, &nb)]
            .into_iter()
            .filter(|(_, nodes)| !maps.iter().any(|m| map_lists(m, nodes)))
            .map(|(block, _)| {
                format!(
                    "no published map lists the servers of block {}: whether it is a cluster of its own is asked of the servers, and without their answer nothing is copied or deleted",
                    block.name
                )
            })
            .collect()),
    }
}

/// Refuses a move of a bucket that has long-lived access keys: they are sealed to the source
/// block's box key, so after the switch no node of the destination opens them (their holders are
/// cut off, and have no refresh to learn the new endpoint), and `block rekey` of the destination,
/// hence `node replace` of any of its nodes, fails for good until they are revoked (REVIEW28
/// C1-4). The keys are revoked first and made again on the destination (refused, not re-sealed).
async fn refuse_sealed_keys(ctl: &Ctl, bucket: &str, src: &Signed<Block>) -> anyhow::Result<()> {
    let rows = ctl
        .rows(
            "select id from access_keys where bucket = ? and revoked_at is null order by id",
            args![bucket],
        )
        .await?;
    let ids: Vec<&str> = rows
        .iter()
        .filter_map(|r| r.get("id").map(String::as_str))
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    Err(out::err(
        out::REFUSED,
        format!(
            "{bucket} has {} long-lived access key(s) ({}), sealed to {}'s box key: after the switch no node of the destination opens them and `block rekey` of the destination fails for good until they are revoked. Revoke them first (`azctl key revoke <id>`), move, and make new keys afterwards (refused, not re-sealed)",
            ids.len(),
            ids.join(", "),
            src.name
        ),
    ))
}

/// The least a moved bucket's old copy is kept after the switch.
const OLD_COPY_MIN: Days = Days::new(7);

/// How long the old copy of a moved bucket is kept: 7 days, and as long as the bucket keeps its
/// versions when that is longer (`retention`): the move carries each key's current version only,
/// so the versions a restore needs (REVIEW28 C1-16) are on the old copy alone until they age out.
#[must_use]
pub fn old_copy_kept(retention: Days) -> Secs {
    Secs::hours(24).saturating_mul(u64::from(old_copy_days(retention).get()))
}

/// [`old_copy_kept`] in days, for the words that say it.
#[must_use]
pub fn old_copy_days(retention: Days) -> Days {
    Days::new(retention.get().max(OLD_COPY_MIN.get()))
}

/// The old copy of the move that switched at `moved_at` may be deleted: its time is over, or the
/// operator said `--yes` knowing what it holds.
fn ensure_old_copy_may_go(
    row: &Bucket,
    moved: UnixSecs<OperatorClock>,
    yes: bool,
) -> anyhow::Result<()> {
    let kept = old_copy_kept(row.retention_days);
    // a switch stamped in the future (another operator's computer ahead) is no age at all: the
    // copy is not old enough, never "just now" and never "long ago"
    let age = UnixSecs::<OperatorClock>::new(azinit::util::now()).since(moved);
    anyhow::ensure!(
        age.is_some_and(|a| a >= kept) || yes,
        "the old copy is kept for {} days after the switch - 7, or the bucket's {} days of version history when that is longer: the versions a restore needs are on the old copy alone (moved {} ago); --yes deletes it now, and that history with it",
        old_copy_days(row.retention_days).get(),
        row.retention_days.get(),
        age.map_or_else(
            || "an unknown time".to_string(),
            |a| azinit::util::human_secs(a.to_i64())
        )
    );
    Ok(())
}

/// What an old copy's deletion rests on, read in the proof before each step: the row names a
/// block other than the one the copy is on, the move's knob is still the text this run read, and the
/// move's freeze knob is gone: while it stands the move's sweep is pending, and the sweep READS the
/// old copy - an old copy purged under a pending sweep reads as empty, and the sweep deletes the
/// live destination's objects of the mover (X-DELTA-NODE2-5).
fn old_copy_checks(bucket: &str, old_block_id: i64, knob: &str, raw: &str) -> Vec<(Check, String)> {
    vec![
        (
            Check::Absent(
                "select 1 from buckets where name = ? and block_id = ?".into(),
                args![bucket, old_block_id],
            ),
            "the bucket's row names the old block: its copy there is the live one".to_string(),
        ),
        (
            Check::Exists(
                "select 1 from node_config where key = ? and value = ?".into(),
                args![knob, raw],
            ),
            "the move's knob is not the one this run read".to_string(),
        ),
        (
            Check::Absent(
                "select 1 from node_config where key = ?".into(),
                args![azlin_proto::control::bucket_freeze_key(bucket)],
            ),
            "the move's freeze knob is still there: its sweep is pending, and the sweep reads the old copy"
                .to_string(),
        ),
    ]
}

/// Every cluster's newest published map that verifies (the move's metadata groups).
///
/// A map that this computer has seen and that is gone, or older now, is an error: somebody deleted
/// it or put an older one back, and the servers it named would look like servers of no cluster.
async fn published_maps(ctl: &Ctl) -> Result<Vec<azlin_proto::placement::map::ClusterMap>, String> {
    let sql = "select distinct cluster from cluster_maps";
    let rows = ctl
        .client
        .query(sql, vec![])
        .await
        .map_err(|e| format!("the cluster maps: {e}"))?;
    let seen = ctl
        .seen
        .read(super::seen::Seen::maps)
        .map_err(|e| format!("{e:#}"))?;
    let mut clusters: std::collections::BTreeSet<String> = seen.keys().cloned().collect();
    clusters.extend(rows.iter().map(|r| r.str("cluster")));
    let mut maps = Vec::new();
    for cluster in clusters {
        let there = super::map::published(ctl, &ctl.env, &cluster)
            .await
            .map_err(|e| format!("cluster {cluster}'s map: {e:#}"))?
            .map(|(_, m)| m);
        let lost = seen
            .get(&cluster)
            .filter(|newest| there.as_ref().is_none_or(|m| m.epoch < **newest));
        if let Some(newest) = lost {
            let has = there.map_or("no map of it".to_string(), |m| {
                format!("only its epoch {}", m.epoch)
            });
            return Err(format!(
                "this computer has seen epoch {newest} of cluster {cluster}'s map, and the control database has {has}: rows were deleted, or an older map was put back. `azctl map apply` publishes the lost epochs again, on the computer that published them"
            ));
        }
        maps.extend(there);
    }
    Ok(maps)
}

/// The buckets whose move's sweep is pending ([`sweep_pending`]), from the freeze knobs
/// (`bucket`, value) and the bucket rows (`name`, block): what `bucket list` names for AzCtl's
/// Finish move button and the watcher pages as `move-sweep-pending`.
pub fn pending_sweeps(knobs: &[(String, String)], rows: &[(String, i64)]) -> Vec<String> {
    let mut out: Vec<String> = knobs
        .iter()
        .filter(|(bucket, value)| {
            let freeze = azlin_proto::control::parse_bucket_freeze(value);
            rows.iter()
                .find(|(name, _)| name == bucket)
                .is_some_and(|(_, block)| sweep_pending(freeze, *block).is_some())
        })
        .map(|(bucket, _)| bucket.clone())
        .collect();
    out.sort();
    out
}

/// [`pending_sweeps`] of the control database now.
pub async fn sweeps_pending(ctl: &Ctl) -> anyhow::Result<Vec<String>> {
    // the watcher's own query: one copy (TESTREVIEW27 watcher_rows_tests.rs:272)
    let rows = ctl
        .client
        .query(azlin_proto::watcher::MOVES_SQL, vec![])
        .await?;
    let (knobs, blocks): (Vec<(String, String)>, Vec<(String, i64)>) = rows
        .iter()
        .map(|r| {
            let bucket = r.str("bucket");
            (
                (bucket.clone(), r.str("value")),
                (bucket, r.i64("block_id")),
            )
        })
        .unzip();
    Ok(pending_sweeps(&knobs, &blocks))
}

/// [`blocks_speak`] for the nodes a move of `blocks` waits for now ([`move_members`]), from the
/// control database.
async fn move_protocol_ready(ctl: &Ctl, blocks: &[i64]) -> Result<(), String> {
    let mut block_nodes = Vec::new();
    for b in blocks {
        let nodes = ctl.nodes(Some(*b)).await.map_err(|e| format!("{e:#}"))?;
        block_nodes.extend(nodes.iter().map(|n| n.id));
    }
    let maps = published_maps(ctl).await?;
    let members = move_members(&maps, &block_nodes);
    // `*` and the database's clock: a heartbeat is fresh by that clock alone (ARCH27 K8 PATTERN
    // `C/ctl/fleet.rs:2563`), its `received_at` where the node writes one
    let sql = format!(
        "select *, {} as db_now from node_status",
        azlin_proto::control::DB_NOW_SQL
    );
    let rows = ctl
        .client
        .query(&sql, vec![])
        .await
        .map_err(|e| format!("the nodes' heartbeats: {e}"))?;
    let db_now = rows
        .iter()
        .find_map(|r| r.opt_i64("db_now"))
        .unwrap_or_else(azinit::util::now);
    let said = rows
        .iter()
        .map(|r| {
            let p = r
                .opt_i64("raft_protocol")
                .and_then(|p| u32::try_from(p).ok());
            let at = r
                .opt_i64("received_at")
                .or_else(|| r.opt_i64("reported_at"))
                .unwrap_or(0);
            (r.i64("node_id"), (p, at))
        })
        .collect();
    blocks_speak(&members, &said, db_now)
}

/// Waits until every node of `blocks` speaks what a move needs ([`move_protocol_ready`]),
/// saying why every half minute, at most [`MOVE_PROTOCOL_WAIT_SECS`].
async fn wait_move_protocol(ctl: &Ctl, blocks: &[i64], names: &str) -> anyhow::Result<()> {
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_secs(MOVE_PROTOCOL_WAIT_SECS);
    loop {
        // up to 30 minutes with the lease held: a Stop ends the wait at the next round
        // (X-DELTA-STRUCT-KIT-5), before anything of the move is changed
        crate::ctx::checkpoint()?;
        let why = match move_protocol_ready(ctl, blocks).await {
            Ok(()) => return Ok(()),
            Err(why) => why,
        };
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "the nodes of {names} do not all run a release that reads a move's DeleteMoved and PutIfMoved yet ({why}); upgrade them all and move again"
        );
        say!("  waiting for every node of {names} to read a move's entries (Raft protocol {}): {why}", azlin_proto::raft::MOVE_PROTOCOL);
        // a Stop ends the 30 seconds at once; the checkpoint at the top of the round says so
        crate::ctx::sleep(std::time::Duration::from_secs(30)).await;
    }
}

/// The source block and the freeze time of a switched move whose sweep is not done, from its
/// freeze knob (`freeze`, [`azlin_proto::control::parse_bucket_freeze`]) and the block the
/// bucket's row names now: a knob naming another block is such a move (OD21). A knob naming the
/// row's own block is a move in its freeze, not switched.
pub fn sweep_pending(freeze: Option<(i64, i64)>, row_block: i64) -> Option<(i64, i64)> {
    freeze.filter(|(src, _)| *src != row_block)
}

/// The sweep after a move's switch, tried until it is done ([`SWEEP_TRIES`], [`SWEEP_RETRY_SECS`]
/// apart), each try only once every node of both blocks reads its entries. Done, the move's
/// freeze knob goes; not done, it stays: the sweep is pending, never dropped, and the next
/// `bucket move` of the bucket (its `--finish` too) runs it again. Why it is not done, otherwise.
///
/// It runs under the move's lease `op` (X-DELTA-OPS-CMD-1): its copy pass asks the lease before
/// each batch of deletes on the destination, as the passes before the switch do, so a sweep that
/// outlives a `--finish` (which purges the old copy the sweep reads) stops at its next batch
/// instead of reading the emptied old copy and deleting the live destination's objects; a try
/// that finds the lease lost ends the sweep at once, pending. The freeze knob goes only while it
/// is still the value this sweep read (a newer move of the bucket has written its own).
///
/// A Stop is seen at each try's start and at each batch of the pass ([`operation::checkpoint`]),
/// and the wait between two tries ends with it (X-DELTA-STRUCT-KIT-1): the sweep stays pending and
/// the error is the checkpoint's own, [`crate::ctx::Cancelled`], not a reason in words. A lost
/// lease ends the sweep at once too, as the [`Lost`] it is.
///
/// # Errors
/// Why the sweep is not done: the last try's reason in words ([`SWEEP_TRIES`] spent), a lost lease
/// ([`Lost`]), or the stop ([`crate::ctx::was_cancelled`]).
#[allow(clippy::too_many_arguments)]
async fn sweep_until_done(
    ctl: &Ctl,
    http: &reqwest::Client,
    sc: &S3Client,
    dc: &S3Client,
    freeze_at: i64,
    mark: &(String, String),
    blocks: [i64; 2],
    freeze_knob: &str,
    op: &Operation,
) -> anyhow::Result<PassStats> {
    let mut why = String::new();
    for attempt in 1..=SWEEP_TRIES {
        if attempt > 1 {
            say!(
                "  sweep pending (try {} of {SWEEP_TRIES}): {why}",
                attempt - 1
            );
            // a Stop ends the wait at once; the checkpoint below is what says so
            crate::ctx::sleep(std::time::Duration::from_secs(SWEEP_RETRY_SECS)).await;
        }
        // a lease that is not this run's any more ends the sweep: whoever holds it now owns the
        // move, and a try of this run would only fail at its first batch; so does a Stop
        op.checkpoint()?;
        if let Err(e) = move_protocol_ready(ctl, &blocks).await {
            why = e;
            continue;
        }
        match copy_pass(
            http,
            sc,
            dc,
            None,
            Some(earlier_by_skew(freeze_at)),
            mark,
            Some(op),
        )
        .await
        {
            Ok(p) => {
                // a knob that stays is a sweep that is not done: the old copy must not go
                // (X-DELTA-NODE2-5)
                end_sweep(ctl, freeze_knob, blocks[0], freeze_at).await?;
                return Ok(p);
            }
            // a Stop, or a lease another run took meanwhile, ends the sweep now: the next try
            // would find the same and a retry in 30 s would only wait for it
            Err(e)
                if crate::ctx::was_cancelled(&e)
                    || e.downcast_ref::<operation::Lost>().is_some() =>
            {
                return Err(e)
            }
            Err(e) => why = format!("{e:#}"),
        }
    }
    Err(anyhow::anyhow!(why))
}

/// The sweep is done: its freeze knob goes - only while the knob is still the value this sweep read
/// (`source`, `freeze_at`), by compare-and-delete. A newer move of the bucket has written its own
/// value under the same key, and that one stays (X-DELTA-OPS-CMD-1: the sweep deleted the knob by
/// its key).
///
/// # Errors
/// The delete failed, or the knob this sweep read is still there after it: the sweep is NOT done. A
/// knob that stays is what says a sweep is pending, and the old copy is what that sweep reads: the
/// failure used to be said and swallowed ("nothing worse"), the caller went on, and `bucket move
/// --finish` purged the old copy under a pending sweep, which the next `bucket sweep` then read as
/// empty and deleted the live destination's mover copies by (X-DELTA-NODE2-5).
async fn end_sweep(
    ctl: &Ctl,
    freeze_knob: &str,
    source: i64,
    freeze_at: i64,
) -> anyhow::Result<()> {
    let end = "delete from node_config where key = ? and value = ?";
    let mine = azlin_proto::control::bucket_freeze_value(source, freeze_at);
    ctl.client
        .execute(end, args![freeze_knob, mine.clone()])
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "the sweep is done but its freeze knob {freeze_knob} could not be deleted ({e}): the sweep stays pending and the old copy stays"
            )
        })?;
    let left = ctl
        .rows(
            "select value from node_config where key = ?",
            args![freeze_knob],
        )
        .await?;
    anyhow::ensure!(
        left.first()
            .and_then(|r| r.get("value"))
            .is_none_or(|v| *v != mine),
        "the sweep is done but its freeze knob {freeze_knob} is still there after its delete: the sweep stays pending and the old copy stays"
    );
    Ok(())
}

/// Runs the sweep of a switched move of `bucket` that is not done ([`sweep_pending`]), under the
/// lease `op` of the run that calls it: `false` when there is none, `true` once it is done; an
/// error while it stays pending.
///
/// `bucket sweep <bucket>` runs it under the lease its row names, `bucket-move:<bucket>`, which its
/// admission took before the arm ran - the lease a move and its `--finish` hold. The arm took none
/// once, so a sweep that was paging the old copy while a second operator's `--finish` purged it
/// read the emptied old copy and deleted the live destination's objects (X-DELTA-OPS-CMD-1). A
/// second run is refused while the lease is held, with who holds it and until when.
pub async fn run_pending_sweep(ctl: &Ctl, bucket: &str, op: &Operation) -> anyhow::Result<bool> {
    let freeze_knob = azlin_proto::control::bucket_freeze_key(bucket);
    let freeze = ctl
        .rows(
            "select value from node_config where key = ?",
            args![freeze_knob.clone()],
        )
        .await?
        .first()
        .and_then(|r| r.get("value"))
        .and_then(|v| azlin_proto::control::parse_bucket_freeze(v));
    let row = ctl
        .buckets(None)
        .await?
        .into_iter()
        .find(|x| x.name == bucket)
        .ok_or_else(|| anyhow::anyhow!("no bucket {bucket}"))?;
    let Some((old_id, freeze_at)) = sweep_pending(freeze, row.block_id) else {
        return Ok(false);
    };
    let blocks = ctl.blocks().await?;
    let find = |id: i64| {
        blocks
            .iter()
            .find(|x| x.id == id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("block {id} of {bucket}'s move"))
    };
    let (old, new) = (find(old_id)?, find(row.block_id)?);
    say!(
        "the sweep of {bucket}'s move from {} to {} is pending: running it",
        old.name,
        new.name
    );
    let master = ctl.token_master()?;
    let http = super::testing::http_client();
    let sc = move_client(ctl, &master, &old, bucket);
    let dc = move_client(ctl, &master, &new, bucket);
    let mark = moved_mark(&azlin_proto::control::bucket_move_value(
        old.id, freeze_at, new.id,
    ));
    let blocks = [old.id, new.id];
    match sweep_until_done(
        ctl,
        &http,
        &sc,
        &dc,
        freeze_at,
        &mark,
        blocks,
        &freeze_knob,
        op,
    )
    .await
    {
        Ok(p) => {
            say!(
                "the sweep of {bucket}'s move is done: {} late write(s) carried over, {} delete(s) made on {}",
                p.copied,
                p.deleted,
                new.name
            );
            let detail = format!("{bucket}: {} -> {}, the pending sweep", old.name, new.name);
            if let Some(w) = ctl.log_done("ctl", "bucket-move-sweep", Some(&detail)).await {
                say!("  {w}");
            }
            Ok(true)
        }
        // the stop stays the stop (a typed error the caller and the window know), with what it
        // left: the sweep stays pending
        Err(e) if crate::ctx::was_cancelled(&e) => Err(e.context(format!(
            "the sweep of {bucket}'s move from {} to {} stays pending: `azctl bucket sweep {bucket}` runs it again",
            old.name, new.name
        ))),
        Err(why) => anyhow::bail!(
            "the sweep of {bucket}'s move from {} to {} is still pending ({why:#}): the old copy stays until it is done; run `azctl bucket move {bucket} --to {}` again",
            old.name,
            new.name,
            new.name
        ),
    }
}

/// `bucket move <bucket> --to b3` (§7.10, §7.14, RC4). The source stays authoritative while copy
/// passes fill the destination (its nodes take the incoming bucket from the signed knob
/// `bucket_move:<b>` = `<src>:<time>:<dst>`); then a short write freeze on the source (its own
/// signed knob `bucket_move_freeze:<b>` for [`freeze_secs`]: writes wait, the owner still deletes,
/// the row's read-only state is untouched), the final pass, the switch (`block_id` alone:
/// [`switch_row`]), and a sweep for
/// writes and deletes the source took late (only over the mover's copy, which every copy's mark
/// names, never over a client's write: [`sweep_step`]). Clients learn the new endpoint at their
/// next refresh; the old block serves reads for 7 days and answers writes with
/// `PermanentRedirect`; `--finish` deletes the old copy. A failure before the switch ends the
/// freeze and deletes the partial copy.
///
/// Nothing is copied before the servers of both blocks have shown that they are two places
/// ([`two_places`]), and nothing is switched before every copied object was read back from the
/// destination and compared with what was sent ([`copy_object`]). `--finish` asks the servers again.
///
/// One run per bucket at a time (ARCH27 K2-8): the run holds the lease `bucket-move:<bucket>`
/// from its first read to its end, and the switch is written only while it does. A second run is
/// refused, so it can neither copy over the destination after the first switched nor delete a
/// copy that is live.
pub async fn bucket_move(
    ctl: &Ctl,
    bucket: &str,
    to: &str,
    finish: bool,
    yes: bool,
) -> anyhow::Result<()> {
    command_spec::within(ctl, "bucket move", bucket, false, |admitted| async move {
        bucket_move_held(ctl, bucket, to, finish, yes, admitted.held()?)
            .await
            .map(|_| ())
    })
    .await
}

/// [`bucket_move`] (without `--finish`), answering with the action document (REVIEW28 WO-6): the
/// result is the bucket, the blocks and what the passes carried. The command line's run calls
/// [`bucket_move_action_held`] under its admission's lease; the tests drive this standalone form.
#[cfg(test)]
pub async fn bucket_move_action(
    ctl: &Ctl,
    bucket: &str,
    to: &str,
    yes: bool,
) -> anyhow::Result<Action> {
    command_spec::within(ctl, "bucket move", bucket, false, |admitted| async move {
        bucket_move_action_held(ctl, bucket, to, yes, admitted.held()?).await
    })
    .await
}

/// [`bucket_move_action`] under the lease of the run that calls it: `bucket move` takes it by its
/// admission, before its arm runs.
pub async fn bucket_move_action_held(
    ctl: &Ctl,
    bucket: &str,
    to: &str,
    yes: bool,
    op: &Operation,
) -> anyhow::Result<Action> {
    let done = bucket_move_held(ctl, bucket, to, false, yes, op).await;
    Ok(move_result(bucket, to, done?))
}

/// The action document of a finished `bucket move`: what the passes carried, or - when the run
/// only ran the pending sweep of an earlier move - that.
fn move_result(bucket: &str, to: &str, done: MoveDone) -> Action {
    let (summary, words, result) = match done {
        MoveDone::Moved {
            from,
            to,
            objects,
            bytes,
            deleted,
        } => (
            format!("Moved bucket {bucket} from block {from} to block {to}"),
            format!("bucket {bucket}: its objects were copied from block {from} to block {to} and the bucket switched to it"),
            json!({ "bucket": bucket, "from": from, "to": to, "objects": objects, "bytes": bytes, "deleted": deleted }),
        ),
        // the pending sweep of an earlier move ran and the bucket is where it was asked to be
        _ => (
            format!("Finished the sweep of bucket {bucket}'s earlier move"),
            format!("bucket {bucket}: the late writes of its earlier move were carried over"),
            json!({ "bucket": bucket, "from": Value::Null, "to": to, "objects": 0, "bytes": 0, "deleted": 0 }),
        ),
    };
    let mut a = Action::destructive(
        "bucket move",
        false,
        summary,
        Targets::one(Target::own(TargetKind::Bucket, words)),
    );
    a.finish(result);
    a
}

/// The plan of `bucket move <bucket> --to <to>` (or of its `--finish`): reads only, no lease, and
/// every refusal the run would raise before it asks or changes anything is the plan's
/// `details.refuses` and a warning, found by the same functions the run asks
/// ([`refusal_of_move`], [`finish_state`]).
pub async fn bucket_move_plan(
    ctl: &Ctl,
    bucket: &str,
    to: &str,
    finish: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    let b = ctl
        .buckets(None)
        .await?
        .into_iter()
        .find(|x| x.name == bucket)
        .ok_or_else(|| anyhow::anyhow!("no bucket {bucket}"))?;
    let blocks = ctl.blocks().await?;
    let src = blocks
        .iter()
        .find(|x| x.id == b.block_id)
        .ok_or_else(|| anyhow::anyhow!("source block"))?
        .clone();
    let days = old_copy_days(b.retention_days);
    let mut a;
    let mut refuses: Vec<String> = Vec::new();
    let mut open: Vec<String> = Vec::new();
    if finish {
        a = match finish_state(ctl, bucket, yes).await {
            Ok(st) => {
                open = st.open;
                finish_action(bucket, &st.old.name, true)
            }
            Err(e) => {
                refuses.push(format!("{e:#}"));
                finish_action(bucket, "(unknown)", true)
            }
        };
        a.details =
            json!({ "bucket": bucket, "finish": true, "block": src.name, "refuses": refuses });
    } else {
        let Some(dst) = blocks.iter().find(|x| x.name == to).cloned() else {
            anyhow::bail!("no block {to}");
        };
        let pending = ctl
            .rows(
                "select value from node_config where key = ?",
                args![format!("bucket_move:{bucket}")],
            )
            .await?
            .first()
            .and_then(|r| r.get("value"))
            .and_then(|v| azlin_proto::control::parse_bucket_move(v));
        match refusal_of_move(ctl, bucket, &src, &dst, pending).await {
            Ok(lines) => open = lines,
            Err(e) => refuses.push(format!("{e:#}")),
        }
        a = Action::destructive(
            "bucket move",
            true,
            format!(
                "Move bucket {bucket} from block {} to block {}",
                src.name, dst.name
            ),
            Targets::one(Target::own(
                TargetKind::Bucket,
                format!(
                    "bucket {bucket}: its objects are copied from block {} to block {} and the bucket switches to it; the old copy stays {} days",
                    src.name, dst.name, days.get()
                ),
            )),
        );
        a.steps = move_steps(bucket, &src.name, &dst.name, &ctl.env, days);
        a.details = json!({
            "bucket": bucket,
            "finish": false,
            "from": src.name,
            "to": dst.name,
            "old_copy_days": days.get(),
            "refuses": refuses,
        });
    }
    for r in &refuses {
        a.warnings.push(format!("{r}: the run refuses"));
    }
    a.warnings.extend(open);
    Ok(a)
}

/// The steps of a bucket move, in order (the plan lists them; the run does them).
fn move_steps(bucket: &str, src: &str, dst: &str, env: &str, days: Days) -> Vec<String> {
    vec![
        format!("wait until every node of {src} and {dst} reads a move's entries (Raft protocol {})", azlin_proto::raft::MOVE_PROTOCOL),
        format!("copy the current version of every key of {bucket} to {dst} in passes while {src} takes writes"),
        format!("pause writes for about {} s and copy the last difference", freeze_secs(env)),
        format!("switch the bucket's row and its drive to {dst}; clients follow at their next credential refresh (within 12 h)"),
        format!("sweep the writes {src} took after the pause"),
        format!("the old copy stays {} days on {src} (`azctl bucket move {bucket} --to {dst} --finish`)", days.get()),
    ]
}

/// [`bucket_move`] under its lease.
async fn bucket_move_held(
    ctl: &Ctl,
    bucket: &str,
    to: &str,
    finish: bool,
    yes: bool,
    op: &Operation,
) -> anyhow::Result<MoveDone> {
    let b = ctl
        .buckets(None)
        .await?
        .into_iter()
        .find(|x| x.name == bucket)
        .ok_or_else(|| anyhow::anyhow!("no bucket {bucket}"))?;
    let blocks = ctl.blocks().await?;
    let src = blocks
        .iter()
        .find(|x| x.id == b.block_id)
        .ok_or_else(|| anyhow::anyhow!("source block"))?
        .clone();
    let master = ctl.token_master()?;
    let http = super::testing::http_client();
    let now = azinit::util::now;
    let knob = format!("bucket_move:{bucket}");
    // the knob as the database has it now: the text is what the cleanup compares against
    let pending_text = ctl
        .rows(
            "select value from node_config where key = ?",
            args![knob.clone()],
        )
        .await?
        .first()
        .and_then(|r| r.get("value"))
        .cloned();
    let pending = pending_text
        .as_deref()
        .and_then(azlin_proto::control::parse_bucket_move);
    // a switched move whose sweep is not done runs it first: never dropped, and its old copy
    // (what the sweep reads) is not deleted before (OD21)
    let swept = run_pending_sweep(ctl, bucket, op).await?;
    if swept && !finish && to == src.name {
        return Ok(MoveDone::Swept);
    }
    if finish {
        // the old copy, 7 days after the switch: what it acts on, and every refusal before it
        let st = finish_state(ctl, bucket, yes).await?;
        for line in &st.open {
            say!("  {line}");
        }
        let (old, old_block_id, raw) = (&st.old, st.old.id, st.raw.clone());
        let c = move_client(ctl, &master, old, bucket);
        let live = move_client(ctl, &master, &st.live, bucket);
        let apart = two_places::old_copy(&http, &live, &c).await?;
        // the old copy goes only while the row still names another block than the one it is on
        // and the knob is the one read above; the proof is made again before each batch
        let still_old = || old_copy_checks(bucket, old_block_id, &knob, &raw);
        let proof = op.own(ctl, still_old()).await?;
        let n = delete_all(&http, &c, &apart, now, ctl, &proof, &still_old).await?;
        ctl.client
            .execute(
                "delete from node_config where key = ? and value = ?",
                args![knob.clone(), raw.clone()],
            )
            .await?;
        ctl.log_done(
            "ctl",
            "bucket-move-finish",
            Some(&format!("{bucket}: {n} objects deleted on {}", old.name)),
        )
        .await;
        say!(
            "deleted the old copy of {bucket} on {} ({n} objects)",
            old.name
        );
        return Ok(MoveDone::Finished {
            block: old.name.clone(),
            objects: n,
        });
    }
    let dst = blocks
        .iter()
        .find(|x| x.name == to)
        .ok_or_else(|| anyhow::anyhow!("no block {to}"))?
        .clone();
    for line in refusal_of_move(ctl, bucket, &src, &dst, pending).await? {
        say!("  {line}");
    }
    anyhow::ensure!(confirm(&format!("move {bucket} from {} to {}? Writes pause for about {} s at the switch; clients switch at their next credential refresh (within 12 h). Each key's current version is carried, not its history: restore points before the move stay on {} for {} days, then go with the old copy", src.name, dst.name, freeze_secs(&ctl.env), src.name, old_copy_days(b.retention_days).get()), yes)?, "cancelled");
    let sc = move_client(ctl, &master, &src, bucket);
    let dc = move_client(ctl, &master, &dst, bucket);
    // 0. every node of both blocks reads the entries the switch and the sweep need, and honours
    // the freeze's knob (DeleteMoved, PutIfMoved: protocol 5), before anything changes
    let both = [src.id, dst.id];
    let names = format!("{} and {}", src.name, dst.name);
    wait_move_protocol(ctl, &both, &names).await?;
    // 1. the destination takes the bucket for the mover only (its nodes read the signed knob);
    // every copy carries the move's mark, which tells the sweep the mover's copies (OD21)
    let started = now();
    let started_knob = azlin_proto::control::bucket_move_value(src.id, started, dst.id);
    let mark = moved_mark(&started_knob);
    ctl.node_config_set(&knob, &started_knob).await?;
    // the move's write freeze: its own knob, never the row's read-only state (OD21)
    let freeze_knob = azlin_proto::control::bucket_freeze_key(bucket);
    let mut frozen_value: Option<String> = None;
    // the servers of both blocks said that they are two places; until then nothing is copied, and
    // nothing is deleted when the move fails
    let mut apart: Option<Apart> = None;
    let result: anyhow::Result<(PassStats, i64, i64)> = async {
        wait_incoming(&http, &dc, 120).await?;
        apart = Some(two_places::apart(&http, &dc, &sc).await?);
        // 2. passes while the source takes writes
        let mut total = PassStats::default();
        let mut since: Option<i64> = None;
        for pass in 1..=MOVE_MAX_PASSES {
            op.checkpoint()?;
            let began = server_time(&http, &sc).await;
            let p = copy_pass(&http, &sc, &dc, since, None, &mark, Some(op)).await?;
            say!(
                "  pass {pass}: {} copied ({}), {} deleted, {} changed meanwhile",
                p.copied,
                azinit::util::human_bytes(p.bytes),
                p.deleted,
                p.skipped + p.gone
            );
            total.copied += p.copied;
            total.bytes += p.bytes;
            total.deleted += p.deleted;
            since = Some(earlier_by_skew(began));
            if p.copied + p.deleted + p.skipped + p.gone <= MOVE_SMALL_DELTA {
                break;
            }
        }
        // 3. the freeze: every source node holds writes (503, its own knob), the last pass
        // catches up exactly; the owner still deletes (RODEL25, OD21): a key deleted while this
        // pass copies it is gone, not a change, and one deleted after it is deleted on the
        // destination by the sweep after the switch. The row's read-only state is not touched.
        // The freeze's time is the source's, read before it begins (a late write counts from it).
        // A node replaced by an older release meanwhile holds it (nothing switched yet).
        wait_move_protocol(ctl, &both, &names).await?;
        op.checkpoint()?;
        let freeze_at = server_time(&http, &sc).await;
        let value = azlin_proto::control::bucket_freeze_value(src.id, freeze_at);
        frozen_value = Some(value.clone());
        ctl.node_config_set(&freeze_knob, &value).await?;
        tokio::time::sleep(std::time::Duration::from_secs(freeze_secs(&ctl.env))).await;
        op.checkpoint()?;
        let p = copy_pass(&http, &sc, &dc, since, None, &mark, Some(op)).await?;
        say!(
            "  final pass (writes paused): {} copied, {} deleted, {} deleted on {} meanwhile",
            p.copied,
            p.deleted,
            p.gone,
            src.name
        );
        anyhow::ensure!(
            p.skipped == 0,
            "{} object(s) changed while writes were paused",
            p.skipped
        );
        total.copied += p.copied;
        total.bytes += p.bytes;
        total.deleted += p.deleted;
        Ok((total, freeze_at, now()))
    }
    .await;
    let (mut total, freeze_at, _) = match result {
        Ok(r) => r,
        Err(e) => {
            // nothing switched: the freeze ends and the partial copy goes - but only while this
            // run still owns the move. A run that stalled and lost its lease to another run that
            // switched meanwhile would otherwise delete the live bucket on the destination
            // (REVIEW28 C1-1): the lease row, the bucket's row naming the source and the knob
            // being the value this run wrote are read in one transaction, before each batch.
            let mine = || {
                vec![
                    (
                        Check::Exists(
                            "select 1 from buckets where name = ? and block_id = ?".into(),
                            args![bucket, src.id],
                        ),
                        "the bucket's row no longer names the source block".to_string(),
                    ),
                    (
                        Check::Exists(
                            "select 1 from node_config where key = ? and value = ?".into(),
                            args![knob.clone(), started_knob.clone()],
                        ),
                        "the move's knob is not the value this run wrote".to_string(),
                    ),
                ]
            };
            let left_alone = match op.own(ctl, mine()).await {
                Ok(proof) => {
                    if let Some(value) = &frozen_value {
                        // the pause ends only when it is the one this run wrote
                        if let Err(u) = ctl
                            .client
                            .execute(
                                "delete from node_config where key = ? and value = ?",
                                args![freeze_knob.clone(), value.clone()],
                            )
                            .await
                        {
                            say!("  could not end the write pause of {bucket}: {u:#} (the knob {freeze_knob} stays: delete it from node_config)");
                        }
                    }
                    match &apart {
                        Some(apart) => {
                            match delete_all(&http, &dc, apart, now, ctl, &proof, &mine).await {
                                Ok(n) => {
                                    say!("  deleted the partial copy on {} ({n} objects)", dst.name)
                                }
                                Err(d) => say!("  the partial copy on {} stays: {d:#}", dst.name),
                            }
                        }
                        None => say!(
                            "  nothing was copied to {}, and nothing is deleted there",
                            dst.name
                        ),
                    }
                    if let Err(k) = ctl
                        .client
                        .execute(
                            "delete from node_config where key = ? and value = ?",
                            args![knob.clone(), started_knob.clone()],
                        )
                        .await
                    {
                        say!("  the knob {knob} stays: {k}");
                    }
                    None
                }
                Err(lost) => {
                    say!("  another run owns {bucket}'s move ({lost}): nothing was deleted on {}, the knobs stay", dst.name);
                    Some(lost.to_string())
                }
            };
            let detail = format!(
                "{bucket}: {} -> {}: {e:#}{}",
                src.name,
                dst.name,
                left_alone
                    .as_ref()
                    .map(|why| format!("; the destination was left alone: {why}"))
                    .unwrap_or_default()
            );
            if let Some(w) = ctl
                .log_done("ctl", "bucket-move-failed", Some(&detail))
                .await
            {
                say!("  {w}");
            }
            return Err(e.context(format!(
                "bucket move {bucket}: nothing switched, {} is unchanged{}",
                src.name,
                left_alone
                    .map(|why| format!("; the destination was left alone: {why}"))
                    .unwrap_or_default()
            )));
        }
    };
    // 4. the switch: the row names the destination, its read-only state as it is; the drive follows
    // (AZLINSEC17 F30); the knob's time becomes the switch (the 7 days count from here)
    // the row and the drive in one transaction, only while this run holds the move (K2-8)
    let dst_id = dst.id;
    // the knob's time becomes the switch, in the switch's own transaction: a switch that fails
    // leaves the knob at the move's start, so the 7 days never count from a switch that did not
    // happen (X-AR1-15)
    let switched = now();
    let knob_version = ctl
        .client
        .query(
            "select version from node_config where key = ?",
            args![knob.clone()],
        )
        .await?
        .first()
        .map(|r| r.i64("version"));
    let with = switch_tx(
        op,
        bucket,
        dst_id,
        azlin_proto::rowsig::config_stmt(
            &master,
            &knob,
            &azlin_proto::control::bucket_move_value(src.id, switched, dst.id),
            knob_version.unwrap_or(0),
            switched,
        ),
    );
    match ctl
        .bucket_change_with(bucket, &with, |x, _| switch_row(x, dst_id))
        .await?
    {
        azlin_proto::rowsig::BucketWrite::Written { .. } => {}
        azlin_proto::rowsig::BucketWrite::NoBucket => anyhow::bail!("no bucket {bucket}"),
        azlin_proto::rowsig::BucketWrite::Refused(why) => {
            anyhow::bail!("bucket move {bucket}: not switched: {why}")
        }
    }
    // 5. writes the source committed after the freeze began (they started before it), and its
    // deletes since the final pass: tried until done; not done, it stays pending in the freeze's
    // knob and the next `bucket move` of the bucket runs it (never dropped, OD21)
    tokio::time::sleep(std::time::Duration::from_secs(freeze_secs(&ctl.env))).await;
    let swept = sweep_until_done(
        ctl,
        &http,
        &sc,
        &dc,
        freeze_at,
        &mark,
        both,
        &freeze_knob,
        op,
    )
    .await;
    match &swept {
        Ok(p) => {
            total.copied += p.copied;
            total.bytes += p.bytes;
            total.deleted += p.deleted;
            if p.deleted > 0 {
                say!(
                    "  after the switch: {} delete(s) on {} since the final pass made on {} too",
                    p.deleted,
                    src.name,
                    dst.name
                );
            }
            if p.copied + p.conflicts > 0 {
                say!(
                    "  after the switch: {} late write(s) carried over, {} kept as the newer write on {}",
                    p.copied,
                    p.conflicts,
                    dst.name
                );
            }
        }
        Err(why) => say!("  SWEEP PENDING: {why:#}; the late writes and deletes {} took before the switch are not all on {} yet. `azctl bucket move {bucket} --to {}` runs it again; the old copy stays until it is done", src.name, dst.name, dst.name),
    }
    let detail = format!(
        "{bucket}: {} -> {} ({} objects, {}; {} deleted on the way; {} s since the start){}",
        src.name,
        dst.name,
        total.copied,
        azinit::util::human_bytes(total.bytes),
        total.deleted,
        switched - started,
        if swept.is_err() {
            "; sweep pending"
        } else {
            ""
        }
    );
    if let Some(w) = ctl.log_done("ctl", "bucket-move", Some(&detail)).await {
        say!("  {w}");
    }
    say!("moved {bucket}: {} objects ({}) copied to {}; the old copy stays {} days (`azctl bucket move {bucket} --to {} --finish`)", total.copied, azinit::util::human_bytes(total.bytes), dst.name, old_copy_days(b.retention_days).get(), dst.name);
    if let Err(why) = swept {
        // a Stop that ended the sweep stays the typed stop (the caller and the window know it),
        // with what it left: the bucket switched, the sweep is pending
        if crate::ctx::was_cancelled(&why) {
            return Err(why.context(format!(
                "{bucket} switched to {}, and the stop left its sweep pending: `azctl bucket move {bucket} --to {}` runs it again",
                dst.name, dst.name
            )));
        }
        anyhow::bail!(
            "{bucket} switched to {}, but its sweep is pending ({why:#}): `azctl bucket move {bucket} --to {}` runs it again",
            dst.name,
            dst.name
        );
    }
    Ok(MoveDone::Moved {
        from: src.name.clone(),
        to: dst.name.clone(),
        objects: total.copied,
        bytes: total.bytes,
        deleted: total.deleted,
    })
}

/// Why a move of `bucket` from `src` to `dst` is refused before anything is asked or changed:
/// it is on `dst` already; another move is in the way (one knob per bucket: a move in progress
/// may be resumed, a finished one's old copy must be finished first, unless the bucket moves back
/// onto it - the copy passes bring it up to date); the two blocks are one cluster's; keys are
/// sealed to the source block's key (REVIEW28 C1-N1, X-AR1-5, C1-4). The run and the plan
/// ([`bucket_move_plan`]) ask this one function, in this order. The answer is what the maps do not
/// say ([`refuse_one_group`]).
async fn refusal_of_move(
    ctl: &Ctl,
    bucket: &str,
    src: &Signed<Block>,
    dst: &Signed<Block>,
    pending: Option<(i64, i64, Option<i64>)>,
) -> anyhow::Result<Vec<String>> {
    anyhow::ensure!(src.id != dst.id, "{bucket} is already on {}", dst.name);
    match pending {
        Some((from, _, towards)) if from == src.id => anyhow::ensure!(
            towards.is_none() || towards == Some(dst.id),
            "a move of {bucket} to block {} is in progress; resume it or undo it first",
            towards.unwrap_or_default()
        ),
        Some((from, _, _)) => anyhow::ensure!(
            from == dst.id,
            "the old copy of {bucket}'s last move is still on block {from}: `bucket move {bucket} --to {} --finish` first",
            src.name
        ),
        None => {}
    }
    let open = refuse_one_group(ctl, src, dst).await?;
    refuse_sealed_keys(ctl, bucket, src).await?;
    Ok(open)
}

/// The switch's transaction beside the bucket's row: the lease check, the drive following its
/// bucket (AZLINSEC17 F30), and the move's knob with the switch's time (`knob`: its signed
/// statement). One transaction, only while the run holds the move (K2-8): a switch that does not
/// happen leaves the knob at the move's start, so the 7 days of the old copy never count from it
/// (X-AR1-15).
pub(crate) fn switch_tx(op: &Operation, bucket: &str, dst_id: i64, knob: Stmt) -> Tx {
    let mut with = Tx::new();
    with.check(op.held(), "the move's lease was lost to another run")
        .push(Stmt::new(
            "update drives set block_id = ? where bucket = ?",
            args![dst_id, bucket],
        ))
        .push(knob);
    with
}

/// Keys deleted in one batch.
const DELETE_PAGE: u32 = 100;
/// Batches in a row that delete nothing before [`delete_all`] gives up.
const DELETE_STUCK_PAGES: u32 = 10;
/// The wait between such batches: the node's delete rate window (ten seconds) passes in all of
/// them. None in a test, which would wait twenty seconds for a node that refuses every key.
const DELETE_STUCK_PAUSE: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 0 } else { 2 });

/// What a DeleteObjects answer says (S3's `DeleteResult`, asked with `Quiet=false`): the keys it
/// deleted, and the keys it refused with their codes. A 200 is not "deleted": the node answers 200
/// with an `Error` entry per key it could not delete (the rate limit, a recovery lockdown's delete
/// pause).
#[derive(Debug, Default, PartialEq, Eq)]
struct DeleteResult {
    deleted: Vec<String>,
    refused: Vec<(String, String)>,
}

fn parse_delete_result(xml: &str) -> DeleteResult {
    DeleteResult {
        deleted: xml_all(xml, "Deleted")
            .into_iter()
            .filter_map(|d| xml_text(d, "Key").map(xml_unescape))
            .collect(),
        refused: xml_all(xml, "Error")
            .into_iter()
            .map(|e| {
                (
                    xml_text(e, "Key").map(xml_unescape).unwrap_or_default(),
                    xml_text(e, "Code").map(xml_unescape).unwrap_or_default(),
                )
            })
            .collect(),
    }
}

impl DeleteResult {
    /// Why a batch deleted nothing, in words.
    fn why(&self) -> String {
        match self.refused.first() {
            Some((key, code)) => format!(
                "{} key(s) refused, the first {key:?}: {}",
                self.refused.len(),
                if code.is_empty() { "no code" } else { code }
            ),
            None => "the answer names no key as deleted".to_string(),
        }
    }
}

/// Every object of the bucket at `c`, deleted in batches of [`DELETE_PAGE`], and how many were
/// deleted. The servers must have said that the bucket is at another place too ([`Apart`]). It
/// deletes under a proof ([`Owned`]): the run's lease and `checks` are read again before
/// each batch (REVIEW28 C1-1, RF22), so a run that lost the lease between two batches deletes no
/// further one; and it counts only the keys the node says it deleted: a batch the node refused
/// key by key is tried again after [`DELETE_STUCK_PAUSE`], and [`DELETE_STUCK_PAGES`] in a row end the call with
/// the first refusal named (REVIEW28 C1-5: it listed the same keys and sent them again for ever).
async fn delete_all(
    http: &reqwest::Client,
    c: &S3Client,
    _apart: &Apart,
    now: fn() -> i64,
    ctl: &Ctl,
    own: &Owned<'_>,
    checks: &dyn Fn() -> Vec<(Check, String)>,
) -> anyhow::Result<u64> {
    let mut n = 0;
    let mut stuck = 0u32;
    loop {
        own.reprove(ctl, checks()).await?;
        let (st, _, body) =
            super::testing::send(http, c.list_v2(now(), "", None, DELETE_PAGE, None, None)).await?;
        anyhow::ensure!(st == 200, "list: {st}");
        let page = azlin_proto::s3req::parse_list_v2(&String::from_utf8_lossy(&body));
        if page.contents.is_empty() {
            return Ok(n);
        }
        let keys: Vec<String> = page.contents.iter().map(|o| o.key.clone()).collect();
        let (code, _, answer) = super::testing::send(http, c.delete_objects(now(), &keys)).await?;
        anyhow::ensure!(code == 200, "delete: {code}");
        let result = parse_delete_result(&String::from_utf8_lossy(&answer));
        n += result.deleted.len() as u64;
        if result.deleted.is_empty() {
            stuck += 1;
            anyhow::ensure!(
                stuck < DELETE_STUCK_PAGES,
                "{}: {stuck} batches in a row deleted nothing ({})",
                c.endpoint,
                result.why()
            );
            tokio::time::sleep(DELETE_STUCK_PAUSE).await;
        } else {
            stuck = 0;
        }
    }
}

/// The node firewall `node provision` writes: on unless the environment turned it off, the admin
/// port open from `admin_from`, the cluster port from the block's `peers`.
pub fn provision_firewall(
    env: &str,
    enabled: bool,
    admin_from: &[String],
    peers: Vec<String>,
) -> Result<azlin_proto::node_toml::Firewall, String> {
    let nodes_run = super::env::Env::of(env);
    // an empty admin_from opens the admin port to everyone in a dev build, to nobody in a release
    // build (which also keeps the firewall on, OD6): never written outside the local stack
    if admin_from.is_empty() && (enabled || !nodes_run.is_dev()) {
        return Err(format!(
            "no envs.{env}.admin_from: a node's admin port is open only to the operator's ranges, \
             and a release build keeps its firewall on. Name where the operator works from \
             (`azctl config set envs.{env}.admin_from <cidr>`)"
        ));
    }
    // read by the rule the node applies to it, for the build it runs (REVIEW28 B2-4, delta
    // NODE-DATA 19): a list of half the internet or more reached node.toml as it was, release init
    // cleared it, and the admin port was open to nobody until the rescue system rewrote the file
    let from = nodes_run
        .admin_from(admin_from)
        .map_err(|r| format!("envs.{env}.admin_from: {r}"))?;
    Ok(azlin_proto::node_toml::Firewall {
        enabled,
        admin_from: from.to_strings(),
        peers,
    })
}

#[cfg(test)]
mod move_tests {
    use super::*;

    /// TESTREVIEW27 watcher_rows_tests.rs:272: the moves' query was checked only for a string in
    /// it. Run on control.sql's tables, it names each frozen bucket with its knob and the block
    /// its row is on, and a bucket without a row is no move.
    #[test]
    fn moves_sql_names_each_frozen_bucket() {
        let db = super::super::image_schema_tests::database();
        db.execute_batch(
            "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'e', 'k', 1), (2, 'b2', 'e', 'k', 1);",
        )
        .unwrap_or_else(|e| panic!("blocks: {e}"));
        for (name, block) in [("d-x", 2), ("d-y", 1)] {
            db.execute(
                "insert into buckets(name, block_id, quota_bytes, created_at) values(?1, ?2, 1, 1)",
                rusqlite::params![name, block],
            )
            .unwrap();
        }
        for (bucket, value) in [("d-x", "1:1000"), ("d-gone", "1:5")] {
            db.execute(
                "insert into node_config(key, value) values(?1, ?2)",
                rusqlite::params![azlin_proto::control::bucket_freeze_key(bucket), value],
            )
            .unwrap();
        }
        db.execute(
            "insert into node_config(key, value) values('another_knob', 'x')",
            [],
        )
        .unwrap();
        let mut st = db.prepare(azlin_proto::watcher::MOVES_SQL).unwrap();
        let rows: Vec<(String, String, i64)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows, vec![("d-x".to_string(), "1:1000".to_string(), 2)]);
    }

    /// fleet.rs as text, for the tests that pin the order of its steps (the one `include_str!` of
    /// this file).
    fn fleet_source() -> &'static str {
        include_str!("fleet.rs")
    }

    /// ARCH27 K3-6: a node replace checks every key its steps after the removal need (the token
    /// master, each rekeyed block's key and that it may be sealed to) and names the command that
    /// finishes it - the rekeys and the provisioning - before the old node's rows are removed.
    /// Before, the removal came first: a missing key stopped the run with the slot empty, the
    /// re-run refused (the row was gone) and the blocks the old node held were forgotten. The
    /// checks are the fence's own (`Fence::read`, tested on the stand-in database in
    /// cluster_keys_tests.rs); this pins only that `replace` reads the fence and names its finish
    /// before it runs it.
    #[test]
    fn k3_6_a_replace_checks_its_keys_and_names_its_finish_before_the_removal() {
        let source = fleet_source();
        // the steps are in the body that runs under the lease (`replace` itself takes the lease of
        // its row for a caller that is no arm and calls it)
        let start = source
            .find("pub async fn replace_held(")
            .expect("replace_held");
        let body = &source[start..];
        let end = body[1..]
            .find("\npub async fn ")
            .map_or(body.len(), |n| n + 1);
        let body = &body[..end];
        let at = |needle: &str| {
            body.find(needle)
                .unwrap_or_else(|| panic!("replace no longer has {needle}"))
        };
        let removal = at("fence.remove_under(ctl, &mut p, op)");
        for before in ["Fence::read(ctl, &o, &block)", "p.next(format!("] {
            assert!(at(before) < removal, "{before} after the removal");
        }

        // the fence reads and checks before it removes anything
        let read = source
            .find("pub async fn read(ctl: &Ctl, node: &Signed<Node>")
            .expect("Fence::read");
        let run = source
            .find("pub async fn run(&self, ctl: &Ctl, p: &mut Progress)")
            .expect("Fence::run");
        let read_body = &source[read..run];
        for check in [
            "held_cluster_blocks(node)",
            "ctl.token_master()?",
            "ctl.check_sealing_key(b).await?",
            "ctl.block_key(&b.name)?",
        ] {
            assert!(
                read_body.contains(check),
                "Fence::read no longer does {check}"
            );
        }
        assert!(
            !read_body.contains("transaction("),
            "Fence::read changes nothing"
        );
    }

    /// REVIEW28 C1-6: `node replace` drained the old node, then read its fence; a failed read (a
    /// missing key, a cancelled unlock) left the node drained with no undo and no hint. The fence
    /// is read first, the drain follows, and a removal that does not happen undoes the drain - only
    /// for a run whose lease is still its own.
    #[test]
    fn c1_6_a_replace_reads_its_fence_before_it_drains_and_undoes_the_drain_if_the_removal_fails() {
        let source = fleet_source();
        let start = source.find("async fn replace_held(").expect("replace_held");
        let body = &source[start..];
        let end = body.find("\npub fn datacenter_of").expect("its end");
        let body = &body[..end];
        let at = |needle: &str| {
            body.find(needle)
                .unwrap_or_else(|| panic!("replace_held no longer has {needle}"))
        };
        let read = at("Fence::read(ctl, &o, &block)");
        let drain = at("Route::Drain.path()");
        let removal = at("fence.remove_under(ctl, &mut p, op)");
        let unknown = at("removal_unknown(&e)");
        let own = at("op.own(ctl, Vec::new())");
        let undo = at("Route::Undrain.path()");
        assert!(
            read < drain,
            "the old node is drained before its fence is read"
        );
        assert!(
            drain < removal,
            "the drain follows the fence's read, the removal follows both"
        );
        assert!(
            removal < own && own < undo,
            "a failed removal undoes the drain, once the lease is proved to be this run's"
        );
        assert!(
            removal < unknown && unknown < undo,
            "a removal whose commit answer was lost is told apart before anything puts the node back (X-DELTA-OPS-CMD-18)"
        );
    }

    /// The provider of a cloud server names no host key for its rescue system, and node.toml with the
    /// server's secrets went over a key that nobody had checked. A person says yes to the key
    /// (`rescue_tests.rs` has the answers), and the flash asks for that yes.
    #[test]
    fn c43_the_flash_asks_for_the_host_key_after_the_image_and_before_the_secrets() {
        // the flash checks it after the public image and before node.toml goes over. Read without
        // its white space, so a rustfmt that breaks a line differently moves nothing, and each
        // needle must be found: a miss was `unwrap_or(0)`, which made "image < check" true for
        // any text (REVIEW28 C1-TS2)
        let src = fleet_source();
        let body = src.split("pub fn flash(").nth(1).unwrap();
        let flat: String = body.split_whitespace().collect();
        let at = |needle: &str| {
            flat.find(needle)
                .unwrap_or_else(|| panic!("flash no longer has {needle}"))
        };
        let image = at("copy_image.args(&opts)");
        let check = at("rescue::check(server,&seen,answer)");
        let toml = at("copy_toml.args(&opts)");
        assert!(
            image < check && check < toml,
            "after the image, before node.toml"
        );
    }

    #[test]
    fn a_rescue_session_takes_only_the_host_keys_the_provider_named() {
        use crate::ctl::providers::adapter::named_host_keys;
        // a throwaway key; `ssh-keygen -l` says SHA256:oVPQYkr593fzpWPQTDMTs6Ho6Si4IbAsuEuPrYxGGec
        let blob = "AAAAC3NzaC1lZDI1NTE5AAAAICQpTCjnDdTV8Uqmw8KJuaCN5rqldnMSnIKs8OMga1Ld";
        let key = format!("ssh-ed25519 {blob}");
        let named = named_host_keys(&json!([
            key,
            {"data": key},
            {"key": {"data": format!("{key} root@rescue")}},
            "56:29:99:a4:5d:ed:ac:95:c1:f5:88:82:90:5d:dd:10",
            format!("ssh-rsa {blob}"),
        ]));
        assert_eq!(
            named,
            vec![key.clone(); 3],
            "a key in each of the three shapes; a bare fingerprint and a key of another type than it says are none"
        );
        assert!(named_host_keys(&Value::Null).is_empty(), "none named");
        assert_eq!(
            fingerprints(std::slice::from_ref(&key)),
            vec!["SHA256:oVPQYkr593fzpWPQTDMTs6Ho6Si4IbAsuEuPrYxGGec".to_string()]
        );
        assert_eq!(
            known_hosts_text("203.0.113.10", std::slice::from_ref(&key)),
            format!("203.0.113.10 {key}\n")
        );
        let known = Path::new("/tmp/rescue.known_hosts");
        let pinned = rescue_ssh_opts(known, true);
        assert!(
            pinned.contains(&"StrictHostKeyChecking=yes".to_string()),
            "{pinned:?}"
        );
        assert!(
            pinned.contains(&"UserKnownHostsFile=/tmp/rescue.known_hosts".to_string()),
            "{pinned:?}"
        );
        let first = rescue_ssh_opts(known, false);
        assert!(first.contains(&"StrictHostKeyChecking=accept-new".to_string()));
        for opts in [pinned, first] {
            assert!(opts.contains(&"UpdateHostKeys=no".to_string()), "{opts:?}");
        }
    }

    #[test]
    fn the_provisioning_script_travels_inside_azctl() {
        let iso = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let on_disk =
            std::fs::read_to_string(iso.join("image").join("provision-rescue.sh")).unwrap();
        assert_eq!(PROVISION_SCRIPT, on_disk);
        assert!(PROVISION_SCRIPT.starts_with("#!/usr/bin/env bash"));
    }

    #[test]
    fn a_dry_run_of_a_flash_names_the_copies_and_the_built_in_script_never_a_checkouts_file() {
        let out = super::super::test_io::Captured::default();
        let io = crate::Io::new(out.clone(), out.clone());
        let (_run, _entered) = crate::ctx::begin(io);
        let boot = BootDisk {
            device: "/dev/disk/by-id/nvme-boot".into(),
            data: true,
            meta: None,
        };
        let claim = target::claimed_for_test(Server::dedicated("dc1", "2345003"), "203.0.113.10");
        flash(
            &claim,
            Path::new("/cache/generic-x86-v1.img.zst"),
            &"ab".repeat(32),
            "",
            Path::new("/cache/node.toml"),
            &boot,
            &["/dev/sdb".to_string()],
            &Walls::of(Labelled::Stop, &claim, Vec::new(), Vec::new()),
            "",
            &[],
            Answer::Nobody,
            true,
        )
        .expect("a dry run");
        let said = out.text();
        assert!(
            said.contains("root@203.0.113.10:/tmp/azlin-image.img.zst"),
            "{said}"
        );
        assert!(
            said.contains("the provisioning script built into azctl"),
            "{said}"
        );
        assert!(
            !said.contains("image/provision-rescue.sh"),
            "a checkout's file: {said}"
        );
    }

    /// With the firewall on and no operator address, an empty `admin_from` would mean "the admin
    /// port from anywhere": provisioning refuses instead of writing that.
    #[test]
    fn a_node_is_not_provisioned_with_its_admin_port_open_to_everyone() {
        let peers = vec!["203.0.113.11".to_string()];
        let err = provision_firewall("trial", true, &[], peers.clone()).unwrap_err();
        assert!(err.contains("admin_from"), "{err}");
        let fw =
            provision_firewall("trial", true, &["198.51.100.7/32".into()], peers.clone()).unwrap();
        assert!(fw.enabled);
        assert_eq!(fw.admin_from, ["198.51.100.7/32"]);
        assert_eq!(fw.peers, peers);
        // turned off: a release build keeps it on and its admin port shut without a range (OD6),
        // so only the local stack provisions a node without one
        let off = provision_firewall("trial", false, &[], vec![]).unwrap_err();
        assert!(off.contains("admin_from"), "{off}");
        let local = provision_firewall(super::super::dev::DEV_ENV, false, &[], vec![]).unwrap();
        assert!(!local.enabled);
    }

    /// REVIEW28 B2-4 (delta NODE-DATA 19): provisioning wrote the list it was given, so
    /// `0.0.0.0/0` reached node.toml, release init cleared it and the admin port was open to nobody
    /// until the rescue system rewrote the file. A release environment refuses a list of half the
    /// internet or more when the node is provisioned; the local stack, whose nodes are dev builds,
    /// takes it; entries are written as the node writes them, and one that is no IPv4 range is
    /// refused here, not by the node.
    #[test]
    fn x_delta_node_data_19_provisioning_holds_admin_from_to_the_rule_of_the_nodes_build() {
        let peers = vec!["203.0.113.11".to_string()];
        let wide = ["0.0.0.0/0".to_string()];
        let e = provision_firewall("trial", true, &wide, peers.clone()).unwrap_err();
        assert!(
            e.contains("envs.trial.admin_from") && e.contains("half"),
            "{e}"
        );
        // live is a release too
        assert!(provision_firewall("live", true, &["128.0.0.0/1".into()], peers.clone()).is_err());
        // the local stack's nodes are dev builds: the same list passes there
        let dev = provision_firewall(super::super::dev::DEV_ENV, true, &wide, peers.clone())
            .expect("a dev build takes it");
        assert_eq!(dev.admin_from, ["0.0.0.0/0"]);
        // written as the node writes it, whatever was configured
        let fw = provision_firewall(
            "trial",
            true,
            &["198.51.100.7".into(), "192.0.2.77/24".into()],
            peers.clone(),
        )
        .unwrap();
        assert_eq!(fw.admin_from, ["198.51.100.7/32", "192.0.2.0/24"]);
        // a name is no range: refused here
        let e = provision_firewall("trial", true, &["office".into()], peers).unwrap_err();
        assert!(e.contains("office"), "{e}");
    }

    #[test]
    fn a_server_s_datacenter_comes_from_the_provider_by_its_address() {
        let mut cfg = CtlConfig::default();
        cfg.envs
            .entry("trial".into())
            .or_default()
            .providers
            .insert(
                "dc1".into(),
                providers::ProviderConfig {
                    kind: "manual".into(),
                    fields: Default::default(),
                },
            );
        let p = providers::configured::named(&cfg, "trial", "dc1").unwrap();
        let s = |ip: &str, dc: Option<&str>| RentedServer {
            ip: ip.into(),
            datacenter: dc.map(String::from),
            ..RentedServer::default()
        };
        let listed: Vec<providers::Listed> = vec![
            (
                p.clone(),
                Ok(vec![
                    s("203.0.113.10", Some("dc-a-1")),
                    s("203.0.113.11", Some("dc-b-3")),
                    s("203.0.113.12", Some("")),
                ]),
            ),
            (p, Ok(vec![s("198.51.100.7", Some("dc-c-2"))])),
        ];
        let dc = |ip| datacenter_of(&listed, ip);
        assert_eq!(dc("203.0.113.11").as_deref(), Some("dc-b-3"));
        assert_eq!(dc("198.51.100.7").as_deref(), Some("dc-c-2"));
        assert_eq!(dc("192.0.2.1"), None, "not a server of ours");
        assert_eq!(dc("203.0.113.12"), None, "an empty name is none");
    }

    fn obj(key: &str, etag: &str, at: i64) -> Listed {
        Listed {
            key: key.into(),
            etag: etag.into(),
            size: 1,
            last_modified: at,
        }
    }

    #[test]
    fn a_copy_pass_copies_what_is_new_or_changed_and_deletes_what_the_source_deleted() {
        let s = obj("k", "e1", 100);
        // the first pass: everything, also what an earlier run left on the destination, since a run
        // reads back what it copied itself
        assert_eq!(move_step(Some(&s), None, None), Some(MoveStep::Copy));
        let same = obj("k", "e1", 50);
        assert_eq!(
            move_step(Some(&s), Some(&same), None),
            Some(MoveStep::Copy),
            "a resumed move"
        );
        let other = obj("k", "e0", 50);
        assert_eq!(
            move_step(Some(&s), Some(&other), None),
            Some(MoveStep::Copy)
        );
        // later passes: written on the source since the previous pass began (its own clock)
        assert_eq!(
            move_step(Some(&s), Some(&other), Some(100)),
            Some(MoveStep::Copy)
        );
        assert_eq!(
            move_step(Some(&s), Some(&other), Some(101)),
            None,
            "copied before"
        );
        let shorter = Listed { size: 0, ..same };
        assert_eq!(
            move_step(Some(&s), Some(&shorter), Some(101)),
            Some(MoveStep::Copy),
            "copied before, and the destination holds less"
        );
        assert_eq!(move_step(Some(&s), None, Some(500)), Some(MoveStep::Copy));
        // deleted on the source while the copy ran
        assert_eq!(
            move_step(None, Some(&other), Some(500)),
            Some(MoveStep::Delete)
        );
        assert_eq!(move_step(None, None, Some(500)), None);
    }

    /// REVIEW28 C1-N1, X-AR1-5: two blocks that one published cluster map lists share a metadata
    /// group, and every server of the map fronts S3 for every bucket of it. A move between them
    /// copies a bucket onto itself, and the cleanup of the "old" copy deletes the only one; the
    /// move and its `--finish` are refused. Two clusters are two groups, and a block no map lists
    /// has its own.
    #[test]
    fn x_ar1_5_blocks_one_published_map_serves_share_a_cluster() {
        use azlin_proto::placement::map::Server;
        let server = |id: u32| Server {
            id,
            dc: 0,
            name: format!("s{id}"),
            sign_pubkey: String::new(),
            state: Default::default(),
            cluster_addr: String::new(),
            public_url: String::new(),
        };
        let map = |cluster: &str, ids: &[u32]| {
            let mut m = crate::ctl::map::Draft::on(None, cluster, 0).map;
            m.servers = ids.iter().map(|i| server(*i)).collect();
            m
        };
        let maps = [map("eu1", &[1, 2, 3, 10]), map("eu2", &[20, 21])];
        assert_eq!(shared_cluster(&maps, &[1, 2], &[3]), Some("eu1"));
        assert_eq!(
            shared_cluster(&maps, &[3], &[1, 2]),
            Some("eu1"),
            "either way round"
        );
        assert_eq!(
            shared_cluster(&maps, &[1, 2], &[20]),
            None,
            "two clusters, two groups"
        );
        assert_eq!(
            shared_cluster(&maps, &[1, 2], &[30]),
            None,
            "a block no map lists"
        );
        assert_eq!(
            shared_cluster(&maps, &[30], &[31]),
            None,
            "no map lists either"
        );
        assert_eq!(shared_cluster(&[], &[1], &[2]), None);
    }

    /// REVIEW28 C1-16: the move carries each key's current version only; the versions a restore
    /// needs stay on the old copy, so the old copy is kept 7 days or the bucket's retention when
    /// that is longer, and deleted earlier only by `--yes`, which says what goes with it.
    #[test]
    fn c1_16_the_old_copy_is_kept_as_long_as_the_bucket_keeps_its_versions() {
        let day = 86_400;
        assert_eq!(old_copy_kept(Days::new(14)).get(), 14 * day);
        assert_eq!(old_copy_kept(Days::new(30)).get(), 30 * day);
        assert_eq!(
            old_copy_kept(Days::new(3)).get(),
            7 * day,
            "never less than 7 days"
        );
        assert_eq!(old_copy_kept(Days::new(0)).get(), 7 * day);
        let row = azlin_proto::control::Bucket {
            name: "d-x".into(),
            block_id: 1,
            quota_bytes: azlin_proto::units::ByteSize::gib(1),
            read_only: false,
            canary: false,
            created_at: 0,
            deleted_at: None,
            retention_days: Days::new(14),
            lockdown_until: None,
            ban_until: None,
            read_only_reason: azlin_proto::control::ReadOnlyWhy::default(),
        };
        let ago = |days: i64| UnixSecs::new(azinit::util::now() - days * day as i64);
        let refused = ensure_old_copy_may_go(&row, ago(8), false).unwrap_err();
        let said = refused.to_string();
        assert!(said.contains("kept for 14 days"), "{said}");
        assert!(said.contains("--yes"), "{said}");
        assert!(
            ensure_old_copy_may_go(&row, ago(8), true).is_ok(),
            "--yes says it knows"
        );
        assert!(ensure_old_copy_may_go(&row, ago(15), false).is_ok());
        assert!(ensure_old_copy_may_go(&row, ago(13), false).is_err());
        // a switch stamped ahead of this computer's clock has no age: not old enough, not "now"
        assert!(ensure_old_copy_may_go(&row, ago(-1), false).is_err());
    }

    /// REVIEW28 C1-15: "since the previous pass began" is a `Date` of one node and a key's
    /// `LastModified` is another's. A write stamped a second or two before the time the pass
    /// began, by a leader whose clock is behind, was never copied: neither the final pass nor the
    /// sweep saw it as newer. The passes look from the margin before.
    #[test]
    fn c1_15_a_write_stamped_within_the_clock_margin_before_a_pass_began_is_copied_next() {
        let began = 1_000;
        let since = earlier_by_skew(began);
        assert_eq!(since, began - 5);
        let old_copy = obj("k", "e1", 50);
        let skewed = obj("k", "e2", began - 2);
        assert_eq!(
            move_step(Some(&skewed), Some(&old_copy), Some(since)),
            Some(MoveStep::Copy),
            "two seconds behind"
        );
        assert_eq!(
            move_step(
                Some(&obj("k", "e2", began - 60)),
                Some(&old_copy),
                Some(since)
            ),
            None,
            "a minute before: copied by the pass that began then"
        );
        // the sweep after the switch looks from the margin before the freeze, the same way
        let frozen = earlier_by_skew(began);
        assert_eq!(
            sweep_step(Some(&skewed), None, frozen),
            Some((
                MoveStep::Copy,
                vec![("if-none-match".to_string(), "*".to_string())]
            ))
        );
        assert_eq!(earlier_by_skew(i64::MIN), i64::MIN, "saturates");
    }

    /// After the switch the sweep carries late writes over and deletes on the new block what the
    /// old one deleted after the final pass copied it (RODEL25, OD21: an operator-frozen drive's
    /// owner still deletes). The mover's copy is known by its mark (`x-amz-meta-azlin-moved`,
    /// which only the operator's credential writes), never by a clock: every key the old block
    /// no longer has goes to the new block's DeleteMoved, which deletes it only while its current
    /// version is the mover's copy. A copy made in the second of the switch goes; a client's
    /// write in that second stays (the apply's test in meta/db.rs).
    #[test]
    fn the_sweep_after_the_switch_deletes_what_the_old_block_deleted_meanwhile() {
        let frozen = 1_000;
        let if_moved = vec![(
            azlin_proto::raft::IF_MOVED_HEADER.to_string(),
            "1".to_string(),
        )];
        // deleted on the old block: offered to DeleteMoved whatever the new block's times say
        for at in [1_040, 1_060, 1_061, i64::MAX] {
            assert_eq!(
                sweep_step(None, Some(&obj("k", "e1", at)), frozen),
                Some((MoveStep::DeleteMoved, if_moved.clone())),
                "{at}"
            );
        }
        // a late write on the old block: over the mover's copy only, in the destination's own
        // check (PutIfMoved), or where the new block has none
        let late = obj("k", "e3", 1_010);
        assert_eq!(
            sweep_step(Some(&late), Some(&obj("k", "e1", 1_060)), frozen),
            Some((MoveStep::CopyOverMoved, if_moved.clone()))
        );
        assert_eq!(
            sweep_step(Some(&late), None, frozen),
            Some((
                MoveStep::Copy,
                vec![("if-none-match".to_string(), "*".to_string())]
            ))
        );
        // written before the freeze: the passes copied it
        let early = obj("k", "e1", 900);
        assert_eq!(
            sweep_step(Some(&early), Some(&obj("k", "e1", 1_040)), frozen),
            None
        );
        assert_eq!(sweep_step(None, None, frozen), None);
    }

    /// REVIEW28 C1-5: a 200 DeleteObjects answer says per key what happened; only the keys it
    /// names as deleted count, and the first refusal is what a batch that deleted nothing reports.
    #[test]
    fn c1_5_a_delete_answer_is_read_per_key() {
        let xml = "<?xml version=\"1.0\"?><DeleteResult>\
            <Deleted><Key>a</Key></Deleted>\
            <Deleted><Key>b&amp;c</Key></Deleted>\
            <Error><Key>d</Key><Code>SlowDown</Code><Message>wait</Message></Error>\
            </DeleteResult>";
        let r = parse_delete_result(xml);
        assert_eq!(r.deleted, vec!["a".to_string(), "b&c".to_string()]);
        assert_eq!(r.refused, vec![("d".to_string(), "SlowDown".to_string())]);
        // an answer that names nothing deleted is a batch that did nothing, said in words
        let empty = parse_delete_result("<DeleteResult></DeleteResult>");
        assert!(empty.deleted.is_empty() && empty.refused.is_empty());
        assert!(
            empty.why().contains("names no key as deleted"),
            "{}",
            empty.why()
        );
        let refused = parse_delete_result(
            "<DeleteResult><Error><Key>k</Key><Code>AccessDenied</Code></Error><Error><Key>l</Key><Code>AccessDenied</Code></Error></DeleteResult>",
        );
        assert!(
            refused.why().contains("2 key(s) refused"),
            "{}",
            refused.why()
        );
        assert!(refused.why().contains("AccessDenied"), "{}", refused.why());
    }

    /// TESTREVIEW27 (fleet.rs:3364): a key the old block still has from before the freeze, which
    /// the new block no longer has, was deleted there by a client after the switch: the sweep
    /// leaves it deleted. Only a write from the freeze's own second on is carried over, and only
    /// where the new block has nothing (`If-None-Match: *`).
    #[test]
    fn a_client_delete_after_the_switch_is_not_resurrected_by_the_sweep() {
        let frozen = 1_000;
        for at in [0, 900, frozen - 1] {
            assert_eq!(
                sweep_step(Some(&obj("k", "e1", at)), None, frozen),
                None,
                "written at {at}, before the freeze: copied by the passes, deleted since"
            );
        }
        // the freeze's own second may be after it: carried, never over a version there
        let create_only = Some((
            MoveStep::Copy,
            vec![("if-none-match".to_string(), "*".to_string())],
        ));
        assert_eq!(
            sweep_step(Some(&obj("k", "e2", frozen)), None, frozen),
            create_only
        );
        assert_eq!(
            sweep_step(Some(&obj("k", "e2", frozen + 1)), None, frozen),
            create_only
        );
        // the client's own write on the new block after the switch, over a pre-freeze key: the
        // old block's older version is not copied over it
        assert_eq!(
            sweep_step(
                Some(&obj("k", "e1", frozen - 1)),
                Some(&obj("k", "e9", frozen + 50)),
                frozen
            ),
            None
        );
    }

    /// Every copy the mover writes carries its mark, and a moved object's old mark is not copied
    /// as one of its headers: the mark is the move's own.
    #[test]
    fn the_mover_marks_its_copies_and_never_copies_an_old_mark() {
        let (name, value) = moved_mark("1:1700000000:2");
        assert_eq!(name, azlin_proto::raft::MOVED_HEADER);
        assert_eq!(
            name,
            format!("x-amz-meta-{}", azlin_proto::raft::MOVED_META)
        );
        assert_eq!(value, "1:1700000000:2");
        let got = vec![
            ("X-Amz-Meta-Azlin-Moved".to_string(), "3:1:1".to_string()),
            ("x-amz-meta-azl1-size".to_string(), "42".to_string()),
        ];
        let (_, extra) = copied_headers(&got);
        assert_eq!(
            extra,
            vec![("x-amz-meta-azl1-size".to_string(), "42".to_string())]
        );
    }

    /// The move's write freeze is its own knob (`bucket_move_freeze`), never the bucket row's
    /// read-only state: the switch changes the row's block alone, so whatever the row says at
    /// that moment stays - an operator's own freeze (`bucket set --read-only true`) set during
    /// the move, a recovery lockdown and its delete pause, an unpaid drive's reason, a ban.
    #[test]
    fn the_switch_changes_the_block_alone_and_keeps_every_read_only_state() {
        use azlin_proto::control::ReadOnlyWhy;
        let row = |read_only: Option<ReadOnlyWhy>| {
            let mut b = azlin_proto::control::Bucket {
                name: "d-x".into(),
                block_id: 1,
                quota_bytes: azlin_proto::units::ByteSize::gib(1),
                read_only: false,
                canary: false,
                created_at: 0,
                deleted_at: None,
                retention_days: azlin_proto::units::Days::new(14),
                lockdown_until: Some(5_000),
                ban_until: Some(9_000),
                read_only_reason: ReadOnlyWhy::default(),
            };
            b.set_read_only(read_only);
            b
        };
        for why in [
            None,
            Some(ReadOnlyWhy::Operator),
            Some(ReadOnlyWhy::LockdownPending),
            Some(ReadOnlyWhy::Unpaid),
        ] {
            let before = row(why);
            let mut after = before.clone();
            switch_row(&mut after, 2);
            assert_eq!(after.block_id, 2);
            after.block_id = before.block_id;
            assert_eq!(after, before, "{why:?}: nothing else changes");
        }
        let mut locked = row(None);
        locked.lock_archived();
        switch_row(&mut locked, 2);
        assert!(locked.is_archived());
    }

    /// A move starts its freeze, its switch and its sweep only once every node of both blocks
    /// speaks the Raft protocol DeleteMoved and PutIfMoved need (META27's gate, fed by the
    /// heartbeats): a node behind, one that says nothing or one whose heartbeat is old holds it,
    /// and the message names it.
    #[test]
    fn a_move_waits_until_every_node_of_both_blocks_reads_its_entries() {
        let now = 10_000;
        let said = std::collections::BTreeMap::from([
            (1, (Some(azlin_proto::raft::MOVE_PROTOCOL), now - 30)),
            (2, (Some(azlin_proto::raft::MOVE_PROTOCOL), now - 30)),
            (3, (Some(4), now - 30)),
            (4, (Some(azlin_proto::raft::MOVE_PROTOCOL), now - 3_600)),
            (5, (None, now - 30)),
        ]);
        assert!(blocks_speak(&[1, 2], &said, now).is_ok());
        let behind = blocks_speak(&[1, 2, 3], &said, now).unwrap_err();
        assert!(behind.contains("node 3 speaks 4"), "{behind}");
        assert!(
            blocks_speak(&[1, 4], &said, now).is_err(),
            "an old heartbeat"
        );
        assert!(blocks_speak(&[1, 5], &said, now).is_err(), "says nothing");
        assert!(blocks_speak(&[1, 6], &said, now).is_err(), "no heartbeat");
    }

    /// TESTREVIEW27 (fleet.rs:3471): a heartbeat stamped in the future counted as fresh forever
    /// (`saturating_sub` gives 0), so a node gone quiet with its clock ahead kept a move's gate
    /// open. The bound holds both ways, and exactly at it the heartbeat is still fresh.
    #[test]
    fn a_future_heartbeat_does_not_count_as_fresh() {
        let now = 10_000;
        let p = Some(azlin_proto::raft::MOVE_PROTOCOL);
        let fresh = i64::try_from(HEARTBEAT_FRESH_SECS).unwrap();
        let said = std::collections::BTreeMap::from([
            (1, (p, now)),
            (2, (p, now - fresh)),
            (3, (p, now - fresh - 1)),
            (4, (p, now + 3_600)),
            (5, (p, now + fresh)),
        ]);
        assert!(blocks_speak(&[1, 2], &said, now).is_ok(), "at the bound");
        assert!(
            blocks_speak(&[1, 3], &said, now).is_err(),
            "one second past it"
        );
        assert!(blocks_speak(&[1, 4], &said, now).is_err(), "an hour ahead");
        assert!(
            blocks_speak(&[1, 5], &said, now).is_ok(),
            "ahead by the bound"
        );
    }

    /// A sweep that did not finish stays pending in the move's freeze knob, never dropped: a
    /// knob that names another block than the bucket's row is a switched move whose sweep is
    /// still to run; one that names the row's own block is a move in its freeze.
    #[test]
    fn a_sweep_not_done_stays_pending_in_its_knob() {
        assert_eq!(sweep_pending(Some((1, 500)), 2), Some((1, 500)));
        assert_eq!(
            sweep_pending(Some((2, 500)), 2),
            None,
            "frozen, not switched"
        );
        assert_eq!(sweep_pending(None, 2), None);
    }

    /// The buckets whose move's sweep is pending, for `bucket list` (AzCtl's Finish move button)
    /// and the watcher's page: a freeze knob that names another block than the bucket's row.
    #[test]
    fn the_buckets_whose_move_sweep_is_pending_are_named() {
        let knob = |b: &str, v: &str| (b.to_string(), v.to_string());
        let knobs = vec![
            knob("d-a", "1:1000"),
            knob("d-b", "2:1000"),
            knob("d-c", "not a knob"),
            knob("d-gone", "1:1000"),
        ];
        let rows = vec![
            ("d-a".to_string(), 2),
            ("d-b".to_string(), 2),
            ("d-c".to_string(), 3),
        ];
        assert_eq!(pending_sweeps(&knobs, &rows), vec!["d-a".to_string()]);
    }

    /// The protocol a move needs is waited for on every node of the metadata groups its entries
    /// go through: each published cluster map that lists a node of either block brings its voters
    /// and every server it lists (a removed one aside), not only the two blocks' nodes; a block no
    /// map lists brings its own nodes.
    #[test]
    fn a_move_waits_for_every_voter_of_the_clusters_of_both_blocks() {
        use azlin_proto::placement::map::{Disk, DiskState, Server, ServerState};
        let server = |id: u32| Server {
            id,
            dc: 0,
            name: format!("s{id}"),
            sign_pubkey: String::new(),
            state: Default::default(),
            cluster_addr: String::new(),
            public_url: String::new(),
        };
        let map = |cluster: &str, ids: &[u32]| {
            let mut m = crate::ctl::map::Draft::on(None, cluster, 0).map;
            m.servers = ids.iter().map(|i| server(*i)).collect();
            m
        };
        let mut a = map("eu1", &[1, 2, 3]);
        a.meta_voters = vec![1, 2, 3, 4];
        let mut b = map("eu2", &[10, 11, 12, 13]);
        // 13 is removed. The only disk of 12 is out for another one, and it goes on
        b.disks = [(1, 13), (2, 12)]
            .map(|(id, server)| Disk {
                id,
                server,
                tag: format!("t{id}"),
                capacity_gb: 1,
                state: DiskState::Out,
                weight_milli: 0,
            })
            .to_vec();
        b.servers[3].state = ServerState::Removed;
        let c = map("eu3", &[20]);
        let maps = [a, b, c];
        assert_eq!(
            move_members(&maps, &[1, 10]),
            vec![1, 2, 3, 4, 10, 11, 12],
            "both clusters' voters and servers, nothing of eu3"
        );
        assert_eq!(
            move_members(&maps, &[30, 31]),
            vec![30, 31],
            "no map lists them"
        );
    }

    #[test]
    fn a_moved_object_keeps_its_type_and_metadata() {
        let got = vec![
            ("Content-Type".to_string(), "text/plain".to_string()),
            ("x-amz-meta-azl1-size".to_string(), "42".to_string()),
            ("Cache-Control".to_string(), "no-cache".to_string()),
            ("content-disposition".to_string(), "attachment".to_string()),
            ("content-encoding".to_string(), "br".to_string()),
            ("etag".to_string(), "\"x\"".to_string()),
            ("x-azlin-request-id".to_string(), "r".to_string()),
            ("content-length".to_string(), "1".to_string()),
        ];
        let (ct, extra) = copied_headers(&got);
        assert_eq!(ct, "text/plain");
        let names: Vec<&str> = extra.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "x-amz-meta-azl1-size",
                "cache-control",
                "content-disposition",
                "content-encoding"
            ]
        );
    }

    /// ARCH27 K1-7, TESTREVIEW27 (fleet.rs:3597): the freeze was pinned against a 10 s poll the
    /// nodes do not have (they poll every 30 s): one poll, no slack. Counted from the nodes' own
    /// intervals, with room for a write that began before it.
    #[test]
    fn the_freeze_outlasts_two_polls_of_the_nodes_own_interval() {
        let live_poll = azinit::s3d::poll_interval(None).as_secs();
        assert!(
            live_poll >= 30,
            "the node's default interval: {live_poll} s"
        );
        assert!(
            freeze_secs("live") > 2 * live_poll,
            "{}",
            freeze_secs("live")
        );
        assert!(freeze_secs("prod") > 2 * live_poll);
        let dev_poll = azinit::s3d::poll_interval(Some(crate::ctl::dev::DEV_POLL_SECS)).as_secs();
        assert!(freeze_secs("dev") > 2 * dev_poll, "{}", freeze_secs("dev"));
    }
}

#[cfg(test)]
#[path = "fleet_copy_tests.rs"]
mod copy_tests;

#[cfg(test)]
#[path = "fleet_create_tests.rs"]
mod create_tests;

#[cfg(test)]
#[path = "fleet_labelled_tests.rs"]
mod labelled_tests;

#[cfg(test)]
#[path = "fleet_cancel_tests.rs"]
mod cancel_tests;

#[cfg(test)]
#[path = "fleet_commands_tests.rs"]
mod commands_tests;

#[cfg(test)]
#[path = "fleet_stop_tests.rs"]
pub(crate) mod stop_tests;
