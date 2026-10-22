//! The operator flow on the map draft: a new server's disks go into burn-in, only burned-in
//! disks come in, removals wait for a published drain, and the plan says what it moves.

use std::collections::BTreeMap;

use azlin_proto::inventory::{
    disk_tag, BurnInRecord, BurnInResult, DiskRole, InvDisk, Inventory, Nic, SmartSummary,
};
use azlin_proto::keys::Seed;
use azlin_proto::placement::gate::Evidence;
use azlin_proto::placement::map::{DiskState, Server};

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
    };
    (inv, serials)
}

fn draft_with_server(seed: &Seed) -> Draft {
    let mut d = Draft::on(None, "eu1", T0);
    let dc = map::ensure_dc(&mut d.map, "ams1", "ams");
    map::put_server(
        &mut d.map,
        Server {
            id: 7,
            dc,
            name: "ams1-s1".into(),
            sign_pubkey: azlin_proto::b64(seed.identity().verifying_key().as_bytes()),
            cluster_addr: "10.0.0.7:9001".into(),
            public_url: String::new(),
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
    let mut next = Draft::on(Some(&published), "eu1", T0);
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
    let mut after = Draft::on(Some(&drained), "eu1", T0);
    assert_eq!(
        map::remove_server(Some(&drained), &mut after.map, 7, false).unwrap(),
        6
    );
    assert!(after.map.disks.iter().all(|k| k.state == DiskState::Out));
    // a dead server goes at once with --force
    let mut dead = Draft::on(Some(&published), "eu1", T0);
    assert_eq!(
        map::remove_server(Some(&published), &mut dead.map, 7, true).unwrap(),
        6
    );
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

fn lost_node() -> azlin_proto::control::Node {
    azlin_proto::control::Node {
        id: 7,
        block_id: 3,
        slot: 0,
        name: "s1".into(),
        sign_pubkey: "sign7".into(),
        box_pubkey: "box7".into(),
        cluster_addr: "10.0.0.7:7000".into(),
        public_url: "https://s1.example".into(),
        desired_release: None,
        created_at: T0 - 86_400,
        ipv4: Some("203.0.113.7".into()),
        ipv6: None,
        site: Some("ams1".into()),
        target: None,
        datacenter: None,
    }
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
    let sql: Vec<String> = p.fence.iter().map(|s| s.sql.clone()).collect();
    assert_eq!(
        sql,
        vec![
            "delete from block_keys where node_id = ?".to_string(),
            "delete from nodes where id = ?".to_string()
        ]
    );
    // the lost server leaves the map draft for good: its disks go out, its shards come back
    // from the copy or from the peers
    assert!(p.steps.iter().any(|s| s.contains("offsite restore")), "{:?}", p.steps);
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
    let c = "azctl server add --name s1 --dc ams1 --replace s1 --boot rescue";
    let r = super::Cli::try_parse_from(c.split_whitespace());
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.to_string()));
}
