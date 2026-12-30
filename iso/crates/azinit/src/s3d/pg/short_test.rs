//! Chunks with fewer than 4 shards that can be read: which of them are lost, which come back with their server, and
//! what the operator hears.

use azlin_proto::placement::map::{Dc, Disk, DiskState, Rule, Server};
use azlin_proto::placement::Placer;

use super::heal::{rest, Rest};
use super::plan::Behind;
use super::tests::{chunk, map12, write, Chunk, Stage0};
use super::*;

const HOUR: i64 = 3_600;

/// [`View::behind`] for group 7, with the times as plain seconds.
fn behind(view: &View, pos: usize, written_at: i64, now: i64) -> Behind {
    view.behind(7, pos, UnixSecs::new(written_at), UnixSecs::new(now))
}

/// A server with 14 disks of which 13 and 14 are not there when it starts, and nobody knows why. They count as quiet
/// from the first pass on.
pub(super) fn two_disks_quiet() -> Stage0 {
    let mut s = Stage0::new();
    let mut map = map12();
    for id in [13, 14] {
        map.disks.push(Disk {
            id,
            server: 1,
            tag: format!("t{id}"),
            capacity_gb: 16_000,
            state: DiskState::In,
            weight_milli: 1000,
        });
    }
    s.map = Arc::new(map);
    s
}

/// A chunk with homes on both quiet disks. Its positions there, and the four others.
pub(super) fn over_the_quiet_ones(s: &Stage0) -> (Chunk, [u8; 2], [u8; 4]) {
    for n in 0..100_000 {
        let c = chunk(n);
        let disks = s.placement(c.pg).disks;
        let (quiet, rest): (Vec<u8>, Vec<u8>) =
            (0..6u8).partition(|pos| disks[usize::from(*pos)] > 12);
        if quiet.len() == 2 {
            return (c, quiet.try_into().unwrap(), rest.try_into().unwrap());
        }
    }
    panic!("no group has both disks");
}

/// The homes of a chunk break one after the other while a server is dead for good. The chunk was written after that
/// server was gone, so the dead one never had a piece of it, and 3 of 6 pieces is a loss. RED when a quiet disk makes
/// every short chunk of its groups one that "comes back": nobody hears of the loss.
#[tokio::test]
async fn a_chunk_that_was_written_after_a_disk_went_quiet_does_not_wait_for_it() {
    let s = two_disks_quiet();
    let (c, quiet, others) = over_the_quiet_ones(&s);
    let gone = crate::util::now() - 60;
    s.pass(gone).await;
    write(&s, &c, &[quiet[0], quiet[1], others[0]]).await;

    let r = s.pass(gone + 300).await;
    assert_eq!((r.short.all, r.short.lost()), (1, 1), "{:?}", r.short);
    assert_eq!(r.short.ring(), Ring::Alarm);
    let words = r.short.words();
    assert!(words.contains("1 need the off-site copy"), "{words}");
}

/// The same chunk, written before the disks went quiet: two more pieces lie there. For an hour that is a warning and
/// not a loss. Then it rings, because nothing repairs itself any more, and it still asks for the server and not for
/// the copy. RED when it rings at once, or never.
#[tokio::test]
async fn what_lies_on_quiet_disks_is_no_loss_and_rings_after_an_hour() {
    let s = two_disks_quiet();
    let (c, quiet, others) = over_the_quiet_ones(&s);
    write(&s, &c, &[quiet[0], quiet[1], others[0]]).await;
    let gone = crate::util::now() + 60;
    s.pass(gone).await;

    let r = s.pass(gone + 300).await;
    assert_eq!((r.short.all, r.short.away), (1, 1), "{:?}", r.short);
    assert_eq!(r.short.ring(), Ring::Warning);
    let words = r.short.words();
    assert!(!words.contains("off-site"), "{words}");

    // the disks count as out by now, and other disks have their seats
    let r = s.pass(gone + HOUR + 1).await;
    assert_eq!((r.short.all, r.short.long_away), (1, 1), "{:?}", r.short);
    assert_eq!(r.short.ring(), Ring::Alarm);
    let words = r.short.words();
    assert!(words.contains("bring their server back"), "{words}");
    assert!(!words.contains("off-site"), "{words}");
}

/// One piece is there and two lie on quiet disks: 3 are not enough, whoever comes back. RED when it is not counted
/// whether the quiet disks have enough.
#[tokio::test]
async fn quiet_disks_that_do_not_have_enough_do_not_hide_a_loss() {
    let s = two_disks_quiet();
    let (c, quiet, others) = over_the_quiet_ones(&s);
    let without = [quiet[0], quiet[1], others[0], others[1], others[2]];
    write(&s, &c, &without).await;
    let gone = crate::util::now() + 60;
    s.pass(gone).await;
    let r = s.pass(gone + 300).await;
    assert_eq!((r.short.all, r.short.lost()), (1, 1), "{:?}", r.short);
    assert_eq!(r.short.ring(), Ring::Alarm);
}

/// Disks in maintenance come back by a time that somebody gave: a server that gets an update is no loss.
#[tokio::test]
async fn disks_in_maintenance_are_no_loss() {
    let s = Stage0::new();
    let c = chunk(82);
    write(&s, &c, &[2]).await;
    let homes = s.placement(c.pg).disks;
    let now = crate::util::now() + 300;
    for home in &homes[..2] {
        s.engine.overlay.set_maintenance(*home, now + 600);
    }
    let r = s.pass(now).await;
    assert_eq!((r.short.all, r.short.away), (1, 1), "{:?}", r.short);
    assert_eq!(r.short.ring(), Ring::Warning);

    for home in &homes[..2] {
        s.engine.overlay.clear_maintenance(*home);
    }
    let r = s.pass(now).await;
    assert_eq!(r.short, Short::default());
}

/// Three datacenters with one server each, and one of them is dark. The writers go around it only after 5 minutes,
/// and nobody ever counts it out: so its disks are quiet from the first second to the last.
#[test]
fn the_only_server_of_a_datacenter_has_what_was_written_before_it_went() {
    let mut map = map12();
    map.set_rule(Rule::THREE_DCS_ONE_SERVER);
    let first = map.servers[0].clone();
    for id in 2..=3u32 {
        map.dcs.push(Dc {
            id,
            name: format!("dc{id}"),
            metro: String::new(),
        });
        map.servers.push(Server {
            id,
            dc: id,
            name: format!("s{id}"),
            ..first.clone()
        });
    }
    for d in map.disks.iter_mut() {
        d.server = (d.id - 1) / 4 + 1;
    }
    let map = Arc::new(map);
    let now = 4_000_000_000;
    let dark = |since: i64| {
        let down = Liveness::Down {
            since,
            io_errors: false,
        };
        [(Subject::Server(3), down), (Subject::Dc(3), down)]
    };
    let view = |since: i64| {
        let (entries, none) = (dark(since), BTreeSet::new());
        View::build(map.clone(), 1, &entries, UnixSecs::new(now), &[], &none)
    };
    let homes = Placer::new(&map).place(7).unwrap().disks;
    let there = homes.iter().position(|disk| *disk > 8).unwrap();
    let here = homes.iter().position(|disk| *disk <= 4).unwrap();

    let short = view(now - 60);
    assert!(short.away.is_empty(), "{:?}", short.away);
    assert_eq!(behind(&short, there, now - HOUR, now), Behind::Quiet);
    assert_eq!(behind(&short, there, now - 30, now), Behind::Nobody);
    assert_eq!(behind(&short, here, now - HOUR, now), Behind::Nobody);

    let day = 24 * HOUR;
    let long = view(now - day);
    assert_eq!(long.away, BTreeSet::from([9, 10, 11, 12]));
    assert_eq!(behind(&long, there, now - 2 * day, now), Behind::LongQuiet);
    assert_eq!(behind(&long, there, now - HOUR, now), Behind::Nobody);

    // the loop that wakes the engine and the view of a pass agree on who is away
    for since in [now - 60, now - 600] {
        let entries = dark(since);
        assert_eq!(
            plan::away_disks(&map, &entries, UnixSecs::new(now)),
            view(since).away
        );
    }

    // a disk that reports errors has nothing that comes back with its server
    let mut broken = dark(now - 60).to_vec();
    for disk in 9..=12 {
        let down = Liveness::Down {
            since: now - 60,
            io_errors: true,
        };
        broken.push((Subject::Disk(disk), down));
    }
    let none = BTreeSet::new();
    let broken = View::build(map.clone(), 1, &broken, UnixSecs::new(now), &[], &none);
    assert_eq!(behind(&broken, there, now - HOUR, now), Behind::Nobody);
}

/// The view of a map with a disk that drains, which is quiet for 20 minutes and counts as out by now. What it had
/// before is still on it. RED when the seats of before are placed without it: the operator then reads that he needs
/// the off-site copy, and the server only has to come back.
#[test]
fn a_draining_disk_that_is_quiet_still_has_its_old_seats() {
    let mut map = map12();
    let homes = Placer::new(&map).place(7).unwrap().disks;
    map.disks[homes[2] as usize - 1].state = DiskState::Draining;
    let now = 4_000_000_000;
    let down = Liveness::Down {
        since: now - 1_200,
        io_errors: false,
    };
    let entries = [(Subject::Disk(homes[2]), down)];
    let none = BTreeSet::new();
    let view = View::build(Arc::new(map), 1, &entries, UnixSecs::new(now), &[], &none);
    assert!(view.away.contains(&homes[2]), "setup: it is out");
    assert_eq!(behind(&view, 2, now - HOUR, now), Behind::Quiet);
}

#[test]
fn four_pieces_have_to_come_together() {
    use Behind::{LongQuiet, Nobody, Quiet};
    assert_eq!(rest(3, &[Quiet, Nobody, Nobody], true), Rest::Away);
    assert_eq!(rest(3, &[LongQuiet, Nobody, Nobody], true), Rest::LongAway);
    assert_eq!(rest(2, &[LongQuiet, Quiet, Nobody], true), Rest::LongAway);
    assert_eq!(rest(2, &[Quiet, Nobody, Nobody, Nobody], true), Rest::Lost);
    assert_eq!(rest(3, &[Nobody, Nobody, Nobody], false), Rest::NotAsked);
    // enough of them are known, so the missing answer changes nothing
    assert_eq!(rest(3, &[Quiet, Nobody, Nobody], false), Rest::Away);
}

fn found(lost: u64, away: u64, not_asked: u64) -> Healed {
    Healed {
        lost,
        away,
        not_asked,
        ..Healed::default()
    }
}

/// Ten chunks come back with their server, and three others nobody has. RED when the look with more chunks wins and
/// says of the three that they are only away.
#[test]
fn of_two_looks_the_one_with_a_loss_counts() {
    let look = |healed: Healed| {
        let mut short = Short::default();
        short.add(&healed, Patience::Waits);
        short
    };
    let (many, lost) = (look(found(10, 10, 0)), look(found(3, 0, 0)));
    for worse in [many.worse(lost), lost.worse(many)] {
        assert_eq!(worse, lost);
        assert_eq!(worse.ring(), Ring::Alarm);
    }
    let more = look(found(11, 11, 0));
    assert_eq!(many.worse(more), more);

    let mut both = look(found(10, 10, 0));
    both.add(&found(3, 0, 0), Patience::Waits);
    let words = both.words();
    assert!(words.contains("3 need the off-site copy"), "{words}");
    assert!(words.contains("10 come back"), "{words}");
}

/// A disk that is there does not answer, so nobody knows whether it has the fourth piece. The next passes ask again,
/// and after some of them it is a loss. RED when a disk that never answers keeps the alarm quiet for good, also when
/// a pass that was stopped wipes the count.
#[test]
fn a_disk_that_does_not_answer_delays_the_alarm_only_for_some_passes() {
    let (engine, none) = (PgEngine::for_tests(), BTreeSet::new());
    let asks = |pg: u32| {
        let mut short = Short::default();
        short.add(&found(1, 0, 1), engine.patience(pg));
        short.ring()
    };
    for _ in 0..UNANSWERED_PASSES {
        assert_eq!(asks(7), Ring::Warning);
        engine.not_answered(&BTreeSet::from([7]), &none);
        // a server flaps, and every second pass is stopped before it gets to this group
        engine.not_answered(&none, &BTreeSet::from([7]));
    }
    assert_eq!(asks(7), Ring::Alarm);
    assert_eq!(asks(8), Ring::Warning, "another group has its own count");
    engine.not_answered(&none, &none);
    assert_eq!(asks(7), Ring::Warning, "it answered, so it begins anew");
}

/// The server's copy of the metadata is behind, for as long as it takes. RED when that becomes an alarm after some
/// passes, as with a disk that does not answer, or when it hides a loss.
#[test]
fn a_copy_that_is_behind_rings_for_nobody_and_hides_no_loss() {
    let behind = Healed {
        behind: 2,
        ..found(2, 0, 0)
    };
    for patience in [Patience::Waits, Patience::Over] {
        let mut short = Short::default();
        short.add(&behind, patience);
        assert_eq!((short.ring(), short.lost()), (Ring::Warning, 0));
        assert!(short.words().contains("copy of the metadata is behind"));
        short.add(&found(1, 0, 0), patience);
        assert_eq!((short.ring(), short.lost()), (Ring::Alarm, 1));
    }
}

/// Metadata that does not read is no reason to wait: the chunk counts as lost at once, as before.
#[test]
fn only_a_disk_without_an_answer_delays_the_alarm() {
    let healed = Healed {
        errors: vec!["the metadata does not read".into()],
        ..found(1, 0, 0)
    };
    let mut short = Short::default();
    short.add(&healed, Patience::Waits);
    assert_eq!(short.ring(), Ring::Alarm);
}
