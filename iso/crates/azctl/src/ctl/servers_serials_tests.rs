//! The serials the other nodes reported, for the provisioning script's check that a disk it is
//! about to write is no live node's (REVIEW28 X-AR4-24). Against a stand-in database holding real
//! signed reports: each node's report is signed with the node's key and its serials sealed to an
//! inventory key; what cannot be read is said, never taken for "no serials".

use azlin_proto::keys::{seal_to_b64, BoxKey};
use azlin_proto::node_toml::{Dev, Ports};

use super::*;

fn token_master() -> azlin_proto::master::MasterKey {
    azlin_proto::master::MasterKey::new(0, [3; 32])
}

/// `f` with the stand-in database, a block `b1` (2+1) of three nodes `n1` .. `n3`, and an inventory
/// key - the one this computer holds when `holds_key`, else one it does not.
fn with_nodes<F, Fut>(holds_key: bool, f: F)
where
    F: FnOnce(Ctl, Vec<Signed<azlin_proto::control::Node>>, BoxKey) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let dir = tempfile::tempdir().unwrap();
    let key = BoxKey::generate();
    let mut vars = vec![(
        "AZLIN_SECRET_TRIAL_TOKEN_MASTER".to_string(),
        token_master().entry(),
    )];
    if holds_key {
        vars.push((
            super::super::keychain::env_name(&secret_name("trial", "inventory-key")),
            key.to_b64(),
        ));
    }
    let vars: Vec<(&str, String)> = vars.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (block, bkey) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let mut nodes = Vec::new();
        for (slot, name) in [(0, "n1"), (1, "n2"), (2, "n3")] {
            let ip = format!("203.0.113.{}", 10 + slot);
            let (node, _) = ctl
                .node_add(
                    &block,
                    &bkey,
                    slot,
                    name,
                    &format!("{ip}:7000"),
                    &format!("http://{name}.test"),
                    Some(&ip),
                    None,
                    Some("a token".into()),
                    Ports::default(),
                    Vec::new(),
                    None,
                    Dev::default(),
                )
                .await
                .unwrap();
            nodes.push(node);
        }
        f(ctl, nodes, key).await
    });
}

fn inventory_of(node: &Signed<azlin_proto::control::Node>) -> Inventory {
    Inventory {
        node_id: u64::try_from(node.id).unwrap(),
        reported_at: 1_760_000_000,
        release: "v1".into(),
        boot_slot: None,
        process_mode: false,
        virtual_disks: false,
        disks: Vec::new(),
        nics: Vec::new(),
        ram_bytes: 64_000_000_000,
        ecc: Some(true),
        cpus: 8,
        clock_synced: Some(true),
        firewall: Some(true),
        arch: None,
        cpu_level: None,
        devices: Vec::new(),
    }
}

/// `node`'s report as the node writes it: signed with its seed, `serials` (tag to serial) sealed
/// to `to`.
async fn report(
    ctl: &Ctl,
    node: &Signed<azlin_proto::control::Node>,
    serials: &[&str],
    to: &BoxKey,
) {
    let by_tag: BTreeMap<String, String> = serials
        .iter()
        .enumerate()
        .map(|(i, s)| (format!("tag{i}"), (*s).to_string()))
        .collect();
    let sealed = seal_to_b64(&to.public_b64(), &serde_json::to_vec(&by_tag).unwrap()).unwrap();
    let seed = ctl
        .kept_seed(node)
        .expect("the keychain reads")
        .expect("the node's seed is kept");
    let row = InventoryRow::sign(&seed, &inventory_of(node), Some(sealed)).unwrap();
    ctl.client
        .execute(
            "insert into node_inventory (node_id, reported_at, body, serials_sealed, sig) values (?, ?, ?, ?, ?)",
            args![row.node_id, row.reported_at, row.body.as_str(), row.serials_sealed.clone(), row.sig.as_str()],
        )
        .await
        .unwrap();
}

/// The serials of the other nodes are read from their signed, sealed reports: the nodes named in
/// `except` are left out (their own disks may be on the server), a node that never reported is said
/// and not taken for a node without disks, serials are written as the script compares them
/// (lower case, no white space), and one under four characters is no identity.
#[test]
fn x_ar4_24_the_serials_of_the_other_nodes_come_from_their_sealed_reports() {
    with_nodes(true, |ctl, nodes, key| async move {
        report(
            &ctl,
            &nodes[0],
            &["WD-WCC4N0000001", " ST16000NM  001G "],
            &key,
        )
        .await;
        report(&ctl, &nodes[1], &["WD-WCC4N0000002", "0"], &key).await;
        // n3 never reported
        let others = serials_of_other_nodes(&ctl, "trial", &["n1"]).await;
        assert_eq!(
            others.serials,
            [("n2".to_string(), "wd-wcc4n0000002".to_string())],
            "n1 is the node the command acts on; the serial \"0\" names no disk"
        );
        // n3 never reported, and n2's serial "0" is said (X-DELTA-OPS-CMD-34: it was dropped in
        // silence)
        assert_eq!(others.unchecked.len(), 2, "{:?}", others.unchecked);
        assert!(
            others
                .unchecked
                .iter()
                .any(|u| u.contains("n3") && u.contains("never reported")),
            "{:?}",
            others.unchecked
        );
        assert!(
            others
                .unchecked
                .iter()
                .any(|u| u.starts_with("n2:") && u.contains("1 disk serial(s) under 4 characters")),
            "{:?}",
            others.unchecked
        );
        // acting on no node of these: all three are other nodes' disks; the padded serial is spelt
        // without its spaces
        let all = serials_of_other_nodes(&ctl, "trial", &[]).await;
        let mut got: Vec<_> = all
            .serials
            .iter()
            .map(|(n, s)| format!("{n} {s}"))
            .collect();
        got.sort();
        assert_eq!(
            got,
            [
                "n1 st16000nm001g",
                "n1 wd-wcc4n0000001",
                "n2 wd-wcc4n0000002"
            ]
        );
    });
}

/// A serial two nodes report names no disk (a stand-in's "QM00001" is every VM's first): it is left
/// out of the list and the note says which nodes report it, so a virtual disk never makes a real
/// node's provisioning refuse.
#[test]
fn x_ar4_24_a_serial_two_nodes_report_names_no_disk() {
    with_nodes(true, |ctl, nodes, key| async move {
        report(&ctl, &nodes[0], &["QM00001", "REAL-0001"], &key).await;
        report(&ctl, &nodes[1], &["QM00001", "REAL-0002"], &key).await;
        report(&ctl, &nodes[2], &["REAL-0003"], &key).await;
        let others = serials_of_other_nodes(&ctl, "trial", &[]).await;
        let serials: Vec<&str> = others.serials.iter().map(|(_, s)| s.as_str()).collect();
        assert!(!serials.contains(&"qm00001"), "{serials:?}");
        assert_eq!(serials.len(), 3, "{serials:?}");
        assert!(
            others
                .unchecked
                .iter()
                .any(|n| n.contains("qm00001") && n.contains("n1") && n.contains("n2")),
            "{:?}",
            others.unchecked
        );
    });
}

/// No inventory key on this computer: nothing is compared and it is said, once - not an empty
/// list that reads as "no node has these disks".
#[test]
fn x_ar4_24_without_the_inventory_key_nothing_is_compared_and_it_is_said() {
    with_nodes(false, |ctl, nodes, key| async move {
        report(&ctl, &nodes[1], &["WD-WCC4N0000002"], &key).await;
        let others = serials_of_other_nodes(&ctl, "trial", &[]).await;
        assert!(others.serials.is_empty());
        assert_eq!(others.unchecked.len(), 1, "{:?}", others.unchecked);
        assert!(
            others.unchecked[0].contains("no inventory key"),
            "{:?}",
            others.unchecked
        );
    });
}

/// A report that does not verify under the node's key, or whose serials this computer's key does
/// not open, is the node's own note - the others are compared all the same.
#[test]
fn x_ar4_24_a_report_that_does_not_verify_or_does_not_open_is_said_per_node() {
    with_nodes(true, |ctl, nodes, key| async move {
        let other_key = BoxKey::generate();
        report(&ctl, &nodes[0], &["WD-WCC4N0000001"], &key).await;
        // n2: sealed to another key
        report(&ctl, &nodes[1], &["WD-WCC4N0000002"], &other_key).await;
        // n3: the body changed after it was signed
        report(&ctl, &nodes[2], &["WD-WCC4N0000003"], &key).await;
        ctl.client
            .execute(
                "update node_inventory set body = replace(body, '\"cpus\":8', '\"cpus\":9') where node_id = ?",
                args![nodes[2].id],
            )
            .await
            .unwrap();
        let others = serials_of_other_nodes(&ctl, "trial", &[]).await;
        assert_eq!(
            others.serials,
            [("n1".to_string(), "wd-wcc4n0000001".to_string())]
        );
        let said = others.unchecked.join("\n");
        assert!(
            said.contains("n2") && said.contains("do not open with this computer's inventory key"),
            "{said}"
        );
        assert!(
            said.contains("n3") && said.contains("signature does not verify"),
            "{said}"
        );
    });
}

/// The serial is spelt one way in azctl and in the script (the script's `normal_serial`, run on the
/// same strings): a padded, upper-case serial of `lsblk` is the lower-case one the node reported.
#[test]
fn x_ar4_24_the_serial_is_spelt_the_same_in_azctl_and_the_script() {
    use std::process::Command;
    let script = crate::ctl::build::iso_dir()
        .unwrap()
        .join("image")
        .join("provision-rescue.sh");
    for sample in [
        "WD-WCC4N0000001",
        "  ST16000NM 001G \t",
        "abc def",
        "MiXeD-Case_9",
        "",
    ] {
        let o = Command::new("bash")
            .arg("-c")
            .arg(format!(
                "set -euo pipefail; source '{}'; normal_serial \"$1\"",
                script.display()
            ))
            .arg("x")
            .arg(sample)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        assert_eq!(
            String::from_utf8_lossy(&o.stdout),
            normal_serial(sample),
            "{sample:?}"
        );
    }
}

/// What the provisioning run reads before it resets a server: a dedicated server is compared with
/// the other nodes' disks (its own node left out), a virtual server is not at all - its disks'
/// serials are the hypervisor's, and nothing is read for it, not even to be ignored.
#[test]
fn x_ar4_24_only_a_dedicated_server_is_compared_with_the_other_nodes_disks() {
    use super::super::providers::ServerKind;
    with_nodes(true, |ctl, nodes, key| async move {
        report(&ctl, &nodes[0], &["WD-WCC4N0000001"], &key).await;
        report(&ctl, &nodes[1], &["WD-WCC4N0000002"], &key).await;
        report(&ctl, &nodes[2], &["WD-WCC4N0000003"], &key).await;
        let (foreign, notes) = super::super::fleet::disks_of_other_nodes(
            &ctl,
            "trial",
            ServerKind::Dedicated,
            &["n2"],
        )
        .await;
        let mut got: Vec<_> = foreign.iter().map(|(n, s)| format!("{n} {s}")).collect();
        got.sort();
        assert_eq!(got, ["n1 wd-wcc4n0000001", "n3 wd-wcc4n0000003"]);
        assert!(notes.is_empty(), "{notes:?}");
        let (foreign, notes) =
            super::super::fleet::disks_of_other_nodes(&ctl, "trial", ServerKind::Virtual, &[])
                .await;
        assert!(
            foreign.is_empty() && notes.is_empty(),
            "{foreign:?} {notes:?}"
        );
    });
}

/// X-DELTA-OPS-CMD-34: a serial under four characters names no disk and was dropped without a word
/// (`if serial.len() >= MIN_SERIAL {` with no else), so a node whose serials are all short was
/// not compared at all and the wall looked active. It is said now, with how many, and for a node
/// none of whose disks can be compared, in words that say so.
#[test]
fn x_delta_ops_cmd_34_a_serial_too_short_to_name_a_disk_is_said_not_dropped() {
    with_nodes(true, |ctl, nodes, key| async move {
        report(&ctl, &nodes[0], &["0", "12", "abc"], &key).await;
        report(&ctl, &nodes[1], &["WD-WCC4N0000002", "7"], &key).await;
        let others = serials_of_other_nodes(&ctl, "trial", &[]).await;
        assert_eq!(
            others.serials,
            [("n2".to_string(), "wd-wcc4n0000002".to_string())]
        );
        let said = others.unchecked.join("\n");
        assert!(
            said.contains("n1: 3 disk serial(s) under 4 characters")
                && said.contains("none of its disks is compared"),
            "{said}"
        );
        assert!(
            said.contains("n2: 1 disk serial(s) under 4 characters")
                && !said.contains("n2: 1 disk serial(s) under 4 characters name no disk and are not compared (none"),
            "{said}"
        );
    });
}

// ---- X-DELTA-OPS-CMD-9: the walls both flashing commands hand to `flash` ---------------------------------

/// `Walls::read` is the function `node provision`, `node replace` and `node move` call before the
/// reset, and `flash` takes nothing else. Read against the real signed reports it carries the
/// serials of every node but the ones the command's intent names (a new node: all of them; a
/// move of n2: n1 and n3), lifts the label wall only for the server a node of the command sits on,
/// keeps `--keep-data`, and compares nothing for a virtual server. The two call sites passed
/// `&foreign` to `flash` themselves; `&[]` in either, and `Labelled::Wipe` for any server, passed
/// every test, because no test ran past the claim.
#[test]
fn x_delta_ops_cmd_9_the_walls_read_the_other_nodes_disks_and_lift_the_label_wall_for_the_nodes_own_server(
) {
    use super::super::fleet::{Labelled, Server, Walls};
    use super::super::target::{self, Intent};
    with_nodes(true, |ctl, nodes, key| async move {
        report(&ctl, &nodes[0], &["WD-WCC4N0000001"], &key).await;
        report(&ctl, &nodes[1], &["WD-WCC4N0000002"], &key).await;
        report(&ctl, &nodes[2], &["WD-WCC4N0000003"], &key).await;
        let pairs = |walls: &Walls| {
            let mut got: Vec<String> = walls
                .foreign()
                .iter()
                .map(|(n, s)| format!("{n} {s}"))
                .collect();
            got.sort();
            got
        };
        // a new node on a free server: the disks of all three nodes are other nodes' disks
        let free = target::claimed_for_test(Server::dedicated("dc1", "2345004"), "203.0.113.13");
        let new_node = Intent {
            name: "n4",
            allowed: None,
        };
        let walls = Walls::read(&ctl, "trial", &free, new_node, Labelled::Stop).await;
        assert_eq!(
            pairs(&walls),
            [
                "n1 wd-wcc4n0000001",
                "n2 wd-wcc4n0000002",
                "n3 wd-wcc4n0000003"
            ]
        );
        assert_eq!(
            walls.labelled(),
            Labelled::Stop,
            "a free server keeps its wall"
        );
        assert!(walls.uncompared().is_empty(), "{:?}", walls.uncompared());
        // a move of n2 onto its own server: n2's disks are its own, the label wall is lifted
        let own = target::claimed_own_for_test(Server::dedicated("dc1", "2345002"), "203.0.113.11");
        let moving = Intent {
            name: "n2",
            allowed: Some("n2"),
        };
        let walls = Walls::read(&ctl, "trial", &own, moving, Labelled::Stop).await;
        assert_eq!(pairs(&walls), ["n1 wd-wcc4n0000001", "n3 wd-wcc4n0000003"]);
        assert_eq!(walls.labelled(), Labelled::Wipe, "the node's own server");
        // `--keep-data` stays: the node's volumes are on those disks
        let walls = Walls::read(&ctl, "trial", &own, moving, Labelled::Keep).await;
        assert_eq!(walls.labelled(), Labelled::Keep);
        assert_eq!(
            pairs(&walls).len(),
            2,
            "the serial wall does not follow the label wall"
        );
        // a replace of n3 by a new server `n3r`: n3 may sit on it, n3r is the new node
        let replace = Intent {
            name: "n3r",
            allowed: Some("n3"),
        };
        let walls = Walls::read(&ctl, "trial", &free, replace, Labelled::Stop).await;
        assert_eq!(pairs(&walls), ["n1 wd-wcc4n0000001", "n2 wd-wcc4n0000002"]);
        // a virtual server: its disks' serials are the hypervisor's, nothing is compared or said
        let vm = target::claimed_for_test(Server::vm("dc1", "vm-1"), "203.0.113.14");
        let walls = Walls::read(&ctl, "trial", &vm, new_node, Labelled::Stop).await;
        assert!(walls.foreign().is_empty() && walls.uncompared().is_empty());
    });
}

/// What the comparison could not do is in the walls the run reads, not lost: without this computer's
/// inventory key nothing is compared, the walls say so, and the run says it (an empty list that
/// reads as "no node has these disks" is the failure this guards).
#[test]
fn x_delta_ops_cmd_9_the_walls_say_when_the_disks_could_not_be_compared() {
    use super::super::fleet::{Labelled, Server, Walls};
    use super::super::target::{self, Intent};
    with_nodes(false, |ctl, nodes, key| async move {
        report(&ctl, &nodes[1], &["WD-WCC4N0000002"], &key).await;
        let free = target::claimed_for_test(Server::dedicated("dc1", "2345004"), "203.0.113.13");
        let walls = Walls::read(
            &ctl,
            "trial",
            &free,
            Intent {
                name: "n4",
                allowed: None,
            },
            Labelled::Stop,
        )
        .await;
        assert!(walls.foreign().is_empty());
        assert_eq!(walls.uncompared().len(), 1, "{:?}", walls.uncompared());
        assert!(
            walls.uncompared()[0].contains("no inventory key"),
            "{:?}",
            walls.uncompared()
        );
    });
}
