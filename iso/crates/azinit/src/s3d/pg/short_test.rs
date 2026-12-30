//! Chunks with fewer than 4 shards that can be read: which of them are lost, which come back with their server, and
//! what the operator hears.

use azlin_proto::placement::map::{Dc, Disk, DiskState, Rule, Server};
use azlin_proto::placement::Placer;

use super::heal::{rest, Rest};
use super::plan::{Behind, Owes};
use super::settled_test::{with_an_odd_disk, write_oddly, NOW};
use super::tests::{chunk, map12, read, write, Chunk, Stage0};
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

/// One piece is there and two lie on quiet disks. The map says that 3 are all there can be, and still nobody may call the
/// chunk lost while these disks are quiet: they may have taken other pieces for somebody who was away. It holds the update,
/// and after an hour it rings. RED when it counts as lost, or never rings.
#[tokio::test]
async fn nothing_is_lost_while_a_disk_is_quiet_that_may_have_it() {
    let s = two_disks_quiet();
    let (c, quiet, others) = over_the_quiet_ones(&s);
    let without = [quiet[0], quiet[1], others[0], others[1], others[2]];
    write(&s, &c, &without).await;
    let gone = crate::util::now() + 60;
    s.pass(gone).await;
    let r = s.pass(gone + 300).await;
    assert_eq!((r.short.all, r.short.maybe), (1, 1), "{:?}", r.short);
    assert_eq!(r.short.ring(), Ring::Warning);
    let health = s.engine.health();
    assert_eq!((health.lost_chunks, health.may_come_back), (1, 1));

    let r = s.pass(gone + HOUR + 1).await;
    assert_eq!((r.short.all, r.short.long_maybe), (1, 1), "{:?}", r.short);
    assert_eq!(r.short.ring(), Ring::Alarm);
    let words = r.short.words();
    assert!(words.contains("bring their server back"), "{words}");
    assert!(!words.contains("off-site"), "{words}");
}

/// Three pieces are at home. The others lie on a disk that no list of the group names, because everybody else was away or
/// full when they were written. RED when only the lists are asked before a chunk counts as lost: somebody would be woken,
/// and would bring old bytes from the off-site copy. iso/mutants/LOST-WITHOUT-ASKING.patch brings the fault back.
#[tokio::test]
async fn a_chunk_is_lost_only_when_every_disk_has_said_that_it_has_none_of_it() {
    let s = Stage0::new();
    let (c, disk) = with_an_odd_disk(&s);
    write_oddly(&s, &c, &[3, 4, 5], disk).await;
    let r = s.pass(NOW).await;
    assert_eq!(r.short, Short::default());
    assert!(r.lost.is_empty(), "{:?}", r.lost);
    // and the same pass has brought them home
    let homes = s.placement(c.pg).disks;
    for pos in 0..6u8 {
        let there = read(&s, homes[usize::from(pos)], &c, pos).await;
        assert_eq!(
            there.as_deref(),
            Some(&c.shards[usize::from(pos)][..]),
            "{pos}"
        );
    }

    // with nothing on that disk it is a loss, and it says so at once
    let s = Stage0::new();
    let (c, _) = with_an_odd_disk(&s);
    write(&s, &c, &[3, 4, 5]).await;
    let r = s.pass(NOW).await;
    assert_eq!((r.short.all, r.short.lost()), (1, 1), "{:?}", r.short);
    assert_eq!(r.short.ring(), Ring::Alarm);
}

/// Who is asked for a chunk that the lists have too little of: every disk that serves, and a disk that was taken out of the
/// map too, as long as its server is there. One that is away is not asked, and it counts as somebody who may have it.
#[test]
fn every_disk_that_serves_is_asked() {
    let mut map = map12();
    map.disks[4].state = DiskState::Out;
    let now = 4_000_000_000;
    let down = |since: i64, io_errors: bool| Liveness::Down { since, io_errors };
    let view = |entries: &[(Subject, Liveness)]| {
        let map = Arc::new(map.clone());
        View::build(map, 1, entries, UnixSecs::new(now), &[], &BTreeSet::new())
    };
    let anybody = |view: &View, written_at: i64| {
        view.behind_anybody(UnixSecs::new(written_at), UnixSecs::new(now))
    };

    let all_there = view(&[]);
    let mut others = all_there.others(&[1, 2, 3]);
    others.sort_unstable_by_key(|(disk, _)| *disk);
    let owes = |disk: u32| match disk {
        5 => Owes::Nothing,
        _ => Owes::AnAnswer,
    };
    let expected: Vec<(DiskId, Owes)> = (4..=12).map(|disk| (disk, owes(disk))).collect();
    assert_eq!(others, expected);
    assert_eq!(anybody(&all_there, now - HOUR), Behind::Nobody);

    let one_away = view(&[(Subject::Disk(9), down(now - 60, false))]);
    assert!(one_away.others(&[]).iter().all(|(disk, _)| *disk != 9));
    assert_eq!(anybody(&one_away, now - HOUR), Behind::Quiet);
    assert_eq!(
        anybody(&one_away, now - 30),
        Behind::Nobody,
        "written later"
    );
    let long = view(&[(Subject::Disk(9), down(now - 2 * HOUR, false))]);
    assert_eq!(anybody(&long, now - 3 * HOUR), Behind::LongQuiet);
    let broken = view(&[(Subject::Disk(9), down(now - 60, true))]);
    assert_eq!(anybody(&broken, now - HOUR), Behind::Nobody);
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
    let nobody = [Nobody; 3];
    assert_eq!(rest(3, &[Quiet, Nobody, Nobody], Quiet, true), Rest::Away);
    let long = [LongQuiet, Nobody, Nobody];
    assert_eq!(rest(3, &long, LongQuiet, true), Rest::LongAway);
    let both = [LongQuiet, Quiet, Nobody];
    assert_eq!(rest(2, &both, Quiet, true), Rest::LongAway);
    // the homes that are quiet have too few, and nobody knows what else lies there
    let too_few = [Quiet, Nobody, Nobody, Nobody];
    assert_eq!(rest(2, &too_few, Quiet, true), Rest::Maybe);
    assert_eq!(rest(3, &nobody, LongQuiet, true), Rest::LongMaybe);
    assert_eq!(rest(3, &nobody, Quiet, false), Rest::NotAsked);
    assert_eq!(rest(3, &nobody, Nobody, false), Rest::NotAsked);
    // enough of them are known, so the missing answer changes nothing
    assert_eq!(rest(3, &[Quiet, Nobody, Nobody], Quiet, false), Rest::Away);
    // every server is there, and every one has said that it has none
    assert_eq!(rest(3, &nobody, Nobody, true), Rest::Lost);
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
/// and after some of them it rings, still without calling the chunk lost. RED when a disk that never answers keeps the
/// alarm quiet for good, also when a pass that was stopped wipes the count.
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
    let mut short = Short::default();
    short.add(&found(1, 0, 1), engine.patience(7));
    assert_eq!((short.lost(), short.silent), (0, 1));
    assert!(!short.words().contains("off-site"), "{}", short.words());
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
