//! Fleet operations that combine Turso with the providers (§7.3, §7.4, §7.9, §7.10): `node provision`,
//! `node reset`, `node rescue`, `node replace`, `bucket move`.

use std::process::Command;

use azlin_proto::args;
use azlin_proto::control::Block;
use azlin_proto::node_toml::{Dev, Ports};
use azlin_proto::s3req::S3Client;
use serde_json::{json, Value};

use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::out::{self, Action};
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
    pub image_url: Option<String>,
    pub data_disks: Vec<String>,
    pub ssh_key: Option<String>,
    /// §7.14: the site the server stands at (its `target` is the default image) and an explicit image.
    pub site: Option<String>,
    pub target: Option<String>,
    pub dry_run: bool,
    pub yes: bool,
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
    todo!("boot_disk({server}, {given:?}, {no_data})")
}

/// The data disks unless `--data-disk` names them: a Robot server's four SATA disks except the
/// boot disk, a Cloud server's `/dev/sdb`.
pub fn default_data_disks(server: &Server, boot: &BootDisk) -> Vec<String> {
    todo!("default_data_disks({server}, {boot:?})")
}

/// The boot disk must not be a data disk too (the script would format what it just wrote).
pub fn check_disks(boot: &BootDisk, data: &[String]) -> anyhow::Result<()> {
    todo!("check_disks({boot:?}, {data:?})")
}

/// The provisioning script's environment: `BOOT_DISK`, `BOOT_DATA`, `KEEP_DATA`, `IMAGE_SHA256`,
/// shell-quoted.
pub fn script_env(boot: &BootDisk, keep_data: bool, image_sha256: Option<&str>) -> String {
    todo!("script_env({boot:?}, {keep_data}, {image_sha256:?})")
}

/// A provisioned node's S3 ports and `[tls]` (D13): TLS on 443; with `--plain-http` also plain
/// HTTP on 9000 until the block's certificate is loaded (the first-boot fallback).
pub fn provisioned_tls(plain_http: bool) -> (Ports, azlin_proto::node_toml::Tls) {
    todo!("provisioned_tls({plain_http})")
}

/// Before the block has a certificate: refused without `--plain-http`, a warning with it.
pub fn tls_preflight(has_cert: bool, plain_http: bool) -> Result<Option<String>, String> {
    todo!("tls_preflight({has_cert}, {plain_http})")
}

/// Where `/health` of a freshly provisioned node answers before DNS names it (`lb sync` comes
/// after): the node's https URL resolved to its IP (TLS still checks the name), or the plain
/// port on the IP while it has no certificate. `(url, Some((host, address)))` pins the name.
pub fn health_probe(
    public_url: &str,
    ip: &str,
    tls: &azlin_proto::node_toml::Tls,
    has_cert: bool,
) -> (String, Option<(String, std::net::SocketAddr)>) {
    todo!(
        "health_probe({public_url}, {ip}, {}, {has_cert})",
        tls.enabled
    )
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
    todo!("image_source({url}, {block_endpoints:?}, {r2_endpoint:?})")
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

/// Hetzner's static /32 setup for the node's primary interface.
pub fn hetzner_net(ip: &str, ipv6: Option<&str>) -> azlin_proto::node_toml::Net {
    azlin_proto::node_toml::Net {
        iface: "eth0".into(),
        dhcp: false,
        addr: vec![format!("{ip}/32")]
            .into_iter()
            .chain(ipv6.iter().map(|v| format!("{v}/64")))
            .collect(),
        gateway4: Some(gateway_of(ip)),
        gateway6: ipv6.map(|_| "fe80::1".into()),
    }
}

pub fn default_disks(server: &Server) -> Vec<String> {
    let d: &[&str] = match server {
        Server::Robot(_) => &["/dev/sdb", "/dev/sdc", "/dev/sdd"],
        Server::Cloud(_) => &["/dev/sdb"],
    };
    d.iter().map(|x| x.to_string()).collect()
}

pub fn image_for(server: &Server) -> &'static str {
    match server {
        Server::Robot(_) => "sx65",
        Server::Cloud(_) => "cloud-x86",
    }
}

/// The newest published image of `target` (`release publish` records one URL per artifact); the first
/// server of a fleet has no block serving releases yet, so `--image-url` can point anywhere.
pub async fn image_url_for(
    ctl: &Ctl,
    block: &Block,
    target: &str,
    explicit: Option<String>,
) -> String {
    if let Some(u) = explicit {
        return u;
    }
    ctl.rows(
        "select url from releases where target = ? order by created_at desc limit 1",
        args![format!("{target}.img")],
    )
    .await
    .ok()
    .and_then(|r| r.first().and_then(|x| x.get("url").cloned()))
    .unwrap_or_else(|| format!("{}/azlin-releases/current/{target}.img.zst", block.endpoint))
}

/// Runs `image/provision-rescue.sh` on the rescue system: the image onto the boot disk, node.toml into
/// the ESP, XFS on the data disks (kept when `keep_data` and they already carry `azlin-data*` labels).
pub fn flash(
    ip: &str,
    image_url: &str,
    toml_path: &std::path::Path,
    disks: &[String],
    keep_data: bool,
    password: &str,
    dry_run: bool,
) -> anyhow::Result<()> {
    let script = super::build::iso_dir()?
        .join("image")
        .join("provision-rescue.sh");
    let keep = if keep_data { "KEEP_DATA=1 " } else { "" };
    let cmd = format!(
        "ssh -o StrictHostKeyChecking=no root@{ip} '{keep}bash -s' < {} -- {image_url} /dev/stdin {}",
        script.display(),
        disks.join(" ")
    );
    if dry_run {
        say!(
            "[dry-run] wait for the rescue system (password {}), then:\n  scp {} root@{ip}:/tmp/node.toml\n  {cmd}",
            if password.is_empty() { "<one-time>" } else { "<set>" },
            toml_path.display()
        );
        return Ok(());
    }
    say!("waiting for the rescue system on {ip} ...");
    wait_ssh(ip, 600)?;
    let st = Command::new("scp")
        .args(["-o", "StrictHostKeyChecking=no"])
        .arg(toml_path)
        .arg(format!("root@{ip}:/tmp/node.toml"))
        .status()?;
    anyhow::ensure!(st.success(), "scp node.toml failed");
    let st = Command::new("ssh")
        .args([
            "-o",
            "StrictHostKeyChecking=no",
            &format!("root@{ip}"),
            &format!("{keep}bash"),
            "-s",
            "--",
            image_url,
            "/tmp/node.toml",
        ])
        .args(disks)
        .stdin(std::fs::File::open(&script)?)
        .status()?;
    anyhow::ensure!(st.success(), "provisioning script failed");
    Ok(())
}

pub async fn wait_health(http: &reqwest::Client, base: &str, secs: u64) -> anyhow::Result<()> {
    for _ in 0..secs / 5 {
        if let Ok(r) = http.get(format!("{base}/health")).send().await {
            if r.status().is_success() {
                return Ok(());
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
    anyhow::bail!(
        "{base} did not become healthy within {} minutes; `azctl node rescue` for a look",
        secs / 60
    )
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
    let image_url = image_url_for(ctl, &block, &target, o.image_url.clone()).await;
    let disks = if o.data_disks.is_empty() {
        default_disks(&planned)
    } else {
        o.data_disks.clone()
    };
    let slot_taken_by = ctl
        .nodes(Some(block.id))
        .await?
        .into_iter()
        .find(|n| n.slot == o.slot)
        .map(|n| n.name);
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
    a.steps.push(format!(
        "over SSH into the rescue system: write the {target} image ({image_url}) to the boot disk, node.toml to the ESP, XFS on {}",
        disks.join(", ")
    ));
    a.steps.push(format!(
        "reboot and wait up to 10 minutes for {hostname}/health"
    ));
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
        "image_url": image_url,
        "data_disks": disks,
        "slot_taken_by": slot_taken_by,
    });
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
    anyhow::ensure!(confirm(&what, o.yes)?, "cancelled");
    let (server, ip) = resolve_server(
        api,
        &o.server,
        o.cloud.as_deref(),
        &o.location,
        o.ip.clone(),
    )
    .await?;
    let box_key = ctl.block_key(&block.name)?;
    let net = hetzner_net(&ip, o.ipv6.as_deref());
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
            None,
            Ports::default(),
            vec![],
            None,
            Dev::default(),
        )
        .await?;
    toml.net = vec![net];
    let env_cfg = cfg.env_config(env);
    toml.dns = env_cfg.node_dns();
    toml.ntp = env_cfg.ntp;
    ctl.client
        .execute(
            "update nodes set site = ?, target = ? where id = ?",
            args![o.site.clone(), target.clone(), node.id],
        )
        .await?;
    let toml_path = super::config::config_dir()
        .join("nodes")
        .join(format!("{name}.toml"));
    std::fs::create_dir_all(toml_path.parent().expect("parent"))?;
    std::fs::write(&toml_path, toml.to_toml())?;
    #[cfg(unix)]
    std::fs::set_permissions(
        &toml_path,
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )?;
    say!(
        "node {} ({name}) registered; node.toml at {}",
        node.id,
        toml_path.display()
    );
    let password = boot_rescue(api, &server, o.ssh_key.as_deref()).await?;
    ctl.rollout_log(
        "ctl",
        "node-provision",
        Some(&format!("{name}: {server} rescue + reset")),
    )
    .await?;
    let image_url = image_url_for(ctl, &block, &target, o.image_url.clone()).await;
    let disks = if o.data_disks.is_empty() {
        default_disks(&server)
    } else {
        o.data_disks.clone()
    };
    flash(&ip, &image_url, &toml_path, &disks, false, &password, false)?;
    say!("provisioned; waiting for {hostname}/health ...");
    wait_health(&super::testing::http_client(), &hostname, 600).await?;
    say!("{name} is healthy");
    a.finish(json!({
        "node_id": node.id,
        "node_toml": toml_path.display().to_string(),
        "healthy": true,
    }));
    Ok(a)
}

fn gateway_of(ip: &str) -> String {
    // Hetzner's point-to-point setup: the gateway is the first address of the /26 the IP sits in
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
    ctl.rollout_log(
        "ctl",
        "node-reset",
        Some(&format!("{node}: {}", if hard { "hw" } else { "sw" })),
    )
    .await?;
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
    ctl.rollout_log("ctl", "node-rescue", Some(node)).await?;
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
/// server is cancelled only with `--cancel-old`.
pub async fn replace(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    api: &Api,
    old: &str,
    new_server: &str,
    cancel_old: bool,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<()> {
    let o = ctl.node_by_name(old).await?;
    let block = ctl
        .blocks()
        .await?
        .into_iter()
        .find(|b| b.id == o.block_id)
        .ok_or_else(|| anyhow::anyhow!("block of {old}"))?;
    anyhow::ensure!(dry_run || confirm(&format!("replace {old} (block {}, slot {}) with server #{new_server}? The new node rebuilds every piece of the slot from its peers", block.name, o.slot), yes)?, "cancelled");
    let new_name = format!("{old}r");
    // the old row leaves the block first so the slot is free; the nodes' poll turns this into a Raft
    // membership change (old out, new in)
    if !dry_run {
        ctl.client
            .execute("delete from block_keys where node_id = ?", args![o.id])
            .await?;
        ctl.client
            .execute("delete from nodes where id = ?", args![o.id])
            .await?;
    }
    let planned = provision(
        cfg,
        env,
        ctl,
        api,
        ProvisionOpts {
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
            dry_run,
            yes: true,
        },
    )
    .await?;
    if dry_run {
        say!("{}", planned.text());
    }
    if cancel_old {
        if let Some(old_ip) = o.ipv4.as_deref() {
            cancel_by_ip(api, old_ip, yes).await?;
        }
    }
    ctl.rollout_log(
        "ctl",
        "node-replace",
        Some(&format!("{old} -> {new_name} (server {new_server})")),
    )
    .await?;
    Ok(())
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
        ctl.rollout_log(
            "ctl",
            "bucket-move-finish",
            Some(&format!("{bucket}: {n} objects deleted on {}", old.name)),
        )
        .await?;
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
    ctl.client
        .execute(
            "insert or replace into node_config(key, value) values(?, ?)",
            args![
                format!("bucket_move:{bucket}"),
                format!("{}:{}", src.id, now())
            ],
        )
        .await?;
    ctl.client
        .execute(
            "update buckets set block_id = ? where name = ?",
            args![dst.id, bucket],
        )
        .await?;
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
    ctl.rollout_log(
        "ctl",
        "bucket-move",
        Some(&format!(
            "{bucket}: {} -> {} ({copied} objects, {})",
            src.name,
            dst.name,
            azinit::util::human_bytes(bytes)
        )),
    )
    .await?;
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
