//! The node's disk work as `GET /admin/disks` shows it (`s3d/disks.rs`): a running rebalance
//! shows the pieces and bytes it moved so far, across its rounds, while it runs - not only once
//! it ended - so `azctl dev rebalance` and AzCtl's Local page can show the moves as they happen.

use super::*;

#[test]
fn a_running_rebalance_shows_its_moves_so_far_across_its_rounds() {
    let ops = DiskOps::default();
    ops.begin_rebalance(1_700_000_000);
    let p = ops.last_rebalance.lock().unwrap().clone().unwrap();
    assert_eq!(
        (p.label.as_str(), p.state, p.moved, p.bytes),
        ("*", MoveState::Running, 0, ByteSize::new(0))
    );
    // the second round, after a first that moved 10 pieces of 1000 bytes, is at 4 of 400
    ops.report(
        Report::Rebalance {
            moved: 10,
            bytes: 1000,
        },
        4,
        400,
    );
    let p = ops.last_rebalance.lock().unwrap().clone().unwrap();
    assert_eq!((p.moved, p.bytes), (14, ByteSize::new(1400)));
    assert_eq!(p.started_at, UnixSecs::new(1_700_000_000));
    assert_eq!(p.state, MoveState::Running);
}

#[test]
fn an_evacuation_shows_its_own_moves_and_leaves_the_rebalance_alone() {
    let ops = DiskOps::default();
    ops.evacuations.lock().unwrap().insert(
        "azlin-data1".into(),
        Progress {
            label: "azlin-data1".into(),
            state: MoveState::Running,
            ..Default::default()
        },
    );
    ops.report(Report::Evacuation("azlin-data1"), 7, 700);
    {
        let ev = ops.evacuations.lock().unwrap();
        let p = ev.get("azlin-data1").unwrap();
        assert_eq!((p.moved, p.bytes), (7, ByteSize::new(700)));
    }
    assert!(ops.last_rebalance.lock().unwrap().is_none());
}

#[test]
fn a_report_after_the_rebalance_ended_keeps_its_final_figures() {
    let ops = DiskOps::default();
    *ops.last_rebalance.lock().unwrap() = Some(Progress {
        label: "*".into(),
        state: MoveState::Done,
        moved: 3,
        bytes: ByteSize::new(30),
        ..Default::default()
    });
    ops.report(Report::Rebalance { moved: 0, bytes: 0 }, 9, 90);
    let p = ops.last_rebalance.lock().unwrap().clone().unwrap();
    assert_eq!(
        (p.state, p.moved, p.bytes),
        (MoveState::Done, 3, ByteSize::new(30))
    );
}
