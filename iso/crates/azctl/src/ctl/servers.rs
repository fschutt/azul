//! "I bought a server, here are the details: configure!": the operator flow around the map.
//!
//! - `server add` registers the node (its `nodes` row and node.toml with the map-key anchor),
//!   keeps the IPMI credentials in the secrets repo, the provider details and the costs sealed to
//!   the operator's inventory key (`operator_inventory`, `assets`), puts the server into the map
//!   draft as waiting, and writes the provisioning plan and the boot instructions.
//! - The booted node reports its hardware (`node_inventory`, signed by its node key).
//! - `server confirm` checks the report (`azlin_proto::hwcheck`) and puts the disks admission
//!   takes into the draft, straight into burn-in; refused disks are listed with the reason.
//! - `server drain` / `remove` and `disk replace` / `state` / `weight` / `add` edit the draft;
//!   `map plan` shows what they move and `map apply` publishes them.
//!
//! Nothing here writes a serial, an IPMI address or a price in the clear: the inventory key
//! (keychain `<env>/inventory-key`) seals them, and its public half is the `inventory_pubkey`
//! knob the nodes seal their serials to.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use azinit::util::now;
use azlin_proto::args;
use azlin_proto::control::Block;
use azlin_proto::hwcheck::{self, Level};
use azlin_proto::inventory::{Asset, DiskInfo, Inventory, InventoryRow, ServerInfo};
use azlin_proto::keys::BoxKey;
use azlin_proto::node_toml::{Dev, Ports};
use azlin_proto::placement::map::{DiskState, ServerId};
use serde::Serialize;
use serde_json::json;

use super::config::{secret_name, CtlConfig};
use super::control::Ctl;
use super::keychain;
use super::map::{self, Confirmed, Draft, PendingServer};
use super::out::{self, Action};

/// The operator's inventory key (X25519), made on first use when `create`; its public half goes
/// to `node_config.inventory_pubkey` then ([`inventory_key_announced`]).
///
/// Read three ways (X-DELTA-OPS-CMD-25): none only where the keychain says it holds none, and a
/// key store that could not be read is the error. It used to be none, and the creating call made a
/// second key and announced it, so every node's sealed serials stopped opening and the serial
/// check dropped to "not compared".
pub fn inventory_key(env: &str, create: bool) -> anyhow::Result<Option<BoxKey>> {
    if create {
        return inventory_key_or_made(env).map(|(k, _)| Some(k));
    }
    let name = secret_name(env, "inventory-key");
    match keychain::read(&name) {
        keychain::Read::Found(s) => Ok(Some(parse_inventory_key(&name, &s)?)),
        keychain::Read::Absent => Ok(None),
        keychain::Read::Failed(why) => Err(keychain::not_read("the inventory key", &why)),
    }
}

fn parse_inventory_key(name: &str, s: &str) -> anyhow::Result<BoxKey> {
    BoxKey::from_b64(s).map_err(|e| anyhow::anyhow!("{name}: {e}"))
}

/// The inventory key and whether it was made now ([`keychain::kept_or_made`]).
fn inventory_key_or_made(env: &str) -> anyhow::Result<(BoxKey, bool)> {
    let name = secret_name(env, "inventory-key");
    let (s, made) = keychain::kept_or_made(&name, "the inventory key", || {
        Ok(BoxKey::generate().to_b64())
    })?;
    Ok((parse_inventory_key(&name, &s)?, made))
}

/// The inventory key, made and announced to the nodes when new. The key is kept first and its
/// public half announced second, and a run that ended between the two is finished by the next one:
/// the announcement is made again while `node_config` names none (X-DELTA-OPS-CMD-25: a key kept
/// and never announced was never announced, since only the run that made it did).
pub(crate) async fn inventory_key_announced(ctl: &Ctl, env: &str) -> anyhow::Result<BoxKey> {
    let (key, made) = inventory_key_or_made(env)?;
    let named = ctl
        .rows(
            "select value from node_config where key = 'inventory_pubkey'",
            vec![],
        )
        .await?
        .first()
        .and_then(|r| r.get("value").cloned())
        .is_some_and(|v| !v.trim().is_empty());
    if made || !named {
        ctl.node_config_set("inventory_pubkey", &key.public_b64())
            .await?;
    }
    Ok(key)
}

fn seal_json<T: Serialize>(key: &BoxKey, v: &T) -> anyhow::Result<String> {
    let json = serde_json::to_vec(v)?;
    Ok(azlin_proto::keys::seal_to_b64(&key.public_b64(), &json)?)
}

async fn put_sealed(
    ctl: &Ctl,
    table: &str,
    id: &str,
    kind: &str,
    server: Option<i64>,
    tag: Option<&str>,
    sealed: &str,
) -> anyhow::Result<()> {
    // `table` is one of two constants of this module, never input
    let sql = format!(
        "insert into {table} (id, kind, server_id, disk_tag, sealed, updated_at) values (?, ?, ?, ?, ?, ?) on conflict(id) do update set sealed = excluded.sealed, updated_at = excluded.updated_at"
    );
    ctl.client
        .execute(&sql, args![id, kind, server, tag, sealed, now()])
        .await?;
    Ok(())
}

/// What `server add` is told about the server.
#[derive(Debug, Clone, Default, Serialize)]
pub struct AddSpec {
    /// The node's name (`nodes.name`) and the cluster whose map it joins.
    pub name: String,
    pub cluster: String,
    /// The datacenter's name in the map; a new one is added with `metro`.
    pub dc: String,
    pub metro: String,
    /// The server's hardware profile (a registered slug): the node's signed row names it, and
    /// it decides which image the node runs.
    pub profile: String,
    /// What goes sealed into operator_inventory.
    pub info: ServerInfo,
    /// IPMI login, stored in the secrets repo (`<env>/ipmi.<name>_user`, `_password`).
    #[serde(skip)]
    pub ipmi_user: Option<String>,
    #[serde(skip)]
    pub ipmi_password: Option<azlin_proto::Secret<String>>,
    /// What goes sealed into assets.
    pub asset: Asset,
    /// The block the node joins until the metadata group replaces blocks; none: the block of
    /// the cluster's servers (the cluster's S3 identity), or for its first server a new one,
    /// `stage-<name>` (layout 1+0).
    pub block: Option<String>,
    /// The slot in `block` (default: the first free one).
    pub slot: Option<u32>,
    /// `virtual-media` (the ISO plus a small AZLINESP image with node.toml) or `rescue`.
    pub boot: String,
    /// Where node.toml and boot.txt go.
    pub out_dir: PathBuf,
    /// The one-server stage's off-site target as `--offsite` names it (as `backup export
    /// --offsite` takes it: `AZLIN_OFFSITE_*` over the secrets repo's). None: the secrets repo's
    /// `<env>/offsite.url`, `.user`, `.password`, required unless `no_offsite`.
    #[serde(skip)]
    pub offsite: Option<azlin_proto::node_toml::OffsiteToml>,
    /// `--no-offsite`: node.toml gets no `[offsite]`; without it the secrets repo's target is
    /// required ([`super::offsite::for_new_node`]).
    pub no_offsite: bool,
    /// `--replace <node>`: the server takes over that lost node's block and slot (any provider);
    /// see [`replace_plan`].
    pub replace: Option<String>,
}

/// What `server add --replace <old>` changes, decided before anything does.
#[derive(Debug, Clone)]
pub struct ReplacePlan {
    /// The lost node's block: the replacement joins it, so the buckets that point at it are
    /// served again (by the same endpoint when it keeps the name).
    pub block_id: i64,
    /// The lost node's slot.
    pub slot: u32,
    /// The lost node's id: its rows go, and in the map its disks go out.
    pub old_id: i64,
    /// The plan's steps, for the action document.
    pub steps: Vec<String>,
}

/// The plan of `server add --replace`: the replacement takes `old`'s block and slot, the lost node
/// is fenced first, and its data comes back from the off-site copy (one server) or from the peers.
/// Refused: a `--block` or `--slot` of its own, and a keychain without the token master
/// (`signer`), because the replacement's row must carry the operator's signature for any node
/// to take it.
pub fn replace_plan(
    old: &azlin_proto::control::Node,
    spec: &AddSpec,
    signer: bool,
) -> Result<ReplacePlan, String> {
    if spec.block.is_some() || spec.slot.is_some() {
        return Err(format!(
            "--replace takes {}'s block and slot; drop --block and --slot",
            old.name
        ));
    }
    if !signer {
        return Err(format!(
            "no token master in this keychain: the replacement's nodes row must be signed by it, or no node takes it; nothing of {} was changed",
            old.name
        ));
    }
    let slot = old.slot;
    Ok(ReplacePlan {
        block_id: old.block_id,
        slot,
        old_id: old.id,
        steps: vec![
            format!(
                "fence {}: delete its block_keys and nodes rows in one transaction (it refuses S3 and stops copying; its peers stop trusting its key)",
                old.name
            ),
            format!(
                "a new box key for block {} (the fenced node keeps the old one), sealed to its nodes, its secrets sealed again (`block rekey`)",
                old.block_id
            ),
            format!(
                "register {} in block {} slot {slot}, its row signed with the token master",
                spec.name, old.block_id
            ),
            format!(
                "the map draft: {}'s disks out (retired), {} waiting for its report",
                old.name, spec.name
            ),
            format!(
                "after boot, `server confirm` and `map apply`: `azctl offsite restore --node {} --wait` (one server), or the peers rebuild the slot (more servers)",
                spec.name
            ),
        ],
    })
}

/// Where the operator finds the ISO to boot from, as boot.txt names it: the active image of the
/// server's arch, read from the control database and checked against its signed manifest.
pub fn iso_hint() -> String {
    "the azlin ISO: `azctl image media generic-x86-v1 <version> --iso` (the active version: `azctl image list`), checked against its signed manifest".to_string()
}

/// The boot instructions for `spec`, written next to node.toml.
pub fn boot_instructions(spec: &AddSpec, server: u32, node_toml: &Path, iso_url: &str) -> String {
    let ipmi = if spec.info.ipmi_addr.is_empty() {
        "the provider's remote console".to_string()
    } else {
        format!("the IPMI / iDRAC at {}", spec.info.ipmi_addr)
    };
    let toml = node_toml.display();
    match spec.boot.as_str() {
        "rescue" => format!(
            "Boot {name} into the provider's rescue system, then from this machine:\n\
             \n  azctl node provision ... (or copy the disk image to /tmp/azlin-image.img.zst, {toml} to /tmp/node.toml and image/provision-rescue.sh over SSH and run there:)\n\
             \n  BOOT_DISK=/dev/disk/by-id/<boot disk> IMAGE_SHA256=<release sha256> ./provision-rescue.sh /tmp/azlin-image.img.zst /tmp/node.toml /dev/sdX ...\n\
             \nThe script fetches nothing: it writes the image to the boot disk, node.toml to its ESP and XFS to the data disks, then reboots. It stops before it writes anything if a disk carries a node's label; add WIPE_LABELLED=1 only for a server that held an azlin node that is gone.\n",
            name = spec.name
        ),
        _ => format!(
            "1. Make the config image (node.toml on a FAT volume labelled AZLINESP):\n\
             \n   macOS:  hdiutil create -size 8m -fs MS-DOS -volname AZLINESP -layout NONE azlinesp.dmg && hdiutil attach azlinesp.dmg && mkdir -p /Volumes/AZLINESP/azlin && cp {toml} /Volumes/AZLINESP/azlin/node.toml && hdiutil detach /Volumes/AZLINESP && mv azlinesp.dmg azlinesp.img\n\
             \n   Linux:  mkfs.vfat -C -n AZLINESP azlinesp.img 8192 && mmd -i azlinesp.img ::azlin && mcopy -i azlinesp.img {toml} ::azlin/node.toml\n\
             \n2. Open {ipmi}: Virtual Media, map the ISO ({iso_url}) as the CD and azlinesp.img as a removable disk.\n\
             \n3. Boot once from the virtual CD. init reads node.toml from the AZLINESP volume, brings the network up and starts s3d.\n\
             \n4. Within a few minutes the node reports its hardware: `azctl server status {server}` shows \"12 data disks found\"; then `azctl server confirm {server}`.\n",
        ),
    }
}

/// The steps `server add` takes, as its plan shows them.
pub fn add_steps(spec: &AddSpec, env: &str) -> Vec<String> {
    let mut s = Vec::new();
    match &spec.block {
        Some(b) => s.push(format!("register node {} in block {b}", spec.name)),
        None => s.push(format!(
            "register node {} in the block of cluster {}'s servers (the first server: create it, stage-{} (1+0))",
            spec.name, spec.cluster, spec.name
        )),
    }
    s.push(format!(
        "the node's signed row names profile {}: the active image of its arch is what it runs",
        spec.profile
    ));
    s.push(format!(
        "write {}/node.toml with the map key anchor and cluster {}",
        spec.out_dir.display(),
        spec.cluster
    ));
    if let Some(url) = spec.offsite.as_ref().and_then(|o| o.url.as_deref()) {
        s.push(format!(
            "write [offsite] into node.toml: the one-server stage copies to {} ({env}/offsite.* of the secrets repo)",
            azinit::s3d::offsite::shown_url(url)
        ));
    }
    if spec.ipmi_user.is_some() || spec.ipmi_password.is_some() {
        s.push(format!(
            "store the IPMI login in the secrets repo ({env}/ipmi.{}_user, _password)",
            spec.name
        ));
    }
    s.push(
        "seal the provider, addresses, IPMI address and notes into operator_inventory".to_string(),
    );
    s.push("seal the costs (price, rent, write-off, VAT) into assets".to_string());
    s.push(format!(
        "add {} to the map draft in datacenter {} (waiting for its report)",
        spec.name, spec.dc
    ));
    s.push(format!(
        "write the boot instructions ({}) to {}/boot.txt",
        spec.boot,
        spec.out_dir.display()
    ));
    s
}

/// `server add`.
pub async fn add(
    cfg: &CtlConfig,
    ctl: &Ctl,
    env: &str,
    spec: AddSpec,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    if spec.name.is_empty() || spec.dc.is_empty() {
        return Err(out::err(out::USAGE, "server add needs --name and --dc"));
    }
    let mut a = Action::new(
        "server add",
        dry_run,
        format!(
            "add server {} in {} ({})",
            spec.name, spec.dc, spec.info.provider
        ),
    );
    a.steps = add_steps(&spec, env);
    a.details = json!({ "spec": spec });
    // the profile decides the image: a slug the control database does not hold is refused
    // before anything is written
    super::profiles::require_registered(ctl, &spec.profile).await?;
    let replacing = match &spec.replace {
        Some(old) => {
            let old = ctl.node_by_name(old).await?;
            let p = replace_plan(&old, &spec, ctl.token_master().is_ok())
                .map_err(|e| out::err(out::REFUSED, e))?;
            a.steps.splice(0..1, p.steps.clone()).for_each(drop);
            a.warnings.push(format!(
                "{} is fenced at once: power it off first if it still runs",
                old.name
            ));
            Some((old, p))
        }
        None => None,
    };
    // N-22: the node's only backup at the one-server stage, from the secrets repo or refused
    let no_offsite = spec.no_offsite
        || replacing
            .as_ref()
            .is_some_and(|(old, _)| super::fleet::keeps_no_offsite(&old.name));
    // `--offsite` names the target as `backup export --offsite` takes it; without it the secrets
    // repo's, which is then required
    let found = match spec.offsite.clone() {
        Some(t) => Some(t),
        None => super::offsite::repo_target(cfg, env)?,
    };
    let offsite = super::offsite::for_new_node(found, no_offsite);
    match &offsite {
        Ok(t) => match &t.url {
            // an explicit `--offsite` has its step from add_steps already
            Some(_) if spec.offsite.is_some() => {}
            // right after the node.toml step (the profile's step comes before it)
            Some(u) => a.steps.insert(
                a.steps
                    .iter()
                    .position(|s| s.starts_with("write ") && s.contains("node.toml"))
                    .map_or(a.steps.len(), |i| i + 1),
                format!(
                    "node.toml [offsite]: the off-site copy to {}",
                    azinit::s3d::offsite::shown_url(u)
                ),
            ),
            None => a.warnings.push(
                "--no-offsite: this node keeps no off-site copy and pages offsite-missing while it leads its metadata group".into(),
            ),
        },
        Err(e) => a.warnings.push(format!("{e}: the run refuses")),
    }
    if spec.info.link_gbit != 0 && spec.info.link_gbit < 10 {
        a.warnings.push(format!(
            "the contract says {} Gbit/s; the design requires 10 Gbit/s",
            spec.info.link_gbit
        ));
    }
    if dry_run {
        return Ok(a);
    }
    let offsite = offsite.map_err(|e| out::err(out::REFUSED, e))?;
    if !super::config::confirm(&format!("register server {}?", spec.name), yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }
    let mut progress = out::Progress::new();
    let key = inventory_key_announced(ctl, env).await?;
    let map_key = match map::map_key(env) {
        Some(k) => k,
        None if !super::env::Env::of(env).is_live() => map::key_init(ctl, env).await?.0,
        None => {
            return Err(out::err(
                out::NOT_CONFIGURED,
                "no map key in this keychain: `azctl map key init` first",
            ))
        }
    };
    let (block, box_key, slot, beyond_layout) = match &replacing {
        Some((old, p)) => {
            let block = ctl
                .blocks()
                .await?
                .into_iter()
                .find(|b| b.id == p.block_id)
                .ok_or_else(|| anyhow::anyhow!("block {} of {}", p.block_id, old.name))?;
            // the keychain must hold the block's key before anything changes, and the keys of
            // the cluster's other blocks the lost node held, read while its rows are there
            // (REVIEW27 R03); the same fence `node replace` runs (TESTREVIEW27
            // cluster_keys_tests.rs:306)
            let fence = super::fleet::Fence::read(ctl, old, &block).await?;
            fence.run(ctl, &mut progress).await?;
            let block = progress.check(ctl.block_by_name(&block.name).await)?;
            let key = ctl.block_key(&block.name)?;
            (block, key, p.slot, false)
        }
        None => progress.check(block_for(ctl, env, &spec).await)?,
    };
    let public = spec
        .info
        .public_addrs
        .first()
        .cloned()
        .unwrap_or_else(|| "127.0.0.1".into());
    let private = spec
        .info
        .private_addrs
        .first()
        .cloned()
        .unwrap_or_else(|| public.clone());
    let ports = Ports::default();
    let (node, mut toml) = progress.check(
        ctl.node_add_at(
            &block,
            &box_key,
            slot,
            &spec.name,
            &format!("{private}:{}", ports.cluster),
            &format!("http://{public}:{}", ports.s3),
            spec.info
                .public_addrs
                .iter()
                .find(|a| !a.contains(':'))
                .map(String::as_str),
            spec.info
                .public_addrs
                .iter()
                .find(|a| a.contains(':'))
                .map(String::as_str),
            None,
            ports,
            Vec::new(),
            None,
            Dev::default(),
            beyond_layout,
        )
        .await,
    )?;
    progress.did(format!(
        "node {} ({}) registered in block {}",
        node.name, node.id, block.name
    ));
    let profile = spec.profile.clone();
    progress.check(
        ctl.node_change(node.id, |row| row.profile = Some(profile.clone()))
            .await,
    )?;
    progress.did(format!(
        "{}'s signed row names profile {}",
        node.name, spec.profile
    ));
    progress.next(format!("azctl server add --name {} ... again finishes it from the kept seed: node.toml, secrets, draft", spec.name));
    toml.map.keys = vec![map_key.anchor()];
    toml.map.cluster = spec.cluster.clone();
    toml.offsite = super::offsite::complete_for_node(cfg, env, offsite)?;
    std::fs::create_dir_all(&spec.out_dir)?;
    let toml_path = spec.out_dir.join("node.toml");
    write_private(&toml_path, toml.to_toml().as_bytes())?;
    ctl.node_toml_written(&spec.name);
    progress.did(format!("wrote {}", toml_path.display()));
    if let Some(u) = &spec.ipmi_user {
        progress.check(super::secrets::set(
            cfg,
            &format!("{env}/ipmi.{}_user", spec.name),
            u,
        ))?;
    }
    if let Some(p) = &spec.ipmi_password {
        progress.check(super::secrets::set(
            cfg,
            &format!("{env}/ipmi.{}_password", spec.name),
            p.expose(),
        ))?;
        progress.did("stored the IPMI login in the secrets repo");
    }
    let sid = node.id;
    progress.check(
        put_sealed(
            ctl,
            "operator_inventory",
            &format!("server:{sid}"),
            "server",
            Some(sid),
            None,
            &seal_json(&key, &spec.info)?,
        )
        .await,
    )?;
    let mut asset = spec.asset.clone();
    asset.kind = "server".into();
    asset.server_id = u64::try_from(sid).ok();
    progress.check(
        put_sealed(
            ctl,
            "assets",
            &format!("server:{sid}"),
            "server",
            Some(sid),
            None,
            &seal_json(&key, &asset)?,
        )
        .await,
    )?;
    progress.did("sealed the provider details and the costs");
    let (mut d, published) = map::draft(ctl, env, &spec.cluster).await?;
    if let Some((old, p)) = &replacing {
        // the lost server is retired: its disks go out, and with them the trust in its key
        let id = ServerId::try_from(p.old_id).unwrap_or(ServerId::MAX);
        if d.map.server(id).is_some() {
            map::remove_server(published.as_ref(), &mut d.map, id, true)?;
            d.pending.retain(|s| s.id != id);
            progress.did(format!("retired {} in the map draft", old.name));
        }
    }
    let dc = map::ensure_dc(&mut d.map, &spec.dc, &spec.metro);
    map::put_server(&mut d.map, map::server_from_node(&node, dc))?;
    let id = u32::try_from(sid).unwrap_or(u32::MAX);
    if !d.pending.iter().any(|p| p.id == id) {
        d.pending.push(PendingServer {
            id,
            name: node.name.clone(),
            dc,
            added_at: now(),
        });
    }
    map::save_draft(env, &d)?;
    progress.did("added to the map draft");
    let iso = iso_hint();
    let boot = boot_instructions(&spec, id, &toml_path, &iso);
    std::fs::write(spec.out_dir.join("boot.txt"), &boot)?;
    a.finish(json!({
        "server": id,
        "node": node.name,
        "block": block.name,
        "node_toml": toml_path,
        "boot": boot,
        "map_key_anchor": map_key.anchor(),
    }));
    Ok(a)
}

/// `2499.00`, `2499,5`, `514` in cents.
pub fn cents(s: &str) -> anyhow::Result<i64> {
    let t = s.trim().replace(',', ".");
    let (whole, frac) = t.split_once('.').unwrap_or((t.as_str(), ""));
    let bad = || out::err(out::USAGE, format!("{s} is not an amount like 2499.00"));
    if whole.is_empty()
        || frac.len() > 2
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(bad());
    }
    let w: i64 = whole.parse().map_err(|_| bad())?;
    let f: i64 = if frac.is_empty() {
        0
    } else {
        format!("{frac:0<2}").parse().map_err(|_| bad())?
    };
    w.checked_mul(100)
        .and_then(|c| c.checked_add(f))
        .ok_or_else(bad)
}

/// node.toml holds the node's seed: never readable by others, never half written.
fn write_private(p: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    super::config::write_private(p, bytes)
}

/// The block and slot the node joins, the block's box key, and whether the slot is past the
/// block-store layout. Without `--block` a cluster's later servers join the block of its servers:
/// the block is the cluster's S3 identity (its secrets, its buckets, the servers of its endpoint)
/// until the metadata group replaces blocks (planning/architecture.md §2.4). In a staging block of its own
/// a later server could neither answer S3 for the cluster's buckets nor, as the metadata group's
/// leader, take their writes (REVIEW27 R03, chaos leader-loss-mid-commit). The first server's
/// block, `stage-<name>`, is laid out 1+0 (its group forms before a map lists it), so a later
/// server takes the slot after the block's last one, past the layout ([`Ctl::node_add_at`]): the
/// map, not the slots, places its shards and names the voters.
async fn block_for(
    ctl: &Ctl,
    env: &str,
    spec: &AddSpec,
) -> anyhow::Result<(Block, BoxKey, u32, bool)> {
    // an add that stopped after the node's row (before its node.toml) is run again: the row's
    // block and slot, which `node_add_at` finishes from the kept seed (or refuses, without one).
    // Before, its first server's block was made again and refused (TESTREVIEW27 rf5_tests.rs:940)
    if let Ok(node) = ctl.node_by_name(&spec.name).await {
        let block = ctl
            .blocks()
            .await?
            .into_iter()
            .find(|b| b.id == node.block_id)
            .ok_or_else(|| anyhow::anyhow!("block {} of {}", node.block_id, node.name))?;
        let key = ctl.block_key(&block.name)?;
        let beyond = !block.has_slot(node.slot);
        return Ok((block, key, node.slot, beyond));
    }
    if let Some(name) = &spec.block {
        let block = ctl.block_by_name(name).await?;
        let key = ctl.block_key(name)?;
        let taken: Vec<u32> = ctl
            .nodes(Some(block.id))
            .await?
            .iter()
            .map(|n| n.slot)
            .collect();
        let slot = match spec.slot {
            Some(s) => s,
            None => (0..block.slots())
                .find(|s| !taken.contains(s))
                .ok_or_else(|| out::err(out::REFUSED, format!("block {name} has no free slot")))?,
        };
        return Ok((block, key, slot, false));
    }
    if let Some(name) = cluster_block(ctl, env, &spec.cluster).await? {
        let block = ctl.block_by_name(&name).await?;
        let key = ctl.block_key(&name)?;
        let slot = ctl
            .nodes(Some(block.id))
            .await?
            .iter()
            .map(|n| n.slot + 1)
            .max()
            .unwrap_or(0);
        return Ok((block, key, slot, true));
    }
    let name = format!("stage-{}", spec.name);
    let public = spec
        .info
        .public_addrs
        .first()
        .cloned()
        .unwrap_or_else(|| "127.0.0.1".into());
    let (block, key) = ctl
        .block_create(
            &name,
            &format!("http://{public}:{}", Ports::default().s3),
            1,
            0,
            "local",
        )
        .await?;
    Ok((block, key, 0, false))
}

/// The block of `cluster`'s servers (its map's, published or draft; the one of its lowest
/// server id): none for a cluster without a registered server yet.
async fn cluster_block(ctl: &Ctl, env: &str, cluster: &str) -> anyhow::Result<Option<String>> {
    let (d, published) = map::draft(ctl, env, cluster).await?;
    let mut ids: Vec<i64> = published
        .iter()
        .flat_map(|m| m.servers.iter())
        .chain(d.map.servers.iter())
        .map(|s| i64::from(s.id))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let nodes = ctl.nodes(None).await?;
    let Some(block_id) = ids
        .iter()
        .find_map(|id| nodes.iter().find(|n| n.id == *id).map(|n| n.block_id))
    else {
        return Ok(None);
    };
    Ok(ctl
        .blocks()
        .await?
        .into_iter()
        .find(|b| b.id == block_id)
        .map(|b| b.name))
}

/// A server's newest hardware report, verified with its node key, and its serials unsealed.
pub async fn report(
    ctl: &Ctl,
    env: &str,
    server: ServerId,
) -> anyhow::Result<Option<(Inventory, BTreeMap<String, String>, i64)>> {
    let node = ctl
        .nodes(None)
        .await?
        .into_iter()
        .find(|n| n.id == i64::from(server))
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no node {server}")))?;
    let rs = ctl
        .rows(
            "select node_id, reported_at, body, serials_sealed, sig from node_inventory where node_id = ?",
            args![i64::from(server)],
        )
        .await?;
    let Some(r) = rs.first() else {
        return Ok(None);
    };
    let get = |c: &str| r.get(c).cloned().unwrap_or_default();
    let row = InventoryRow {
        node_id: u64::from(server),
        reported_at: get("reported_at").parse().unwrap_or(0),
        body: get("body"),
        serials_sealed: Some(get("serials_sealed")).filter(|s| !s.is_empty()),
        sig: get("sig"),
    };
    let inv = row.verify(&node.sign_pubkey).map_err(|e| {
        out::err(
            out::REFUSED,
            format!("node {server}'s hardware report: {e}"),
        )
    })?;
    let serials = match (&row.serials_sealed, inventory_key(env, false)?) {
        (Some(s), Some(k)) => k
            .unseal_b64(s)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default(),
        _ => BTreeMap::new(),
    };
    Ok(Some((inv, serials, row.reported_at)))
}

/// A disk serial as the provisioning script compares it: lower case, no white space (what `lsblk`
/// prints in the rescue system is padded or spaced differently from what a node's sysfs reports).
/// The script's `normal_serial` is the same rule; a pair test holds the two together.
#[must_use]
pub fn normal_serial(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The shortest serial that names a disk: a stand-in disk's "0" or "none" is no identity.
pub const MIN_SERIAL: usize = 4;

/// The serials the other nodes reported, for the provisioning script's check that a disk it is
/// about to write is no live node's (REVIEW28 X-AR4-24): unsealed with this computer's inventory
/// key from each node's signed report. What could not be compared is said, never taken for "no
/// serials": the check is one wall among several and tells what it could not do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OtherSerials {
    /// (node name, normalized serial), each serial one node reports.
    pub serials: Vec<(String, String)>,
    /// Why some node's disks, or all, were not compared, in words.
    pub unchecked: Vec<String>,
}

/// One node's serials from its newest report: the report verified with the node's key, its sealed
/// serials opened with `key`.
async fn serials_of(
    ctl: &Ctl,
    key: &BoxKey,
    node: &azlin_proto::control::Node,
) -> Result<Vec<String>, String> {
    let rows = ctl
        .client
        .query(
            "select node_id, reported_at, body, serials_sealed, sig from node_inventory where node_id = ?",
            args![node.id],
        )
        .await
        .map_err(|e| format!("its report could not be read ({e:#})"))?;
    let r = rows
        .first()
        .ok_or_else(|| "it never reported its disks".to_string())?;
    let unreadable = |e: azlin_proto::hrana::ColumnError| format!("its report: {e}");
    let row = InventoryRow {
        node_id: u64::try_from(node.id).map_err(|_| "its id is negative".to_string())?,
        reported_at: r.int("reported_at").map_err(unreadable)?,
        body: r.text("body").map_err(unreadable)?,
        serials_sealed: r
            .opt_text("serials_sealed")
            .map_err(unreadable)?
            .filter(|s| !s.is_empty()),
        sig: r.text("sig").map_err(unreadable)?,
    };
    row.verify(&node.sign_pubkey)
        .map_err(|e| format!("its report: {e}"))?;
    let sealed = row
        .serials_sealed
        .as_deref()
        .ok_or_else(|| "its report holds no serials (it knew no inventory key)".to_string())?;
    let plain = key
        .unseal_b64(sealed)
        .map_err(|e| format!("its serials do not open with this computer's inventory key ({e})"))?;
    let by_tag: BTreeMap<String, String> =
        serde_json::from_slice(&plain).map_err(|e| format!("its serials: {e}"))?;
    Ok(by_tag.into_values().collect())
}

/// The serials of every node of the registry but `except` (the nodes whose own disks may be on the
/// server). A serial two nodes report is no identity and is left out, said; so is one under
/// [`MIN_SERIAL`] characters. Never fails: whatever could not be read is in `unchecked`.
pub async fn serials_of_other_nodes(ctl: &Ctl, env: &str, except: &[&str]) -> OtherSerials {
    let mut out = OtherSerials::default();
    let key = match inventory_key(env, false) {
        Ok(Some(k)) => k,
        Ok(None) => {
            out.unchecked.push("this computer holds no inventory key, so the disks are not compared with the other nodes' serials".to_string());
            return out;
        }
        Err(e) => {
            out.unchecked.push(format!(
                "the inventory key could not be read ({e:#}), so the disks are not compared with the other nodes' serials"
            ));
            return out;
        }
    };
    let nodes = match ctl.nodes(None).await {
        Ok(n) => n,
        Err(e) => {
            out.unchecked.push(format!(
                "the nodes could not be listed ({e:#}), so the disks are not compared with their serials"
            ));
            return out;
        }
    };
    let mut seen: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for n in nodes.iter().filter(|n| !except.contains(&n.name.as_str())) {
        match serials_of(ctl, &key, n).await {
            Ok(list) => {
                let mut short = 0usize;
                for serial in list.iter().map(|s| normal_serial(s)) {
                    if serial.len() >= MIN_SERIAL {
                        seen.entry(serial).or_default().push(n.name.clone());
                    } else {
                        short += 1;
                    }
                }
                // said, not dropped: a node whose serials are all short is not compared at all,
                // and the wall must not look active for it (X-DELTA-OPS-CMD-34)
                if short > 0 {
                    out.unchecked.push(format!(
                        "{}: {short} disk serial(s) under {MIN_SERIAL} characters name no disk and are not compared{}",
                        n.name,
                        if short == list.len() {
                            " (none of its disks is compared)"
                        } else {
                            ""
                        }
                    ));
                }
            }
            Err(why) => out
                .unchecked
                .push(format!("{}'s disks are not compared: {why}", n.name)),
        }
    }
    for (serial, owners) in seen {
        match owners.as_slice() {
            [one] => out.serials.push((one.clone(), serial)),
            many => out.unchecked.push(format!(
                "serial {serial} is reported by {}: it names no disk, and is not compared",
                many.join(", ")
            )),
        }
    }
    out
}

/// `server status` / `server confirm`: the report, the configuration check, what the draft holds.
#[derive(Debug, Clone, Serialize)]
pub struct ServerDoc {
    /// The server and its name.
    pub server: ServerId,
    pub name: String,
    /// No report yet: the wizard's "waiting for the node".
    pub waiting: bool,
    /// When it reported, on its clock, and what (verified with its node key).
    pub reported_at: Option<azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>>,
    pub inventory: Option<Inventory>,
    /// The configuration check and its worst level.
    pub check: Vec<hwcheck::Row>,
    pub worst: Option<Level>,
    /// The disks `confirm` put into the draft, refused, or found known.
    pub confirmed: Option<Confirmed>,
    /// The server's disks in the draft: id, tag, state, weight.
    pub disks: Vec<serde_json::Value>,
}

/// A check row's mark in text output: `ok  `, `WARN`, `FAIL`.
pub fn mark(level: Level) -> &'static str {
    match level {
        Level::Green => "ok  ",
        Level::Amber => "WARN",
        Level::Red => "FAIL",
    }
}

pub fn server_text(d: &ServerDoc) -> String {
    if d.waiting {
        return format!(
            "server {} ({}): waiting for its first hardware report\n",
            d.name, d.server
        );
    }
    let mut t = String::new();
    if let Some(inv) = &d.inventory {
        t.push_str(&format!(
            "server {} ({}): {} data disks found, {} GB RAM, release {}\n",
            d.name,
            d.server,
            inv.data_disks().count(),
            inv.ram_bytes / 1_000_000_000,
            inv.release
        ));
    }
    for r in &d.check {
        t.push_str(&format!("  [{}] {}\n", mark(r.level), r.title));
        if r.level != Level::Green {
            t.push_str(&format!("         {}\n         fix: {}\n", r.detail, r.fix));
        }
    }
    if let Some(c) = &d.confirmed {
        t.push_str(&format!(
            "{} disks into burn-in, {} refused, {} known\n",
            c.added.len(),
            c.refused.len(),
            c.known.len()
        ));
        for r in &c.refused {
            t.push_str(&format!("  refused {} ({}): {}\n", r.dev, r.model, r.why));
        }
    }
    t
}

fn disks_json(d: &Draft, server: ServerId) -> Vec<serde_json::Value> {
    d.map
        .disks_of(server)
        .map(|k| json!({ "id": k.id, "tag": k.tag, "state": k.state, "weight_milli": k.weight_milli, "capacity_gb": k.capacity_gb }))
        .collect()
}

/// `server status <id>` (and the body of `confirm`): the report and the check.
pub async fn status(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    server: ServerId,
) -> anyhow::Result<ServerDoc> {
    let (d, _) = map::draft(ctl, env, cluster).await?;
    let name = d
        .map
        .server(server)
        .map(|s| s.name.clone())
        .unwrap_or_else(|| format!("n{server}"));
    let Some((inv, _, at)) = report(ctl, env, server).await? else {
        return Ok(ServerDoc {
            server,
            name,
            waiting: true,
            reported_at: None,
            inventory: None,
            check: Vec::new(),
            worst: None,
            confirmed: None,
            disks: disks_json(&d, server),
        });
    };
    let devices = profile_devices(ctl, server).await?;
    let check = check_rows(&d, server, &inv, devices.as_deref());
    Ok(ServerDoc {
        server,
        name,
        waiting: false,
        reported_at: Some(azlin_proto::units::UnixSecs::new(at)),
        worst: Some(hwcheck::worst(&check)),
        check,
        inventory: Some(inv),
        confirmed: None,
        disks: disks_json(&d, server),
    })
}

/// The check against the map as it will be once the server's admitted disks are in.
fn check_rows(
    d: &Draft,
    server: ServerId,
    inv: &Inventory,
    profile_devices: Option<&str>,
) -> Vec<hwcheck::Row> {
    let mut prospective = d.clone();
    // a server the draft does not hold yet only lacks its prospective disks: the check still
    // runs, and its rule row says the server has no disks in the map
    if let Err(e) = map::confirm_server(&mut prospective, server, inv, &BTreeMap::new()) {
        say!("server {server}: {e}");
    }
    for k in prospective
        .map
        .disks
        .iter_mut()
        .filter(|k| k.server == server)
    {
        if k.state == DiskState::BurnIn || k.state == DiskState::New {
            k.state = DiskState::In;
        }
    }
    let cx = hwcheck::Context {
        map: Some(&prospective.map),
        server: Some(server),
        fill_permille: None,
        current_release: None,
        profile_devices,
    };
    hwcheck::check(inv, &cx)
}

/// The device lines of the server's hardware profile (`hw_profiles.devices` of the profile its
/// node row names); None when it names none.
async fn profile_devices(ctl: &Ctl, server: ServerId) -> anyhow::Result<Option<String>> {
    Ok(ctl
        .rows(
            "select h.devices from nodes n join hw_profiles h on h.slug = n.profile where n.id = ?",
            args![i64::from(server)],
        )
        .await
        .unwrap_or_default()
        .first()
        .and_then(|r| r.get("devices").cloned()))
}

/// `server confirm <id>`.
pub async fn confirm(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    server: ServerId,
    dry_run: bool,
) -> anyhow::Result<ServerDoc> {
    let (mut d, _) = map::draft(ctl, env, cluster).await?;
    let Some((inv, serials, at)) = report(ctl, env, server).await? else {
        return Err(out::err(out::NOT_FOUND, format!("server {server} has not reported its hardware yet (boot it with the instructions of `server add`)")));
    };
    let devices = profile_devices(ctl, server).await?;
    let check = check_rows(&d, server, &inv, devices.as_deref());
    if let Some(r) = hwcheck::blocks_confirm(&check) {
        return Err(out::err(
            out::REFUSED,
            format!(
                "server {server}: {} ({}): no disks are taken while it is red",
                r.title, r.fix
            ),
        ));
    }
    let confirmed = map::confirm_server(&mut d, server, &inv, &serials)?;
    if !dry_run {
        let key = inventory_key_announced(ctl, env).await?;
        for (_, tag, _) in &confirmed.added {
            let model = inv
                .disks
                .iter()
                .find(|x| &x.tag == tag)
                .map(|x| x.model.clone())
                .unwrap_or_default();
            let info = DiskInfo {
                serial: serials.get(tag).cloned().unwrap_or_default(),
                model,
                notes: String::new(),
            };
            put_sealed(
                ctl,
                "operator_inventory",
                &format!("disk:{tag}"),
                "disk",
                Some(i64::from(server)),
                Some(tag.as_str()),
                &seal_json(&key, &info)?,
            )
            .await?;
        }
        map::save_draft(env, &d)?;
    }
    Ok(ServerDoc {
        server,
        name: d
            .map
            .server(server)
            .map(|s| s.name.clone())
            .unwrap_or_default(),
        waiting: false,
        reported_at: Some(azlin_proto::units::UnixSecs::new(at)),
        worst: Some(hwcheck::worst(&check)),
        check,
        inventory: Some(inv),
        confirmed: Some(confirmed),
        disks: disks_json(&d, server),
    })
}

/// `server drain` / `server remove` / `disk state` and friends: a draft edit with its plan.
pub async fn edit(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    what: &str,
    dry_run: bool,
    change: impl FnOnce(
        &mut Draft,
        Option<&azlin_proto::placement::ClusterMap>,
    ) -> anyhow::Result<String>,
) -> anyhow::Result<Action> {
    let (mut d, published) = map::draft(ctl, env, cluster).await?;
    let said = change(&mut d, published.as_ref())?;
    let ev = map::evidence(ctl, env, &d).await?;
    let plan = map::plan_doc(
        published.as_ref(),
        &d,
        &ev,
        map::stored_bytes(ctl).await?,
        map::DEFAULT_LINK_BYTES_PER_SEC,
    );
    let mut a = Action::new(what, dry_run, said);
    a.steps = vec![
        "change the map draft".to_string(),
        "`azctl map plan` shows the moves; `azctl map apply` publishes them".to_string(),
    ];
    a.warnings = plan.warnings.clone();
    a.details = serde_json::to_value(&plan)?;
    if !dry_run {
        map::save_draft(env, &d)?;
        a.finish(json!({ "draft_epoch": d.map.epoch }));
    }
    Ok(a)
}

/// `server adopt`: a node that is registered already (a running fleet, the dev stack) joins the
/// map draft as waiting, with its dialing details from its `nodes` row.
pub async fn adopt(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    server: ServerId,
    dc: &str,
    metro: &str,
) -> anyhow::Result<serde_json::Value> {
    let node = ctl
        .nodes(None)
        .await?
        .into_iter()
        .find(|n| n.id == i64::from(server))
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no node {server}")))?;
    let (mut d, _) = map::draft(ctl, env, cluster).await?;
    let dc_id = map::ensure_dc(&mut d.map, dc, metro);
    map::put_server(&mut d.map, map::server_from_node(&node, dc_id))?;
    if !d.pending.iter().any(|p| p.id == server) && d.map.disks_of(server).next().is_none() {
        d.pending.push(PendingServer {
            id: server,
            name: node.name.clone(),
            dc: dc_id,
            added_at: now(),
        });
    }
    map::save_draft(env, &d)?;
    Ok(json!({ "server": server, "name": node.name, "dc": dc_id, "draft_epoch": d.map.epoch }))
}

/// `server list`: every server of the draft with its disk counts and whether it reported.
pub async fn list(ctl: &Ctl, env: &str, cluster: &str) -> anyhow::Result<serde_json::Value> {
    let (d, published) = map::draft(ctl, env, cluster).await?;
    let reported = ctl
        .rows("select node_id, reported_at from node_inventory", vec![])
        .await
        .unwrap_or_default();
    let servers: Vec<serde_json::Value> = map::summaries(&d)
        .into_iter()
        .map(|s| {
            let at = reported
                .iter()
                .find(|r| r.get("node_id").map(String::as_str) == Some(s.id.to_string().as_str()))
                .and_then(|r| r.get("reported_at"))
                .and_then(|v| v.parse::<i64>().ok());
            json!({ "server": s, "reported_at": at })
        })
        .collect();
    Ok(json!({
        "cluster": cluster,
        "published_epoch": published.map(|m| m.epoch),
        "draft_epoch": d.map.epoch,
        "servers": servers,
        "refused_disks": d.refused,
    }))
}

#[cfg(test)]
#[path = "servers_serials_tests.rs"]
mod serials_tests;
