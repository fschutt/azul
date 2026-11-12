//! The placement's promises: the rule holds for every group, positions find their disks again,
//! substitutes are where readers look, and broken maps are refused.

use std::collections::{BTreeMap, BTreeSet};

use super::vectors::{even, grid, maps};
use crate::placement::liveness::{self, Liveness, OutSet, Subject};
use crate::placement::map::{ClusterMap, DiskState, Rule};
use crate::placement::place::{PlaceError, Placement, Placer};
use crate::placement::{pg_of, PG_COUNT, SHARDS};

#[test]
fn every_rules_limits_hold_for_all_16384_groups() {
    for (name, map) in maps() {
        let placer = Placer::new(&map);
        let relax = placer.relax().expect("placeable");
        for pg in 0..PG_COUNT {
            let p = placer.place(pg).expect("placeable");
            // a group whose disks left loosens further than the map needs (their substitutes),
            // never less; its limits are the ones of its own loosening
            assert!(p.relax >= relax, "{name}, group {pg}");
            let (dl, sl) = map.rule.limits(p.relax);
            let distinct: BTreeSet<u32> = p.disks.iter().copied().collect();
            assert_eq!(
                distinct.len(),
                SHARDS,
                "{name}, group {pg}: a disk holds two shards"
            );
            let (disk, srv, dc) = placer.spread(&p);
            assert_eq!(disk, 1);
            assert!(
                srv <= sl && dc <= dl,
                "{name}, group {pg}: {srv} per server, {dc} per dc"
            );
            for d in p.disks {
                let k = map.disk(d).expect("a disk of the map");
                assert!(
                    k.weight() > 0,
                    "{name}, group {pg}: disk {d} takes no shards"
                );
            }
            if p.relax == 0 {
                assert!(placer.keeps_rule(&p), "{name}, group {pg}");
            }
        }
    }
}

#[test]
fn a_whole_datacenter_out_puts_three_and_three_into_the_other_two() {
    let maps = maps();
    let (_, map) = maps
        .iter()
        .find(|(n, _)| *n == "dc_three_out")
        .expect("map");
    let placer = Placer::new(map);
    for pg in (0..PG_COUNT).step_by(7) {
        let p = placer.place(pg).expect("placeable");
        let mut per_dc: BTreeMap<u32, usize> = BTreeMap::new();
        for d in p.disks {
            *per_dc.entry(map.dc_of_disk(d).expect("dc")).or_default() += 1;
        }
        assert_eq!(per_dc.get(&1), Some(&3), "group {pg}: {per_dc:?}");
        assert_eq!(per_dc.get(&2), Some(&3), "group {pg}: {per_dc:?}");
        assert!(
            !placer.keeps_rule(&p),
            "a loosened placement is reported as such"
        );
    }
}

#[test]
fn a_positions_placed_disk_is_the_first_of_its_candidates() {
    for (name, map) in maps() {
        let placer = Placer::new(&map);
        for pg in (0..PG_COUNT).step_by(97) {
            let p = placer.place(pg).expect("placeable");
            for pos in 0..SHARDS as u8 {
                let c = placer.candidates(pg, &p, pos, 4);
                assert_eq!(
                    c.first(),
                    Some(&p.disks[pos as usize]),
                    "{name}, group {pg}"
                );
                let mut seen = BTreeSet::new();
                for d in &c {
                    assert!(seen.insert(*d), "{name}: a candidate listed twice");
                    let others: Vec<u32> = p
                        .disks
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != pos as usize)
                        .map(|(_, d)| *d)
                        .collect();
                    assert!(
                        !others.contains(d),
                        "{name}: another position's disk is a candidate"
                    );
                }
            }
        }
    }
}

#[test]
fn a_writers_substitute_is_among_the_readers_candidates() {
    for (name, map) in maps() {
        let placer = Placer::new(&map);
        for pg in (0..PG_COUNT).step_by(211) {
            let p = placer.place(pg).expect("placeable");
            // the server of position 0 does not answer
            let (srv, _) = placer.location(p.disks[0]).expect("located");
            let mut dead = OutSet::default();
            dead.servers.insert(srv);
            let subs = placer.substitutes(pg, &p, &dead);
            for (pos, sub) in subs.iter().enumerate() {
                let Some(sub) = sub else {
                    // one server holds everything at stage 0: nothing is left to write to
                    assert_eq!(map.servers.len(), 1, "{name}, group {pg}");
                    continue;
                };
                let (s, _) = placer.location(*sub).expect("located");
                assert_ne!(s, srv, "{name}: a substitute on the dead server");
                let all = placer.candidates(pg, &p, pos as u8, map.disks.len());
                assert!(all.contains(sub), "{name}, group {pg}, position {pos}");
            }
            let live: BTreeSet<u32> = subs.iter().flatten().copied().collect();
            assert_eq!(
                live.len(),
                subs.iter().flatten().count(),
                "{name}: two positions on one disk"
            );
        }
    }
}

#[test]
fn a_datacenter_down_sends_its_writes_three_and_three_to_the_others() {
    let map = grid(3, 2, 12, Rule::THREE_DCS_TWO_SERVERS, even);
    let placer = Placer::new(&map);
    let mut dead = OutSet::default();
    dead.dcs.insert(3);
    for pg in (0..PG_COUNT).step_by(13) {
        let p = placer.place(pg).expect("placeable");
        let subs = placer.substitutes(pg, &p, &dead);
        let mut per_dc: BTreeMap<u32, usize> = BTreeMap::new();
        for d in subs.iter().flatten() {
            *per_dc.entry(map.dc_of_disk(*d).expect("dc")).or_default() += 1;
        }
        assert_eq!(
            subs.iter().flatten().count(),
            SHARDS,
            "group {pg}: all six written"
        );
        assert_eq!(per_dc.get(&3), None);
        assert!(per_dc.values().all(|n| *n == 3), "group {pg}: {per_dc:?}");
    }
}

#[test]
fn the_overlays_out_set_places_like_a_map_that_signs_the_disk_out() {
    let map = grid(1, 1, 12, Rule::ONE_SERVER, even);
    let mut out = OutSet::default();
    out.disks.insert(4);
    let overlay = Placer::with_out(&map, &out);
    let mut signed = map.clone();
    signed.disk_mut(4).expect("disk 4").state = DiskState::Out;
    let signed = Placer::new(&signed);
    for pg in (0..PG_COUNT).step_by(5) {
        assert_eq!(
            overlay.place(pg),
            signed.place(pg),
            "group {pg}: nothing moves twice"
        );
    }
}

#[test]
fn fewer_than_six_live_disks_cannot_be_placed() {
    let map = grid(1, 1, 12, Rule::ONE_SERVER, |k| {
        let state = if k <= 5 {
            DiskState::In
        } else {
            DiskState::BurnIn
        };
        (16_000, state, 1000)
    });
    assert_eq!(
        Placer::new(&map).place(0),
        Err(PlaceError::NotEnoughDisks(5))
    );
    let six = grid(1, 1, 6, Rule::ONE_SERVER, even);
    assert_eq!(
        Placer::new(&six).place(PG_COUNT),
        Err(PlaceError::BadPg(PG_COUNT))
    );
}

#[test]
fn a_disk_with_twice_the_capacity_holds_about_twice_the_shards() {
    let map = grid(1, 1, 12, Rule::ONE_SERVER, |k| {
        (if k == 1 { 16_000 } else { 8_000 }, DiskState::In, 1000)
    });
    let placer = Placer::new(&map);
    let mut count: BTreeMap<u32, u32> = BTreeMap::new();
    for pg in 0..PG_COUNT {
        for d in placer.place(pg).expect("placeable").disks {
            *count.entry(d).or_default() += 1;
        }
    }
    let big = f64::from(count[&1]);
    let small: f64 = (2..=12).map(|d| f64::from(count[&d])).sum::<f64>() / 11.0;
    // picking 6 of 12 distinct disks caps the big one well below its full weight share (it
    // would need 92 % of all groups; Ceph's multi-pick anomaly): about 1.53x the small ones
    assert!(
        big / small > 1.4 && big / small < 1.7,
        "big {big}, small {small}"
    );
}

#[test]
fn chunk_ids_spread_over_the_placement_groups() {
    let mut seen = BTreeSet::new();
    for i in 0u32..8192 {
        let mut id = [0u8; 16];
        id[..4].copy_from_slice(&i.to_le_bytes());
        let pg = pg_of(&id);
        assert!(pg < PG_COUNT);
        seen.insert(pg);
    }
    // 8192 random draws over 16384 groups hit about 6,450 distinct ones
    assert!(seen.len() > 6000, "{}", seen.len());
}

#[test]
fn broken_maps_are_refused() {
    let good = grid(1, 2, 3, Rule::ONE_SERVER, even);
    assert_eq!(good.validate(), Ok(()));
    let mut m = good.clone();
    m.disks[1].id = m.disks[0].id;
    assert!(m.validate().is_err(), "a disk id twice");
    let mut m = good.clone();
    m.disks[0].server = 99;
    assert!(m.validate().is_err(), "a disk on no server");
    let mut m = good.clone();
    m.servers[0].dc = 99;
    assert!(m.validate().is_err(), "a server in no datacenter");
    let mut m = good.clone();
    m.rule.max_per_server = 3;
    m.rule.max_per_dc = 2;
    assert!(m.validate().is_err(), "more per server than per datacenter");
    let mut m = good.clone();
    m.servers[0].name = "x".repeat(300);
    assert!(m.validate().is_err(), "a name too long");
    let mut m = good.clone();
    m.cluster = "EU 1".into();
    assert!(m.validate().is_err(), "a bad cluster name");
    let mut m = good.clone();
    m.epoch = 0;
    assert!(m.validate().is_err(), "epoch 0");
    let mut m = good.clone();
    m.disks[1].tag = m.disks[0].tag.clone();
    m.disks[1].server = m.disks[0].server;
    assert!(
        m.validate().is_err(),
        "two disks of one server with one tag"
    );
    let mut m = good;
    m.meta_voters = vec![42];
    assert!(m.validate().is_err(), "a voter that is no server");
}

#[test]
fn a_disk_never_comes_back_from_out() {
    use DiskState::*;
    assert!(New.may_become(BurnIn));
    assert!(BurnIn.may_become(In));
    assert!(In.may_become(Draining));
    assert!(Draining.may_become(Out));
    assert!(In.may_become(Out), "a disk can die at any time");
    assert!(!Out.may_become(In));
    assert!(!Out.may_become(New));
    assert!(!New.may_become(In), "no data before burn-in");
}

/// TESTREVIEW27 (place_tests:298): every one of the 25 moves against a table written out by
/// hand, so a refactor that lets a disk with data go back to burn-in (which writes the whole
/// disk) or come back from `Out` fails here, not in production.
#[test]
fn disk_state_transitions_match_the_table_for_all_25_pairs() {
    use DiskState::*;
    let states = [New, BurnIn, In, Draining, Out];
    // rows: from; columns: to, in the order of `states`
    let table: [[bool; 5]; 5] = [
        // New     BurnIn  In     Draining Out
        [true, true, false, false, true],   // New
        [true, true, true, false, true],    // BurnIn
        [false, false, true, true, true],   // In
        [false, false, true, true, true],   // Draining
        [false, false, false, false, true], // Out
    ];
    let mut allowed = 0;
    for (i, from) in states.iter().enumerate() {
        for (j, to) in states.iter().enumerate() {
            let want = table[i][j];
            assert_eq!(
                from.may_become(*to),
                want,
                "{} -> {}",
                from.as_str(),
                to.as_str()
            );
            allowed += usize::from(want);
        }
    }
    assert_eq!(allowed, 14, "the table itself: 5 stays and 9 moves");
    // the moves that would destroy data, named
    for (from, to) in [
        (In, BurnIn),
        (Draining, BurnIn),
        (In, New),
        (Draining, New),
        (Out, Draining),
        (Out, BurnIn),
        (Out, In),
        (Out, New),
    ] {
        assert!(!from.may_become(to), "{} -> {}", from.as_str(), to.as_str());
    }
}

#[test]
fn the_loosening_goes_server_first_then_datacenter() {
    let r = Rule::THREE_DCS_TWO_SERVERS;
    assert_eq!(r.limits(0), (2, 1));
    assert_eq!(r.limits(1), (2, 2));
    assert_eq!(r.limits(2), (3, 2));
    assert_eq!(r.limits(3), (3, 3));
    assert_eq!(r.limits(10), (6, 6));
    assert_eq!(Rule::named("one-server"), Some(Rule::ONE_SERVER));
    assert_eq!(Rule::THREE_DCS.name(), "three-dcs");
}

#[test]
fn liveness_counts_a_disk_out_after_ten_minutes_and_a_server_after_an_hour() {
    let t = 1_000_000;
    let down = Liveness::Down {
        since: t,
        io_errors: false,
    };
    assert!(!liveness::is_out(Subject::Disk(1), down, t + 599));
    assert!(liveness::is_out(Subject::Disk(1), down, t + 600));
    let broken = Liveness::Down {
        since: t,
        io_errors: true,
    };
    assert!(
        liveness::is_out(Subject::Disk(1), broken, t),
        "I/O errors: out at once"
    );
    assert!(!liveness::is_out(Subject::Server(1), down, t + 3599));
    assert!(liveness::is_out(Subject::Server(1), down, t + 3600));
    assert!(
        !liveness::is_out(Subject::Dc(1), down, t + 86_400 * 30),
        "never automatically"
    );
    let maint = Liveness::Maintenance { until: t + 1800 };
    assert!(!liveness::is_out(Subject::Server(1), maint, t + 100));
    assert!(liveness::writes_skip(Subject::Server(1), maint, t + 100));
    assert!(
        !liveness::writes_skip(Subject::Server(1), maint, t + 1800),
        "the flag ends on its own"
    );
    assert!(!liveness::writes_skip(Subject::Dc(1), down, t + 299));
    assert!(liveness::writes_skip(Subject::Dc(1), down, t + 300));
    let entries = [(Subject::Disk(3), down), (Subject::Server(2), down)];
    let pairs = grid(3, 2, 12, Rule::THREE_DCS_TWO_SERVERS, even);
    let out = liveness::out_set(&pairs, &entries, t + 700);
    assert!(out.disks.contains(&3) && out.servers.is_empty());
}

/// At stage 1' each datacenter is one server, so that server's outage is the datacenter's:
/// writes wait 5 minutes before they use substitutes, and it is never counted out by itself
/// (rebuilding a third of everything is the operator's call). Beside a second server of its
/// datacenter a server is a server again: skipped at once, out after an hour.
#[test]
fn a_datacenters_only_server_follows_the_datacenter_rule() {
    let t = 1_000_000;
    let down = Liveness::Down {
        since: t,
        io_errors: false,
    };
    let entries = [(Subject::Server(1), down)];
    let lone = grid(3, 1, 12, Rule::THREE_DCS_ONE_SERVER, even);
    let skip = |m: &ClusterMap, at: i64| liveness::skip_set(m, &entries, at).servers.contains(&1);
    let out = |m: &ClusterMap, at: i64| liveness::out_set(m, &entries, at).servers.contains(&1);
    assert!(!skip(&lone, t + 299), "writes wait and retry");
    assert!(skip(&lone, t + 300));
    assert!(!out(&lone, t + 30 * 86_400), "never automatically");
    let pairs = grid(3, 2, 12, Rule::THREE_DCS_TWO_SERVERS, even);
    assert!(skip(&pairs, t), "at once");
    assert!(!out(&pairs, t + 3599));
    assert!(out(&pairs, t + 3600));
}

/// X-DELTA-TESTFIX-2: the six positions of a chunk are written at once and each one that finds its
/// disk dead chooses its substitute when IT fails, one after the other. A disk an earlier position
/// took stands where it was taken ([`Placer::substitutes_given`]): no later position is given it
/// AND the server and datacenter limits count it. The writer handed it to [`Placer::substitutes`]
/// as a dead disk instead - a disk nobody may take that no limit counts, and the earlier position
/// chosen again as if it had not chosen - so the positions that went around a skipped datacenter
/// or two dead disks ended on one server (limit 1; the metadata group's check counts datacenters
/// only) or over-filled a datacenter (a chunk refused that could be saved).
///
/// THREE_DCS (two per datacenter, one per server, servers not used whole) on three datacenters of
/// three servers of three disks. The positions with a home in the datacenter of position 0's home
/// go around it: (a) the datacenter is skipped from the start, (b) their disks die one after the
/// other during the write; both orders of failure, over a sweep of groups. After the last choice
/// every position has a disk, no disk is dead or twice used, and no server or datacenter holds more
/// shards than the loosening the joint placement needs allows. The control is the old accounting: it
/// must break that somewhere in the same sweep, or the sweep is about nothing.
#[test]
fn x_delta_testfix_2_a_disk_a_position_took_counts_against_its_server_and_its_datacenter() {
    let map = grid(3, 3, 3, Rule::THREE_DCS, even);
    let placer = Placer::new(&map);
    let where_of = |d: u32| placer.location(d).expect("a disk of the map");
    // the most shards of one chunk on a server and in a datacenter
    let spread = |disks: &[u32]| -> (u8, u8) {
        let (mut srv, mut dc) = (BTreeMap::new(), BTreeMap::new());
        for d in disks {
            let (s, c) = where_of(*d);
            *srv.entry(s).or_insert(0u8) += 1;
            *dc.entry(c).or_insert(0u8) += 1;
        }
        let top = |m: &BTreeMap<u32, u8>| m.values().copied().max().unwrap_or(0);
        (top(&srv), top(&dc))
    };
    // what a position that has to choose is given: `new` is the placer's accounting of the
    // disks the others took, else the writer's old one (they were dead disks)
    let choose = |pg: u32,
                  p: &Placement,
                  dead: &OutSet,
                  taken: &BTreeMap<u8, u32>,
                  pos: u8,
                  new: bool|
     -> Option<u32> {
        let others: Vec<(u8, u32)> = taken
            .iter()
            .filter(|(q, _)| **q != pos)
            .map(|(q, d)| (*q, *d))
            .collect();
        let subs = if new {
            placer.substitutes_given(pg, p, dead, &others)
        } else {
            let mut out = dead.clone();
            out.disks.extend(others.iter().map(|(_, d)| *d));
            placer.substitutes(pg, p, &out)
        };
        subs.get(usize::from(pos)).copied().flatten()
    };
    let mut broken = [Vec::new(), Vec::new()];
    for (which, new) in [false, true].into_iter().enumerate() {
        for pg in (0..PG_COUNT).step_by(5) {
            let p = placer.place(pg).expect("placeable");
            let dc0 = where_of(p.disks[0]).1;
            let going: Vec<u8> = (0..SHARDS as u8)
                .filter(|pos| where_of(p.disks[usize::from(*pos)]).1 == dc0)
                .collect();
            assert_eq!(going.len(), 2, "group {pg}: two homes in a datacenter");
            for skipped in [true, false] {
                let mut at_the_end = OutSet::default();
                if skipped {
                    at_the_end.dcs.insert(dc0);
                } else {
                    at_the_end
                        .disks
                        .extend(going.iter().map(|g| p.disks[usize::from(*g)]));
                }
                for order in [
                    going.clone(),
                    going.iter().rev().copied().collect::<Vec<u8>>(),
                ] {
                    let mut dead = if skipped {
                        at_the_end.clone()
                    } else {
                        OutSet::default()
                    };
                    let mut taken: BTreeMap<u8, u32> = BTreeMap::new();
                    for &pos in &order {
                        if !skipped {
                            dead.disks.insert(p.disks[usize::from(pos)]);
                        }
                        taken.remove(&pos);
                        if let Some(d) = choose(pg, &p, &dead, &taken, pos, new) {
                            taken.insert(pos, d);
                        }
                    }
                    // the six disks the chunk's positions end on
                    let fin: Option<Vec<u32>> = (0..SHARDS as u8)
                        .map(|pos| {
                            if going.contains(&pos) {
                                taken.get(&pos).copied()
                            } else {
                                p.disks.get(usize::from(pos)).copied()
                            }
                        })
                        .collect();
                    let why = match fin {
                        None => Some("a position found no disk".to_string()),
                        Some(fin) => {
                            let distinct: BTreeSet<u32> = fin.iter().copied().collect();
                            let (dl, sl) =
                                map.rule.limits(placer.substituted(pg, &p, &at_the_end).1);
                            let (per_server, per_dc) = spread(&fin);
                            let on_a_dead_one = fin.iter().find(|d| {
                                let (s, c) = where_of(**d);
                                at_the_end.disks.contains(*d)
                                    || at_the_end.servers.contains(&s)
                                    || at_the_end.dcs.contains(&c)
                            });
                            if distinct.len() != SHARDS {
                                Some(format!("two positions on one disk: {fin:?}"))
                            } else if let Some(d) = on_a_dead_one {
                                Some(format!("disk {d} is dead: {fin:?}"))
                            } else if per_server > sl || per_dc > dl {
                                Some(format!(
                                    "{per_server} on a server (limit {sl}), {per_dc} in a datacenter (limit {dl}): {fin:?}"
                                ))
                            } else {
                                None
                            }
                        }
                    };
                    if let Some(why) = why {
                        let kind = if skipped {
                            "skipped datacenter"
                        } else {
                            "dead disks"
                        };
                        let first = *order.first().unwrap_or(&0);
                        if let Some(list) = broken.get_mut(which) {
                            list.push(format!("group {pg}, {kind}, position {first} first: {why}"));
                        }
                    }
                }
            }
        }
    }
    let [old, new] = &broken;
    let of_kind = |list: &Vec<String>, kind: &str| list.iter().filter(|m| m.contains(kind)).count();
    eprintln!(
        "old accounting broke {} cases ({} with a datacenter skipped, {} with disks dead), the given one {}",
        old.len(),
        of_kind(old, "skipped datacenter"),
        of_kind(old, "dead disks"),
        new.len()
    );
    assert!(
        new.is_empty(),
        "{} cases break a promise, the first {:?}",
        new.len(),
        new.first()
    );
    assert!(
        !old.is_empty(),
        "the old accounting broke nothing in this sweep: the sweep is about nothing"
    );
}

/// X-DELTA-TESTFIX-2, the small cases of [`Placer::substitutes_given`]: nothing chosen is
/// `substitutes`; a chosen disk is no other position's; one that is dead now, or whose position's
/// own home answers, stands for nothing.
#[test]
fn x_delta_testfix_2_substitutes_given_keeps_what_is_chosen_where_it_was_taken() {
    let map = grid(3, 3, 3, Rule::THREE_DCS, even);
    let placer = Placer::new(&map);
    let pg = 11;
    let p = placer.place(pg).expect("placeable");
    let (_, dc0) = placer.location(p.disks[0]).expect("located");
    let mut skip = OutSet::default();
    skip.dcs.insert(dc0);
    let going: Vec<usize> = (0..SHARDS)
        .filter(|pos| placer.location(p.disks[*pos]).map(|l| l.1) == Some(dc0))
        .collect();
    let [first, second] = going[..] else {
        panic!("two positions with a home in the datacenter: {going:?}")
    };
    // nothing chosen is the placer's own substitutes, and its relax
    assert_eq!(
        placer.substitutes_given(pg, &p, &skip, &[]),
        placer.substitutes(pg, &p, &skip)
    );
    assert_eq!(
        placer.substituted_given(pg, &p, &skip, &[]),
        placer.substituted(pg, &p, &skip)
    );
    // the first position took the disk the second would have taken: the second goes elsewhere
    let own = placer.substitutes(pg, &p, &skip);
    let (took, would) = (own[first].expect("a disk"), own[second].expect("a disk"));
    let given = placer.substitutes_given(pg, &p, &skip, &[(first as u8, would)]);
    assert_ne!(
        given[second],
        Some(would),
        "a chosen disk is no other position's"
    );
    assert_eq!(given[first], Some(would), "and it stays its position's");
    assert_ne!(took, would, "setup: two disks");
    // a chosen disk that is dead now stands for nothing: its position chooses again
    let mut dead_now = skip.clone();
    dead_now.disks.insert(would);
    assert_eq!(
        placer.substitutes_given(pg, &p, &dead_now, &[(first as u8, would)]),
        placer.substitutes(pg, &p, &dead_now)
    );
    // a pair for a position whose own home answers is ignored (the home is that position's disk)
    let live = (0..SHARDS)
        .find(|pos| !going.contains(pos))
        .expect("a live position");
    assert_eq!(
        placer.substitutes_given(pg, &p, &skip, &[(live as u8, would)]),
        placer.substitutes(pg, &p, &skip)
    );
    // the same disk named for two positions is held once, by the first
    let twice = placer.substitutes_given(
        pg,
        &p,
        &skip,
        &[(first as u8, would), (second as u8, would)],
    );
    assert_eq!(twice[first], Some(would));
    assert_ne!(twice[second], Some(would));
}
