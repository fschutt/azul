//! The cluster-map editor's pure side: what a layout survives under each rule (checked against
//! the real placement), the space, the picture's marks, the changes and problems as data, the
//! steps with who made them and their undo, and the preview's protection and typed confirm.

use azlin_proto::placement::diff;
use azlin_proto::placement::fixture;
use azlin_proto::placement::gate::{GateRefusal, Stopped};
use azlin_proto::placement::map::{Dc, Disk, Server};

use super::*;
use crate::ctl::map::PendingServer;

const T0: i64 = 1_760_000_000;

/// A 16 TB disk.
const DISK_GB: u32 = 16_000;

/// A map of `cluster` placing by `rule`: per datacenter (named `dc1`, `dc2`, ...), its servers'
/// disk counts. Servers are `s1`, `s2`, ... over all datacenters, every disk `In` at its full
/// share.
fn map_of(rule: Rule, dcs: &[&[u32]]) -> ClusterMap {
    let mut m = fixture::first("eu1", rule, T0);
    m.payments = vec![fixture::payments_key(T0)];
    let mut server_id = 0u32;
    let mut disk_id = 0u32;
    for (i, servers) in dcs.iter().enumerate() {
        let dc = u32::try_from(i).unwrap() + 1;
        m.dcs.push(Dc {
            id: dc,
            name: format!("dc{dc}"),
            metro: String::new(),
        });
        for disks in servers.iter() {
            server_id += 1;
            m.servers.push(Server {
                id: server_id,
                dc,
                name: format!("s{server_id}"),
                sign_pubkey: format!("key{server_id}"),
                cluster_addr: format!("10.0.0.{server_id}:9100"),
                ..fixture::server(server_id, dc)
            });
            for bay in 0..*disks {
                disk_id += 1;
                m.disks.push(Disk {
                    id: disk_id,
                    server: server_id,
                    tag: format!("bay{bay}"),
                    capacity_gb: DISK_GB,
                    state: DiskState::In,
                    weight_milli: 1000,
                });
            }
        }
    }
    map::settle_voters(&mut m);
    m.seeds = (1..=server_id.min(3)).collect();
    m.validate().expect("the test's map is valid");
    m
}

/// A draft of the next epoch on top of `published`.
fn draft_on(published: &ClusterMap) -> Draft {
    Draft::on(published, T0 + 60)
}

/// The id of the first disk of server `server` in `m`.
fn first_disk(m: &ClusterMap, server: ServerId) -> DiskId {
    m.disks_of(server).next().expect("the server has disks").id
}

// ---- the chunk's shape ----

#[test]
fn a_chunk_is_four_data_and_two_spare_pieces_fixed_by_the_protocol() {
    assert_eq!(Shape::PROTOCOL, Shape { data: 4, spare: 2 });
    assert_eq!(Shape::PROTOCOL.pieces(), 6);
    let doc = editor_doc("trial", "eu1", None, None, &[], 0, None);
    assert_eq!(
        doc.shape,
        Shape::PROTOCOL,
        "the editor shows the protocol's shape"
    );
}

// ---- what a layout survives ----

#[test]
fn one_server_with_twelve_disks_survives_a_disk_but_not_a_server_or_a_datacenter() {
    let s = survival(&map_of(Rule::ONE_SERVER, &[&[12]]));
    assert!(s.placeable && s.disk);
    assert!(!s.server && !s.dc);
    assert_eq!((s.per_server, s.per_dc), (6, 6));
    assert_eq!((s.disks, s.servers, s.dcs), (12, 1, 1));
    assert!(!s.loosened);
}

#[test]
fn three_servers_at_most_two_pieces_each_survive_a_server_but_not_a_datacenter() {
    let s = survival(&map_of(Rule::THREE_SERVERS, &[&[12, 12, 12]]));
    assert!(s.disk && s.server && !s.dc);
    assert_eq!(s.per_server, 2);
    assert!(!s.loosened);
}

#[test]
fn three_datacenters_at_most_two_pieces_each_survive_a_datacenter() {
    let s = survival(&map_of(
        Rule::THREE_DCS_TWO_SERVERS,
        &[&[4, 4], &[4, 4], &[4, 4]],
    ));
    assert!(s.disk && s.server && s.dc);
    assert_eq!((s.per_server, s.per_dc), (1, 2));
}

#[test]
fn with_two_servers_the_three_server_rule_loosens_and_one_server_holds_three_pieces() {
    let s = survival(&map_of(Rule::THREE_SERVERS, &[&[6, 6]]));
    assert!(s.placeable && s.loosened);
    assert_eq!(s.per_server, 3);
    assert!(
        !s.server,
        "losing a server leaves 3 of the 4 pieces a chunk needs"
    );
}

#[test]
fn fewer_disks_than_pieces_place_nothing_and_survive_nothing() {
    let s = survival(&map_of(Rule::ONE_SERVER, &[&[5]]));
    assert!(!s.placeable);
    assert!(!s.disk && !s.server && !s.dc);
    assert_eq!(s.disks, 5);
}

#[test]
fn a_disk_being_emptied_or_tested_takes_no_part_in_what_the_layout_survives() {
    let mut m = map_of(Rule::THREE_SERVERS, &[&[4, 4, 4]]);
    for k in m.disks.iter_mut().filter(|k| k.server == 3) {
        k.state = DiskState::Draining;
    }
    let s = survival(&m);
    assert_eq!(s.servers, 2, "a server whose disks drain takes no new data");
    assert!(s.loosened && !s.server);
}

#[test]
fn the_survival_bound_is_what_the_real_placement_reaches() {
    let maps = [
        map_of(Rule::ONE_SERVER, &[&[12]]),
        map_of(Rule::THREE_SERVERS, &[&[12, 12, 12]]),
        map_of(Rule::ONE_SERVER, &[&[4, 4, 4, 4, 4, 4]]),
        map_of(Rule::THREE_DCS_ONE_SERVER, &[&[6], &[6], &[6]]),
        map_of(Rule::THREE_DCS_TWO_SERVERS, &[&[4, 4], &[4, 4], &[4, 4]]),
        map_of(Rule::THREE_SERVERS, &[&[6, 6]]),
    ];
    for m in &maps {
        let ours = survival(m);
        let real = diff::plan(None, m).expect("the map places").survival;
        let rule = m.rule().name();
        assert_eq!(ours.per_server, real.max_per_server, "{rule}: per server");
        assert_eq!(ours.per_dc, real.max_per_dc, "{rule}: per datacenter");
        assert_eq!(ours.disk, real.survives_disk, "{rule}: a disk");
        assert_eq!(ours.server, real.survives_server, "{rule}: a server");
        assert_eq!(ours.dc, real.survives_dc, "{rule}: a datacenter");
        assert_eq!(ours.loosened, real.relaxed_groups > 0, "{rule}: loosened");
    }
}

/// REVIEW28 X-AR2-O3: "what the layout survives" has two implementations - the editor's closed
/// form (`mapedit::survival`, a prediction before anything is placed) and the measurement over the
/// real placements (`diff::survival`) - with two result types, and the pinned maps above are the
/// only place they were held to each other. Swept here over servers 1..=6 in 1..=3 datacenters
/// (round robin), disks per server, the starting rules, and a share on some disks: the prediction
/// is never more optimistic than the measurement (it may be more careful where the real placement
/// happens to stay under the rule's limit), a map the measurement cannot place is not predicted
/// placeable, and a disk that takes no data takes no part in either.
#[test]
fn x_ar2_o3_the_editors_prediction_is_never_more_optimistic_than_the_measurement() {
    let rules = [
        Rule::ONE_SERVER,
        Rule::THREE_SERVERS,
        Rule::THREE_DCS_ONE_SERVER,
        Rule::THREE_DCS_TWO_SERVERS,
    ];
    let mut compared = 0usize;
    for rule in rules {
        for servers in 1..=6usize {
            for dcs in 1..=3usize.min(servers) {
                for disks in [1u32, 2, 4, 12] {
                    for shared in [false, true] {
                        // servers dealt out to the datacenters in turn
                        let mut layout: Vec<Vec<u32>> = vec![Vec::new(); dcs];
                        for s in 0..servers {
                            layout[s % dcs].push(disks);
                        }
                        let refs: Vec<&[u32]> = layout.iter().map(Vec::as_slice).collect();
                        let mut m = map_of(rule, &refs);
                        if shared {
                            // every third disk takes half a share, every seventh none
                            for (i, k) in m.disks.iter_mut().enumerate() {
                                if i % 7 == 6 {
                                    k.weight_milli = 0;
                                } else if i % 3 == 2 {
                                    k.weight_milli = 500;
                                }
                            }
                        }
                        let what = format!(
                            "{} over {servers} server(s) in {dcs} datacenter(s), {disks} disk(s) each{}",
                            m.rule().name(),
                            if shared { ", shares 0 and half" } else { "" }
                        );
                        let ours = survival(&m);
                        let real = match diff::plan(None, &m) {
                            Ok(p) => p.survival,
                            Err(_) => {
                                assert!(
                                    !ours.placeable,
                                    "{what}: predicted placeable, the placement refuses it"
                                );
                                continue;
                            }
                        };
                        // not placeable by the prediction while the placement manages: more
                        // careful than the measurement, the safe way - nothing more to compare
                        if !ours.placeable {
                            continue;
                        }
                        compared += 1;
                        assert!(!ours.disk || real.survives_disk, "{what}: a disk");
                        assert!(!ours.server || real.survives_server, "{what}: a server");
                        assert!(!ours.dc || real.survives_dc, "{what}: a datacenter");
                        assert!(
                            ours.per_server >= real.max_per_server,
                            "{what}: pieces per server {} predicted, {} reached",
                            ours.per_server,
                            real.max_per_server
                        );
                        assert!(
                            ours.per_dc >= real.max_per_dc,
                            "{what}: pieces per datacenter {} predicted, {} reached",
                            ours.per_dc,
                            real.max_per_dc
                        );
                        // a rule that had to be loosened is said so by both
                        assert!(
                            real.relaxed_groups == 0 || ours.loosened,
                            "{what}: the placement loosened the rule, the prediction did not"
                        );
                    }
                }
            }
        }
    }
    assert!(compared >= 100, "the sweep compared {compared} maps");
}

#[test]
fn every_starting_rule_says_what_it_survives_on_the_map_at_hand() {
    let m = map_of(Rule::ONE_SERVER, &[&[12, 12, 12]]);
    let options = rule_options(&m);
    assert_eq!(options.len(), RuleChoice::PRESETS.len());
    let current: Vec<RuleChoice> = options
        .iter()
        .filter(|o| o.current)
        .map(|o| o.choice)
        .collect();
    assert_eq!(current, vec![RuleChoice::OneServer]);
    let three = options
        .iter()
        .find(|o| o.choice == RuleChoice::ThreeServers)
        .expect("three servers is offered");
    assert!(three.survives.server && !three.survives.dc);
    assert_eq!(three.needs_servers, 3);
    let dcs = options
        .iter()
        .find(|o| o.choice == RuleChoice::ThreeDcs)
        .expect("three datacenters is offered");
    assert!(
        dcs.survives.loosened && !dcs.survives.dc,
        "one datacenter cannot hold that rule"
    );
    assert_eq!(dcs.needs_dcs, 3);
}

#[test]
fn a_map_with_its_own_limits_offers_them_as_custom_beside_the_starting_points() {
    let custom = Rule {
        max_per_dc: 4,
        max_per_server: 2,
        whole_dc: false,
        whole_server: false,
    };
    assert_eq!(
        RuleChoice::of(custom),
        RuleChoice::Custom {
            per_server: 2,
            per_dc: 4
        }
    );
    assert_eq!(RuleChoice::of(Rule::THREE_DCS), RuleChoice::ThreeDcs);
    let options = rule_options(&map_of(custom, &[&[4, 4, 4]]));
    assert_eq!(options.len(), RuleChoice::PRESETS.len() + 1);
    assert!(options
        .last()
        .is_some_and(|o| o.current && o.choice.name() == "custom"));
}

#[test]
fn a_custom_rule_with_limits_that_make_no_sense_is_refused() {
    assert!(!RuleChoice::Custom {
        per_server: 3,
        per_dc: 2
    }
    .limits_ok());
    assert!(!RuleChoice::Custom {
        per_server: 0,
        per_dc: 2
    }
    .limits_ok());
    assert!(!RuleChoice::Custom {
        per_server: 2,
        per_dc: 7
    }
    .limits_ok());
    assert!(RuleChoice::Custom {
        per_server: 2,
        per_dc: 6
    }
    .limits_ok());
    let m = map_of(Rule::ONE_SERVER, &[&[12]]);
    let mut d = draft_on(&m);
    let bad = Edit::SetRule {
        rule: RuleChoice::Custom {
            per_server: 3,
            per_dc: 2,
        },
    };
    assert_eq!(
        apply_edit(&mut d, Some(&m), &bad, "felix", T0),
        Err(EditError::RuleLimits)
    );
    assert!(d.steps.is_empty());
}

// ---- the space ----

#[test]
fn usable_space_is_the_data_pieces_share_of_the_raw_space() {
    let mut m = map_of(Rule::ONE_SERVER, &[&[12]]);
    m.disks[0].state = DiskState::BurnIn;
    m.disks[1].state = DiskState::Draining;
    let tb = 1_000_000_000_000u64;
    let c = capacity(&m, 30 * tb);
    assert_eq!(c.raw, 160 * tb, "ten disks take data");
    assert_eq!(c.usable, 160 * tb * 4 / 6);
    assert_eq!(c.joining, 16 * tb);
    assert_eq!(c.leaving, 16 * tb);
    assert_eq!(c.used, 30 * tb);
    assert_eq!(c.data, 20 * tb, "4 of every 6 pieces are data");
    assert_eq!(c.fill_permille(), 187);
}

// ---- the picture ----

#[test]
fn the_picture_marks_new_changed_leaving_and_gone_things() {
    let published = map_of(Rule::THREE_SERVERS, &[&[2, 2, 2]]);
    let mut d = draft_on(&published);
    let dc2 = map::ensure_dc(&mut d.map, "dc2", "ams");
    map::put_server(
        &mut d.map,
        Server {
            id: 9,
            dc: dc2,
            name: "s9".into(),
            sign_pubkey: "key9".into(),
            cluster_addr: "10.0.0.9:9100".into(),
            ..fixture::server(9, dc2)
        },
    )
    .unwrap();
    map::add_disk(&mut d.map, 9, "bay0", DISK_GB, 1000).unwrap();
    map::drain_server(&mut d.map, 2).unwrap();
    let s3 = first_disk(&d.map, 3);
    map::set_disk_weight(&mut d.map, s3, 500).unwrap();
    let s1 = first_disk(&d.map, 1);
    map::set_disk_state(&mut d.map, s1, DiskState::Out).unwrap();
    let tiles = layout(Some(&published), &d.map, &[], &[]);
    assert_eq!(tiles.len(), 2);
    assert_eq!(tiles[1].mark, Mark::New, "dc2 joins");
    assert_eq!(tiles[1].servers[0].mark, Mark::New);
    assert_eq!(tiles[1].servers[0].disks[0].state, DiskState::New);
    let servers = &tiles[0].servers;
    assert_eq!(servers[1].mark, Mark::Leaving, "s2 is emptied");
    assert_eq!(
        servers[2].mark,
        Mark::Changed,
        "a disk of s3 gets a lower share"
    );
    let half = servers[2].disks.iter().find(|k| k.id == s3).unwrap();
    assert_eq!((half.weight_milli, half.weight_was), (500, Some(1000)));
    let gone = servers[0].disks.iter().find(|k| k.id == s1).unwrap();
    assert_eq!((gone.mark, gone.was), (Mark::Gone, Some(DiskState::In)));
    assert!(gone.next.is_empty(), "nothing comes back from out");
}

#[test]
fn a_disks_share_is_its_part_of_the_new_data() {
    let m = map_of(Rule::THREE_SERVERS, &[&[2, 2, 2]]);
    let tiles = layout(Some(&m), &m, &[], &[]);
    let s = &tiles[0].servers[0];
    assert_eq!(s.share_permille, 333);
    assert_eq!(s.disks[0].share_permille, 166);
}

#[test]
fn a_disk_that_was_out_before_is_history_and_not_drawn() {
    let mut published = map_of(Rule::ONE_SERVER, &[&[7]]);
    published.disks[0].state = DiskState::Out;
    let tiles = layout(Some(&published), &published, &[], &[]);
    assert_eq!(tiles[0].servers[0].disks.len(), 6);
}

#[test]
fn a_disk_moves_only_the_ways_its_life_allows() {
    assert_eq!(
        next_states(DiskState::In),
        vec![DiskState::Draining, DiskState::Out]
    );
    assert_eq!(
        next_states(DiskState::BurnIn),
        vec![DiskState::New, DiskState::In, DiskState::Out]
    );
    assert!(next_states(DiskState::Out).is_empty());
    let m = map_of(Rule::ONE_SERVER, &[&[12]]);
    let mut d = draft_on(&m);
    let disk = first_disk(&m, 1);
    apply_edit(
        &mut d,
        Some(&m),
        &Edit::SetDiskState {
            disk,
            state: DiskState::Out,
        },
        "felix",
        T0,
    )
    .unwrap();
    let back = Edit::SetDiskState {
        disk,
        state: DiskState::In,
    };
    assert_eq!(
        apply_edit(&mut d, Some(&m), &back, "felix", T0),
        Err(EditError::StateNotAllowed {
            disk,
            from: DiskState::Out,
            to: DiskState::In
        })
    );
}

/// The window says why the only server that was chosen to vote stays, and not that it still holds data.
#[test]
fn the_only_chosen_voter_is_not_removed_in_the_window_either() {
    let mut published = map_of(Rule::THREE_SERVERS, &[&[4, 4, 4, 4]]);
    map::set_voters(&mut published, 1, &[4]).unwrap();
    let mut d = draft_on(&published);
    let dead = Edit::RemoveServer {
        server: 4,
        dead: true,
    };
    assert_eq!(
        apply_edit(&mut d, Some(&published), &dead, "felix", T0),
        Err(EditError::OnlyVoter {
            server: "s4".into()
        })
    );
    assert!(d.steps.is_empty(), "no step is recorded");
}

#[test]
fn a_server_that_holds_data_can_be_removed_only_once_it_was_emptied_and_published() {
    let published = map_of(Rule::THREE_SERVERS, &[&[4, 4, 4, 4]]);
    let mut d = draft_on(&published);
    let remove = Edit::RemoveServer {
        server: 4,
        dead: false,
    };
    assert_eq!(
        apply_edit(&mut d, Some(&published), &remove, "felix", T0),
        Err(EditError::StillHoldsData {
            server: "s4".into()
        })
    );
    assert!(!layout(Some(&published), &d.map, &[], &[])[0].servers[3].removable);
    // emptied and published: now it may go
    let mut emptied = published.clone();
    map::drain_server(&mut emptied, 4).unwrap();
    let mut d = draft_on(&emptied);
    assert_eq!(
        apply_edit(&mut d, Some(&emptied), &remove, "felix", T0),
        Ok(true)
    );
    assert!(d.map.disks_of(4).all(|k| k.state == DiskState::Out));
    // a dead server goes at once: its pieces are rebuilt
    let mut d = draft_on(&published);
    let dead = Edit::RemoveServer {
        server: 4,
        dead: true,
    };
    assert_eq!(
        apply_edit(&mut d, Some(&published), &dead, "felix", T0),
        Ok(true)
    );
    assert_eq!(rebuilds(Some(&published), &d.map).len(), 4);
}

// ---- the changes ----

#[test]
fn a_new_server_is_one_line_with_its_datacenter_disks_and_size() {
    let published = map_of(Rule::ONE_SERVER, &[&[12]]);
    let mut d = draft_on(&published);
    map::put_server(
        &mut d.map,
        Server {
            id: 2,
            dc: 1,
            name: "s2".into(),
            sign_pubkey: "key2".into(),
            cluster_addr: "10.0.0.2:9100".into(),
            ..fixture::server(2, 1)
        },
    )
    .unwrap();
    for bay in 0..12 {
        map::add_disk(&mut d.map, 2, &format!("bay{bay}"), DISK_GB, 1000).unwrap();
    }
    assert_eq!(
        changes(Some(&published), &d.map),
        vec![
            Change::Seeds {
                servers: vec!["s1".into(), "s2".into()]
            },
            Change::ServerJoins {
                name: "s2".into(),
                dc: "dc1".into(),
                disks: 12,
                ready: 0,
                bytes: 192_000_000_000_000,
                key: "key2".into(),
                link: d.map.servers[1].link.to_string()[..16].into(),
                seal: d.map.servers[1].seal.to_string()[..16].into(),
                address: "10.0.0.2:9100".into(),
                apps: d.map.servers[1].udp[0].to_string(),
            }
        ]
    );
}

#[test]
fn a_rule_a_share_and_a_state_are_lines_of_their_own() {
    let published = map_of(Rule::ONE_SERVER, &[&[4, 4, 4]]);
    let mut d = draft_on(&published);
    d.map.set_rule(Rule::THREE_SERVERS);
    let a = first_disk(&d.map, 1);
    map::set_disk_weight(&mut d.map, a, 500).unwrap();
    let b = first_disk(&d.map, 2);
    map::set_disk_state(&mut d.map, b, DiskState::Draining).unwrap();
    assert_eq!(
        changes(Some(&published), &d.map),
        vec![
            Change::Rule {
                from: RuleChoice::OneServer,
                to: RuleChoice::ThreeServers
            },
            Change::DiskShare {
                disk: a,
                server: "s1".into(),
                from: 1000,
                to: 500
            },
            Change::DiskState {
                disk: b,
                server: "s2".into(),
                from: DiskState::In,
                to: DiskState::Draining
            },
        ]
    );
}

/// What the operator signs besides servers and disks: who runs the cluster, who votes, whom apps ask first, where a server answers.
#[test]
fn the_operator_the_voters_and_an_address_are_lines_of_their_own() {
    let published = map_of(Rule::THREE_SERVERS, &[&[2, 2, 2, 2]]);
    let mut d = draft_on(&published);
    map::set_operator(&mut d.map, " Nordlicht ").unwrap();
    map::set_voters(&mut d.map, 3, &[1, 2, 4]).unwrap();
    d.map.servers[1].cluster_addr = "10.0.7.7:9100".into();
    assert_eq!(
        changes(Some(&published), &d.map),
        vec![
            Change::Operator {
                from: published.operator.clone(),
                to: "Nordlicht".into()
            },
            Change::Voters {
                servers: vec!["s1".into(), "s2".into(), "s4".into()]
            },
            Change::MayVote {
                servers: vec!["s1".into(), "s2".into(), "s4".into()]
            },
            Change::Value {
                of: MapPart::Server { name: "s2".into() },
                field: MapField::Address,
                from: Some(published.servers[1].cluster_addr.clone()),
                to: Some("10.0.7.7:9100".into()),
            },
        ]
    );
    // the first of the servers leaves: another one votes, and apps ask another one first
    let mut d = draft_on(&published);
    map::remove_server(Some(&published), &mut d.map, 1, true).unwrap();
    let others: Vec<String> = vec!["s2".into(), "s3".into(), "s4".into()];
    assert_eq!(
        changes(Some(&published), &d.map),
        vec![
            Change::Voters {
                servers: others.clone()
            },
            Change::Seeds { servers: others },
            Change::ServerLeaves {
                name: "s1".into(),
                still_votes: false
            },
        ]
    );
}

#[test]
fn an_emptied_server_is_one_line_and_a_removed_one_too() {
    let published = map_of(Rule::THREE_SERVERS, &[&[4, 4, 4, 4]]);
    let mut d = draft_on(&published);
    map::drain_server(&mut d.map, 4).unwrap();
    assert_eq!(
        changes(Some(&published), &d.map),
        vec![Change::ServerDrains { name: "s4".into() }]
    );
    let mut d = draft_on(&published);
    map::remove_server(Some(&published), &mut d.map, 4, true).unwrap();
    assert_eq!(
        changes(Some(&published), &d.map),
        vec![Change::ServerLeaves {
            name: "s4".into(),
            still_votes: false
        }]
    );
}

#[test]
fn the_first_map_says_it_is_the_first_and_lists_what_joins() {
    let m = map_of(Rule::THREE_SERVERS, &[&[2, 2, 2]]);
    let lines = changes(None, &m);
    assert_eq!(
        lines[0],
        Change::FirstMap {
            cluster: "eu1".into(),
            operator: m.operator.clone(),
            root: m.root.to_string()[..16].into(),
            rule: RuleChoice::ThreeServers
        }
    );
    let three = vec!["s1".into(), "s2".into(), "s3".into()];
    assert_eq!(
        lines[1..3],
        [
            Change::Voters {
                servers: three.clone()
            },
            Change::Seeds { servers: three }
        ]
    );
    assert_eq!(
        lines[3],
        Change::DcJoins {
            name: "dc1".into(),
            metro: String::new()
        }
    );
    assert_eq!(
        lines.len(),
        7,
        "the first map, who votes, whom apps ask first, its datacenter, its three servers"
    );
}

// ---- what stands in the way ----

#[test]
fn a_rule_that_needs_three_servers_says_what_one_of_two_would_hold() {
    let published = map_of(Rule::ONE_SERVER, &[&[6, 6]]);
    let mut d = draft_on(&published);
    d.map.set_rule(Rule::THREE_SERVERS);
    let ps = problems(Some(&published), Some(&d), None);
    assert!(
        ps.contains(&Problem::RuleNeedsServers {
            need: 3,
            have: 2,
            per: 3,
            left: 3,
            data: 4
        }),
        "{ps:?}"
    );
    assert!(
        ps.iter().all(|p| !p.blocks()),
        "a loosened rule is a warning: {ps:?}"
    );
}

#[test]
fn a_draft_built_on_an_older_map_or_changing_nothing_cannot_be_applied() {
    let published = map_of(Rule::ONE_SERVER, &[&[12]]);
    let mut d = draft_on(&published);
    let ps = problems(Some(&published), Some(&d), None);
    assert!(ps.contains(&Problem::NoChange) && ps.iter().any(Problem::blocks));
    d.base_epoch = 0;
    d.map.set_rule(Rule::THREE_SERVERS);
    let mut newer = published.clone();
    newer.epoch = 2;
    let ps = problems(Some(&newer), Some(&d), None);
    assert!(ps.contains(&Problem::Outdated {
        base: 0,
        published: 2
    }));
}

#[test]
fn a_disk_coming_in_is_a_reminder_in_the_editor_and_its_missing_test_a_stop_in_the_preview() {
    let published = map_of(Rule::ONE_SERVER, &[&[12]]);
    let mut d = draft_on(&published);
    map::add_disk(&mut d.map, 1, "bay12", DISK_GB, 1000).unwrap();
    let id = d.map.disks.last().unwrap().id;
    map::set_disk_state(&mut d.map, id, DiskState::BurnIn).unwrap();
    map::set_disk_state(&mut d.map, id, DiskState::In).unwrap();
    let reminder = Problem::Untested {
        disk: id,
        server: "s1".into(),
        gap: None,
    };
    assert!(problems(Some(&published), Some(&d), None).contains(&reminder));
    assert!(!reminder.blocks());
    let stopped = [Stopped {
        disk: id,
        refusal: GateRefusal::NoRecord,
    }];
    let ps = problems(Some(&published), Some(&d), Some(&stopped));
    let stop = Problem::Untested {
        disk: id,
        server: "s1".into(),
        gap: Some(TestGap::NoTest),
    };
    assert!(ps.contains(&stop) && stop.blocks());
    assert_eq!(TestGap::of(&GateRefusal::BadSignature), TestGap::NotSigned);
    assert_eq!(TestGap::of(&GateRefusal::UnknownSerial), TestGap::NoSerial);
}

#[test]
fn a_waiting_server_and_an_empty_datacenter_are_said() {
    let published = map_of(Rule::ONE_SERVER, &[&[12]]);
    let mut d = draft_on(&published);
    map::ensure_dc(&mut d.map, "dc2", "");
    d.pending.push(PendingServer {
        id: 5,
        name: "s5".into(),
        dc: 2,
        added_at: T0,
    });
    let ps = problems(Some(&published), Some(&d), None);
    assert!(ps.contains(&Problem::Waiting {
        server: "s5".into()
    }));
    assert!(ps.contains(&Problem::EmptyDc { name: "dc2".into() }));
}

// ---- the steps ----

#[test]
fn every_step_records_who_made_it_and_undo_takes_back_the_newest() {
    let published = map_of(Rule::ONE_SERVER, &[&[4, 4, 4]]);
    let mut d = draft_on(&published);
    let add = Edit::AddDc {
        name: "dc2".into(),
        metro: "fra".into(),
    };
    assert_eq!(
        apply_edit(&mut d, Some(&published), &add, "felix", T0),
        Ok(true)
    );
    let rule = Edit::SetRule {
        rule: RuleChoice::ThreeServers,
    };
    assert_eq!(
        apply_edit(&mut d, Some(&published), &rule, "anna", T0 + 5),
        Ok(true)
    );
    assert_eq!(d.steps.len(), 2);
    assert_eq!((d.steps[0].by.as_str(), d.steps[0].at), ("felix", T0));
    assert_eq!(d.steps[1].edit, rule);
    let with_dc = d.steps[1].before.clone();
    assert_eq!(
        apply_edit(&mut d, Some(&published), &Edit::Undo, "felix", T0 + 9),
        Ok(true)
    );
    assert_eq!(
        d.map, with_dc,
        "the rule is as before, the datacenter stays"
    );
    assert_eq!(d.steps.len(), 1);
    assert_eq!(
        apply_edit(&mut d, Some(&published), &Edit::Undo, "felix", T0 + 9),
        Ok(true)
    );
    assert!(same_content(&d.map, &published) && is_empty(Some(&published), &d));
    assert_eq!(
        apply_edit(&mut d, Some(&published), &Edit::Undo, "felix", T0 + 9),
        Err(EditError::NothingToUndo)
    );
}

#[test]
fn undo_refuses_when_the_draft_changed_elsewhere_since_the_newest_step() {
    let published = map_of(Rule::ONE_SERVER, &[&[12]]);
    let mut d = draft_on(&published);
    let rule = Edit::SetRule {
        rule: RuleChoice::ThreeServers,
    };
    apply_edit(&mut d, Some(&published), &rule, "felix", T0).unwrap();
    // the wizard took a disk in meanwhile
    map::add_disk(&mut d.map, 1, "bay12", DISK_GB, 1000).unwrap();
    assert_eq!(
        apply_edit(&mut d, Some(&published), &Edit::Undo, "felix", T0),
        Err(EditError::ChangedElsewhere)
    );
    let doc = editor_doc("trial", "eu1", Some(&published), Some(&d), &[], 0, None);
    assert!(!doc.can_undo);
}

#[test]
fn an_edit_that_changes_nothing_records_no_step() {
    let published = map_of(Rule::ONE_SERVER, &[&[12]]);
    let mut d = draft_on(&published);
    let same = Edit::SetRule {
        rule: RuleChoice::OneServer,
    };
    assert_eq!(
        apply_edit(&mut d, Some(&published), &same, "felix", T0),
        Ok(false)
    );
    assert!(d.steps.is_empty());
}

#[test]
fn a_datacenter_needs_a_name_and_one_the_map_has_not() {
    let published = map_of(Rule::ONE_SERVER, &[&[12]]);
    let mut d = draft_on(&published);
    let edit = |name: &str| Edit::AddDc {
        name: name.into(),
        metro: String::new(),
    };
    assert_eq!(
        apply_edit(&mut d, Some(&published), &edit("  "), "f", T0),
        Err(EditError::DcName)
    );
    assert_eq!(
        apply_edit(&mut d, Some(&published), &edit("a\nb"), "f", T0),
        Err(EditError::DcName)
    );
    assert_eq!(
        apply_edit(&mut d, Some(&published), &edit("DC1"), "f", T0),
        Err(EditError::DcExists { name: "DC1".into() })
    );
    assert_eq!(
        apply_edit(&mut d, Some(&published), &edit("dc-a-14"), "f", T0),
        Ok(true)
    );
}

#[test]
fn emptying_a_server_with_nothing_to_empty_is_refused() {
    let mut published = map_of(Rule::THREE_SERVERS, &[&[4, 4, 4, 4]]);
    map::drain_server(&mut published, 4).unwrap();
    let mut d = draft_on(&published);
    assert_eq!(
        apply_edit(
            &mut d,
            Some(&published),
            &Edit::DrainServer { server: 4 },
            "f",
            T0
        ),
        Err(EditError::NothingToEmpty {
            server: "s4".into()
        })
    );
}

#[test]
fn a_draft_with_its_steps_survives_saving_and_an_older_draft_file_still_reads() {
    let published = map_of(Rule::ONE_SERVER, &[&[12]]);
    let mut d = draft_on(&published);
    let rule = Edit::SetRule {
        rule: RuleChoice::Custom {
            per_server: 2,
            per_dc: 6,
        },
    };
    apply_edit(&mut d, Some(&published), &rule, "felix", T0).unwrap();
    let saved = serde_json::to_vec_pretty(&d).unwrap();
    let read: Draft = serde_json::from_slice(&saved).unwrap();
    assert_eq!(read, d);
    let mut old = serde_json::to_value(draft_on(&published)).unwrap();
    old.as_object_mut().unwrap().remove("steps");
    let read: Draft = serde_json::from_value(old).unwrap();
    assert!(read.steps.is_empty());
}

// ---- the editor's view ----

#[test]
fn the_editor_shows_the_changes_steps_space_and_protection_before_and_after() {
    let published = map_of(Rule::ONE_SERVER, &[&[6, 6, 6]]);
    let mut d = draft_on(&published);
    let rule = Edit::SetRule {
        rule: RuleChoice::ThreeServers,
    };
    apply_edit(&mut d, Some(&published), &rule, "felix", T0).unwrap();
    let facts = [ServerFacts {
        id: 1,
        profile: Some("hdd12".into()),
        used: Some(5),
        total: Some(10),
        heard_at: Some(T0),
    }];
    let doc = editor_doc("trial", "eu1", Some(&published), Some(&d), &facts, 0, None);
    assert_eq!(doc.published_epoch, Some(1));
    assert_eq!(doc.draft_epoch, Some(2));
    assert_eq!(doc.rule, Some(RuleChoice::ThreeServers));
    assert!(doc.before.is_some_and(|b| !b.server));
    assert!(
        doc.after.server,
        "three servers, 2 pieces each, survive a server"
    );
    assert_eq!(
        doc.changes,
        vec![Change::Rule {
            from: RuleChoice::OneServer,
            to: RuleChoice::ThreeServers
        }]
    );
    assert_eq!(doc.steps.len(), 1);
    assert_eq!(doc.steps[0].by, "felix");
    assert!(doc.can_undo);
    assert_eq!(doc.layout[0].servers[0].profile.as_deref(), Some("hdd12"));
    assert!(!doc.local);
    assert!(editor_doc("dev", "eu1", None, None, &[], 0, None).local);
}

#[test]
fn without_a_map_or_a_draft_the_editor_starts_from_an_empty_first_map() {
    let doc = editor_doc("trial", "eu1", None, None, &[], 0, None);
    assert!(doc.layout.is_empty());
    assert_eq!(doc.rule, None);
    assert!(doc.changes.is_empty() && doc.problems.is_empty());
    assert!(!doc.after.placeable);
    assert_eq!(doc.rules.len(), RuleChoice::PRESETS.len());
}

// ---- the preview ----

/// `map plan`'s document of `draft` against `published`, as the preview reads it.
fn plan_of(published: &ClusterMap, d: &Draft, stored: u64) -> map::PlanDoc {
    map::plan_doc(Some(published), d, &[], stored, 1_000_000_000)
}

#[test]
fn a_change_that_raises_protection_needs_no_typed_word() {
    let published = map_of(Rule::ONE_SERVER, &[&[4, 4, 4]]);
    let mut d = draft_on(&published);
    d.map.set_rule(Rule::THREE_SERVERS);
    let p = preview(
        Some(&published),
        &d,
        &plan_of(&published, &d, 6_000_000_000_000),
        &[],
        &[],
        &[],
    );
    assert!(p.ok, "{:?}", p.problems);
    assert!(!p.drops && p.confirm_word.is_none());
    assert!(p.after.server && p.before.is_some_and(|b| !b.server));
    assert!(confirmed(&p, ""));
    assert!(p.bytes_to_move > 0 && p.moved_permille > 0 && p.seconds > 0);
}

#[test]
fn a_change_that_lowers_protection_needs_the_clusters_name_typed() {
    let published = map_of(Rule::THREE_SERVERS, &[&[4, 4, 4]]);
    let mut d = draft_on(&published);
    d.map.set_rule(Rule::ONE_SERVER);
    let p = preview(
        Some(&published),
        &d,
        &plan_of(&published, &d, 0),
        &[],
        &[],
        &[],
    );
    assert!(p.drops);
    assert_eq!(p.confirm_word.as_deref(), Some("eu1"));
    assert!(!confirmed(&p, ""));
    assert!(!confirmed(&p, "yes"));
    assert!(confirmed(&p, " eu1 "));
    assert!(
        !p.during.server,
        "while the data moves it is as safe as the weaker layout"
    );
}

#[test]
fn a_disk_that_goes_out_unemptied_is_rebuilt_and_counts_as_lowering_protection() {
    let published = map_of(Rule::ONE_SERVER, &[&[12]]);
    let mut d = draft_on(&published);
    let disk = first_disk(&published, 1);
    map::set_disk_state(&mut d.map, disk, DiskState::Out).unwrap();
    let p = preview(
        Some(&published),
        &d,
        &plan_of(&published, &d, 0),
        &[],
        &[],
        &[],
    );
    assert_eq!(p.rebuilds, vec![disk]);
    assert!(p.drops && p.confirm_word.is_some());
    assert!(p.problems.contains(&Problem::Rebuild {
        disk,
        server: "s1".into()
    }));
}

#[test]
fn two_unsettled_map_versions_stop_a_change_that_moves_data() {
    let published = map_of(Rule::ONE_SERVER, &[&[4, 4, 4]]);
    let mut d = draft_on(&published);
    d.map.set_rule(Rule::THREE_SERVERS);
    let p = preview(
        Some(&published),
        &d,
        &plan_of(&published, &d, 0),
        &[],
        &[],
        &[3, 4],
    );
    assert!(!p.ok);
    assert!(p
        .problems
        .contains(&Problem::StillMoving { epochs: vec![3, 4] }));
}

/// TESTREVIEW27 (mapedit_tests.rs:372): "emptied" meant only "Draining was published". Taking
/// the draining server out moves 0 positions, so `StillMoving` (moves only) never stopped it
/// while its drain's version was unsettled.
#[test]
fn the_preview_stops_removing_a_server_whose_drain_is_unsettled() {
    let published = map_of(Rule::THREE_SERVERS, &[&[4, 4, 4, 4]]);
    let mut emptied = published.clone();
    map::drain_server(&mut emptied, 4).unwrap();
    emptied.epoch = published.epoch + 1;
    let mut d = draft_on(&emptied);
    let remove = Edit::RemoveServer {
        server: 4,
        dead: false,
    };
    assert_eq!(
        apply_edit(&mut d, Some(&emptied), &remove, "felix", T0),
        Ok(true)
    );
    let plan = plan_of(&emptied, &d, 0);
    assert!(
        plan.plan.as_ref().is_none_or(|p| p.moved == 0),
        "taking a drained disk out moves nothing itself"
    );
    // one version (the drain's) not settled: the preview stops
    let p = preview(Some(&emptied), &d, &plan, &[], &[], &[emptied.epoch]);
    assert!(!p.ok, "{:?}", p.problems);
    assert!(p.problems.contains(&Problem::StillMoving {
        epochs: vec![emptied.epoch]
    }));
    // every version settled: it may go
    let p = preview(Some(&emptied), &d, &plan, &[], &[], &[]);
    assert!(
        !p.problems
            .iter()
            .any(|x| matches!(x, Problem::StillMoving { .. })),
        "{:?}",
        p.problems
    );
}

#[test]
fn the_weaker_of_two_layouts_is_what_holds_under_both() {
    let one = survival(&map_of(Rule::ONE_SERVER, &[&[12]]));
    let three = survival(&map_of(Rule::THREE_DCS_ONE_SERVER, &[&[6], &[6], &[6]]));
    let both = one.both(&three);
    assert!(both.disk && !both.server && !both.dc);
    assert!(three.at_least(&one) && !one.at_least(&three));
}

// ---- the heartbeats' moves ----

#[test]
fn a_server_heartbeat_shows_its_fill_and_what_its_pg_engine_moves() {
    use azlin_proto::pghealth::PgHealth;
    let h = PgHealth {
        bytes_left: 500,
        rate: 50,
        bytes_moved: 100,
        settled: false,
        ..PgHealth::default()
    };
    let n = crate::ctl::rebalance::node_fill_heartbeat("s1", 250, 1000, Some(&h), &[]);
    assert_eq!((n.used, n.total, n.fill_permille), (250, 1000, 250));
    assert_eq!(
        (n.remaining_bytes, n.rate, n.moved_bytes),
        (500, Some(50), 100)
    );
    assert_eq!(n.state, crate::ctl::rebalance::MoveState::Rebalancing);
    let quiet = crate::ctl::rebalance::node_fill_heartbeat("s2", 0, 0, None, &[]);
    assert_eq!(quiet.state, crate::ctl::rebalance::MoveState::Idle);
    assert!(quiet.disks.is_empty());
}
