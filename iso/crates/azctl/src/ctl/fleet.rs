//! Fleet operations that combine Turso with the providers (§7.3, §7.4, §7.9, §7.10): `node provision`,
//! `node reset`, `node rescue`, `node replace`, `bucket move`.

use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::process::Command;

use azlin_proto::args;
use azlin_proto::control::{Block, Node};
use azlin_proto::hrana::Stmt;
use azlin_proto::node_toml::{Dev, Ports, Tls};
use azlin_proto::s3req::S3Client;
use serde_json::{json, Value};

use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::out::{self, Action, Progress};
use super::providers::{self, Api};
use super::secrets;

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
    pub image_url: Option<String>,
    pub data_disks: Vec<String>,
    pub ssh_key: Option<String>,
    /// §7.14: the site the server stands at (its `target` is the default image) and an explicit image.
    pub site: Option<String>,
    pub target: Option<String>,
    /// `--boot-disk`: required for a Robot server (§7.5; never a silent `/dev/sda`).
    pub boot_disk: Option<String>,
    /// `--no-boot-disk-data`: the boot disk holds only the image.
    pub no_boot_disk_data: bool,
    /// `--image-sha256`: the hash of an `--image-url` (a release row brings its own).
    pub image_sha256: Option<String>,
    /// `--plain-http`: plain HTTP on 9000 until the block's certificate is loaded (D13 fallback).
    pub plain_http: bool,
    pub dry_run: bool,
    pub yes: bool,
    /// `node replace`: the node whose slot this one takes (its slot counts as free in the plan).
    pub replacing: Option<String>,
}

/// The disk the image goes to (§7.5), and whether the rest of it becomes the data partition
/// `azlin-data0`: an SX65-2 has four 16 TB HDDs and no NVMe, so its boot disk is one of them.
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
                     rescue`, then `lsblk` there: an SX65-2's disks are /dev/sda..sdd, all HDDs; \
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

/// The data disks unless `--data-disk` names them: a Robot server's four SATA disks except the
/// boot disk, a Cloud server's `/dev/sdb`.
pub fn default_data_disks(server: &Server, boot: &BootDisk) -> Vec<String> {
    let all: &[&str] = match server {
        Server::Robot(_) => &["/dev/sda", "/dev/sdb", "/dev/sdc", "/dev/sdd"],
        Server::Cloud(_) => &["/dev/sdb"],
    };
    all.iter()
        .filter(|d| **d != boot.device)
        .map(|d| d.to_string())
        .collect()
}

/// The boot disk must not be a data disk too (the script would format what it just wrote).
pub fn check_disks(boot: &BootDisk, data: &[String]) -> anyhow::Result<()> {
    if data.iter().any(|d| *d == boot.device) {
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
pub fn script_env(boot: &BootDisk, keep_data: bool, image_sha256: Option<&str>) -> String {
    format!(
        "BOOT_DISK={} BOOT_DATA={} KEEP_DATA={} IMAGE_SHA256={}",
        sh_quote(&boot.device),
        u8::from(boot.data),
        u8::from(keep_data),
        sh_quote(image_sha256.unwrap_or(""))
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

/// Where a release row's image lives, so `node provision` can hand the rescue system a URL it can
/// fetch: the releases bucket of a block (anonymous reads), R2 (presigned), or anywhere else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSource {
    Block,
    R2,
    Other,
}

pub fn image_source(
    url: &str,
    block_endpoints: &[String],
    r2_endpoint: Option<&str>,
) -> ImageSource {
    let under = |base: &str| {
        let base = base.trim_end_matches('/');
        !base.is_empty() && url.starts_with(&format!("{base}/"))
    };
    if block_endpoints.iter().any(|b| under(b)) {
        ImageSource::Block
    } else if r2_endpoint.is_some_and(under) {
        ImageSource::R2
    } else {
        ImageSource::Other
    }
}

/// The image a server gets: its URL and the SHA-256 the script checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRef {
    pub url: String,
    pub sha256: Option<String>,
    /// Whether a release row named it (else `--image-url`, or a guess the plan warns about).
    pub published: bool,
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
    let http = azinit::util::http::Reqwest::new(std::time::Duration::from_secs(30));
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
    let http = azinit::util::http::Reqwest::new(std::time::Duration::from_secs(30));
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

pub fn image_for(server: &Server) -> &'static str {
    match server {
        Server::Robot(_) => "sx65",
        Server::Cloud(_) => "cloud-x86",
    }
}

/// The newest published image of `target`: the release row `<target>.img` that `release publish`
/// writes (its URL and SHA-256), else `--image-url` (with `--image-sha256` when known). Without
/// either, a guess at the first block's releases bucket that the plan warns about.
pub async fn image_ref(
    ctl: &Ctl,
    block: &Block,
    target: &str,
    explicit: Option<String>,
    explicit_sha256: Option<String>,
) -> ImageRef {
    if let Some(url) = explicit {
        return ImageRef {
            url,
            sha256: explicit_sha256,
            published: false,
        };
    }
    let row = ctl
        .rows(
            "select url, sha256 from releases where target = ? order by created_at desc limit 1",
            args![format!("{target}.img")],
        )
        .await
        .ok()
        .and_then(|r| r.into_iter().next());
    match row.and_then(|r| Some((r.get("url")?.clone(), r.get("sha256").cloned()))) {
        Some((url, sha256)) => ImageRef {
            url,
            sha256,
            published: true,
        },
        None => ImageRef {
            url: format!("{}/azlin-releases/current/{target}.img.zst", block.endpoint),
            sha256: explicit_sha256,
            published: false,
        },
    }
}

/// A URL the rescue system can fetch for `image`: a block's releases bucket and other URLs as they
/// are, an R2 URL presigned for an hour with the secrets repo's R2 keys.
pub async fn fetchable(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    image: &ImageRef,
) -> anyhow::Result<String> {
    let blocks: Vec<String> = ctl
        .blocks()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|b| b.endpoint)
        .collect();
    let r2 = secrets::provider(cfg, env, "release", "r2_endpoint");
    match image_source(&image.url, &blocks, r2.as_deref()) {
        ImageSource::Block | ImageSource::Other => Ok(image.url.clone()),
        ImageSource::R2 => {
            let endpoint = r2.unwrap_or_default();
            let ak = secrets::provider(cfg, env, "release", "r2_access_key");
            let sk = secrets::provider(cfg, env, "release", "r2_secret_key");
            let (Some(ak), Some(sk)) = (ak, sk) else {
                anyhow::bail!("{} is on R2: {env}/release.r2_access_key and r2_secret_key are needed to presign it", image.url)
            };
            let rest = image.url[endpoint.trim_end_matches('/').len()..].trim_start_matches('/');
            let (bucket, key) = rest
                .split_once('/')
                .ok_or_else(|| anyhow::anyhow!("{}: no bucket/key", image.url))?;
            let client = S3Client::with_static_keys(&endpoint, bucket, &ak, &sk);
            Ok(client.presign_get(azinit::util::now(), key, 3600))
        }
    }
}

/// Runs `image/provision-rescue.sh` on the rescue system: the image onto `boot` (checked against
/// its SHA-256), node.toml into the ESP, XFS on the boot disk's data partition and the data disks
/// (kept when `keep_data` and they already carry `azlin-data*` labels). SSH trusts the rescue
/// system's host key on first sight and holds the run to it (a known_hosts file per run).
pub fn flash(
    ip: &str,
    image_url: &str,
    image_sha256: Option<&str>,
    toml_path: &Path,
    boot: &BootDisk,
    disks: &[String],
    keep_data: bool,
    password: &str,
    dry_run: bool,
) -> anyhow::Result<()> {
    check_disks(boot, disks)?;
    let script = super::build::iso_dir()?
        .join("image")
        .join("provision-rescue.sh");
    let quoted: Vec<String> = disks.iter().map(|d| sh_quote(d)).collect();
    let remote = format!(
        "{} bash -s -- {} /tmp/node.toml {}",
        script_env(boot, keep_data, image_sha256),
        sh_quote(image_url),
        quoted.join(" ")
    );
    if dry_run {
        say!(
            "[dry-run] wait for the rescue system (password {}), then:\n  scp {} root@{ip}:/tmp/node.toml\n  ssh root@{ip} \"{remote}\" < {}",
            if password.is_empty() { "<one-time>" } else { "<set>" },
            toml_path.display(),
            script.display()
        );
        return Ok(());
    }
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
    let st = Command::new("scp")
        .args(&opts)
        .arg(toml_path)
        .arg(format!("root@{ip}:/tmp/node.toml"))
        .status()?;
    anyhow::ensure!(st.success(), "scp node.toml failed");
    let st = Command::new("ssh")
        .args(&opts)
        .arg(format!("root@{ip}"))
        .arg(&remote)
        .stdin(std::fs::File::open(&script)?)
        .status()?;
    let _ = std::fs::remove_file(&known);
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

/// The old node's rows, removed together (`node replace`): its sealed block key first.
pub fn remove_node_stmts(node_id: i64) -> Vec<Stmt> {
    vec![
        Stmt::new("delete from block_keys where node_id = ?", args![node_id]),
        Stmt::new("delete from nodes where id = ?", args![node_id]),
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
    plain_http: bool,
) -> String {
    let mut c = format!(
        "azctl node provision {server} --block {block} --slot {slot} --name {name} --boot-disk {}",
        boot.device
    );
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
    let target = o
        .target
        .clone()
        .or_else(|| site.as_ref().map(|s| s.target.clone()))
        .unwrap_or_else(|| image_for(&planned).to_string());
    let image = image_ref(
        ctl,
        &block,
        &target,
        o.image_url.clone(),
        o.image_sha256.clone(),
    )
    .await;
    let boot = boot_disk(&planned, o.boot_disk.as_deref(), o.no_boot_disk_data);
    let disks = match (&boot, o.data_disks.is_empty()) {
        (_, false) => o.data_disks.clone(),
        (Ok(b), true) => default_data_disks(&planned, b),
        (Err(_), true) => Vec::new(),
    };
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
        "over SSH into the rescue system: write the {target} image ({}) to {boot_text}, node.toml to the ESP, XFS on {}",
        image.url,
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
    if !image.published {
        a.warnings.push(format!(
            "no published {target}.img release row: `azctl release publish <tag>` first, or --image-url (with --image-sha256)"
        ));
    } else if image.sha256.is_none() {
        a.warnings
            .push("the image is not checked: no SHA-256 (--image-sha256)".into());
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
        "target": target,
        "image_url": image.url,
        "image_sha256": image.sha256,
        "boot_disk": boot.as_ref().ok().map(|b| json!({"device": b.device, "data_partition": b.data})),
        "data_disks": disks,
        "tls": {"port": ports.s3, "plain_port": tls.plain_port, "certificate": cert},
        "slot_taken_by": slot_taken_by,
    });
    // what makes the run refuse, known before anything changes (`node replace` reads it)
    let mut refuses: Vec<String> = Vec::new();
    if let Some(n) = &slot_taken_by {
        refuses.push(format!("slot {} of {} is taken by {n}", o.slot, block.name));
    }
    if name_taken {
        refuses.push(format!("a node named {name} exists already"));
    }
    if let Err(e) = &boot {
        refuses.push(e.to_string());
    }
    if let (Ok(b), false) = (&boot, disks.is_empty()) {
        if let Err(e) = check_disks(b, &disks) {
            refuses.push(e.to_string());
        }
    }
    if let Err(e) = &tls_check {
        refuses.push(e.clone());
    }
    if !image.published && o.image_url.is_none() {
        refuses.push(format!(
            "no published {target}.img: `azctl release publish <tag>`, or --image-url"
        ));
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
    let boot = boot?;
    check_disks(&boot, &disks)?;
    tls_check.map_err(|e| out::err(out::REFUSED, e))?;
    if !image.published && o.image_url.is_none() {
        return Err(out::err(
            out::REFUSED,
            format!("no published {target}.img: `azctl release publish <tag>`, or --image-url"),
        ));
    }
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
    // the node firewall (NETOPS17): opt-in per environment; the admin port open to admin_from,
    // the cluster port to the block's other nodes until s3d's first poll names them
    let peers = ctl
        .nodes(Some(block.id))
        .await?
        .into_iter()
        .filter(|n| n.id != node.id)
        .filter_map(|n| n.ipv4)
        .collect();
    toml.firewall = azlin_proto::node_toml::Firewall {
        enabled: env_cfg.node_firewall,
        admin_from: env_cfg.admin_from.clone(),
        peers,
    };
    toml.ntp = env_cfg.ntp;
    // signed (AZLINSEC17 fix 5)
    ctl.node_change(node.id, |row| {
        row.site = o.site.clone();
        row.target = Some(target.clone());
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
    let url = fetchable(cfg, env, ctl, &image).await?;
    let sha = image.sha256.as_deref();
    flash(
        &ip, &url, sha, &toml_path, &boot, &disks, false, &password, false,
    )?;
    p.did(format!(
        "wrote the {target} image to {} on {ip} and rebooted",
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
        image_url: None,
        data_disks: vec![],
        ssh_key: None,
        site: o.site.clone(),
        target: o.target.clone(),
        boot_disk: Some(boot.device.clone()),
        no_boot_disk_data: !boot.data,
        image_sha256: None,
        // a block without a certificate runs on the plain port: so does the newcomer
        plain_http: !cert,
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
    // the old rows leave together so the slot is free; the nodes' poll turns this into a Raft
    // membership change (old out, new in)
    ctl.client.transaction(&remove_node_stmts(o.id)).await?;
    p.did(format!(
        "removed {old} from block {} slot {} (the peers drop it from Raft on their next poll)",
        block.name, o.slot
    ));
    p.next(finish_replace_command(
        new_server,
        &block.name,
        o.slot,
        &new_name,
        &boot,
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

/// `bucket move <bucket> --to b3` (§7.10): copy the objects in the background, switch `block_id`,
/// let clients learn the new endpoint at their next refresh (the old block answers
/// `PermanentRedirect`), delete the old copy after 7 days (`bucket move --finish`).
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
    let dst = blocks
        .iter()
        .find(|x| x.name == to)
        .ok_or_else(|| anyhow::anyhow!("no block {to}"))?
        .clone();
    let master = ctl.token_master()?;
    let http = super::testing::http_client();
    let now = azinit::util::now;
    if finish {
        // the old copy, 7 days after the switch
        let moved_at: i64 = ctl
            .rows(
                "select value from node_config where key = ?",
                args![format!("bucket_move:{bucket}")],
            )
            .await?
            .first()
            .and_then(|r| r.get("value"))
            .and_then(|v| v.split(':').nth(1))
            .and_then(|t| t.parse().ok())
            .unwrap_or(0);
        anyhow::ensure!(moved_at > 0, "no pending move for {bucket}");
        anyhow::ensure!(
            now() - moved_at >= 7 * 86_400 || yes,
            "the old copy is kept for 7 days (moved {} ago); --yes to delete it now",
            azinit::util::human_secs(now() - moved_at)
        );
        let old_block_id: i64 = ctl
            .rows(
                "select value from node_config where key = ?",
                args![format!("bucket_move:{bucket}")],
            )
            .await?
            .first()
            .and_then(|r| r.get("value"))
            .and_then(|v| v.split(':').next())
            .and_then(|t| t.parse().ok())
            .unwrap_or(0);
        let old = blocks
            .iter()
            .find(|x| x.id == old_block_id)
            .ok_or_else(|| anyhow::anyhow!("old block"))?;
        let creds = ctl.issue_creds(
            &master,
            old.id as u32,
            bucket,
            "d_move",
            azlin_proto::creds::Perms::Rw,
            Some("ctl".into()),
        );
        let c = S3Client::new(&old.endpoint, bucket, &creds);
        let n = delete_all(&http, &c, now).await?;
        ctl.client
            .execute(
                "delete from node_config where key = ?",
                args![format!("bucket_move:{bucket}")],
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
        return Ok(());
    }
    anyhow::ensure!(src.id != dst.id, "{bucket} is already on {to}");
    anyhow::ensure!(confirm(&format!("move {bucket} from {} to {}? Clients switch at their next credential refresh (within 12 h)", src.name, dst.name), yes)?, "cancelled");
    // 1. the bucket exists on the destination (same quota and flags), 2. copy, 3. switch
    let exists_dst = ctl
        .rows(
            "select name from buckets where name = ? and block_id = ?",
            args![bucket, dst.id],
        )
        .await?;
    if exists_dst.is_empty() {
        // the row is the same row; the destination nodes see it after the switch. Copy with a staging
        // principal bound to the destination block: nodes accept any bucket name of their block, and the
        // row moves to them in step 3.
    }
    let sc = S3Client::new(
        &src.endpoint,
        bucket,
        &ctl.issue_creds(
            &master,
            src.id as u32,
            bucket,
            "d_move",
            azlin_proto::creds::Perms::Ro,
            Some("ctl".into()),
        ),
    );
    // the knob first (the old block keeps serving reads of a moved bucket while it names it, §7.10),
    // then the switch (the destination block must own the bucket row to accept writes), then the copy:
    // writes made meanwhile on the old block go through the redirect to the new one, so nothing is lost
    // both signed (AZLINSEC17 fix 5): nodes refuse the knob and the row otherwise
    let knob = format!("bucket_move:{bucket}");
    ctl.node_config_set(&knob, &format!("{}:{}", src.id, now()))
        .await?;
    ctl.bucket_change(bucket, |b| b.block_id = dst.id).await?;
    // and the drive's own note of it (AZLINSEC17 F30; the token server reads the bucket row's)
    let drive = "update drives set block_id = ? where bucket = ?";
    ctl.client.execute(drive, args![dst.id, bucket]).await?;
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let dc = S3Client::new(
        &dst.endpoint,
        bucket,
        &ctl.issue_creds(
            &master,
            dst.id as u32,
            bucket,
            "d_move",
            azlin_proto::creds::Perms::Rw,
            Some("ctl".into()),
        ),
    );
    let mut token: Option<String> = None;
    let (mut copied, mut bytes) = (0u64, 0u64);
    loop {
        let (st, _, body) = super::testing::send(
            &http,
            sc.list_v2(now(), "", None, 1000, token.as_deref(), None),
        )
        .await?;
        anyhow::ensure!(st == 200, "list on {}: {st}", src.name);
        let page = azlin_proto::s3req::parse_list_v2(&String::from_utf8_lossy(&body));
        for o in &page.contents {
            let (gst, _, data) =
                super::testing::send(&http, sc.get_object(now(), &o.key, None, vec![])).await?;
            if gst != 200 {
                say!("  {}: get {gst} (skipped)", o.key);
                continue;
            }
            let (pst, _, _) = super::testing::send(
                &http,
                dc.put_object(
                    now(),
                    &o.key,
                    data.clone(),
                    "application/octet-stream",
                    vec![],
                ),
            )
            .await?;
            anyhow::ensure!(pst == 200, "put {} on {}: {pst}", o.key, dst.name);
            copied += 1;
            bytes += data.len() as u64;
        }
        if !page.is_truncated {
            break;
        }
        token = page.next_token.clone();
    }
    ctl.log_done(
        "ctl",
        "bucket-move",
        Some(&format!(
            "{bucket}: {} -> {} ({copied} objects, {})",
            src.name,
            dst.name,
            azinit::util::human_bytes(bytes)
        )),
    )
    .await;
    say!("moved {bucket}: {copied} objects ({}) copied to {}; the old copy stays 7 days (`azctl bucket move {bucket} --to {} --finish`)", azinit::util::human_bytes(bytes), dst.name, dst.name);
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
