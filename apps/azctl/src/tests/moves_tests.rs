//! No azul types here: the Local page's storage view from the tracker's view of the moves (each
//! node's and disk's fill, the moves' totals, rate and time to go, what Evacuate may act on).

use azctl::api::{DiskFill, MoveState, NodeFill, RebalanceDoc, RebalanceView, StoreKind};

use super::*;

const MB: u64 = 1_000_000;
const GB: u64 = 1_000_000_000;

/// A disk: (label, used, total, failed, evacuating).
fn disk(d: (&str, u64, u64, bool, bool)) -> DiskFill {
    DiskFill {
        label: d.0.to_string(),
        used: d.1,
        total: d.2,
        failed: d.3,
        evacuating: d.4,
        ..DiskFill::default()
    }
}

fn node(name: &str, disks: &[(&str, u64, u64, bool, bool)]) -> NodeFill {
    let disks: Vec<DiskFill> = disks.iter().copied().map(disk).collect();
    NodeFill {
        name: name.to_string(),
        used: disks.iter().map(|d| d.used).sum(),
        total: disks.iter().map(|d| d.total).sum(),
        disks,
        ..NodeFill::default()
    }
}

/// The tracker's view of a look in `state`: what this run moved, what is left, the rate, the
/// time to go.
fn view(state: MoveState, moved: u64, left: u64, rate: Option<u64>, eta: Option<u64>) -> RebalanceView {
    let whole = moved + left;
    RebalanceView {
        doc: RebalanceDoc {
            state,
            store: StoreKind::Block,
            moved_bytes: moved,
            remaining_bytes: left,
            ..RebalanceDoc::default()
        },
        rate,
        eta_secs: eta.map(azctl::api::Secs::new),
        moved_run_bytes: moved,
        done_permille: (state != MoveState::Idle && whole > 0)
            .then(|| u32::try_from(moved * 1000 / whole).unwrap()),
    }
}

#[test]
fn the_moves_say_what_moved_what_is_left_the_rate_and_the_time_to_go() {
    let _words = crate::l10n::in_english();
    let v = view(MoveState::Rebalancing, 2 * GB, 8 * GB, Some(100 * MB), Some(80));
    assert_eq!(
        moves_line(&v),
        "2.0 GB moved, 8.0 GB left at 100.0 MB/s, about 1 min 20 s to go"
    );
    assert_eq!(done_fraction(&v), Some(0.2));
}

#[test]
fn a_run_without_a_rate_yet_says_what_moved_and_what_is_left() {
    let _words = crate::l10n::in_english();
    let v = view(MoveState::Rebalancing, 0, 5 * GB, None, None);
    assert_eq!(moves_line(&v), "0 B moved, 5.0 GB left");
    assert_eq!(done_fraction(&v), Some(0.0));
}

#[test]
fn nothing_moving_says_so_with_what_moved_last() {
    let _words = crate::l10n::in_english();
    let mut v = view(MoveState::Idle, 0, 0, None, None);
    v.doc.moved_bytes = 3 * GB;
    assert_eq!(moves_line(&v), "Nothing moves. The last moves: 3.0 GB.");
    assert_eq!(done_fraction(&v), None, "no run, no progress bar");
}

#[test]
fn each_state_has_its_word() {
    let _words = crate::l10n::in_english();
    assert_eq!(crate::l10n::t(state_word(MoveState::Idle)), "Idle");
    assert_eq!(crate::l10n::t(state_word(MoveState::Rebalancing)), "Spreading data");
    assert_eq!(crate::l10n::t(state_word(MoveState::Evacuating)), "Moving data off");
}

#[test]
fn each_disk_shows_its_fill_its_bytes_and_whether_it_can_be_evacuated() {
    let _words = crate::l10n::in_english();
    let n = node(
        "n1",
        &[
            ("azlin-data0", 600 * MB, GB, false, false),
            ("azlin-data1", 0, GB, true, false),
            ("azlin-data2", 300 * MB, GB, false, true),
        ],
    );
    let lines = disk_lines(&n);
    assert_eq!(lines.len(), 3);
    assert_eq!((lines[0].node.as_str(), lines[0].label.as_str()), ("n1", "azlin-data0"));
    assert!((lines[0].fill - 0.6).abs() < 1e-9);
    assert_eq!(lines[0].used, "600.0 MB of 1.0 GB");
    assert_eq!(lines[0].state, DiskWord::Ok);
    assert!(lines[0].can_evacuate);
    assert_eq!(lines[1].state, DiskWord::Failed);
    assert!(!lines[1].can_evacuate, "a failed disk holds nothing to move");
    assert_eq!(lines[2].state, DiskWord::Evacuating);
    assert!(!lines[2].can_evacuate, "it empties already");
    let empty = node("n9", &[("azlin-data0", 0, 0, false, false)]);
    assert_eq!(disk_lines(&empty)[0].fill, 0.0, "no total, no fill");
}

#[test]
fn a_node_says_how_full_it_is_or_why_it_did_not_answer() {
    let _words = crate::l10n::in_english();
    let n = node(
        "n1",
        &[
            ("azlin-data0", 600 * MB, GB, false, false),
            ("azlin-data1", 0, GB, false, false),
            ("azlin-data2", 300 * MB, GB, false, false),
        ],
    );
    assert_eq!(node_line(&n), "n1: 30.0 % full");
    assert!((node_fraction(&n) - 0.3).abs() < 1e-9);
    let gone = NodeFill::unanswered("n3", "connection refused");
    assert_eq!(node_line(&gone), "n3 did not answer: connection refused");
}

#[test]
fn the_moves_are_fetched_as_the_typed_call_of_their_slot() {
    let words: Vec<String> = REBALANCE.iter().map(|s| (*s).to_string()).collect();
    assert_eq!(
        crate::runner::Call::of_args(&words),
        Some(crate::runner::Call::Rebalance)
    );
    assert_eq!(REBALANCE_KEY, "dev-rebalance");
}
