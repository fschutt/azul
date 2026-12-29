//! `azctl locate`: where data lies. `locate object <bucket> <key>` names, for every chunk of
//! the object's newest version, the six shards' disks, servers and datacenters as the map
//! places them, what the nodes actually hold, how far that is spread against the rule, and
//! whether the off-site copy has the version; `locate chunk <id>` does it for one chunk;
//! `locate disk <node> <disk>` lists the shards a disk holds. The operator's proof, after a
//! test upload, that the data landed on separate disks (and servers, and datacenters, as the
//! stage allows) and is backed up. AzCtl's Disks / Locate page shows the same documents
//! (`--json`). No data leaves the servers: the nodes are asked what they hold, not for bytes.

use std::time::Duration;

use azlin_proto::admin_doc::{OffsiteLocate, PgDiskList, PgDiskRequest, PgObjectDoc};
use azlin_proto::control::Node;
use azlin_proto::placement::locate::{locate as place_chunk, ChunkPlace, ChunkWhere, Spread};
use azlin_proto::placement::{ClusterMap, Placer};
use clap::Subcommand;
use serde::Serialize;
use serde_json::json;

use super::ops::Ops;
use super::signed::Signed;
use super::{health, map, out, sites};

/// How long a node may take to ask its peers' disks about one chunk.
const LOCATE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Subcommand, Debug)]
pub enum LocateCmd {
    /// Every chunk of an object's newest version: its shards' disks, servers and datacenters,
    /// what the nodes hold, the spread against the rule, and the off-site copy.
    Object {
        bucket: String,
        key: String,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// One chunk by its id (32 hex digits).
    Chunk {
        chunk: String,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// The live shards a disk holds (`<node> <disk tag or id>`), a page at a time.
    Disk {
        node: String,
        disk: String,
        #[arg(long, default_value_t = 200)]
        limit: u32,
        /// Continue from this placement group (the last answer's `next_pg`).
        #[arg(long)]
        after_pg: Option<u32>,
        /// With `--after-pg` and `--after-pos`: continue after this shard of the group (the last
        /// answer's `next_chunk`), for a group with more shards on the disk than a page.
        #[arg(long)]
        after_chunk: Option<String>,
        /// The position of the shard `--after-chunk` names (the last answer's `next_pos`).
        #[arg(long)]
        after_pos: Option<u8>,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
}

/// Where a `locate disk` page continues: the last answer's `next_pg`, with its `next_chunk` and
/// `next_pos` when the page ended inside a group (REVIEW28 B6-9: `--after-pg` alone restarted a
/// group with more shards than a page from its first shard, for ever).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiskAfter {
    pub pg: Option<u32>,
    pub chunk: Option<String>,
    pub pos: Option<u8>,
}

/// The map's rule, the two numbers an operator compares the spread with.
#[derive(Debug, Clone, Serialize)]
pub struct RuleDoc {
    pub name: String,
    pub max_per_dc: u8,
    pub max_per_server: u8,
}

/// One shard position: where the map puts it and what the node found there.
#[derive(Debug, Clone, Serialize)]
pub struct ShardDoc {
    pub pos: u8,
    pub disk: u32,
    pub disk_tag: String,
    pub server: u32,
    pub server_name: String,
    pub dc: u32,
    pub dc_name: String,
    /// `ok`, `substitute`, `missing`, `unreachable`; `unknown` when no node answered.
    pub state: String,
    /// The disk that holds a live copy (the home, or a substitute).
    pub at: Option<u32>,
    pub len: Option<u32>,
}

/// One chunk: its group, its six positions, the spread, and what the nodes hold.
#[derive(Debug, Clone, Serialize)]
pub struct ChunkDoc {
    pub chunk: String,
    pub pg: u32,
    /// Bytes of object data in it (an object's chunk; none for a bare chunk id).
    pub len: Option<u32>,
    pub shards: Vec<ShardDoc>,
    pub spread: Spread,
    pub relax: u8,
    /// Every shard at its home.
    pub whole: bool,
    /// At least four shards held.
    pub readable: bool,
    /// The server asked (the one that acts for the group).
    pub asked: Option<String>,
    pub errors: Vec<String>,
}

/// The whole object in numbers: every chunk whole and within the rule is the proof.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Summary {
    pub chunks: usize,
    pub whole: usize,
    pub readable: usize,
    pub rule_kept: usize,
    /// Distinct disks, servers and datacenters over every chunk's six positions.
    pub disks: usize,
    pub servers: usize,
    pub datacenters: usize,
}

impl Summary {
    /// Every chunk is whole and keeps the rule.
    #[must_use]
    pub fn ok(&self) -> bool {
        self.chunks > 0 && self.whole == self.chunks && self.rule_kept == self.chunks
    }
}

/// The off-site copy's answer for the object's version.
#[derive(Debug, Clone, Serialize)]
pub struct OffsiteDoc {
    /// The node asked (the copier).
    pub node: String,
    pub target: Option<String>,
    pub version: Option<u64>,
    /// None: not known (no `[offsite]` url on the node, or the target did not answer).
    pub present: Option<bool>,
    pub detail: String,
}

/// `azctl locate object`.
#[derive(Debug, Clone, Serialize)]
pub struct ObjectDoc {
    pub cluster: String,
    pub epoch: u64,
    pub rule: RuleDoc,
    pub bucket: String,
    pub key: String,
    pub version: u64,
    pub size: u64,
    pub deleted_at: Option<i64>,
    /// The node that knew the object.
    pub node: String,
    pub chunks: Vec<ChunkDoc>,
    pub offsite: Option<OffsiteDoc>,
    pub summary: Summary,
    pub errors: Vec<String>,
}

/// `azctl locate chunk`.
#[derive(Debug, Clone, Serialize)]
pub struct ChunkOnlyDoc {
    pub cluster: String,
    pub epoch: u64,
    pub rule: RuleDoc,
    pub chunk: ChunkDoc,
}

/// One live shard on a disk.
#[derive(Debug, Clone, Serialize)]
pub struct DiskShardDoc {
    pub pg: u32,
    pub chunk: String,
    pub pos: u8,
    pub len: u32,
    pub epoch: u64,
}

/// `azctl locate disk`.
#[derive(Debug, Clone, Serialize)]
pub struct DiskDoc {
    pub cluster: String,
    pub epoch: u64,
    pub node: String,
    pub disk: u32,
    pub disk_tag: String,
    pub total_shards: u64,
    /// Placement groups with at least one shard on the disk.
    pub groups: u64,
    pub shown: usize,
    pub more: bool,
    pub next_pg: Option<u32>,
    /// With `next_pos`: the page ended inside `next_pg`, after this shard (a chunk id, hex).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_chunk: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_pos: Option<u8>,
    pub entries: Vec<DiskShardDoc>,
    pub errors: Vec<String>,
}

fn rule_doc(m: &ClusterMap) -> RuleDoc {
    let rule = m.rule();
    RuleDoc {
        name: rule.name().to_string(),
        max_per_dc: rule.max_per_dc,
        max_per_server: rule.max_per_server,
    }
}

/// The published map and the nodes of its servers.
async fn fleet(ops: &Ops, cluster: &str) -> anyhow::Result<(ClusterMap, Vec<Signed<Node>>)> {
    let Some((_, m)) = map::published(&ops.ctl, &ops.env, cluster).await? else {
        return Err(out::err(
            out::NOT_FOUND,
            format!("cluster {cluster} has no published map (`azctl map apply`)"),
        ));
    };
    let nodes = ops
        .ctl
        .nodes(None)
        .await?
        .into_iter()
        .filter(|n| m.members().any(|s| i64::from(s.id) == n.id))
        .collect();
    Ok((m, nodes))
}

fn node_of(nodes: &[Signed<Node>], server: u32) -> Option<&Signed<Node>> {
    nodes.iter().find(|n| n.id == i64::from(server))
}

/// The map's placement and the node's answer, joined per position.
fn merge(
    place: ChunkPlace,
    found: Option<&ChunkWhere>,
    len: Option<u32>,
    asked: Option<String>,
    mut errors: Vec<String>,
) -> ChunkDoc {
    if let Some(w) = found {
        errors.extend(w.errors.iter().cloned());
    }
    let shards: Vec<ShardDoc> = place
        .shards
        .iter()
        .map(|p| {
            let f = found.and_then(|w| w.shards.iter().find(|s| s.pos == p.pos));
            ShardDoc {
                pos: p.pos,
                disk: p.disk,
                disk_tag: p.disk_tag.clone(),
                server: p.server,
                server_name: p.server_name.clone(),
                dc: p.dc,
                dc_name: p.dc_name.clone(),
                state: f.map_or_else(|| "unknown".to_string(), |s| s.state.clone()),
                at: f.and_then(|s| s.at),
                len: f.and_then(|s| s.len),
            }
        })
        .collect();
    let whole = found.is_some_and(ChunkWhere::whole);
    let readable = found.is_some_and(ChunkWhere::readable);
    ChunkDoc {
        chunk: place.chunk,
        pg: place.pg,
        len,
        shards,
        spread: place.spread,
        relax: place.relax,
        whole,
        readable,
        asked,
        errors,
    }
}

/// Where `chunk` lies: the map's placement, and what the server acting for its group holds.
async fn where_chunk(
    ops: &Ops,
    m: &ClusterMap,
    placer: &Placer,
    nodes: &[Signed<Node>],
    chunk: [u8; 16],
    len: Option<u32>,
) -> anyhow::Result<ChunkDoc> {
    let place =
        place_chunk(m, placer, &chunk).map_err(|e| out::err(out::NOT_FOUND, e.to_string()))?;
    let acting = health::acting_server(m, place.pg);
    let node = acting.and_then(|a| node_of(nodes, a));
    let mut errors = Vec::new();
    let mut found = None;
    match node {
        Some(n) => {
            let body = json!({ "chunk": place.chunk });
            match sites::admin_post_with(ops, n, "/admin/pg/locate", body, LOCATE_TIMEOUT).await {
                Ok(text) => match serde_json::from_str::<ChunkWhere>(&text) {
                    Ok(w) => found = Some(w),
                    Err(e) => {
                        errors.push(format!("{}: an answer that does not parse: {e}", n.name))
                    }
                },
                Err(e) => errors.push(format!("{}: {e}", n.name)),
            }
        }
        None => errors.push(format!("group {}: no node acts for it", place.pg)),
    }
    Ok(merge(
        place,
        found.as_ref(),
        len,
        node.map(|n| n.name.clone()),
        errors,
    ))
}

/// The numbers over every chunk.
pub fn summary(chunks: &[ChunkDoc]) -> Summary {
    let mut disks = Vec::new();
    let mut servers = Vec::new();
    let mut dcs = Vec::new();
    for c in chunks {
        for s in &c.shards {
            if !disks.contains(&s.disk) {
                disks.push(s.disk);
            }
            if !servers.contains(&s.server) {
                servers.push(s.server);
            }
            if !dcs.contains(&s.dc) {
                dcs.push(s.dc);
            }
        }
    }
    Summary {
        chunks: chunks.len(),
        whole: chunks.iter().filter(|c| c.whole).count(),
        readable: chunks.iter().filter(|c| c.readable).count(),
        rule_kept: chunks.iter().filter(|c| c.spread.rule_kept).count(),
        disks: disks.len(),
        servers: servers.len(),
        datacenters: dcs.len(),
    }
}

fn chunk_bytes(hex: &str) -> anyhow::Result<[u8; 16]> {
    azlin_proto::hex_decode(hex.trim())
        .and_then(|v| <[u8; 16]>::try_from(v).ok())
        .ok_or_else(|| out::err(out::USAGE, format!("{hex}: a chunk id is 32 hex digits")))
}

/// `azctl locate object <bucket> <key>`.
pub async fn object(
    ops: &Ops,
    cluster: &str,
    bucket: &str,
    key: &str,
) -> anyhow::Result<ObjectDoc> {
    let (m, nodes) = fleet(ops, cluster).await?;
    let placer = Placer::new(&m);
    // any server of the block holds the metadata; the first that knows the object answers
    let mut errors = Vec::new();
    let mut known: Option<(&Signed<Node>, PgObjectDoc)> = None;
    for n in &nodes {
        let body = json!({ "bucket": bucket, "key": key });
        // a node that does not know the object answers 404 with why: that comes back as Err
        match sites::admin_post(ops, n, "/admin/pg/object", body).await {
            Ok(text) => match serde_json::from_str::<PgObjectDoc>(&text) {
                Ok(v) => {
                    known = Some((n, v));
                    break;
                }
                Err(e) => errors.push(format!("{}: an answer that does not parse: {e}", n.name)),
            },
            Err(e) => errors.push(format!("{}: {e}", n.name)),
        }
    }
    let Some((node, meta)) = known else {
        return Err(out::err(
            out::NOT_FOUND,
            format!("{bucket}/{key}: no server knows it ({})", errors.join("; ")),
        ));
    };
    let mut chunks = Vec::new();
    for c in &meta.chunks {
        let id = c.chunk.as_str();
        let len = Some(c.len);
        if !c.placed {
            errors.push(format!(
                "chunk {id}: a block chunk (its pieces are not placed by the map)"
            ));
            continue;
        }
        match chunk_bytes(id) {
            Ok(bytes) => chunks.push(where_chunk(ops, &m, &placer, &nodes, bytes, len).await?),
            Err(e) => errors.push(e.to_string()),
        }
    }
    let offsite = match sites::admin_post(
        ops,
        node,
        "/admin/offsite/locate",
        json!({ "bucket": bucket, "key": key }),
    )
    .await
    {
        Ok(text) => match serde_json::from_str::<OffsiteLocate>(&text) {
            Ok(v) => Some(OffsiteDoc {
                node: node.name.clone(),
                target: v.target,
                version: Some(v.version),
                present: v.present,
                detail: v.detail,
            }),
            Err(e) => {
                errors.push(format!(
                    "{}: the off-site copy's answer does not parse: {e}",
                    node.name
                ));
                None
            }
        },
        Err(e) => {
            errors.push(format!(
                "{}: the off-site copy was not asked: {e}",
                node.name
            ));
            None
        }
    };
    let summary = summary(&chunks);
    Ok(ObjectDoc {
        cluster: cluster.to_string(),
        epoch: m.epoch,
        rule: rule_doc(&m),
        bucket: bucket.to_string(),
        key: key.to_string(),
        version: meta.version,
        size: meta.size.get(),
        deleted_at: meta.deleted_at.map(azlin_proto::units::UnixSecs::get),
        node: node.name.clone(),
        chunks,
        offsite,
        summary,
        errors,
    })
}

/// `azctl locate chunk <id>`.
pub async fn chunk(ops: &Ops, cluster: &str, hex: &str) -> anyhow::Result<ChunkOnlyDoc> {
    let bytes = chunk_bytes(hex)?;
    let (m, nodes) = fleet(ops, cluster).await?;
    let placer = Placer::new(&m);
    let chunk = where_chunk(ops, &m, &placer, &nodes, bytes, None).await?;
    Ok(ChunkOnlyDoc {
        cluster: cluster.to_string(),
        epoch: m.epoch,
        rule: rule_doc(&m),
        chunk,
    })
}

/// The body of `POST /admin/pg/disk` for `disk`: the type the node reads, so a field the node
/// does not know cannot be sent (REVIEW28 B6-9).
pub fn disk_body(disk: u32, limit: u32, after: &DiskAfter) -> serde_json::Value {
    json!(PgDiskRequest {
        disk,
        limit: Some(limit),
        after_pg: after.pg,
        after_chunk: after.chunk.clone(),
        after_pos: after.pos,
    })
}

/// `azctl locate disk <node> <disk>`: `disk` is the map's tag or id.
pub async fn disk(
    ops: &Ops,
    cluster: &str,
    node: &str,
    disk: &str,
    limit: u32,
    after: DiskAfter,
) -> anyhow::Result<DiskDoc> {
    let (m, nodes) = fleet(ops, cluster).await?;
    let n = nodes
        .iter()
        .find(|n| n.name == node)
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("{node}: no such node in the map")))?;
    let d = m
        .disks
        .iter()
        .find(|d| i64::from(d.server) == n.id && (d.tag == disk || d.id.to_string() == disk))
        .ok_or_else(|| {
            out::err(
                out::NOT_FOUND,
                format!("{node} has no disk {disk} in the map"),
            )
        })?;
    let body = disk_body(d.id, limit, &after);
    // a refusal (no shard disks, no map) comes back as Err with the node's reason
    let text = sites::admin_post_with(ops, n, "/admin/pg/disk", body, LOCATE_TIMEOUT)
        .await
        .map_err(|e| out::err(out::UNREACHABLE, format!("{node}: {e:#}")))?;
    let v: PgDiskList = serde_json::from_str(&text)
        .map_err(|e| out::err(out::UNREACHABLE, format!("{node}: /admin/pg/disk: {e}")))?;
    let entries = v
        .entries
        .iter()
        .map(|e| DiskShardDoc {
            pg: e.pg,
            chunk: e.chunk.clone(),
            pos: e.pos,
            len: e.len,
            epoch: e.epoch,
        })
        .collect::<Vec<_>>();
    Ok(DiskDoc {
        cluster: cluster.to_string(),
        epoch: m.epoch,
        node: node.to_string(),
        disk: d.id,
        disk_tag: d.tag.clone(),
        total_shards: v.total_shards,
        groups: v.groups,
        shown: entries.len(),
        more: v.more,
        next_pg: v.next_pg,
        next_chunk: v.next_chunk,
        next_pos: v.next_pos,
        entries,
        errors: v.errors,
    })
}

fn chunk_lines(c: &ChunkDoc, t: &mut String) {
    let s = &c.spread;
    t.push_str(&format!(
        "  chunk {} (group {}): {} on {} disks, {} servers, {} datacenters; {}\n",
        &c.chunk[..8.min(c.chunk.len())],
        c.pg,
        if c.whole {
            "whole"
        } else if c.readable {
            "readable, not whole"
        } else {
            "NOT READABLE"
        },
        s.disks,
        s.servers,
        s.datacenters,
        if s.rule_kept {
            "the rule holds"
        } else {
            "the rule is NOT kept"
        }
    ));
    for sh in &c.shards {
        t.push_str(&format!(
            "    {}: {}/{} ({}) {}{}\n",
            sh.pos,
            sh.server_name,
            sh.disk_tag,
            sh.dc_name,
            sh.state,
            sh.at
                .filter(|a| *a != sh.disk)
                .map(|a| format!(" on disk {a}"))
                .unwrap_or_default()
        ));
    }
    for e in &c.errors {
        t.push_str(&format!("    {e}\n"));
    }
}

pub fn object_text(d: &ObjectDoc) -> String {
    let s = &d.summary;
    let mut t = format!(
        "{}/{} version {} ({} bytes), cluster {} epoch {}, rule {} ({} per datacenter, {} per server)\n",
        d.bucket, d.key, d.version, d.size, d.cluster, d.epoch, d.rule.name, d.rule.max_per_dc, d.rule.max_per_server
    );
    t.push_str(&format!(
        "{} chunks: {} whole, {} readable, {} keep the rule; over {} disks, {} servers, {} datacenters\n",
        s.chunks, s.whole, s.readable, s.rule_kept, s.disks, s.servers, s.datacenters
    ));
    match &d.offsite {
        Some(o) => t.push_str(&format!(
            "off-site copy ({}): {}{}\n",
            o.target.as_deref().unwrap_or("no url"),
            match o.present {
                Some(true) => "present",
                Some(false) => "MISSING",
                None => "not known",
            },
            if o.detail.is_empty() {
                String::new()
            } else {
                format!(" - {}", o.detail)
            }
        )),
        None => t.push_str("off-site copy: not asked\n"),
    }
    for c in &d.chunks {
        chunk_lines(c, &mut t);
    }
    for e in &d.errors {
        t.push_str(&format!("  {e}\n"));
    }
    t
}

pub fn chunk_text(d: &ChunkOnlyDoc) -> String {
    let mut t = format!(
        "cluster {} epoch {}, rule {} ({} per datacenter, {} per server)\n",
        d.cluster, d.epoch, d.rule.name, d.rule.max_per_dc, d.rule.max_per_server
    );
    chunk_lines(&d.chunk, &mut t);
    t
}

/// The flags that continue a `locate disk` listing after `d`'s page; none when the node named no
/// place to continue from (a flag of group 0 would list the disk from its start again).
fn disk_after_flags(d: &DiskDoc) -> Option<String> {
    let mut flags = format!("--after-pg {}", d.next_pg?);
    if let (Some(chunk), Some(pos)) = (&d.next_chunk, d.next_pos) {
        flags.push_str(&format!(" --after-chunk {chunk} --after-pos {pos}"));
    }
    Some(flags)
}

pub fn disk_text(d: &DiskDoc) -> String {
    let mut t = format!(
        "{}/{} (disk {}): {} live shards in {} groups; {} shown{}\n",
        d.node,
        d.disk_tag,
        d.disk,
        d.total_shards,
        d.groups,
        d.shown,
        if d.more {
            match disk_after_flags(d) {
                Some(flags) => format!(", more from {flags}"),
                None => ", more (the node named no place to continue from)".to_string(),
            }
        } else {
            String::new()
        }
    );
    for e in &d.entries {
        t.push_str(&format!(
            "  group {} chunk {} position {}: {} bytes, epoch {}\n",
            e.pg,
            &e.chunk[..8.min(e.chunk.len())],
            e.pos,
            e.len,
            e.epoch
        ));
    }
    for e in &d.errors {
        t.push_str(&format!("  {e}\n"));
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use azlin_proto::placement::locate::{ShardFound, ShardPlace};

    fn place(disks: [u32; 6]) -> ChunkPlace {
        ChunkPlace {
            chunk: "ab".repeat(16),
            pg: 7,
            shards: disks
                .iter()
                .enumerate()
                .map(|(i, d)| ShardPlace {
                    pos: i as u8,
                    disk: *d,
                    disk_tag: format!("azlin-data{d}"),
                    server: 1 + d / 12,
                    server_name: format!("ams1-s{}", 1 + d / 12),
                    dc: 1,
                    dc_name: "ams1".into(),
                })
                .collect(),
            spread: Spread {
                disks: 6,
                servers: 1,
                datacenters: 1,
                max_per_disk: 1,
                max_per_server: 6,
                max_per_dc: 6,
                rule_kept: true,
            },
            relax: 0,
        }
    }

    fn found(states: [&str; 6]) -> ChunkWhere {
        ChunkWhere {
            pg: 7,
            chunk: "ab".repeat(16),
            epoch: 4,
            shards: states
                .iter()
                .enumerate()
                .map(|(i, st)| ShardFound {
                    pos: i as u8,
                    home: Some(i as u32 + 1),
                    at: (*st == "ok").then_some(i as u32 + 1),
                    state: (*st).to_string(),
                    len: None,
                    written_at: None,
                })
                .collect(),
            errors: Vec::new(),
        }
    }

    #[test]
    fn the_map_s_placement_and_the_node_s_answer_join_per_position() {
        let w = found(["ok", "ok", "missing", "ok", "ok", "ok"]);
        let c = merge(
            place([1, 2, 3, 4, 5, 6]),
            Some(&w),
            Some(4096),
            Some("ams1-s1".into()),
            Vec::new(),
        );
        assert_eq!(c.shards.len(), 6);
        assert_eq!(c.shards[2].state, "missing");
        assert_eq!(c.shards[2].at, None);
        assert_eq!(c.shards[0].at, Some(1));
        assert!(!c.whole && c.readable, "five held: readable, not whole");
        assert_eq!(c.asked.as_deref(), Some("ams1-s1"));
        let none = merge(
            place([1, 2, 3, 4, 5, 6]),
            None,
            None,
            None,
            vec!["no node".into()],
        );
        assert!(none.shards.iter().all(|s| s.state == "unknown"));
        assert!(!none.whole && !none.readable);
    }

    #[test]
    fn the_summary_counts_distinct_disks_servers_and_datacenters_over_every_chunk() {
        let a = merge(
            place([1, 2, 3, 4, 5, 6]),
            Some(&found(["ok"; 6])),
            None,
            None,
            Vec::new(),
        );
        let b = merge(
            place([4, 5, 6, 13, 14, 15]),
            Some(&found(["ok", "ok", "ok", "ok", "missing", "ok"])),
            None,
            None,
            Vec::new(),
        );
        let s = summary(&[a, b]);
        assert_eq!((s.chunks, s.whole, s.readable, s.rule_kept), (2, 1, 2, 2));
        assert_eq!((s.disks, s.servers, s.datacenters), (9, 2, 1));
        assert!(!s.ok(), "one chunk is not whole");
        assert!(Summary {
            chunks: 1,
            whole: 1,
            readable: 1,
            rule_kept: 1,
            ..Summary::default()
        }
        .ok());
        assert!(!Summary::default().ok(), "no chunks is no proof");
    }

    /// REVIEW28 B6-9: `azctl locate disk` could not continue past a group with more shards on the
    /// disk than a page: its request carried the group only. The request is the node's own type, with
    /// the shard the last page ended on, and the text of a truncated page prints the flags that
    /// continue it. RED by reasoning: the old body was a literal with `after_pg` alone and the
    /// hint had `--after-pg` alone.
    #[test]
    fn b6_9_a_locate_disk_page_carries_its_place_inside_a_group() {
        let after = DiskAfter {
            pg: Some(7),
            chunk: Some("ab".repeat(16)),
            pos: Some(3),
        };
        let body = disk_body(5, 200, &after);
        // the node reads it as the type it is
        let read: PgDiskRequest = serde_json::from_value(body.clone()).unwrap();
        assert_eq!(
            read,
            PgDiskRequest {
                disk: 5,
                limit: Some(200),
                after_pg: Some(7),
                after_chunk: Some("ab".repeat(16)),
                after_pos: Some(3),
            }
        );
        // a first page names no place
        let first = disk_body(5, 200, &DiskAfter::default());
        assert_eq!(first, json!({"disk": 5, "limit": 200}));

        let mut doc = DiskDoc {
            cluster: "c".into(),
            epoch: 4,
            node: "n1".into(),
            disk: 5,
            disk_tag: "t5".into(),
            total_shards: 3000,
            groups: 2,
            shown: 200,
            more: true,
            next_pg: Some(7),
            next_chunk: Some("ab".repeat(16)),
            next_pos: Some(3),
            entries: Vec::new(),
            errors: Vec::new(),
        };
        let text = disk_text(&doc);
        assert!(
            text.contains(&format!(
                "more from --after-pg 7 --after-chunk {} --after-pos 3",
                "ab".repeat(16)
            )),
            "{text}"
        );
        // a page that ended between groups continues at the group
        doc.next_chunk = None;
        doc.next_pos = None;
        let text = disk_text(&doc);
        assert!(text.contains("more from --after-pg 7"), "{text}");
        assert!(!text.contains("--after-chunk"), "{text}");
        // a page that says it is not the last and names no place gets no invented one: group 0 is
        // the start of the disk (the old hint read `unwrap_or(0)` and sent the listing round again)
        doc.next_pg = None;
        let text = disk_text(&doc);
        assert!(text.contains("named no place to continue from"), "{text}");
        assert!(!text.contains("--after-pg"), "{text}");
    }

    #[test]
    fn a_chunk_id_is_32_hex_digits() {
        assert!(chunk_bytes(&"0f".repeat(16)).is_ok());
        assert!(chunk_bytes("0f0f").is_err());
        assert!(chunk_bytes("xyz").is_err());
    }
}
