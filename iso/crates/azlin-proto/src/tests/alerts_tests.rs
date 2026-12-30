//! The alert rules on fixture facts, the dedup, mute and rate-limit planning, and the text table.

use super::*;
use crate::control::Count;
use crate::creds::{epoch_of, epoch_window};
use crate::keys::Seed;
use crate::nodesig::{BootReport, NodeSignKey, NodeSigned, Refused, VerifiedBoot};
use crate::units::{Secs, UnixSecs};

const NOW: i64 = 1_791_590_400;
const MIN: i64 = 60;
const HOUR: i64 = 3600;
const DAY: i64 = 86_400;

/// Strings of the fixtures that must never reach a notice: node and block names, boot ids and
/// releases. An address and a token have no field in `Facts` to be planted in: they are planted in the
/// ROWS the watcher reads and checked there (watcher_rows_tests `p2_ts3_..`, REVIEW28 P2-TS3).
const CANARIES: [&str; 4] = [
    "secret-host",
    "bucket-canary",
    "boot-canary",
    "v1.0.0-canary",
];

/// A boot's `upgrade` text, built with the type that owns it (REVIEW28 P2-9: a renamed prefix breaks
/// these fixtures and the reader together, not silently both sides).
fn mark(m: UpgradeMark) -> Option<String> {
    Some(m.to_string())
}

fn node(id: i64, block: i64) -> NodeFacts {
    NodeFacts {
        id,
        block_id: block,
        name: format!("secret-host-{id}.example.com"),
        created_at: UnixSecs::new(NOW - 30 * DAY),
        reported_at: Some(NOW - 10),
        ready: true,
        missing_pieces: Count::Known(0),
        token_until: Some(NOW + 20 * DAY),
        boot: Some(BootFacts {
            boot_id: format!("boot-canary-{id}"),
            started_at: NOW - DAY,
            updated_at: NOW - 30,
            phase: "serving".into(),
            release: "v1.0.0-canary".into(),
            upgrade: mark(UpgradeMark::Promoted("v1.0.0-canary".into())),
            clock_ok: true,
            dropped: 0,
        }),
        ..Default::default()
    }
}

fn block(id: i64, k: u32, m: u32) -> BlockFacts {
    let cur = epoch_of(NOW);
    BlockFacts {
        id,
        name: format!("bucket-canary-{id}"),
        k,
        m,
        cert_not_after: Some(NOW + 60 * DAY),
        sealed_epochs: vec![cur, cur + 1],
        survives_dc_loss: Some(true),
        ..Default::default()
    }
}

/// One healthy block `1` of `k`+`m` with nodes 1..=k+m, and a healthy control plane.
fn healthy(k: u32, m: u32) -> Facts {
    Facts {
        now: NOW,
        down_secs: crate::units::Secs::new(120),
        blocks: vec![block(1, k, m)],
        nodes: (1..=(k + m) as i64).map(|i| node(i, 1)).collect(),
        service: ServiceFacts {
            server_errors: Some(0),
            token_server_tick_at: Some(NOW - 600),
            token_server_token_until: Some(NOW + 60 * DAY),
            watcher_token_until: Some(NOW + 60 * DAY),
            canary_at: Some(NOW - 600),
            canary_failed_at: None,
            capacity: None,
            ct_unknown: Some(0),
            open_reversals: Some(0),
            late_payments: Some(0),
            late_oldest: None,
            late_newest: None,
            late_newer: false,
            turso_export_at: Some(NOW - 3 * HOUR),
            operator_credential_at: None,
            restore_unreported_at: None,
            daily_report_at: None,
            token_probe: None,
            token_unreachable_since: None,
        },
    }
}

/// `f` `secs` later, every node and the token server still reporting as before and every token
/// and certificate renewed as often (only the sealed epochs stay as they are).
fn later(f: &Facts, secs: i64) -> Facts {
    let shift = |t: Option<i64>| t.map(|t| t + secs);
    let mut g = f.clone();
    g.now += secs;
    for n in g.nodes.iter_mut() {
        n.reported_at = shift(n.reported_at);
        n.token_until = shift(n.token_until);
        n.own_cert_until = shift(n.own_cert_until);
        if let Some(b) = n.boot.as_mut() {
            b.updated_at += secs;
        }
    }
    for b in g.blocks.iter_mut() {
        b.cert_not_after = shift(b.cert_not_after);
    }
    let s = &mut g.service;
    s.token_server_tick_at = shift(s.token_server_tick_at);
    s.token_server_token_until = shift(s.token_server_token_until);
    s.watcher_token_until = shift(s.watcher_token_until);
    // a healthy canary keeps finishing rounds while the clock moves, and so does the export
    s.canary_at = shift(s.canary_at);
    s.turso_export_at = shift(s.turso_export_at);
    g
}

fn keys(f: &Facts) -> Vec<String> {
    let mut k: Vec<String> = evaluate(f).iter().map(Alert::key).collect();
    k.sort();
    k
}

fn strings(v: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = v.iter().map(|s| s.to_string()).collect();
    v.sort();
    v
}

fn row(id: i64, a: &Alert, opened: i64) -> PageRow {
    PageRow {
        id,
        key: a.key(),
        class: PageClass::Known(a.class),
        node: a.node,
        block: a.block,
        opened_at: opened,
        ..Default::default()
    }
}

// ---- the text table ----------------------------------------------------------------------------

#[test]
fn every_class_has_one_entry_in_the_text_table_in_the_enums_order() {
    assert_eq!(RULES.len(), Class::ALL.len());
    for (i, c) in Class::ALL.iter().enumerate() {
        assert_eq!(RULES[i].class, *c, "entry {i}");
        assert_eq!(c.rule().class, *c);
        assert_eq!(*c as usize, i);
        assert_eq!(Class::from_id(c.id()), Some(*c));
    }
    let mut ids: Vec<&str> = RULES.iter().map(|r| r.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), RULES.len(), "ids are unique");
    assert_eq!(Class::from_id("no-such-class"), None);
}

/// TESTREVIEW27 alerts_tests.rs:133: `Class::ALL` is every variant, in the enum's order. The
/// test above loops over the hand-kept list, so a variant missing from it would use the text
/// table's fallback unnoticed. Here a match without a wildcard names every variant: a new one
/// does not compile until it is listed, and then the lists differ until `ALL` has it.
#[test]
fn class_all_is_exhaustive() {
    macro_rules! every {
        ($($v:ident),* $(,)?) => {{
            #[allow(dead_code)]
            fn exhaustive(c: Class) {
                match c {
                    $(Class::$v => {})*
                }
            }
            [$(Class::$v),*]
        }};
    }
    let every = every![
        BlockDown,
        BlockSecondFault,
        NodeDown,
        UpgradeStuck,
        UpgradeRolledBack,
        CrashLoopRollback,
        BootStuck,
        TimeSync,
        Firewall,
        DnsFallback,
        DnsStale,
        CertExpiring,
        CertExpired,
        NodeCertExpiring,
        CertRenewalFailing,
        DcLoss,
        RepairStuck,
        ChunksLost,
        PgAtRisk,
        MapRefused,
        DiskFailed,
        DiskAttention,
        DisksServerWide,
        MetaCorrupt,
        OffsiteLag,
        OffsiteMissing,
        OffsiteGap,
        ControlStale,
        TokenServerErrors,
        TokenServerStalled,
        NodeTokenEnding,
        TokenServerTokenEnding,
        WatcherTokenEnding,
        SecretsEnding,
        LogsDropped,
        CapacityGrowth,
        TierFill,
        TierClosed,
        PaymentReversal,
        Test,
        More,
        DailyReport,
        CanaryFailed,
        CanaryStalled,
        CertUnknown,
        BackupStale,
        TlsPin,
        MetaDiskFull,
        OperatorCredential,
        MoveSweepPending,
        MoveFrozen,
        DisksMissing,
        S3Errors,
        S3Latency,
        EndpointUnreachable,
        TokenServerUnreachable,
        OffsiteUnreadable,
        OffsitePurgeBurst,
        LatePayment,
        SchemaBehind,
        OffsiteSnapshotStale,
        RestoreAltered,
        RestoreUnreported,
        MemoryUnread,
        OperatorOrders,
    ];
    assert_eq!(
        every.len(),
        Class::ALL.len(),
        "a variant is missing from Class::ALL"
    );
    assert_eq!(&every[..], &Class::ALL[..], "in the enum's order");
    for (i, c) in every.iter().enumerate() {
        assert_eq!(*c as usize, i, "{c:?}");
    }
}

#[test]
fn the_texts_are_plain_ascii_with_no_other_placeholder_than_the_ids() {
    for r in RULES.iter() {
        for (what, t) in [
            ("title", r.title),
            ("cleared", r.cleared),
            ("todo", r.todo),
            ("when", r.when),
        ] {
            assert!(t.is_ascii(), "{} {what}: {t}", r.id);
            let rest = t.replace("{node}", "").replace("{block}", "");
            assert!(
                !rest.contains('{') && !rest.contains('}'),
                "{} {what}: {t}",
                r.id
            );
        }
        assert!(!r.title.is_empty() && !r.todo.is_empty(), "{}", r.id);
        // a page that resolves says so; an event, a test or a summary ends without a notice
        assert_eq!(r.cleared.is_empty(), r.event, "{}", r.id);
        match r.subject {
            SubjectKind::Node => assert!(r.title.contains("{node}"), "{}", r.id),
            SubjectKind::Block => assert!(
                r.title.contains("{block}") && !r.title.contains("{node}"),
                "{}",
                r.id
            ),
            SubjectKind::None => assert!(!r.title.contains('{'), "{}", r.id),
        }
    }
}

#[test]
fn a_notice_is_the_table_text_with_only_the_ids_put_in() {
    for c in Class::ALL {
        let r = c.rule();
        let title = r.title.replace("{node}", "7").replace("{block}", "2");
        assert_eq!(
            render(c, Some(7), Some(2), false),
            format!("Azlin {}: {title}. Open AzCtl.", r.severity.as_str())
        );
        if !r.cleared.is_empty() {
            let cleared = r.cleared.replace("{node}", "7").replace("{block}", "2");
            assert_eq!(
                render(c, Some(7), Some(2), true),
                format!("Azlin resolved: {cleared}.")
            );
        }
    }
    assert_eq!(
        render(Class::NodeDown, Some(7), Some(2), false),
        "Azlin warning: node 7 (block 2) stopped reporting. Open AzCtl."
    );
    assert_eq!(Alert::of_node(Class::NodeDown, 7, 2).key(), "node-down:n7");
    assert_eq!(Alert::of_block(Class::BlockDown, 2).key(), "block-down:b2");
    assert_eq!(
        Alert::plain(Class::TokenServerErrors).key(),
        "token-server-errors"
    );
}

/// Every rule fires: two blocks and a control plane with something wrong everywhere.
fn everything_wrong() -> Facts {
    let mut f = healthy(2, 1);
    // block 1: nodes 1 and 2 silent for half an hour, node 3 with every node-side problem
    f.nodes[0].reported_at = Some(NOW - 1800);
    f.nodes[1].reported_at = Some(NOW - 1800);
    f.blocks[0].cert_not_after = Some(NOW + 3 * DAY);
    let n3 = &mut f.nodes[2];
    n3.conditions = NodeConditions {
        dns_stale_since: Some(NOW - HOUR),
        dns_fallback_since: Some(NOW - HOUR),
        firewall_failed_since: Some(NOW - HOUR),
        time_sync_failed_since: Some(NOW - 2 * HOUR),
        control_at: Some(NOW - 2 * HOUR),
        dc_away_since: None,
        dc_down_ago: None,
        memory_unread_since: Some(NOW - HOUR),
    };
    n3.failed_disks = 1;
    n3.missing_pieces = Count::Known(5);
    n3.repair_progress_at = Some(NOW - 3 * HOUR);
    n3.token_until = Some(NOW + DAY);
    n3.piece_lost_at = Some(NOW - HOUR);
    n3.events_dropped_at = Some(NOW - 60);
    n3.own_cert_until = Some(NOW + 5 * DAY);
    n3.cert_renewal_failing = true;
    if let Some(b) = n3.boot.as_mut() {
        b.upgrade = mark(UpgradeMark::Rollback("v2.0.0-canary".into()));
    }
    // block 2: an update that hangs, a crash loop, a boot that stopped half way, an expired
    // certificate, every node in one datacenter, no sealed secret
    let mut b2 = block(2, 2, 1);
    b2.cert_not_after = Some(NOW - DAY);
    b2.survives_dc_loss = Some(false);
    b2.sealed_epochs = Vec::new();
    f.blocks.push(b2);
    let mut n4 = node(4, 2);
    if let Some(b) = n4.boot.as_mut() {
        b.upgrade = mark(UpgradeMark::Pending("v2.0.0-canary".into()));
        b.phase = "s3d-started".into();
        b.started_at = NOW - HOUR;
    }
    let mut n5 = node(5, 2);
    n5.crash_rollback_at = Some(NOW - HOUR);
    let mut n6 = node(6, 2);
    if let Some(b) = n6.boot.as_mut() {
        b.upgrade = None;
        b.phase = "net".into();
        b.started_at = NOW - HOUR;
    }
    f.nodes.extend([n4, n5, n6]);
    f.service = ServiceFacts {
        server_errors: Some(3),
        token_server_tick_at: Some(NOW - 5 * HOUR),
        token_server_token_until: Some(NOW + 3 * DAY),
        watcher_token_until: Some(NOW + 3 * DAY),
        canary_at: Some(NOW - 5 * HOUR),
        canary_failed_at: Some(NOW - 5 * HOUR),
        capacity: None,
        ct_unknown: Some(0),
        open_reversals: Some(0),
        late_payments: Some(0),
        late_oldest: None,
        late_newest: None,
        late_newer: false,
        turso_export_at: Some(NOW - 2 * DAY),
        operator_credential_at: Some(NOW - 600),
        restore_unreported_at: None,
        daily_report_at: None,
        token_probe: None,
        token_unreachable_since: None,
    };
    f
}

#[test]
fn every_rule_fires_on_its_fixture_and_covered_alerts_stay_quiet() {
    assert_eq!(
        keys(&everything_wrong()),
        strings(&[
            "block-down:b1",
            "cert-expiring:b1",
            "cert-renewal-failing:n3",
            "node-cert-expiring:n3",
            "chunks-lost:n3",
            "control-stale:n3",
            "disk-failed:n3",
            "dns-fallback:n3",
            "dns-stale:n3",
            "firewall:n3",
            "logs-dropped:n3",
            "memory-unread:n3",
            "node-token-ending:n3",
            "repair-stuck:n3",
            "time-sync:n3",
            "upgrade-rolled-back:n3",
            "upgrade-stuck:n4",
            "crash-loop-rollback:n5",
            "boot-stuck:n6",
            "cert-expired:b2",
            "dc-loss:b2",
            "secrets-ending:b2",
            "backup-stale",
            "operator-credential",
            "canary-failed",
            "canary-stalled",
            "token-server-errors",
            "token-server-stalled",
            "token-server-token-ending",
            "watcher-token-ending",
        ])
    );
}

#[test]
fn no_name_address_release_or_boot_id_of_the_fixture_reaches_a_notice() {
    let f = everything_wrong();
    let alerts = evaluate(&f);
    assert!(alerts.len() >= 20, "{alerts:?}");
    for a in &alerts {
        for resolved in [false, true] {
            let n = Notice {
                page: Some(1),
                key: a.key(),
                class: a.class,
                node: a.node,
                block: a.block,
                resolved,
                text: render(a.class, a.node, a.block, resolved),
                foreign: None,
            };
            let all = format!(
                "{} {} {} {:?}",
                n.text,
                discord_body(&n),
                webhook_body(&n),
                mail(&n)
            );
            for c in CANARIES {
                assert!(!all.contains(c), "{c} in {all}");
            }
        }
    }
    // what a run sends is exactly the table's text with the ids
    let rows: Vec<PageRow> = alerts
        .iter()
        .enumerate()
        .map(|(i, a)| row(i as i64 + 1, a, NOW))
        .collect();
    let due = due_notices(&rows, &[], NOW, None);
    assert!(!due.notices.is_empty());
    for n in &due.notices {
        assert_eq!(n.text, render(n.class, n.node, n.block, n.resolved));
        assert!(n.text.starts_with("Azlin "), "{}", n.text);
    }
}

// ---- the rules -----------------------------------------------------------------------------------

/// A server with placed storage spreads every chunk's 6 shards over its disks: two dead disks
/// leave 4 of 6, which the placement-group rules judge (a page only after an hour at 4 of 6).
/// The block's stripe rules, which count a failed disk as a failed piece of the block, must not
/// page for it. Each dead disk still opens its own disk-failed alert.
#[test]
fn two_dead_disks_of_a_server_with_placed_storage_do_not_page_as_a_block() {
    let mut f = healthy(1, 0);
    f.nodes.truncate(1);
    f.nodes[0].failed_disks = 2;
    f.nodes[0].placed_storage = true;
    assert_eq!(keys(&f), strings(&["disk-failed:n1"]));
    f.nodes[0].placed_storage = false;
    assert!(keys(&f).contains(&"block-second-fault:b1".to_string()));
}

/// CHAOSSTORE28 dc-down-substitutes: a datacenter dark past the 5 minutes, its writes going
/// around it, opened no `dc-loss` (the rule read the slots' datacenters alone, which do not
/// change when one goes dark). A reporting node that goes around one opens it, it closes when
/// the datacenter answers again, and a silent node's last word opens nothing.
#[test]
fn chaosstore28_a_datacenter_away_opens_dc_loss_while_a_node_reports_it() {
    let mut f = healthy(2, 1);
    assert!(!keys(&f).contains(&"dc-loss:b1".to_string()));
    f.nodes[0].conditions.dc_away_since = Some(NOW - 400);
    assert!(
        keys(&f).contains(&"dc-loss:b1".to_string()),
        "{:?}",
        keys(&f)
    );
    f.nodes[0].conditions.dc_away_since = None;
    assert!(
        !keys(&f).contains(&"dc-loss:b1".to_string()),
        "it stays after the return"
    );
    f.nodes[0].conditions.dc_away_since = Some(NOW - 4000);
    f.nodes[0].reported_at = Some(NOW - 3600);
    assert!(
        !keys(&f).contains(&"dc-loss:b1".to_string()),
        "a silent node's old conditions opened it"
    );
}

/// TESTROUND29 T14 (dc-down-substitutes): `dc-loss` is the outage's one page. A node that goes around a
/// datacenter (writes wait 5 minutes, then use substitutes) opened `s3-errors` (critical) besides it,
/// from the 503s of the wait.
#[test]
fn testround29_s3_alerts_leave_a_datacenter_that_is_away_to_dc_loss() {
    let mut f = healthy(2, 1);
    f.blocks[0].s3 = Some(S3Window {
        requests: 1_000,
        errors: 100,
        p99_min_ms: 9_000,
        samples: 3,
    });
    assert_eq!(
        keys(&f),
        strings(&["s3-errors:b1", "s3-latency:b1"]),
        "no datacenter away: what the customers meet pages"
    );
    f.nodes[0].conditions.dc_away_since = Some(NOW - 400);
    assert_eq!(
        keys(&f),
        strings(&["dc-loss:b1"]),
        "one page for the outage"
    );
}

/// TESTROUND29 T14: the S3 alerts also stand back from the moment a node counts a datacenter down (the
/// writes wait, `dc-loss` is not open yet), and for the cover after it answered again; the node reports
/// a span, and the watcher adds the heartbeat's age on the database's clock, so the node's own clock
/// decides nothing (REVIEW28 P2-7). A node that stopped reporting holds nothing back.
#[test]
fn testround29_a_datacenter_counted_down_covers_the_s3_alerts_until_the_cover_ends() {
    let both = strings(&["s3-errors:b1", "s3-latency:b1"]);
    let failing = || {
        let mut f = healthy(2, 1);
        f.blocks[0].s3 = Some(S3Window {
            requests: 1_000,
            errors: 100,
            p99_min_ms: 9_000,
            samples: 3,
        });
        f
    };
    let ago = |s: u64| Some(Secs::new(s));
    let mut f = failing();
    f.nodes[0].conditions.dc_down_ago = ago(30);
    assert!(
        keys(&f).is_empty(),
        "counted down, its writes still wait: {:?}",
        keys(&f)
    );
    f.nodes[0].conditions.dc_down_ago = ago(10 * 60);
    assert!(
        keys(&f).is_empty(),
        "answers again, the window still holds its errors"
    );
    f.nodes[0].conditions.dc_down_ago = ago(DC_COVER_SECS.get());
    assert_eq!(
        keys(&f),
        both,
        "the cover is over: failures now are another cause"
    );
    // the report's age counts: a span of 1100 s at the report is covered when the report was heard
    // 5 s ago, and over the 1200 s of the cover when it was heard 110 s ago
    f.nodes[0].conditions.dc_down_ago = ago(DC_COVER_SECS.get() - 100);
    f.nodes[0].heard_age = Some(Secs::new(5));
    assert!(keys(&f).is_empty(), "{:?}", keys(&f));
    f.nodes[0].heard_age = Some(Secs::new(110));
    assert_eq!(keys(&f), both, "1100 s and a report heard 110 s ago");
    // the node's own clock does not matter: a stamp hours old, heard 5 s ago, is covered
    let mut g = failing();
    g.nodes[0].conditions.dc_down_ago = ago(30);
    g.nodes[0].reported_at = Some(NOW - 3 * HOUR);
    g.nodes[0].heard_age = Some(Secs::new(5));
    assert!(keys(&g).is_empty(), "{:?}", keys(&g));
    // a node that stopped reporting holds nothing back
    let mut h = failing();
    h.nodes[0].conditions.dc_down_ago = ago(30);
    h.nodes[0].reported_at = Some(NOW - HOUR);
    assert!(
        keys(&h).contains(&"s3-errors:b1".to_string()),
        "a silent node's last word holds nothing back: {:?}",
        keys(&h)
    );
}

/// REVIEW28 P2-2 step 2 (with the cover): the cover makes `dc-loss` the outage's only customer-visible
/// page, and it had a dedup of 7 days, so the second datacenter outage within a week opened a page and
/// sent nothing. The dedup is hours now.
#[test]
fn p2_2_a_second_datacenter_outage_within_a_week_is_noticed() {
    let a = Alert::of_block(Class::DcLoss, 1);
    let first = PageRow {
        delivered_at: Some(NOW - 3 * DAY),
        resolved_at: Some(NOW - 3 * DAY + 2 * HOUR),
        resolved_sent_at: Some(NOW - 3 * DAY + 2 * HOUR),
        ..row(1, &a, NOW - 3 * DAY)
    };
    let due = due_notices(&[first.clone(), row(2, &a, NOW)], &[], NOW, None);
    assert_eq!(due.notices.len(), 1, "{:?}", due.notices);
    // a flap within the hours stays one notice
    let flap = PageRow {
        delivered_at: Some(NOW - HOUR),
        resolved_at: Some(NOW - 30 * MIN),
        resolved_sent_at: Some(NOW - 30 * MIN),
        ..row(1, &a, NOW - HOUR)
    };
    let due = due_notices(&[flap, row(2, &a, NOW)], &[], NOW, None);
    assert!(due.notices.is_empty(), "{:?}", due.notices);
    assert_eq!(Class::DcLoss.rule().dedup_secs, Secs::hours(6));
}

#[test]
fn a_healthy_fleet_has_no_alert() {
    assert!(keys(&healthy(2, 1)).is_empty());
    assert!(keys(&healthy(4, 2)).is_empty());
}

#[test]
fn one_node_down_is_a_warning_after_ten_minutes_and_never_a_critical_page() {
    let mut f = healthy(2, 1);
    f.nodes[1].reported_at = Some(NOW - 5 * MIN);
    assert!(keys(&f).is_empty(), "five minutes: a reboot explains it");
    f.nodes[1].reported_at = Some(NOW - 11 * MIN);
    let alerts = evaluate(&f);
    assert_eq!(alerts, vec![Alert::of_node(Class::NodeDown, 2, 1)]);
    assert_eq!(alerts[0].severity(), Severity::Warning);
}

#[test]
fn two_nodes_down_in_a_two_plus_one_block_page_the_block_and_cover_the_nodes() {
    let mut f = healthy(2, 1);
    f.nodes[0].reported_at = Some(NOW - HOUR);
    f.nodes[1].reported_at = Some(NOW - HOUR);
    assert_eq!(keys(&f), strings(&["block-down:b1"]));
    let mut g = healthy(4, 2);
    g.nodes[0].reported_at = Some(NOW - 5 * MIN);
    g.nodes[1].reported_at = Some(NOW - 5 * MIN);
    assert_eq!(keys(&g), strings(&["block-second-fault:b1"]));
}

#[test]
fn a_node_that_never_reported_is_down_only_an_hour_after_it_was_registered() {
    let mut f = healthy(2, 1);
    f.nodes[2].reported_at = None;
    f.nodes[2].created_at = UnixSecs::new(NOW - 10 * MIN);
    // the block rules count it down at once (one failure: nothing), node-down waits
    assert!(keys(&f).is_empty());
    f.nodes[2].created_at = UnixSecs::new(NOW - 2 * HOUR);
    assert_eq!(keys(&f), strings(&["node-down:n3"]));
}

/// REVIEW28 P2-1 (a): stage 0 is one server in a 1+0 block. Its heartbeat going stale, or a heartbeat
/// that says it is not ready (a drain for an upgrade), is a block that cannot serve. The pager read
/// `block_class(1, 0, 0)`, whose `m.max(1)` counted the only server as one tolerated failure: the
/// first notice was `node-down` ten minutes later, and none at all for a server that reports but is
/// not ready. `status.json` said "cannot serve" for the same facts.
#[test]
fn p2_1_the_only_server_of_a_one_plus_zero_block_pages_block_down_when_silent_or_not_ready() {
    let mut f = healthy(1, 0);
    assert!(keys(&f).is_empty());
    f.nodes[0].reported_at = Some(NOW - 3 * MIN);
    assert_eq!(keys(&f), strings(&["block-down:b1"]));
    assert_eq!(evaluate(&f)[0].severity(), Severity::Critical);
    f.nodes[0].reported_at = Some(NOW - 11 * MIN);
    assert_eq!(
        keys(&f),
        strings(&["block-down:b1"]),
        "node-down is covered"
    );
    let mut g = healthy(1, 0);
    g.nodes[0].ready = false;
    assert_eq!(keys(&g), strings(&["block-down:b1"]));
    // its address is dark too: still one notice
    g.blocks[0].unreachable_since = Some(NOW - 10 * MIN);
    assert_eq!(keys(&g), strings(&["block-down:b1"]));
}

/// REVIEW28 P2-1 (b): a 1+0 block that further servers joined past its layout (every cluster is one)
/// loses as many servers as the map's rule lets it: none of one or two, one of three to five, two
/// from six. The pager and the status page read the same margin.
#[test]
fn p2_1_a_one_plus_zero_block_with_cluster_servers_loses_as_many_as_the_code_allows() {
    let cluster = |n: i64| {
        let mut f = healthy(1, 0);
        for id in 2..=n {
            f.nodes.push(node(id, 1));
        }
        f
    };
    let mut f = cluster(3);
    f.nodes[1].reported_at = Some(NOW - 3 * MIN);
    assert!(keys(&f).is_empty(), "one of three: no page");
    let v = paging::assess_with(&f.health()[0], f.down_secs);
    assert!(v.can_serve && v.degraded && v.page.is_none(), "{v:?}");
    f.nodes[1].reported_at = Some(NOW - 11 * MIN);
    assert_eq!(keys(&f), strings(&["node-down:n2"]));
    f.nodes[2].reported_at = Some(NOW - 3 * MIN);
    assert_eq!(
        keys(&f),
        strings(&["block-down:b1"]),
        "two of three: 4 of 6 shards are lost"
    );
    let mut g = cluster(6);
    g.nodes[0].reported_at = Some(NOW - 3 * MIN);
    g.nodes[1].reported_at = Some(NOW - 3 * MIN);
    assert_eq!(keys(&g), strings(&["block-second-fault:b1"]));
    g.nodes[2].reported_at = Some(NOW - 3 * MIN);
    assert_eq!(keys(&g), strings(&["block-down:b1"]));
    // two servers: each holds three shards of a group, one lost is the block
    let mut two = cluster(2);
    two.nodes[1].reported_at = Some(NOW - 3 * MIN);
    assert_eq!(keys(&two), strings(&["block-down:b1"]));
}

/// REVIEW28 P2-14 (required by P2-1): a server registered but not yet reporting counted as a failed
/// node of its block at once (`node-down` alone waits the hour). With the margin of P2-1 that would
/// be a false critical page for every `server add`; it is no failure for the hour `node-down` waits.
#[test]
fn p2_14_a_server_that_has_not_reported_yet_is_no_failure_of_its_block() {
    let joining = |id: i64, registered: i64| NodeFacts {
        reported_at: None,
        created_at: UnixSecs::new(NOW - registered),
        ..node(id, 1)
    };
    // stage 0, then `server add` twice: neither has booted
    let mut f = healthy(1, 0);
    f.nodes.push(joining(2, 10 * MIN));
    f.nodes.push(joining(3, 10 * MIN));
    assert!(keys(&f).is_empty(), "{:?}", keys(&f));
    // and one alone
    let mut one = healthy(1, 0);
    one.nodes.push(joining(2, 10 * MIN));
    assert!(keys(&one).is_empty(), "{:?}", keys(&one));
    assert_eq!(
        one.health()[0].nodes.len(),
        1,
        "it is no member of the stripe yet"
    );
    // past the hour both count: three servers, two down
    let mut late = healthy(1, 0);
    late.nodes.push(joining(2, 2 * HOUR));
    late.nodes.push(joining(3, 2 * HOUR));
    assert_eq!(keys(&late), strings(&["block-down:b1"]));
    assert_eq!(late.health()[0].nodes.len(), 3);
    // the one owner of the hour
    let now = crate::units::UnixSecs::new(NOW);
    assert!(joining(2, 10 * MIN).joining(now));
    assert!(
        joining(2, NEVER_REPORTED_SECS.to_i64()).joining(now),
        "the hour itself"
    );
    assert!(!joining(2, NEVER_REPORTED_SECS.to_i64() + 1).joining(now));
    assert!(!node(1, 1).joining(now), "a node that reports");
    let mut silent = node(1, 1);
    silent.reported_at = Some(NOW - 3 * HOUR);
    assert!(
        !silent.joining(now),
        "a node that reported once is not joining"
    );
}

#[test]
fn an_update_that_does_not_serve_after_fifteen_minutes_is_stuck_and_pages_beside_the_silence() {
    let mut f = healthy(2, 1);
    if let Some(b) = f.nodes[0].boot.as_mut() {
        b.upgrade = mark(UpgradeMark::Pending("v2".into()));
        b.phase = "s3d-started".into();
        b.started_at = NOW - 10 * MIN;
    }
    assert!(keys(&f).is_empty(), "ten minutes: still coming up");
    if let Some(b) = f.nodes[0].boot.as_mut() {
        b.started_at = NOW - 16 * MIN;
    }
    f.nodes[0].reported_at = Some(NOW - 16 * MIN);
    // the node is silent and its own unsigned row says why: that explains nothing (X-AR2-A2), the node's
    // silence pages beside the update's
    assert_eq!(keys(&f), strings(&["node-down:n1", "upgrade-stuck:n1"]));
    assert_eq!(
        Alert::of_node(Class::UpgradeStuck, 1, 1).severity(),
        Severity::Critical
    );
    // serving: the pending promotion is no problem
    if let Some(b) = f.nodes[0].boot.as_mut() {
        b.phase = "serving".into();
    }
    f.nodes[0].reported_at = Some(NOW - 10);
    assert!(keys(&f).is_empty());
}

#[test]
fn a_hand_over_to_an_update_without_a_newer_boot_is_stuck_after_fifteen_minutes() {
    let mut f = healthy(2, 1);
    if let Some(b) = f.nodes[1].boot.as_mut() {
        b.upgrade = mark(UpgradeMark::Handover("v2".into()));
        b.phase = "stopping".into();
        b.updated_at = NOW - 10 * MIN;
    }
    f.nodes[1].reported_at = Some(NOW - 10 * MIN);
    assert!(keys(&f).is_empty());
    if let Some(b) = f.nodes[1].boot.as_mut() {
        b.updated_at = NOW - 20 * MIN;
    }
    f.nodes[1].reported_at = Some(NOW - 20 * MIN);
    assert_eq!(keys(&f), strings(&["node-down:n2", "upgrade-stuck:n2"]));
}

#[test]
fn a_rollback_to_the_old_release_warns_and_a_crash_loop_rollback_pages_instead() {
    let mut f = healthy(2, 1);
    if let Some(b) = f.nodes[0].boot.as_mut() {
        b.upgrade = mark(UpgradeMark::Rollback("v2".into()));
    }
    let alerts = evaluate(&f);
    assert_eq!(alerts, vec![Alert::of_node(Class::UpgradeRolledBack, 1, 1)]);
    // the boot before crash-looped on v2 and rolled back: one incident, one critical page
    f.nodes[0].crash_rollback_at = Some(NOW - HOUR);
    assert_eq!(keys(&f), strings(&["crash-loop-rollback:n1"]));
    // the rollback of its own release is the crash loop's boot itself, not an update's
    let mut g = healthy(2, 1);
    if let Some(b) = g.nodes[0].boot.as_mut() {
        b.upgrade = mark(UpgradeMark::Rollback(b.release.clone()));
    }
    assert!(keys(&g).is_empty(), "its crash_rollback_at says it");
}

#[test]
fn a_crash_loop_rollback_is_an_event_of_one_day() {
    let mut f = healthy(2, 1);
    f.nodes[2].crash_rollback_at = Some(NOW - 23 * HOUR);
    assert_eq!(keys(&f), strings(&["crash-loop-rollback:n3"]));
    f.nodes[2].crash_rollback_at = Some(NOW - 25 * HOUR);
    assert!(keys(&f).is_empty());
}

/// REVIEW28 P2-3: a crash-loop rollback of the last 24 hours covered `node-down` of its node for the
/// whole day. A node that rolled back at 10:00 and lost power at 14:00 raised nothing until 10:00 the
/// next day. The crash loop explains the silence only while init may still be rolling back (15 minutes
/// after the crash-looped boot) or while that boot is the node's newest.
#[test]
fn p2_3_a_crash_loop_of_hours_ago_does_not_cover_a_later_silence() {
    let mut f = healthy(2, 1);
    f.nodes[0].crash_rollback_at = Some(NOW - 4 * HOUR);
    f.nodes[0].reported_at = Some(NOW - 11 * MIN);
    assert_eq!(
        keys(&f),
        strings(&["crash-loop-rollback:n1", "node-down:n1"])
    );
    // the crash 5 minutes ago and the node silent for 11: init may be rolling back, and an unsigned row
    // says so - it explains nothing (X-AR2-A2): both pages. The verified form is x_ar2_a2_* below
    f.nodes[0].crash_rollback_at = Some(NOW - 5 * MIN);
    assert_eq!(
        keys(&f),
        strings(&["crash-loop-rollback:n1", "node-down:n1"])
    );
    // the newest boot is still the crash-looped one: the same
    f.nodes[0].crash_rollback_at = Some(NOW - 4 * HOUR);
    if let Some(b) = f.nodes[0].boot.as_mut() {
        b.upgrade = mark(UpgradeMark::Rollback(b.release.clone()));
    }
    assert_eq!(
        keys(&f),
        strings(&["crash-loop-rollback:n1", "node-down:n1"])
    );
    // no boot row at all
    f.nodes[0].boot = None;
    assert_eq!(
        keys(&f),
        strings(&["crash-loop-rollback:n1", "node-down:n1"])
    );
    f.nodes[0].crash_rollback_at = Some(NOW - 14 * MIN);
    assert_eq!(
        keys(&f),
        strings(&["crash-loop-rollback:n1", "node-down:n1"])
    );
}

#[test]
fn a_boot_that_stops_half_way_is_stuck_after_fifteen_minutes() {
    let mut f = healthy(2, 1);
    if let Some(b) = f.nodes[2].boot.as_mut() {
        b.upgrade = None;
        b.phase = "disks".into();
        b.started_at = NOW - 14 * MIN;
    }
    assert!(keys(&f).is_empty());
    if let Some(b) = f.nodes[2].boot.as_mut() {
        b.started_at = NOW - 16 * MIN;
    }
    f.nodes[2].reported_at = Some(NOW - 16 * MIN);
    assert_eq!(keys(&f), strings(&["boot-stuck:n3", "node-down:n3"]));
}

#[test]
fn time_sync_fails_after_an_hour_or_when_the_boot_never_set_the_clock_or_the_clock_runs_ahead() {
    let mut f = healthy(2, 1);
    f.nodes[0].conditions.time_sync_failed_since = Some(NOW - 30 * MIN);
    assert!(keys(&f).is_empty(), "one periodic attempt failed");
    f.nodes[0].conditions.time_sync_failed_since = Some(NOW - 61 * MIN);
    assert_eq!(keys(&f), strings(&["time-sync:n1"]));
    let mut g = healthy(2, 1);
    if let Some(b) = g.nodes[1].boot.as_mut() {
        b.clock_ok = false;
        b.started_at = NOW - 20 * MIN;
    }
    assert_eq!(keys(&g), strings(&["time-sync:n2"]));
    let mut h = healthy(2, 1);
    h.nodes[2].reported_at = Some(NOW + 5 * MIN);
    assert_eq!(keys(&h), strings(&["time-sync:n3"]));
    h.nodes[2].reported_at = Some(NOW + 30);
    assert!(keys(&h).is_empty(), "half a minute ahead is in tolerance");
}

/// ARCH27 K8-9 (TESTREVIEW27 alerts_tests:498): the heartbeat's age was the watcher's clock minus
/// the node's own stamp. A node whose clock runs 700 s behind paged node-down while it reported
/// every 30 s, and its clock was never said to be off. With the heartbeat stamped by the control
/// database (`received_at`), it is up and raises time-sync; one heard 11 minutes ago is down
/// whatever its own clock says.
#[test]
fn k8_9_a_node_700_s_behind_that_reports_is_up_and_its_clock_is_off() {
    let mut f = healthy(2, 1);
    f.nodes[2].reported_at = Some(NOW - 730);
    // the old reading: node-down, and no time-sync
    assert_eq!(keys(&f), strings(&["node-down:n3"]));
    f.nodes[2].heard_age = Some(crate::units::Secs::new(30));
    f.nodes[2].clock_offset = Some(-700);
    assert_eq!(keys(&f), strings(&["time-sync:n3"]));
    // a clock 30 s off is in tolerance
    f.nodes[2].clock_offset = Some(-30);
    assert!(keys(&f).is_empty(), "{:?}", keys(&f));
    // heard 11 minutes ago: down, though its own stamp (an hour ahead) looks fresh to `now`
    let mut g = healthy(2, 1);
    g.nodes[1].reported_at = Some(NOW + 3_000);
    g.nodes[1].heard_age = Some(crate::units::Secs::mins(11));
    g.nodes[1].clock_offset = Some(3_660);
    assert_eq!(keys(&g), strings(&["node-down:n2"]));
}

/// The clock of a node runs an hour ahead, and nobody else has heard it. Either it runs with a wrong clock, or it stopped
/// after its last report. The operator reads both. Two minutes ahead is in order.
#[test]
fn a_report_from_the_far_future_is_a_node_that_is_down_or_has_a_wrong_clock() {
    let mut f = healthy(2, 1);
    f.nodes[1].reported_at = Some(NOW + 120);
    assert!(keys(&f).is_empty(), "{:?}", keys(&f));
    f.nodes[1].reported_at = Some(NOW + 3_600);
    assert_eq!(keys(&f), strings(&["node-down:n2", "time-sync:n2"]));
}

#[test]
fn the_firewall_and_dns_conditions_count_from_their_thresholds() {
    let mut f = healthy(2, 1);
    f.nodes[0].conditions.firewall_failed_since = Some(NOW - 5 * MIN);
    f.nodes[1].conditions.dns_fallback_since = Some(NOW - 20 * MIN);
    f.nodes[2].conditions.dns_stale_since = Some(NOW - 10 * MIN);
    assert!(keys(&f).is_empty());
    f.nodes[0].conditions.firewall_failed_since = Some(NOW - 11 * MIN);
    f.nodes[1].conditions.dns_fallback_since = Some(NOW - 31 * MIN);
    f.nodes[2].conditions.dns_stale_since = Some(NOW - 16 * MIN);
    assert_eq!(
        keys(&f),
        strings(&["firewall:n1", "dns-fallback:n2", "dns-stale:n3"])
    );
    assert_eq!(
        Alert::of_node(Class::DnsFallback, 2, 1).severity(),
        Severity::Notice
    );
}

/// One look that failed is a slip. From the second minute on the operator hears it.
#[test]
fn a_node_that_cannot_read_its_memory_for_two_minutes_is_an_alert() {
    let mut f = healthy(2, 1);
    f.nodes[1].conditions.memory_unread_since = Some(NOW - MIN);
    assert!(keys(&f).is_empty());
    f.nodes[1].conditions.memory_unread_since = Some(NOW - 3 * MIN);
    assert_eq!(keys(&f), strings(&["memory-unread:n2"]));
    let sent = NodeConditions::parse(&f.nodes[1].conditions.to_json());
    assert_eq!(
        sent,
        crate::outcome::Read::Found(f.nodes[1].conditions),
        "the watcher reads it as the node wrote it"
    );
}

#[test]
fn a_silent_nodes_last_conditions_do_not_alert_only_its_silence_does() {
    let mut f = healthy(2, 1);
    let n = &mut f.nodes[0];
    n.reported_at = Some(NOW - HOUR);
    n.conditions.control_at = Some(NOW - 2 * HOUR);
    n.conditions.dns_stale_since = Some(NOW - 2 * HOUR);
    n.conditions.firewall_failed_since = Some(NOW - 2 * HOUR);
    assert_eq!(keys(&f), strings(&["node-down:n1"]));
}

#[test]
fn a_certificate_warns_two_weeks_ahead_and_pages_once_it_ended() {
    let mut f = healthy(2, 1);
    f.blocks[0].cert_not_after = Some(NOW + 30 * DAY);
    assert!(keys(&f).is_empty());
    f.blocks[0].cert_not_after = Some(NOW + 10 * DAY);
    assert_eq!(keys(&f), strings(&["cert-expiring:b1"]));
    f.blocks[0].cert_not_after = Some(NOW - 1);
    assert_eq!(keys(&f), strings(&["cert-expired:b1"]));
    // a node that serves an expired one pages its block, whatever tls_certs says
    let mut g = healthy(2, 1);
    g.nodes[1].tls_expired_at = Some(NOW - HOUR);
    assert_eq!(keys(&g), strings(&["cert-expired:b1"]));
    g.nodes[1].tls_expired_at = Some(NOW - 3 * HOUR);
    assert!(keys(&g).is_empty());
    // a block without a certificate (plain HTTP) has nothing to renew
    let mut h = healthy(2, 1);
    h.blocks[0].cert_not_after = None;
    assert!(keys(&h).is_empty());
}

#[test]
fn a_nodes_own_certificate_warns_two_weeks_ahead_and_a_failing_renewal_pages() {
    let mut f = healthy(2, 1);
    f.nodes[1].own_cert_until = Some(NOW + 30 * DAY);
    assert!(keys(&f).is_empty());
    f.nodes[1].own_cert_until = Some(NOW + 10 * DAY);
    assert_eq!(keys(&f), strings(&["node-cert-expiring:n2"]));
    // whoever was meant to renew it: the page is the same while the node is silent too
    f.nodes[1].reported_at = Some(NOW - HOUR);
    assert!(keys(&f).contains(&"node-cert-expiring:n2".to_string()));
    let mut g = healthy(2, 1);
    g.nodes[2].cert_renewal_failing = true;
    assert_eq!(keys(&g), strings(&["cert-renewal-failing:n3"]));
    // a node without its own certificate yet (the shared one serves) has nothing to warn of
    let h = healthy(2, 1);
    assert!(h.nodes.iter().all(|n| n.own_cert_until.is_none()));
    assert!(keys(&h).is_empty());
    assert_eq!(
        RENEWAL_FAILING_ATTEMPTS, 6,
        "half an hour of 5-minute ticks"
    );
}

#[test]
fn a_block_without_the_current_or_soon_the_next_sealed_secret_pages() {
    let cur = epoch_of(NOW);
    let (_, end) = epoch_window(cur);
    let mut f = healthy(2, 1);
    f.blocks[0].sealed_epochs = vec![cur];
    let early = later(&f, end - 4 * DAY - NOW);
    assert!(keys(&early).is_empty(), "early yet");
    let late = later(&f, end - 2 * DAY - NOW);
    assert_eq!(keys(&late), strings(&["secrets-ending:b1"]));
    f.blocks[0].sealed_epochs = Vec::new();
    assert_eq!(keys(&f), strings(&["secrets-ending:b1"]));
}

#[test]
fn a_block_that_would_not_survive_a_datacenter_loss_warns_and_an_unknown_one_does_not() {
    let mut f = healthy(2, 1);
    f.blocks[0].survives_dc_loss = Some(false);
    assert_eq!(keys(&f), strings(&["dc-loss:b1"]));
    f.blocks[0].survives_dc_loss = None;
    assert!(keys(&f).is_empty());
}

#[test]
fn repair_without_progress_for_two_hours_lost_chunks_and_failed_disks_alert() {
    let mut f = healthy(2, 1);
    f.nodes[0].missing_pieces = Count::Known(10);
    f.nodes[0].repair_progress_at = Some(NOW - HOUR);
    assert!(keys(&f).is_empty());
    f.nodes[0].repair_progress_at = Some(NOW - 3 * HOUR);
    assert_eq!(keys(&f), strings(&["repair-stuck:n1"]));
    let mut g = healthy(2, 1);
    g.nodes[1].piece_lost_at = Some(NOW - 20 * HOUR);
    g.nodes[2].failed_disks = 1;
    assert_eq!(keys(&g), strings(&["chunks-lost:n2", "disk-failed:n3"]));
    g.nodes[1].piece_lost_at = Some(NOW - 25 * HOUR);
    assert_eq!(keys(&g), strings(&["disk-failed:n3"]));
}

#[test]
fn a_stale_copy_of_the_control_tables_alerts_after_thirty_minutes() {
    let mut f = healthy(2, 1);
    f.nodes[0].conditions.control_at = Some(NOW - 20 * MIN);
    assert!(keys(&f).is_empty());
    f.nodes[0].conditions.control_at = Some(NOW - 31 * MIN);
    assert_eq!(keys(&f), strings(&["control-stale:n1"]));
}

#[test]
fn the_token_server_and_the_tokens_alert_before_they_end() {
    let mut f = healthy(2, 1);
    f.service.server_errors = Some(1);
    assert_eq!(keys(&f), strings(&["token-server-errors"]));
    let mut g = healthy(2, 1);
    g.service.token_server_tick_at = Some(NOW - 2 * HOUR);
    assert!(keys(&g).is_empty(), "two missed ticks");
    g.service.token_server_tick_at = Some(NOW - 4 * HOUR);
    assert_eq!(keys(&g), strings(&["token-server-stalled"]));
    g.service.token_server_tick_at = None;
    assert!(keys(&g).is_empty(), "a token server that never reported");
    let mut h = healthy(2, 1);
    h.service.token_server_token_until = Some(NOW + 10 * DAY);
    h.service.watcher_token_until = Some(NOW + 10 * DAY);
    // C17: a 7-day token renewed with 4 days left; 3 days left is a day of failed renewals
    h.nodes[0].token_until = Some(NOW + 3 * DAY - 1);
    h.nodes[1].token_until = Some(NOW + 4 * DAY);
    h.nodes[2].token_until = None;
    assert_eq!(
        keys(&h),
        strings(&[
            "node-token-ending:n1",
            "token-server-token-ending",
            "watcher-token-ending"
        ])
    );
}

#[test]
fn dropped_log_lines_count_from_the_second_look_for_an_hour() {
    let mut f = healthy(2, 1);
    if let Some(b) = f.nodes[0].boot.as_mut() {
        b.dropped = 4;
    }
    let marks = advance_marks(&mut f, &[]);
    assert_eq!(
        f.nodes[0].logs_dropped_at, None,
        "the first look only remembers"
    );
    assert!(keys(&f).is_empty());
    let mut g = later(&f, 5 * MIN);
    if let Some(b) = g.nodes[0].boot.as_mut() {
        b.dropped = 9;
    }
    let marks = advance_marks(&mut g, &marks);
    assert_eq!(g.nodes[0].logs_dropped_at, Some(NOW + 5 * MIN));
    assert_eq!(keys(&g), strings(&["logs-dropped:n1"]));
    let mut h = later(&g, HOUR + 1);
    let marks = advance_marks(&mut h, &marks);
    assert!(keys(&h).is_empty(), "an hour without a new drop");
    let mut next = later(&h, MIN);
    if let Some(b) = next.nodes[0].boot.as_mut() {
        b.boot_id = "boot-next".into();
        b.dropped = 1;
    }
    advance_marks(&mut next, &marks);
    assert_eq!(next.nodes[0].logs_dropped_at, Some(next.now), "a new boot");
    // the node's own dropped events count too
    let mut e = healthy(2, 1);
    e.nodes[1].events_dropped_at = Some(NOW - 10 * MIN);
    assert_eq!(keys(&e), strings(&["logs-dropped:n2"]));
}

#[test]
fn repair_progress_is_when_the_missing_pieces_last_went_down() {
    let mut f = healthy(2, 1);
    f.nodes[1].missing_pieces = Count::Known(10);
    let m1 = advance_marks(&mut f, &[]);
    assert_eq!(f.nodes[1].repair_progress_at, Some(NOW));
    let mut g = later(&f, 3 * HOUR);
    let m2 = advance_marks(&mut g, &m1);
    assert_eq!(
        g.nodes[1].repair_progress_at,
        Some(NOW),
        "not one piece repaired"
    );
    assert_eq!(keys(&g), strings(&["repair-stuck:n2"]));
    let mut h = g.clone();
    h.nodes[1].missing_pieces = Count::Known(9);
    advance_marks(&mut h, &m2);
    assert_eq!(h.nodes[1].repair_progress_at, Some(NOW + 3 * HOUR));
    assert!(keys(&h).is_empty());
    let mut done = h.clone();
    done.nodes[1].missing_pieces = Count::Known(0);
    let m3 = advance_marks(&mut done, &m2);
    assert!(m3.iter().all(|m| !m.key.starts_with(REPAIR_MARK)), "{m3:?}");
    let more = Mark {
        key: MORE_MARK.into(),
        tag: String::new(),
        value: 0,
        at: NOW,
    };
    assert!(
        advance_marks(&mut done, std::slice::from_ref(&more)).contains(&more),
        "other marks pass through"
    );
}

#[test]
fn a_nodes_conditions_read_back_and_a_broken_or_huge_text_is_failed() {
    let c = NodeConditions {
        dns_stale_since: Some(10),
        control_at: Some(20),
        ..Default::default()
    };
    let text = c.to_json();
    assert_eq!(text, r#"{"dns_stale_since":10,"control_at":20}"#);
    assert_eq!(NodeConditions::parse(&text), crate::outcome::Read::Found(c));
    assert_eq!(NodeConditions::parse(""), crate::outcome::Read::Absent);
    assert!(
        NodeConditions::parse("not json").is_failed(),
        "K5: a broken text reads as no conditions"
    );
    let huge = format!(
        r#"{{"dns_stale_since":1,"pad":"{}"}}"#,
        "x".repeat(NodeConditions::MAX_BYTES.to_usize())
    );
    assert!(NodeConditions::parse(&huge).is_failed());
    assert_eq!(
        NodeConditions::parse(r#"{"firewall_failed_since":5,"newer_field":true}"#)
            .required("conditions")
            .unwrap()
            .firewall_failed_since,
        Some(5),
        "a newer node's fields are ignored"
    );
}

#[test]
fn a_condition_keeps_its_start_while_it_lasts() {
    assert_eq!(since(None, true, 100), Some(100));
    assert_eq!(since(Some(50), true, 100), Some(50));
    assert_eq!(since(Some(50), false, 100), None);
    assert_eq!(since(None, false, 100), None);
}

// ---- pages: open, clear, resolve -------------------------------------------------------------------

#[test]
fn an_alert_opens_one_page_and_the_next_run_opens_none() {
    let a = Alert::of_node(Class::NodeDown, 3, 1);
    assert_eq!(reconcile(&[], &[a], NOW), vec![Step::Open(a)]);
    assert!(reconcile(&[row(1, &a, NOW)], &[a], NOW + 300).is_empty());
}

#[test]
fn a_page_resolves_once_its_condition_was_gone_for_the_clear_time_and_a_return_cancels_that() {
    let a = Alert::of_node(Class::NodeDown, 3, 1);
    let open = row(1, &a, NOW);
    assert_eq!(
        reconcile(std::slice::from_ref(&open), &[], NOW + 60),
        vec![Step::Clearing {
            id: 1,
            since: Some(NOW + 60)
        }]
    );
    let clearing = PageRow {
        clear_since: Some(NOW + 60),
        ..open
    };
    assert!(
        reconcile(std::slice::from_ref(&clearing), &[], NOW + 200).is_empty(),
        "gone for 140 s of the 5 minutes"
    );
    assert_eq!(
        reconcile(std::slice::from_ref(&clearing), &[], NOW + 60 + 5 * MIN),
        vec![Step::Resolve { id: 1 }]
    );
    assert_eq!(
        reconcile(&[clearing], &[a], NOW + 200),
        vec![Step::Clearing { id: 1, since: None }]
    );
}

#[test]
fn a_class_without_a_clear_time_resolves_at_once_and_a_resolved_row_is_not_open() {
    let a = Alert::of_block(Class::CertExpiring, 1);
    assert_eq!(
        reconcile(&[row(4, &a, NOW)], &[], NOW + 60),
        vec![Step::Resolve { id: 4 }]
    );
    let done = PageRow {
        resolved_at: Some(NOW),
        ..row(4, &a, NOW - 600)
    };
    assert_eq!(reconcile(&[done], &[a], NOW + 60), vec![Step::Open(a)]);
}

#[test]
fn a_page_from_before_the_alerts_resolves() {
    let old = PageRow {
        id: 9,
        key: "block:b1:down".into(),
        class: PageClass::Legacy,
        opened_at: NOW - DAY,
        ..Default::default()
    };
    assert_eq!(reconcile(&[old], &[], NOW), vec![Step::Resolve { id: 9 }]);
}

#[test]
fn a_test_page_stays_open_until_its_notice_went_out() {
    let a = Alert::plain(Class::Test);
    let waiting = row(5, &a, NOW);
    assert!(reconcile(std::slice::from_ref(&waiting), &[], NOW + 60).is_empty());
    let sent = PageRow {
        delivered_at: Some(NOW + 30),
        ..waiting.clone()
    };
    assert_eq!(
        reconcile(&[sent], &[], NOW + 60),
        vec![Step::Resolve { id: 5 }]
    );
    assert_eq!(
        reconcile(&[waiting], &[], NOW + TEST_EXPIRES_SECS.to_i64() + 1),
        vec![Step::Resolve { id: 5 }]
    );
}

// ---- notices: dedup, mutes, the rate limit ------------------------------------------------------------

#[test]
fn an_open_page_is_noticed_on_every_run_until_a_channel_took_it() {
    let a = Alert::of_node(Class::NodeDown, 3, 1);
    let open = row(1, &a, NOW);
    let due = due_notices(std::slice::from_ref(&open), &[], NOW, None);
    assert_eq!(due.notices, vec![Notice::opening(Some(1), &a)]);
    assert_eq!(due.held, 0);
    assert_eq!(
        due_notices(std::slice::from_ref(&open), &[], NOW + 300, None)
            .notices
            .len(),
        1,
        "the next run tries again"
    );
    let sent = PageRow {
        delivered_at: Some(NOW),
        ..open
    };
    assert!(due_notices(&[sent], &[], NOW + 300, None)
        .notices
        .is_empty());
}

#[test]
fn a_page_that_reopens_within_its_dedup_window_is_noticed_when_the_window_is_over() {
    let a = Alert::of_node(Class::NodeDown, 3, 1);
    let before = PageRow {
        delivered_at: Some(NOW - 600),
        resolved_at: Some(NOW - 300),
        resolved_sent_at: Some(NOW - 300),
        ..row(1, &a, NOW - 900)
    };
    let again = row(2, &a, NOW);
    let due = due_notices(&[before.clone(), again.clone()], &[], NOW, None);
    assert!(due.notices.is_empty(), "{:?}", due.notices);
    assert_eq!(due.held, 0, "waiting for the window is not the rate limit");
    let after = due_notices(&[before, again], &[], NOW - 600 + HOUR, None);
    assert_eq!(after.notices.len(), 1);
    assert_eq!(after.notices[0].page, Some(2));
}

#[test]
fn an_all_clear_goes_out_only_after_the_opening_did_and_an_event_ends_without_one() {
    let a = Alert::of_node(Class::NodeDown, 3, 1);
    let quiet = PageRow {
        resolved_at: Some(NOW),
        ..row(1, &a, NOW - 900)
    };
    assert!(due_notices(&[quiet], &[], NOW, None).notices.is_empty());
    let told = PageRow {
        delivered_at: Some(NOW - 800),
        resolved_at: Some(NOW),
        ..row(1, &a, NOW - 900)
    };
    let due = due_notices(&[told], &[], NOW, None);
    assert_eq!(due.notices.len(), 1);
    assert!(due.notices[0].resolved);
    assert_eq!(
        due.notices[0].text,
        "Azlin resolved: node 3 (block 1) reports again."
    );
    let e = Alert::of_node(Class::ChunksLost, 3, 1);
    let ended = PageRow {
        delivered_at: Some(NOW - DAY),
        resolved_at: Some(NOW),
        ..row(2, &e, NOW - DAY)
    };
    assert!(due_notices(&[ended], &[], NOW, None).notices.is_empty());
    let ancient = PageRow {
        delivered_at: Some(NOW - 3 * DAY),
        resolved_at: Some(NOW - 2 * DAY),
        ..row(3, &a, NOW - 3 * DAY)
    };
    assert!(
        due_notices(&[ancient], &[], NOW, None).notices.is_empty(),
        "no stale all-clears"
    );
}

#[test]
fn a_muted_page_opens_but_sends_nothing_until_the_mute_ends() {
    let a = Alert::of_node(Class::NodeDown, 3, 1);
    let open = row(1, &a, NOW);
    let all = Mute {
        class: Class::NodeDown,
        node: None,
        block: None,
        until: NOW + HOUR,
    };
    assert!(due_notices(
        std::slice::from_ref(&open),
        std::slice::from_ref(&all),
        NOW,
        None
    )
    .notices
    .is_empty());
    assert_eq!(
        due_notices(std::slice::from_ref(&open), &[all], NOW + HOUR, None)
            .notices
            .len(),
        1
    );
    let other_node = Mute {
        class: Class::NodeDown,
        node: Some(4),
        block: None,
        until: NOW + HOUR,
    };
    assert_eq!(
        due_notices(std::slice::from_ref(&open), &[other_node], NOW, None)
            .notices
            .len(),
        1
    );
    let this_node = Mute {
        class: Class::NodeDown,
        node: Some(3),
        block: None,
        until: NOW + HOUR,
    };
    assert!(
        due_notices(std::slice::from_ref(&open), &[this_node], NOW, None)
            .notices
            .is_empty()
    );
    let other_class = Mute {
        class: Class::DiskFailed,
        node: None,
        block: None,
        until: NOW + HOUR,
    };
    assert_eq!(
        due_notices(&[open], &[other_class], NOW, None)
            .notices
            .len(),
        1
    );
}

#[test]
fn ten_notices_go_out_per_run_and_thirty_per_hour_and_one_summary_says_more_wait() {
    let rows: Vec<PageRow> = (1..=15)
        .map(|n| row(n, &Alert::of_node(Class::DiskFailed, n, 1), NOW))
        .collect();
    let due = due_notices(&rows, &[], NOW, None);
    let sent = due
        .notices
        .iter()
        .filter(|n| n.class != Class::More)
        .count();
    assert_eq!(sent, MAX_NOTICES_PER_RUN);
    assert_eq!(due.held, 5);
    let more: Vec<&Notice> = due
        .notices
        .iter()
        .filter(|n| n.class == Class::More)
        .collect();
    assert_eq!(more.len(), 1);
    assert_eq!(more[0].page, None);
    assert_eq!(
        more[0].text,
        "Azlin notice: more alerts are waiting than the rate limit lets through. Open AzCtl."
    );
    // 25 went out within the hour: 5 more may, and the summary went out ten minutes ago
    let mut busy: Vec<PageRow> = (100..125)
        .map(|n| PageRow {
            delivered_at: Some(NOW - 600),
            ..row(n, &Alert::of_node(Class::DiskFailed, n, 2), NOW - 900)
        })
        .collect();
    busy.extend(rows);
    let due = due_notices(&busy, &[], NOW, Some(NOW - 600));
    assert_eq!(due.notices.len(), 5, "{:?}", due.notices);
    assert_eq!(due.held, 10);
    assert!(due.notices.iter().all(|n| n.class != Class::More));
}

#[test]
fn critical_notices_go_out_first() {
    let rows = vec![
        row(1, &Alert::of_node(Class::LogsDropped, 1, 1), NOW - 60),
        row(2, &Alert::of_node(Class::DiskFailed, 2, 1), NOW - 50),
        row(3, &Alert::of_block(Class::BlockDown, 1), NOW),
    ];
    let order: Vec<Option<i64>> = due_notices(&rows, &[], NOW, None)
        .notices
        .iter()
        .map(|n| n.page)
        .collect();
    assert_eq!(order, vec![Some(3), Some(2), Some(1)]);
}

#[test]
fn the_second_channel_gets_what_discord_did_not_take_or_everything_when_asked() {
    let fallback = SecondMode::parse(None);
    assert_eq!(fallback, SecondMode::Fallback);
    assert!(!fallback.wants(Some(true)));
    assert!(fallback.wants(Some(false)), "Discord refused it");
    assert!(fallback.wants(None), "no Discord webhook");
    let always = SecondMode::parse(Some(" always "));
    assert!(always.wants(Some(true)));
    assert_eq!(SecondMode::parse(Some("sometimes")), SecondMode::Fallback);
}

#[test]
fn the_bodies_carry_the_text_and_the_ids_and_mention_nobody() {
    let n = Notice::opening(Some(1), &Alert::of_node(Class::Firewall, 3, 1));
    assert_eq!(
        n.text,
        "Azlin warning: node 3 (block 1) failed to apply its firewall. Open AzCtl."
    );
    let d = discord_body(&n);
    assert_eq!(d["content"], n.text.as_str());
    assert_eq!(d["allowed_mentions"]["parse"], json!([]));
    let w = webhook_body(&n);
    assert_eq!(w["class"], "firewall");
    assert_eq!(w["severity"], "warning");
    assert_eq!(w["state"], "open");
    assert_eq!(w["node"], 3);
    assert_eq!(w["key"], "firewall:n3");
    let (subject, body) = mail(&n);
    assert_eq!(subject, n.text);
    assert!(body.contains("azctl firewall status"), "{body}");
}

/// The storage canary (`azctl canary`) writes and reads back a bucket around the clock: a round
/// that found lost or wrong bytes pages at once and stays visible for a day, a canary that stopped
/// running warns after three hours, and one that never ran warns once the first server has been
/// registered for a day (ENTERPRISE27 M41: it stayed silent for good before).
#[test]
fn the_canary_pages_when_a_round_found_damage_and_warns_when_it_stopped() {
    let mut f = healthy(2, 1);
    assert!(keys(&f).is_empty(), "{:?}", keys(&f));
    f.service.canary_at = None;
    assert_eq!(
        keys(&f),
        strings(&["canary-stalled"]),
        "M41: servers for 30 days and never a canary round"
    );
    for n in &mut f.nodes {
        n.created_at = UnixSecs::new(NOW - CANARY_FIRST_SECS.to_i64() + 600);
    }
    assert!(
        keys(&f).is_empty(),
        "the first server is younger than a day: no claim yet"
    );
    f.nodes.clear();
    assert!(
        !keys(&f).iter().any(|k| k == "canary-stalled"),
        "no server: nothing to check"
    );
    f = healthy(2, 1);
    f.service.canary_at = Some(NOW - 600);
    f.service.canary_failed_at = Some(NOW - 600);
    assert_eq!(keys(&f), strings(&["canary-failed"]));
    assert_eq!(Class::CanaryFailed.rule().severity, Severity::Critical);
    f.service.canary_failed_at = Some(NOW - 2 * DAY);
    assert!(
        keys(&f).is_empty(),
        "a failed round older than a day is history"
    );
    f.service.canary_at = Some(NOW - 4 * HOUR);
    assert_eq!(keys(&f), strings(&["canary-stalled"]));
    assert_eq!(Class::CanaryStalled.rule().severity, Severity::Warning);
}

/// The control database's off-site export (B10) runs every day on the node(s) node_config names,
/// each success an info `backup_export` event: an export more than 26 hours old warns, none on
/// record while a node is named (0) warns at once, and a control plane that names no export node
/// (none) makes no claim.
#[test]
fn the_control_database_export_warns_when_its_last_success_is_over_26_hours_old() {
    let mut f = healthy(2, 1);
    assert!(keys(&f).is_empty(), "{:?}", keys(&f));
    f.service.turso_export_at = None;
    assert!(keys(&f).is_empty(), "no exporter has reported: no claim");
    f.service.turso_export_at = Some(NOW - 25 * HOUR);
    assert!(
        keys(&f).is_empty(),
        "a day and an hour is within the retries"
    );
    f.service.turso_export_at = Some(NOW - BACKUP_STALE_SECS.to_i64());
    assert_eq!(keys(&f), strings(&["backup-stale"]));
    f.service.turso_export_at = Some(0);
    assert_eq!(
        keys(&f),
        strings(&["backup-stale"]),
        "an exporter that never succeeded"
    );
    let r = Class::BackupStale.rule();
    assert_eq!(r.id, "backup-stale");
    assert_eq!(r.severity, Severity::Warning);
    assert_eq!(r.subject, SubjectKind::None);
    assert!(
        !r.event && !r.cleared.is_empty(),
        "it resolves with a notice"
    );
    assert_eq!(BACKUP_STALE_SECS.to_i64(), 26 * HOUR);
    assert!(
        r.todo.contains("azctl backup export --offsite"),
        "{}",
        r.todo
    );
    // the watcher's reading of the evidence
    use crate::watcher::turso_export_at;
    assert_eq!(turso_export_at(None, Some(NOW)), None, "no node named");
    assert_eq!(turso_export_at(Some(""), Some(NOW)), None);
    assert_eq!(
        turso_export_at(Some("3"), Some(NOW - HOUR)),
        Some(NOW - HOUR)
    );
    assert_eq!(
        turso_export_at(Some("1, 3"), None),
        Some(0),
        "named, none on record"
    );
}

#[test]
fn the_capacity_status_opens_the_growth_fill_and_closed_tier_alerts_while_it_is_fresh() {
    let mut f = healthy(4, 2);
    f.service.capacity = Some(CapacityFacts {
        at: NOW - 600,
        growth: true,
        fill: true,
        closed: 2,
    });
    let k = keys(&f);
    for want in ["capacity-growth", "tier-fill", "tier-closed"] {
        assert!(k.contains(&want.to_string()), "{want}: {k:?}");
    }
    assert_eq!(Class::CapacityGrowth.rule().severity, Severity::Warning);
    assert_eq!(Class::TierClosed.rule().severity, Severity::Notice);
    // a status a day old says nothing any more (the stalled tick alerts on its own)
    f.service.capacity = Some(CapacityFacts {
        at: NOW - 2 * DAY,
        growth: true,
        fill: true,
        closed: 2,
    });
    assert!(
        !keys(&f)
            .iter()
            .any(|k| k.starts_with("capacity") || k.starts_with("tier-")),
        "{:?}",
        keys(&f)
    );
    f.service.capacity = None;
    assert!(keys(&f).is_empty(), "{:?}", keys(&f));
}

#[test]
fn a_sepa_return_or_chargeback_nobody_decided_on_pages_the_operator() {
    let mut f = healthy(4, 2);
    f.service.open_reversals = Some(2);
    assert_eq!(keys(&f), strings(&["payment-reversal"]));
    let rule = Class::PaymentReversal.rule();
    assert_eq!(rule.severity, Severity::Warning);
    assert!(
        rule.todo.contains("payments accept") && rule.todo.contains("stop-mandate"),
        "{}",
        rule.todo
    );
    // decided (accepted, or the mandate stopped): nothing open, nothing to page
    f.service.open_reversals = Some(0);
    assert!(keys(&f).is_empty(), "{:?}", keys(&f));
}

#[test]
fn a_node_that_refused_a_forged_older_or_forked_map_pages_the_operator() {
    let mut f = healthy(2, 1);
    f.nodes[2].map_refused_at = Some(NOW - 2 * HOUR);
    assert_eq!(keys(&f), strings(&["map-refused:n3"]));
    f.nodes[2].map_refused_at = Some(NOW - 25 * HOUR);
    assert!(
        keys(&f).is_empty(),
        "an event: it closes quietly after its window"
    );
    assert_eq!(Class::MapRefused.rule().severity, Severity::Critical);
}

#[test]
fn a_placement_group_at_four_of_six_for_over_an_hour_pages_the_operator() {
    let mut f = healthy(2, 1);
    f.nodes[0].pg_at_risk_at = Some(NOW - 2 * HOUR);
    assert_eq!(keys(&f), strings(&["pg-at-risk:n1"]));
    f.nodes[0].pg_at_risk_at = Some(NOW - 25 * HOUR);
    assert!(
        keys(&f).is_empty(),
        "an event: the node repeats it daily while the group stays at risk"
    );
    assert_eq!(Class::PgAtRisk.rule().severity, Severity::Critical);
    assert_eq!(Class::ALL.len(), RULES.len(), "one rule per class");
}

#[test]
fn a_node_with_a_disk_that_needs_the_operator_raises_disk_attention() {
    let mut f = healthy(2, 1);
    f.nodes[2].disk_attention_at = Some(NOW - 2 * HOUR);
    assert_eq!(keys(&f), strings(&["disk-attention:n3"]));
    let r = Class::DiskAttention.rule();
    assert!(r.todo.contains("azctl disk life"), "{}", r.todo);
    assert_eq!(r.severity, Severity::Warning);
    f.nodes[2].disk_attention_at = Some(NOW - 25 * HOUR);
    assert!(
        keys(&f).is_empty(),
        "an event: it closes quietly after its window"
    );
}

/// One symptom on most of a server's disks at once is a controller, a cable or the kernel: no
/// disk drains for it, and the operator is paged instead, a day long per report.
#[test]
fn round2_a_server_whose_map_disks_none_mount_pages_the_operator() {
    // DURABLE27 round 2: such a server stayed not ready and refused writes with only a log line
    // (`shard_disk`), which pages nobody; its own event pages now, a day per report
    let mut f = healthy(2, 1);
    f.nodes[0].disks_missing_at = Some(NOW - HOUR);
    assert_eq!(keys(&f), strings(&["disks-missing:n1"]));
    let r = Class::DisksMissing.rule();
    assert_eq!(
        (r.severity, r.subject, r.event),
        (Severity::Critical, SubjectKind::Node, true)
    );
    assert!(r.todo.contains("azctl disk life"), "{}", r.todo);
    assert_eq!(Class::from_id("disks-missing"), Some(Class::DisksMissing));
    f.nodes[0].disks_missing_at = Some(NOW - 25 * HOUR);
    assert!(keys(&f).is_empty(), "the node repeats it while it lasts");
    assert_eq!(Class::ALL.len(), RULES.len(), "one rule per class");
}

#[test]
fn a_fault_most_disks_of_a_server_show_at_once_pages_the_operator() {
    let mut f = healthy(2, 1);
    f.nodes[1].disks_server_wide_at = Some(NOW - HOUR);
    assert_eq!(keys(&f), strings(&["disks-server-wide:n2"]));
    let r = Class::DisksServerWide.rule();
    assert_eq!(r.severity, Severity::Critical);
    assert!(r.todo.contains("controller"), "{}", r.todo);
    assert!(r.todo.contains("azctl disk life"), "{}", r.todo);
    f.nodes[1].disks_server_wide_at = Some(NOW - 25 * HOUR);
    assert!(
        keys(&f).is_empty(),
        "the node repeats it daily while it lasts"
    );
}

#[test]
fn a_damaged_metadata_copy_and_a_late_off_site_copy_reach_the_operator() {
    let mut f = healthy(2, 1);
    f.nodes[0].meta_corrupt_at = Some(NOW - HOUR);
    f.nodes[1].offsite_lag_at = Some(NOW - HOUR);
    assert_eq!(keys(&f), strings(&["meta-corrupt:n1", "offsite-lag:n2"]));
    assert_eq!(Class::MetaCorrupt.rule().severity, Severity::Critical);
    assert_eq!(Class::OffsiteLag.rule().severity, Severity::Warning);
    // the recovery steps' home: the doc merge of 2026-11-07 moved them from "8.7" of a deleted
    // document to section 2.16 of the architecture document (written in ASCII: the texts are)
    assert!(
        Class::MetaCorrupt
            .rule()
            .todo
            .contains("planning/architecture.md section 2.16"),
        "{}",
        Class::MetaCorrupt.rule().todo
    );
    f.nodes[0].meta_corrupt_at = Some(NOW - 25 * HOUR);
    f.nodes[1].offsite_lag_at = Some(NOW - 25 * HOUR);
    assert!(keys(&f).is_empty(), "events: they close after their window");
    assert_eq!(Class::ALL.len(), RULES.len(), "one rule per class");
}

/// A certificate a node's pins refuse (`tls_pin`) and a full metadata disk (`disk_full` at error
/// level) page from the node's events; an operator's grant on a customer's bucket in live is an
/// informational page from azctl's event. All three are events: they close after their window.
#[test]
fn a_refused_pin_a_full_metadata_disk_and_an_operators_grant_reach_the_operator() {
    let mut f = healthy(2, 1);
    f.nodes[0].tls_pin_at = Some(NOW - HOUR);
    f.nodes[1].meta_disk_full_at = Some(NOW - HOUR);
    f.service.operator_credential_at = Some(NOW - 600);
    assert_eq!(
        keys(&f),
        strings(&["meta-disk-full:n2", "operator-credential", "tls-pin:n1"])
    );
    assert_eq!(Class::TlsPin.rule().severity, Severity::Warning);
    assert_eq!(Class::MetaDiskFull.rule().severity, Severity::Critical);
    let r = Class::OperatorCredential.rule();
    assert_eq!(
        (r.severity, r.subject, r.event),
        (Severity::Notice, SubjectKind::None, true),
        "informational, about no node"
    );
    assert!(r.todo.contains("azctl audit"), "{}", r.todo);
    assert!(Class::TlsPin.rule().todo.contains("certificate is refused"));
    f.nodes[0].tls_pin_at = Some(NOW - 25 * HOUR);
    f.nodes[1].meta_disk_full_at = Some(NOW - 25 * HOUR);
    f.service.operator_credential_at = Some(NOW - OPERATOR_CREDENTIAL_WINDOW_SECS.to_i64());
    assert!(keys(&f).is_empty(), "events: they close after their window");
}

/// ARCH29 9.11.5 (R14, lane ARCH31-4R): the token server's tick says `restore_unreported` when a customer's restore request is older than the restore
/// reach and nobody reported on it (no verified end, no verified report younger than a day); the page `restore-unreported` is a critical page about no
/// node that opens on the event and closes a day after the last one (an event: the tick says it again every five minutes while it lasts).
#[test]
fn a_restore_nobody_reported_on_pages_from_the_token_servers_tick_for_a_day() {
    let mut f = healthy(2, 1);
    f.service.restore_unreported_at = Some(UnixSecs::new(NOW - 600));
    assert_eq!(keys(&f), strings(&["restore-unreported"]));
    let r = Class::RestoreUnreported.rule();
    assert_eq!(
        (r.id, r.severity, r.subject, r.event),
        (
            "restore-unreported",
            Severity::Critical,
            SubjectKind::None,
            true
        ),
        "a critical page about no node, read from an event"
    );
    assert!(r.todo.contains("not started: ask again"), "{}", r.todo);
    f.service.restore_unreported_at =
        Some(UnixSecs::new(NOW - RESTORE_UNREPORTED_WINDOW_SECS.to_i64()));
    assert!(keys(&f).is_empty(), "an event: it closes after its window");
}

/// A bucket move whose sweep is pending onto a block (its freeze knob names another block than the
/// bucket's row) pages that block once the move's own tries are over, so it is finished without
/// waiting for the operator to remember (AzCtl: Buckets, Finish move); one that stopped in its
/// write freeze pages the source block after an hour, as the bucket's writes wait there meanwhile.
#[test]
fn an_unfinished_bucket_move_reaches_the_operator() {
    let mut f = healthy(2, 1);
    f.blocks[0].move_sweep_pending_since = Some(NOW - MOVE_SWEEP_GRACE_SECS.to_i64() - 60);
    assert_eq!(keys(&f), strings(&["move-sweep-pending:b1"]));
    let r = Class::MoveSweepPending.rule();
    assert_eq!(
        (r.severity, r.subject, r.event),
        (Severity::Warning, SubjectKind::Block, false)
    );
    assert!(r.todo.contains("Finish move"), "{}", r.todo);
    assert!(r.todo.contains("azctl bucket sweep"), "{}", r.todo);
    f.blocks[0].move_sweep_pending_since = Some(NOW - 60);
    assert!(keys(&f).is_empty(), "the move's own tries come first");
    f.blocks[0].move_sweep_pending_since = None;
    f.blocks[0].move_frozen_since = Some(NOW - MOVE_FROZEN_SECS.to_i64() - 60);
    assert_eq!(keys(&f), strings(&["move-frozen:b1"]));
    let r = Class::MoveFrozen.rule();
    assert_eq!(
        (r.severity, r.subject, r.event),
        (Severity::Critical, SubjectKind::Block, false)
    );
    assert!(r.todo.contains("azctl bucket move"), "{}", r.todo);
    f.blocks[0].move_frozen_since = Some(NOW - 60);
    assert!(keys(&f).is_empty(), "a move's freeze lasts seconds");
    assert_eq!(Class::ALL.len(), RULES.len(), "one rule per class");
}

/// A failed disk of the v1 store is swapped and replaced in the map (`azctl disk replace`, which
/// takes the dead disk out and enrolls the new one): `disk evacuate` is the block store's and moves
/// nothing in the map.
#[test]
fn the_disk_failed_page_names_the_v1_replacement() {
    let rule = RULES
        .iter()
        .find(|r| r.id == "disk-failed")
        .expect("the disk-failed rule");
    assert!(rule.todo.contains("azctl disk replace"), "{}", rule.todo);
    assert!(!rule.todo.contains("disk evacuate"), "{}", rule.todo);
}

/// At one server the off-site copy is the only backup: a node that has none configured pages
/// as loudly as data at risk, not only once a copy falls behind (an absent copy never lags).
#[test]
fn a_node_without_an_off_site_copy_pages_the_operator() {
    let mut f = healthy(2, 1);
    f.nodes[0].offsite_missing_at = Some(NOW - HOUR);
    assert_eq!(keys(&f), strings(&["offsite-missing:n1"]));
    let rule = RULES
        .iter()
        .find(|r| r.id == "offsite-missing")
        .expect("the offsite-missing rule");
    assert_eq!(rule.severity, Severity::Critical);
    assert!(rule.todo.contains("[offsite]"), "{}", rule.todo);
    f.nodes[0].offsite_missing_at = Some(NOW - 25 * HOUR);
    assert!(
        keys(&f).is_empty(),
        "an event the node repeats hourly: it closes when they stop"
    );
}

/// A gap the copy's audit found (a provider that lost or changed copied files) pages as data at
/// risk: the copy is the only backup at one server, and the gap would show only at restore time.
#[test]
fn a_gap_in_the_off_site_copy_pages_the_operator() {
    let mut f = healthy(2, 1);
    f.nodes[1].offsite_gap_at = Some(NOW - HOUR);
    assert_eq!(keys(&f), strings(&["offsite-gap:n2"]));
    let rule = Class::OffsiteGap.rule();
    assert_eq!(rule.id, "offsite-gap");
    assert_eq!(rule.severity, Severity::Critical);
    assert!(rule.todo.contains("azctl offsite status"), "{}", rule.todo);
    f.nodes[1].offsite_gap_at = Some(NOW - 25 * HOUR);
    assert!(keys(&f).is_empty(), "an event: it closes after its window");
}

/// REVIEW28 B4-3 / X-DELTA-NODE-DATA-1: versions the copier set aside for hours are not in the
/// copy, whatever the lag says (0: the cursor passed them), so a node that says so pages the
/// operator as data at risk; it closes after its window like its siblings.
#[test]
fn versions_set_aside_in_the_off_site_copy_page_the_operator() {
    let mut f = healthy(2, 1);
    f.nodes[1].offsite_unreadable_at = Some(UnixSecs::new(NOW - HOUR));
    assert_eq!(keys(&f), strings(&["offsite-unreadable:n2"]));
    let rule = Class::OffsiteUnreadable.rule();
    assert_eq!(rule.id, "offsite-unreadable");
    assert_eq!(rule.severity, Severity::Critical);
    assert!(rule.event && rule.cleared.is_empty());
    assert!(rule.todo.contains("azctl offsite status"), "{}", rule.todo);
    f.nodes[1].offsite_unreadable_at = Some(UnixSecs::new(NOW - 25 * HOUR));
    assert!(keys(&f).is_empty(), "an event: it closes after its window");
}

/// REVIEW28 B4-5 / X-DELTA-NODE-DATA-1: a burst of purged versions waiting to leave the copy is the
/// notice the grace needs to be of use: it pages, with the way to stop the copy's deletions.
#[test]
fn a_burst_of_purges_waiting_to_leave_the_off_site_copy_pages_the_operator() {
    let mut f = healthy(2, 1);
    f.nodes[1].offsite_purge_burst_at = Some(UnixSecs::new(NOW - HOUR));
    assert_eq!(keys(&f), strings(&["offsite-purge-burst:n2"]));
    let rule = Class::OffsitePurgeBurst.rule();
    assert_eq!(rule.id, "offsite-purge-burst");
    assert_eq!(rule.severity, Severity::Warning);
    assert!(rule.event && rule.cleared.is_empty());
    assert!(
        rule.todo.contains("offsite_purge_hold true"),
        "the page says how to stop the copy's deletions: {}",
        rule.todo
    );
    f.nodes[1].offsite_purge_burst_at = Some(UnixSecs::new(NOW - 25 * HOUR));
    assert!(keys(&f).is_empty(), "an event: it closes after its window");
}

/// X-AR3-N6: a leader that cannot find the table of the restore queue says so, and the watcher
/// pages: customers' restores wait while the database is behind the release. It closes after its
/// window like its siblings.
#[test]
fn a_control_database_behind_the_nodes_release_pages_the_operator() {
    let mut f = healthy(2, 1);
    f.nodes[1].schema_behind_at = Some(UnixSecs::new(NOW - HOUR));
    assert_eq!(keys(&f), strings(&["schema-behind:n2"]));
    let rule = Class::SchemaBehind.rule();
    assert_eq!(rule.id, "schema-behind");
    assert_eq!(rule.severity, Severity::Critical);
    assert!(rule.event && rule.cleared.is_empty());
    assert!(
        rule.todo.contains("azctl schema apply"),
        "the page says what to run: {}",
        rule.todo
    );
    f.nodes[1].schema_behind_at = Some(UnixSecs::new(NOW - 25 * HOUR));
    assert!(keys(&f).is_empty(), "an event: it closes after its window");
}

/// X-DELTA-NODE5-12: the copy's newest snapshot is where a restore takes its deletions from; one that
/// ages past the limit while entries are applied (the node cannot cut a new one, nobody looks) pages
/// before a restore finds out. It closes after its window like its siblings.
#[test]
fn an_off_site_snapshot_too_old_for_a_restore_pages_the_operator() {
    let mut f = healthy(2, 1);
    f.nodes[1].offsite_snapshot_stale_at = Some(UnixSecs::new(NOW - HOUR));
    assert_eq!(keys(&f), strings(&["offsite-snapshot-stale:n2"]));
    let rule = Class::OffsiteSnapshotStale.rule();
    assert_eq!(rule.id, "offsite-snapshot-stale");
    assert_eq!(rule.severity, Severity::Warning);
    assert!(rule.event && rule.cleared.is_empty());
    assert!(
        rule.todo.contains("azctl offsite status"),
        "the page says where to look: {}",
        rule.todo
    );
    f.nodes[1].offsite_snapshot_stale_at = Some(UnixSecs::new(NOW - 25 * HOUR));
    assert!(keys(&f).is_empty(), "an event: it closes after its window");
}

/// Somebody writes an order into the control database that the operator did not sign, or has his key for a night.
#[test]
fn something_wrong_with_the_operators_orders_pages_him() {
    let mut f = healthy(2, 1);
    f.nodes[1].operator_orders_at = Some(NOW - HOUR);
    assert_eq!(keys(&f), strings(&["operator-orders:n2"]));
    f.nodes[1].operator_orders_at = Some(NOW - 25 * HOUR);
    assert!(keys(&f).is_empty(), "an event: it closes after its window");
}

/// X-DELTA-OFFSITE4-7: a node token that edits customers' restore requests left an Info event no rule
/// read; the first sign of a compromised node token was a customer's complaint. The leader's telling of a
/// row that does not verify is a paged kind of its own now, and pages like its siblings: critical (a
/// customer's restore may not have run), closing after its window, and the page says what to do.
#[test]
fn a_restore_request_row_that_does_not_verify_pages_the_operator() {
    let mut f = healthy(2, 1);
    f.nodes[1].restore_altered_at = Some(UnixSecs::new(NOW - HOUR));
    assert_eq!(keys(&f), strings(&["restore-altered:n2"]));
    let rule = Class::RestoreAltered.rule();
    assert_eq!(rule.id, "restore-altered");
    assert_eq!(rule.severity, Severity::Critical);
    assert!(rule.event && rule.cleared.is_empty());
    assert!(
        rule.todo.contains("node token") && rule.todo.contains("have the customer ask again"),
        "the page says what happened and what to do: {}",
        rule.todo
    );
    f.nodes[1].restore_altered_at = Some(UnixSecs::new(NOW - 25 * HOUR));
    assert!(keys(&f).is_empty(), "an event: it closes after its window");
}

/// A certificate for our names that we did not issue, in the CT logs, pages at once: it is the
/// one sign of a mis-issued certificate anything in the stack would see.
#[test]
fn a_certificate_for_our_names_that_we_did_not_issue_pages_the_operator() {
    let mut f = healthy(2, 1);
    assert!(keys(&f).is_empty());
    f.service.ct_unknown = Some(1);
    assert_eq!(keys(&f), strings(&["cert-unknown"]));
    let rule = RULES
        .iter()
        .find(|r| r.id == "cert-unknown")
        .expect("the cert-unknown rule");
    assert_eq!(rule.severity, Severity::Critical);
    assert!(rule.todo.contains("ct_certs"), "{}", rule.todo);
}

// ---- silences ----------------------------------------------------------------------------------

fn silence(matchers: &[&str], ends_at: i64) -> Silence {
    let m: Vec<Matcher> = matchers
        .iter()
        .map(|m| Matcher::parse(m).unwrap())
        .collect();
    Silence::new(
        1,
        m,
        NOW,
        Secs::from_i64(ends_at - NOW).unwrap(),
        "stage 1 keeps no copy",
        "felix",
    )
    .unwrap()
}

#[test]
fn a_silence_holds_back_the_pages_its_labels_match_and_no_others() {
    let missing = row(1, &Alert::of_node(Class::OffsiteMissing, 3, 1), NOW);
    let down = row(2, &Alert::of_node(Class::NodeDown, 3, 1), NOW);
    let other = row(3, &Alert::of_node(Class::OffsiteMissing, 4, 2), NOW);
    let sites =
        std::collections::BTreeMap::from([(3, "ams1".to_string()), (4, "site-a".to_string())]);
    let rows = vec![missing, down, other];
    let due = |s: &[Silence]| {
        due_notices_with(&rows, s, &sites, NOW, None)
            .notices
            .iter()
            .map(|n| n.key.clone())
            .collect::<Vec<_>>()
    };
    // one alert class everywhere
    let all = silence(&["alert=offsite-missing"], NOW + DAY);
    assert_eq!(due(std::slice::from_ref(&all)), vec!["node-down:n3"]);
    // one class on one node: the other node still pages
    let one = silence(&["alert=offsite-missing", "node=3"], NOW + DAY);
    let mut left = due(std::slice::from_ref(&one));
    left.sort();
    assert_eq!(left, vec!["node-down:n3", "offsite-missing:n4"]);
    // a site: everything of the nodes standing there
    let site = silence(&["site=ams1"], NOW + DAY);
    assert_eq!(due(&[site]), vec!["offsite-missing:n4"]);
    // a matcher that matches nothing silences nothing
    assert_eq!(due(&[silence(&["node=99"], NOW + DAY)]).len(), 3);
    // `n3` and `3` name the same node
    assert_eq!(
        Matcher::parse("node=n3").unwrap(),
        Matcher::parse("node=3").unwrap()
    );
}

#[test]
fn a_silenced_page_pages_on_the_first_evaluation_after_its_silence_ends() {
    let open = row(1, &Alert::of_node(Class::OffsiteMissing, 3, 1), NOW);
    let sites = std::collections::BTreeMap::new();
    let s = silence(&["alert=offsite-missing"], NOW + HOUR);
    let at = |t: i64| {
        due_notices_with(
            std::slice::from_ref(&open),
            std::slice::from_ref(&s),
            &sites,
            t,
            None,
        )
        .notices
        .len()
    };
    assert_eq!(at(NOW), 0);
    assert_eq!(at(NOW + HOUR - 1), 0);
    assert_eq!(at(NOW + HOUR), 1, "ended: it pages again");
    // expired early (`silence expire`): its end moves to now
    let mut early = s.clone();
    early.ends_at = NOW + 60;
    assert_eq!(
        due_notices_with(
            std::slice::from_ref(&open),
            &[early],
            &sites,
            NOW + 60,
            None
        )
        .notices
        .len(),
        1
    );
}

#[test]
fn a_silence_needs_a_known_matcher_a_reason_and_an_end_within_ninety_days() {
    let m = || vec![Matcher::parse("alert=offsite-missing").unwrap()];
    assert_eq!(MAX_SILENCE_SECS.to_i64(), 90 * DAY);
    assert!(Silence::new(1, m(), NOW, Secs::new(90 * DAY as u64), "why", "who").is_ok());
    assert!(
        Silence::new(1, m(), NOW, Secs::new(90 * DAY as u64 + 1), "why", "who").is_err(),
        "over the cap"
    );
    assert!(
        Silence::new(1, m(), NOW, Secs::ZERO, "why", "who").is_err(),
        "no end"
    );
    assert_eq!(
        Secs::from_i64(-5),
        None,
        "an end in the past is no duration"
    );
    assert!(
        Silence::new(1, m(), NOW, Secs::new(DAY as u64), "  ", "who").is_err(),
        "no reason"
    );
    assert!(
        Silence::new(1, m(), NOW, Secs::new(DAY as u64), "why", "").is_err(),
        "no author"
    );
    assert!(
        Silence::new(1, vec![], NOW, Secs::new(DAY as u64), "why", "who").is_err(),
        "it would silence everything"
    );
    assert!(Matcher::parse("alert=no-such-alert").is_err());
    assert!(Matcher::parse("colour=red").is_err());
    assert!(Matcher::parse("node=seven").is_err());
    assert!(Matcher::parse("alert").is_err());
    assert!(Matcher::parse("site=ams1").is_ok());
    assert!(Matcher::parse("severity=critical").is_ok());
    assert!(Matcher::parse("severity=loud").is_err());
}

#[test]
fn a_mute_is_a_silence_on_class_node_and_block() {
    let m = Mute {
        class: Class::NodeDown,
        node: Some(3),
        block: None,
        until: NOW + HOUR,
    };
    let s = Silence::from(&m);
    assert_eq!(s.ends_at, NOW + HOUR);
    assert_eq!(
        s.matchers,
        vec![
            Matcher::parse("alert=node-down").unwrap(),
            Matcher::parse("node=3").unwrap()
        ]
    );
    let open = row(1, &Alert::of_node(Class::NodeDown, 3, 1), NOW);
    assert!(due_notices(std::slice::from_ref(&open), &[m], NOW, None)
        .notices
        .is_empty());
}

/// TESTREVIEW27 (alerts_tests.rs:997): the hour's notices are used up (thirty went out) and a
/// critical page opens: it goes out at once; a warning beside it waits for the hour.
#[test]
fn a_critical_page_after_a_full_hour_is_sent() {
    let mut rows: Vec<PageRow> = (100..130)
        .map(|n| PageRow {
            delivered_at: Some(NOW - 600),
            ..row(n, &Alert::of_node(Class::DiskFailed, n, 2), NOW - 900)
        })
        .collect();
    let down = Alert::of_block(Class::BlockDown, 7);
    assert_eq!(Class::BlockDown.rule().severity, Severity::Critical);
    rows.push(row(1, &down, NOW));
    rows.push(row(2, &Alert::of_node(Class::DiskFailed, 1, 7), NOW));
    let due = due_notices(&rows, &[], NOW, Some(NOW - 60));
    let sent: Vec<&Notice> = due
        .notices
        .iter()
        .filter(|n| n.class != Class::More)
        .collect();
    assert_eq!(sent.len(), 1, "{:?}", due.notices);
    assert_eq!(sent[0].class, Class::BlockDown);
    assert_eq!(due.held, 1, "the warning waits for the hour");
}

/// ENTERPRISE27 M39 (ARCH27 C49): nothing paged on what customers see. The block's leader writes
/// its S3 requests, server errors and p99 every 5 minutes (block_stats); a block that fails 5% or
/// more of at least 200 requests over 15 minutes pages critical, one whose every sample's p99 was
/// 2 s or more pages a warning. A quiet block's single failure, one slow sample, or the client's
/// own errors (not counted as errors) page nobody.
#[test]
fn m39_a_block_failing_or_slow_for_its_customers_pages() {
    let w = |requests, errors, p99_min_ms, samples| {
        Some(S3Window {
            requests,
            errors,
            p99_min_ms,
            samples,
        })
    };
    let mut f = healthy(2, 1);
    f.blocks[0].s3 = w(1_000, 49, 300, 3);
    assert!(keys(&f).is_empty(), "4.9% of the requests: {:?}", keys(&f));
    f.blocks[0].s3 = w(1_000, 50, 300, 3);
    assert_eq!(keys(&f), strings(&["s3-errors:b1"]));
    let r = Class::S3Errors.rule();
    assert_eq!(
        (r.severity, r.subject, r.event),
        (Severity::Critical, SubjectKind::Block, false)
    );
    f.blocks[0].s3 = w(S3_MIN_REQUESTS - 1, S3_MIN_REQUESTS - 1, 300, 3);
    assert!(keys(&f).is_empty(), "a quiet block's failures alone");
    f.blocks[0].s3 = w(1_000, 0, S3_P99_MS.get() as i64, 3);
    assert_eq!(keys(&f), strings(&["s3-latency:b1"]));
    assert_eq!(Class::S3Latency.rule().severity, Severity::Warning);
    f.blocks[0].s3 = w(1_000, 0, S3_P99_MS.get() as i64 - 1, 3);
    assert!(keys(&f).is_empty(), "one sample under 2 s");
    f.blocks[0].s3 = w(1_000, 0, 9_000, 1);
    assert!(keys(&f).is_empty(), "a single slow sample");
    f.blocks[0].s3 = w(1_000, 100, 9_000, 3);
    assert_eq!(keys(&f), strings(&["s3-errors:b1", "s3-latency:b1"]));
    f.blocks[0].s3 = None;
    assert!(keys(&f).is_empty(), "no sample says nothing");
}

/// ENTERPRISE27 n19: the daily report's notice went out only when an operator ran
/// `azctl report --discord`. The watcher sends it once a day from 07:00 UTC while servers are
/// registered: not before, not twice the same day, again the next day.
#[test]
fn n19_the_daily_report_notice_goes_out_once_a_day_from_seven() {
    let mut f = healthy(2, 1);
    // hours pass without heartbeats here: only the report's own key is looked at
    let keys = |f: &Facts| -> Vec<String> {
        keys(f)
            .into_iter()
            .filter(|k| k == "daily-report")
            .collect()
    };
    assert_eq!(NOW % DAY, 0, "the tests' clock stands at midnight");
    f.now = NOW + DAILY_REPORT_SECS_OF_DAY - 1;
    assert!(keys(&f).is_empty(), "not before 07:00: {:?}", keys(&f));
    f.now = NOW + DAILY_REPORT_SECS_OF_DAY;
    assert_eq!(keys(&f), strings(&["daily-report"]));
    let r = Class::DailyReport.rule();
    assert_eq!((r.severity, r.event), (Severity::Notice, true));
    // sent at 07:01: nothing more that day
    f.service.daily_report_at = Some(NOW + DAILY_REPORT_SECS_OF_DAY + 60);
    f.now = NOW + 20 * HOUR;
    assert!(keys(&f).is_empty(), "once a day");
    // the next day from 07:00 again; yesterday's 06:00 report does not count for today
    f.now = NOW + DAY + DAILY_REPORT_SECS_OF_DAY + 5;
    assert_eq!(keys(&f), strings(&["daily-report"]));
    f.service.daily_report_at = Some(NOW + DAY + 6 * HOUR);
    assert_eq!(
        keys(&f),
        strings(&["daily-report"]),
        "sent before 07:00 by hand"
    );
    // nothing to report on without servers
    f.nodes.clear();
    assert!(!keys(&f).iter().any(|k| k == "daily-report"));
}

/// ENTERPRISE27 M40: nobody asked the blocks' addresses from outside: servers that report fine
/// behind a broken load balancer, DNS record or firewall paged nothing. The watcher's probe of a
/// block's address that failed in two runs in a row pages critical; one lost answer pages nobody,
/// an answer ends it, a run without a probe keeps what the last one found.
#[test]
fn m40_a_block_address_that_does_not_answer_from_outside_pages() {
    let mut f = healthy(2, 1);
    f.blocks[0].probe = Some(false);
    let marks = advance_marks(&mut f, &[]);
    assert_eq!(f.blocks[0].unreachable_since, Some(NOW), "first failure");
    assert!(keys(&f).is_empty(), "one failed run pages nobody");
    let mut g = later(&f, 5 * MIN);
    g.blocks[0].probe = Some(false);
    let marks2 = advance_marks(&mut g, &marks);
    assert_eq!(
        g.blocks[0].unreachable_since,
        Some(NOW),
        "since the first failure"
    );
    assert_eq!(keys(&g), strings(&["endpoint-unreachable:b1"]));
    let r = Class::EndpointUnreachable.rule();
    assert_eq!(
        (r.severity, r.subject),
        (Severity::Critical, SubjectKind::Block)
    );
    // a run that could not probe keeps the failure
    let mut h = later(&g, 5 * MIN);
    h.blocks[0].probe = None;
    let marks3 = advance_marks(&mut h, &marks2);
    assert_eq!(keys(&h), strings(&["endpoint-unreachable:b1"]));
    // an answer ends it, and its mark goes
    let mut k = later(&h, 5 * MIN);
    k.blocks[0].probe = Some(true);
    let marks4 = advance_marks(&mut k, &marks3);
    assert!(keys(&k).is_empty(), "{:?}", keys(&k));
    assert!(
        !marks4.iter().any(|m| m.key.starts_with(PROBE_MARK)),
        "{marks4:?}"
    );
    // a block that is down pages block-down; its silent address says nothing more
    let mut d = g.clone();
    for n in d.nodes.iter_mut() {
        n.reported_at = Some(NOW - DAY);
    }
    let k = keys(&d);
    assert!(k.iter().any(|x| x == "block-down:b1"), "{k:?}");
    assert!(
        !k.iter().any(|x| x.starts_with("endpoint-unreachable")),
        "{k:?}"
    );
}

/// M40: the token server's own address, asked from outside each run (its TOKEN_URL): two
/// failed runs in a row page critical, an answer ends it, not asked keeps what was found.
#[test]
fn m40_a_token_server_that_does_not_answer_at_its_address_pages() {
    let mut f = healthy(2, 1);
    f.service.token_probe = Some(false);
    let marks = advance_marks(&mut f, &[]);
    assert!(keys(&f).is_empty(), "one failed run");
    let mut g = later(&f, 5 * MIN);
    g.service.token_probe = Some(false);
    let marks = advance_marks(&mut g, &marks);
    assert_eq!(g.service.token_unreachable_since, Some(NOW));
    assert_eq!(keys(&g), strings(&["token-server-unreachable"]));
    assert_eq!(
        Class::TokenServerUnreachable.rule().severity,
        Severity::Critical
    );
    let mut h = later(&g, 5 * MIN);
    h.service.token_probe = None;
    let marks = advance_marks(&mut h, &marks);
    assert_eq!(keys(&h), strings(&["token-server-unreachable"]));
    let mut k = later(&h, 5 * MIN);
    k.service.token_probe = Some(true);
    let marks = advance_marks(&mut k, &marks);
    assert!(keys(&k).is_empty());
    assert!(!marks.iter().any(|m| m.key == TOKEN_PROBE_MARK));
}

// ---- X-AR3-ND1: a page of a class this build does not know ------------------------------------

/// X-AR3-ND1: a page a newer watcher (or azctl) opened with a class this build does not know was a page
/// "from before the alerts" and `reconcile` resolved it quietly - a Worker rolled back (it is deployed
/// apart from azctl) closed live pages of newer classes without a word. It stays open now, whatever the
/// rules of this build want, and a row that stores no words is never noticed (one that stores them is told by
/// them, X-DELTA-NODE6-8); a page from before the alerts still closes, in the same run.
#[test]
fn x_ar3_nd1_a_page_of_a_class_this_build_does_not_know_stays_open_and_is_never_resolved() {
    let unknown = PageRow {
        id: 1,
        key: "zz-newer:n7".into(),
        class: PageClass::Unknown("zz-newer".into()),
        node: Some(7),
        opened_at: NOW - DAY,
        ..Default::default()
    };
    let legacy = PageRow {
        id: 2,
        key: "block:b1:down".into(),
        class: PageClass::Legacy,
        opened_at: NOW - DAY,
        ..Default::default()
    };
    assert_eq!(
        reconcile(std::slice::from_ref(&unknown), &[], NOW),
        vec![],
        "no rule of this build wants it, and none can say its condition is gone"
    );
    assert_eq!(
        reconcile(&[unknown.clone(), legacy], &[], NOW),
        vec![Step::Resolve { id: 2 }],
        "a page from before the alerts closes beside it"
    );
    // a day later, still open: no age closes it
    assert_eq!(
        reconcile(std::slice::from_ref(&unknown), &[], NOW + 30 * DAY),
        vec![]
    );
    // the row stores no words: nothing is sent for it, opening or all-clear
    assert!(due_notices(&[unknown], &[], NOW, None).notices.is_empty());
}

/// X-AR3-ND1: the class column is known, from before the alerts (null), or unknown (any other text,
/// an empty one too: a page from before the alerts holds a null, never an empty string).
#[test]
fn x_ar3_nd1_a_class_column_is_known_legacy_or_unknown() {
    assert_eq!(
        PageClass::of_column(Some("node-down")),
        PageClass::Known(Class::NodeDown)
    );
    assert_eq!(PageClass::of_column(None), PageClass::Legacy);
    assert_eq!(
        PageClass::of_column(Some("zz-newer")),
        PageClass::Unknown("zz-newer".into())
    );
    assert_eq!(
        PageClass::of_column(Some("")),
        PageClass::Unknown(String::new())
    );
    assert_eq!(
        PageClass::of_column(Some("node-down")).known(),
        Some(Class::NodeDown)
    );
    assert_eq!(PageClass::Legacy.known(), None);
    assert_eq!(PageClass::Unknown("x".into()).known(), None);
    assert_eq!(PageClass::default(), PageClass::Legacy);
}

// ---- X-AR2-A2: a boot row explains a node's silence only when its node signed it -----------------------

/// The four shapes of `node_boot` that set `explains_silence` before: node 1 of `healthy(2, 1)` is silent
/// and its boot rows say why. Each case is the facts of one shape and the node's own signed rows that
/// would back it (what a watcher holding a signed `node_boot` would verify).
struct Shape {
    name: &'static str,
    facts: Facts,
    /// The page the boot itself opens beside (or instead of) `node-down`.
    page: &'static str,
}

fn node_boot_shapes() -> Vec<Shape> {
    let silent = |mut f: Facts, ago: i64| {
        f.nodes[0].reported_at = Some(NOW - ago);
        f
    };
    // an unsigned row of a crash loop 5 minutes ago: init may still be rolling back
    let mut crash = healthy(2, 1);
    crash.nodes[0].crash_rollback_at = Some(NOW - 5 * MIN);
    // the newest boot is the crash-looped one itself
    let mut newest = healthy(2, 1);
    newest.nodes[0].crash_rollback_at = Some(NOW - 4 * HOUR);
    if let Some(b) = newest.nodes[0].boot.as_mut() {
        b.upgrade = mark(UpgradeMark::Rollback(b.release.clone()));
    }
    let mut pending = healthy(2, 1);
    if let Some(b) = pending.nodes[0].boot.as_mut() {
        b.upgrade = mark(UpgradeMark::Pending("v2".into()));
        b.phase = "s3d-started".into();
        b.started_at = NOW - 16 * MIN;
    }
    let mut handover = healthy(2, 1);
    if let Some(b) = handover.nodes[0].boot.as_mut() {
        b.upgrade = mark(UpgradeMark::Handover("v2".into()));
        b.phase = "stopping".into();
        b.updated_at = NOW - 20 * MIN;
    }
    let mut stopped = healthy(2, 1);
    if let Some(b) = stopped.nodes[0].boot.as_mut() {
        b.upgrade = None;
        b.phase = "disks".into();
        b.started_at = NOW - 16 * MIN;
    }
    vec![
        Shape {
            name: "a crash loop 5 minutes ago",
            facts: silent(crash, 11 * MIN),
            page: "crash-loop-rollback:n1",
        },
        Shape {
            name: "the newest boot is the crash-looped one",
            facts: silent(newest, 11 * MIN),
            page: "crash-loop-rollback:n1",
        },
        Shape {
            name: "an update that does not serve",
            facts: silent(pending, 16 * MIN),
            page: "upgrade-stuck:n1",
        },
        Shape {
            name: "a hand-over no boot followed",
            facts: silent(handover, 20 * MIN),
            page: "upgrade-stuck:n1",
        },
        Shape {
            name: "a boot that stopped half way",
            facts: silent(stopped, 16 * MIN),
            page: "boot-stuck:n1",
        },
    ]
}

/// `boot`, a row naming `named`, signed with `signer`'s key and opened as node `opened_as`'s with the
/// `sign_pubkey` of `key_of`: what a watcher that holds a signed `node_boot` does with it.
fn proof_of(
    named: i64,
    opened_as: i64,
    boot: &BootFacts,
    signer: &Seed,
    key_of: &Seed,
) -> Result<VerifiedBoot, Refused> {
    let key = NodeSignKey::for_test(
        opened_as as u64,
        crate::b64(key_of.identity().verifying_key().as_bytes()),
    );
    let signed = NodeSigned::sign(
        BootReport {
            node_id: named as u64,
            boot: boot.clone(),
        },
        signer,
    );
    VerifiedBoot::verify(signed, &key)
}

/// The rows of `facts`' first node as its own signed proofs: the newest boot, and the crash-looped one
/// when the facts have a crash time.
fn own_proofs(f: &mut Facts, seed: &Seed) {
    let n = &mut f.nodes[0];
    n.proofs.boot = n
        .boot
        .as_ref()
        .and_then(|b| proof_of(n.id, n.id, b, seed, seed).ok());
    n.proofs.crash = n.crash_rollback_at.and_then(|at| {
        let crashed = BootFacts {
            boot_id: "boot-before".into(),
            started_at: at - 600,
            updated_at: at,
            phase: "stopping".into(),
            release: "v2".into(),
            upgrade: mark(UpgradeMark::Rollback("v2".into())),
            clock_ok: true,
            dropped: 0,
        };
        proof_of(n.id, n.id, &crashed, seed, seed).ok()
    });
}

/// X-AR2-A2 (RED per shape): the four unsigned `node_boot` shapes - a crash loop, an update that does not
/// serve, a hand-over no boot followed, a boot that stopped half way - each set `explains_silence` and so
/// covered `node-down`. A node token can write any node's row: a forged `pending:` row for node Y, newest
/// by `updated_at`, silenced Y's silence page for as long as Y stayed dead. An unsigned row of each shape
/// explains NOTHING now: the node that is down pages as `node-down`, its boot's own page stands beside it,
/// and the run says the row was ignored.
#[test]
fn x_ar2_a2_an_unsigned_row_of_each_shape_does_not_silence_a_node_that_is_down() {
    for shape in node_boot_shapes() {
        let eval = evaluate_all(&shape.facts);
        let keys = {
            let mut k: Vec<String> = eval.alerts.iter().map(Alert::key).collect();
            k.sort();
            k
        };
        assert!(
            keys.contains(&"node-down:n1".to_string()),
            "{}: the unsigned row silenced the node that is down: {keys:?}",
            shape.name
        );
        assert!(
            keys.contains(&shape.page.to_string()),
            "{}: the boot's own page stands: {keys:?}",
            shape.name
        );
        assert_eq!(
            eval.problems().len(),
            1,
            "{}: the ignored row is a problem of the run: {:?}",
            shape.name,
            eval.problems()
        );
        assert!(
            eval.problems()[0]
                .text
                .starts_with("unsigned boot row ignored for node 1"),
            "{}: {:?}",
            shape.name,
            eval.problems()
        );
    }
}

/// X-AR2-A2: the same facts with the node's own signed rows verified: the boot explains the silence, so
/// `node-down` stands back for the boot's page, as it did for the unsigned row, and nothing is ignored.
#[test]
fn x_ar2_a2_a_correctly_signed_row_of_each_shape_does_explain_the_silence() {
    for mut shape in node_boot_shapes() {
        own_proofs(&mut shape.facts, &Seed([1; 32]));
        let eval = evaluate_all(&shape.facts);
        let keys: Vec<String> = eval.alerts.iter().map(Alert::key).collect();
        assert!(
            !keys.contains(&"node-down:n1".to_string()),
            "{}: a row the node signed explains its silence: {keys:?}",
            shape.name
        );
        assert!(
            keys.contains(&shape.page.to_string()),
            "{}: {keys:?}",
            shape.name
        );
        assert!(
            eval.problems().is_empty(),
            "{}: {:?}",
            shape.name,
            eval.problems()
        );
    }
}

/// X-AR2-A2: what is not the node's own word explains nothing. Node 2 signs a row about node 1 (node 1's key
/// does not open it); node 1's own row opened with node 2's key; a row node 2 signed naming node 1 read as
/// node 2's (not its word). And a VALID row of node 1's - of a healthy boot, replayed while the unsigned
/// newest row says an update is stuck - explains nothing either: the decision reads the verified content,
/// never the unsigned columns beside it; likewise a verified crash row from hours ago behind an unsigned
/// one that says "5 minutes ago".
#[test]
fn x_ar2_a2_a_signed_row_of_another_node_or_of_another_boot_does_not_silence_a_node() {
    let (one, two) = (Seed([1; 32]), Seed([2; 32]));
    let f = node_boot_shapes().remove(2).facts;
    let boot = f.nodes[0].boot.clone().expect("a boot");
    assert_eq!(
        proof_of(1, 1, &boot, &two, &one),
        Err(Refused::BadSignature),
        "node 2's signature on a row about node 1, opened with node 1's key"
    );
    assert_eq!(
        proof_of(1, 1, &boot, &one, &two),
        Err(Refused::BadSignature),
        "node 1's row opened with node 2's key"
    );
    assert_eq!(
        proof_of(1, 2, &boot, &two, &two),
        Err(Refused::NamesAnotherNode),
        "a row that names node 1, signed by node 2, is not node 2's word"
    );
    // none of the three is a proof: node-down stands, beside the update's page
    let keys = |f: &Facts| {
        let mut k: Vec<String> = evaluate(f).iter().map(Alert::key).collect();
        k.sort();
        k
    };
    assert_eq!(keys(&f), strings(&["node-down:n1", "upgrade-stuck:n1"]));
    // a valid row of node 1's own, of a healthy boot, held while the unsigned row says otherwise
    let serving = BootFacts {
        phase: PHASE_SERVING.into(),
        upgrade: None,
        ..boot.clone()
    };
    let mut replay = f.clone();
    replay.nodes[0].proofs.boot = Some(proof_of(1, 1, &serving, &one, &one).expect("signed"));
    assert_eq!(
        keys(&replay),
        strings(&["node-down:n1", "upgrade-stuck:n1"]),
        "a verified boot that serves explains no silence"
    );
    // a verified crash row of hours ago behind an unsigned one of 5 minutes ago
    let mut crash = node_boot_shapes().remove(0).facts;
    let old = BootFacts {
        boot_id: "boot-before".into(),
        started_at: NOW - 4 * HOUR - 600,
        updated_at: NOW - 4 * HOUR,
        phase: "stopping".into(),
        release: "v2".into(),
        upgrade: mark(UpgradeMark::Rollback("v2".into())),
        clock_ok: true,
        dropped: 0,
    };
    crash.nodes[0].proofs.crash = Some(proof_of(1, 1, &old, &one, &one).expect("signed"));
    assert!(
        keys(&crash).contains(&"node-down:n1".to_string()),
        "a crash of hours ago is no explanation of this silence: {:?}",
        keys(&crash)
    );
}

// ---- X-AR3-ND2 / X-AR3-N9: a count a node did not report is unknown, never "0 missing" ----------------

/// X-AR3-ND2: `facts_from` read the repair counts with `unwrap_or(0)`, so a node that did not report a
/// count, or could not read its own, was "0 missing" to the rules while the rollout gate read the same
/// `None` as "no count: blocked". The rules stand on nothing they were not told: `repair-stuck` never pages
/// for an unknown count and the mark of the repair it watches stays as it was (neither progress nor an end);
/// a reporting node whose counts are unknown is a problem of the run.
#[test]
fn x_ar3_nd2_an_unknown_repair_count_never_pages_repair_stuck_and_keeps_the_mark() {
    for unknown in [Count::NotReported, Count::Unreadable] {
        let mut f = healthy(2, 1);
        f.nodes[2].missing_pieces = unknown;
        f.nodes[2].repair_progress_at = Some(NOW - 3 * HOUR);
        let eval = evaluate_all(&f);
        assert!(
            !eval.alerts.iter().any(|a| a.class == Class::RepairStuck),
            "{unknown:?}: no repair-stuck page stands on a count nobody read"
        );
        assert_eq!(eval.unknown_repair.len(), 1, "{unknown:?}");
        assert_eq!(eval.unknown_repair[0].node, 3);
        let says = eval
            .problems()
            .iter()
            .any(|p| p.text.starts_with("node 3:"));
        assert!(says, "{unknown:?}: {:?}", eval.problems());
        // the mark: a repair that was under way is neither finished nor moving
        let mark = Mark {
            key: format!("{REPAIR_MARK}3"),
            tag: String::new(),
            value: 5,
            at: NOW - 3 * HOUR,
        };
        let mut g = healthy(2, 1);
        g.nodes[2].missing_pieces = unknown;
        let after = advance_marks(&mut g, std::slice::from_ref(&mark));
        assert!(
            after.contains(&mark),
            "{unknown:?}: the mark was dropped: {after:?}"
        );
        assert_eq!(
            g.nodes[2].repair_progress_at,
            Some(NOW - 3 * HOUR),
            "{unknown:?}"
        );
    }
    // the same node with the count KNOWN pages: the control
    let mut f = healthy(2, 1);
    f.nodes[2].missing_pieces = Count::Known(5);
    f.nodes[2].repair_progress_at = Some(NOW - 3 * HOUR);
    assert!(keys(&f).contains(&"repair-stuck:n3".to_string()));
    // and a node that is silent has no repair counts to be blind to: only its silence
    let mut silent = healthy(2, 1);
    silent.nodes[2].missing_pieces = Count::NotReported;
    silent.nodes[2].reported_at = Some(NOW - HOUR);
    assert!(evaluate_all(&silent).unknown_repair.is_empty());
}

// ---- P2-TS5: every class fires from some fixture --------------------------------------------------------

/// The healthy facts of a 2+1 block with `set` applied: the one thing wrong that a rule reads.
fn wrong(set: impl FnOnce(&mut Facts)) -> Facts {
    let mut f = healthy(2, 1);
    set(&mut f);
    f
}

/// A fixture for each class that [`everything_wrong`] leaves quiet (REVIEW28 P2-TS5): the other 29 fire there,
/// and `Test` and `More` are no rule's (the CLI opens a test page, the rate limit sends its summary).
fn fixtures_of_the_quiet_classes() -> Vec<(Class, Facts)> {
    let ago = Some(NOW - HOUR);
    let db = |t: i64| Some(UnixSecs::<crate::units::DbClock>::new(t));
    let capacity = |growth: bool, fill: bool, closed: i64| {
        wrong(move |f| {
            f.service.capacity = Some(CapacityFacts {
                at: NOW - 60,
                growth,
                fill,
                closed,
            })
        })
    };
    vec![
        // two failed disks on the one node that fails: a second problem beside the first
        (
            Class::BlockSecondFault,
            wrong(|f| f.nodes[0].failed_disks = 2),
        ),
        (
            Class::NodeDown,
            wrong(|f| f.nodes[0].reported_at = Some(NOW - 30 * MIN)),
        ),
        (Class::PgAtRisk, wrong(|f| f.nodes[0].pg_at_risk_at = ago)),
        (
            Class::MapRefused,
            wrong(|f| f.nodes[0].map_refused_at = ago),
        ),
        (
            Class::DiskAttention,
            wrong(|f| f.nodes[0].disk_attention_at = ago),
        ),
        (
            Class::DisksServerWide,
            wrong(|f| f.nodes[0].disks_server_wide_at = ago),
        ),
        (
            Class::DisksMissing,
            wrong(|f| f.nodes[0].disks_missing_at = ago),
        ),
        (
            Class::MetaCorrupt,
            wrong(|f| f.nodes[0].meta_corrupt_at = ago),
        ),
        (
            Class::MetaDiskFull,
            wrong(|f| f.nodes[0].meta_disk_full_at = ago),
        ),
        (Class::TlsPin, wrong(|f| f.nodes[0].tls_pin_at = ago)),
        (
            Class::OffsiteLag,
            wrong(|f| f.nodes[0].offsite_lag_at = ago),
        ),
        (
            Class::OffsiteMissing,
            wrong(|f| f.nodes[0].offsite_missing_at = ago),
        ),
        (
            Class::OffsiteGap,
            wrong(|f| f.nodes[0].offsite_gap_at = ago),
        ),
        (
            Class::OffsiteUnreadable,
            wrong(|f| f.nodes[0].offsite_unreadable_at = db(NOW - HOUR)),
        ),
        (
            Class::OffsitePurgeBurst,
            wrong(|f| f.nodes[0].offsite_purge_burst_at = db(NOW - HOUR)),
        ),
        (
            Class::SchemaBehind,
            wrong(|f| f.nodes[0].schema_behind_at = db(NOW - HOUR)),
        ),
        (
            Class::OffsiteSnapshotStale,
            wrong(|f| f.nodes[0].offsite_snapshot_stale_at = db(NOW - HOUR)),
        ),
        (
            Class::RestoreAltered,
            wrong(|f| f.nodes[0].restore_altered_at = db(NOW - HOUR)),
        ),
        (
            Class::RestoreUnreported,
            wrong(|f| f.service.restore_unreported_at = Some(UnixSecs::new(NOW - HOUR))),
        ),
        (
            Class::MemoryUnread,
            wrong(|f| f.nodes[0].conditions.memory_unread_since = Some(NOW - HOUR)),
        ),
        (
            Class::OperatorOrders,
            wrong(|f| f.nodes[0].operator_orders_at = ago),
        ),
        (Class::CapacityGrowth, capacity(true, false, 0)),
        (Class::TierFill, capacity(false, true, 0)),
        (Class::TierClosed, capacity(false, false, 1)),
        (
            Class::PaymentReversal,
            wrong(|f| f.service.open_reversals = Some(1)),
        ),
        (
            Class::LatePayment,
            wrong(|f| f.service.late_payments = Some(1)),
        ),
        (
            Class::CertUnknown,
            wrong(|f| f.service.ct_unknown = Some(1)),
        ),
        // from 07:00 UTC on, while there are servers to report on
        (Class::DailyReport, later(&healthy(2, 1), 8 * HOUR)),
        (
            Class::TokenServerUnreachable,
            wrong(|f| f.service.token_unreachable_since = ago),
        ),
        (
            Class::MoveSweepPending,
            wrong(|f| f.blocks[0].move_sweep_pending_since = ago),
        ),
        (
            Class::MoveFrozen,
            wrong(|f| f.blocks[0].move_frozen_since = Some(NOW - 2 * HOUR)),
        ),
        (
            Class::S3Errors,
            wrong(|f| {
                f.blocks[0].s3 = Some(S3Window {
                    requests: 1_000,
                    errors: 100,
                    p99_min_ms: 100,
                    samples: 3,
                })
            }),
        ),
        (
            Class::S3Latency,
            wrong(|f| {
                f.blocks[0].s3 = Some(S3Window {
                    requests: 10,
                    errors: 0,
                    p99_min_ms: 3_000,
                    samples: 3,
                })
            }),
        ),
        (
            Class::EndpointUnreachable,
            wrong(|f| f.blocks[0].unreachable_since = ago),
        ),
    ]
}

/// REVIEW28 P2-TS5: `every_rule_fires_on_its_fixture_and_covered_alerts_stay_quiet` fired 29 of the classes and
/// nothing walked [`Class::ALL`], so a class whose rule stopped firing (or was never reachable) passed. Every
/// class fires from a fixture here - `everything_wrong`'s or one of its own - or is the planner's: the CLI's
/// test page and the rate limit's summary.
#[test]
fn p2_ts5_walking_class_all_every_class_fires_from_a_fixture() {
    let loud: Vec<Class> = evaluate(&everything_wrong())
        .iter()
        .map(|a| a.class)
        .collect();
    let quiet = fixtures_of_the_quiet_classes();
    let mut listed: Vec<Class> = Vec::new();
    for (class, facts) in &quiet {
        assert!(!listed.contains(class), "{}: two fixtures", class.id());
        listed.push(*class);
        assert!(
            !loud.contains(class),
            "{} fires in `everything_wrong` already: one fixture is enough",
            class.id()
        );
        assert!(
            evaluate(facts).iter().any(|a| a.class == *class),
            "{}: its fixture does not fire it: {:?}",
            class.id(),
            keys(facts)
        );
    }
    for class in Class::ALL {
        let by_a_rule = loud.contains(&class) || listed.contains(&class);
        let by_the_planner = matches!(class, Class::Test | Class::More);
        assert!(
            by_a_rule || by_the_planner,
            "{}: no fixture fires it",
            class.id()
        );
        assert!(
            !(by_a_rule && by_the_planner),
            "{}: a rule fires it after all: move it out of the planner's two",
            class.id()
        );
    }
    // the planner's two, through the path that sends them
    let test_page = Alert::plain(Class::Test);
    let due = due_notices(&[row(1, &test_page, NOW)], &[], NOW, None);
    assert!(
        due.notices.iter().any(|n| n.class == Class::Test),
        "{:?}",
        due.notices
    );
    let many: Vec<PageRow> = (1..=15)
        .map(|n| row(n, &Alert::of_node(Class::DiskFailed, n, 1), NOW))
        .collect();
    assert!(
        due_notices(&many, &[], NOW, None)
            .notices
            .iter()
            .any(|n| n.class == Class::More),
        "the rate limit's summary"
    );
}

// ---- LANE-N1-2, X-AR6-e9b1bdba-3 ------------------------------------------------------------------------

/// LANE-N1-2: since b8c6c432 a halt freezes the way forward only and a rollback the release key allowed is still
/// followed, but the three todo texts that send the operator to halt said only "halt the rollout" - as if it froze
/// the way back too. They say what a halt does now.
#[test]
fn lane_n1_2_the_todo_texts_that_send_the_operator_to_halt_say_what_a_halt_does() {
    for class in [
        Class::UpgradeStuck,
        Class::UpgradeRolledBack,
        Class::CrashLoopRollback,
    ] {
        let todo = class.rule().todo;
        assert!(
            todo.contains("`azctl rollout halt`"),
            "{}: {todo}",
            class.id()
        );
        assert!(
            todo.contains("the way forward stops"),
            "{}: a halt stops the way forward: {todo}",
            class.id()
        );
        assert!(
            todo.contains("a rollback the release key allowed is still followed")
                || todo.contains("the way back stays open"),
            "{}: the way back is open under a halt: {todo}",
            class.id()
        );
    }
}

/// X-AR6-e9b1bdba-3: "the 15-minute window plus one 5-minute sample" was a literal `mins(20)`, again in two RULES
/// texts and the docs. It is the two constants it is made of, and the texts say its minutes.
#[test]
fn x_ar6_e9b1bdba_3_the_datacenter_cover_is_the_window_plus_one_sample_and_the_texts_say_so() {
    assert_eq!(
        DC_COVER_SECS.get(),
        S3_WINDOW_SECS.get() + BLOCK_STATS_PERIOD.get()
    );
    let minutes = DC_COVER_SECS.get() / 60;
    for class in [Class::S3Errors, Class::S3Latency] {
        let when = class.rule().when;
        assert!(
            when.contains(&format!("nor for {minutes} minutes after")),
            "{}: the text and the cover differ ({minutes} minutes): {when}",
            class.id()
        );
    }
}

// ---- X-AR6-f69c344c-4: the status page keeps a joining server -------------------------------------------

/// X-AR6-f69c344c-4: the P2-14 exclusion sat in the view that also feeds `status.json`, so a server registered
/// less than an hour ago without a heartbeat was missing from the page's `nodes` for that hour (it used to show
/// `up: false, heartbeat_age: null`). The page lists it with `joining: true`; no verdict counts it, the rules'
/// view leaves it out as before.
#[test]
fn x_ar6_f69c344c_4_a_joining_server_is_on_the_status_page_and_in_no_verdict() {
    let mut f = healthy(1, 0);
    f.nodes.push(NodeFacts {
        reported_at: None,
        created_at: UnixSecs::new(NOW - 10 * MIN),
        ..node(2, 1)
    });
    let doc = crate::watcher::status_json(&f.status_health(), NOW, Secs::new(120));
    let nodes = doc["blocks"][0]["nodes"].as_array().expect("nodes");
    assert_eq!(nodes.len(), 2, "the new server is on the page: {doc}");
    let new = nodes
        .iter()
        .find(|n| n["name"] == "secret-host-2.example.com")
        .expect("the new server");
    assert_eq!(new["joining"], true);
    assert_eq!(new["up"], false);
    assert!(new["heartbeat_age"].is_null(), "{new}");
    assert_eq!(nodes[0]["joining"], false);
    // no verdict counts it: the block is whole and the page says ok
    assert_eq!(doc["status"], "ok", "{doc}");
    assert_eq!(doc["blocks"][0]["can_serve"], true);
    assert_eq!(doc["blocks"][0]["failures"], 0);
    assert_eq!(doc["blocks"][0]["degraded"], false);
    // the rules' view still leaves it out, and nothing pages
    assert_eq!(f.health()[0].nodes.len(), 1);
    assert!(keys(&f).is_empty(), "{:?}", keys(&f));
    // a server past its hour is a member of the stripe on the page and in the verdict: down, and the block with it
    let mut late = healthy(1, 0);
    late.nodes.push(NodeFacts {
        reported_at: None,
        created_at: UnixSecs::new(NOW - 2 * HOUR),
        ..node(2, 1)
    });
    let doc = crate::watcher::status_json(&late.status_health(), NOW, Secs::new(120));
    let nodes = doc["blocks"][0]["nodes"].as_array().expect("nodes");
    assert_eq!(nodes.len(), 2);
    assert!(nodes.iter().all(|n| n["joining"] == false), "{doc}");
    assert!(doc["blocks"][0]["failures"].as_u64() >= Some(1), "{doc}");
}

// ---- X-AR2-C6: the clock of the registration time -------------------------------------------------------

/// X-AR2-C6: `nodes.created_at` is the operator's computer's time at `server add`, read by the Worker's clock. The
/// one place they meet names it, and the spans it is judged against (an hour, a day) are far past the clock error a
/// computer with a clock set within minutes has; a stamp ahead of the Worker is no age at all.
#[test]
fn x_ar2_c6_the_registration_age_is_the_one_place_the_operators_clock_meets_the_workers() {
    use crate::units::{Secs as S, WorkerClock};
    let at = UnixSecs::<WorkerClock>::new(NOW);
    let mut n = node(1, 1);
    n.created_at = UnixSecs::new(NOW - 90 * MIN);
    assert_eq!(n.registered_ago(at), S::new(90 * 60));
    n.created_at = UnixSecs::new(NOW + 10 * MIN);
    assert_eq!(
        n.registered_ago(at),
        S::ZERO,
        "an operator clock ahead: no age"
    );
    // the hour a joining server waits, with the operator's clock a few minutes off either way
    for skew in [-5 * MIN, 0, 5 * MIN] {
        let mut j = node(1, 1);
        j.reported_at = None;
        j.created_at = UnixSecs::new(NOW - 2 * HOUR + skew);
        assert!(
            !j.joining(UnixSecs::new(NOW)),
            "two hours is past the hour whatever the operator's clock ({skew} s)"
        );
        j.created_at = UnixSecs::new(NOW - 10 * MIN + skew);
        assert!(
            j.joining(UnixSecs::new(NOW)),
            "ten minutes is inside it ({skew} s)"
        );
    }
}

// ---- X-AR3-ND2: the failed-disk list ----------------------------------------------------------------------

/// X-AR3-ND2: `unwrap_or(0)` made a node whose heartbeat carries no list of failed disks a node with "no disk
/// failed". `disk-failed` is blind for it and the run says so; a reported empty list is a list.
#[test]
fn x_ar3_nd2_a_reporting_node_without_a_failed_disk_list_is_blind_for_disk_failed_and_the_run_says_so(
) {
    let mut f = healthy(2, 1);
    f.nodes[1].failed_disks_unreported = true;
    let eval = evaluate_all(&f);
    assert_eq!(eval.unreported_disks, vec![2]);
    let problems = eval.problems();
    assert!(
        problems.iter().any(|p| p
            .text
            .contains("node 2: it reports no list of failed disks")),
        "{problems:?}"
    );
    assert!(!keys(&f).contains(&"disk-failed:n2".to_string()));
    // the control: a reported list (an empty one: no disk failed) has none of it
    assert!(evaluate_all(&healthy(2, 1)).unreported_disks.is_empty());
    // a node that is silent has no list to be blind to: only its silence
    let mut silent = healthy(2, 1);
    silent.nodes[1].failed_disks_unreported = true;
    silent.nodes[1].reported_at = Some(NOW - HOUR);
    assert!(evaluate_all(&silent).unreported_disks.is_empty());
}

// ---- X-DELTA-NODE6-9: late money carries a count, tells the page again, and has a decision --------------

/// Late payments as the run's facts hold them: `count` wait, the oldest booked `oldest_days` days ago, the newest
/// is the event `newest`.
fn late_facts(count: i64, oldest_days: i64, newest: i64) -> Facts {
    let mut f = healthy(2, 1);
    f.service.late_payments = Some(count);
    f.service.late_oldest = Some(UnixSecs::<crate::units::WorkerClock>::new(
        NOW - oldest_days * DAY,
    ));
    f.service.late_newest = Some(newest);
    f
}

/// X-DELTA-NODE6-9: `late-payment` was one page without a number: the first late payment hid every later one.
/// The notice says how many wait and how long the oldest has waited, from the run's own facts and through the
/// page row, which is what the run sends.
#[test]
fn x_delta_node6_9_the_late_payment_notice_says_how_many_wait_and_how_long_the_oldest_has() {
    let f = late_facts(3, 2, 30);
    let tally = tally_of(Class::LatePayment, &f).expect("late payments wait");
    assert_eq!(
        tally,
        Tally {
            count: 3,
            oldest: Some(Secs::new(2 * DAY as u64))
        }
    );
    let said =
        "Azlin warning: 3 late payments, the oldest 2 days: refund or serve them. Open AzCtl.";
    assert_eq!(
        render_tallied(Class::LatePayment, None, None, Some(tally)),
        said
    );
    for (count, days, words) in [
        (
            1,
            0,
            "1 late payment, the oldest under a day: refund or serve it",
        ),
        (1, 1, "1 late payment, the oldest 1 day: refund or serve it"),
        (
            2,
            9,
            "2 late payments, the oldest 9 days: refund or serve them",
        ),
    ] {
        let t = tally_of(Class::LatePayment, &late_facts(count, days, 5)).expect("a tally");
        assert_eq!(
            render_tallied(Class::LatePayment, None, None, Some(t)),
            format!("Azlin warning: {words}. Open AzCtl.")
        );
    }
    // none waiting, or the count not read: no tally; no other class counts
    let mut none = late_facts(0, 0, 5);
    assert_eq!(tally_of(Class::LatePayment, &none), None);
    none.service.late_payments = None;
    assert_eq!(tally_of(Class::LatePayment, &none), None);
    assert_eq!(tally_of(Class::NodeDown, &f), None);
    // an age nobody knows is left out of the words
    let mut unknown_age = late_facts(2, 1, 5);
    unknown_age.service.late_oldest = None;
    assert_eq!(
        render_tallied(
            Class::LatePayment,
            None,
            None,
            tally_of(Class::LatePayment, &unknown_age)
        ),
        "Azlin warning: 2 late payments: refund or serve them. Open AzCtl."
    );
    // a class without a tally reads as the table has it
    assert_eq!(
        render_tallied(Class::NodeDown, Some(7), Some(2), None),
        render(Class::NodeDown, Some(7), Some(2), false)
    );
    // through the page row, which the run sends: the opening notice carries the words
    let row = PageRow {
        id: 7,
        key: "late-payment".into(),
        class: PageClass::Known(Class::LatePayment),
        opened_at: NOW - 60,
        tally: Some(tally),
        ..Default::default()
    };
    let due = due_notices(std::slice::from_ref(&row), &[], NOW, None);
    assert_eq!(due.notices.len(), 1, "{due:?}");
    assert_eq!(due.notices[0].text, said);
    // the all-clear is the table's
    let done = PageRow {
        resolved_at: Some(NOW - 30),
        delivered_at: Some(NOW - 3600),
        tally: Some(tally),
        ..row
    };
    let clear = due_notices(&[done], &[], NOW, None);
    assert_eq!(
        clear.notices[0].text,
        "Azlin resolved: every late payment is answered: refunded, or kept by the operator."
    );
}

/// X-DELTA-NODE6-9: a late payment booked since the last run is told, though the page was told already. The newest
/// event id is what a run compares, so a late payment that came while another was answered (the count is the same)
/// is not lost; the first look only remembers; an unread count leaves the mark; none waiting forgets it.
#[test]
fn x_delta_node6_9_a_higher_newest_late_payment_than_the_last_run_saw_is_a_new_one_whatever_the_count(
) {
    let mark_of = |marks: &[Mark]| {
        marks
            .iter()
            .find(|m| m.key == LATE_MARK)
            .map(|m| (m.value, m.at))
    };
    let mut first = late_facts(1, 3, 20);
    let marks = advance_marks(&mut first, &[]);
    assert!(!first.service.late_newer, "the first look only remembers");
    assert_eq!(mark_of(&marks), Some((20, NOW)));
    // the same newest again: nothing new, and the mark keeps its time
    let mut same = late_facts(1, 3, 20);
    same.now = NOW + 300;
    let marks = advance_marks(&mut same, &marks);
    assert!(!same.service.late_newer);
    assert_eq!(mark_of(&marks), Some((20, NOW)));
    // one answered and one booked: the count is the same, the newest is higher
    let mut booked = late_facts(1, 3, 21);
    booked.now = NOW + 600;
    let marks = advance_marks(&mut booked, &marks);
    assert!(booked.service.late_newer, "a late payment booked since");
    assert_eq!(mark_of(&marks), Some((21, NOW + 600)));
    // the newest was answered: the count and the mark go down, and that is nothing new
    let mut down = late_facts(1, 3, 12);
    down.now = NOW + 900;
    let marks = advance_marks(&mut down, &marks);
    assert!(!down.service.late_newer);
    assert_eq!(mark_of(&marks).map(|m| m.0), Some(12));
    // a late payment after that is new again, though 15 is below the 21 the mark once held
    let mut later = late_facts(2, 3, 15);
    later.now = NOW + 1200;
    let marks = advance_marks(&mut later, &marks);
    assert!(later.service.late_newer);
    // a count nobody read leaves the mark as it was; none waiting forgets it
    let mut unread = late_facts(1, 3, 99);
    unread.service.late_payments = None;
    let kept = advance_marks(&mut unread, &marks);
    assert!(!unread.service.late_newer);
    assert_eq!(mark_of(&kept).map(|m| m.0), Some(15));
    let mut none = late_facts(0, 0, 0);
    none.service.late_newest = None;
    none.service.late_oldest = None;
    assert_eq!(mark_of(&advance_marks(&mut none, &marks)), None);
}

/// X-DELTA-NODE6-9: the page of the first late payment, answered and resolved yesterday, held the next one's
/// notice back for 24 hours after the first one's delivery (the dedup window across rows). Money is the class
/// where the first row must not hide the next: no window holds it (an answered page needs a human to open again).
#[test]
fn x_delta_node6_9_a_second_late_payment_is_not_held_back_behind_the_first_ones_delivery() {
    assert_eq!(Class::LatePayment.rule().dedup_secs, Secs::ZERO);
    let first = PageRow {
        id: 1,
        key: "late-payment".into(),
        class: PageClass::Known(Class::LatePayment),
        opened_at: NOW - 30 * HOUR,
        delivered_at: Some(NOW - 20 * HOUR),
        resolved_at: Some(NOW - 10 * HOUR),
        resolved_sent_at: Some(NOW - 10 * HOUR),
        ..Default::default()
    };
    let second = PageRow {
        id: 2,
        key: "late-payment".into(),
        class: PageClass::Known(Class::LatePayment),
        opened_at: NOW - 60,
        ..Default::default()
    };
    let due = due_notices(&[first, second], &[], NOW, None);
    assert_eq!(
        due.notices.iter().map(|n| n.page).collect::<Vec<_>>(),
        vec![Some(2)],
        "the new late payment waits for no window"
    );
}

// ---- X-DELTA-NODE6-8: a page of a class this build does not know is told by its own words; a retired id closes ---

/// A page of the class `class`, which this build does not know, as its row stores it.
fn unknown_page(
    id: i64,
    key: &str,
    class: &str,
    message: Option<&str>,
    severity: Option<Severity>,
) -> PageRow {
    PageRow {
        id,
        key: key.into(),
        class: PageClass::Unknown(class.into()),
        node: Some(7),
        opened_at: NOW - 60,
        message: message.map(String::from),
        severity,
        ..Default::default()
    }
}

/// X-DELTA-NODE6-8: a newer watcher opens a critical page of a new class and its channel is down; the Worker is rolled
/// back before the retry. The old build sent nothing ("no text for it") although the row stores the words and the
/// severity, and the operator was told by `/fail` alone. The notice is the stored text at the stored severity, names
/// the class, and says how the page closes; it goes out once.
#[test]
fn x_delta_node6_8_a_page_of_a_class_this_build_does_not_know_is_told_by_its_stored_words_at_its_stored_severity(
) {
    let words = "Azlin critical: node 7 (block 2) lost its disk controller. Open AzCtl.";
    let page = unknown_page(
        1,
        "zz-newer:n7",
        "zz-newer",
        Some(words),
        Some(Severity::Critical),
    );
    let due = due_notices(std::slice::from_ref(&page), &[], NOW, None);
    assert_eq!(due.notices.len(), 1, "{due:?}");
    let n = &due.notices[0];
    assert_eq!(
        n.text,
        format!("{words} (class zz-newer, which this watcher does not know)")
    );
    assert_eq!(n.severity(), Severity::Critical);
    assert_eq!(n.class_id(), "zz-newer");
    assert_eq!((n.page, n.resolved), (Some(1), false));
    assert_eq!(webhook_body(n)["class"], "zz-newer");
    assert_eq!(webhook_body(n)["severity"], "critical");
    assert!(
        mail(n).1.contains("azctl alerts resolve zz-newer:n7"),
        "{:?}",
        mail(n)
    );
    // it is told once: a delivered page is not told again, a resolved one never
    let told = PageRow {
        delivered_at: Some(NOW - 30),
        ..page.clone()
    };
    assert!(due_notices(&[told], &[], NOW, None).notices.is_empty());
    // a row that stores no words, or only blanks, cannot be told by them
    for none in [None, Some("   ")] {
        let page = unknown_page(2, "zz:n1", "zz", none, None);
        assert!(due_notices(&[page], &[], NOW, None).notices.is_empty());
    }
    // a severity this build does not read is a warning; a critical page goes before a warning one
    let plain = unknown_page(3, "zz-newer:n8", "zz-newer", Some("Azlin notice: x."), None);
    let due = due_notices(&[plain, page], &[], NOW, None);
    assert_eq!(
        due.notices
            .iter()
            .map(|n| (n.page, n.severity()))
            .collect::<Vec<_>>(),
        vec![(Some(1), Severity::Critical), (Some(3), Severity::Warning)]
    );
}

/// X-DELTA-NODE6-8: the stored words come from a row of the control database: cut at [`FOREIGN_TEXT_MAX`], printable
/// ASCII only, and the class a plain id (anything else reads `unreadable`).
#[test]
fn x_delta_node6_8_the_stored_words_are_cut_and_cleaned_and_the_class_is_a_plain_id() {
    let long = "x".repeat(500);
    let told = foreign_text("zz-newer", Some(&long)).expect("words");
    assert!(told.starts_with(&"x".repeat(FOREIGN_TEXT_MAX)));
    assert!(!told.starts_with(&"x".repeat(FOREIGN_TEXT_MAX + 1)));
    assert_eq!(
        foreign_text("zz", Some("a\nb\u{1b}[31m\u{e9}")).expect("words"),
        "a?b?[31m? (class zz, which this watcher does not know)"
    );
    assert_eq!(foreign_text("zz", Some("  ")), None);
    assert_eq!(foreign_class("zz-newer"), "zz-newer");
    let long_id = "a".repeat(65);
    for bad in ["", "Zz", "zz newer", "zz/../x", long_id.as_str()] {
        assert_eq!(foreign_class(bad), "unreadable", "{bad}");
    }
}

/// X-DELTA-NODE6-8: a silence cannot name a class this build does not know, but one on the node or the severity holds
/// the page back like any other; a repeat of the same key waits six hours behind the last notice and goes after.
#[test]
fn x_delta_node6_8_a_silence_by_node_or_severity_holds_an_unknown_page_and_a_repeat_waits_six_hours(
) {
    let page = unknown_page(
        1,
        "zz-newer:n7",
        "zz-newer",
        Some("Azlin critical: x."),
        Some(Severity::Critical),
    );
    let by = |m: &str| {
        vec![Silence::new(
            1,
            vec![Matcher::parse(m).expect("a matcher")],
            NOW - 60,
            Secs::new(3600),
            "r",
            "a",
        )
        .expect("a silence")]
    };
    let sites = std::collections::BTreeMap::new();
    for held in ["severity=critical", "node=7"] {
        let due = due_notices_with(std::slice::from_ref(&page), &by(held), &sites, NOW, None);
        assert!(due.notices.is_empty(), "{held}");
    }
    let due = due_notices_with(
        std::slice::from_ref(&page),
        &by("severity=warning"),
        &sites,
        NOW,
        None,
    );
    assert_eq!(due.notices.len(), 1);
    let prev = |ago: i64| PageRow {
        id: 9,
        key: "zz-newer:n7".into(),
        class: PageClass::Unknown("zz-newer".into()),
        opened_at: NOW - 30 * HOUR,
        delivered_at: Some(NOW - ago),
        resolved_at: Some(NOW - ago + 60),
        ..Default::default()
    };
    assert!(due_notices(&[prev(HOUR), page.clone()], &[], NOW, None)
        .notices
        .is_empty());
    assert_eq!(
        due_notices(&[prev(7 * HOUR), page], &[], NOW, None)
            .notices
            .len(),
        1
    );
}

/// X-DELTA-NODE6-8: a class a release removed or renamed has its id in `RETIRED`: its open page closes quietly, as
/// one from before the alerts does, where it stayed open for ever. Only such pages and the unknown ones close by
/// hand; a page of a known class is the watcher's.
#[test]
fn x_delta_node6_8_a_retired_class_id_resolves_quietly_and_only_retired_and_unknown_pages_close_by_hand(
) {
    let retired = ["zz-old"];
    let class = PageClass::of_column_with(Some("zz-old"), &retired);
    assert_eq!(class, PageClass::Retired("zz-old".into()));
    assert_eq!(
        PageClass::of_column_with(Some("zz-new"), &retired),
        PageClass::Unknown("zz-new".into())
    );
    assert_eq!(
        PageClass::of_column_with(Some("node-down"), &["node-down"]),
        PageClass::Known(Class::NodeDown),
        "a class this build has is never retired by a stale row"
    );
    let page = PageRow {
        id: 4,
        key: "zz-old:n3".into(),
        class,
        opened_at: NOW - DAY,
        message: Some("Azlin warning: old.".into()),
        severity: Some(Severity::Warning),
        ..Default::default()
    };
    assert_eq!(
        reconcile(std::slice::from_ref(&page), &[], NOW),
        vec![Step::Resolve { id: 4 }]
    );
    assert!(
        due_notices(std::slice::from_ref(&page), &[], NOW, None)
            .notices
            .is_empty(),
        "a retired page is told nothing"
    );
    assert_eq!(page.class.known(), None);
    assert!(page.class.resolvable_by_hand());
    assert!(PageClass::Unknown("zz".into()).resolvable_by_hand());
    assert!(!PageClass::Known(Class::NodeDown).resolvable_by_hand());
    assert!(!PageClass::Legacy.resolvable_by_hand());
}

/// X-DELTA-NODE8-7: the three severity words have ONE parser, `Severity::from_text`, beside `as_str`: the stored
/// `pages.severity` and a silence's `severity=` matcher read the same list, so a word added to the enum is in both or
/// in neither.
#[test]
fn x_delta_node8_7_every_severity_round_trips_through_its_one_parser() {
    for s in [Severity::Critical, Severity::Warning, Severity::Notice] {
        assert_eq!(Severity::from_text(s.as_str()), Some(s), "{s:?}");
        let matcher = Matcher::parse(&format!("severity={}", s.as_str()))
            .expect("the matcher reads the word");
        assert_eq!(matcher.value, s.as_str());
    }
    assert_eq!(Severity::from_text("urgent"), None);
    assert_eq!(Severity::from_text(""), None);
    assert_eq!(
        Severity::from_text("Critical"),
        None,
        "the words are lower case"
    );
    assert!(Matcher::parse("severity=urgent").is_err());
}

/// X-DELTA-NODE6-8: nothing pinned class ids as append-only. The ids of the last release (`class_ids_released.txt`)
/// must each be in `Class::ALL` or in `RETIRED`: a release that drops a class without retiring its id fails here,
/// instead of leaving its open pages for ever as pages of an unknown class.
#[test]
fn x_delta_node6_8_no_class_id_of_the_last_release_is_lost_without_a_retirement() {
    let released = include_str!("class_ids_released.txt");
    let ids: Vec<&str> = released
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    // the file names how many ids it holds, so that a release that deletes one (a rename that drops the old line) edits
    // two lines and says so: a floor of the count of the day the file was made does not rise with the appends
    // (X-DELTA-NODE8-9)
    let said: usize = released
        .lines()
        .find_map(|l| l.trim().strip_prefix("# ids:"))
        .and_then(|n| n.trim().parse().ok())
        .expect("the file names the number of its ids on a `# ids: N` line");
    assert_eq!(
        said,
        ids.len(),
        "the `# ids:` line and the ids listed differ: a deleted line, or an appended one without the count"
    );
    for id in &ids {
        assert!(
            Class::from_id(id).is_some() || RETIRED.contains(id),
            "the class id `{id}` of the last release is in neither Class::ALL nor RETIRED: its open pages would stay \
             open for ever as pages of an unknown class (put it in alerts::RETIRED)"
        );
    }
    for id in RETIRED {
        assert!(
            Class::from_id(id).is_none(),
            "`{id}` is retired and a class again"
        );
    }
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "an id listed twice");
    // the guard has teeth: an id nothing holds is lost
    assert!(Class::from_id("a-class-nothing-has").is_none());
    assert!(!RETIRED.contains(&"a-class-nothing-has"));
}

// ---- X-DELTA-NODE6-6: a boot proof is bound to the node whose facts hold it ---------------------------------

/// X-DELTA-NODE6-6: `VerifiedBoot` was bound to its node where it is made and nowhere it is used: a loop that pairs
/// rows and facts by position, or a fact copied with `..other.clone()`, put node 2's valid proof into node 1's
/// `NodeFacts` and node 1's silence was explained by node 2's boot. It counts as none now and the run says so (a
/// blind problem: the facts were built wrong). The control is node 1's own proof of the same row.
#[test]
fn x_delta_node6_6_a_valid_proof_of_another_node_in_a_nodes_facts_counts_as_none_and_the_run_says_so(
) {
    let two = Seed([2; 32]);
    // node 1 is silent with an update that never served; node 2 signed the same boot as ITS row
    let mut f = node_boot_shapes().remove(2).facts;
    let boot = f.nodes[0].boot.clone().expect("a boot");
    let of_two = proof_of(2, 2, &boot, &two, &two).expect("node 2 signed its own row");
    assert_eq!(of_two.node_id(), 2);
    f.nodes[0].proofs.boot = Some(of_two);
    let eval = evaluate_all(&f);
    let keys: Vec<String> = eval.alerts.iter().map(Alert::key).collect();
    assert!(
        keys.contains(&"node-down:n1".to_string()),
        "node 2's boot explained node 1's silence: {keys:?}"
    );
    assert_eq!(eval.foreign_proofs, vec![(1, 2)]);
    let said: Vec<Problem> = eval
        .problems()
        .into_iter()
        .filter(|p| p.text.contains("boot proof of node 2"))
        .collect();
    assert_eq!(said.len(), 1, "{:?}", eval.problems());
    assert!(said[0].is_blind(), "{:?}", said[0]);
    // the crash proof is judged the same way
    let mut g = node_boot_shapes().remove(0).facts;
    let crashed = g.nodes[0].boot.clone().expect("a boot");
    g.nodes[0].proofs.crash = Some(proof_of(2, 2, &crashed, &two, &two).expect("signed"));
    assert_eq!(evaluate_all(&g).foreign_proofs, vec![(1, 2)]);
    // the control: node 1's own proof of the same row explains the silence, and nothing is said
    let mut own = node_boot_shapes().remove(2).facts;
    own_proofs(&mut own, &Seed([1; 32]));
    let eval = evaluate_all(&own);
    assert!(
        !eval.alerts.iter().any(|a| a.class == Class::NodeDown),
        "node 1's own signed row explains its silence"
    );
    assert!(eval.foreign_proofs.is_empty(), "{:?}", eval.foreign_proofs);
    assert!(eval.problems().is_empty(), "{:?}", eval.problems());
}

/// X-DELTA-NODE8-5: a proof was bound to its node and to nothing else: `explains_silence` read the proof's boot and never the
/// row the facts hold, so a genuine older row of the same node - verified, signed by the node long ago - explained TODAY's
/// silence. The proof of the newest boot stands for that row now: one that names another boot counts as none, the silence
/// pages as `node-down`, and the run says so (a blind problem: the proof is of an older boot, or the facts were built
/// wrong). The control is the node's own proof of the very row the facts hold.
#[test]
fn x_delta_node8_5_a_proof_of_another_boot_than_the_newest_row_explains_no_silence_and_the_run_says_so(
) {
    let one = Seed([1; 32]);
    // node 1 is silent with an update that never served, and its own signed row of that boot says so
    let mut f = node_boot_shapes().remove(2).facts;
    let boot = f.nodes[0].boot.clone().expect("a boot");
    f.nodes[0].proofs.boot = Some(proof_of(1, 1, &boot, &one, &one).expect("signed"));
    let down = |f: &Facts| evaluate(f).iter().any(|a| a.class == Class::NodeDown);
    assert!(
        !down(&f),
        "setup: the node's own row of its newest boot explains the silence"
    );
    let eval = evaluate_all(&f);
    assert!(eval.stale_proofs.is_empty(), "{:?}", eval.stale_proofs);
    assert!(eval.problems().is_empty(), "{:?}", eval.problems());
    // an older boot of the same node, signed by it: valid, the node's own word, and not about this boot
    let older = BootFacts {
        boot_id: "boot-older".into(),
        ..boot.clone()
    };
    f.nodes[0].proofs.boot = Some(proof_of(1, 1, &older, &one, &one).expect("signed"));
    assert!(
        down(&f),
        "a proof of an older boot explained today's silence"
    );
    let eval = evaluate_all(&f);
    assert_eq!(eval.stale_proofs, vec![1]);
    let said: Vec<Problem> = eval
        .problems()
        .into_iter()
        .filter(|p| p.text.contains("names another boot"))
        .collect();
    assert_eq!(said.len(), 1, "{:?}", eval.problems());
    assert!(said[0].is_blind(), "{:?}", said[0]);
    // facts that hold no boot row at all hold a proof of nothing they have
    f.nodes[0].boot = None;
    assert!(
        down(&f),
        "a proof of a boot the facts do not hold explained the silence"
    );
    assert_eq!(evaluate_all(&f).stale_proofs, vec![1]);
}

/// X-DELTA-NODE6-6: a COPY of a node's facts carries no proof (the witness has no `Clone`), so `..other.clone()`
/// never hands one node's proof to another: the copy of facts whose silence a proof explains pages `node-down`.
#[test]
fn x_delta_node6_6_a_copy_of_a_nodes_facts_carries_no_proof_and_explains_no_silence() {
    let mut f = node_boot_shapes().remove(2).facts;
    own_proofs(&mut f, &Seed([1; 32]));
    assert!(f.nodes[0].proofs.boot.is_some(), "setup");
    let copy = f.nodes[0].clone();
    assert!(
        copy.proofs.boot.is_none() && copy.proofs.crash.is_none(),
        "a copy carried the proof"
    );
    let node_down = |f: &Facts| evaluate(f).iter().any(|a| a.class == Class::NodeDown);
    assert!(!node_down(&f), "the proof explains the silence");
    assert!(node_down(&f.clone()), "a copy of the facts explains none");
}
