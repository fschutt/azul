//! The block paging rules, shared by the watcher Worker and `ctl`.
//!
//! The system tolerates one failure per block on its own; only a *second* risk pages anyone:
//! - a block with one failure: no page (it heals itself or waits for the daily report);
//! - a block that has lost its redundancy margin (`failures >= m`) and a second problem appears
//!   (another node down, a disk failing, SMART pending sectors on a peer during repair): a page;
//! - a block with two or more failures: a page (for 4+2 that is "down to the last piece of margin";
//!   for 2+1 it means the block can't serve);
//! - a block that can't serve (`failures > m`): a page.
//!
//! Each page has a stable key, so the watcher sends it once and clears it when the condition ends.
//! A page is one of the block classes of [`crate::alerts`], and its message that table's text.

use serde::{Deserialize, Serialize};

pub use crate::alerts::Severity;
use crate::alerts::{Alert, Class};
use crate::placement::{PARITY_SHARDS, SHARDS};

/// A heartbeat older than this means the node is down (an opt-in reset waits 15 min, not this).
pub const HEARTBEAT_DOWN_SECS: crate::units::Secs = crate::cadence::HEARTBEAT_DOWN;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NodeHealth {
    pub node_id: i64,
    pub name: String,
    /// Seconds since the last heartbeat, or `None` if there never was one.
    pub heartbeat_age: Option<i64>,
    pub ready: bool,
    pub missing_pieces: i64,
    /// Its placement groups short of shards (ARCH27 K1-10: their own fact beside the pieces).
    #[serde(default)]
    pub pg_short_groups: i64,
    /// Disks the node reports as failed.
    pub failed_disks: u32,
    /// Disks with SMART pending or reallocated sectors growing.
    pub smart_warning_disks: u32,
    /// The node reported serving an expired TLS certificate within the last two hours (its
    /// hourly `tls_expired` event, AZINITREVIEW gap 8).
    #[serde(default)]
    pub cert_expired: bool,
    /// Registered less than an hour ago and no heartbeat yet ([`crate::alerts::NodeFacts::joining`]): the status
    /// page lists it, no verdict counts it ([`BlockHealth::counted`], X-AR6-f69c344c-4).
    #[serde(default)]
    pub joining: bool,
}

impl NodeHealth {
    /// Whether the node's repair counts are unknown: it could not read them ([`MISSING_UNKNOWN`] on the
    /// wire) or reports none. A count nobody read is no "no repair": SMART warnings on its peers count
    /// toward a second problem, as they do during a repair (X-AR3-ND2).
    ///
    /// [`MISSING_UNKNOWN`]: crate::control::MISSING_UNKNOWN
    pub fn repair_unknown(&self) -> bool {
        self.missing_pieces < 0 || self.pg_short_groups < 0
    }

    pub fn is_down(&self) -> bool {
        self.is_down_after(HEARTBEAT_DOWN_SECS)
    }

    /// `is_down` with another heartbeat threshold (tests use seconds, the watcher minutes).
    /// A heartbeat stamped further ahead than `down_secs` is no sign of life either: a node whose
    /// clock ran ahead and then stopped would stay up for as long as it ran ahead (TESTREVIEW27
    /// paging.rs:260).
    pub fn is_down_after(&self, down_secs: crate::units::Secs) -> bool {
        let down_secs = down_secs.to_i64();
        self.heartbeat_age
            .map(|a| a > down_secs || a < -down_secs)
            .unwrap_or(true)
            || !self.ready
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BlockHealth {
    pub block_id: i64,
    pub name: String,
    pub k: u32,
    pub m: u32,
    pub nodes: Vec<NodeHealth>,
}

/// How many servers a block whose layout has no parity (`m` = 0: stage 0's 1+0, the later servers
/// of a cluster that join it past its slots, the dev stack's N+0) can lose and still serve every
/// object. Its chunks are 4+2 over the cluster map, which puts at most `ceil(6 / servers)` shards of
/// a group on one server, so the 2 parity shards cover `2 / that` servers: none of one or two, one of
/// three to five, two from six (STATUS.md 4.1). The map's own rule is the owner of this; the
/// watcher does not read the map, so servers registered and running but not yet in the published
/// map count in `servers` (the shard-level truth stays with `pg-at-risk`).
pub fn servers_margin(servers: usize) -> u32 {
    let per_server = SHARDS.div_ceil(servers.max(1));
    u32::try_from(PARITY_SHARDS / per_server).unwrap_or(0)
}

impl BlockHealth {
    /// The block as its verdict sees it: without the servers that are still joining. They are on the status
    /// page and no member of the stripe yet.
    pub fn counted(&self) -> BlockHealth {
        BlockHealth {
            block_id: self.block_id,
            name: self.name.clone(),
            k: self.k,
            m: self.m,
            nodes: self.nodes.iter().filter(|n| !n.joining).cloned().collect(),
        }
    }

    /// How many of its nodes the block can lose and still serve: `m` for a laid-out block (one
    /// piece of every chunk per slot), [`servers_margin`] when the layout has no parity. The one
    /// decision the pager, the status page and `azctl status` share (REVIEW28 P2-1).
    pub fn node_margin(&self) -> u32 {
        if self.m > 0 {
            self.m
        } else {
            servers_margin(self.nodes.len())
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Page {
    /// Stable identity of the condition, the alert's key (`block-down:b1`).
    pub key: String,
    /// The block's name, for the status page and the daily report (never in the message).
    pub block: String,
    pub severity: Severity,
    /// The notice of the alerts' text table: the block id and the class in plain words.
    pub message: String,
}

impl Page {
    /// The page of block alert `class` of `block`.
    pub fn of(class: Class, block: &BlockHealth) -> Page {
        let alert = Alert::of_block(class, block.block_id);
        Page {
            key: alert.key(),
            block: block.name.clone(),
            severity: alert.severity(),
            message: alert.text(),
        }
    }
}

/// What a block's state means right now.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlockVerdict {
    pub block: String,
    pub failures: u32,
    pub secondary_problems: u32,
    pub can_serve: bool,
    pub degraded: bool,
    pub page: Option<Page>,
    /// The block class the verdict pages with, if any: the pager ([`crate::alerts::evaluate`])
    /// opens exactly this, so `status.json`, `azctl status` and the pager read one decision. Part of
    /// the wire form, as the class's id (X-AR6-f69c344c-2: it was a skipped field, `None` after a round
    /// trip beside a `page` that survived); a document that names a class this build does not know is
    /// refused, never read as "no class".
    #[serde(default, skip_serializing_if = "Option::is_none", with = "class_id")]
    pub class: Option<Class>,
}

/// An `Option<Class>` on the wire as the class's id.
mod class_id {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::alerts::Class;

    pub fn serialize<S: Serializer>(class: &Option<Class>, s: S) -> Result<S::Ok, S::Error> {
        class.map(Class::id).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Class>, D::Error> {
        match Option::<String>::deserialize(d)? {
            None => Ok(None),
            Some(id) => Class::from_id(&id)
                .map(Some)
                .ok_or_else(|| serde::de::Error::custom(format!("no alert class `{id}`"))),
        }
    }
}

pub fn assess(block: &BlockHealth) -> BlockVerdict {
    assess_with(block, HEARTBEAT_DOWN_SECS)
}

pub fn assess_with(block: &BlockHealth, down_secs: crate::units::Secs) -> BlockVerdict {
    let is_down = |n: &NodeHealth| n.is_down_after(down_secs);
    let down: Vec<&NodeHealth> = block.nodes.iter().filter(|n| is_down(n)).collect();
    let failed_disks: u32 = block.nodes.iter().map(|n| n.failed_disks).sum();
    // A node down and a disk failing on another node are independent failures of the stripe.
    let failures = down.len() as u32
        + block
            .nodes
            .iter()
            .filter(|n| !is_down(n) && n.failed_disks > 0)
            .count() as u32;
    let repairing = block.nodes.iter().any(|n| {
        n.repair_unknown() || crate::control::repair_left(n.missing_pieces, n.pg_short_groups) > 0
    });
    let smart_on_peers: u32 = block
        .nodes
        .iter()
        .filter(|n| !is_down(n))
        .map(|n| n.smart_warning_disks)
        .sum();
    let secondary_problems = (if repairing { smart_on_peers } else { 0 })
        + failed_disks.saturating_sub(failures.min(failed_disks));
    // more nodes down than the block can lose: nothing serves. A 1+0 block's only node down is
    // that (its disks' own code covers a failed disk, never the node), which `m.max(1)` in
    // `block_class` would count as tolerated (TESTREVIEW27 paging.rs:201); a block with servers
    // past its layout loses as many as the map's rule lets it ([`servers_margin`])
    let margin = block.node_margin();
    let nodes_lost = down.len() as u32 > margin;
    let can_serve = !nodes_lost && failures <= margin.max(1);
    let class = if nodes_lost {
        Some(Class::BlockDown)
    } else {
        block_class(failures, secondary_problems, margin)
    };
    let page = class.map(|c| Page::of(c, block));
    BlockVerdict {
        block: block.name.clone(),
        failures,
        secondary_problems,
        can_serve,
        degraded: failures > 0,
        page,
        class,
    }
}

/// The block class `failures` and `secondary_problems` call for in a block of parity `m`:
/// none for a single failure, [`Class::BlockDown`] once more nodes failed than the parity covers,
/// [`Class::BlockSecondFault`] once the margin is lost and a second problem appeared.
pub fn block_class(failures: u32, secondary_problems: u32, m: u32) -> Option<Class> {
    let m = m.max(1);
    if failures > m {
        Some(Class::BlockDown)
    } else if failures >= 2 || (failures >= m && secondary_problems > 0) {
        Some(Class::BlockSecondFault)
    } else {
        None
    }
}

/// A block whose nodes serve an expired TLS certificate: clients refuse every handshake with them,
/// so it pages whatever else the block does (`cert-expired:b<id>`).
pub fn cert_page(block: &BlockHealth) -> Option<Page> {
    block
        .nodes
        .iter()
        .any(|n| n.cert_expired)
        .then(|| Page::of(Class::CertExpired, block))
}

/// Pages for every block, in block order.
pub fn pages(blocks: &[BlockHealth]) -> Vec<Page> {
    pages_with(blocks, HEARTBEAT_DOWN_SECS)
}

pub fn pages_with(blocks: &[BlockHealth], down_secs: crate::units::Secs) -> Vec<Page> {
    blocks
        .iter()
        .flat_map(|b| {
            assess_with(b, down_secs)
                .page
                .into_iter()
                .chain(cert_page(b))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: i64, down: bool) -> NodeHealth {
        NodeHealth {
            node_id: id,
            name: format!("n{id}"),
            heartbeat_age: Some(if down { 600 } else { 5 }),
            ready: !down,
            ..Default::default()
        }
    }

    fn block(k: u32, m: u32, down: &[bool]) -> BlockHealth {
        BlockHealth {
            block_id: 1,
            name: "b1".into(),
            k,
            m,
            nodes: down
                .iter()
                .enumerate()
                .map(|(i, d)| node(i as i64 + 1, *d))
                .collect(),
        }
    }

    #[test]
    fn two_plus_one() {
        assert!(assess(&block(2, 1, &[false, false, false])).page.is_none());
        let one = assess(&block(2, 1, &[true, false, false]));
        assert!(one.page.is_none(), "one failure: no page");
        assert!(one.degraded);
        let two = assess(&block(2, 1, &[true, true, false]));
        assert_eq!(
            two.page.as_ref().map(|p| p.key.as_str()),
            Some("block-down:b1")
        );
        assert!(!two.can_serve);
        assert_eq!(
            two.page.as_ref().map(|p| p.message.as_str()),
            Some("Azlin critical: block 1 cannot serve. Open AzCtl."),
            "no node names"
        );
        // one node down plus SMART pending sectors on a peer during repair: a page
        let mut b = block(2, 1, &[true, false, false]);
        b.nodes[1].missing_pieces = 10;
        b.nodes[2].smart_warning_disks = 1;
        assert_eq!(
            assess(&b).page.as_ref().map(|p| p.key.as_str()),
            Some("block-second-fault:b1")
        );
        assert_eq!(pages(&[b]).len(), 1, "exactly one page");
    }

    /// TESTREVIEW27 (paging.rs:201): a 1+0 block (stage 0: one server) whose only node is
    /// down cannot serve and pages; a failed disk of its running node is covered by the disks'
    /// own code.
    #[test]
    fn the_only_server_of_a_one_plus_zero_block_down_cannot_serve() {
        let up = assess(&block(1, 0, &[false]));
        assert!(up.can_serve && up.page.is_none());
        let down = assess(&block(1, 0, &[true]));
        assert!(!down.can_serve, "nothing serves");
        assert_eq!(
            down.page.as_ref().map(|p| p.key.as_str()),
            Some("block-down:b1")
        );
        let mut disk = block(1, 0, &[false]);
        disk.nodes[0].failed_disks = 1;
        let disk = assess(&disk);
        assert!(disk.can_serve, "a failed disk of the running node");
        assert!(disk.page.is_none());
    }

    /// REVIEW28 P2-1: a block with no parity (`m` = 0) loses as many servers as the map's rule
    /// lets it: the shards of a group on one server are `ceil(6 / servers)`, and the 2 parity shards
    /// cover that many. A laid-out block keeps its parity.
    #[test]
    fn p2_1_a_block_without_parity_loses_as_many_servers_as_the_map_lets_it() {
        let margins: Vec<u32> = [1usize, 2, 3, 4, 5, 6, 9, 100]
            .iter()
            .map(|n| servers_margin(*n))
            .collect();
        assert_eq!(margins, vec![0, 0, 1, 1, 1, 2, 2, 2]);
        assert_eq!(servers_margin(0), 0, "no server at all");
        assert_eq!(block(1, 0, &[false]).node_margin(), 0);
        assert_eq!(block(3, 0, &[false, false, false]).node_margin(), 1);
        assert_eq!(block(2, 1, &[false, false, false]).node_margin(), 1);
        assert_eq!(block(4, 2, &[false; 6]).node_margin(), 2);
    }

    /// REVIEW28 P2-1: the status page's verdict and the pager's class are one decision. A 1+0 block
    /// with three servers serves with one down (4 of 6 shards are left), and `can_serve` said false.
    #[test]
    fn p2_1_a_one_plus_zero_block_with_three_servers_serves_with_one_down() {
        let one = assess(&block(1, 0, &[false, true, false]));
        assert!(
            one.can_serve && one.degraded && one.page.is_none(),
            "{one:?}"
        );
        assert_eq!(one.class, None);
        let two = assess(&block(1, 0, &[true, true, false]));
        assert!(!two.can_serve, "{two:?}");
        assert_eq!(two.class, Some(Class::BlockDown));
        assert_eq!(
            two.page.as_ref().map(|p| p.key.as_str()),
            Some("block-down:b1")
        );
        // six servers lose two and page the second fault, a third is the block down
        let six = |down: [bool; 6]| assess(&block(1, 0, &down));
        assert_eq!(six([true, false, false, false, false, false]).class, None);
        let second = six([true, true, false, false, false, false]);
        assert!(second.can_serve, "{second:?}");
        assert_eq!(second.class, Some(Class::BlockSecondFault));
        assert_eq!(
            six([true, true, true, false, false, false]).class,
            Some(Class::BlockDown)
        );
        // the page is the class: one decision for the pager, the status page and `azctl status`
        for v in [one, two, second] {
            assert_eq!(v.page.is_some(), v.class.is_some(), "{v:?}");
        }
    }

    /// X-AR6-f69c344c-2: the class a verdict pages with was a skipped field of a document that is
    /// serialized AND deserialized: after a round trip `page` survived and `class` was `None`, and a
    /// reader of the decoded verdict saw "no class". It is part of the wire form now, as the class's id; a
    /// verdict without a page writes none (additive: the document of a healthy block is unchanged), and
    /// a class this build does not know is an error, never "no class".
    #[test]
    fn x_ar6_f69c344c_2_a_verdict_keeps_its_class_across_a_round_trip() {
        let down = assess(&block(2, 1, &[true, true, false]));
        assert_eq!(down.class, Some(Class::BlockDown));
        let text = serde_json::to_string(&down).expect("a verdict serializes");
        assert!(text.contains("\"class\":\"block-down\""), "{text}");
        let back: BlockVerdict = serde_json::from_str(&text).expect("a verdict reads back");
        assert_eq!(back, down, "the whole verdict, class included");
        assert_eq!(back.class, Some(Class::BlockDown));
        // a healthy block: no page, no class, no field
        let up = assess(&block(2, 1, &[false, false, false]));
        let text = serde_json::to_string(&up).expect("serializes");
        assert!(!text.contains("class"), "{text}");
        let back: BlockVerdict = serde_json::from_str(&text).expect("reads back");
        assert_eq!(back, up);
        // a newer build's class is no "no class"
        let newer = text.replace("\"page\":null", "\"page\":null,\"class\":\"zz-newer\"");
        assert!(
            serde_json::from_str::<BlockVerdict>(&newer).is_err(),
            "{newer}"
        );
    }

    /// X-AR3-ND2: SMART warnings on a block's peers count toward a second problem during a repair. A node whose
    /// repair counts are unknown - it could not read them (-1) or reported none - might be repairing: the
    /// warnings count, as they do for a known repair. The control: counts known to be 0 leave the block at
    /// one failure, no page.
    #[test]
    fn x_ar3_nd2_peers_with_an_unknown_repair_count_let_smart_warnings_count() {
        let mut b = block(2, 1, &[true, false, false]);
        b.nodes[2].smart_warning_disks = 1;
        assert!(
            assess(&b).page.is_none(),
            "known 0: one failure, nothing to page"
        );
        b.nodes[1].missing_pieces = crate::control::MISSING_UNKNOWN;
        assert!(b.nodes[1].repair_unknown());
        assert_eq!(
            assess(&b).page.as_ref().map(|p| p.key.as_str()),
            Some("block-second-fault:b1"),
            "an unknown count is no \"no repair\""
        );
    }

    /// TESTREVIEW27 (paging.rs:176): the heartbeat line. 120 s old is up, 121 s is down, no
    /// heartbeat at all is down, a stamp a little ahead of the watcher's clock is up.
    #[test]
    fn heartbeat_age_120_is_up_121_is_down() {
        let at = |age: Option<i64>| NodeHealth {
            node_id: 1,
            heartbeat_age: age,
            ready: true,
            ..Default::default()
        };
        assert!(!at(Some(HEARTBEAT_DOWN_SECS.to_i64())).is_down());
        assert!(at(Some(HEARTBEAT_DOWN_SECS.to_i64() + 1)).is_down());
        assert!(at(None).is_down());
        assert!(!at(Some(-30)).is_down(), "a node clock a little ahead");
        assert!(!at(Some(-HEARTBEAT_DOWN_SECS.to_i64())).is_down());
        assert!(
            at(Some(-3_600)).is_down(),
            "a stamp an hour ahead is no sign of life"
        );
        let not_ready = NodeHealth {
            ready: false,
            ..at(Some(5))
        };
        assert!(
            not_ready.is_down(),
            "a fresh heartbeat of a node that is not ready"
        );
    }

    #[test]
    fn a_node_serving_an_expired_certificate_pages_even_when_the_block_is_healthy() {
        let mut b = block(2, 1, &[false, false, false]);
        assert!(pages(&[b.clone()]).is_empty());
        b.nodes[1].cert_expired = true;
        let p = pages(&[b.clone()]);
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(p[0].key, "cert-expired:b1");
        assert_eq!(p[0].severity, Severity::Critical);
        // the notice names the block's id and nothing of the node (AzCtl shows which one)
        assert_eq!(
            p[0].message,
            "Azlin critical: block 1's TLS certificate has expired and clients refuse it. Open AzCtl."
        );
        assert!(!p[0].message.contains("n2"), "{}", p[0].message);
        // the block down as well: both pages, each its own key
        b.nodes[0] = node(1, true);
        b.nodes[2] = node(3, true);
        let keys: Vec<String> = pages(&[b]).into_iter().map(|p| p.key).collect();
        assert_eq!(
            keys,
            vec!["block-down:b1".to_string(), "cert-expired:b1".to_string()]
        );
    }

    #[test]
    fn four_plus_two() {
        let one = assess(&block(4, 2, &[true, false, false, false, false, false]));
        assert!(one.page.is_none(), "4+2 tolerates one failure silently");
        let mut one_smart = block(4, 2, &[true, false, false, false, false, false]);
        one_smart.nodes[1].missing_pieces = 5;
        one_smart.nodes[2].smart_warning_disks = 1;
        assert!(
            assess(&one_smart).page.is_none(),
            "still one piece of margin left: no page"
        );
        let two = assess(&block(4, 2, &[true, true, false, false, false, false]));
        assert_eq!(
            two.page.as_ref().map(|p| p.key.as_str()),
            Some("block-second-fault:b1")
        );
        assert!(two.can_serve);
        let three = assess(&block(4, 2, &[true, true, true, false, false, false]));
        assert!(!three.can_serve);
        assert_eq!(
            three.page.as_ref().map(|p| p.key.as_str()),
            Some("block-down:b1")
        );
    }
}
