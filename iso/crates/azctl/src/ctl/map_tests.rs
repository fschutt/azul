//! The operator flow on the map draft: a new server's disks go into burn-in, only burned-in
//! disks come in, removals wait for a published drain, and the plan says what it moves.

use std::collections::BTreeMap;

use azlin_proto::inventory::{
    disk_tag, BurnInRecord, BurnInResult, DiskRole, InvDisk, Inventory, Nic, SmartSummary,
};
use azlin_proto::keys::Seed;
use azlin_proto::placement::fixture;
use azlin_proto::placement::gate::Evidence;
use azlin_proto::placement::map::{ClusterMap, DiskId, DiskState, Rule, Server};
use azlin_proto::placement::sign::{self, MapKey, MapMemory, MapRow};

use super::map::{self, Draft};
use super::servers;

const T0: i64 = 1_760_000_000;

fn smart() -> SmartSummary {
    SmartSummary {
        readable: true,
        passed: Some(true),
        reallocated: Some(0),
        pending: Some(0),
        uncorrectable: Some(0),
        offline_uncorrectable: Some(0),
        power_on_hours: Some(1000),
        ..SmartSummary::default()
    }
}

fn inventory(seed: &Seed, models: &[&str]) -> (Inventory, BTreeMap<String, String>) {
    let mut serials = BTreeMap::new();
    let disks = models
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let serial = format!("SER{i:03}");
            let tag = disk_tag(seed, &serial);
            serials.insert(tag.clone(), serial);
            InvDisk {
                tag,
                dev: format!("sd{}", (b'a' + i as u8) as char),
                model: m.to_string(),
                firmware: String::new(),
                size_bytes: 16_000_000_000_000,
                rotational: true,
                zoned: "none".into(),
                transport: "sata".into(),
                raid_virtual: false,
                trim: Some(false),
                smart: Some(smart()),
                role: DiskRole::Data,
            }
        })
        .collect();
    let inv = Inventory {
        node_id: 7,
        reported_at: T0,
        release: "v1".into(),
        boot_slot: None,
        process_mode: false,
        virtual_disks: false,
        disks,
        nics: vec![Nic {
            name: "eno1".into(),
            speed_mbps: Some(10_000),
            up: true,
        }],
        ram_bytes: 64_000_000_000,
        ecc: Some(true),
        cpus: 8,
        clock_synced: Some(true),
        firewall: Some(true),
        arch: None,
        cpu_level: None,
        devices: Vec::new(),
    };
    (inv, serials)
}

fn draft_with_server(seed: &Seed) -> Draft {
    let mut d = Draft::first(fixture::first("eu1", Rule::ONE_SERVER, T0));
    let dc = map::ensure_dc(&mut d.map, "ams1", "ams");
    map::put_server(
        &mut d.map,
        Server {
            id: 7,
            dc,
            name: "ams1-s1".into(),
            sign_pubkey: azlin_proto::b64(seed.identity().verifying_key().as_bytes()),
            cluster_addr: "10.0.0.7:9001".into(),
            ..fixture::server(7, dc)
        },
    )
    .unwrap();
    d
}

fn passed(seed: &Seed, serial: &str, tag: &str) -> Evidence {
    let record = BurnInRecord {
        serial: serial.into(),
        tag: tag.into(),
        model: "WDC WUH721816ALE6L4".into(),
        capacity_bytes: 16_000_000_000_000,
        node_id: 7,
        run_id: format!("br_{serial}"),
        started_at: T0,
        finished_at: T0 + 300_000,
        result: BurnInResult::Passed,
        smart_before: smart(),
        smart_after: smart(),
        reason: String::new(),
    };
    let sig = record.sign(seed);
    Evidence { record, sig }
}

#[test]
fn confirm_puts_the_admitted_disks_into_burn_in_and_names_the_refused_ones() {
    let seed = Seed([1; 32]);
    let mut d = draft_with_server(&seed);
    let mut models = vec!["WDC WUH721816ALE6L4"; 11];
    models.push("WDC WD40EFAX-68JH4N1");
    let (inv, serials) = inventory(&seed, &models);
    let c = map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
    assert_eq!(c.added.len(), 11);
    assert_eq!(c.refused.len(), 1);
    assert!(c.refused[0].why.contains("SMR"), "{}", c.refused[0].why);
    assert!(d.map.disks.iter().all(|k| k.state == DiskState::BurnIn));
    assert_eq!(
        d.serials.len(),
        11,
        "the serials are kept for the burn-in gate"
    );
    // confirming again adds nothing twice
    let again = map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
    assert!(again.added.is_empty());
    assert_eq!(again.known.len(), 11);
}

#[test]
fn only_disks_with_a_passed_burn_in_come_in() {
    let seed = Seed([2; 32]);
    let mut d = draft_with_server(&seed);
    let (inv, serials) = inventory(&seed, &["WDC WUH721816ALE6L4"; 8]);
    map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
    // seven passed; the eighth has no record yet
    let evidence: Vec<Evidence> = d
        .map
        .disks
        .iter()
        .take(7)
        .map(|k| passed(&seed, &d.serials[&k.id], &k.tag))
        .collect();
    let promoted = map::promote_burned_in(&mut d, &evidence);
    assert_eq!(promoted.len(), 7);
    let eighth = d.map.disks[7].id;
    assert_eq!(d.map.disk(eighth).unwrap().state, DiskState::BurnIn);
    // forcing the eighth in by hand: the plan refuses and says why
    map::set_disk_state(&mut d.map, eighth, DiskState::In).unwrap();
    let plan = map::plan_doc(None, &d, &evidence, 0, map::DEFAULT_LINK_BYTES_PER_SEC);
    assert!(!plan.ok);
    assert_eq!(plan.gate.len(), 1);
    assert_eq!(plan.gate[0].disk, eighth);
    assert!(plan.gate[0].why.contains("burn-in"), "{}", plan.gate[0].why);
    // a record for another serial does not let it in either
    let mut other = passed(
        &seed,
        "SOMEONE-ELSE",
        &d.map.disk(eighth).unwrap().tag.clone(),
    );
    other.sig = other.record.sign(&seed);
    let mut ev2 = evidence.clone();
    ev2.push(other);
    let plan = map::plan_doc(None, &d, &ev2, 0, map::DEFAULT_LINK_BYTES_PER_SEC);
    assert!(!plan.ok, "a record for another serial");
    // with its own passed record the draft is ready, and the plan warns that one server holds all
    ev2.push(passed(
        &seed,
        &d.serials[&eighth],
        &d.map.disk(eighth).unwrap().tag.clone(),
    ));
    ev2.retain(|e| e.record.serial != "SOMEONE-ELSE");
    let plan = map::plan_doc(None, &d, &ev2, 0, map::DEFAULT_LINK_BYTES_PER_SEC);
    assert!(plan.ok, "{:?}", plan.warnings);
    assert!(plan.warnings.iter().any(|w| w.contains("one server")));
}

#[test]
fn a_server_is_removed_only_after_a_published_drain() {
    let seed = Seed([3; 32]);
    let mut d = draft_with_server(&seed);
    let (inv, serials) = inventory(&seed, &["WDC WUH721816ALE6L4"; 6]);
    map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
    for k in d.map.disks.iter_mut() {
        k.state = DiskState::In;
    }
    let published = d.map.clone();
    let mut next = Draft::on(&published, T0);
    assert!(
        map::remove_server(Some(&published), &mut next.map, 7, false).is_err(),
        "still in"
    );
    assert_eq!(map::drain_server(&mut next.map, 7).unwrap(), 6);
    assert!(next
        .map
        .disks
        .iter()
        .all(|k| k.state == DiskState::Draining));
    let drained = next.map.clone();
    let mut after = Draft::on(&drained, T0);
    assert_eq!(
        map::remove_server(Some(&drained), &mut after.map, 7, false).unwrap(),
        6
    );
    assert!(after.map.disks.iter().all(|k| k.state == DiskState::Out));
    // a dead server goes at once with --force
    let mut dead = Draft::on(&published, T0);
    assert_eq!(
        map::remove_server(Some(&published), &mut dead.map, 7, true).unwrap(),
        6
    );
    // the map says that the server is out, not only its disks: that takes it off the links
    for removed in [&after.map, &dead.map] {
        use azlin_proto::placement::ServerState;
        assert_eq!(removed.server(7).unwrap().state, ServerState::Removed);
        assert!(!removed.voting().contains(&7) && !removed.seeds.contains(&7));
        removed.validate().expect("a map that can be published");
        let mut still_in = removed.clone();
        still_in.disks[0].state = DiskState::In;
        assert!(still_in.validate().is_err(), "a removed server with a disk");
        let mut votes = removed.clone();
        votes.meta_eligible.push(7);
        assert!(votes.validate().is_err(), "a removed server that votes");
    }
}

/// Where the servers that stay are no majority of the voters, the removed one has to run on until the voters were changed: the plan
/// says so before anybody switches it off.
#[test]
fn the_plan_says_when_a_removed_server_has_to_run_on() {
    let line = |servers: &[u32]| -> Vec<String> {
        let seed = Seed([3; 32]);
        let mut published = draft_with_server(&seed).map;
        for id in servers {
            let dc = published.servers[0].dc;
            map::put_server(&mut published, fixture::server(*id, dc)).unwrap();
        }
        let mut next = Draft::on(&published, T0);
        map::remove_server(Some(&published), &mut next.map, 7, true).unwrap();
        map::plan_doc(Some(&published), &next, &[], 0, 1).changes
    };
    let two = line(&[8]);
    assert!(
        two.iter().any(|l| l.starts_with(
            "server ams1-s1 is removed: if it still runs and was not replaced, leave it on until"
        )),
        "{two:?}"
    );
    // it voted with both others: they are a majority without it
    let three = line(&[8, 9]);
    assert_eq!(
        three,
        [
            "server s8 votes from now on, alone",
            "apps ask first: server s8, s9",
            "server ams1-s1 is removed: the others let it in no more",
        ]
    );
}

/// One server that votes alone among three stops the cluster when it stops. So the third server makes three voters, in one
/// datacenter too, and the operator signs a plan that names them. Five vote only by his word.
#[test]
fn three_servers_vote_as_soon_as_there_are_three() {
    let mut published = draft_with_server(&Seed([3; 32])).map;
    let dc = published.servers[0].dc;
    let mut join = |id: u32| {
        let before = published.clone();
        let mut next = Draft::on(&before, T0);
        map::put_server(&mut next.map, fixture::server(id, dc)).unwrap();
        published = next.map.clone();
        let plan = map::plan_doc(Some(&before), &next, &[], 0, 1).changes;
        (published.voting(), plan)
    };
    assert_eq!(join(8).0, [7]);
    let (voting, plan) = join(9);
    assert_eq!(voting, [7, 8, 9]);
    assert!(
        plan.contains(&"3 servers vote from now on: ams1-s1, s8, s9".to_string()),
        "{plan:?}"
    );
    for id in [10, 11, 12] {
        let (voting, plan) = join(id);
        assert_eq!(voting, [7, 8, 9]);
        assert!(!plan.iter().any(|l| l.contains("vote")), "{plan:?}");
    }
    let mut five = published.clone();
    map::set_voters(&mut five, 5, &[]).unwrap();
    assert_eq!(five.voting().len(), 5);
    assert!(
        map::set_voters(&mut five, 2, &[]).is_err(),
        "no majority of two"
    );
    assert!(
        map::set_voters(&mut five, 3, &[7, 8]).is_err(),
        "two for three votes"
    );
    assert!(
        map::set_voters(&mut five, 1, &[77]).is_err(),
        "no server of it"
    );
    // five stay five when another server joins, and are three when only four are left
    map::put_server(&mut five, fixture::server(13, dc)).unwrap();
    assert_eq!(five.voting().len(), 5);
    let before = five.clone();
    for id in [11, 12, 13] {
        map::remove_server(Some(&before), &mut five, id, true).unwrap();
    }
    assert_eq!(five.voting(), [7, 8, 9]);
}

/// The operator chose server 7 alone to vote. Without it nobody would be chosen, and that means that every server may vote and gets
/// the keys of the metadata group. So it goes only after he has chosen others. A new machine in its place is chosen like it was.
#[test]
fn the_last_server_that_was_chosen_to_vote_is_not_removed() {
    let mut chosen = draft_with_server(&Seed([3; 32])).map;
    let dc = chosen.servers[0].dc;
    for id in [8, 9, 10] {
        map::put_server(&mut chosen, fixture::server(id, dc)).unwrap();
    }
    map::set_voters(&mut chosen, 1, &[7]).unwrap();

    let mut next = chosen.clone();
    assert_eq!(
        map::remove_server(None, &mut next, 7, true),
        Err(map::StaysIn::OnlyVoter { server: 7 })
    );
    assert_eq!(next, chosen, "a refusal changes nothing");
    map::remove_server(None, &mut next, 8, true).unwrap();
    assert_eq!(next.voting(), [7], "another one goes");
    map::set_voters(&mut next, 1, &[9]).unwrap();
    map::remove_server(None, &mut next, 7, true).unwrap();
    assert_eq!((next.voting(), next.meta_eligible), (vec![9], vec![9]));

    let mut replaced = chosen;
    map::replace_server(None, &mut replaced, 7, fixture::server(11, dc)).unwrap();
    assert_eq!(
        (replaced.voting(), &replaced.meta_eligible),
        (vec![11], &vec![11])
    );
    replaced.validate().expect("a map that can be published");
}

/// Five servers vote by the operator's word. One is lost and a new machine takes its place: five still vote.
#[test]
fn a_replaced_server_leaves_five_voters_five() {
    let mut five = draft_with_server(&Seed([3; 32])).map;
    let dc = five.servers[0].dc;
    for id in [8, 9, 10, 11] {
        map::put_server(&mut five, fixture::server(id, dc)).unwrap();
    }
    map::set_voters(&mut five, 5, &[]).unwrap();
    map::replace_server(None, &mut five, 8, fixture::server(12, dc)).unwrap();
    assert_eq!(five.voting(), [7, 9, 10, 11, 12]);
}

/// S0573: a server that was removed does not come back, and its number and its keys go to no other machine.
#[test]
fn a_removed_server_is_not_put_back() {
    let mut d = draft_with_server(&Seed([3; 32])).map;
    let dc = d.servers[0].dc;
    for id in [8, 9] {
        map::put_server(&mut d, fixture::server(id, dc)).unwrap();
    }
    map::remove_server(None, &mut d, 9, true).unwrap();
    let refused = |s: Server| {
        let before = d.clone();
        let mut next = d.clone();
        let why = map::put_server(&mut next, s).expect_err("it is refused");
        assert_eq!(next, before, "a refusal changes nothing");
        format!("{why:#}")
    };
    let why = refused(fixture::server(9, dc));
    assert!(why.contains("a removed server never comes back"), "{why}");
    // another machine under the number of a server, removed or not
    for id in [8, 9] {
        let why = refused(Server {
            id,
            ..fixture::server(20, dc)
        });
        assert!(
            why.contains("removed") || why.contains("other keys"),
            "{why}"
        );
    }
    // the removed server with a new number
    let why = refused(Server {
        id: 21,
        ..fixture::server(9, dc)
    });
    assert!(why.contains("has the key of server"), "{why}");
}

/// TESTREVIEW27 (map_tests.rs:190): a removal was allowed as soon as the drain was published.
/// Draining -> Out moves no position, so `map apply`'s unsettled gate (moves only) never asked
/// whether the drain had copied anything away.
#[test]
fn taking_a_draining_disk_out_waits_for_its_drain_to_settle() {
    let seed = Seed([3; 32]);
    let mut d = draft_with_server(&seed);
    let (inv, serials) = inventory(&seed, &["WDC WUH721816ALE6L4"; 6]);
    map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
    for k in d.map.disks.iter_mut() {
        k.state = DiskState::In;
    }
    let published = d.map.clone();
    let mut next = Draft::on(&published, T0);
    assert_eq!(map::drain_server(&mut next.map, 7).unwrap(), 6);
    let draining = next.map.clone();
    // the drain itself moves shards: it is not a drained-out disk
    assert!(map::drained_out(Some(&published), &draining).is_empty());
    let mut after = Draft::on(&draining, T0);
    assert_eq!(
        map::remove_server(Some(&draining), &mut after.map, 7, false).unwrap(),
        6
    );
    let out = map::drained_out(Some(&draining), &after.map);
    let seven: Vec<DiskId> = draining.disks_of(7).map(|k| k.id).collect();
    assert_eq!(out, seven, "every disk of server 7 leaves a drain");
    // the drain's version has not settled everywhere: the removal waits, with no moves of its own
    assert_eq!(
        map::settle_wait(false, &out, &[draining.epoch]),
        Some(vec![draining.epoch])
    );
    // settled: it goes
    assert_eq!(map::settle_wait(false, &out, &[]), None);
    // a change that only moves data keeps its rule: one unsettled version is fine, two are not
    assert_eq!(map::settle_wait(true, &[], &[4]), None);
    assert_eq!(map::settle_wait(true, &[], &[3, 4]), Some(vec![3, 4]));
    assert_eq!(map::settle_wait(false, &[], &[3, 4]), None);
}

/// TESTREVIEW27 (sign_tests.rs:262): what every node refuses is never signed. A draft that drops a
/// disk of the published epoch (it could come back "new" and be burnt in with its data), or moves
/// one against the table (in -> burn-in), gets a plan that names it and cannot be applied; a drain
/// of the same disk plans.
#[test]
fn a_draft_that_drops_a_disk_or_burns_in_one_with_data_is_never_signed() {
    let seed = Seed([6; 32]);
    let mut d = draft_with_server(&seed);
    let (inv, serials) = inventory(&seed, &["WDC WUH721816ALE6L4"; 8]);
    map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
    for k in d.map.disks.iter_mut() {
        k.state = DiskState::In;
    }
    let published = d.map.clone();
    let disk = published.disks[2].id;
    let plan_of = |change: &dyn Fn(&mut Draft)| {
        let mut next = Draft::on(&published, T0);
        change(&mut next);
        map::plan_doc(
            Some(&published),
            &next,
            &[],
            0,
            map::DEFAULT_LINK_BYTES_PER_SEC,
        )
    };
    let dropped = plan_of(&|n: &mut Draft| n.map.disks.retain(|k| k.id != disk));
    assert!(!dropped.ok);
    let why = dropped.error.clone().unwrap_or_default();
    assert!(
        why.contains(&format!("disk {disk} (in) is no longer in the map")),
        "{why}"
    );
    let burnt = plan_of(&|n: &mut Draft| {
        if let Some(k) = n.map.disks.iter_mut().find(|k| k.id == disk) {
            k.state = DiskState::BurnIn;
        }
    });
    assert!(!burnt.ok);
    let why = burnt.error.clone().unwrap_or_default();
    assert!(
        why.contains(&format!("disk {disk} cannot go from in to burn-in")),
        "{why}"
    );
    // the drain the table allows plans
    let drained = plan_of(&|n: &mut Draft| {
        map::set_disk_state(&mut n.map, disk, DiskState::Draining).unwrap();
    });
    assert_eq!(drained.error, None, "{:?}", drained.warnings);
}

/// TESTREVIEW27 (map_tests.rs:229, :190), through `map apply` on the stand-in database: a
/// draining disk goes out only once the servers' heartbeats show its drain's epoch settled.
/// With no server heard (no heartbeat, or only stale ones) nothing shows the drain copied
/// anything away, so apply refuses; a fresh heartbeat settled below the drain's epoch is refused;
/// settled at it, the plan goes through. Before, no fresh heartbeat counted as "nothing unsettled"
/// and the draining disk went out unchecked.
#[test]
fn map_apply_refuses_a_draining_disk_out_until_its_drain_settles() {
    let dir = tempfile::tempdir().unwrap();
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (key, _) = map::key_init_with(&ctl, "trial", map::Root::Open(&fixture::root()))
            .await
            .unwrap();
        let seed = Seed([7; 32]);
        let mut d = draft_with_server(&seed);
        let (inv, serials) = inventory(&seed, &["WDC WUH721816ALE6L4"; 8]);
        map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
        for k in d.map.disks.iter_mut() {
            k.state = DiskState::In;
        }
        let first = d.map.clone();
        map::publish(&ctl, &key.sign(&first).unwrap())
            .await
            .unwrap();
        let disk = first.disks[2].id;
        let mut draining = first.successor(T0);
        map::set_disk_state(&mut draining, disk, DiskState::Draining).unwrap();
        map::publish(&ctl, &key.sign(&draining).unwrap())
            .await
            .unwrap();
        let mut out = Draft::on(&draining, T0);
        map::set_disk_state(&mut out.map, disk, DiskState::Out).unwrap();
        map::save_draft("trial", &out).unwrap();
        let apply = || {
            let ctl = &ctl;
            async move {
                map::apply(
                    ctl,
                    "trial",
                    "eu1",
                    map::DEFAULT_LINK_BYTES_PER_SEC,
                    true,
                    true,
                    false,
                    None,
                )
                .await
                .map_err(|e| format!("{e:#}"))
            }
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let drain_epoch = draining.epoch;
        let beat = |reported_at: i64, settled: u64| {
            let ctl = &ctl;
            async move {
                let health = azlin_proto::pghealth::PgHealth {
                    epoch: Some(drain_epoch),
                    settled_epoch: Some(settled),
                    ..Default::default()
                };
                ctl.client
                    .execute(
                        "insert or replace into node_status(node_id, reported_at, map_epoch, pg_health) values(7, ?, ?, ?)",
                        azlin_proto::args![reported_at, drain_epoch, serde_json::to_string(&health).unwrap()],
                    )
                    .await
                    .unwrap();
            }
        };
        // no server heard at all
        let why = apply()
            .await
            .expect_err("a drain nobody reported on went out");
        assert!(why.contains("no server of the map reported"), "{why}");
        assert!(why.contains(&format!("[{disk}]")), "{why}");
        // heard, but settled only under the epoch before the drain
        beat(now, first.epoch).await;
        let why = apply().await.expect_err("an unsettled drain went out");
        assert!(
            why.contains(&format!("epochs [{drain_epoch}] are unsettled")),
            "{why}"
        );
        // settled under the drain's epoch: the plan goes through
        beat(now, drain_epoch).await;
        let plan = apply().await.expect("a settled drain goes out");
        // and it names what it publishes (X-AR4-25): the map of the cluster, a database record
        assert!(plan.is_destructive() && plan.dry_run, "{plan:?}");
        assert_eq!(plan.targets().len(), 1);
        assert_eq!(
            plan.targets()[0].kind,
            super::target::TargetKind::Database,
            "{:?}",
            plan.targets()
        );
        assert!(
            plan.targets()[0].words.contains("eu1"),
            "{:?}",
            plan.targets()
        );
        // the same report, but stale: nobody vouches for it any more
        beat(now - 3_600, drain_epoch).await;
        let why = apply().await.expect_err("a stale report let the disk out");
        assert!(why.contains("no server of the map reported"), "{why}");
        let n = ctl
            .client
            .query("select count(*) as n from cluster_maps", vec![])
            .await
            .unwrap();
        assert_eq!(
            n.first().map(|r| r.i64("n")),
            Some(2),
            "a dry run publishes nothing"
        );
    });
}

#[test]
fn a_replaced_disk_drains_and_its_successor_starts_burn_in() {
    let seed = Seed([4; 32]);
    let mut d = draft_with_server(&seed);
    let (inv, serials) = inventory(&seed, &["WDC WUH721816ALE6L4"; 6]);
    map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
    for k in d.map.disks.iter_mut() {
        k.state = DiskState::In;
    }
    let old = map::disk_by_serial(&d, "SER002").unwrap();
    // the new report: SER002 swapped for NEW999
    let (mut inv2, mut serials2) = inventory(&seed, &["WDC WUH721816ALE6L4"; 6]);
    let new_tag = disk_tag(&seed, "NEW999");
    inv2.disks[2].tag = new_tag.clone();
    serials2.insert(new_tag.clone(), "NEW999".into());
    let c = map::replace_disk(&mut d, old, false, &inv2, &serials2).unwrap();
    assert_eq!(d.map.disk(old).unwrap().state, DiskState::Draining);
    assert_eq!(c.added.len(), 1);
    assert_eq!(c.added[0].1, new_tag);
    let new_id = c.added[0].0;
    assert_ne!(new_id, old, "a disk id is never reused");
    assert_eq!(d.map.disk(new_id).unwrap().state, DiskState::BurnIn);
}

#[test]
fn a_disk_never_comes_back_from_out_in_the_draft() {
    let seed = Seed([5; 32]);
    let mut d = draft_with_server(&seed);
    let id = map::add_disk(&mut d.map, 7, "t1", 16_000, 1000).unwrap();
    map::set_disk_state(&mut d.map, id, DiskState::Out).unwrap();
    assert!(map::set_disk_state(&mut d.map, id, DiskState::In).is_err());
    assert!(map::set_disk_weight(&mut d.map, id, 20_000).is_err());
    assert!(
        map::add_disk(&mut d.map, 99, "t2", 1, 1000).is_err(),
        "no such server"
    );
}

#[test]
fn amounts_are_read_in_cents() {
    assert_eq!(servers::cents("2499.00").unwrap(), 249_900);
    assert_eq!(servers::cents("514").unwrap(), 51_400);
    assert_eq!(servers::cents("117,5").unwrap(), 11_750);
    assert!(servers::cents("12.345").is_err());
    assert!(servers::cents("-3").is_err());
    assert!(servers::cents("").is_err());
}

/// Every `azctl ...` the boot instructions of `server add` name is a command azctl takes: the
/// operator types them as they stand (it named `azctl release status`, which does not exist, and
/// `azctl server status <name>` where the command takes the server's id).
#[test]
fn every_command_the_boot_instructions_name_parses() {
    use clap::Parser;
    let spec = servers::AddSpec {
        name: "ams1-s1".into(),
        boot: "virtual-media".into(),
        ..Default::default()
    };
    let iso = servers::iso_hint();
    let t = servers::boot_instructions(&spec, 7, std::path::Path::new("/tmp/n/node.toml"), &iso);
    let named: Vec<&str> = t
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|c| c.starts_with("azctl "))
        .collect();
    assert!(!named.is_empty(), "{t}");
    for c in named {
        let r = super::Cli::try_parse_from(c.split_whitespace());
        assert!(
            r.is_ok(),
            "`{c}` does not parse: {:?}",
            r.err().map(|e| e.to_string())
        );
    }
}

/// REVIEW28 C2-4 (servers.rs hint): the rescue instructions named `<disk image url>` for a script
/// that takes a local file and fetches nothing, and said nothing of the wall that stops it at a
/// disk that carries a node's label. The file the script is given is the one `azctl` copies
/// (`/tmp/azlin-image.img.zst`, `/tmp/node.toml`), and the way past the wall is named.
#[test]
fn the_rescue_instructions_name_the_local_files_and_the_labelled_disk_wall() {
    let spec = servers::AddSpec {
        name: "ams1-s1".into(),
        boot: "rescue".into(),
        ..Default::default()
    };
    let t = servers::boot_instructions(
        &spec,
        7,
        std::path::Path::new("/tmp/n/node.toml"),
        "https://x/azlin.iso",
    );
    assert!(!t.contains("url"), "the script fetches nothing: {t}");
    assert!(
        t.contains("provision-rescue.sh /tmp/azlin-image.img.zst /tmp/node.toml"),
        "{t}"
    );
    assert!(t.contains("WIPE_LABELLED=1"), "{t}");
    assert!(t.contains("/tmp/n/node.toml"), "{t}");
}

/// TESTREVIEW27 inventory_tests.rs:230: the configuration check's fixes name commands to type;
/// `azctl firewall enable` and `azctl node status` were named and exist nowhere (the firewall is
/// always on), `azctl rollout` and `azctl server confirm` lacked what they need. Every backticked
/// `azctl ...` of the check's rows parses, a placeholder (`<version>`, `{sid}`) taken as `1`.
#[test]
fn every_fix_the_configuration_check_names_parses() {
    use clap::Parser;
    let src = include_str!("../../../azlin-proto/src/hwcheck.rs");
    let named: Vec<&str> = src
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|c| c.starts_with("azctl "))
        .collect();
    assert!(named.len() >= 3, "{named:?}");
    for c in named {
        let words = c.split_whitespace().map(|w| {
            if (w.starts_with('<') && w.ends_with('>')) || (w.starts_with('{') && w.ends_with('}'))
            {
                "1"
            } else {
                w
            }
        });
        let r = super::Cli::try_parse_from(words);
        assert!(
            r.is_ok(),
            "`{c}` does not parse: {:?}",
            r.err().map(|e| e.to_string())
        );
    }
}

/// `server add --offsite` writes the one-server stage's off-site target into node.toml, and its
/// plan names the target without its password.
#[test]
fn server_add_with_offsite_writes_the_target_into_node_toml() {
    let mut spec = servers::AddSpec {
        name: "ams1-s1".into(),
        out_dir: "/tmp/n".into(),
        ..Default::default()
    };
    let plain = servers::add_steps(&spec, "trial");
    assert!(!plain.iter().any(|s| s.contains("[offsite]")), "{plain:?}");
    spec.offsite = Some(azlin_proto::node_toml::OffsiteToml {
        url: Some("https://dav.example.net/azlin/".into()),
        user: Some("u1".into()),
        password: Some("pw-secret".into()),
        ..Default::default()
    });
    let steps = servers::add_steps(&spec, "trial");
    let step = steps.iter().find(|s| s.contains("[offsite]"));
    assert!(
        step.is_some_and(|s| s.contains("https://dav.example.net/azlin/")),
        "{steps:?}"
    );
    assert!(!steps.iter().any(|s| s.contains("pw-secret")), "{steps:?}");
}

#[test]
fn the_boot_instructions_bring_node_toml_on_an_azlinesp_volume() {
    let spec = servers::AddSpec {
        name: "ams1-s1".into(),
        boot: "virtual-media".into(),
        info: azlin_proto::inventory::ServerInfo {
            ipmi_addr: "10.1.2.3".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let t = servers::boot_instructions(
        &spec,
        7,
        std::path::Path::new("/tmp/n/node.toml"),
        "https://x/azlin.iso",
    );
    assert!(t.contains("AZLINESP"));
    assert!(t.contains("/tmp/n/node.toml"));
    assert!(t.contains("10.1.2.3"));
    assert!(t.contains("server confirm"));
}

/// A local VM's disks are QEMU's: they spin and take TRIM as far as the guest can tell, which on
/// hardware means a drive-managed SMR disk. The node says its disks are virtual (its node.toml's
/// [dev] virtual_disks), and `server confirm` takes them as it takes process mode's directories;
/// the same disk on a server's report is refused.
#[test]
fn confirm_takes_a_vm_s_virtual_disks_and_refuses_the_same_disk_on_hardware() {
    let seed = Seed([9; 32]);
    let (mut inv, serials) = inventory(&seed, &["QEMU HARDDISK"]);
    inv.disks[0].trim = Some(true);
    let mut d = draft_with_server(&seed);
    let hw = map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
    assert_eq!(hw.refused.len(), 1, "on hardware it reads as SMR");
    inv.virtual_disks = true;
    let mut d = draft_with_server(&seed);
    let vm = map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
    assert_eq!(vm.added.len(), 1, "{:?}", vm.refused);
}

fn lost_node() -> super::signed::Signed<azlin_proto::control::Node> {
    super::signed::Signed::for_test(azlin_proto::control::Node {
        id: 7,
        block_id: 3,
        slot: 0,
        name: "s1".into(),
        sign_pubkey: "sign7".into(),
        mesh_id: String::new(),
        box_pubkey: "box7".into(),
        cluster_addr: "10.0.0.7:7000".into(),
        public_url: "https://s1.example".into(),
        desired_release: None,
        created_at: T0 - 86_400,
        ipv4: Some("203.0.113.7".into()),
        ipv6: None,
        site: Some("ams1".into()),
        profile: None,
        datacenter: None,
    })
}

/// `server add --replace s1` (any provider): the replacement takes the lost node's block and slot,
/// so the buckets that point at that block are served again by it, and the lost node's rows go
/// first (one transaction), which fences it: its peers stop trusting it and it refuses S3.
#[test]
fn a_replacement_takes_the_lost_node_s_block_and_slot_and_fences_it_first() {
    let spec = servers::AddSpec {
        name: "s1".into(),
        dc: "ams1".into(),
        replace: Some("s1".into()),
        ..Default::default()
    };
    let p = servers::replace_plan(&lost_node(), &spec, true).unwrap();
    assert_eq!((p.block_id, p.slot, p.old_id), (3, 0, 7));
    // the fence is fleet::Fence's, whose effect - no row of the old node left, its blocks
    // rekeyed - is tested on the stand-in database (cluster_keys_tests.rs, TESTREVIEW27
    // map_tests.rs:394); the plan names it first
    assert!(
        p.steps.first().is_some_and(|s| s.starts_with("fence s1")),
        "{:?}",
        p.steps
    );
    // the lost server leaves the map draft for good: its disks go out, its shards come back
    // from the copy or from the peers
    assert!(
        p.steps.iter().any(|s| s.contains("offsite restore")),
        "{:?}",
        p.steps
    );
}

/// The replacement's row must carry the operator's signature (a token-master generation): without
/// the key in this keychain nothing is fenced or registered.
#[test]
fn a_replacement_without_the_operator_s_signing_key_is_refused() {
    let spec = servers::AddSpec {
        name: "s1".into(),
        dc: "ams1".into(),
        replace: Some("s1".into()),
        ..Default::default()
    };
    let e = servers::replace_plan(&lost_node(), &spec, false).unwrap_err();
    assert!(e.contains("token master"), "{e}");
}

/// A replacement names neither a block nor a slot: it takes the lost node's.
#[test]
fn a_replacement_names_no_block_or_slot_of_its_own() {
    for spec in [
        servers::AddSpec {
            replace: Some("s1".into()),
            block: Some("b9".into()),
            ..Default::default()
        },
        servers::AddSpec {
            replace: Some("s1".into()),
            slot: Some(2),
            ..Default::default()
        },
    ] {
        assert!(servers::replace_plan(&lost_node(), &spec, true).is_err());
    }
    use clap::Parser;
    // the profile is named as for any server: the replacement may be other hardware
    let c = "azctl server add --name s1 --dc ams1 --profile t640-x86-v4-xfs12disk --replace s1 --boot rescue";
    let r = super::Cli::try_parse_from(c.split_whitespace());
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.to_string()));
}

/// A directory disk (process mode) or a VM's virtual disk stands in for a disk of the first
/// server: the stage-0 map gives each 16 TB, and so must `server confirm`. It gave a 64 MiB
/// directory its size, 0 GB, so its placement weight was 0: in the store catalogue's
/// fill-then-add-bays five new disks joined and `map plan` moved nothing to them.
#[test]
fn a_stand_in_disk_joins_the_map_as_big_as_the_stage_0_map_makes_its_neighbours() {
    let seed = Seed([9; 32]);
    let (mut inv, serials) = inventory(&seed, &["dir", "QEMU HARDDISK"]);
    inv.disks[0].transport = "dir".into();
    inv.disks[0].size_bytes = 64 << 20;
    inv.disks[1].size_bytes = 2_000_000_000;
    inv.process_mode = true;
    let mut d = draft_with_server(&seed);
    map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
    let dir = d
        .map
        .disks
        .iter()
        .find(|k| k.tag == inv.disks[0].tag)
        .unwrap();
    assert_eq!(dir.capacity_gb, azlin_proto::inventory::STAND_IN_DISK_GB);
    // the same report from a VM: its virtual disks stand in too
    inv.virtual_disks = true;
    let mut d = draft_with_server(&seed);
    map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
    for k in d.map.disks.iter().filter(|k| k.server == 7) {
        assert_eq!(
            k.capacity_gb,
            azlin_proto::inventory::STAND_IN_DISK_GB,
            "{}",
            k.tag
        );
    }
    // a disk of hardware keeps its size
    let (hw, serials) = inventory(&seed, &["ST16000NM001G"]);
    let mut d = draft_with_server(&seed);
    map::confirm_server(&mut d, 7, &hw, &serials).unwrap();
    let k = d
        .map
        .disks
        .iter()
        .find(|k| k.tag == hw.disks[0].tag)
        .unwrap();
    assert_eq!(k.capacity_gb, 16_000);
}

/// `map apply` right after a burn-in passed could miss its record (it reached Turso at the
/// node's next look, minutes later) and left the disk in burn-in without a word. What each disk
/// that stays in burn-in waits for is said: a passed run whose record is not in Turso yet, a
/// run still going (how far), a failed one (why), a disk its node has not reported.
#[test]
fn every_disk_that_stays_in_burn_in_is_named_with_why() {
    use azlin_proto::disklife::burnin::Progress;
    use azlin_proto::disklife::{DiskRow, Lifecycle};
    use azlin_proto::inventory::BurnInResult;
    let row = |result: Option<BurnInResult>, reason: Option<&str>| {
        let mut p = Progress::start("br_1", "t1", "azlin-data12", 4_000_000_000, 1_000);
        p.result = result;
        p.reason = reason.unwrap_or_default().to_string();
        DiskRow {
            node_id: 1,
            tag: "t1".into(),
            label: "azlin-data12".into(),
            dev: "sdm".into(),
            slot: String::new(),
            map_disk: None,
            map_state: None,
            lifecycle: Lifecycle::BurnIn,
            burnin: Some(p),
            health: None,
            assessment: None,
            live: None,
            live_bytes: None,
            updated_at: 1_000,
        }
    };
    let passed = row(Some(BurnInResult::Passed), None);
    let failed = row(Some(BurnInResult::Failed), Some("SMART 5 grew by 40"));
    let running = row(None, None);
    assert_eq!(map::burnin_state(Some(&passed)), map::BurnInState::Passed);
    assert_eq!(
        map::burnin_state(Some(&failed)),
        map::BurnInState::Failed("SMART 5 grew by 40".into())
    );
    assert!(matches!(
        map::burnin_state(Some(&running)),
        map::BurnInState::Running(_)
    ));
    assert_eq!(map::burnin_state(None), map::BurnInState::Unknown);
    let notes = map::burnin_notes(&[
        (13, map::BurnInState::Passed),
        (14, map::BurnInState::Running(420)),
        (15, map::BurnInState::Failed("SMART 5 grew by 40".into())),
        (16, map::BurnInState::Unknown),
    ]);
    assert_eq!(notes.len(), 4, "{notes:?}");
    assert!(
        notes[0].contains("disk 13") && notes[0].contains("record"),
        "{}",
        notes[0]
    );
    assert!(
        notes[1].contains("disk 14") && notes[1].contains("42"),
        "{}",
        notes[1]
    );
    assert!(
        notes[2].contains("disk 15") && notes[2].contains("SMART 5"),
        "{}",
        notes[2]
    );
    assert!(notes[3].contains("disk 16"), "{}", notes[3]);
}

/// `map apply` signs no third placement change while two are unsettled (planning/architecture.md §2.11): an
/// epoch is settled once every live node reported every group in place under it or a later one;
/// a node that never settled holds every epoch open.
#[test]
fn the_epochs_above_the_lowest_settled_one_are_unsettled() {
    let published = [3, 4, 5];
    assert_eq!(
        map::unsettled_epochs(&published, &[Some(5), Some(5)]),
        Vec::<u64>::new()
    );
    assert_eq!(
        map::unsettled_epochs(&published, &[Some(5), Some(4)]),
        vec![5]
    );
    assert_eq!(
        map::unsettled_epochs(&published, &[Some(3), Some(5)]),
        vec![4, 5]
    );
    assert_eq!(
        map::unsettled_epochs(&published, &[None, Some(5)]),
        vec![3, 4, 5]
    );
    assert_eq!(
        map::unsettled_epochs(&published, &[]),
        Vec::<u64>::new(),
        "no node: nothing waits"
    );
}

/// The maps 1 to `n` of a cluster with their rows; each `tweak` gives another history.
fn chain(n: u64, tweak: i64) -> Vec<(MapRow, ClusterMap)> {
    let mut out = Vec::new();
    let mut map = fixture::first("eu1", Rule::ONE_SERVER, T0 + tweak);
    for _ in 0..n {
        let next = map.successor(T0);
        out.push((fixture::map_key(0).sign(&map).unwrap(), map));
        map = next;
    }
    out
}

/// DOCS27 #6: a control database restored from an export older than the last `map apply` holds
/// an older epoch than the servers. The epochs this computer kept are published again only when
/// it kept every one between the two; the ones it lacks are named.
#[test]
fn the_epochs_a_restored_database_lacks_are_named_until_every_one_is_kept() {
    let (ours, fork) = (chain(7, 0), chain(7, 1));
    let back = |have, theirs, held: Option<&MapMemory>, kept: &[&(MapRow, ClusterMap)]| {
        let copy = |epoch: u64| kept.iter().find(|(row, _)| row.epoch == epoch);
        map::way_back(have, theirs, held, |epoch| {
            copy(epoch).map(|both| (*both).clone())
        })
        .map(|rows| rows.iter().map(|r| r.epoch).collect::<Vec<u64>>())
    };
    let missing = |epochs: &[u64]| Err(map::NoWayBack::Missing(epochs.to_vec()));
    let [e1, e5, e6, e7] = [&ours[0], &ours[4], &ours[5], &ours[6]];
    assert_eq!(back(4, 7, None, &[e5, e6, e7]), Ok(vec![5, 6, 7]));
    assert_eq!(back(4, 7, None, &[e5, e7]), missing(&[6]));
    assert_eq!(back(4, 7, None, &[]), missing(&[5, 6, 7]));
    assert_eq!(back(7, 7, None, &[]), Ok(vec![]), "not behind");
    assert_eq!(back(0, 1, None, &[e1]), Ok(vec![1]));
    // a copy of a map that lost a race, which no server has: it is not the one that epoch 7 names
    assert_eq!(back(4, 7, None, &[e5, &fork[5], e7]), missing(&[6]));
    // nor is it the newest one that this computer has seen
    let held = MapMemory::of(&e7.0, &e7.1);
    assert_eq!(back(4, 7, Some(&held), &[e5, e6, e7]), Ok(vec![5, 6, 7]));
    assert_eq!(back(4, 7, Some(&held), &[e5, e6, &fork[6]]), missing(&[7]));
    // a record lives under the environment, one file per cluster and epoch
    assert!(map::records_dir("trial").ends_with("trial/maps"));
}

/// The hostile act: somebody runs server 8 and lets its heartbeat say that it holds map 9,223,372,036,854,775,807. Nobody signs a
/// heartbeat. `map apply` answers at once instead of looking for that many maps, it names the server, and a draft that removes it is
/// not held up by what it says.
#[test]
fn a_server_that_says_a_huge_map_number_is_named_and_can_be_removed() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let key = map::map_key("trial").unwrap();
        let mut second = first.successor(T0);
        let dc = second.servers[0].dc;
        map::put_server(&mut second, fixture::server(8, dc)).unwrap();
        map::publish(&ctl, &key.sign(&second).unwrap())
            .await
            .unwrap();
        let now = azlin_proto::control::DB_NOW_SQL;
        ctl.client
            .execute(
                &format!("insert into node_status (node_id, received_at, reported_at, map_epoch) values (8, {now}, {now}, ?)"),
                azlin_proto::args![i64::MAX],
            )
            .await
            .unwrap();
        let mut draft = Draft::on(&second, T0);
        draft.map.operator = "Nord".into();
        map::save_draft("trial", &draft).unwrap();
        let plan = || map::apply(&ctl, "trial", "eu1", 1, true, true, false, None);
        let why = format!(
            "{:#}",
            plan().await.expect_err("it says more than there is")
        );
        assert!(why.contains("server 8 says that it holds"), "{why}");
        assert!(why.contains("azctl server remove 8 --force"), "{why}");

        map::remove_server(Some(&second), &mut draft.map, 8, true).unwrap();
        map::save_draft("trial", &draft).unwrap();
        plan().await.expect("the server that says so is not asked");
    });
}

/// A key store in memory whose writes of one name fail while `refuse` names it: the keychain
/// gone half way through a rotation.
#[derive(Default)]
pub(crate) struct Flaky {
    pub(crate) items: std::sync::Mutex<BTreeMap<String, String>>,
    pub(crate) refuse: std::sync::Mutex<Option<String>>,
}

impl super::keychain::KeyStore for Flaky {
    fn get(&self, name: &str) -> Option<String> {
        self.items.lock().unwrap().get(name).cloned()
    }

    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        if self.refuse.lock().unwrap().as_deref() == Some(name) {
            return Err("the keychain is gone".into());
        }
        self.items
            .lock()
            .unwrap()
            .insert(name.to_string(), value.to_string());
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        self.items.lock().unwrap().remove(name);
        Ok(())
    }

    fn confirm(&self, _reason: &str) -> Result<(), String> {
        Ok(())
    }
}

/// K3-5: `map key rotate` published generation N+1's row and only then stored its key. A run
/// cut off between the two (here the keychain refuses the write of the current key) left nodes
/// trusting a generation whose private half existed nowhere: once N retired, no map could be
/// signed, and the re-run collided on the row. The new key is kept before the publish now (a
/// keychain that cannot keep it publishes nothing), and the re-run finishes the rotation.
#[test]
fn k3_5_a_rotation_cut_off_after_its_publish_keeps_the_published_key_and_finishes() {
    use std::sync::Arc;
    let store = Arc::new(Flaky::default());
    let keys = Arc::new(super::keychain::Keyring::new(store.clone()));
    let dir = tempfile::tempdir().unwrap();
    let io = crate::Io::new(std::io::sink(), std::io::sink())
        .with_keyring(keys)
        .with_var("AZLIN_CONFIG_DIR", dir.path().join("config"))
        .with_var("AZLIN_DEV_STATE", dir.path());
    let (_run, _entered) = crate::ctx::begin(io);
    azinit::util::install_crypto_provider();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let db = Arc::new(crate::localdb::Standin::open(None, None).unwrap());
        tokio::spawn(crate::localdb::serve(listener, db));
        let ctl = super::control::Ctl::with_token(&format!("libsql://{addr}?tls=0"), None, "trial");
        ctl.client
            .apply_schema(super::control::SCHEMA_SQL)
            .await
            .unwrap();
        let (g0, made) = map::key_init_with(&ctl, "trial", map::Root::Open(&fixture::root()))
            .await
            .unwrap();
        assert!(made && g0.gen == 0);
        // the new key cannot be kept: nothing is published, the current key stays g0
        *store.refuse.lock().unwrap() = Some(super::config::secret_name("trial", "map-key-g1"));
        assert!(map::key_rotate_with(
            &ctl,
            "trial",
            map::Root::Open(&fixture::root()),
            map::OldKey::SignsOneMoreDay
        )
        .await
        .is_err());
        let rows = map::key_rows(&ctl).await.unwrap();
        assert!(
            rows.iter().all(|r| r.gen == 0),
            "a generation was published whose key is kept nowhere: {rows:?}"
        );
        assert_eq!(map::map_key("trial").map(|k| k.gen), Some(0));
        // kept, published, then the current key's write fails
        *store.refuse.lock().unwrap() = Some(super::config::secret_name("trial", "map-key"));
        assert!(map::key_rotate_with(
            &ctl,
            "trial",
            map::Root::Open(&fixture::root()),
            map::OldKey::SignsOneMoreDay
        )
        .await
        .is_err());
        // the fault fired after the publish: generation 1 is published, the current key is g0
        let rows = map::key_rows(&ctl).await.unwrap();
        let g1 = rows
            .iter()
            .find(|r| r.gen == 1)
            .expect("generation 1 is published")
            .clone();
        assert_eq!(map::map_key("trial").map(|k| k.gen), Some(0));
        let held: Vec<MapKey> = store
            .items
            .lock()
            .unwrap()
            .values()
            .filter_map(|v| MapKey::from_entry(v).ok())
            .collect();
        assert!(
            held.iter()
                .any(|k| k.gen == 1 && k.public().to_string() == g1.pubkey),
            "the published generation 1's key is kept nowhere"
        );
        // the keychain back: the re-run finishes the rotation with that key
        *store.refuse.lock().unwrap() = None;
        let k = map::key_rotate_with(
            &ctl,
            "trial",
            map::Root::Open(&fixture::root()),
            map::OldKey::SignsOneMoreDay,
        )
        .await
        .unwrap();
        assert_eq!((k.gen, k.public().to_string()), (1, g1.pubkey.clone()));
        assert_eq!(map::map_key("trial").map(|k| k.gen), Some(1));
        assert_eq!(map::key_rows(&ctl).await.unwrap().len(), 2);
    });
}

/// TESTREVIEW27 (map_tests.rs:699): the re-run of a rotation cut off after its publish is refused
/// when this keychain does not hold the published generation's key - none kept, or another key
/// under its name - and changes nothing: the current key stays generation 0, no row is added,
/// and the name keeps what it held.
#[test]
fn a_rerun_without_the_published_generations_key_is_refused_and_changes_nothing() {
    use std::sync::Arc;
    let store = Arc::new(Flaky::default());
    let keys = Arc::new(super::keychain::Keyring::new(store.clone()));
    let dir = tempfile::tempdir().unwrap();
    let io = crate::Io::new(std::io::sink(), std::io::sink())
        .with_keyring(keys)
        .with_var("AZLIN_CONFIG_DIR", dir.path().join("config"))
        .with_var("AZLIN_DEV_STATE", dir.path());
    let (_run, _entered) = crate::ctx::begin(io);
    azinit::util::install_crypto_provider();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let db = Arc::new(crate::localdb::Standin::open(None, None).unwrap());
        tokio::spawn(crate::localdb::serve(listener, db));
        let ctl = super::control::Ctl::with_token(&format!("libsql://{addr}?tls=0"), None, "trial");
        ctl.client
            .apply_schema(super::control::SCHEMA_SQL)
            .await
            .unwrap();
        map::key_init_with(&ctl, "trial", map::Root::Open(&fixture::root()))
            .await
            .unwrap();
        // cut off after the publish: generation 1's row is in, the current key is still g0
        *store.refuse.lock().unwrap() = Some(super::config::secret_name("trial", "map-key"));
        assert!(map::key_rotate_with(
            &ctl,
            "trial",
            map::Root::Open(&fixture::root()),
            map::OldKey::SignsOneMoreDay
        )
        .await
        .is_err());
        *store.refuse.lock().unwrap() = None;
        let rows = || async { map::key_rows(&ctl).await.unwrap().len() };
        assert_eq!(rows().await, 2, "generation 1 published");
        let kept = super::config::secret_name("trial", "map-key-g1");
        let current = super::config::secret_name("trial", "map-key");
        let current_before = store.items.lock().unwrap().get(&current).cloned();
        // the kept key gone, then another key under its name
        let other = fixture::map_key_of(&fixture::root(), 1, 9)
            .entry()
            .to_string();
        for held in [None, Some(other.clone())] {
            match &held {
                None => drop(store.items.lock().unwrap().remove(&kept)),
                Some(k) => drop(store.items.lock().unwrap().insert(kept.clone(), k.clone())),
            }
            let refused = map::key_rotate_with(
                &ctl,
                "trial",
                map::Root::Open(&fixture::root()),
                map::OldKey::SignsOneMoreDay,
            )
            .await;
            let why = refused.err().map(|e| format!("{e:#}")).unwrap_or_default();
            assert!(why.contains("does not hold its key"), "{held:?}: {why}");
            assert_eq!(
                map::map_key("trial").map(|k| k.gen),
                Some(0),
                "the current key moved"
            );
            assert_eq!(
                store.items.lock().unwrap().get(&current).cloned(),
                current_before,
                "the current key's entry changed"
            );
            assert_eq!(rows().await, 2, "a row was added");
            assert_eq!(
                store.items.lock().unwrap().get(&kept).cloned(),
                held,
                "the kept name changed"
            );
        }
    });
}

/// `f` with the stand-in database holding generation 0 of the map key and a first epoch of
/// cluster `eu1` signed with it; `f` gets the epoch.
pub(super) fn with_a_published_epoch<F, Fut>(dir: &std::path::Path, f: F)
where
    F: FnOnce(super::control::Ctl, ClusterMap) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::schema::tests::with_db_vars(dir, "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (key, _) = map::key_init_with(&ctl, "trial", map::Root::Open(&fixture::root()))
            .await
            .unwrap();
        let seed = Seed([7; 32]);
        let mut d = draft_with_server(&seed);
        let (inv, serials) = inventory(&seed, &["WDC WUH721816ALE6L4"; 8]);
        map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
        for k in d.map.disks.iter_mut() {
            k.state = DiskState::In;
        }
        let first = d.map.clone();
        let row = key.sign(&first).unwrap();
        map::publish(&ctl, &row).await.unwrap();
        ctl.seen.change(|seen| seen.signed_map(&row)).await.unwrap();
        f(ctl, first).await
    });
}

/// `map key rotate --yes` with the root key at hand.
async fn rotate(ctl: &super::control::Ctl) -> anyhow::Result<super::out::Action> {
    let root = fixture::root();
    let ask = map::NotSignedHere::Ask;
    map::rotate(
        ctl,
        "trial",
        map::Root::Open(&root),
        map::OldKey::SignsOneMoreDay,
        ask,
        true,
        false,
    )
    .await
}

/// `map show` says what the draft on this computer changes, in the words of `map plan`: here one server is
/// emptied. Without a draft it lists no change.
#[test]
fn map_show_lists_what_the_draft_changes_as_the_plan_does() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let shown = map::show(&ctl, "trial", "eu1").await.unwrap();
        assert!(shown.changes.is_empty(), "{:?}", shown.changes);
        assert!(map::show_text(&shown).ends_with("no draft\n"));

        let mut draft = Draft::on(&first, T0 + 60);
        map::drain_server(&mut draft.map, 7).unwrap();
        map::save_draft("trial", &draft).unwrap();
        let shown = map::show(&ctl, "trial", "eu1").await.unwrap();
        let line = "server ams1-s1 is emptied: all its disks are draining";
        assert_eq!(shown.changes, [line]);
        let plan = map::plan_doc(Some(&first), &draft, &[], 0, 1);
        assert_eq!(plan.changes, shown.changes);
        let text = map::show_text(&shown);
        assert!(text.contains(&format!("\n  {line}\n")), "{text}");
    });
}

/// REVIEW28 WO-9: `map key rotate` signed the published map again with the new generation as its next epoch, and kept no copy of it on
/// this computer as `map apply` does for every epoch. A control database restored from an older export then lacked an epoch the servers
/// hold, and the restore named it as lost.
#[test]
fn wo_9_a_map_key_rotation_keeps_the_epoch_it_re_signed_with_the_new_key() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let a = rotate(&ctl).await.unwrap();
        assert_eq!(a.result["gen"], 1);
        assert_eq!(a.result["epochs"]["eu1"], first.epoch + 1);
        assert!(
            !a.warnings.iter().any(|w| w.contains("was not kept")),
            "{:?}",
            a.warnings
        );
        let (row, _) = map::published(&ctl, "trial", "eu1")
            .await
            .unwrap()
            .expect("the re-signed epoch is published");
        assert_eq!((row.epoch, row.key_gen), (first.epoch + 1, 1));
        let kept = map::kept_record("trial", "eu1", row.epoch)
            .expect("the re-signed epoch was published but not kept on this computer");
        assert_eq!(
            (kept.hash.as_str(), kept.sig.as_str(), kept.key_gen),
            (row.hash.as_str(), row.sig.as_str(), 1)
        );
    });
}

/// An epoch that cannot be kept (the folder for them is not one) is a warning, never a failure of
/// a publish that already happened: the epoch stands, the operator is told, and the next
/// `map apply` keeps its own.
#[test]
fn wo_9_an_epoch_that_cannot_be_kept_is_a_warning_and_stands_published() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let records = map::records_dir("trial");
        std::fs::create_dir_all(records.parent().unwrap()).unwrap();
        std::fs::write(
            &records,
            b"a file where the folder for the epochs should be",
        )
        .unwrap();
        let a = rotate(&ctl)
            .await
            .expect("a publish that happened is not undone by a copy that failed");
        let epoch = first.epoch + 1;
        assert!(
            a.warnings
                .iter()
                .any(|w| w.contains(&format!("epoch {epoch} was not kept in"))),
            "the failed copy is not said: {:?}",
            a.warnings
        );
        let (row, _) = map::published(&ctl, "trial", "eu1")
            .await
            .unwrap()
            .expect("published");
        assert_eq!((row.epoch, row.key_gen), (epoch, 1), "the epoch stands");
        assert!(map::kept_record("trial", "eu1", epoch).is_none());
    });
}

/// TESTREVIEW27 (mapedit_tests.rs:516): `map apply` publishes the draft its preview showed, or
/// nothing. A draft changed after the preview (another window, a second operator) is refused
/// before anything is signed or published; the draft as it is now is not refused for that.
#[test]
fn apply_publishes_only_the_previewed_draft() {
    let dir = tempfile::tempdir().unwrap();
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let previewed = Draft::first(fixture::first("eu1", Rule::ONE_SERVER, 1_000));
        map::save_draft("trial", &previewed).unwrap();
        let shown = map::draft_hash(&previewed);
        assert_eq!(
            shown,
            map::draft_hash(&previewed),
            "one draft, one fingerprint"
        );
        // edited after the preview
        let mut edited = previewed.clone();
        edited.serials.insert(7, "SERIAL-7".into());
        map::save_draft("trial", &edited).unwrap();
        assert_ne!(map::draft_hash(&edited), shown);
        let refused = map::apply(&ctl, "trial", "eu1", 1, true, false, false, Some(&shown)).await;
        let why = refused.err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(why.contains("changed after it was previewed"), "{why}");
        let rows = ctl
            .client
            .query("select count(*) as n from cluster_maps", vec![])
            .await
            .unwrap();
        assert_eq!(
            rows.first().map(|r| r.i64("n")),
            Some(0),
            "nothing published"
        );
        // planned on the draft as it is now: not refused for being another one
        let now = map::draft_hash(&edited);
        let planned = map::apply(&ctl, "trial", "eu1", 1, true, true, false, Some(&now)).await;
        if let Err(e) = planned {
            let e = format!("{e:#}");
            assert!(!e.contains("changed after it was previewed"), "{e}");
        }
    });
}

/// REVIEW28 X-AR1-18 (R14): a window shows a preview, waits for a person and runs later, and the
/// draft can change in between. The typed `map apply` the window calls refuses a request that
/// names no draft (`None`, or an empty fingerprint) before it reads, signs or publishes anything:
/// before, `None` passed `same_as_planned` and published whatever the draft was by then. The right
/// fingerprint is not refused for being absent, and another is refused as before.
#[test]
fn x_ar1_18_the_typed_map_apply_publishes_nothing_for_a_request_without_the_previews_fingerprint() {
    let dir = tempfile::tempdir().unwrap();
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let previewed = Draft::first(fixture::first("eu1", Rule::ONE_SERVER, 1_000));
        map::save_draft("trial", &previewed).unwrap();
        let shown = map::draft_hash(&previewed);
        let published = || async {
            ctl.client
                .query("select count(*) as n from cluster_maps", vec![])
                .await
                .unwrap()
                .first()
                .map(|r| r.i64("n"))
        };
        for none in [None, Some("")] {
            let e = super::mapedit::apply(&ctl, "trial", 1, none)
                .await
                .expect_err("a request without the preview's fingerprint");
            assert_eq!(super::out::kind_of(&e), super::out::REFUSED);
            let said = format!("{e:#}");
            assert!(said.contains("names no draft_hash"), "{none:?}: {said}");
            assert_eq!(published().await, Some(0), "{none:?}: nothing published");
            assert!(
                map::load_draft("trial").unwrap().is_some(),
                "the draft stays"
            );
        }
        // another draft than the previewed one: refused as before
        let e = super::mapedit::apply(&ctl, "trial", 1, Some("not-the-hash"))
            .await
            .expect_err("another draft");
        assert!(
            format!("{e:#}").contains("changed after it was previewed"),
            "{e:#}"
        );
        // the previewed one is not refused for being unnamed: whatever stops it now is another reason
        if let Err(e) = super::mapedit::apply(&ctl, "trial", 1, Some(&shown)).await {
            let said = format!("{e:#}");
            assert!(!said.contains("names no draft_hash"), "{said}");
            assert!(!said.contains("changed after it was previewed"), "{said}");
        }
    });
}

/// K10: `--dev-skip-burnin` outside the dev environment is refused before `map apply` reads or
/// promotes anything (a name that only looks like dev included); in dev it passes.
#[test]
fn k10_skip_burnin_outside_dev_is_refused_and_no_disk_comes_in() {
    for env in ["trial", "live", "staging"] {
        let e = super::map::skip_burnin_allowed(env, true).expect_err(env);
        assert!(e.to_string().contains("--dev-skip-burnin"), "{env}: {e}");
        assert!(super::map::skip_burnin_allowed(env, false).is_ok(), "{env}");
    }
    assert!(super::map::skip_burnin_allowed("dev", true).is_ok());
    // that the check is made before `apply` reads or promotes anything is the next test's: it runs
    // `apply`, and a check moved below a write fails it (REVIEW28 C1-TS10: this one asserted the
    // first line of apply's body as text)
}

/// TESTREVIEW27 map_tests.rs:1044: the K10 test above checks a helper and a source line;
/// nothing ran `apply`. Here `map apply --yes --dev-skip-burnin` runs on a trial stand-in with
/// a server whose disks are in burn-in: it is refused, nothing is published, and the draft's
/// disks are still in burn-in.
#[test]
fn skip_burnin_outside_dev_is_refused_and_no_disk_comes_in() {
    let dir = tempfile::tempdir().unwrap();
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let seed = Seed([7; 32]);
        let mut d = draft_with_server(&seed);
        let (inv, serials) = inventory(&seed, &["WDC WUH721816ALE6L4"; 8]);
        map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
        let burning = d
            .map
            .disks
            .iter()
            .filter(|k| k.state == DiskState::BurnIn)
            .count();
        assert!(burning > 0, "setup: disks in burn-in");
        map::save_draft("trial", &d).unwrap();
        let refused = map::apply(
            &ctl,
            "trial",
            "eu1",
            map::DEFAULT_LINK_BYTES_PER_SEC,
            true,
            false,
            true,
            None,
        )
        .await;
        let why = refused
            .err()
            .map(|e| format!("{e:#}"))
            .expect("--dev-skip-burnin outside dev is refused");
        assert!(why.contains("--dev-skip-burnin"), "{why}");
        let rows = ctl
            .client
            .query("select count(*) as n from cluster_maps", vec![])
            .await
            .unwrap();
        assert_eq!(
            rows.first().map(|r| r.i64("n")),
            Some(0),
            "nothing published"
        );
        let kept = map::load_draft("trial").unwrap().expect("the draft stays");
        assert_eq!(
            kept.map
                .disks
                .iter()
                .filter(|k| k.state == DiskState::BurnIn)
                .count(),
            burning,
            "no disk came in"
        );
    });
}

/// A `node_status` row as `Ctl::rows` gives it (a null is an empty text), read with the control
/// database's clock beside it.
fn heartbeat(
    db_now: i64,
    received_at: Option<i64>,
    reported_at: Option<i64>,
) -> BTreeMap<String, String> {
    let text = |v: Option<i64>| v.map(|v| v.to_string()).unwrap_or_default();
    BTreeMap::from([
        ("node_id".to_string(), "1".to_string()),
        ("db_now".to_string(), db_now.to_string()),
        ("received_at".to_string(), text(received_at)),
        ("reported_at".to_string(), text(reported_at)),
    ])
}

/// ARCH27 K8-5: the settled gate read the operator's clock minus the node's `reported_at`. A
/// computer ten minutes ahead dropped every node (a third unsettled epoch was published), and a
/// node whose clock ran ahead and that died counted as live and held every map change. A
/// heartbeat's age is now read on the control database's clock alone, whatever either clock
/// says.
#[test]
fn k8_5_a_heartbeat_s_age_is_read_on_the_control_database_s_clock() {
    let fresh = azlin_proto::units::Secs::mins(10);
    let now = 2_000_000_000;
    // taken 30 s ago by the database, though the node's clock runs 700 s behind
    assert!(map::heard_recently(
        &heartbeat(now, Some(now - 30), Some(now - 730)),
        fresh
    ));
    // taken 11 minutes ago: gone, though the node's clock ran an hour ahead
    assert!(!map::heard_recently(
        &heartbeat(now, Some(now - 660), Some(now + 3_000)),
        fresh
    ));
    // a node of a release before received_at: its own stamp, and one from the future is not fresh
    assert!(map::heard_recently(
        &heartbeat(now, None, Some(now - 100)),
        fresh
    ));
    assert!(!map::heard_recently(
        &heartbeat(now, None, Some(now + 3_600)),
        fresh
    ));
    assert!(!map::heard_recently(
        &heartbeat(now, None, Some(now - 601)),
        fresh
    ));
    // never heard, or no database clock in the row
    assert!(!map::heard_recently(&heartbeat(now, None, None), fresh));
    let mut no_clock = heartbeat(now, Some(now), Some(now));
    no_clock.remove("db_now");
    assert!(!map::heard_recently(&no_clock, fresh));
}

/// TESTREVIEW27 (report 6, MAJOR on 0540a1a6): the K8-5 test above ran `heard_recently` alone,
/// so `settling` (`map apply`'s settled gate) and `servers_epoch` back on `now() - reported_at`
/// stayed green. Here both read a control database's `node_status`: server 1 was heard 30 s ago
/// though its clock runs 730 s behind, server 3 10 s ago, and server 2 died 11 minutes ago with
/// its clock an hour ahead. Only 1 and 3 count; once every row is stale, nobody vouches for the
/// newest epoch and a change that takes a draining disk out waits for it.
#[test]
fn unsettled_reads_db_now_and_servers_with_only_stale_rows_hold_the_apply() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let mut published = fixture::first("eu1", Rule::ONE_SERVER, T0);
        let dc = map::ensure_dc(&mut published, "ams1", "ams");
        for id in 1..=3u32 {
            published.servers.push(Server {
                id,
                dc,
                name: format!("ams1-s{id}"),
                cluster_addr: format!("10.0.0.{id}:9001"),
                ..fixture::server(id, dc)
            });
        }
        published.epoch = 5;
        for epoch in 3..=5i64 {
            ctl.client
                .execute(
                    "insert into cluster_maps (cluster, epoch, body, hash, key_gen, sig, created_at) values ('eu1', ?, '{}', '', 0, '', 0)",
                    azlin_proto::args![epoch],
                )
                .await
                .unwrap();
        }
        let now = azlin_proto::control::DB_NOW_SQL;
        // (node, heard by the database this long ago, its own clock's lead, settled, map epoch)
        for (id, ago, lead, settled, holds) in [
            (1i64, 30i64, -730i64, 5u64, 5i64),
            (2, 660, 3_600, 3, 9),
            (3, 10, 0, 4, 5),
        ] {
            let health = serde_json::to_string(&azlin_proto::pghealth::PgHealth {
                settled_epoch: Some(settled),
                ..Default::default()
            })
            .unwrap();
            ctl.client
                .execute(
                    &format!(
                        "insert into node_status (node_id, received_at, reported_at, map_epoch, pg_health) \
                         values (?, {now} - ?, {now} - ? + ?, ?, ?)"
                    ),
                    azlin_proto::args![id, ago, ago, lead, holds, health],
                )
                .await
                .unwrap();
        }
        let s = map::settling(&ctl, &published).await.unwrap();
        assert_eq!(
            s,
            map::Settling {
                epochs: vec![5],
                unheard: None
            },
            "server 2 (stale, clock ahead) counted, or server 1 (clock behind) did not"
        );
        assert_eq!(map::unsettled(&ctl, &published).await.unwrap(), vec![5]);
        assert_eq!(
            map::servers_epoch(&ctl, &[1, 2, 3])
                .await
                .unwrap()
                .map(|held| held.epoch),
            Some(5),
            "the dead server's epoch 9 counted"
        );
        assert_eq!(
            map::servers_epoch(&ctl, &[1]).await.unwrap(),
            Some(map::HeldEpoch {
                epoch: 5,
                hash: None,
                by: map::Holder::Server(1)
            })
        );

        // every heartbeat 700 s old by the database: nobody vouches for epoch 5
        ctl.client
            .execute(
                &format!("update node_status set received_at = {now} - 700"),
                vec![],
            )
            .await
            .unwrap();
        let s = map::settling(&ctl, &published).await.unwrap();
        // the servers said last that they settled under 5, 3 and 4: epochs 4 and 5 are
        // published since, and a move waits for them (TESTREVIEW27 map_tests.rs:772: with every
        // server stale a move waited for nothing, and epochs piled up)
        assert_eq!(
            s,
            map::Settling {
                epochs: vec![4, 5],
                unheard: Some(5)
            }
        );
        assert_eq!(
            map::settle_wait(true, &[], &s.for_change(&[])),
            Some(vec![4, 5]),
            "a move while every server is silent is held"
        );
        let draining: [DiskId; 1] = [1];
        assert_eq!(s.for_change(&draining), vec![5], "the drain-out waits");
        assert_eq!(
            map::settle_wait(false, &draining, &s.for_change(&draining)),
            Some(vec![5]),
            "the apply is held"
        );
        let nobody = map::servers_epoch(&ctl, &[1, 2, 3]).await.unwrap();
        assert_eq!(nobody, None);
    });
}

/// TESTREVIEW27 (report 6): a node of a release before `received_at` whose clock is a second or
/// two ahead of the control database stamped every heartbeat in the database's future, which read
/// as never heard: it dropped out of the settled gate just after each heartbeat. A stamp within
/// the clock-off bound (CLOCK_AHEAD_SECS) counts as just heard; one an hour ahead still does not.
#[test]
fn an_old_release_node_a_few_seconds_ahead_counts_as_heard() {
    let fresh = azlin_proto::units::Secs::mins(10);
    let now = 2_000_000_000;
    for ahead in [1, 2, azlin_proto::alerts::CLOCK_AHEAD_SECS.to_i64()] {
        assert!(
            map::heard_recently(&heartbeat(now, None, Some(now + ahead)), fresh),
            "{ahead} s ahead"
        );
    }
    assert!(!map::heard_recently(
        &heartbeat(
            now,
            None,
            Some(now + azlin_proto::alerts::CLOCK_AHEAD_SECS.to_i64() + 1)
        ),
        fresh
    ));
    let h = azlin_proto::control::Heard::new(now, None, Some(now + 2));
    assert_eq!(h.age_or_reported(), Some(azlin_proto::units::Secs::ZERO));
}

/// K5 (ARCH27 PATTERN map.rs:954, bookkeeping.rs:805, prices.rs:1238): the plan's stored bytes,
/// the paying customers and the prices plan's sales are errors when the control database does not
/// read, never 0 (a plan that moves nothing, a cost per customer from no customers, every tier
/// shown open).
#[tokio::test]
async fn k5_unreadable_counts_are_errors_not_zero() {
    // nothing listens there: every read fails
    let url = "http://127.0.0.1:1".to_string();
    let ctl = super::control::Ctl {
        client: azinit::util::http::control_client(&url, None),
        env: "dev".into(),
        url,
        drive_mac_setting: None,
        split: false,
        seen: super::seen::Memory::this_run(),
    };
    let bytes = map::stored_bytes(&ctl).await;
    assert!(bytes.is_err(), "K5: stored bytes read as {bytes:?}");
    let customers = super::bookkeeping::paying_customers(&ctl).await;
    assert!(
        customers.is_err(),
        "K5: paying customers read as {customers:?}"
    );
}

// ---- X-DELTA-OPS-CMD-19: the epoch is kept before it is published ---------------------------------

/// REVIEW28-delta X-DELTA-OPS-CMD-19: `publish_keeping` published the epoch and only then kept its
/// copy on this computer, so a process that ended between the two (or a publish whose answer was
/// lost) left an epoch the servers hold and no record of it anywhere - the hole WO-9 was meant to
/// close. Here the publish fails with no answer (HTTP 500: it may have applied): the copy was kept
/// first and stays, because the epoch may be published.
#[test]
fn x_delta_ops_cmd_19_an_epoch_is_kept_before_it_is_published_and_stays_when_the_answer_is_lost() {
    let dir = tempfile::tempdir().unwrap();
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    let fail = super::faulty_db_tests::fail_from("insert into cluster_maps", 0);
    super::faulty_db_tests::with_faulty_db(dir.path(), "trial", &vars, fail, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (key, _) = map::key_init_with(&ctl, "trial", map::Root::Open(&fixture::root()))
            .await
            .unwrap();
        let seed = Seed([7; 32]);
        let mut d = draft_with_server(&seed);
        let (inv, serials) = inventory(&seed, &["WDC WUH721816ALE6L4"; 8]);
        map::confirm_server(&mut d, 7, &inv, &serials).unwrap();
        for k in d.map.disks.iter_mut() {
            k.state = DiskState::In;
        }
        let row = key.sign(&d.map.clone()).unwrap();
        let e = map::publish_keeping(&ctl, "trial", &row)
            .await
            .expect_err("the publish got no answer");
        assert!(format!("{e:#}").contains("cluster_maps"), "{e:#}");
        let kept = map::kept_record("trial", &row.cluster, row.epoch).expect(
            "X-DELTA-OPS-CMD-19: the copy of an epoch that may be published was not kept first",
        );
        assert_eq!(
            (kept.hash.as_str(), kept.sig.as_str()),
            (row.hash.as_str(), row.sig.as_str())
        );
    });
}

/// The other half: a publish the database REFUSED (the epoch exists) changed nothing, so the copy
/// of an epoch that was never published goes, and a record of an epoch published earlier - the
/// one this computer kept when it published - comes back as it was.
#[test]
fn x_delta_ops_cmd_19_a_refused_publish_drops_its_copy_and_brings_back_the_earlier_record() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let key = map::map_key("trial").expect("the map key");
        let (published, _) = map::published(&ctl, "trial", "eu1")
            .await
            .unwrap()
            .expect("published");
        let same_epoch = key.sign(&first).unwrap();
        assert_eq!(same_epoch.epoch, published.epoch, "setup: the same epoch");
        // the look above kept a copy of the newest map
        std::fs::remove_dir_all(map::records_dir("trial")).unwrap();
        // no record before: none after a refusal
        let e = map::publish_keeping(&ctl, "trial", &same_epoch)
            .await
            .expect_err("the epoch is published already");
        assert!(format!("{e:#}").contains("publish epoch"), "{e:#}");
        assert!(
            map::kept_record("trial", "eu1", published.epoch).is_none(),
            "the copy of a publish that changed nothing was left behind"
        );
        // a record of the published epoch (kept when this computer published it) stays as it was
        map::keep_record("trial", &published).unwrap();
        let mut other = same_epoch.clone();
        other.hash = "another body, the same epoch".into();
        map::publish_keeping(&ctl, "trial", &other)
            .await
            .expect_err("refused");
        let back = map::kept_record("trial", "eu1", published.epoch).expect("the record stays");
        assert_eq!(
            (back.hash.as_str(), back.sig.as_str()),
            (published.hash.as_str(), published.sig.as_str()),
            "the refused row's copy replaced the record of the epoch that is published"
        );
    });
}

/// AR3-2 (`ar3_2_no_decision_read_is_defaulted`): `publish_keeping` read the record that stood in
/// its place with `.ok()`, so a record that EXISTED and could not be read was "no record before":
/// the copy it kept first replaced it, and a refused publish then deleted what it could not give
/// back. A directory stands where the record's file belongs, so reading it fails and is no missing
/// file: the publish stops before it keeps or publishes anything.
#[test]
fn ar3_2_a_record_that_exists_and_cannot_be_read_stops_the_publish_before_it_keeps_or_publishes() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let key = map::map_key("trial").expect("the map key");
        let next = key.sign(&first.successor(1_790_000_000)).unwrap();
        let record = map::records_dir("trial").join(format!("eu1-{:010}.json", next.epoch));
        std::fs::create_dir_all(&record).unwrap();
        let e = map::publish_keeping(&ctl, "trial", &next)
            .await
            .expect_err("a record that cannot be read cannot be brought back");
        let said = format!("{e:#}");
        assert!(
            said.contains("cannot be read") && said.contains("nothing was kept or published"),
            "{said}"
        );
        // nothing was published: the database's newest epoch is still the first
        let (published, _) = map::published(&ctl, "trial", "eu1")
            .await
            .unwrap()
            .expect("published");
        assert_eq!(
            published.epoch, first.epoch,
            "the epoch was published anyway"
        );
        assert!(record.is_dir(), "the record's place was touched");
    });
}

/// X-DELTA-TESTFIX-5: the hole the test above only half enters. A record that exists and cannot be
/// read is not only a directory in its place, it is a FILE the user has no right to read (mode
/// 000; the keeping rename needs the right to the folder, not to the file). Read with `.ok()` it
/// was "no record before": the copy was kept OVER it, the publish was refused (the epoch exists)
/// and the refusal deleted the copy - the record of an epoch that IS published was gone. Now the
/// publish stops before it keeps or publishes anything: the file is the same file with the same
/// bytes, and the database's newest epoch is the one it was. (As root a mode-000 file reads, so
/// the setup refuses to run there: the folder case above covers root.)
#[cfg(unix)]
#[test]
fn x_delta_testfix_5_a_record_file_the_user_cannot_read_survives_a_refused_publish_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let key = map::map_key("trial").expect("the map key");
        let (published, _) = map::published(&ctl, "trial", "eu1")
            .await
            .unwrap()
            .expect("published");
        // this computer's record of the published epoch, as `map apply` kept it
        map::keep_record("trial", &published).unwrap();
        let record = map::records_dir("trial").join(format!("eu1-{:010}.json", published.epoch));
        let bytes = std::fs::read(&record).expect("the record was kept");
        // ... that its user has no right to read
        std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert!(
            std::fs::read(&record).is_err(),
            "setup: a mode-000 file does not read (as root it does: run as a user)"
        );
        // a publish of that same epoch: the database would refuse it
        let again = key.sign(&first).unwrap();
        assert_eq!(again.epoch, published.epoch, "setup: the same epoch");
        let e = map::publish_keeping(&ctl, "trial", &again)
            .await
            .expect_err("the record cannot be brought back, and the epoch exists");
        // the record is the one that was there, untouched: nothing replaced it, nothing deleted it
        std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o600))
            .expect("the record of the published epoch is gone: the refused publish deleted it");
        assert_eq!(
            std::fs::read(&record).unwrap(),
            bytes,
            "the copy of the refused row replaced the record of the epoch that is published"
        );
        // and the refusal is the unreadable record's, before any copy was kept or any epoch sent
        let said = format!("{e:#}");
        assert_eq!(super::out::kind_of(&e), super::out::REFUSED, "{said}");
        assert!(
            said.contains("cannot be read") && said.contains("nothing was kept or published"),
            "{said}"
        );
        let leftovers: Vec<_> = std::fs::read_dir(map::records_dir("trial"))
            .unwrap()
            .map(|f| f.unwrap().file_name())
            .collect();
        assert_eq!(
            leftovers.len(),
            1,
            "a copy or a temp file was left: {leftovers:?}"
        );
    });
}

/// A publish that works keeps its copy (the epoch it published, not an earlier stale one).
#[test]
fn x_delta_ops_cmd_19_a_publish_that_works_keeps_the_row_it_published() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let key = map::map_key("trial").expect("the map key");
        let next = key.sign(&first.successor(1_790_000_000)).unwrap();
        // a stale record of that epoch (an earlier run that ended between the copy and the publish)
        let mut stale = next.clone();
        stale.hash = "an unpublished body".into();
        map::keep_record("trial", &stale).unwrap();
        let warning = map::publish_keeping(&ctl, "trial", &next).await.unwrap();
        assert_eq!(warning, None);
        let kept = map::kept_record("trial", "eu1", next.epoch).expect("kept");
        assert_eq!(
            kept.hash, next.hash,
            "the record is the row that was published"
        );
    });
}

/// This computer remembers every map key that it has seen. Whoever can write the table `map_keys` keeps no older key good with it:
/// not with a later time, not with a deleted row. And a key of his own is none.
#[test]
fn a_changed_row_in_the_table_keeps_no_older_map_key_good() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        let root = fixture::root();
        map::key_rotate_with(
            &ctl,
            "trial",
            map::Root::Open(&root),
            map::OldKey::SignsOneMoreDay,
        )
        .await
        .unwrap();
        let ends = || async { map::own_trust(&ctl, "trial").await.unwrap().retires_at(0) };
        let end = ends().await.expect("a newer key is there");
        for sql in [
            "update map_keys set activated_at = 9000000000 where gen = 1",
            "delete from map_keys where gen = 1",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
            assert_eq!(ends().await, Some(end), "{sql}");
        }
        let his = fixture::root_of(2);
        let row = fixture::vouched_by(&his, &fixture::map_key_of(&his, 2, 1), 0);
        ctl.client
            .execute(
                "insert into map_keys (gen, cluster, uses, lowest, pubkey, vouch, activated_at, created_at) values (?, ?, ?, ?, ?, ?, ?, 0)",
                azlin_proto::args![
                row.gen,
                row.cluster.as_str(),
                row.uses.as_str(),
                row.lowest,
                row.pubkey.as_str(),
                row.vouch.as_str(),
                row.activated_at
            ],
            )
            .await
            .unwrap();
        assert_eq!(
            map::own_trust(&ctl, "trial").await.unwrap().newest(),
            Some(1)
        );
    });
}

/// "There is no map", "here is the map" and "the database lost newer maps" are three answers. A step that builds on the map stops at
/// the third, and `map apply` puts the lost maps back from the copies of this computer, so the servers and the database agree again.
#[test]
fn a_restored_database_gets_the_lost_maps_back_and_is_never_built_on() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let look = || async { map::look(&ctl, "trial", "eu1").await.unwrap() };
        assert!(matches!(
            map::look(&ctl, "trial", "us1").await.unwrap(),
            map::Published::NoMap
        ));
        assert!(matches!(look().await, map::Published::Map(both) if both.1 == first));
        let key = map::map_key("trial").unwrap();
        let second = first.successor(T0);
        map::publish(&ctl, &key.sign(&second).unwrap())
            .await
            .unwrap();
        assert!(matches!(look().await, map::Published::Map(both) if both.1 == second));

        // a backup from the day of epoch 1 is restored
        ctl.client
            .execute("delete from cluster_maps where epoch = 2", vec![])
            .await
            .unwrap();
        assert!(matches!(
            look().await,
            map::Published::Lost { have: 1, seen: 2 }
        ));
        let why = map::draft(&ctl, "trial", "eu1").await.expect_err("epoch 1");
        assert!(format!("{why:#}").contains("has seen epoch 2"), "{why:#}");
        let why = map::apply(&ctl, "trial", "eu1", 1, true, false, false, None)
            .await
            .expect_err("nothing is built on epoch 1");
        assert!(format!("{why:#}").contains("published again"), "{why:#}");
        assert!(matches!(look().await, map::Published::Map(both) if both.1 == second));

        // nothing is left of the cluster: that is not a cluster without a map either
        ctl.client
            .execute("delete from cluster_maps", vec![])
            .await
            .unwrap();
        assert!(matches!(
            look().await,
            map::Published::Lost { have: 0, seen: 2 }
        ));

        // a map that does not check is an error, and none of the three
        let forged = fixture::map_key_of(&fixture::root(), 0, 9);
        let mut third = second.successor(T0);
        third.operator = "Somebody else".into();
        map::publish(&ctl, &forged.sign(&third).unwrap())
            .await
            .unwrap();
        assert!(map::look(&ctl, "trial", "eu1").await.is_err());
    });
}

/// Two signed maps have the number of the published one, and a server says that it holds the other. The numbers are equal, so only the
/// hash shows it. A map on top of the published one is not signed then.
#[test]
fn a_server_with_another_map_under_the_same_number_stops_the_next_one() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let mut draft = Draft::on(&first, T0);
        draft.map.operator = "Nord".into();
        map::save_draft("trial", &draft).unwrap();
        let says = |hash: Option<String>| {
            let ctl = &ctl;
            let epoch = i64::try_from(first.epoch).unwrap();
            async move {
                let now = azlin_proto::control::DB_NOW_SQL;
                ctl.client
                    .execute(
                        &format!("insert or replace into node_status (node_id, received_at, reported_at, map_epoch, map_hash) values (7, {now}, {now}, ?, ?)"),
                        azlin_proto::args![epoch, hash],
                    )
                    .await
                    .unwrap();
            }
        };
        let plan = || map::apply(&ctl, "trial", "eu1", 1, true, true, false, None);
        let mut other = first.clone();
        other.operator = "Somebody else".into();

        says(Some(sign::map_hash(&other).to_string())).await;
        let why = format!("{:#}", plan().await.expect_err("two maps, one number"));
        assert!(
            why.contains("server 7") && why.contains("map settle"),
            "{why}"
        );

        for hash in [None, Some(sign::map_hash(&first).to_string())] {
            says(hash).await;
            if let Err(e) = plan().await {
                let why = format!("{e:#}");
                assert!(!why.contains("map settle"), "{why}");
            }
        }
    });
}

/// `map progress` counts a server as up to date only when it names the published map, number and hash.
#[test]
fn a_server_has_the_published_map_only_with_its_hash() {
    let first = fixture::grid(1, 1, 1, Rule::ONE_SERVER, fixture::even);
    let row = fixture::map_key(0).sign(&first).unwrap();
    let published = Some(row.mark().unwrap());
    let epoch = first.epoch;
    let own = Some(sign::map_hash(&first));
    let other = Some(sign::map_hash(&first.successor(T0)));
    for (named, hash, is) in [
        (Some(epoch), own, map::Holds::Published),
        (Some(epoch), other, map::Holds::AnotherWithThisNumber),
        (Some(epoch), None, map::Holds::NumberOnly),
        (Some(epoch + 1), other, map::Holds::Newer),
        (Some(epoch - 1), other, map::Holds::Older),
        (None, None, map::Holds::NotSaid),
    ] {
        assert_eq!(
            map::Holds::of(named, hash, published),
            is,
            "{named:?} {hash:?}"
        );
    }
    assert_eq!(map::Holds::of(Some(epoch), own, None), map::Holds::NotSaid);
}
