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

/// X-DELTA-NODE-DATA-7: the disks a map has on a server are the ones it has in or draining; a disk
/// it has out, and another server's, are not. The GC's sweep and a rescan's candidates both ask
/// this one function.
#[test]
fn x_delta_node_data_7_a_map_places_the_disks_in_or_draining_of_the_server() {
    use azlin_proto::placement::{Disk, Rule};
    let mut m = ClusterMap::first("t", Rule::THREE_DCS_ONE_SERVER, 0);
    for (id, server, state) in [
        (1, 1, DiskState::In),
        (2, 1, DiskState::Draining),
        (3, 1, DiskState::Out),
        (4, 2, DiskState::In),
    ] {
        m.disks.push(Disk {
            id,
            server,
            tag: format!("t{id}"),
            capacity_gb: 16_000,
            state,
            weight_milli: 1000,
        });
    }
    assert_eq!(placed_on(&m, 1), vec![1, 2], "in and draining; not out");
    assert_eq!(placed_on(&m, 2), vec![4]);
    assert_eq!(placed_on(&m, 3), Vec::<u32>::new(), "a server with no disk");
}
