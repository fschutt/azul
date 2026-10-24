//! The Local page's storage view - plain Rust, no azul types: each node's and disk's fill, the
//! moves' totals, rate and time to go and what their state is called, from the tracker's view of
//! `dev rebalance` ([`azctl::api::RebalanceView`]). The page polls the moves while the
//! environment runs and keeps the tracker in the app's state ([`crate::AzCtl::moves`]).

use azctl::api::{MoveState, NodeFill, RebalanceView};

use crate::format;
use crate::l10n::{t_args, Arg};

/// The slot of `dev rebalance`.
pub const REBALANCE_KEY: &str = "dev-rebalance";

/// `dev rebalance`: one look at the moves (a typed call).
pub const REBALANCE: [&str; 2] = ["dev", "rebalance"];

/// A size as the page writes it.
fn size(bytes: u64) -> String {
    format::bytes(i64::try_from(bytes).unwrap_or(i64::MAX))
}

/// The state's word (a key of the resources).
#[must_use]
pub fn state_word(s: MoveState) -> &'static str {
    match s {
        MoveState::Idle => "azctl-local-move-idle",
        MoveState::Rebalancing => "azctl-local-move-rebalancing",
        MoveState::Evacuating => "azctl-local-move-evacuating",
    }
}

/// The moves in a line: what this run moved, what is left, the rate and the time to go when
/// they are known; nothing moving, what moved last.
#[must_use]
pub fn moves_line(v: &RebalanceView) -> String {
    let d = &v.doc;
    if d.state == MoveState::Idle {
        return t_args(
            "azctl-local-moves-idle",
            &[("moved", Arg::from(size(d.moved_bytes)))],
        );
    }
    let moved = Arg::from(size(v.moved_run_bytes));
    let left = Arg::from(size(d.remaining_bytes));
    #[allow(clippy::cast_precision_loss)] // a rate far below 2^52 bytes a second
    let mut line = match v.rate {
        Some(r) => t_args(
            "azctl-local-moves-rate",
            &[
                ("moved", moved),
                ("left", left),
                ("rate", Arg::from(format::rate(r as f64))),
            ],
        ),
        None => t_args("azctl-local-moves", &[("moved", moved), ("left", left)]),
    };
    if let Some(eta) = v.eta_secs {
        line.push_str(", ");
        line.push_str(&t_args(
            "azctl-local-moves-eta",
            &[(
                "eta",
                Arg::from(format::duration(i64::try_from(eta).unwrap_or(i64::MAX))),
            )],
        ));
    }
    line
}

/// How far the run is, 0 to 1 (none: nothing moves).
#[must_use]
pub fn done_fraction(v: &RebalanceView) -> Option<f64> {
    v.done_permille.map(|p| f64::from(p) / 1000.0)
}

/// What a disk's state is called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskWord {
    Ok,
    Failed,
    Evacuating,
}

/// One disk's row of the storage view.
#[derive(Debug, Clone, PartialEq)]
pub struct DiskLine {
    /// The node it is in: Evacuate names both.
    pub node: String,
    pub label: String,
    /// Used of total, 0 to 1 (0 without a total).
    pub fill: f64,
    /// "600.0 MB of 1.0 GB".
    pub used: String,
    pub state: DiskWord,
    /// Evacuate may act: it neither failed nor empties already.
    pub can_evacuate: bool,
}

/// `used` of `total`, 0 to 1.
#[allow(clippy::cast_precision_loss)] // disk sizes far below 2^52 bytes
fn fraction(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        (used as f64 / total as f64).clamp(0.0, 1.0)
    }
}

/// The rows of `n`'s disks.
#[must_use]
pub fn disk_lines(n: &NodeFill) -> Vec<DiskLine> {
    n.disks
        .iter()
        .map(|d| {
            let state = if d.failed {
                DiskWord::Failed
            } else if d.evacuating {
                DiskWord::Evacuating
            } else {
                DiskWord::Ok
            };
            DiskLine {
                node: n.name.clone(),
                label: d.label.clone(),
                fill: fraction(d.used, d.total),
                used: t_args(
                    "azctl-local-used-of",
                    &[
                        ("used", Arg::from(size(d.used))),
                        ("total", Arg::from(size(d.total))),
                    ],
                ),
                state,
                can_evacuate: state == DiskWord::Ok,
            }
        })
        .collect()
}

/// How full `n` is, 0 to 1.
#[must_use]
pub fn node_fraction(n: &NodeFill) -> f64 {
    fraction(n.used, n.total)
}

/// A node's head: how full it is, or why it did not answer.
#[must_use]
pub fn node_line(n: &NodeFill) -> String {
    match &n.error {
        Some(why) => t_args(
            "azctl-local-node-no-answer",
            &[("node", Arg::from(&n.name)), ("why", Arg::from(why))],
        ),
        None => t_args(
            "azctl-local-node-fill",
            &[
                ("node", Arg::from(&n.name)),
                ("percent", Arg::from(format::percent(node_fraction(n)))),
            ],
        ),
    }
}

#[cfg(test)]
#[path = "tests/moves_tests.rs"]
mod tests;
