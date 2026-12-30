use azlin_proto::placement::fixture;
use azlin_proto::placement::map::{Rule, ServerState};

use super::*;

const HOUR: Secs = Secs::hours(1);

fn map(servers: u32) -> ClusterMap {
    let mut map = fixture::first("eu1", Rule::ONE_SERVER, 1_000);
    map.dcs.push(fixture::dc(1));
    for id in 1..=servers {
        map.servers.push(fixture::server(id, 1));
    }
    map
}

fn said(server: ServerId, reads_up_to: u32, age: u64) -> Said {
    Said {
        server,
        release: Release {
            name: format!("release {reads_up_to}"),
            reads_up_to: ClusterVersion::new(reads_up_to),
        },
        age: Secs::new(age),
    }
}

/// A server that says nothing could come back tomorrow with the old release, so it counts as not ready.
#[test]
fn the_version_goes_up_when_every_server_reads_it() {
    let map = map(3);
    let ready = [said(1, 2, 5), said(2, 3, 5), said(3, 2, 5)];
    assert_eq!(
        may_raise(&map, &ready, HOUR),
        Raise::To(ClusterVersion::new(2))
    );
    // what a server says that is not in the map does not count in either direction
    let stranger = [ready.as_slice(), &[said(9, 1, 5)]].concat();
    assert_eq!(
        may_raise(&map, &stranger, HOUR),
        Raise::To(ClusterVersion::new(2))
    );

    let not_ready = [said(1, 1, 5), said(2, 2, 3_601), said(9, 2, 5)];
    let Raise::Waits(holds) = may_raise(&map, &not_ready, HOUR) else {
        panic!("three servers hold it up")
    };
    assert!(matches!(
        holds.as_slice(),
        [
            Holds::TooOld { server: 1, .. },
            Holds::LongAgo { server: 2, .. },
            Holds::Silent { server: 3 }
        ]
    ));
    // the last word of a server counts: it went back to the old release
    let went_back = [said(1, 2, 60), said(1, 1, 5), said(2, 2, 5), said(3, 2, 5)];
    assert!(matches!(may_raise(&map, &went_back, HOUR), Raise::Waits(_)));
}

#[test]
fn nothing_newer_is_told_from_nothing_heard() {
    let map = map(2);
    let old = [said(1, 1, 5), said(2, 1, 5)];
    assert_eq!(may_raise(&map, &old, HOUR), Raise::Newest);
    assert!(matches!(may_raise(&map, &[], HOUR), Raise::Waits(holds) if holds.len() == 2));
    assert!(matches!(may_raise(&map, &old[..1], HOUR), Raise::Waits(holds) if holds.len() == 2));
}

#[test]
fn a_removed_server_holds_nothing_up() {
    let mut map = map(2);
    map.servers[1].state = ServerState::Removed;
    assert_eq!(
        may_raise(&map, &[said(1, 2, 5)], HOUR),
        Raise::To(ClusterVersion::new(2))
    );
}

#[test]
fn a_version_goes_up_by_one_and_alone() {
    let below = map(1);
    let step = |change: &dyn Fn(&mut ClusterMap)| {
        let mut next = below.successor(2_000);
        change(&mut next);
        check_step(&below, &next)
    };
    assert_eq!(step(&|_| {}), Ok(Step::Unchanged));
    assert_eq!(
        step(&|m| m.servers.push(fixture::server(2, 1))),
        Ok(Step::Unchanged)
    );
    assert_eq!(
        step(&|m| m.cluster_version = 2),
        Ok(Step::Raises(ClusterVersion::new(2)))
    );
    assert_eq!(step(&|m| m.placement_version = 2), Ok(Step::Moves));
    assert_eq!(
        step(&|m| m.cluster_version = 3),
        Err(BadStep::Skipped { from: 1, to: 3 })
    );
    assert_eq!(
        step(&|m| m.cluster_version = 0),
        Err(BadStep::Back { from: 1, to: 0 })
    );
    assert_eq!(
        step(&|m| m.placement_version = 0),
        Err(BadStep::Back { from: 1, to: 0 })
    );
    let with_a_server = |m: &mut ClusterMap| {
        m.cluster_version = 2;
        m.servers.push(fixture::server(2, 1));
    };
    assert_eq!(step(&with_a_server), Err(BadStep::NotAlone));
    let with_a_move = |m: &mut ClusterMap| {
        m.cluster_version = 2;
        m.placement_version = 2;
    };
    assert_eq!(step(&with_a_move), Err(BadStep::NotAlone));
    assert_eq!(step(&|m| m.epoch += 1), Err(BadStep::NotNext));
}
