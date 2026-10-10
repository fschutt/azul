//! The paging rules of §7.8 (D29, D55), shared by the watcher Worker and `ctl`.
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

use serde::{Deserialize, Serialize};

use crate::alerts::Class;

/// A heartbeat older than this means the node is down (§7.9: the watcher may reset after 15 min).
pub const HEARTBEAT_DOWN_SECS: i64 = 120;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NodeHealth {
    pub node_id: i64,
    pub name: String,
    /// Seconds since the last heartbeat, or `None` if there never was one.
    pub heartbeat_age: Option<i64>,
    pub ready: bool,
    pub missing_pieces: i64,
    /// Disks the node reports as failed.
    pub failed_disks: u32,
    /// Disks with SMART pending or reallocated sectors growing.
    pub smart_warning_disks: u32,
    /// The node reported serving an expired TLS certificate within the last two hours (its
    /// hourly `tls_expired` event, AZINITREVIEW gap 8).
    #[serde(default)]
    pub cert_expired: bool,
}

impl NodeHealth {
    pub fn is_down(&self) -> bool {
        self.is_down_after(HEARTBEAT_DOWN_SECS)
    }

    /// `is_down` with another heartbeat threshold (tests use seconds, the watcher minutes).
    pub fn is_down_after(&self, down_secs: i64) -> bool {
        self.heartbeat_age.map(|a| a > down_secs).unwrap_or(true) || !self.ready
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Page {
    /// Stable identity of the condition (`block:b1:down`, `block:b1:second-fault`).
    pub key: String,
    pub block: String,
    pub severity: Severity,
    pub message: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Severity {
    /// Something to look at this week (daily report, highlighted).
    Warning,
    /// The only kind that pages (Discord).
    Page,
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
}

pub fn assess(block: &BlockHealth) -> BlockVerdict {
    assess_with(block, HEARTBEAT_DOWN_SECS)
}

pub fn assess_with(block: &BlockHealth, down_secs: i64) -> BlockVerdict {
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
    let repairing = block.nodes.iter().any(|n| n.missing_pieces > 0);
    let smart_on_peers: u32 = block
        .nodes
        .iter()
        .filter(|n| !is_down(n))
        .map(|n| n.smart_warning_disks)
        .sum();
    let secondary_problems = (if repairing { smart_on_peers } else { 0 })
        + failed_disks.saturating_sub(failures.min(failed_disks));
    let m = block.m.max(1);
    let can_serve = failures <= m;
    let page = if block_class(failures, secondary_problems, block.m) == Some(Class::BlockDown) {
        Some(Page {
            key: format!("block:{}:down", block.name),
            block: block.name.clone(),
            severity: Severity::Page,
            message: format!(
                "Block {} can't serve: {} of {} nodes down ({})",
                block.name,
                down.len(),
                block.nodes.len(),
                down.iter()
                    .map(|n| n.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        })
    } else if block_class(failures, secondary_problems, block.m) == Some(Class::BlockSecondFault) {
        Some(Page {
            key: format!("block:{}:second-fault", block.name),
            block: block.name.clone(),
            severity: Severity::Page,
            message: format!(
                "Block {} has lost redundancy and a second problem appeared: {} failure(s), {} secondary problem(s)",
                block.name, failures, secondary_problems
            ),
        })
    } else {
        None
    };
    BlockVerdict {
        block: block.name.clone(),
        failures,
        secondary_problems,
        can_serve,
        degraded: failures > 0,
        page,
    }
}

/// The block class `failures` and `secondary_problems` call for in a block of parity `m` (D29):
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
/// so it pages whatever else the block does (`block:<b>:cert-expired`).
pub fn cert_page(block: &BlockHealth) -> Option<Page> {
    let expired: Vec<&str> = block
        .nodes
        .iter()
        .filter(|n| n.cert_expired)
        .map(|n| n.name.as_str())
        .collect();
    if expired.is_empty() {
        return None;
    }
    Some(Page {
        key: format!("block:{}:cert-expired", block.name),
        block: block.name.clone(),
        severity: Severity::Page,
        message: format!(
            "Block {}: {} serve an expired TLS certificate and clients refuse it: `azctl cert renew` (and `cert renew --failover`)",
            block.name,
            expired.join(", ")
        ),
    })
}

/// Pages for every block, in block order.
pub fn pages(blocks: &[BlockHealth]) -> Vec<Page> {
    pages_with(blocks, HEARTBEAT_DOWN_SECS)
}

pub fn pages_with(blocks: &[BlockHealth], down_secs: i64) -> Vec<Page> {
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

    #[test]
    fn a_node_serving_an_expired_certificate_pages_even_when_the_block_is_healthy() {
        let mut b = block(2, 1, &[false, false, false]);
        assert!(pages(&[b.clone()]).is_empty());
        b.nodes[1].cert_expired = true;
        let p = pages(&[b.clone()]);
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(p[0].key, "cert-expired:b1");
        assert_eq!(p[0].severity, Severity::Page);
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
            vec![
                "block-down:b1".to_string(),
                "cert-expired:b1".to_string()
            ]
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
