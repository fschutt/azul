//! A destructive action names what it acts on, and nothing sets the flag by hand (REVIEW28
//! X-AR4-25).

use azlin_proto::pins::gate::{Allow, Gate, Needle, Root};
use serde_json::{json, Value};

use super::*;
use crate::ctl::out::Action;

fn server(n: u32) -> Target {
    Target::own(TargetKind::Server, format!("server #{n}"))
}

/// A destructive action cannot be built without a target: the list is a type that is never empty,
/// and a command that finds nothing to destroy asks for a plain action instead.
#[test]
fn x_ar4_25_a_destructive_action_cannot_be_built_without_targets() {
    assert!(Targets::of(Vec::new()).is_none());
    assert!(Targets::of(std::iter::empty()).is_none());
    let two = Targets::of([server(1), server(2)]).expect("two targets");
    assert_eq!(two.as_slice().len(), 2);

    let a = Action::destructive("node wipe", true, "Wipe two servers", two);
    assert!(a.is_destructive());
    assert_eq!(a.targets().len(), 2);
    assert_eq!(a.targets()[1].words, "server #2");

    // none found: a plain action, not destructive, with no targets
    let plain = Action::destroying("lb sync", true, "Nothing to delete", None);
    assert!(!plain.is_destructive());
    assert!(plain.targets().is_empty());
    // something found: the same call makes the destructive one
    let some = Action::destroying(
        "lb sync",
        true,
        "Delete a record",
        Targets::of([Target::new(TargetKind::Record, "n1.s3.example A")]),
    );
    assert!(some.is_destructive());
    assert_eq!(
        some.targets()[0].claim,
        Claim::Unknown,
        "named, not checked"
    );
}

/// The document lists the targets as the confirm shows them: kind, words, whose.
#[test]
fn x_ar4_25_the_action_document_lists_its_targets_as_kind_words_and_claim() {
    let a = Action::destructive(
        "dev down",
        true,
        "Wipe the local environment",
        Targets::one(
            Target::new(TargetKind::Folder, "the state folder /var/azlin").claimed(Claim::Foreign),
        ),
    );
    let v = serde_json::to_value(&a).unwrap();
    assert_eq!(v["destructive"], true);
    assert_eq!(
        v["targets"],
        json!([{ "kind": "folder", "words": "the state folder /var/azlin", "claim": "foreign" }])
    );
    // every kind and claim is a snake_case word the GUI can switch on
    for (kind, word) in [
        (TargetKind::Server, "server"),
        (TargetKind::Node, "node"),
        (TargetKind::Disk, "disk"),
        (TargetKind::Bucket, "bucket"),
        (TargetKind::Drive, "drive"),
        (TargetKind::Account, "account"),
        (TargetKind::Database, "database"),
        (TargetKind::Folder, "folder"),
        (TargetKind::Key, "key"),
        (TargetKind::Record, "record"),
        (TargetKind::Name, "name"),
        (TargetKind::Link, "link"),
        (TargetKind::Provider, "provider"),
    ] {
        assert_eq!(serde_json::to_value(kind).unwrap(), word);
    }
    for (claim, word) in [
        (Claim::Own, "own"),
        (Claim::Free, "free"),
        (Claim::Foreign, "foreign"),
        (Claim::Unknown, "unknown"),
    ] {
        assert_eq!(serde_json::to_value(claim).unwrap(), word);
    }
}

// ---- REVIEW28 C2-4: a server another node sits on is never reset or formatted ---------------------

fn listed(id: &str, name: &str, ip: &str) -> RentedServer {
    RentedServer {
        id: id.into(),
        kind: providers::ServerKind::Dedicated,
        name: name.into(),
        ip: ip.into(),
        product: "EX-HDD12".into(),
        location: "LOC1".into(),
        datacenter: Some("LOC1-DC14".into()),
        status: "ready".into(),
        ..RentedServer::default()
    }
}

fn sitting(name: &str, slot: u32, ip: &str) -> Signed<Node> {
    Signed::for_test(Node {
        id: i64::from(slot) + 1,
        block_id: 1,
        slot,
        name: name.into(),
        sign_pubkey: String::new(),
        mesh_id: String::new(),
        box_pubkey: String::new(),
        cluster_addr: format!("{ip}:7000"),
        public_url: format!("https://{name}.example"),
        desired_release: None,
        created_at: 0,
        ipv4: Some(ip.into()),
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    })
}

/// The recorded provider's three servers (n1..n3, as the fixtures name them), one unnamed fourth,
/// and the registry's three nodes on the first three.
fn fleet_of_three() -> (Vec<RentedServer>, Vec<Signed<Node>>) {
    (
        vec![
            listed("2345001", "n1", "203.0.113.10"),
            listed("2345002", "n2", "203.0.113.11"),
            listed("2345003", "n3", "203.0.113.12"),
            listed("2345004", "", "203.0.113.13"),
        ],
        vec![
            sitting("n1", 0, "203.0.113.10"),
            sitting("n2", 1, "203.0.113.11"),
            sitting("n3", 2, "203.0.113.12"),
        ],
    )
}

fn checked(server: &str, ip: Option<&str>, name: &str, allowed: Option<&str>) -> ServerCheck {
    let (rows, nodes) = fleet_of_three();
    check_server(
        "hz",
        server,
        Ok(&rows),
        &nodes,
        ip,
        Intent { name, allowed },
    )
}

/// The number typed is another node's server: a provision of n4 and a move of n3 both name n2's.
/// Both are refused, naming the node and the command that takes a dead node's server over, and the
/// plan's target says it is somebody else's. A move of a node onto its own server (the hard
/// reset, the finish of a stopped provision) and onto a free server are not.
#[test]
fn c2_4_a_server_another_node_sits_on_is_refused_before_anything_is_reset() {
    let c = checked("2345002", None, "n4", None);
    assert_eq!(c.held_by.as_deref(), Some("n2"));
    assert!(
        c.refuses
            .iter()
            .any(|r| r.contains("node n2's") && r.contains("azctl node replace n2")),
        "{:?}",
        c.refuses
    );
    assert_eq!(c.claim, Claim::Foreign);
    assert_eq!(c.target().claim, Claim::Foreign);
    assert!(c.words.contains("node n2 sits on it"), "{}", c.words);

    let moved = checked("2345002", None, "n3", Some("n3"));
    assert_eq!(moved.held_by.as_deref(), Some("n2"));
    assert!(!moved.refuses.is_empty());

    let own = checked("2345003", None, "n3", Some("n3"));
    assert!(own.refuses.is_empty(), "{:?}", own.refuses);
    assert!(own.own && own.held_by.is_none());
    assert_eq!(own.claim, Claim::Own);

    let free = checked("2345004", None, "n3", Some("n3"));
    assert!(free.refuses.is_empty() && free.notes.is_empty());
    assert_eq!(free.claim, Claim::Free);
    for part in [
        "203.0.113.13",
        "EX-HDD12",
        "LOC1-DC14",
        "no node sits on it",
    ] {
        assert!(free.words.contains(part), "{part} not in {}", free.words);
    }
}

/// A list that could not be read is not a list of no servers, and an address the operator typed
/// does not stand in for it.
#[test]
fn c2_4_a_provider_list_that_could_not_be_read_refuses_and_an_ip_does_not_stand_in() {
    let nodes = fleet_of_three().1;
    let intent = Intent {
        name: "n4",
        allowed: None,
    };
    let c = check_server(
        "hz",
        "2345004",
        Err("500"),
        &nodes,
        Some("203.0.113.13"),
        intent,
    );
    assert!(
        c.refuses
            .iter()
            .any(|r| r.contains("could not be read") && r.contains("500")),
        "{:?}",
        c.refuses
    );
    assert_eq!(c.claim, Claim::Unknown);
    // a server the list does not have
    let c = checked("2999999", Some("203.0.113.99"), "n4", None);
    assert!(
        c.refuses
            .iter()
            .any(|r| r.contains("lists no server #2999999")),
        "{:?}",
        c.refuses
    );
}

/// `--ip` must be the provider's own address for the number: the reset would hit one machine and
/// the image go to the other.
#[test]
fn c2_4_an_ip_that_is_not_the_servers_is_refused() {
    let c = checked("2345004", Some("203.0.113.99"), "n4", None);
    assert!(
        c.refuses
            .iter()
            .any(|r| r.contains("--ip 203.0.113.99") && r.contains("203.0.113.13")),
        "{:?}",
        c.refuses
    );
    // and the address of ANOTHER node's server typed for a free number is the same refusal, plus
    // the node that sits there
    let c = checked("2345004", Some("203.0.113.11"), "n4", None);
    assert!(c.refuses.len() >= 2, "{:?}", c.refuses);
    assert_eq!(c.held_by.as_deref(), Some("n2"));
    // the listed address named again is no refusal
    let c = checked("2345004", Some("203.0.113.13"), "n4", None);
    assert!(c.refuses.is_empty(), "{:?}", c.refuses);
}

/// The provider's name for a server is evidence: one that is a node's name while that node sits
/// elsewhere is a stale registry or another environment's server (refused); the new node's own
/// name is no objection; some other name is shown, not refused.
#[test]
fn c2_4_the_providers_name_for_a_server_is_read() {
    let nodes = vec![sitting("n1", 0, "203.0.113.10")];
    let intent = Intent {
        name: "n4",
        allowed: None,
    };
    let rows = |name: &str| vec![listed("2345004", name, "203.0.113.13")];
    let stale = check_server("hz", "2345004", Ok(&rows("n1")), &nodes, None, intent);
    assert!(
        stale.refuses.iter().any(|r| r.contains("named \"n1\"")),
        "{:?}",
        stale.refuses
    );
    let own_name = check_server("hz", "2345004", Ok(&rows("n4")), &nodes, None, intent);
    assert!(own_name.refuses.is_empty() && own_name.notes.is_empty());
    let other = check_server("hz", "2345004", Ok(&rows("web1")), &nodes, None, intent);
    assert!(other.refuses.is_empty(), "{:?}", other.refuses);
    assert!(
        other.notes.iter().any(|n| n.contains("named \"web1\"")),
        "{:?}",
        other.notes
    );
    // the node's own name for the server it is allowed to sit on
    let moved = check_server(
        "hz",
        "2345004",
        Ok(&rows("n1")),
        &nodes,
        None,
        Intent {
            name: "n1",
            allowed: Some("n1"),
        },
    );
    assert!(moved.refuses.is_empty(), "{:?}", moved.refuses);
}

/// The local stack's nodes share 127.0.0.1: no node "sits" on it.
#[test]
fn c2_4_the_dev_stacks_shared_loopback_address_names_nobody() {
    let rows = vec![listed("1", "", "127.0.0.1")];
    let nodes = vec![sitting("n1", 0, "127.0.0.1"), sitting("n2", 1, "127.0.0.1")];
    let c = check_server(
        "dev",
        "1",
        Ok(&rows),
        &nodes,
        Some("127.0.0.1"),
        Intent {
            name: "n9",
            allowed: None,
        },
    );
    assert!(c.refuses.is_empty(), "{:?}", c.refuses);
    assert!(c.held_by.is_none());
    assert_eq!(c.claim, Claim::Unknown, "the registry could not say");
}

/// A node's own server is claimed by its row, and a claim hands out what `boot_rescue` and `flash`
/// act on: the server, its address and its words.
#[test]
fn c2_4_a_claimed_server_carries_its_address_and_its_words() {
    let n = sitting("n1", 0, "203.0.113.10");
    let server = Server::dedicated("hz", "2345001");
    let claim = claim_of_node(&n, server.clone(), "203.0.113.10".into());
    assert_eq!(claim.get(), &server);
    assert_eq!(claim.ip(), "203.0.113.10");
    assert!(claim.words().contains("node n1's own"), "{}", claim.words());
    // a node's own server: the provisioning script's wall for labelled disks is let through
    assert!(claim.own());
    let made = claim_created(
        &fake_configured(),
        &listed("vm-1", "vm-1", "203.0.113.50"),
        "203.0.113.50".into(),
    );
    assert!(
        made.words().contains("created by this run"),
        "{}",
        made.words()
    );
    assert!(!made.own(), "a server this run created held no node");
}

/// A provider of the by-hand type, which has no API: enough for a claim's words.
fn fake_configured() -> Configured {
    let mut cfg = crate::ctl::config::CtlConfig::default();
    cfg.envs
        .entry("trial".into())
        .or_default()
        .providers
        .insert(
            "hand".into(),
            providers::ProviderConfig {
                kind: "manual".into(),
                fields: Default::default(),
            },
        );
    providers::configured::named(&cfg, "trial", "hand").expect("the by-hand provider")
}

// ---- the same refusals through the commands production runs ---------------------------------------

use azlin_proto::node_toml::{Dev, Ports};

use crate::ctl::config::CtlConfig;
use crate::ctl::operation::{OpKind, Operation};
use crate::ctl::providers::{ProviderConfig, Transport};
use crate::ctl::{fleet, sites};

fn token_master() -> azlin_proto::master::MasterKey {
    azlin_proto::master::MasterKey::new(0, [3; 32])
}

/// `f` with the stand-in database, a configuration whose environment has a server provider of the
/// type that orders and lists servers, and an `Api` that answers from the recordings
/// (`iso/fixtures/<type>/GET server.json`: servers 2345001..2345003, named n1..n3, at
/// 203.0.113.10..12). The registry holds block b1 (2+2) with n1..n3 on those three servers.
fn with_fleet<F, Fut>(f: F)
where
    F: FnOnce(Ctl, CtlConfig, Api) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let dir = tempfile::tempdir().unwrap();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", token_master().entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        crate::ctl::out::set_json(true);
        ctl.apply_schema().await.unwrap();
        let (block, key) = ctl
            .block_create("b1", "http://b1.test", 2, 2, "local")
            .await
            .unwrap();
        for (slot, name, ip) in [
            (0, "n1", "203.0.113.10"),
            (1, "n2", "203.0.113.11"),
            (2, "n3", "203.0.113.12"),
        ] {
            ctl.node_add(
                &block,
                &key,
                slot,
                name,
                &format!("{ip}:7000"),
                &format!("http://{name}.test"),
                Some(ip),
                None,
                Some("a token".into()),
                Ports::default(),
                Vec::new(),
                None,
                Dev::default(),
            )
            .await
            .unwrap();
        }
        let ordering = providers::schema::types()
            .into_iter()
            .find(|t| t.can(providers::Capability::Order) && t.can(providers::Capability::Servers))
            .expect("a provider type that orders and lists servers");
        let mut cfg = CtlConfig::default();
        cfg.envs
            .entry("trial".into())
            .or_default()
            .providers
            .insert(
                "dedicated".into(),
                ProviderConfig {
                    kind: ordering.id.to_string(),
                    fields: Default::default(),
                },
            );
        let mut api = Api::new(cfg.clone(), "trial".into(), false);
        api.transport = Transport::Fixtures {
            dir: crate::ctl::build::iso_dir().unwrap().join("fixtures"),
        };
        f(ctl, cfg, api).await
    });
}

fn provision_of(server: &str, name: &str, dry_run: bool) -> fleet::ProvisionOpts {
    fleet::ProvisionOpts {
        server: server.into(),
        provider: Some("dedicated".into()),
        create: None,
        location: None,
        block: "b1".into(),
        slot: 3,
        name: Some(name.into()),
        ip: None,
        ipv6: None,
        data_disks: vec!["/dev/sdb".into()],
        ssh_key: None,
        host_key: None,
        site: None,
        profile: Some("kvm-x86-v3-virtio".into()),
        boot_disk: Some("/dev/sda".into()),
        no_boot_disk_data: false,
        meta_disk: None,
        plain_http: true,
        no_offsite: true,
        wipe_labelled: false,
        dry_run,
        yes: true,
        replacing: None,
    }
}

fn no_write_reached_the_provider(api: &Api) {
    let calls: Vec<String> = api
        .calls()
        .iter()
        .map(|c| format!("{} {}", c.method, c.path))
        .collect();
    assert!(
        calls.iter().all(|c| c.starts_with("GET ")),
        "a boot into the rescue system, a reset or an order reached the provider: {calls:?}"
    );
}

/// `node provision` onto the server n3 sits on, `--yes` given: the plan names n3 as a refusal (and
/// the document's target says the server is somebody else's), and the run refuses with n3's name
/// before it registers a node, asks, reboots the machine into the rescue system or formats a disk.
#[test]
fn c2_4_node_provision_onto_another_nodes_server_is_refused_in_the_plan_and_in_the_run() {
    with_fleet(|ctl, cfg, api| async move {
        let plan = fleet::provision(
            &cfg,
            "trial",
            &ctl,
            &api,
            provision_of("2345003", "nprov", true),
        )
        .await
        .expect("a plan is a document, refusals and all");
        assert!(plan.dry_run && plan.is_destructive() && !plan.done);
        let refuses: Vec<&str> = plan.details["refuses"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r.as_str())
            .collect();
        assert!(
            refuses.iter().any(|r| r.contains("node n3's")),
            "{refuses:?}"
        );
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("node n3's") && w.ends_with("the run refuses")),
            "{:?}",
            plan.warnings
        );
        assert_eq!(plan.details["server"]["held_by"], "n3");
        assert!(
            plan.summary.contains("node n3 sits on it"),
            "{}",
            plan.summary
        );
        assert_eq!(plan.targets().len(), 1);
        assert_eq!(plan.targets()[0].claim, Claim::Foreign);
        assert!(plan.targets()[0].words.contains("203.0.113.12"));

        let e = fleet::provision(
            &cfg,
            "trial",
            &ctl,
            &api,
            provision_of("2345003", "nprov", false),
        )
        .await
        .expect_err("the run refuses");
        assert_eq!(crate::ctl::out::kind_of(&e), crate::ctl::out::REFUSED);
        assert!(format!("{e:#}").contains("node n3's"), "{e:#}");
        assert!(
            ctl.node_by_name("nprov").await.is_err(),
            "a refused run registers no node"
        );
        no_write_reached_the_provider(&api);
    });
}

/// The server nothing sits on is not refused for the sake of it: the plan has no refusal of the
/// server, names it with its address and says nothing sits on it.
#[test]
fn c2_4_a_free_server_is_planned_with_its_address_and_no_refusal_of_the_server() {
    with_fleet(|ctl, cfg, api| async move {
        // 2345003 is listed with n3's address; the free number of the recorded list is none, so the
        // registry loses n3 and the same server is free
        free_up_n3(&ctl).await;
        let plan = fleet::provision(
            &cfg,
            "trial",
            &ctl,
            &api,
            provision_of("2345003", "n3r", true),
        )
        .await
        .unwrap();
        let refuses = plan.details["refuses"].to_string();
        assert!(!refuses.contains("sits on"), "{refuses}");
        assert!(!refuses.contains("node n3's"), "{refuses}");
        assert_eq!(plan.details["server"]["held_by"], Value::Null);
        assert_eq!(plan.targets()[0].claim, Claim::Free);
        assert!(plan.summary.contains("203.0.113.12"), "{}", plan.summary);
        assert!(
            plan.summary.contains("no node sits on it"),
            "{}",
            plan.summary
        );
    });
}

/// `node move n1 <n2's server>`: the plan carries the refusal as a warning and in `details.refuses`
/// (as `node provision`'s does), names whose server it is in the summary, and the run refuses
/// before it asks, drains or resets anything: the question was never reached.
#[test]
fn c2_4_node_move_onto_another_nodes_server_is_refused_before_the_question_and_the_drain() {
    with_fleet(|ctl, cfg, api| async move {
        let ops = crate::ctl::ops::Ops {
            ctl,
            env: "trial".into(),
            cfg: cfg.clone(),
            http: crate::ctl::http::client(std::time::Duration::from_secs(2)).unwrap(),
            down_secs: azlin_proto::units::Secs::new(30),
            orders: Default::default(),
        };
        let move_to = |dry_run: bool| sites::MoveOpts {
            node: "n1".into(),
            new_server: "2345002".into(),
            provider: Some("dedicated".into()),
            create: None,
            location: None,
            site: None,
            profile: Some("kvm-x86-v3-virtio".into()),
            ip: None,
            ipv6: None,
            data_disks: vec!["/dev/sdb".into()],
            boot_disk: Some("/dev/sda".into()),
            no_boot_disk_data: false,
            meta_disk: None,
            keep_data: false,
            wipe_labelled: false,
            ssh_key: None,
            host_key: None,
            cancel_old: false,
            dry_run,
            // not answered: a run that reached the question would stop on it, not on the refusal
            yes: false,
        };
        let plan = sites::node_move(&cfg, "trial", &ops, &api, move_to(true))
            .await
            .expect("a plan is a document");
        assert!(plan.is_destructive() && plan.dry_run);
        assert!(
            plan.summary.contains("node n2 sits on it"),
            "{}",
            plan.summary
        );
        assert!(
            plan.details["refuses"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r.as_str().is_some_and(|r| r.contains("node n2's"))),
            "{}",
            plan.details["refuses"]
        );
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("node n2's") && w.ends_with("the run refuses")),
            "{:?}",
            plan.warnings
        );
        assert_eq!(plan.targets()[0].claim, Claim::Foreign);

        let e = sites::node_move(&cfg, "trial", &ops, &api, move_to(false))
            .await
            .expect_err("the run refuses");
        assert_eq!(
            crate::ctl::out::kind_of(&e),
            crate::ctl::out::REFUSED,
            "{e:#}"
        );
        assert!(format!("{e:#}").contains("node n2's"), "{e:#}");
        no_write_reached_the_provider(&api);
    });
}

/// C2-4 at its third site, `node replace <old> <server>`: the server another node sits on is a
/// refusal in the plan (a warning, as `node provision`'s) and stops the run with "<old> stays in
/// its slot", before the old node is drained, fenced or removed and before the provider is
/// written to.
#[test]
fn c2_4_node_replace_onto_another_nodes_server_is_refused_before_the_old_node_leaves() {
    with_fleet(|ctl, cfg, api| async move {
        let n1 = ctl.node_by_name("n1").await.unwrap();
        ctl.node_change(n1.id, |row| row.profile = Some("kvm-x86-v3-virtio".into()))
            .await
            .unwrap();
        let replace = |dry_run: bool| {
            let (cfg, ctl, api) = (&cfg, &ctl, &api);
            async move {
                fleet::replace(
                    cfg,
                    "trial",
                    ctl,
                    api,
                    "n1",
                    "2345003",
                    Some("dedicated"),
                    Some("/dev/sda".into()),
                    vec!["/dev/sdb".into()],
                    None,
                    false,
                    false,
                    dry_run,
                    true,
                )
                .await
            }
        };
        let plan = replace(true).await.expect("a plan is a document");
        assert!(plan.dry_run, "{plan:?}");
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("node n3's") && w.ends_with("the run refuses")),
            "{:?}",
            plan.warnings
        );
        let e = replace(false).await.expect_err("the run refuses");
        assert_eq!(crate::ctl::out::kind_of(&e), crate::ctl::out::REFUSED);
        let said = format!("{e:#}");
        assert!(
            said.contains("n1 stays in its slot") && said.contains("node n3's"),
            "{said}"
        );
        assert!(
            ctl.node_by_name("n1").await.is_ok(),
            "the old node's rows are still there"
        );
        no_write_reached_the_provider(&api);
    });
}

/// LANE-1-1: the disks a move needs are named in the plan as refusals, as `node provision`'s plan
/// does, not raised as an error before the plan exists.
#[test]
fn lane_1_1_node_move_dry_run_carries_missing_disks_as_refusals_not_as_an_error() {
    with_fleet(|ctl, cfg, api| async move {
        let ops = crate::ctl::ops::Ops {
            ctl,
            env: "trial".into(),
            cfg: cfg.clone(),
            http: crate::ctl::http::client(std::time::Duration::from_secs(2)).unwrap(),
            down_secs: azlin_proto::units::Secs::new(30),
            orders: Default::default(),
        };
        let o = sites::MoveOpts {
            node: "n1".into(),
            new_server: "2345001".into(),
            provider: Some("dedicated".into()),
            create: None,
            location: None,
            site: None,
            profile: Some("kvm-x86-v3-virtio".into()),
            ip: None,
            ipv6: None,
            data_disks: vec![],
            // neither the boot disk nor a data disk named
            boot_disk: None,
            no_boot_disk_data: false,
            meta_disk: None,
            keep_data: true,
            wipe_labelled: false,
            ssh_key: None,
            host_key: None,
            cancel_old: false,
            dry_run: true,
            yes: false,
        };
        let plan = sites::node_move(&cfg, "trial", &ops, &api, o)
            .await
            .expect("a dry run plans, whatever it will refuse");
        let refuses = plan.details["refuses"].to_string();
        assert!(refuses.contains("--boot-disk"), "{refuses}");
        assert!(refuses.contains("--data-disk"), "{refuses}");
        // the server is n1's own: not a refusal
        assert!(!refuses.contains("sits on"), "{refuses}");
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("--boot-disk") && w.ends_with("the run refuses")),
            "{:?}",
            plan.warnings
        );
    });
}

/// REVIEW28 C2-13: after `node move` to another server the old machine still runs the node's image
/// with its id and keys, drained but alive, and azctl neither stops nor fences it. The plan names the
/// step that is the operator's, and so does the document of the run (`old_server`); a move onto the
/// node's own server (the hard reset) leaves nothing behind and says nothing.
#[test]
fn c2_13_node_move_to_another_server_tells_the_operator_to_power_the_old_one_off() {
    with_fleet(|ctl, cfg, api| async move {
        let ops = crate::ctl::ops::Ops {
            ctl,
            env: "trial".into(),
            cfg: cfg.clone(),
            http: crate::ctl::http::client(std::time::Duration::from_secs(2)).unwrap(),
            down_secs: azlin_proto::units::Secs::new(30),
            orders: Default::default(),
        };
        let move_to = |server: &str| sites::MoveOpts {
            node: "n1".into(),
            new_server: server.into(),
            provider: Some("dedicated".into()),
            create: None,
            location: None,
            site: None,
            profile: Some("kvm-x86-v3-virtio".into()),
            ip: None,
            ipv6: None,
            data_disks: vec!["/dev/sdb".into()],
            boot_disk: Some("/dev/sda".into()),
            no_boot_disk_data: false,
            meta_disk: None,
            keep_data: false,
            wipe_labelled: false,
            ssh_key: None,
            host_key: None,
            cancel_old: false,
            dry_run: true,
            yes: false,
        };
        // the fourth server is free and another machine than n1's
        let elsewhere = sites::node_move(&cfg, "trial", &ops, &api, move_to("2345004"))
            .await
            .unwrap();
        assert!(
            elsewhere
                .steps
                .iter()
                .any(|s| s.contains("power the old server 203.0.113.10 off")),
            "{:?}",
            elsewhere.steps
        );
        assert_eq!(elsewhere.details["old_server"], "203.0.113.10");
        // n1's own server: nothing is left behind
        let own = sites::node_move(&cfg, "trial", &ops, &api, move_to("2345001"))
            .await
            .unwrap();
        assert!(
            !own.steps.iter().any(|s| s.contains("power the old server")),
            "{:?}",
            own.steps
        );
        assert_eq!(own.details["old_server"], Value::Null);
    });
}

/// REVIEW28 X-AR1-7, `node provision`: two runs for one node name are refused before the second
/// registers a node, asks a question, or touches the provider - the lease `node-provision:<node>`
/// is taken before the plan's reads that the run depends on. A plan holds no lease and is not
/// refused by the run that holds it.
#[test]
fn x_ar1_7_a_second_node_provision_of_one_node_is_refused_before_it_changes_anything() {
    with_fleet(|ctl, cfg, api| async move {
        let first = Operation::begin(&ctl, OpKind::NodeProvision, "nprov")
            .await
            .expect("the first run");
        let e = fleet::provision(
            &cfg,
            "trial",
            &ctl,
            &api,
            provision_of("2345003", "nprov", false),
        )
        .await
        .expect_err("a second run of the same node");
        assert_eq!(crate::ctl::out::kind_of(&e), crate::ctl::out::REFUSED);
        assert!(format!("{e:#}").contains("held by another run"), "{e:#}");
        assert!(
            ctl.node_by_name("nprov").await.is_err(),
            "a refused run registers no node"
        );
        no_write_reached_the_provider(&api);
        // a plan is not a run
        fleet::provision(
            &cfg,
            "trial",
            &ctl,
            &api,
            provision_of("2345003", "nprov", true),
        )
        .await
        .expect("a plan holds no lease and is not refused by one");
        first.end().await;
    });
}

/// The same lease is `node move`'s (`node-provision:<node>`, shared with `node provision`): a move
/// of a node that a provision of it holds is refused before the node is drained or any server is
/// read for it.
#[test]
fn x_ar1_7_a_node_move_is_refused_while_a_provision_of_the_node_holds_its_lease() {
    with_fleet(|ctl, cfg, api| async move {
        let first = Operation::begin(&ctl, OpKind::NodeProvision, "n1")
            .await
            .expect("the provision's lease");
        let ops = ops_of(ctl, &cfg);
        let e = sites::node_move(
            &cfg,
            "trial",
            &ops,
            &api,
            move_of("n1", "2345001", false, false, false),
        )
        .await
        .expect_err("a move of the node a run holds");
        assert_eq!(crate::ctl::out::kind_of(&e), crate::ctl::out::REFUSED);
        assert!(format!("{e:#}").contains("held by another run"), "{e:#}");
        no_write_reached_the_provider(&api);
        first.end().await;
        // the lease free again: the plan of the move is a document
        let plan = sites::node_move(
            &cfg,
            "trial",
            &ops,
            &api,
            move_of("n1", "2345001", false, false, true),
        )
        .await
        .expect("a plan");
        assert!(plan.dry_run);
    });
}

/// `n3` out of the registry, removed as `node replace` removes it, with the signed word that it was:
/// server 2345003 (listed with n3's address, named "n3") is then a server nobody sits on, and n1's
/// own server stays n1's.
async fn free_up_n3(ctl: &Ctl) {
    let id = ctl.node_by_name("n3").await.unwrap().id;
    let mut removal = fleet::remove_node_stmts(id);
    removal.push(azlin_proto::rowsig::node_removed_stmt(
        &token_master(),
        id,
        azlin_proto::units::UnixSecs::new(1),
    ));
    ctl.client.transaction(&removal).await.unwrap();
}

fn has_step(steps: &[String], words: &[&str]) -> bool {
    steps.iter().any(|s| words.iter().all(|w| s.contains(w)))
}

/// REVIEW28 C2-4 step C: the provision plan says whether the disks that carry a node's label are
/// formatted. On a server nobody sits on the script stops at one (the server may be another
/// environment's), and the plan names the flag; `--wipe-labelled` says the server held a node that
/// is gone. The old plan said nothing, because the script formatted whatever it was given.
#[test]
fn c2_4_c_a_provision_plan_says_whether_labelled_disks_are_formatted() {
    with_fleet(|ctl, cfg, api| async move {
        free_up_n3(&ctl).await;
        let plan = fleet::provision(
            &cfg,
            "trial",
            &ctl,
            &api,
            provision_of("2345003", "n3r", true),
        )
        .await
        .unwrap();
        assert_eq!(plan.details["server"]["wipe_labelled"], false);
        assert!(
            has_step(
                &plan.steps,
                &["stops the script before it writes", "--wipe-labelled"]
            ),
            "{:?}",
            plan.steps
        );
        // and the disks' serials are compared with the other nodes' in the run (X-AR4-24)
        assert!(
            plan.steps.iter().any(|s| s == fleet::DISKS_COMPARED),
            "{:?}",
            plan.steps
        );
        let mut asked = provision_of("2345003", "n3r", true);
        asked.wipe_labelled = true;
        let plan = fleet::provision(&cfg, "trial", &ctl, &api, asked)
            .await
            .unwrap();
        assert_eq!(plan.details["server"]["wipe_labelled"], true);
        assert!(
            has_step(
                &plan.steps,
                &["a disk that carries a node's label is formatted too"]
            ),
            "{:?}",
            plan.steps
        );
    });
}

fn move_of(
    node: &str,
    server: &str,
    keep_data: bool,
    wipe_labelled: bool,
    dry_run: bool,
) -> sites::MoveOpts {
    sites::MoveOpts {
        node: node.into(),
        new_server: server.into(),
        provider: Some("dedicated".into()),
        create: None,
        location: None,
        site: None,
        profile: Some("kvm-x86-v3-virtio".into()),
        ip: None,
        ipv6: None,
        data_disks: vec!["/dev/sdb".into()],
        boot_disk: Some("/dev/sda".into()),
        no_boot_disk_data: false,
        meta_disk: None,
        keep_data,
        wipe_labelled,
        ssh_key: None,
        host_key: None,
        cancel_old: false,
        dry_run,
        yes: false,
    }
}

fn ops_of(ctl: Ctl, cfg: &CtlConfig) -> crate::ctl::ops::Ops {
    crate::ctl::ops::Ops {
        ctl,
        env: "trial".into(),
        cfg: cfg.clone(),
        http: crate::ctl::http::client(std::time::Duration::from_secs(2)).unwrap(),
        down_secs: azlin_proto::units::Secs::new(30),
        orders: Default::default(),
    }
}

/// The same for `node move`: the node's own server (the hard reset) is formatted without a flag;
/// another server is not unless asked; `--keep-data` keeps the labelled disks, whatever the server.
#[test]
fn c2_4_c_a_move_plan_says_whether_labelled_disks_are_formatted() {
    with_fleet(|ctl, cfg, api| async move {
        free_up_n3(&ctl).await;
        let ops = ops_of(ctl, &cfg);
        let plan_of = |o: sites::MoveOpts| {
            let (cfg, ops, api) = (&cfg, &ops, &api);
            async move { sites::node_move(cfg, "trial", ops, api, o).await.unwrap() }
        };
        // n1's own server
        let own = plan_of(move_of("n1", "2345001", false, false, true)).await;
        assert_eq!(own.details["server"]["own"], true);
        assert_eq!(own.details["wipe_labelled"], true);
        assert!(
            own.steps.iter().any(|s| s == fleet::DISKS_COMPARED),
            "{:?}",
            own.steps
        );
        assert!(
            has_step(
                &own.steps,
                &["a disk that carries a node's label is formatted too"]
            ),
            "{:?}",
            own.steps
        );
        // another server nobody sits on
        let other = plan_of(move_of("n1", "2345003", false, false, true)).await;
        assert_eq!(other.details["server"]["own"], false);
        assert_eq!(other.details["wipe_labelled"], false);
        assert!(
            has_step(
                &other.steps,
                &["stops the script before it writes", "--wipe-labelled"]
            ),
            "{:?}",
            other.steps
        );
        // asked for
        let asked = plan_of(move_of("n1", "2345003", false, true, true)).await;
        assert_eq!(asked.details["wipe_labelled"], true);
        // kept: on n1's own server too, the plan does not say they are formatted
        let kept = plan_of(move_of("n1", "2345001", true, false, true)).await;
        assert_eq!(kept.details["keep_data"], true);
        assert_eq!(kept.details["wipe_labelled"], false);
        assert!(
            has_step(&kept.steps, &["the data disks kept"]),
            "{:?}",
            kept.steps
        );
    });
}

/// `--keep-data` keeps the disks that carry a node's labels and `--wipe-labelled` formats them: the
/// plan carries the contradiction as a refusal (as it carries every other), and the run stops on it
/// before the question, the drain and the first reset.
#[test]
fn c2_4_c_keep_data_and_wipe_labelled_together_are_refused_in_the_plan_and_in_the_run() {
    with_fleet(|ctl, cfg, api| async move {
        // a run names a registered profile before it reaches the flags (a plan does not)
        super::super::profiles::register(&ctl, &["kvm-x86-v3-virtio".to_string()], false)
            .await
            .unwrap();
        let ops = ops_of(ctl, &cfg);
        let plan = sites::node_move(
            &cfg,
            "trial",
            &ops,
            &api,
            move_of("n1", "2345001", true, true, true),
        )
        .await
        .expect("a plan is a document");
        assert!(
            plan.details["refuses"]
                .to_string()
                .contains("--keep-data keeps the disks"),
            "{}",
            plan.details["refuses"]
        );
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("not both") && w.ends_with("the run refuses")),
            "{:?}",
            plan.warnings
        );
        let e = sites::node_move(
            &cfg,
            "trial",
            &ops,
            &api,
            move_of("n1", "2345001", true, true, false),
        )
        .await
        .expect_err("the run refuses");
        assert_eq!(crate::ctl::out::kind_of(&e), crate::ctl::out::REFUSED);
        assert!(format!("{e:#}").contains("not both"), "{e:#}");
        no_write_reached_the_provider(&api);
    });
}

/// `node replace` plans the provisioning into the old node's slot: onto the old node's own server
/// the labelled disks are formatted (the run cannot see that fact after the old rows are gone, so
/// the plan carries it), onto another server only with the flag.
#[test]
fn c2_4_c_a_replace_plan_says_whether_labelled_disks_are_formatted() {
    with_fleet(|ctl, cfg, api| async move {
        free_up_n3(&ctl).await;
        let n1 = ctl.node_by_name("n1").await.unwrap();
        ctl.node_change(n1.id, |row| row.profile = Some("kvm-x86-v3-virtio".into()))
            .await
            .unwrap();
        let plan_of = |server: &str, wipe: bool| {
            let (cfg, ctl, api) = (&cfg, &ctl, &api);
            let server = server.to_string();
            async move {
                fleet::replace(
                    cfg,
                    "trial",
                    ctl,
                    api,
                    "n1",
                    &server,
                    Some("dedicated"),
                    Some("/dev/sda".into()),
                    vec!["/dev/sdb".into()],
                    None,
                    wipe,
                    false,
                    true,
                    false,
                )
                .await
                .unwrap()
            }
        };
        let own = plan_of("2345001", false).await;
        assert_eq!(own.details["provision"]["server"]["own"], true);
        assert_eq!(own.details["provision"]["server"]["wipe_labelled"], true);
        let other = plan_of("2345003", false).await;
        assert_eq!(other.details["provision"]["server"]["wipe_labelled"], false);
        let asked = plan_of("2345003", true).await;
        assert_eq!(asked.details["provision"]["server"]["wipe_labelled"], true);
        no_write_reached_the_provider(&api);
    });
}

/// REVIEW28 WO-6 (M9): `node reset` answers with an action document. Its plan (`--dry-run`) reads
/// the provider's list, names the node's own server as the target and sends nothing; the run sends
/// the reset and says what it did. The old command returned nothing but a line on stderr, had no
/// plan, and printed "reset sent" for a dry run's flag it ignored.
#[test]
fn m9_node_reset_plans_under_dry_run_and_names_its_result() {
    with_fleet(|ctl, _cfg, api| async move {
        let plan = fleet::reset(&ctl, &api, "n1", true, true, false)
            .await
            .expect("a plan");
        assert!(
            plan.dry_run && plan.is_destructive() && !plan.done && plan.result.is_null(),
            "{plan:?}"
        );
        assert_eq!(plan.action, "node reset");
        assert_eq!(plan.targets().len(), 1);
        assert_eq!(plan.targets()[0].kind, TargetKind::Server);
        assert_eq!(plan.targets()[0].claim, Claim::Own);
        assert!(
            plan.targets()[0].words.contains("203.0.113.10")
                || plan.targets()[0].words.contains("2345001")
        );
        assert!(
            plan.summary.starts_with("Hardware reset of n1"),
            "{}",
            plan.summary
        );
        assert_eq!(plan.details["node"], "n1");
        assert_eq!(plan.details["server"], "2345001");
        assert_eq!(plan.details["hard"], true);
        no_write_reached_the_provider(&api);
        // a software reset, run
        let run = fleet::reset(&ctl, &api, "n1", false, false, true)
            .await
            .expect("a run");
        assert!(run.done && !run.dry_run && run.is_destructive(), "{run:?}");
        assert_eq!(
            run.result,
            json!({"node": "n1", "server": "2345001", "provider": "dedicated", "hard": false})
        );
        let calls: Vec<String> = api
            .calls()
            .iter()
            .map(|c| format!("{} {}", c.method, c.path))
            .collect();
        assert!(
            calls.iter().any(|c| c == "POST /reset/2345001"),
            "{calls:?}"
        );
        // a node that is not in the registry is an error, plan or run
        assert!(fleet::reset(&ctl, &api, "n9", false, true, false)
            .await
            .is_err());
    });
}

/// `node rescue` the same: the plan sends nothing and says the node leaves the block; the run's
/// result is the rescue system's answer - the address, the one-time password (a key, null when
/// the SSH key alone lets in) and the host keys - which is the command's document, never a
/// progress line.
#[test]
fn m9_node_rescue_plans_under_dry_run_and_names_its_result() {
    with_fleet(|ctl, _cfg, api| async move {
        let plan = fleet::rescue(&ctl, &api, "n1", None, true, false)
            .await
            .expect("a plan");
        assert!(
            plan.dry_run && plan.is_destructive() && !plan.done,
            "{plan:?}"
        );
        assert_eq!(plan.action, "node rescue");
        assert_eq!(plan.targets()[0].claim, Claim::Own);
        assert!(
            plan.steps.iter().any(|s| s.contains("leaves the block")),
            "{:?}",
            plan.steps
        );
        assert_eq!(plan.details["node"], "n1");
        assert_eq!(plan.details["ssh_key"], false);
        no_write_reached_the_provider(&api);
        let run = fleet::rescue(&ctl, &api, "n1", None, false, true)
            .await
            .expect("a run");
        assert!(run.done && !run.dry_run, "{run:?}");
        assert_eq!(run.result["ip"], "203.0.113.10");
        assert!(run.result.get("password").is_some(), "{}", run.result);
        assert!(run.result["host_keys"].is_array(), "{}", run.result);
        let calls: Vec<String> = api
            .calls()
            .iter()
            .map(|c| format!("{} {}", c.method, c.path))
            .collect();
        assert!(
            calls.iter().any(|c| c == "POST /boot/2345001/rescue"),
            "{calls:?}"
        );
        // the document is the one place the password goes: the plan, which has none, names none
        assert!(!plan.details.to_string().contains("password"));
    });
}

/// REVIEW28 WO-9, the class: the command layer publishes an epoch through `map::publish_keeping`
/// (or `map apply`, or `map::rotate`), never by `map::publish`, which keeps nothing. Read
/// through the lexer, tests and comments out. The dev stack's own state (`dev.rs`, `devsim.rs`)
/// is the one place that publishes without keeping, on purpose, and is not read here.
#[test]
fn wo_9_the_command_layer_publishes_epochs_through_publish_keeping() {
    use azlin_proto::pins::{gate, source};
    let planted = source::lex("fn f() { super::map::publish(&ctl, &row).await?; }");
    assert!(source::has_path(&planted, "map", "publish"));
    let kept = source::lex("fn f() { map::publish_keeping(&ctl, &e, &row).await?; }");
    assert!(!source::has_path(&kept, "map", "publish"));
    let dir = gate::repo().join("iso/crates/azctl/src/ctl");
    for file in ["mod.rs", "setup.rs", "mapedit.rs", "servers.rs"] {
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        let toks = source::without_tests(&source::lex(&text));
        assert!(
            toks.len() > 200,
            "{file}: the scan read {} tokens",
            toks.len()
        );
        assert!(
            !source::has_path(&toks, "map", "publish"),
            "{file} publishes an epoch without keeping it on this computer"
        );
    }
}

/// The claim a run makes before it resets a server carries whether a node of the command sat on
/// it: the fact `flash` lifts the script's wall with.
#[test]
fn c2_4_c_claim_server_says_whether_the_server_is_the_allowed_nodes_own() {
    with_fleet(|ctl, cfg, api| async move {
        free_up_n3(&ctl).await;
        let provider = providers::configured::pick(
            &cfg,
            "trial",
            Some("dedicated"),
            providers::Capability::Servers,
        )
        .unwrap();
        let claim = |server: &'static str| {
            let (api, ctl, provider) = (&api, &ctl, &provider);
            async move {
                claim_server(
                    api,
                    ctl,
                    provider,
                    server,
                    None,
                    Intent {
                        name: "n1",
                        allowed: Some("n1"),
                    },
                )
                .await
                .unwrap()
            }
        };
        assert!(claim("2345001").await.own(), "n1 sits on its own server");
        assert!(!claim("2345003").await.own(), "nobody sits on this one");
    });
}

/// The provider the fleet's recordings belong to (`with_fleet`'s `dedicated`).
fn dedicated(cfg: &CtlConfig) -> Configured {
    providers::configured::pick(
        cfg,
        "trial",
        Some("dedicated"),
        providers::Capability::Servers,
    )
    .unwrap()
}

/// X-DELTA-OPS-CMD-9: the refusal a run makes at the moment it is about to act, on the data the
/// destructive call acts on (the question may have waited for hours: a server that became another
/// node's since the plan must stop the run). The only test of `claim_server` asserted the `Ok` path,
/// so the three lines of the refusal could be deleted and every test stayed green. Server 2345002
/// is n2's (203.0.113.11): a run for a new node `n4` that may act on no node is refused, in the
/// words that name the node and the way to take its server over; n2 itself is let through.
#[test]
fn x_delta_ops_cmd_9_claim_server_refuses_another_nodes_server_at_run_time() {
    with_fleet(|ctl, cfg, api| async move {
        let provider = dedicated(&cfg);
        let e = claim_server(
            &api,
            &ctl,
            &provider,
            "2345002",
            None,
            Intent {
                name: "n4",
                allowed: None,
            },
        )
        .await
        .expect_err("n2's server, for a node that may not act on n2");
        assert_eq!(
            crate::ctl::out::kind_of(&e),
            crate::ctl::out::REFUSED,
            "{e:#}"
        );
        let said = format!("{e:#}");
        assert!(
            said.contains("is node n2's") && said.contains("node replace n2"),
            "{said}"
        );
        // the node that sits on it may act on it
        let claim = claim_server(
            &api,
            &ctl,
            &provider,
            "2345002",
            None,
            Intent {
                name: "n2",
                allowed: Some("n2"),
            },
        )
        .await
        .expect("n2 may act on its own server");
        assert!(claim.own());
        // and an address that is not the server's is refused too, run time, not only in the plan
        let e = claim_server(
            &api,
            &ctl,
            &provider,
            "2345002",
            Some("203.0.113.99"),
            Intent {
                name: "n2",
                allowed: Some("n2"),
            },
        )
        .await
        .expect_err("an address that is not the server's");
        assert_eq!(
            crate::ctl::out::kind_of(&e),
            crate::ctl::out::REFUSED,
            "{e:#}"
        );
        assert!(format!("{e:#}").contains("--ip 203.0.113.99"), "{e:#}");
    });
}

/// X-DELTA-OPS-CMD-9, the other half: a provider's list that cannot be read at the moment of the
/// claim is a refusal in words ("no server is reset on a guess"), kind `refused` - not the
/// "vanished from the list" error the lines after the refusal would give with it deleted, and not
/// a claim made from the registry alone. The same claim is made with the recordings back.
#[test]
fn x_delta_ops_cmd_9_claim_server_refuses_when_the_providers_list_cannot_be_read() {
    with_fleet(|ctl, cfg, api| async move {
        let provider = dedicated(&cfg);
        let intent = Intent {
            name: "n3",
            allowed: Some("n3"),
        };
        let none = tempfile::tempdir().unwrap();
        let mut blind = Api::new(cfg.clone(), "trial".into(), false);
        blind.transport = Transport::Fixtures {
            dir: none.path().to_path_buf(),
        };
        let e = claim_server(&blind, &ctl, &provider, "2345003", None, intent)
            .await
            .expect_err("a list with no recording cannot be read");
        assert_eq!(
            crate::ctl::out::kind_of(&e),
            crate::ctl::out::REFUSED,
            "{e:#}"
        );
        let said = format!("{e:#}");
        assert!(
            said.contains("server list could not be read")
                && said.contains("no server is reset on a guess"),
            "{said}"
        );
        claim_server(&api, &ctl, &provider, "2345003", None, intent)
            .await
            .expect("the list reads with its recordings");
    });
}

// ---- no flag set by hand ------------------------------------------------------------------------

const BY_HAND: &str = ".destructive = ";

/// The field read in a struct pattern or declared public: the way to set it without a constructor.
const PUBLIC_FIELD: &str = "pub destructive:";

/// The targets' field declared public: a destructive action could be emptied after it was built
/// (`a.targets = vec![]`, `.clear()`, `.retain(..)`), the state its constructor forbids
/// (X-DELTA-STRUCT-KIT-13). It is read through `Action::targets()`. By its type: other structs have
/// a public `targets` of their own (a release plan's slugs, the self-test's targets).
const PUBLIC_TARGETS: &str = "pub targets: Vec<Target>";

/// Where `.destructive = ` stands: the constructor itself and nowhere else. The 20 plans of other
/// files that set it by hand were converted to `Action::destructive` / `Action::destroying` with
/// the targets they name when the field became private (X-DELTA-OPS-CMD-32, ARCH29 C5a).
const SETTERS: &[Allow] = &[Allow::exactly(
    "iso/crates/azctl/src/ctl/out.rs",
    BY_HAND,
    1,
    "Action::destructive, the one place the flag is set",
)];

/// X-AR4-25, X-DELTA-OPS-CMD-32: `destructive` was a boolean set by hand at 35 sites, and a
/// destructive plan could name nothing it destroys. The field is private to `out` now, so a plan
/// cannot be made destructive without `Action::destructive` and its targets; this gate keeps both
/// halves: no hand-set flag anywhere (also not in a file `out` declares), and no public field.
#[test]
fn x_ar4_25_no_new_destructive_flag_is_set_by_hand() {
    Gate {
        name: "Action.destructive set by hand",
        roots: &[Root {
            dir: "iso/crates/azctl/src",
            min_files: 100,
        }],
        needles: vec![
            Needle::text(
                BY_HAND,
                &[
                    "    a.destructive = true;",
                    "    action.destructive = !plan.deletes.is_empty();",
                ],
                &[
                    "    let destructive = true;",
                    "    if a.destructive == true {}",
                    "        destructive: true,",
                ],
            ),
            Needle::text(
                PUBLIC_FIELD,
                &["    pub destructive: bool,"],
                &[
                    "    destructive: bool,",
                    "    pub fn destructive(action: &str) {}",
                ],
            ),
        ],
        allows: SETTERS,
    }
    .run();
}

/// X-DELTA-STRUCT-KIT-13: `Action.targets` was `pub` after `destructive` became private, so a
/// destructive action could be emptied after its constructor guaranteed it a target (`a.targets =
/// vec![]`, `.clear()`, `.retain(..)`), and the confirm showed "this destroys something" with nothing
/// named. The field is private to `out` and read through `Action::targets()`; no file declares it
/// public again.
#[test]
fn x_delta_struct_kit_13_no_action_declares_its_targets_public() {
    Gate {
        name: "Action.targets public",
        roots: &[Root {
            dir: "iso/crates/azctl/src",
            min_files: 100,
        }],
        needles: vec![Needle::text(
            PUBLIC_TARGETS,
            &["    pub targets: Vec<Target>,"],
            &[
                "    targets: Vec<Target>,",
                "    pub targets: Vec<String>,",
                "    pub fn targets(&self) -> &[Target] {",
            ],
        )],
        allows: &[],
    }
    .run();
}
