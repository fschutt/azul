use azlin_proto::placement::mark::{MapEpoch, MapMark};
use azlin_proto::placement::names::MapHash;

use super::*;
use crate::s3d::pg::tests::{chunk, write, Stage0};
use crate::s3d::pg::ClusterView;

fn map(number: u64) -> MapMark {
    let hash = MapHash::of(&format!("map {number}"));
    MapMark::new(MapEpoch::new(number).unwrap(), hash).unwrap()
}

/// A server that knows the change `mark` for `since` seconds and began its last look `began` seconds ago.
fn server(mark: u64, since: u64, looked_with: u64, began: u64) -> AtHome {
    AtHome {
        map: map(7),
        knows: Knows::Change {
            mark: AwayMark::at(mark),
            since: Secs::new(since),
        },
        look: Look::Ended {
            mark: AwayMark::at(looked_with),
            began: Secs::new(began),
            found: Found::AllAtHome,
        },
    }
}

fn may_go_down(a: &AtHome, b: &AtHome, c: &AtHome) -> Result<(), NotAtHome> {
    let named = |name: &str, said: &AtHome| (name.to_string(), said.clone());
    let servers = [named("a", a), named("b", b), named("c", c)];
    all_at_home(&servers, Secs::new(1))
}

/// A wants to go down, and C came back a moment ago. Meanwhile B took pieces that belong to C. RED when the gate asks B only
/// whether it is ready, and when it takes a look of B from before the return for one after it.
#[test]
fn the_next_server_waits_until_every_piece_is_home() {
    let back = 200;
    let a = server(back, 600, back, 20);
    let c = server(back, 600, back, 20);
    let b = |b: AtHome| may_go_down(&a, &b, &c);
    let server_b = || "b".to_string();

    // it has not heard of the return, so it may still write around C
    let not_heard = server(190, 900, 190, 20);
    assert_eq!(
        b(not_heard),
        Err(NotAtHome::KnowsAnOlderOne { server: server_b() })
    );
    let started = AtHome {
        knows: Knows::NotYet,
        ..server(back, 600, back, 20)
    };
    assert_eq!(
        b(started),
        Err(NotAtHome::KnowsNothing { server: server_b() })
    );

    // it has heard of it, and its last look is from before
    let old_look = server(back, 600, 190, 20);
    assert_eq!(
        b(old_look),
        Err(NotAtHome::LookedTooEarly { server: server_b() })
    );
    let no_look = AtHome {
        look: Look::NotYet,
        ..server(back, 600, back, 20)
    };
    assert_eq!(b(no_look), Err(NotAtHome::NoLook { server: server_b() }));

    // it has looked, and is not done
    let busy = AtHome {
        look: Look::Ended {
            mark: AwayMark::at(back),
            began: Secs::new(20),
            found: Found::NotAll("3 group(s) wait for repair".into()),
        },
        ..server(back, 600, back, 20)
    };
    let why = "3 group(s) wait for repair".to_string();
    assert_eq!(
        b(busy),
        Err(NotAtHome::Pieces {
            server: server_b(),
            why
        })
    );

    // now everything is at home
    assert_eq!(b(server(back, 600, back, 20)), Ok(()));
}

/// B looked as soon as it knew that C is back. A heard of it 40 seconds later and wrote around C until then, also onto disks of
/// B that B had looked at already. RED when each look is compared only with what its own server knew.
#[test]
fn a_look_counts_when_it_began_after_the_last_server_knew() {
    let young = YOUNG_SECS.get();
    let b = server(200, 300, 200, 290);
    let late = server(200, 260, 200, 5);
    let refused = may_go_down(&late, &b, &b);
    let b_looked = NotAtHome::LookedTooEarly { server: "b".into() };
    assert_eq!(refused, Err(b_looked));

    // what A began to write in the last moment may still arrive for a while, and asking took a second
    let just = 260 - young - 1;
    let too_early = server(200, 300, 200, just + 1);
    assert!(may_go_down(&late, &too_early, &too_early).is_err());
    let after = server(200, 300, 200, just);
    assert_eq!(may_go_down(&late, &after, &after), Ok(()));
}

/// Two servers with two maps do not agree where the home of a piece is, so "at home" of the one says nothing to the other.
/// The same number with another hash is another map.
#[test]
fn servers_with_two_maps_do_not_speak_of_the_same_homes() {
    let same = server(200, 600, 200, 20);
    let refused = |other: MapMark| {
        let b = AtHome {
            map: other,
            ..same.clone()
        };
        matches!(
            may_go_down(&same, &b, &same),
            Err(NotAtHome::OtherMap { .. })
        )
    };
    assert!(refused(map(8)));
    let fork = MapMark::new(MapEpoch::new(7).unwrap(), MapHash::of("another text")).unwrap();
    assert!(refused(fork));
    assert!(!refused(map(7)));
}

/// What a server says about itself comes from its last look: with which change it began, how long ago, and whether it found
/// all pieces at home. RED when a look with shards on the wrong disks is told as "all at home", and when a look before the
/// table was read is told as one that knew who is away.
#[tokio::test]
async fn a_server_tells_what_its_last_look_knew_and_found() {
    let stage = Stage0::new();
    let now = 4_000_000_000;
    let mark = MapMark::new(MapEpoch::new(stage.map.epoch).unwrap(), MapHash::of("a")).unwrap();
    let says = |stage: &Stage0| {
        let knows = Some((AwayMark::at(9), Instant::now()));
        AtHome::of(mark, knows, &stage.engine.last_look(), UnixSecs::new(now)).look
    };
    assert_eq!(says(&stage), Look::NotYet);
    stage.pass(now).await;
    assert_eq!(says(&stage), Look::NotYet, "nobody has told it who is away");

    let table = ClusterView::committed(Vec::new(), AwayMark::at(9));
    stage.engine.set_cluster_view(table);
    // five of six shards, so the sixth has to be rebuilt first
    write(&stage, &chunk(1), &[5]).await;
    stage.engine.pause(now + 3600);
    stage.pass(now).await;
    let Look::Ended {
        mark: knew, found, ..
    } = says(&stage)
    else {
        panic!("setup: a pass has ended")
    };
    assert_eq!(knew, AwayMark::at(9));
    assert!(matches!(found, Found::NotAll(_)), "{found:?}");

    stage.engine.resume();
    stage.pass(now).await;
    stage.pass(now).await;
    let Look::Ended { found, began, .. } = says(&stage) else {
        panic!("setup: a pass has ended")
    };
    assert_eq!(found, Found::AllAtHome);
    assert!(began <= Secs::new(60), "{began:?}");
}
