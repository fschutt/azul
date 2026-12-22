//! The views of every table an operator needs (iso/docs/REVIEW-AZCTL-2026-10.md "Coverage"): their
//! documents read from the fixtures the fake azctl answers with, the pages that fetch them, the
//! placement warning, the plans of the failover switch and the renewal job. No azul types.

use crate::actions;
use crate::model::{
    parse, placement_warnings, BlockPlacement, BlockStatus, Body, NodeStatus, Parsed, PlacementDoc,
    SlotPlace, StatusDoc,
};
use crate::pages::{Filters, Page};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../fixtures/", $name))
    };
}

fn body(text: &str) -> Body {
    match parse(text, Some(0)) {
        Parsed::Doc(d) => d.body,
        other => panic!("not a document: {other:?}"),
    }
}

#[test]
fn every_coverage_document_reads_into_its_own_view() {
    let _words = crate::l10n::in_english();
    match body(fixture!("audit.json")) {
        Body::Audit(a) => {
            assert_eq!(a.entries.len(), 3);
            assert_eq!(a.entries[1].action, "drives-ban");
            assert!(!a.truncated);
        }
        other => panic!("{other:?}"),
    }
    match body(fixture!("drives-bans.json")) {
        Body::Bans(b) => {
            assert!(b.bans[0].locked);
            assert_eq!(b.bans[1].hours_left, Some(28));
        }
        other => panic!("{other:?}"),
    }
    match body(fixture!("payments-cash-list.json")) {
        Body::CashList(c) => {
            assert_eq!((c.waiting.len(), c.expired.len()), (1, 1));
            assert_eq!(c.waiting_cents, 1188);
        }
        other => panic!("{other:?}"),
    }
    match body(fixture!("voucher-list.json")) {
        Body::Vouchers(v) => {
            assert_eq!(v.vouchers.len(), 2);
            assert_eq!(v.summary.redeemed, 1);
        }
        other => panic!("{other:?}"),
    }
    match body(fixture!("cert-status.json")) {
        Body::CertStatus(c) => {
            assert_eq!(c.blocks[0].days_left, Some(56));
            assert!(c.failover.as_ref().is_some_and(|f| f.blocks[0].due));
            assert!(c.schedule.as_ref().is_some_and(|s| !s.installed));
        }
        other => panic!("{other:?}"),
    }
    match body(fixture!("dns-failover-status.json")) {
        Body::Failover(f) => {
            assert!(!f.on);
            assert_eq!((f.records_wanted, f.records_present), (3, Some(2)));
            assert!(f.dns_token);
        }
        other => panic!("{other:?}"),
    }
    match body(fixture!("node-config.json")) {
        Body::NodeConfig(k) => {
            assert_eq!(k.knobs.len(), 3);
            assert_eq!(k.knobs[2].value, None);
            assert_eq!(k.knobs[2].sealed_bytes, Some(64));
        }
        other => panic!("{other:?}"),
    }
    match body(fixture!("bucket-list.json")) {
        Body::Buckets(b) => {
            assert!(b.buckets[1].canary);
            assert_eq!(b.buckets[1].lockdown_until, Some(1_759_990_000));
            // a bucket move whose sweep is pending: its row shows it with a Finish move button
            assert_eq!(b.sweeps_pending, vec!["d-7f3a".to_string()]);
            assert!(b.sweep_pending("d-7f3a") && !b.sweep_pending("d-devtest"));
            assert_eq!(
                crate::actions::bucket_sweep("d-7f3a").args,
                vec![
                    "bucket".to_string(),
                    "sweep".to_string(),
                    "d-7f3a".to_string()
                ]
            );
        }
        other => panic!("{other:?}"),
    }
    match body(fixture!("node-logs.json")) {
        Body::NodeLogs(n) => {
            assert_eq!(n.node, "n1");
            assert_eq!(n.lines.len(), 3);
            assert_eq!(n.lines[2].src, "s3d");
        }
        other => panic!("{other:?}"),
    }
    match body(fixture!("node-logs-boot.json")) {
        Body::NodeLogs(n) => {
            assert_eq!(n.boots.len(), 2);
            assert_eq!(n.boots[1].dropped, 12);
        }
        other => panic!("{other:?}"),
    }
    match body(fixture!("block-placement.json")) {
        Body::Placement(p) => {
            assert_eq!(p.blocks[0].slots[2].datacenter.as_deref(), Some("DC-B-3"));
            assert_eq!(p.blocks[0].block, "b1");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_existing_views_carry_their_new_fields() {
    let _words = crate::l10n::in_english();
    match body(fixture!("incident-drive.json")) {
        Body::IncidentDrive(d) => {
            assert_eq!(d.claims.as_ref().map(|c| (c.used, c.max)), Some((2, 3)));
            assert_eq!(d.recovery_keys.count, 2);
            assert!(d.recovery_keys.legacy);
        }
        other => panic!("{other:?}"),
    }
    match body(fixture!("secrets-status.json")) {
        Body::SecretsStatus(s) => {
            assert_eq!(s.node_tokens.len(), 3);
            assert_eq!(s.node_tokens[1].days_left, Some(2));
        }
        other => panic!("{other:?}"),
    }
    match body(fixture!("connections.json")) {
        Body::Connections(c) => assert_eq!(c.pool[1].slots, 0),
        other => panic!("{other:?}"),
    }
    match body(fixture!("capacity.json")) {
        Body::Capacity(c) => assert_eq!(c.cold[0].pending, 2),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_run_that_stopped_halfway_shows_what_it_did_and_how_to_finish() {
    let _words = crate::l10n::in_english();
    let text = r#"{"contract":1,"command":"node provision","env":"dev","at":1,"error":{"kind":"unreachable","message":"stopped halfway; ...","completed":["registered node n5"],"next":"azctl node move n5 2345 --yes"}}"#;
    match parse(text, Some(1)) {
        Parsed::Error(f) => {
            assert_eq!(f.completed, vec!["registered node n5".to_string()]);
            assert_eq!(f.next.as_deref(), Some("azctl node move n5 2345 --yes"));
        }
        other => panic!("{other:?}"),
    }
}

fn block(name: &str, k: u32, m: u32, nodes: &[&str]) -> BlockStatus {
    BlockStatus {
        name: name.into(),
        k,
        m,
        nodes: nodes
            .iter()
            .map(|n| NodeStatus {
                name: (*n).into(),
                ..NodeStatus::default()
            })
            .collect(),
        ..BlockStatus::default()
    }
}

fn placed(name: &str, nodes: &[(&str, &str)]) -> BlockPlacement {
    BlockPlacement {
        block: name.into(),
        slots: nodes
            .iter()
            .zip(0..)
            .map(|((n, dc), slot)| SlotPlace {
                slot,
                node: Some((*n).into()),
                datacenter: Some((*dc).into()),
                ..SlotPlace::default()
            })
            .collect(),
        ..BlockPlacement::default()
    }
}

#[test]
fn a_block_that_cannot_lose_a_datacenter_is_warned_about() {
    let _words = crate::l10n::in_english();
    let status = match body(fixture!("status.json")) {
        Body::Status(s) => s,
        other => panic!("{other:?}"),
    };
    let placement = match body(fixture!("block-placement.json")) {
        Body::Placement(p) => p,
        other => panic!("{other:?}"),
    };
    let w = placement_warnings(&status, &placement);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].contains("b1") && w[0].contains("DC-A-8") && w[0].contains("2 of its 3"),
        "{w:?}"
    );
    // the production layout: 4+2 over three datacenters, two pieces each: it survives one loss
    let prod = StatusDoc {
        blocks: vec![block("b2", 4, 2, &["n1", "n2", "n3", "n4", "n5", "n6"])],
        ..StatusDoc::default()
    };
    let spread = PlacementDoc {
        blocks: vec![placed(
            "b2",
            &[
                ("n1", "DC-A-8"),
                ("n2", "DC-A-8"),
                ("n3", "DC-B-3"),
                ("n4", "DC-B-3"),
                ("n5", "DC-C-2"),
                ("n6", "DC-C-2"),
            ],
        )],
    };
    assert!(placement_warnings(&prod, &spread).is_empty());
    let three_in_one = PlacementDoc {
        blocks: vec![placed(
            "b2",
            &[
                ("n1", "DC-A-8"),
                ("n2", "DC-A-8"),
                ("n3", "DC-A-8"),
                ("n4", "DC-B-3"),
                ("n5", "DC-C-2"),
                ("n6", "DC-C-2"),
            ],
        )],
    };
    let w = placement_warnings(&prod, &three_in_one);
    assert!(w.len() == 1 && w[0].contains("3 of its 6"), "{w:?}");
    let unknown = PlacementDoc {
        blocks: vec![placed("b2", &[("n1", ""), ("n2", "DC-A-8")])],
    };
    let w = placement_warnings(&prod, &unknown);
    assert!(w.iter().any(|x| x.contains("not known")), "{w:?}");
    let none = PlacementDoc::default();
    let w = placement_warnings(&prod, &none);
    assert!(
        w.iter()
            .any(|x| x.contains("b2") && x.contains("not known")),
        "{w:?}"
    );
}

fn has(fetches: &[crate::pages::Fetch], key: &str, args: &[&str]) -> bool {
    fetches
        .iter()
        .any(|f| f.key == key && f.args == args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
}

#[test]
fn the_pages_fetch_the_new_views() {
    let _words = crate::l10n::in_english();
    let f = Filters::default();
    assert!(has(
        &Page::Keys.fetches(&f),
        "cert-status",
        &["cert", "status"]
    ));
    assert!(has(
        &Page::Network.fetches(&f),
        "failover",
        &["dns", "failover", "status"]
    ));
    assert!(has(
        &Page::Settings.fetches(&f),
        "node-config",
        &["node-config"]
    ));
    assert!(has(
        &Page::Capacity.fetches(&f),
        "buckets",
        &["bucket", "list"]
    ));
    assert!(has(
        &Page::Overview.fetches(&f),
        "placement",
        &["block", "placement"]
    ));
    assert!(has(
        &Page::Logs.fetches(&f),
        "audit",
        &["audit", "--days", "30"]
    ));
    assert!(!Page::Logs.fetches(&f).iter().any(|x| x.key == "node-logs"));
    let one = Filters {
        logs_node: "n1".into(),
        ..Filters::default()
    };
    assert!(has(
        &Page::Logs.fetches(&one),
        "node-logs",
        &["node", "logs", "n1"]
    ));
    assert!(has(
        &Page::Logs.fetches(&one),
        "node-boots",
        &["node", "logs", "n1", "--boot"]
    ));
    let tab = |n: usize| Filters {
        customers_tab: n,
        ..Filters::default()
    };
    assert!(has(
        &Page::Customers.fetches(&tab(5)),
        "cash-list",
        &["payments", "cash", "list"]
    ));
    assert!(has(
        &Page::Customers.fetches(&tab(6)),
        "vouchers",
        &["voucher", "list"]
    ));
    assert!(has(
        &Page::Customers.fetches(&tab(7)),
        "bans",
        &["drives", "bans"]
    ));
    assert_eq!(crate::pages::CUSTOMER_SECTIONS[6].name, "vouchers");
    assert_eq!(crate::pages::CUSTOMER_SECTIONS[7].name, "bans");
}

#[test]
fn the_failover_switch_and_the_renewal_job_are_planned_before_they_run() {
    let _words = crate::l10n::in_english();
    let on = actions::failover(true);
    assert_eq!(on.plan_args(), ["dns", "failover", "enable", "--dry-run"]);
    assert_eq!(on.run_args(), ["dns", "failover", "enable", "--yes"]);
    assert_eq!(on.label(), "dns failover enable");
    let off = actions::failover(false);
    assert_eq!(off.plan_args(), ["dns", "failover", "disable", "--dry-run"]);
    let job = actions::cert_schedule();
    assert_eq!(job.plan_args(), ["cert", "schedule", "--dry-run"]);
    assert_eq!(job.label(), "cert schedule");
}
