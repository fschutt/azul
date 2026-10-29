//! Fleet operations that combine Turso with the providers (§7.3, §7.4, §7.9, §7.10): `node provision`,
//! `node reset`, `node rescue`, `node replace`, `bucket move`.

use std::net::{IpAddr, SocketAddr};
use std::path::Path;

use azlin_proto::args;
use azlin_proto::control::{Block, Node};
use azlin_proto::hrana::Stmt;
use azlin_proto::node_toml::{Dev, Ports, Tls};
use azlin_proto::s3req::S3Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::out::{self, Action, Progress};
use super::providers::{self, Api};

pub struct ProvisionOpts {
    /// A Robot server number, or with `cloud` the name of the Cloud server to create.
    pub server: String,
    /// Hetzner Cloud server type (cx32, ccx23, ...): creates the server first (§7.9, the Cloud test block).
    pub cloud: Option<String>,
    pub location: String,
    pub block: String,
    pub slot: u32,
    pub name: Option<String>,
    pub ip: Option<String>,
    pub ipv6: Option<String>,
    pub data_disks: Vec<String>,
    pub ssh_key: Option<String>,
    /// §7.14: the site the server stands at (its profile is the default) and the server's hardware
    /// profile, which decides the image.
    pub site: Option<String>,
    pub profile: Option<String>,
    /// `--boot-disk`: required for a Robot server (§7.5; never a silent `/dev/sda`).
    pub boot_disk: Option<String>,
    /// `--no-boot-disk-data`: the boot disk holds only the image.
    pub no_boot_disk_data: bool,
    /// `--plain-http`: plain HTTP on 9000 until the block's certificate is loaded (D13 fallback).
    pub plain_http: bool,
    /// `--no-offsite`: node.toml gets no `[offsite]`; without it the secrets repo's target is
    /// required ([`super::offsite::for_new_node`]).
    pub no_offsite: bool,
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
}

/// `--boot-disk` / `--no-boot-disk-data`: a Robot server must name its boot disk (the rescue
/// system's disk order is not stable; never a silent `/dev/sda`); a Cloud server has one disk,
/// `/dev/sda`. The data partition is the default on Robot servers, never on Cloud ones.
pub fn boot_disk(server: &Server, given: Option<&str>, no_data: bool) -> anyhow::Result<BootDisk> {
    let device = match (server, given) {
        (_, Some(d)) => d.to_string(),
        (Server::Cloud(_), None) => "/dev/sda".to_string(),
        (Server::Robot(n), None) => {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "server #{n}: name the disk the image goes to with --boot-disk (`azctl node \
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
        data: matches!(server, Server::Robot(_)) && !no_data,
    })
}

/// The data disks unless `--data-disk` names them: a Cloud server's `/dev/sdb` (its one volume).
/// A Robot server has no default (M59): its disks are named, every one (12 on the storage box),
/// or the run refuses; a guess formats the wrong disks or leaves most of them out.
pub fn default_data_disks(server: &Server, boot: &BootDisk) -> anyhow::Result<Vec<String>> {
    match server {
        Server::Cloud(_) => Ok(["/dev/sdb"]
            .iter()
            .filter(|d| **d != boot.device)
            .map(|d| d.to_string())
            .collect()),
        Server::Robot(n) => Err(out::err(
            out::REFUSED,
            format!(
                "server #{n}: name every data disk with --data-disk, once per disk (`azctl node \
                 rescue`, then `lsblk` there; /dev/disk/by-id/... names stay the same across \
                 boots)"
            ),
        )),
    }
}

/// The boot disk must not be a data disk too (the script would format what it just wrote).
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
    Ok(())
}

/// `s` in single quotes for a POSIX shell.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The provisioning script's environment: `BOOT_DISK`, `BOOT_DATA`, `KEEP_DATA`, `IMAGE_SHA256`,
/// shell-quoted.
pub fn script_env(boot: &BootDisk, keep_data: bool, image_sha256: &str, boot_args: &str) -> String {
    format!(
        "BOOT_DISK={} BOOT_DATA={} KEEP_DATA={} IMAGE_SHA256={} BOOT_ARGS={}",
        sh_quote(&boot.device),
        u8::from(boot.data),
        u8::from(keep_data),
        sh_quote(image_sha256),
        sh_quote(boot_args)
    )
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

/// The disk image a server gets: the newest active image covering its profile, read from the
/// control database and checked against its signed manifest (`azctl image media`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRef {
    pub image_slug: String,
    pub version: String,
    /// The SHA-256 of `disk.img.zst` as the signed manifest lists it: the rescue system checks the
    /// file against it before a byte is written.
    pub sha256: String,
    /// Whether an active image covers the profile (else the run refuses).
    pub found: bool,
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
/// environment's JWT seed mint tokens anyone accepts. Turso Cloud accepts only its own.
pub fn local_sqld(url: Option<&str>) -> bool {
    let Some(url) = url else { return false };
    if url.contains("tls=0") {
        return true;
    }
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

/// `node token renew`: every node whose newest Turso token ends within 10 days (or that has none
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
        .map(|n| (n.id, n.box_pubkey))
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
    let due = upkeep::due_nodes(&nodes, &newest, now);
    let mut a = Action::new(
        "node token renew",
        dry_run,
        format!("Renew the Turso token of {} node(s)", due.len()),
    );
    for id in &due {
        a.steps.push(format!(
            "node {id}: a {}-day token from {} for {}, sealed into node_tokens",
            upkeep::NODE_TOKEN_DAYS,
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
    // only nodes (and blocks) a master signed get a token (RCONTROL17 RC2); before generations
    // every row counts, as on the nodes
    let mut held = ctl.token_masters().unwrap_or_default();
    held.extend(ctl.token_master_next());
    let generations = !ctl.generations().await?.is_empty();
    let signers = generations.then_some(held.as_slice());
    let done = upkeep::renew_node_tokens(&ctl.client, &http, &platform, signers, now)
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
            format!("a {}-day token from the environment's JWT seed", upkeep::NODE_TOKEN_DAYS)
        } else {
            format!(
                "a {}-day token of the nodes' tables from Turso's Platform API",
                upkeep::NODE_TOKEN_DAYS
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
        let seed = super::control::jwt_seed(env).ok_or_else(|| {
            out::err(out::NOT_CONFIGURED, format!("no JWT seed for env {env}"))
        })?;
        let ends = azinit::util::now() + i64::from(upkeep::NODE_TOKEN_DAYS) * 86_400;
        super::control::mint_jwt(&seed, "rw", ends, Some(n.name.as_str()))?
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
    let row = upkeep::node_token_row(n.id, &n.box_pubkey, &token, azinit::util::now())
        .map_err(|e| anyhow::anyhow!(e))?;
    match ctl.client.execute_many(&[row]).await {
        Ok(_) => p.did(format!("sealed a fresh token to {} into node_tokens", n.name)),
        Err(e) => a
            .warnings
            .push(format!("node_tokens did not take it ({e}); the node gets it directly")),
    }
    let msg = azlin_proto::master::control_token_message(n.id, &token);
    let body = json!({ "token": token, "gen": master.gen, "sig": master.sign_row(&msg) });
    let answer = p.check(super::sites::admin_post(ops, &n, "/admin/control-token", body).await)?;
    p.did(format!("{} took the token", n.name));
    let logged = ctl.log_done("ctl", "node-token-give", Some(&n.name)).await;
    a.warnings.extend(logged);
    let until: Value = serde_json::from_str::<Value>(&answer)
        .ok()
        .and_then(|v| v.get("until").cloned())
        .unwrap_or(Value::Null);
    a.finish(json!({ "node": n.name, "until": until }));
    Ok(a)
}

/// The server behind `--cloud` (created) or a Robot number (looked up), with its IPv4.
pub async fn resolve_server(
    api: &Api,
    server: &str,
    cloud: Option<&str>,
    location: &str,
    ip: Option<String>,
) -> anyhow::Result<(Server, String)> {
    match cloud {
        Some(t) => {
            let s = providers::cloud_create(api, server, t, location, "ubuntu-24.04", "").await?;
            let id = s["server"]["id"]
                .as_i64()
                .ok_or_else(|| anyhow::anyhow!("cloud create: no server id in the answer"))?;
            let ip = ip
                .or_else(|| {
                    s["server"]["public_net"]["ipv4"]["ip"]
                        .as_str()
                        .map(String::from)
                })
                .ok_or_else(|| {
                    anyhow::anyhow!("cloud create: no IPv4 in the answer (pass --ip)")
                })?;
            Ok((Server::Cloud(id), ip))
        }
        None => {
            let servers = providers::robot_servers(api).await.unwrap_or_default();
            let ip = ip
                .or_else(|| {
                    servers
                        .iter()
                        .find(|s| s["server_number"] == server.parse::<i64>().unwrap_or(-1))
                        .and_then(|s| s["server_ip"].as_str().map(String::from))
                })
                .ok_or_else(|| anyhow::anyhow!("no IP for server {server} (pass --ip)"))?;
            Ok((Server::Robot(server.to_string()), ip))
        }
    }
}

/// The IPv4 gateway of a dedicated server's main IP from Robot's `GET /ip/{ip}` (`gateway`, else
/// the first address of its `mask`'s network): the subnet is a /26, /27 or smaller, so the old
/// guess (the /26's first address) could point at nobody.
pub fn gateway_from(doc: &Value, ip: &str) -> String {
    if let Some(g) = doc["ip"]["gateway"].as_str().filter(|g| !g.is_empty()) {
        return g.to_string();
    }
    let mask = doc["ip"]["mask"].as_u64().filter(|m| (1..=30).contains(m));
    if let (Some(mask), Ok(addr)) = (mask, ip.parse::<std::net::Ipv4Addr>()) {
        let network = u32::from(addr) & (u32::MAX << (32 - mask));
        return std::net::Ipv4Addr::from(network + 1).to_string();
    }
    gateway_of(ip)
}

/// A provisioned node's network: a Robot server's static /32 (and /64) with Robot's gateway on-link;
/// a Cloud server takes DHCP (its gateway is 172.31.1.1, given by DHCP).
pub fn node_net(
    server: &Server,
    ip: &str,
    ipv6: Option<&str>,
    gateway: &str,
) -> azlin_proto::node_toml::Net {
    match server {
        Server::Cloud(_) => azlin_proto::node_toml::Net {
            iface: "eth0".into(),
            dhcp: true,
            ..Default::default()
        },
        Server::Robot(_) => azlin_proto::node_toml::Net {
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

/// The network of a node on `server`: Robot's gateway for its IP (`GET /ip/{ip}`), else DHCP.
pub async fn server_net(
    api: &Api,
    server: &Server,
    ip: &str,
    ipv6: Option<&str>,
) -> azlin_proto::node_toml::Net {
    let gateway = match server {
        Server::Robot(_) => {
            let doc = providers::robot_ip(api, ip).await.unwrap_or(Value::Null);
            gateway_from(&doc, ip)
        }
        Server::Cloud(_) => String::new(),
    };
    node_net(server, ip, ipv6, &gateway)
}

/// The image a server of `profile` boots: the newest active image covering it, with its disk
/// image's SHA-256 from the manifest. Nothing else: no URL, no guess.
pub async fn image_ref(ctl: &Ctl, profile: &str) -> ImageRef {
    let rows = ctl
        .rows(
            "select i.image_slug, i.version, i.manifest from images i join image_profiles p on p.image_id = i.id \
             where p.slug = ? and i.state = 'active' order by i.activated_at desc limit 1",
            args![profile],
        )
        .await
        .unwrap_or_default();
    let found = rows.first().and_then(|r| {
        let m = azlin_proto::image::ImageManifest::parse(r.get("manifest")?.as_bytes()).ok()?;
        Some(ImageRef {
            image_slug: r.get("image_slug")?.clone(),
            version: r.get("version")?.clone(),
            sha256: m.artifact("disk")?.sha256.clone(),
            found: true,
        })
    });
    found.unwrap_or(ImageRef {
        image_slug: String::new(),
        version: String::new(),
        sha256: String::new(),
        found: false,
    })
}

/// The refusal when no active image covers a profile.
pub fn no_image(profile: &str) -> String {
    format!("no active image with a disk image covers profile {profile}: `azctl image activate` one first")
}

/// The script a rescue system runs to provision a server (iso/image/provision-rescue.sh), built
/// into azctl: provisioning needs no checkout of the source.
pub const PROVISION_SCRIPT: &str = include_str!("../../../../image/provision-rescue.sh");

/// Runs [`PROVISION_SCRIPT`] on the rescue system: the disk image (copied over SSH from this
/// machine's verified copy, `image media`, and checked there against `image_sha256` before a
/// byte is written) onto `boot`, node.toml into the ESP, the profile's `boot_args` into the ESP's
/// limine.conf, XFS on the boot disk's data partition and the data disks (kept when `keep_data`
/// and they already carry `azlin-data*` labels). The rescue system fetches nothing. SSH trusts its
/// host key on first sight and holds the run to it (a known_hosts file per run). OpenSSH's `scp`
/// and `ssh` do the copying and the running (ctl/tools.rs finds them, and names them when they
/// are missing before anything waits for the server).
#[allow(clippy::too_many_arguments)]
pub fn flash(
    ip: &str,
    image: &Path,
    image_sha256: &str,
    boot_args: &str,
    toml_path: &Path,
    boot: &BootDisk,
    disks: &[String],
    keep_data: bool,
    password: &str,
    dry_run: bool,
) -> anyhow::Result<()> {
    use super::tools::{self, Program};
    use std::io::Write;

    check_disks(boot, disks)?;
    let quoted: Vec<String> = disks.iter().map(|d| sh_quote(d)).collect();
    let remote = format!(
        "{} bash -s -- /tmp/azlin-image.img.zst /tmp/node.toml {}",
        script_env(boot, keep_data, image_sha256, boot_args),
        quoted.join(" ")
    );
    if dry_run {
        say!(
            "[dry-run] wait for the rescue system (password {}), then:\n  scp {} root@{ip}:/tmp/azlin-image.img.zst\n  scp {} root@{ip}:/tmp/node.toml\n  ssh root@{ip} \"{remote}\" < (the provisioning script built into azctl)",
            if password.is_empty() { "<one-time>" } else { "<set>" },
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
    let opts = [
        "-o".to_string(),
        "StrictHostKeyChecking=accept-new".to_string(),
        "-o".to_string(),
        format!("UserKnownHostsFile={}", known.display()),
    ];
    say!("waiting for the rescue system on {ip} ...");
    wait_ssh(ip, 600)?;
    copy_image
        .args(&opts)
        .arg(image)
        .arg(format!("root@{ip}:/tmp/azlin-image.img.zst"));
    anyhow::ensure!(
        tools::status(&mut copy_image, Program::Scp, copy)?.success(),
        "scp of the disk image failed"
    );
    copy_toml
        .args(&opts)
        .arg(toml_path)
        .arg(format!("root@{ip}:/tmp/node.toml"));
    anyhow::ensure!(
        tools::status(&mut copy_toml, Program::Scp, copy)?.success(),
        "scp node.toml failed"
    );
    provision
        .args(&opts)
        .arg(format!("root@{ip}"))
        .arg(&remote)
        .stdin(std::process::Stdio::piped());
    let mut child = tools::spawn(&mut provision, Program::Ssh, run)?;
    // the script goes on ssh's stdin, which `bash -s` reads; closing it ends the script's input
    let fed = match child.stdin.take() {
        Some(mut stdin) => stdin.write_all(PROVISION_SCRIPT.as_bytes()),
        None => Err(std::io::Error::other("ssh took no stdin")),
    };
    let st = child.wait()?;
    let _ = std::fs::remove_file(&known);
    fed.map_err(|e| anyhow::anyhow!("the provisioning script did not reach ssh: {e}"))?;
    anyhow::ensure!(st.success(), "provisioning script failed");
    Ok(())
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
        if let Ok(r) = http.get(url).send().await {
            if r.status().is_success() {
                return Ok(());
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
    let at = pin.map(|(_, a)| format!(" at {a}")).unwrap_or_default();
    anyhow::bail!(
        "{url}{at} did not answer within {} minutes; `azctl node rescue` for a look (Robot's KVM \
         shows the console)",
        secs / 60
    )
}

/// Whether `block` has a certificate in `tls_certs` (D13).
pub async fn has_cert(ctl: &Ctl, block: &Block) -> bool {
    ctl.rows(
        "select block_id from tls_certs where block_id = ?",
        args![block.id],
    )
    .await
    .map(|r| !r.is_empty())
    .unwrap_or(false)
}

/// Cancels the Robot server with this IP at the next possible date (after a confirmation).
pub async fn cancel_by_ip(api: &Api, ip: &str, yes: bool) -> anyhow::Result<()> {
    let Some(server) = providers::robot_servers(api)
        .await?
        .into_iter()
        .find(|s| s["server_ip"].as_str() == Some(ip))
        .and_then(|s| s["server_number"].as_i64())
    else {
        say!("no Robot server with IP {ip}; nothing cancelled");
        return Ok(());
    };
    if confirm(
        &format!("cancel the old server #{server} at the next possible date?"),
        yes,
    )? {
        providers::cancel_server(api, &server.to_string(), "now").await?;
    }
    Ok(())
}

/// A server at Hetzner: dedicated (Robot, by server number) or Cloud (by id).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Server {
    Robot(String),
    Cloud(i64),
}

impl std::fmt::Display for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Server::Robot(n) => write!(f, "server #{n}"),
            Server::Cloud(id) => write!(f, "cloud server {id}"),
        }
    }
}

/// The server behind a node's IP: Robot first, then Cloud.
async fn find_server(api: &Api, ip: &str) -> anyhow::Result<Server> {
    let robot = providers::robot_servers(api)
        .await
        .unwrap_or_default()
        .into_iter()
        .find(|s| s["server_ip"].as_str() == Some(ip))
        .and_then(|s| s["server_number"].as_i64());
    if let Some(n) = robot {
        return Ok(Server::Robot(n.to_string()));
    }
    providers::cloud_servers(api)
        .await
        .unwrap_or_default()
        .into_iter()
        .find(|s| s["public_net"]["ipv4"]["ip"].as_str() == Some(ip))
        .and_then(|s| s["id"].as_i64())
        .map(Server::Cloud)
        .ok_or_else(|| anyhow::anyhow!("no Robot or Cloud server with IP {ip}"))
}

/// Boots a server into the rescue system (Cloud: enable + reset in one go); the one-time password, if any.
pub async fn boot_rescue(
    api: &Api,
    server: &Server,
    ssh_key: Option<&str>,
) -> anyhow::Result<String> {
    match server {
        Server::Robot(n) => {
            let pw = providers::rescue(api, n, ssh_key).await?;
            providers::reset(api, n, true).await?;
            Ok(pw)
        }
        Server::Cloud(id) => {
            let keys: Vec<String> = ssh_key.map(String::from).into_iter().collect();
            providers::cloud_rescue(api, *id, &keys).await
        }
    }
}

/// `node provision <server-number> --block b2 --slot 0`: `node add` (seed, token, node.toml), rescue
/// system with a one-time key, reset, the provisioning script over SSH into the rescue system (the
/// image has no SSH), reboot, wait for `/health`. With `--cloud <type>` the server is created at Hetzner
/// Cloud first and the positional is its name. With `--dry-run` the plan: which server (its IP from
/// Robot's server list, a read), the node it becomes, the provider calls, the image and the disks -
/// nothing is registered, ordered or written.
pub async fn provision(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    api: &Api,
    o: ProvisionOpts,
) -> anyhow::Result<Action> {
    let mut p = Progress::new();
    let r = provision_steps(cfg, env, ctl, api, o, &mut p).await;
    p.check(r)
}

/// Who holds `slot` of block `block_id`, except the node `replacing` names (`node replace`: its
/// slot is free once it leaves).
pub fn slot_holder(
    nodes: &[Node],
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
/// moved onto the same (Robot) server, which flashes it with its node.toml.
pub fn finish_provision_command(
    name: &str,
    server: &str,
    ip: &str,
    boot: &BootDisk,
    data_disks: &[String],
) -> String {
    let mut c = format!(
        "azctl node move {name} {server} --ip {ip} --boot-disk {}",
        boot.device
    );
    if !boot.data {
        c.push_str(" --no-boot-disk-data");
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

/// The command that finishes a replace stopped after the old node left: the provisioning it was
/// running, into the freed slot.
pub fn finish_replace_command(
    server: &str,
    block: &str,
    slot: u32,
    name: &str,
    boot: &BootDisk,
    data_disks: &[String],
    plain_http: bool,
) -> String {
    let mut c = format!(
        "azctl node provision {server} --block {block} --slot {slot} --name {name} --boot-disk {}",
        boot.device
    );
    for d in data_disks {
        c.push_str(&format!(" --data-disk {d}"));
    }
    if !boot.data {
        c.push_str(" --no-boot-disk-data");
    }
    if plain_http {
        c.push_str(" --plain-http");
    }
    c.push_str(" --yes");
    c
}

/// `node replace`'s document: the old node leaves first (one transaction), then the
/// provisioning's steps, then (`--cancel-old`) the old server's cancellation.
pub fn replace_plan(
    prov: Action,
    old: &str,
    block: &str,
    slot: u32,
    new_server: &str,
    cancel_old: bool,
) -> Action {
    let mut a = Action::new(
        "node replace",
        prov.dry_run,
        format!(
            "Replace {old} (block {block}, slot {slot}) with Robot server #{new_server}: the new node rebuilds every piece of the slot from its peers"
        ),
    );
    a.destructive = true;
    a.costs_money = prov.costs_money;
    a.steps.push(format!(
        "remove {old} from block {block} slot {slot}: its nodes and block_keys rows in one transaction (the peers drop it from Raft on their next poll)"
    ));
    a.steps.push(format!(
        "a new box key for block {block} ({old} keeps the old one), sealed to its nodes, its secrets sealed again (`block rekey`)"
    ));
    a.steps.extend(prov.steps);
    if cancel_old {
        a.steps
            .push(format!("cancel {old}'s server at Hetzner (asks first)"));
    }
    a.warnings = prov.warnings;
    a.details = json!({
        "old": old,
        "block": block,
        "slot": slot,
        "new_server": new_server,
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
    let name = o.name.clone().unwrap_or_else(|| match o.cloud {
        Some(_) => o.server.clone(),
        None => format!("n{}", o.server),
    });
    let domain = cfg.domain(env);
    let hostname = format!("https://{name}.{domain}");
    let site = match &o.site {
        Some(name) => Some(super::sites::site_by_name(ctl, name).await?),
        None => None,
    };
    let planned = match &o.cloud {
        Some(_) => Server::Cloud(0),
        None => Server::Robot(o.server.clone()),
    };
    let target = super::profiles::resolve(o.profile.as_deref(), site.as_ref(), None)?;
    if !o.dry_run {
        super::profiles::require_registered(ctl, &target).await?;
    }
    let image = image_ref(ctl, &target).await;
    let boot = boot_disk(&planned, o.boot_disk.as_deref(), o.no_boot_disk_data);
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
    let slot_taken_by = slot_holder(
        &ctl.nodes(Some(block.id)).await?,
        block.id,
        o.slot,
        o.replacing.as_deref(),
    );
    let name_taken = ctl.node_by_name(&name).await.is_ok();
    // the server's IP: --ip, else Robot's server list (a read); a Cloud server's once it exists
    let ip = match (&o.ip, &o.cloud) {
        (Some(ip), _) => Some(ip.clone()),
        (None, Some(_)) => None,
        (None, None) => providers::robot_servers(api)
            .await
            .unwrap_or_default()
            .iter()
            .find(|s| s["server_number"] == o.server.parse::<i64>().unwrap_or(-1))
            .and_then(|s| s["server_ip"].as_str().map(String::from)),
    };
    let what = match &o.cloud {
        Some(t) => format!(
            "create a {t} cloud server {} in {} and provision it as {name} in block {} slot {}?",
            o.server, o.location, block.name, o.slot
        ),
        None => format!(
            "provision server #{} as {name} in block {} slot {} (wipes its disks)?",
            o.server, block.name, o.slot
        ),
    };
    let mut a = Action::new(
        "node provision",
        o.dry_run,
        match &o.cloud {
            Some(t) => format!(
                "Create a {t} Hetzner Cloud server {} in {} and provision it as {name} into block {} slot {}",
                o.server, o.location, block.name, o.slot
            ),
            None => format!(
                "Provision Robot server #{} as {name} into block {} slot {} (wipes its disks)",
                o.server, block.name, o.slot
            ),
        },
    );
    a.destructive = true;
    a.costs_money = o.cloud.is_some();
    if let Some(t) = &o.cloud {
        a.steps.push(format!(
            "POST /servers at Hetzner Cloud: {t} named {} in {}",
            o.server, o.location
        ));
    }
    a.steps.push(format!(
        "register node {name} in block {} slot {} (seed, node.toml, sealed block key, admin token in the keychain)",
        block.name, o.slot
    ));
    match &o.cloud {
        Some(_) => {
            a.steps.push(
                "POST /servers/<id>/actions/enable_rescue and /reset: the rescue system".into(),
            );
        }
        None => {
            a.steps.push(format!(
                "POST /boot/{}/rescue and /reset/{}: the rescue system, a hardware reset into it",
                o.server, o.server
            ));
        }
    }
    let boot_text = match &boot {
        Ok(b) if b.data => format!("{} (its rest: the data partition azlin-data0)", b.device),
        Ok(b) => b.device.clone(),
        Err(_) => "(no --boot-disk)".into(),
    };
    a.steps.push(format!(
        "over SSH into the rescue system: write the disk image of {} {} (profile {target}, checked against its signed manifest) to {boot_text}, node.toml and the profile's boot arguments to the ESP, XFS on {}",
        image.image_slug,
        image.version,
        if disks.is_empty() { "nothing else".to_string() } else { disks.join(", ") }
    ));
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
    if !image.found {
        a.warnings
            .push(format!("{}: the run refuses", no_image(&target)));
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
    if ip.is_none() && o.cloud.is_none() {
        a.warnings.push(format!(
            "Robot does not list server #{}: pass --ip, or wait until it is delivered",
            o.server
        ));
    }
    if o.cloud.is_some() {
        a.warnings
            .push("a Cloud server is billed by the hour from its creation".into());
    }
    a.details = json!({
        "block": block.name,
        "slot": o.slot,
        "name": name,
        "hostname": hostname,
        "server": match &o.cloud {
            Some(t) => json!({"provider": "hetzner-cloud", "name": o.server, "type": t, "location": o.location, "ip": ip}),
            None => json!({"provider": "hetzner-robot", "id": o.server, "type": Value::Null, "location": Value::Null, "ip": ip}),
        },
        "site": o.site,
        "profile": target,
        // contract 1 keeps `target` (now the profile) and `image_url` (always null: no URL is handed out)
        "target": target,
        "image_url": Value::Null,
        "image_sha256": image.found.then(|| image.sha256.clone()),
        "image": if image.found { json!({"image_slug": image.image_slug, "version": image.version, "sha256": image.sha256}) } else { Value::Null },
        "boot_disk": boot.as_ref().ok().map(|b| json!({"device": b.device, "data_partition": b.data})),
        "data_disks": disks,
        "tls": {"port": ports.s3, "plain_port": tls.plain_port, "certificate": cert},
        "slot_taken_by": slot_taken_by,
    });
    // N-22: the node's only backup at the one-server stage, from the secrets repo or refused
    let offsite = super::offsite::for_new_node(super::offsite::repo_target(cfg, env), o.no_offsite);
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
    let mut refuses: Vec<String> = Vec::new();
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
    if !image.found {
        refuses.push(no_image(&target));
    }
    if ip.is_none() && o.cloud.is_none() {
        refuses.push(format!(
            "Robot does not list server #{}: pass --ip, or wait until it is delivered",
            o.server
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
    let offsite = offsite.map_err(|e| out::err(out::REFUSED, e))?;
    let boot = boot?;
    if let Some(e) = disks_refused {
        return Err(out::err(out::REFUSED, e));
    }
    check_disks(&boot, &disks)?;
    tls_check.map_err(|e| out::err(out::REFUSED, e))?;
    if !image.found {
        return Err(out::err(out::REFUSED, no_image(&target)));
    }
    let media = super::image::media(ctl, &image.image_slug, &image.version, "disk").await?;
    anyhow::ensure!(confirm(&what, o.yes)?, "cancelled");
    let (server, ip) = resolve_server(
        api,
        &o.server,
        o.cloud.as_deref(),
        &o.location,
        o.ip.clone(),
    )
    .await?;
    if let (Some(t), Server::Cloud(id)) = (&o.cloud, &server) {
        p.did(format!(
            "created the Hetzner Cloud server {} ({t}, id {id}, IP {ip}; billed by the hour until it is deleted)",
            o.server
        ));
    }
    let box_key = ctl.block_key(&block.name)?;
    let net = server_net(api, &server, &ip, o.ipv6.as_deref()).await;
    // Turso Cloud takes only tokens it minted (§4.9); a local sqld the environment's JWT seed
    let platform = super::secrets::turso_platform(cfg, env);
    let local = local_sqld(cfg.turso_url(env).as_deref()) || super::dev::is_dev(env);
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
    if let Server::Robot(_) = &server {
        p.next(finish_provision_command(
            &name, &o.server, &ip, &boot, &disks,
        ));
    }
    toml.net = vec![net];
    toml.tls = tls.clone();
    if let Some(jwt) = &node_token {
        // its end on record, so the upkeep renews it in time
        let now = azinit::util::now();
        let row = azlin_token::upkeep::node_token_row(node.id, &node.box_pubkey, jwt, now)
            .map_err(|e| anyhow::anyhow!(e))?;
        ctl.client.execute_many(&[row]).await?;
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
        .filter_map(|n| n.ipv4)
        .collect();
    toml.firewall = provision_firewall(env, env_cfg.node_firewall_on(), &env_cfg.admin_from, peers)
        .map_err(|e| anyhow::anyhow!(e))?;
    toml.ntp = env_cfg.ntp;
    toml.offsite = super::offsite::complete_for_node(cfg, env, offsite)?;
    // the building the server stands in, from the provider (the failure domain of `block
    // placement`); a provider that does not answer leaves it for `node sync-datacenters`
    let robot = providers::robot_servers(api).await.unwrap_or_default();
    let cloud = providers::cloud_servers(api).await.unwrap_or_default();
    let datacenter = datacenter_of(&robot, &cloud, &ip);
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
    p.did(format!("wrote {} (0600)", toml_path.display()));
    say!(
        "node {} ({name}) registered; node.toml at {}",
        node.id,
        toml_path.display()
    );
    let password = boot_rescue(api, &server, o.ssh_key.as_deref()).await?;
    p.did(format!("booted {server} into the rescue system"));
    let detail = format!("{name}: {server} rescue + reset");
    if let Some(w) = ctl.log_done("ctl", "node-provision", Some(&detail)).await {
        a.warnings.push(w);
    }
    let boot_args = super::profiles::get(&target)?.boot_args;
    flash(
        &ip,
        &media,
        &image.sha256,
        &boot_args,
        &toml_path,
        &boot,
        &disks,
        false,
        &password,
        false,
    )?;
    p.did(format!(
        "wrote the image of profile {target} to {} on {ip} and rebooted",
        boot.device
    ));
    p.next(format!("azctl status {}", block.name));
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
    // the old guess, when Robot does not answer: the first address of the /26 the IP sits in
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

fn wait_ssh(ip: &str, secs: u64) -> anyhow::Result<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    while std::time::Instant::now() < deadline {
        if std::net::TcpStream::connect_timeout(
            &format!("{ip}:22").parse()?,
            std::time::Duration::from_secs(3),
        )
        .is_ok()
        {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_secs(5));
    }
    anyhow::bail!("no SSH on {ip} after {secs} s")
}

/// `node reset <node> [--hard]`: Robot or Cloud reset (software, then hardware) by the node's IP.
pub async fn reset(ctl: &Ctl, api: &Api, node: &str, hard: bool, yes: bool) -> anyhow::Result<()> {
    let n = ctl.node_by_name(node).await?;
    let ip = n
        .ipv4
        .clone()
        .ok_or_else(|| anyhow::anyhow!("{node} has no IPv4 in Turso"))?;
    let server = find_server(api, &ip).await?;
    anyhow::ensure!(
        confirm(
            &format!(
                "{} reset of {node} ({server})?",
                if hard { "hardware" } else { "software" }
            ),
            yes
        )?,
        "cancelled"
    );
    match &server {
        Server::Robot(s) => providers::reset(api, s, hard).await?,
        Server::Cloud(id) => providers::cloud_reset(api, *id, hard).await?,
    }
    ctl.log_done(
        "ctl",
        "node-reset",
        Some(&format!("{node}: {}", if hard { "hw" } else { "sw" })),
    )
    .await;
    say!("reset sent to {node}");
    Ok(())
}

pub async fn rescue(
    ctl: &Ctl,
    api: &Api,
    node: &str,
    ssh_key: Option<&str>,
    yes: bool,
) -> anyhow::Result<()> {
    let n = ctl.node_by_name(node).await?;
    let ip = n
        .ipv4
        .clone()
        .ok_or_else(|| anyhow::anyhow!("{node} has no IPv4 in Turso"))?;
    let server = find_server(api, &ip).await?;
    anyhow::ensure!(confirm(&format!("boot {node} ({server}) into the rescue system? It leaves the block until it boots the image again"), yes)?, "cancelled");
    let pw = boot_rescue(api, &server, ssh_key).await?;
    ctl.log_done("ctl", "node-rescue", Some(node)).await;
    let how = if pw.is_empty() {
        " (your SSH key)".to_string()
    } else {
        format!(" (password {pw})")
    };
    say!("rescue system on {ip}{how}");
    Ok(())
}

/// `node replace <old> <new-server>`: provisions the new server into the old slot, changes the Raft
/// membership (the nodes re-read `nodes` on their next poll and reconfigure), starts the refill; the old
/// server is cancelled only with `--cancel-old`. The plan comes first (the provisioning's, with the
/// old slot counted free) and the old node leaves only when nothing in it refuses; it leaves in one
/// transaction, and a stop after that names the provisioning that finishes the replace.
pub async fn replace(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    api: &Api,
    old: &str,
    new_server: &str,
    boot: Option<String>,
    data_disks: Vec<String>,
    cancel_old: bool,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    let o = ctl.node_by_name(old).await?;
    let block = ctl
        .blocks()
        .await?
        .into_iter()
        .find(|b| b.id == o.block_id)
        .ok_or_else(|| anyhow::anyhow!("block of {old}"))?;
    let boot = boot_disk(&Server::Robot(new_server.into()), boot.as_deref(), false)?;
    let cert = has_cert(ctl, &block).await;
    let new_name = format!("{old}r");
    let opts = |dry_run: bool| ProvisionOpts {
        server: new_server.into(),
        cloud: None,
        location: "fsn1".into(),
        block: block.name.clone(),
        slot: o.slot,
        name: Some(new_name.clone()),
        ip: None,
        ipv6: None,
        data_disks: data_disks.clone(),
        ssh_key: None,
        site: o.site.clone(),
        profile: o.profile.clone(),
        boot_disk: Some(boot.device.clone()),
        no_boot_disk_data: !boot.data,
        // a block without a certificate runs on the plain port: so does the newcomer
        plain_http: !cert,
        // the newcomer keeps the old node's choice: no copy only when the old one had none
        no_offsite: keeps_no_offsite(old),
        dry_run,
        yes: true,
        replacing: Some(old.to_string()),
    };
    // the plan: reads only, the old node still in place
    let planned = provision(cfg, env, ctl, api, opts(true)).await?;
    let refuses = refusals(&planned);
    if dry_run {
        let mut a = replace_plan(planned, old, &block.name, o.slot, new_server, cancel_old);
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
    anyhow::ensure!(confirm(&format!("replace {old} (block {}, slot {}) with server #{new_server}? The new node rebuilds every piece of the slot from its peers", block.name, o.slot), yes)?, "cancelled");
    let mut p = Progress::new();
    // RC32: a live old node is drained first (the balancer stops sending it clients); a dead one
    // does not answer, which is fine
    match super::ops::Ops::new(cfg.clone(), env.to_string()) {
        Ok(ops) => match super::sites::admin_post(&ops, &o, "/admin/drain", json!({})).await {
            Ok(_) => say!("{old}: drained"),
            Err(e) => say!("{old}: not drained ({e:#}); replaced anyway"),
        },
        Err(e) => say!("{old}: not drained ({e:#}); replaced anyway"),
    }
    // the old rows leave together so the slot is free; the nodes' poll turns this into a Raft
    // membership change (old out, new in) once the new row fills the slot again (RC12)
    ctl.client.transaction(&remove_node_stmts(o.id)).await?;
    p.did(format!(
        "removed {old} from block {} slot {} (the peers drop it from Raft on their next poll)",
        block.name, o.slot
    ));
    // M11: the old node keeps the block's box key; the block gets a new one before the newcomer
    let r = p.check(ctl.block_rekey(&block).await)?;
    p.did(format!(
        "block {}: a new box key, sealed to its {} node(s), its secrets sealed again",
        block.name, r.nodes
    ));
    p.next(finish_replace_command(
        new_server,
        &block.name,
        o.slot,
        &new_name,
        &boot,
        &data_disks,
        !cert,
    ));
    let r = provision_steps(cfg, env, ctl, api, opts(false), &mut p).await;
    let provisioned = p.check(r)?;
    let mut cancelled = false;
    if cancel_old {
        if let Some(old_ip) = o.ipv4.as_deref() {
            let r = cancel_by_ip(api, old_ip, yes).await;
            p.check(r)?;
            cancelled = true;
        }
    }
    let detail = format!("{old} -> {new_name} (server {new_server})");
    let logged = ctl.log_done("ctl", "node-replace", Some(&detail)).await;
    let result = json!({
        "removed": old,
        "node": new_name,
        "provision": provisioned.result.clone(),
        "old_server_cancelled": cancelled,
    });
    let mut a = replace_plan(
        provisioned,
        old,
        &block.name,
        o.slot,
        new_server,
        cancel_old,
    );
    a.warnings.extend(logged);
    a.finish(result);
    Ok(a)
}

/// The datacenter of the server at `ip`: Robot's `dc` (`FSN1-DC14`), a Cloud server's datacenter
/// name (`hel1-dc2`); `None` for an address that is no server of ours.
pub fn datacenter_of(robot: &[Value], cloud: &[Value], ip: &str) -> Option<String> {
    let robot_dc = robot
        .iter()
        .find(|s| s["server_ip"].as_str() == Some(ip))
        .and_then(|s| s["dc"].as_str());
    let cloud_dc = || {
        cloud
            .iter()
            .find(|s| s["public_net"]["ipv4"]["ip"].as_str() == Some(ip))
            .and_then(|s| s["datacenter"]["name"].as_str())
    };
    robot_dc
        .or_else(cloud_dc)
        .filter(|d| !d.is_empty())
        .map(String::from)
}

/// `node sync-datacenters`: every node's datacenter from the providers' server lists, by its IPv4.
/// Returns `(node, old, new)` for every node whose datacenter changes.
pub async fn sync_datacenters(
    ctl: &Ctl,
    api: &Api,
    dry_run: bool,
) -> anyhow::Result<Vec<(String, Option<String>, Option<String>)>> {
    let robot = providers::robot_servers(api).await?;
    let cloud = providers::cloud_servers(api).await.unwrap_or_default();
    let mut changed = Vec::new();
    for n in ctl.nodes(None).await? {
        let Some(ip) = n.ipv4.as_deref() else {
            continue;
        };
        let Some(dc) = datacenter_of(&robot, &cloud, ip) else {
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

/// The production placement (DECISIONS-2026-10-10): 4+2 over 3 datacenters, 2 pieces each.
pub const PRODUCTION_LAYOUT: &str = "4+2 over 3 datacenters, 2 pieces each (FSN / NBG / HEL)";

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
    pub survives_datacenter_loss: bool,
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

/// `block placement <block>`: the placement and the loud warnings (wrong layout, unknown
/// datacenters, too many pieces in one).
pub fn placement_doc(p: &azlin_proto::control::Placement, trial: bool) -> BlockPlacement {
    let mut warnings = Vec::new();
    if !p.survives_datacenter_loss {
        warnings.push(format!(
            "block {} does NOT survive the loss of one datacenter: {}",
            p.block, p.verdict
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
        verdict: p.verdict.clone(),
        production_rule: PRODUCTION_LAYOUT.to_string(),
        follows_production_rule: production,
        warnings,
    }
}

/// The text of `block placement`.
pub fn placement_text(p: &azlin_proto::control::Placement, warnings: &[String]) -> String {
    let mut t = format!(
        "block {} ({}+{}): one piece of every chunk per slot\n",
        p.block, p.k, p.m
    );
    for s in &p.slots {
        t.push_str(&format!(
            "  slot {:<2} {:<10} site {:<10} datacenter {}\n",
            s.slot,
            s.node.as_deref().unwrap_or("(no node)"),
            s.site.as_deref().unwrap_or("?"),
            s.datacenter.as_deref().unwrap_or("UNKNOWN")
        ));
    }
    t.push_str("pieces per datacenter:\n");
    for (d, c) in &p.per_datacenter {
        t.push_str(&format!("  {d:<24} {c}\n"));
    }
    t.push_str(&format!(
        "survives the loss of one datacenter: {}\n  {}\n",
        if p.survives_datacenter_loss {
            "yes"
        } else {
            "NO"
        },
        p.verdict
    ));
    for w in warnings {
        t.push_str(&format!("WARNING: {w}\n"));
    }
    t
}

/// `bucket move <bucket> --finish` with the node admin tokens at hand (RC31): the old block's leader
/// purges its moved-away copy through Raft (`/admin/purge-moved`; tombstones under the retention would
/// stay for ever on a block that stops loading the row), then [`bucket_move`]'s finish deletes what
/// is left through S3 and removes the knob.
pub async fn bucket_move_finish(
    ops: &super::ops::Ops,
    bucket: &str,
    yes: bool,
) -> anyhow::Result<()> {
    let ctl = &ops.ctl;
    let knob = format!("bucket_move:{bucket}");
    let pending = ctl
        .rows("select value from node_config where key = ?", args![knob])
        .await?
        .first()
        .and_then(|r| r.get("value"))
        .and_then(|v| azlin_proto::control::parse_bucket_move(v));
    let row = ctl
        .buckets(None)
        .await?
        .into_iter()
        .find(|x| x.name == bucket)
        .ok_or_else(|| anyhow::anyhow!("no bucket {bucket}"))?;
    let old_block = match pending {
        Some((old, _, _)) if old != row.block_id => old,
        _ => anyhow::bail!("no finished move of {bucket} to clean up"),
    };
    let mut last = String::from("no node of the old block");
    let mut purged = None;
    for n in ctl.nodes(Some(old_block)).await? {
        let body = json!({ "bucket": bucket, "early": yes });
        match super::sites::admin_post(ops, &n, "/admin/purge-moved", body).await {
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
    bucket_move(ctl, bucket, "", true, yes).await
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
    Copy,
    Delete,
}

/// What a copy pass does with one key (RC4): `src` / `dst` = the key in each block's listing,
/// `since` = the source's time when the previous pass began (`None` on the first pass). Before the
/// switch only the mover writes to the destination, so it follows the source: a key the source
/// lost is deleted there.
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
            Some(t) if s.last_modified >= t => Some(MoveStep::Copy),
            Some(_) => None,
            None if s.etag == d.etag => None,
            None => Some(MoveStep::Copy),
        },
    }
}

/// The headers a moved object keeps (RC4): its content type (returned apart), and
/// `x-amz-meta-*`, `cache-control`, `content-disposition`, `content-encoding` as extra `PUT`
/// headers, lower case.
pub fn copied_headers(got: &[(String, String)]) -> (String, Vec<(String, String)>) {
    let mut ct = String::new();
    let mut extra = Vec::new();
    for (k, v) in got {
        let k = k.to_ascii_lowercase();
        if k == "content-type" {
            ct = v.clone();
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
/// nodes (2 s in the dev environment, 10 s elsewhere), so every node refuses writes, plus the time
/// a write that began before may take to commit.
pub fn freeze_secs(env: &str) -> u64 {
    if super::dev::is_dev(env) {
        6
    } else {
        30
    }
}

/// Objects up to this size are copied in one request; bigger ones as a multipart of such parts
/// (the mover's memory).
const MOVE_PART: u64 = 64 * 1024 * 1024;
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
    /// Gone from the source (or changed) while copied: the next pass looks again.
    skipped: u64,
    /// After the switch: the destination already held a newer write (kept).
    conflicts: u64,
}

enum Copied {
    Bytes(u64),
    /// Deleted on the destination (the source no longer has it).
    Deleted,
    /// Deleted or overwritten on the source meanwhile.
    Changed,
    /// The destination refused a conditional write: it holds a newer one.
    Conflict,
}

fn snippet(b: &[u8]) -> String {
    String::from_utf8_lossy(b).chars().take(200).collect()
}

/// Copies one object from `src` to `dst` with its headers; `cond` are the destination's
/// conditions (`If-None-Match: *` / `If-Match`), empty before the switch. Memory: one part.
async fn copy_object(
    http: &reqwest::Client,
    src: &S3Client,
    dst: &S3Client,
    o: &Listed,
    cond: Vec<(String, String)>,
) -> anyhow::Result<Copied> {
    use super::testing::{header, send};
    let now = azinit::util::now;
    if o.size <= MOVE_PART {
        let (st, h, data) = send(http, src.get_object(now(), &o.key, None, vec![])).await?;
        if st == 404 {
            return Ok(Copied::Changed);
        }
        anyhow::ensure!(
            st == 200,
            "{}: GET on the source answered {st}: {}",
            o.key,
            snippet(&data)
        );
        let (ct, mut extra) = copied_headers(&h);
        if data.is_empty() && !ct.is_empty() {
            extra.push(("content-type".into(), ct.clone()));
        }
        extra.extend(cond);
        let len = data.len() as u64;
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
        return Ok(Copied::Bytes(len));
    }
    // a big object: its headers, then 64 MiB ranges of this one version (If-Match) as parts
    let (hst, h, _) = send(http, src.head_object(now(), &o.key)).await?;
    if hst == 404 {
        return Ok(Copied::Changed);
    }
    anyhow::ensure!(hst == 200, "{}: HEAD on the source answered {hst}", o.key);
    let version = header(&h, "etag").unwrap_or("").to_string();
    let (ct, mut extra) = copied_headers(&h);
    if !ct.is_empty() {
        extra.push(("content-type".into(), ct));
    }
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
    let parts: anyhow::Result<Option<Vec<(u32, String)>>> = async {
        let mut parts = Vec::new();
        let (mut off, mut n) = (0u64, 1u32);
        while off < o.size {
            let end = (off + MOVE_PART).min(o.size) - 1;
            let same = vec![("if-match".to_string(), version.clone())];
            let get = src.get_object(now(), &o.key, Some((off, Some(end))), same);
            let (gst, _, data) = send(http, get).await?;
            if gst == 404 || gst == 412 {
                return Ok(None);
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
            off = end + 1;
            n += 1;
        }
        Ok(Some(parts))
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
        Ok(Some(parts)) => {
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
            Ok(Copied::Bytes(o.size))
        }
        Ok(None) => {
            abort("a change on the source").await;
            Ok(Copied::Changed)
        }
        Err(e) => {
            abort("an error").await;
            Err(e)
        }
    }
}

/// One merge of both listings (key order on both sides). Before the switch (`sweep` none) the
/// destination follows the source per [`move_step`]. After it, `sweep` = (the freeze on the
/// source's clock, the switch on the destination's): only writes the source committed after the
/// freeze are carried over, and only over the mover's own copy (`If-Match`) or where the
/// destination has nothing (`If-None-Match: *`); a client's write on the destination always stays,
/// nothing is deleted.
async fn copy_pass(
    http: &reqwest::Client,
    src: &S3Client,
    dst: &S3Client,
    since: Option<i64>,
    sweep: Option<(i64, i64)>,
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
                Some((frozen, switched)) => match (&s, &d) {
                    (Some(x), None) if x.last_modified >= frozen => Some((
                        MoveStep::Copy,
                        vec![("if-none-match".to_string(), "*".to_string())],
                    )),
                    (Some(x), Some(y))
                        if x.last_modified >= frozen && y.last_modified < switched =>
                    {
                        Some((
                            MoveStep::Copy,
                            vec![("if-match".to_string(), format!("\"{}\"", y.etag))],
                        ))
                    }
                    _ => None,
                },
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
            let work = std::mem::take(&mut batch);
            let results = futures::stream::iter(work)
                .map(|(st, o, cond)| async move {
                    match st {
                        MoveStep::Copy => copy_object(http, src, dst, &o, cond).await,
                        MoveStep::Delete => {
                            let req = dst.delete_object(azinit::util::now(), &o.key);
                            let (code, _, body) = super::testing::send(http, req).await?;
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
    block: &Block,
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
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

/// `bucket move <bucket> --to b3` (§7.10, §7.14, RC4). The source stays authoritative while copy
/// passes fill the destination (its nodes take the incoming bucket from the signed knob
/// `bucket_move:<b>` = `<src>:<time>:<dst>`); then a short write freeze on the source (`read_only`
/// for [`freeze_secs`]), the final pass, the switch (`block_id`, the flag restored), and a sweep
/// for writes the source committed late (conditional: never over a newer write). Clients learn
/// the new endpoint at their next refresh; the old block serves reads for 7 days and answers
/// writes with `PermanentRedirect`; `--finish` deletes the old copy. A failure before the switch
/// leaves the source as it was and deletes the partial copy.
pub async fn bucket_move(
    ctl: &Ctl,
    bucket: &str,
    to: &str,
    finish: bool,
    yes: bool,
) -> anyhow::Result<()> {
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
    let pending = ctl
        .rows(
            "select value from node_config where key = ?",
            args![knob.clone()],
        )
        .await?
        .first()
        .and_then(|r| r.get("value"))
        .and_then(|v| azlin_proto::control::parse_bucket_move(v));
    if finish {
        // the old copy, 7 days after the switch
        let (old_block_id, moved_at) = match pending {
            Some((old, at, _)) if old != b.block_id => (old, at),
            _ => anyhow::bail!("no finished move of {bucket} to clean up"),
        };
        anyhow::ensure!(
            now() - moved_at >= 7 * 86_400 || yes,
            "the old copy is kept for 7 days (moved {} ago); --yes to delete it now",
            azinit::util::human_secs(now() - moved_at)
        );
        let old = blocks
            .iter()
            .find(|x| x.id == old_block_id)
            .ok_or_else(|| anyhow::anyhow!("old block"))?;
        let c = move_client(ctl, &master, old, bucket);
        let n = delete_all(&http, &c, now).await?;
        ctl.client
            .execute("delete from node_config where key = ?", args![knob])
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
        return Ok(());
    }
    let dst = blocks
        .iter()
        .find(|x| x.name == to)
        .ok_or_else(|| anyhow::anyhow!("no block {to}"))?
        .clone();
    anyhow::ensure!(src.id != dst.id, "{bucket} is already on {to}");
    // one knob per bucket: a move in progress may be resumed, a finished one's old copy must be
    // finished first, unless the bucket moves back onto it (the copy passes bring it up to date)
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
    anyhow::ensure!(confirm(&format!("move {bucket} from {} to {}? Writes pause for about {} s at the switch; clients switch at their next credential refresh (within 12 h)", src.name, dst.name, freeze_secs(&ctl.env)), yes)?, "cancelled");
    let sc = move_client(ctl, &master, &src, bucket);
    let dc = move_client(ctl, &master, &dst, bucket);
    // 1. the destination takes the bucket for the mover only (its nodes read the signed knob)
    let started = now();
    ctl.node_config_set(
        &knob,
        &azlin_proto::control::bucket_move_value(src.id, started, dst.id),
    )
    .await?;
    let orig_read_only = b.read_only;
    let orig_reason = b.read_only_reason;
    let mut frozen = false;
    let result: anyhow::Result<(PassStats, i64, i64)> = async {
        wait_incoming(&http, &dc, 120).await?;
        // 2. passes while the source takes writes
        let mut total = PassStats::default();
        let mut since: Option<i64> = None;
        for pass in 1..=MOVE_MAX_PASSES {
            let began = server_time(&http, &sc).await;
            let p = copy_pass(&http, &sc, &dc, since, None).await?;
            say!(
                "  pass {pass}: {} copied ({}), {} deleted, {} changed meanwhile",
                p.copied,
                azinit::util::human_bytes(p.bytes),
                p.deleted,
                p.skipped
            );
            total.copied += p.copied;
            total.bytes += p.bytes;
            total.deleted += p.deleted;
            since = Some(began);
            if p.copied + p.deleted + p.skipped <= MOVE_SMALL_DELTA {
                break;
            }
        }
        // 3. the freeze: every source node refuses writes, the last pass catches up exactly
        ctl.bucket_change(bucket, |x| {
            x.set_read_only(Some(azlin_proto::control::ReadOnlyWhy::Operator))
        })
        .await?;
        frozen = true;
        let freeze_at = server_time(&http, &sc).await;
        tokio::time::sleep(std::time::Duration::from_secs(freeze_secs(&ctl.env))).await;
        let p = copy_pass(&http, &sc, &dc, since, None).await?;
        say!(
            "  final pass (writes paused): {} copied, {} deleted",
            p.copied,
            p.deleted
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
            // nothing switched: the source stays as it was, the partial copy goes
            if frozen {
                if let Err(u) = ctl
                    .bucket_change(bucket, |x| {
                        x.read_only = orig_read_only;
                        x.read_only_reason = orig_reason;
                    })
                    .await
                {
                    say!("  could not end the write pause of {bucket}: {u:#} (bucket set {bucket} --read-only false)");
                }
            }
            match delete_all(&http, &dc, now).await {
                Ok(n) => say!("  deleted the partial copy on {} ({n} objects)", dst.name),
                Err(d) => say!("  the partial copy on {} stays: {d:#}", dst.name),
            }
            if let Err(k) = ctl
                .client
                .execute("delete from node_config where key = ?", args![knob.clone()])
                .await
            {
                say!("  the knob {knob} stays: {k}");
            }
            let detail = format!("{bucket}: {} -> {}: {e:#}", src.name, dst.name);
            if let Some(w) = ctl
                .log_done("ctl", "bucket-move-failed", Some(&detail))
                .await
            {
                say!("  {w}");
            }
            return Err(e.context(format!(
                "bucket move {bucket}: nothing switched, {} is unchanged",
                src.name
            )));
        }
    };
    // 4. the switch: the row names the destination, writable as before; the drive follows
    // (AZLINSEC17 F30); the knob's time becomes the switch (the 7 days count from here)
    let dst_id = dst.id;
    ctl.bucket_change(bucket, |x| {
        x.block_id = dst_id;
        x.read_only = orig_read_only;
        x.read_only_reason = orig_reason;
    })
    .await?;
    let drive = "update drives set block_id = ? where bucket = ?";
    ctl.client.execute(drive, args![dst.id, bucket]).await?;
    let switched = now();
    let switched_dst = server_time(&http, &dc).await;
    ctl.node_config_set(
        &knob,
        &azlin_proto::control::bucket_move_value(src.id, switched, dst.id),
    )
    .await?;
    // 5. writes the source committed after the freeze began (they started before it)
    tokio::time::sleep(std::time::Duration::from_secs(freeze_secs(&ctl.env))).await;
    match copy_pass(&http, &sc, &dc, None, Some((freeze_at, switched_dst))).await {
        Ok(p) => {
            total.copied += p.copied;
            total.bytes += p.bytes;
            if p.copied + p.conflicts > 0 {
                say!(
                    "  after the switch: {} late write(s) carried over, {} kept as the newer write on {}",
                    p.copied,
                    p.conflicts,
                    dst.name
                );
            }
        }
        Err(e) => say!("  the sweep for late writes failed: {e:#}; writes the old block took in the last seconds before the switch may be missing on {}", dst.name),
    }
    let detail = format!(
        "{bucket}: {} -> {} ({} objects, {}; {} deleted on the way; {} s since the start)",
        src.name,
        dst.name,
        total.copied,
        azinit::util::human_bytes(total.bytes),
        total.deleted,
        switched - started
    );
    if let Some(w) = ctl.log_done("ctl", "bucket-move", Some(&detail)).await {
        say!("  {w}");
    }
    say!("moved {bucket}: {} objects ({}) copied to {}; the old copy stays 7 days (`azctl bucket move {bucket} --to {} --finish`)", total.copied, azinit::util::human_bytes(total.bytes), dst.name, dst.name);
    Ok(())
}

async fn delete_all(http: &reqwest::Client, c: &S3Client, now: fn() -> i64) -> anyhow::Result<u64> {
    let mut n = 0;
    loop {
        let (st, _, body) =
            super::testing::send(http, c.list_v2(now(), "", None, 1000, None, None)).await?;
        anyhow::ensure!(st == 200, "list: {st}");
        let page = azlin_proto::s3req::parse_list_v2(&String::from_utf8_lossy(&body));
        if page.contents.is_empty() {
            return Ok(n);
        }
        let keys: Vec<String> = page.contents.iter().map(|o| o.key.clone()).collect();
        let (dst, _, _) = super::testing::send(http, c.delete_objects(now(), &keys)).await?;
        anyhow::ensure!(dst == 200, "delete: {dst}");
        n += keys.len() as u64;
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
    // an empty admin_from opens the admin port to everyone in a dev build, to nobody in a release
    // build (which also keeps the firewall on, OD6): never written outside the local stack
    if admin_from.is_empty() && (enabled || !super::dev::is_dev(env)) {
        return Err(format!(
            "no envs.{env}.admin_from: a node's admin port is open only to the operator's ranges, \
             and a release build keeps its firewall on. Name where the operator works from \
             (`azctl config set envs.{env}.admin_from <cidr>`)"
        ));
    }
    Ok(azlin_proto::node_toml::Firewall {
        enabled,
        admin_from: admin_from.to_vec(),
        peers,
    })
}

#[cfg(test)]
mod move_tests {
    use super::*;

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
        };
        flash(
            "203.0.113.10",
            Path::new("/cache/generic-x86-v1.img.zst"),
            &"ab".repeat(32),
            "",
            Path::new("/cache/node.toml"),
            &boot,
            &["/dev/sdb".to_string()],
            false,
            "",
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

    #[test]
    fn a_server_s_datacenter_comes_from_the_provider_by_its_address() {
        let robot = vec![
            json!({"server_ip": "203.0.113.10", "dc": "FSN1-DC14"}),
            json!({"server_ip": "203.0.113.11", "dc": "NBG1-DC3"}),
        ];
        let cloud = vec![
            json!({"public_net": {"ipv4": {"ip": "198.51.100.7"}}, "datacenter": {"name": "hel1-dc2"}}),
        ];
        let dc = |ip| datacenter_of(&robot, &cloud, ip);
        assert_eq!(dc("203.0.113.11").as_deref(), Some("NBG1-DC3"));
        assert_eq!(dc("198.51.100.7").as_deref(), Some("hel1-dc2"));
        assert_eq!(dc("192.0.2.1"), None, "not a server of ours");
        let empty = vec![json!({"server_ip": "203.0.113.12", "dc": ""})];
        assert_eq!(datacenter_of(&empty, &[], "203.0.113.12"), None);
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
        // the first pass: everything the destination does not hold the same
        assert_eq!(move_step(Some(&s), None, None), Some(MoveStep::Copy));
        let same = obj("k", "e1", 50);
        assert_eq!(
            move_step(Some(&s), Some(&same), None),
            None,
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
        assert_eq!(move_step(Some(&s), None, Some(500)), Some(MoveStep::Copy));
        // deleted on the source while the copy ran
        assert_eq!(
            move_step(None, Some(&other), Some(500)),
            Some(MoveStep::Delete)
        );
        assert_eq!(move_step(None, None, Some(500)), None);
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

    #[test]
    fn the_write_freeze_outlasts_two_control_polls() {
        assert!(freeze_secs("dev") > 2 * 2, "dev nodes poll every 2 s");
        assert!(freeze_secs("live") >= 2 * 10 + 5, "a node polls every 10 s");
    }
}
