//! No azul types here: every document of the contract, read from the fixtures the fake azctl
//! of the E2E answers with (apps/azctl/fixtures/).

use super::*;

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../fixtures/", $name))
    };
}

/// Every fixture with the exit code azctl gives it.
const FIXTURES: &[(&str, &str, i32)] = &[
    ("dev-rebalance", fixture!("dev-rebalance.json"), 0),
    ("dev-disk-add-done", fixture!("dev-disk-add-done.json"), 0),
    ("dev-node-add-done", fixture!("dev-node-add-done.json"), 0),
    ("dev-disk-evacuate-plan", fixture!("dev-disk-evacuate-plan.json"), 0),
    ("dev-disk-evacuate-done", fixture!("dev-disk-evacuate-done.json"), 0),
    ("config-show", fixture!("config-show.json"), 0),
    ("status", fixture!("status.json"), 0),
    ("status-b1", fixture!("status-b1.json"), 0),
    ("connections", fixture!("connections.json"), 0),
    ("capacity", fixture!("capacity.json"), 0),
    ("providers-status", fixture!("providers-status.json"), 0),
    ("logs", fixture!("logs.json"), 0),
    ("trace", fixture!("trace.json"), 0),
    ("disks", fixture!("disks.json"), 0),
    ("disk-status", fixture!("disk-status.json"), 0),
    ("net", fixture!("net.json"), 1),
    ("speed", fixture!("speed.json"), 0),
    ("selftest", fixture!("selftest.json"), 0),
    ("secrets-status", fixture!("secrets-status.json"), 0),
    ("secrets-list-error", fixture!("secrets-list-error.json"), 1),
    ("reports", fixture!("reports.json"), 0),
    ("reports-show", fixture!("reports-show.json"), 0),
    ("incident-list", fixture!("incident-list.json"), 0),
    ("incident-drive", fixture!("incident-drive.json"), 0),
    ("link-list", fixture!("link-list.json"), 0),
    ("payments-list", fixture!("payments-list.json"), 0),
    ("payments-show", fixture!("payments-show.json"), 0),
    ("payments-cash-show", fixture!("payments-cash-show.json"), 0),
    ("payments-cash-activate-plan", fixture!("payments-cash-activate-plan.json"), 0),
    ("payments-cash-reject-plan", fixture!("payments-cash-reject-plan.json"), 0),
    ("drives-ban-plan", fixture!("drives-ban-plan.json"), 0),
    ("drives-unban-plan", fixture!("drives-unban-plan.json"), 0),
    ("drives-delete-objects-plan", fixture!("drives-delete-objects-plan.json"), 0),
    ("authority-list", fixture!("authority-list.json"), 0),
    ("authority-show", fixture!("authority-show.json"), 0),
    ("rollout-status", fixture!("rollout-status.json"), 0),
    ("dev-status", fixture!("dev-status.json"), 0),
    ("block-order-plan", fixture!("block-order-plan.json"), 0),
    ("block-order-done", fixture!("block-order-done.json"), 0),
    ("node-provision-plan", fixture!("node-provision-plan.json"), 0),
    ("overflow-up-plan", fixture!("overflow-up-plan.json"), 0),
    ("secrets-rotate-plan", fixture!("secrets-rotate-plan.json"), 0),
    ("secrets-rotate-done", fixture!("secrets-rotate-done.json"), 0),
    ("secrets-issuer-keys-plan", fixture!("secrets-issuer-keys-plan.json"), 0),
    ("reports-decide-plan", fixture!("reports-decide-plan.json"), 0),
    ("reports-decide-done", fixture!("reports-decide-done.json"), 0),
    ("reports-add-done", fixture!("reports-add-done.json"), 0),
    ("revoke-plan", fixture!("revoke-plan.json"), 0),
    ("link-unblock-plan", fixture!("link-unblock-plan.json"), 0),
    ("rollout-start-plan", fixture!("rollout-start-plan.json"), 0),
    ("rollout-halt-plan", fixture!("rollout-halt-plan.json"), 0),
    ("rollout-resume-plan", fixture!("rollout-resume-plan.json"), 0),
    ("rollback-plan", fixture!("rollback-plan.json"), 0),
    ("disk-evacuate-plan", fixture!("disk-evacuate-plan.json"), 0),
    ("disk-rebalance-plan", fixture!("disk-rebalance-plan.json"), 0),
    ("secrets-rotate-node-admin-plan", fixture!("secrets-rotate-node-admin-plan.json"), 0),
    ("secrets-anchor-plan", fixture!("secrets-anchor-plan.json"), 0),
    ("payments-accept-plan", fixture!("payments-accept-plan.json"), 0),
    ("payments-stop-mandate-plan", fixture!("payments-stop-mandate-plan.json"), 0),
    ("authority-respond-plan", fixture!("authority-respond-plan.json"), 0),
    ("authority-add-done", fixture!("authority-add-done.json"), 0),
    ("dev-status-quick", fixture!("dev-status-quick.json"), 0),
    ("dev-status-stopped", fixture!("dev-status-stopped.json"), 0),
    ("dev-keys", fixture!("dev-keys.json"), 0),
    ("dev-keys-shown", fixture!("dev-keys-shown.json"), 0),
    ("dev-logs", fixture!("dev-logs.json"), 0),
    ("dev-up-done", fixture!("dev-up-done.json"), 0),
    ("dev-down-done", fixture!("dev-down-done.json"), 0),
    ("dev-down-wipe-plan", fixture!("dev-down-wipe-plan.json"), 0),
    ("dev-down-wipe-done", fixture!("dev-down-wipe-done.json"), 0),
    ("dev-drive-create-done", fixture!("dev-drive-create-done.json"), 0),
    ("dev-drive-delete-plan", fixture!("dev-drive-delete-plan.json"), 0),
    ("dev-use-local-plan", fixture!("dev-use-local-plan.json"), 0),
    ("dev-use-default-plan", fixture!("dev-use-default-plan.json"), 0),
    ("dev-open-azdrive-done", fixture!("dev-open-azdrive-done.json"), 0),
    ("finance-summary", fixture!("finance-summary.json"), 0),
    ("finance-deadlines", fixture!("finance-deadlines.json"), 0),
    ("image-list", fixture!("image-list.json"), 0),
    ("alerts-silence-list", fixture!("alerts-silence-list.json"), 0),
    ("profile-list", fixture!("profile-list.json"), 0),
    ("release-key-status", fixture!("release-key-status.json"), 0),
    ("approvers-list", fixture!("approvers-list.json"), 0),
    ("image-activate-plan", fixture!("image-activate-plan.json"), 0),
    ("image-retire-plan", fixture!("image-retire-plan.json"), 0),
    ("image-gc-plan", fixture!("image-gc-plan.json"), 0),
    ("image-verify-done", fixture!("image-verify-done.json"), 0),
    ("image-sign-done", fixture!("image-sign-done.json"), 0),
    ("image-upload-done", fixture!("image-upload-done.json"), 0),
    ("image-import-ci-done", fixture!("image-import-ci-done.json"), 0),
    ("image-reproduce-done", fixture!("image-reproduce-done.json"), 0),
    ("locate-object", fixture!("locate-object.json"), 0),
    ("locate-chunk", fixture!("locate-chunk.json"), 0),
    ("locate-disk", fixture!("locate-disk.json"), 0),
    ("finance-ustva", fixture!("finance-ustva.json"), 0),
    ("finance-oss", fixture!("finance-oss.json"), 0),
    ("finance-datev", fixture!("finance-datev.json"), 0),
    ("finance-evidence", fixture!("finance-evidence.json"), 0),
    ("finance-journal", fixture!("finance-journal.json"), 0),
    ("finance-costs", fixture!("finance-costs.json"), 0),
    ("finance-project", fixture!("finance-project.json"), 0),
    ("finance-filed-plan", fixture!("finance-filed-plan.json"), 0),
    ("finance-post-plan", fixture!("finance-post-plan.json"), 0),
];

fn doc(text: &str) -> Document {
    match parse(text, Some(0)) {
        Parsed::Doc(d) => d,
        other => panic!("not a document: {other:?}"),
    }
}

#[test]
fn every_fixture_is_a_document_of_its_command_or_an_error() {
    for (name, text, exit) in FIXTURES {
        match parse(text, Some(*exit)) {
            Parsed::Doc(d) => {
                assert!(!matches!(d.body, Body::Other(_)), "{name}: read as an unknown command");
                assert_eq!(d.head.contract, CONTRACT, "{name}");
                assert_eq!(d.findings, *exit != 0, "{name}: findings follow the exit code");
            }
            Parsed::Error(f) => assert!(name.ends_with("-error"), "{name}: {f:?}"),
            Parsed::Bad(why) => panic!("{name}: {why}"),
        }
    }
}

/// A typed answer of the library is the same document the page gets from a command's JSON:
/// the shared struct, in the run's envelope.
#[test]
fn a_typed_answer_is_the_document_its_json_would_be() {
    use crate::runner::Answer;
    let status: azctl::api::StatusDoc = serde_json::from_str(fixture!("status.json")).unwrap();
    let from_json = doc(fixture!("status.json"));
    let Parsed::Doc(typed) = of_answer(Ok(Answer::Status(status)), Some("dev"), "status") else {
        panic!("a typed answer is a document")
    };
    assert_eq!(typed.body, from_json.body);
    assert_eq!(typed.head.command.as_deref(), Some("status"));
    assert_eq!(typed.head.env.as_deref(), Some("dev"));
    assert!(!typed.findings);
    let images: azctl::api::ImagesDoc = serde_json::from_str(fixture!("image-list.json")).unwrap();
    let Parsed::Doc(typed) = of_answer(Ok(Answer::Images(images)), Some("dev"), "image list") else {
        panic!("a typed answer is a document")
    };
    assert_eq!(typed.body, doc(fixture!("image-list.json")).body);
    let silences: azctl::api::SilencesDoc = serde_json::from_str(fixture!("alerts-silence-list.json")).unwrap();
    let Parsed::Doc(typed) = of_answer(Ok(Answer::Silences(silences)), Some("dev"), "alerts silence list") else {
        panic!("a typed answer is a document")
    };
    assert_eq!(typed.body, doc(fixture!("alerts-silence-list.json")).body);
}

/// A typed call's error reads as an error document's, without the commands it quotes.
#[test]
fn a_typed_error_is_the_failure_an_error_document_would_be() {
    let f = azctl::api::Failure {
        kind: "not_configured".into(),
        message: "no Turso URL for trial: run `azctl init`".into(),
        completed: Vec::new(),
        next: None,
        peer: None,
        address: None,
    };
    match of_answer(Err(f), Some("trial"), "status") {
        Parsed::Error(e) => {
            assert_eq!(e.kind, "not_configured");
            assert_eq!(e.message, "no Turso URL for trial");
            assert_eq!(e.head.env.as_deref(), Some("trial"));
        }
        other => panic!("not an error: {other:?}"),
    }
}

/// Who did not answer, and where, reaches the banner from a typed call and from an error
/// document alike.
#[test]
fn a_failure_keeps_who_did_not_answer_and_where() {
    let f = azctl::api::Failure {
        kind: "unreachable".into(),
        message: "status: transport".into(),
        peer: Some(azctl::api::Peer::ControlDb),
        address: Some("127.0.0.1:8080".into()),
        ..azctl::api::Failure::default()
    };
    match of_answer(Err(f), Some("dev"), "status") {
        Parsed::Error(e) => {
            assert_eq!(e.peer, Some(azctl::api::Peer::ControlDb));
            assert_eq!(e.address.as_deref(), Some("127.0.0.1:8080"));
        }
        other => panic!("not an error: {other:?}"),
    }
    let doc = r#"{"contract":1,"command":"status","env":"live","at":1,"error":{"kind":"unreachable","message":"x","peer":"control_db","address":"azlin-live-me.turso.io"}}"#;
    match parse(doc, Some(1)) {
        Parsed::Error(e) => {
            assert_eq!(e.peer, Some(azctl::api::Peer::ControlDb));
            assert_eq!(e.address.as_deref(), Some("azlin-live-me.turso.io"));
        }
        other => panic!("not an error: {other:?}"),
    }
}

/// The image list is the library's struct: `image_slug`, the signing key as `uploaded_by`, the
/// approvals, the profiles, and the image prepared on this computer.
#[test]
fn the_image_list_reads_the_shared_fields() {
    let Body::Images(d) = doc(fixture!("image-list.json")).body else {
        panic!("not the image list")
    };
    let active = d.images.iter().find(|i| i.state == "active").expect("an active image");
    assert_eq!(active.image_slug, "generic-x86-v1");
    assert_eq!(active.uploaded_by, "k-dev-2026");
    assert_eq!(active.cpu_baseline, "v1");
    assert!(active.approvals >= 1);
    assert!(active.profiles.iter().any(|p| p == "t640-x86-v4-xfs12disk"));
    let p = d.prepared.expect("an image prepared here");
    assert_eq!((p.image_slug.as_str(), p.version.as_str()), ("generic-x86-v1", "v0.6.0"));
    assert_eq!(p.reproduced, Some(true));
    assert!(!p.signed && !p.uploaded);
}

#[test]
fn status_reads_blocks_nodes_and_open_pages() {
    let d = doc(fixture!("status.json"));
    assert_eq!(d.head.env.as_deref(), Some("dev"));
    assert_eq!(d.head.command.as_deref(), Some("status"));
    assert_eq!(d.head.at, 1_759_900_000);
    let Body::Status(s) = d.body else {
        panic!("not a status document")
    };
    assert_eq!(s.control_url, "libsql://127.0.0.1:8080?tls=0");
    let b = &s.blocks[0];
    assert_eq!((b.name.as_str(), b.k, b.m, b.health.as_str()), ("b1", 2, 1, "degraded"));
    assert!((b.fill - 0.012).abs() < 1e-9);
    assert_eq!(b.nodes.len(), 3);
    assert_eq!(b.nodes[0].role.as_deref(), Some("leader"));
    assert_eq!(b.nodes[1].failed_disks, vec!["azlin-data1".to_string()]);
    assert_eq!(b.nodes[1].repair_eta_secs, Some(3));
    assert_eq!(b.nodes[2].state, "down");
    assert_eq!(b.nodes[2].role, None);
    assert_eq!(b.nodes[2].desired_release.as_deref(), Some("v0.2.0"));
    assert!(b.nodes.iter().all(|n| n.live.is_none()), "no live figures without a block");
    assert_eq!(s.open_pages[0].kind, "node-down");
}

#[test]
fn the_live_figures_come_with_a_block_argument() {
    let Body::Status(s) = doc(fixture!("status-b1.json")).body else {
        panic!("not a status document")
    };
    let nodes = &s.blocks[0].nodes;
    let n1 = nodes[0].live.as_ref().expect("n1 answered");
    assert_eq!((n1.objects, n1.requests, n1.s3_connections), (7, 4211, Some(4)));
    assert!(n1.control_fresh);
    assert_eq!(nodes[1].live.as_ref().and_then(|l| l.s3_connections), None, "an older release");
    assert!(nodes[2].live.is_none(), "a node that did not answer");
}

#[test]
fn connections_count_drives_devices_nodes_and_the_balancer() {
    let Body::Connections(c) = doc(fixture!("connections.json")).body else {
        panic!("not a connections document")
    };
    assert_eq!((c.drives.total, c.drives.signups_24h), (2, 2));
    assert_eq!(c.members.total, 3);
    assert_eq!((c.devices.active_1h, c.devices.active_24h, c.devices.active_30d), (1, 3, 4));
    assert_eq!(c.nodes[2].error.as_deref(), Some("connection refused"));
    assert!(!c.nodes[2].reachable);
    assert_eq!((c.lb.source.as_str(), c.lb.connections), ("dev-lb", Some(3)));
    assert_eq!(c.s3_connections, Some(5));
}

#[test]
fn a_connections_document_outside_dev_carries_nulls_for_what_nobody_counts() {
    // what azctl prints for trial / live: Cloudflare's DNS-only balancer keeps no counts, and an
    // unreachable node reports neither requests nor errors
    let text = r#"{"contract":1,"command":"connections","env":"trial","at":1759900000,
        "control_url":"libsql://azlin-trial-ops.turso.io",
        "drives":{"total":9,"active":8,"read_only":1,"cancelled":0,"locked_down":0,"signups_24h":1,"cancellations_24h":0},
        "members":{"total":12},
        "devices":{"total":20,"active_1h":3,"active_24h":11,"active_30d":19,"revoked":1},
        "nodes":[{"name":"n7","block":"b2","reachable":false,"s3_connections":null,"requests":null,
                  "errors":null,"error":"connection timed out"}],
        "lb":{"source":"cloudflare","connections":null,"backends":null,"healthy":null,
              "note":"Cloudflare's DNS-only load balancer keeps no connection count"},
        "s3_connections":null}"#;
    let Body::Connections(c) = doc(text).body else {
        panic!("not a connections document")
    };
    assert_eq!((c.nodes[0].requests, c.nodes[0].errors), (None, None));
    assert_eq!((c.lb.connections, c.lb.backends, c.lb.healthy), (None, None, None));
    assert_eq!(c.lb.source, "cloudflare");
    assert_eq!(c.s3_connections, None);
}

#[test]
fn a_null_where_a_value_was_expected_reads_as_its_default_not_as_a_broken_page() {
    // a newer azctl may print null for a field this AzCtl takes as a number or a text
    let text = r#"{"contract":1,"command":"disks","env":"dev","at":1,
        "disks":[{"node":null,"node_id":1,"disk":"azlin-data0","state":"ok","pending":null,
                  "reallocated":0,"temp_c":null,"power_on_hours":null,"io_errors":null,"at":1,"score":0}]}"#;
    let Body::Disks(d) = doc(text).body else {
        panic!("not a disks document")
    };
    assert_eq!(d.disks[0].node.as_str(), "");
}

/// K5 (TESTREVIEW27 model_tests.rs:309): a SMART count azctl printed as null is unknown, shown
/// as "-", never 0 (a disk whose SMART did not read looked healthy).
#[test]
fn an_unknown_smart_counter_reads_as_unknown() {
    let text = r#"{"contract":1,"command":"disks","env":"dev","at":1,
        "disks":[{"node":"n1","node_id":1,"disk":"azlin-data0","state":"ok","pending":null,
                  "reallocated":null,"temp_c":null,"power_on_hours":null,"io_errors":0,"at":1,"score":0},
                 {"node":"n1","node_id":1,"disk":"azlin-data1","state":"ok","pending":0,
                  "reallocated":2,"temp_c":30,"power_on_hours":5,"io_errors":0,"at":1,"score":0}]}"#;
    let Body::Disks(d) = doc(text).body else {
        panic!("not a disks document")
    };
    assert_eq!(
        (d.disks[0].pending, d.disks[0].reallocated),
        (None, None),
        "K5: an unknown count reads as 0"
    );
    assert_eq!((d.disks[1].pending, d.disks[1].reallocated), (Some(0), Some(2)));
}

#[test]
fn a_dev_nodes_role_may_be_unknown() {
    let text = r#"{"contract":1,"command":"dev status","env":"dev","at":1,"mode":"processes",
        "nodes":[{"name":"n1","pid":1,"alive":true,"admin":{"role":null,"ready":false,"leader":null,
                  "applied_index":null,"missing_pieces":null,"objects":null},"error":null}],
        "services":[]}"#;
    let Body::DevStatus(d) = doc(text).body else {
        panic!("not a dev status document")
    };
    assert_eq!(d.nodes[0].admin.as_ref().and_then(|a| a.role.clone()), None);
}

#[test]
fn capacity_carries_the_thresholds_and_what_to_do() {
    let Body::Capacity(c) = doc(fixture!("capacity.json")).body else {
        panic!("not a capacity document")
    };
    assert!((c.thresholds.order - 0.5).abs() < 1e-9);
    let b = &c.blocks[0];
    assert_eq!((b.level.as_str(), b.order_by.as_deref()), ("order", Some("now")));
    assert_eq!(c.suggestions[0].command[..2], ["block".to_string(), "order".to_string()]);
}

#[test]
fn logs_trace_and_disks() {
    let Body::Logs(l) = doc(fixture!("logs.json")).body else {
        panic!("not a logs document")
    };
    assert_eq!(l.since_secs, 86_400);
    assert_eq!(l.events.len(), 3);
    assert_eq!((l.events[2].level.as_str(), l.events[2].count), ("error", 2));
    assert!(l.ring.is_none() && !l.truncated);
    let Body::Trace(t) = doc(fixture!("trace.json")).body else {
        panic!("not a trace document")
    };
    assert_eq!(t.request_id, "n1-4711");
    assert_eq!(t.ring[0].node, "n1");
    let Body::Disks(d) = doc(fixture!("disks.json")).body else {
        panic!("not a disks document")
    };
    assert_eq!((d.disks[0].state.as_str(), d.disks[0].temp_c), ("failed", Some(51)));
    assert_eq!(d.disks[1].temp_c, None);
    let Body::DiskStatus(s) = doc(fixture!("disk-status.json")).body else {
        panic!("not a disk status document")
    };
    assert!(s.disks[1].failed);
    assert_eq!(s.evacuations[0].state, "running");
    assert_eq!(s.last_rebalance.map(|r| r.moved), Some(3));
}

#[test]
fn an_error_document_is_an_error_whatever_the_exit_code() {
    for exit in [Some(1), Some(0), None] {
        match parse(fixture!("secrets-list-error.json"), exit) {
            Parsed::Error(f) => {
                assert_eq!(f.kind, "not_configured");
                assert!(f.message.contains("secrets repo"));
                assert_eq!(f.head.command.as_deref(), Some("secrets list"));
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_document_with_a_nonzero_exit_is_a_finding_not_an_error() {
    let d = match parse(fixture!("net.json"), Some(1)) {
        Parsed::Doc(d) => d,
        other => panic!("{other:?}"),
    };
    assert!(d.findings);
    let Body::Net(n) = d.body else {
        panic!("not a net document")
    };
    assert!(!n.ok);
    assert_eq!(n.nodes[1].tcp.error.as_deref(), Some("connection refused"));
    assert_eq!(n.nodes[0].health.status, Some(200));
    assert!(n.nodes[0].ping.as_ref().is_some_and(|p| p.ok));
    assert!(!doc(fixture!("selftest.json")).findings);
}

#[test]
fn speed_and_selftest_report_per_target() {
    let Body::Speed(s) = doc(fixture!("speed.json")).body else {
        panic!("not a speed document")
    };
    assert_eq!((s.size, s.count, s.bucket.as_str()), (8_000_000, 3, "d-devtest"));
    assert!(s.results[0].download_bytes_per_sec > s.results[0].upload_bytes_per_sec);
    let Body::SelfTest(t) = doc(fixture!("selftest.json")).body else {
        panic!("not a selftest document")
    };
    assert!(t.ok);
    let steps: Vec<&str> = t.targets[0].steps.iter().map(|s| s.step.as_str()).collect();
    assert_eq!(steps, ["put", "head", "get", "compare", "list", "delete", "gone"]);
}

#[test]
fn keys_and_secrets_never_carry_a_value() {
    let Body::SecretsStatus(s) = doc(fixture!("secrets-status.json")).body else {
        panic!("not a secrets status document")
    };
    assert!(s.token_master.present);
    assert_eq!(s.token_master.rotated_at, Some(1_759_000_000));
    assert!(s.repo.is_none() && s.repo_error.is_some());
    assert!(!s.node_admin_tokens[2].present);
    assert_eq!(s.block_secrets[0].epochs, vec![8, 9, 10]);
    assert!(!s.issuer_year_complete);
    assert_eq!(s.access_keys.expiring_14d[0].bucket, "d-devtest");
}

#[test]
fn keys_show_the_generations_what_every_node_trusts_and_unfinished_rotations() {
    let Body::SecretsStatus(s) = doc(fixture!("secrets-status.json")).body else {
        panic!("not a secrets status document")
    };
    assert_eq!(s.token_master.generation, Some(1));
    assert!(!s.token_master.pending);
    let states: Vec<&str> = s.generations.iter().map(|g| g.state.as_str()).collect();
    assert_eq!(states, ["retired", "active", "refused"]);
    assert_eq!((s.generations[0].vouched_by, s.generations[0].vouch_ok), (None, None), "the root");
    assert_eq!(s.generations[1].vouch_ok, Some(true));
    assert_eq!(s.generations[2].vouch_ok, Some(false));
    assert_eq!(s.generations[1].key_id, "03ab77e1");
    assert_eq!(s.generations[0].retires_at, Some(1_759_046_800));
    assert!(s.node_admin_tokens[1].pending && !s.node_admin_tokens[0].pending);
    let n1 = &s.node_trust[0];
    assert_eq!((n1.mode.as_str(), n1.newest), ("anchored", Some(1)));
    assert_eq!(n1.trusted, vec![0, 1]);
    assert_eq!(n1.refused[0].gen, 2);
    assert_eq!(s.node_trust[1].mode, "tofu");
    let n3 = &s.node_trust[2];
    assert_eq!(n3.mode, "", "a node that did not answer has no mode");
    assert_eq!(n3.error.as_deref(), Some("connection refused"));
    assert_eq!(s.block_secrets[0].generations, vec![0, 1]);
}

#[test]
fn a_secrets_status_from_before_generations_still_reads() {
    let text = r#"{"contract":1,"command":"secrets status","env":"trial","at":1,
        "keychain":"macOS Keychain","repo":null,"repo_error":null,
        "token_master":{"present":true,"rotated_at":null},
        "jwt_seed":{"present":false},
        "node_admin_tokens":[{"node":"n1","present":true}],
        "block_secrets":[{"block":"b1","epochs":[8,9,10],"valid_until":1}]}"#;
    let Body::SecretsStatus(s) = doc(text).body else {
        panic!("not a secrets status document")
    };
    assert_eq!(s.token_master.generation, None);
    assert!(!s.token_master.pending);
    assert!(s.generations.is_empty() && s.node_trust.is_empty());
    assert!(!s.node_admin_tokens[0].pending);
    assert!(s.block_secrets[0].generations.is_empty());
}

#[test]
fn payment_events_name_a_checkout_never_a_drive() {
    let _words = crate::l10n::in_english();
    let Body::Payments(p) = doc(fixture!("payments-list.json")).body else {
        panic!("not a payments document")
    };
    assert!(!p.all);
    assert_eq!((p.days, p.kind.as_deref()), (90, None));
    let e = &p.events[0];
    assert_eq!((e.id, e.kind.as_str(), e.amount_cents), (7, "chargeback", 499));
    assert!(e.open && e.action.is_none());
    assert_eq!(e.mandate_ref.as_deref(), Some("MD0001"));
    assert_eq!(e.checkout_status.as_deref(), Some("reversed"));
    assert!(!p.events[1].open);
    assert_eq!(p.events[1].checkout_status, None, "a checkout that is gone");
    // ARCH27 K8-13: each amount in its checkout's currency, the reversals summed per currency
    assert_eq!(e.currency.as_deref(), Some("EUR"));
    assert_eq!(p.events[1].currency.as_deref(), Some("PLN"));
    assert_eq!((p.summary.open, p.summary.reversals, p.summary.reversed_cents), (1, 2, 499));
    let reversed: Vec<(i64, &str)> =
        p.summary.reversed.iter().map(|m| (m.minor, m.currency.as_str())).collect();
    assert_eq!(reversed, [(499, "EUR"), (1299, "PLN")]);
    assert!(crate::format::money(1299, Some("PLN")).contains("PLN"), "not shown as euros");
    assert!(!fixture!("payments-list.json").contains("\"drive"), "unlinkable (D37)");
    let Body::PaymentShow(s) = doc(fixture!("payments-show.json")).body else {
        panic!("not a payments show document")
    };
    assert_eq!(s.event.id, 7);
    let c = s.checkout.as_ref().expect("the checkout");
    assert_eq!((c.tokens_issued, c.status.as_str(), c.months), (1, "reversed", 1));
    assert_eq!(c.approved_at, Some(1_759_000_100));
    assert_eq!(s.checkout_events.len(), 2);
    assert_eq!(s.checkout_events[0].kind, "paid");
    let m = s.mandate.as_ref().expect("a mandate");
    assert_eq!((m.reference.as_str(), m.checkouts, m.reversals, m.stopped), ("MD0001", 3, 1, false));
    assert_eq!(s.actions, vec!["accept".to_string(), "stop-mandate".to_string()]);
    assert_eq!(s.notes.len(), 3);
}

#[test]
fn authority_requests_carry_their_deadline_their_status_and_what_we_hold() {
    let Body::Authority(a) = doc(fixture!("authority-list.json")).body else {
        panic!("not an authority list document")
    };
    assert!(!a.all);
    assert_eq!((a.requests[0].status.as_str(), a.requests[0].days_left), ("overdue", Some(-1)));
    let r = &a.requests[1];
    assert!(r.gag_order);
    assert_eq!((r.decision.clone(), r.responded_at), (None, None));
    assert_eq!(r.notes.as_deref(), Some("letter of 2026-10-07"));
    assert_eq!((a.summary.open, a.summary.overdue, a.summary.answered), (1, 1, 0));
    let Body::AuthorityShow(s) = doc(fixture!("authority-show.json")).body else {
        panic!("not an authority show document")
    };
    assert_eq!(s.request.authority, "LKA Berlin");
    assert_eq!(s.holdings.len(), 3);
    let drive = &s.holdings[0];
    assert!(drive.exists);
    assert_eq!(drive.kind, "drive");
    assert_eq!(
        drive
            .facts
            .as_ref()
            .and_then(|f| f.get("tier"))
            .and_then(serde_json::Value::as_str),
        Some("100GB")
    );
    assert_eq!(s.holdings[1].kind, "link");
    assert!(!s.holdings[2].exists && s.holdings[2].facts.is_none(), "nothing held");
    assert!(s.notes.iter().any(|n| n.contains("gag order")));
}

#[test]
fn the_new_actions_plan_first_and_name_no_secret() {
    for (name, text, action) in [
        ("rotate", fixture!("secrets-rotate-node-admin-plan.json"), "secrets rotate"),
        ("anchor", fixture!("secrets-anchor-plan.json"), "secrets anchor"),
        ("accept", fixture!("payments-accept-plan.json"), "payments accept"),
        ("stop", fixture!("payments-stop-mandate-plan.json"), "payments stop-mandate"),
        ("respond", fixture!("authority-respond-plan.json"), "authority respond"),
    ] {
        let Body::Action(a) = doc(text).body else {
            panic!("{name}: not an action document")
        };
        assert_eq!(a.action, action, "{name}");
        assert!(a.dry_run && !a.done && a.result.is_null(), "{name}: a plan");
    }
    let Body::Action(rot) = doc(fixture!("secrets-rotate-node-admin-plan.json")).body else {
        panic!("not an action document")
    };
    assert_eq!(rot.details["name"], "node-admin");
    assert_eq!(rot.details["nodes"][0]["node"], "n1");
    assert!(rot.destructive);
    let Body::Action(tm) = doc(fixture!("secrets-rotate-plan.json")).body else {
        panic!("not an action document")
    };
    let generation = &tm.details["generation"];
    assert_eq!(
        (generation["from"].as_i64(), generation["to"].as_i64()),
        (Some(1), Some(2))
    );
    assert_eq!(tm.details["overlap_secs"], 46_800);
    let Body::Action(add) = doc(fixture!("authority-add-done.json")).body else {
        panic!("not an action document")
    };
    assert!(add.done && !add.dry_run);
    assert_eq!(add.result["id"], 3);
}

#[test]
fn customers_reports_incidents_and_link_blocks() {
    let Body::Reports(r) = doc(fixture!("reports.json")).body else {
        panic!("not a reports document")
    };
    assert!(!r.all);
    assert_eq!(r.reports[0].link_id.as_deref(), Some("abc123"));
    assert_eq!(r.reports[1].reporter_email, None);
    let Body::ReportShow(s) = doc(fixture!("reports-show.json")).body else {
        panic!("not a reports show document")
    };
    assert!(!s.report.has_key_material);
    assert_eq!(s.link.map(|l| l.object_key), Some("photos/book.pdf".to_string()));
    let Body::IncidentList(i) = doc(fixture!("incident-list.json")).body else {
        panic!("not an incident list document")
    };
    assert_eq!(i.lockdowns[0].drive.as_deref(), Some("d_7f3a"));
    assert_eq!(i.client_errors[0].count, 4);
    let Body::IncidentDrive(d) = doc(fixture!("incident-drive.json")).body else {
        panic!("not an incident drive document")
    };
    assert_eq!(d.drive.tier, "100GB");
    assert_eq!(d.members[1].removed_at, Some(1_759_800_100));
    assert_eq!(d.revoked_token_families[0].family.as_deref(), Some("f_19"));
    assert_eq!(d.restore_announcements[0].kind, "point_in_time");
    assert!(d.restore_announcements[0].verified);
    let Body::LinkList(l) = doc(fixture!("link-list.json")).body else {
        panic!("not a link list document")
    };
    assert_eq!(l.blocks[0].report_id, Some(1));
}

#[test]
fn releases_settings_and_providers() {
    let Body::RolloutStatus(r) = doc(fixture!("rollout-status.json")).body else {
        panic!("not a rollout status document")
    };
    assert!(!r.halted);
    assert!(r.blocks[0].nodes[2].pending);
    assert_eq!(r.releases[0].version, "v0.2.0");
    let Body::Config(c) = doc(fixture!("config-show.json")).body else {
        panic!("not a config document")
    };
    assert_eq!(c.default_env, "dev");
    assert_eq!(c.effective.turso_url.as_deref(), Some("libsql://127.0.0.1:8080?tls=0"));
    assert!(c.dev.as_ref().is_some_and(|d| d.running));
    assert_eq!(
        c.envs.get("trial").and_then(|e| e.turso_url.clone()).as_deref(),
        Some("libsql://azlin-trial-ops.turso.io")
    );
    let Body::DevStatus(d) = doc(fixture!("dev-status.json")).body else {
        panic!("not a dev status document")
    };
    assert_eq!(d.nodes[0].admin.as_ref().and_then(|a| a.role.as_deref()), Some("leader"));
    assert!(d.nodes[1].admin.is_none());
    assert_eq!(d.services.len(), 4);
    let Body::Providers(p) = doc(fixture!("providers-status.json")).body else {
        panic!("not a providers document")
    };
    assert_eq!(p.providers[0].servers[0].ours.as_deref(), Some("n1"));
    assert_eq!(p.providers[1].servers[0].server.product, "small-2");
    assert_eq!(p.providers[1].servers[0].server.kind, azctl::api::ServerKind::Virtual);
}

#[test]
fn an_action_document_carries_its_plan_and_then_its_result() {
    let Body::Action(a) = doc(fixture!("block-order-plan.json")).body else {
        panic!("not an action document")
    };
    assert_eq!(a.action, "block order");
    assert!(a.dry_run && !a.done && a.costs_money && !a.destructive);
    assert_eq!(a.steps.len(), 3);
    assert_eq!(a.details["count"], 3);
    assert!(a.result.is_null());
    let Body::Action(done) = doc(fixture!("block-order-done.json")).body else {
        panic!("not an action document")
    };
    assert!(done.done && !done.dry_run);
    assert_eq!(done.result["transactions"].as_array().map(Vec::len), Some(3));
    let Body::Action(p) = doc(fixture!("node-provision-plan.json")).body else {
        panic!("not an action document")
    };
    assert!(p.destructive && !p.warnings.is_empty());
    assert_eq!(p.details["slot_taken_by"], "n3");
}

#[test]
fn output_that_is_no_document_says_so() {
    assert!(matches!(parse("", Some(0)), Parsed::Bad(_)));
    assert!(matches!(parse("error: unrecognized subcommand 'connections'", Some(2)), Parsed::Bad(_)));
    assert!(matches!(parse("[1, 2]", Some(0)), Parsed::Bad(_)));
    assert!(
        matches!(
            parse("{\"contract\":2,\"command\":\"status\",\"env\":\"dev\",\"at\":1}", Some(0)),
            Parsed::Bad(_)
        ),
        "another contract"
    );
    // A line of text before the document still finds it.
    let noisy = format!("note: something\n{}", fixture!("status.json").replace('\n', " "));
    assert!(matches!(parse(&noisy, Some(0)), Parsed::Doc(_)));
}

#[test]
fn a_document_of_a_command_without_a_page_is_kept_as_it_came() {
    let text = "{\"contract\":1,\"command\":\"pool list\",\"env\":\"dev\",\"at\":1,\"vouchers\":[]}";
    match parse(text, Some(0)) {
        Parsed::Doc(Document {
            body: Body::Other(v),
            ..
        }) => assert!(v["vouchers"].is_array()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn follow_lines_are_events_and_rollups() {
    let lines: Vec<FollowLine> = fixture!("logs-follow.jsonl").lines().filter_map(parse_line).collect();
    assert_eq!(lines.len(), 3);
    match &lines[0] {
        FollowLine::Rollup(r) => assert_eq!((r.kind.as_str(), r.count), ("slow_disk", 3)),
        other => panic!("{other:?}"),
    }
    match &lines[1] {
        FollowLine::Event(e) => {
            assert_eq!(e.at, 1_759_900_001, "the event's own time, not the line's");
            assert_eq!((e.node.as_str(), e.id), ("n1", Some(18)));
        }
        other => panic!("{other:?}"),
    }
    assert!(parse_line("").is_none());
    assert!(parse_line("   ").is_none());
    assert!(parse_line("not json").is_none());
    let error = "{\"contract\":1,\"command\":\"logs\",\"env\":\"dev\",\"at\":1,\"error\":{\"kind\":\"unreachable\",\"message\":\"sqld\"}}";
    assert!(matches!(parse_line(error), Some(FollowLine::Error(f)) if f.kind == "unreachable"));
}

#[test]
fn the_local_environments_status_says_its_state_its_processes_and_what_the_apps_use() {
    let Body::DevStatus(q) = doc(fixture!("dev-status-quick.json")).body else {
        panic!("not a dev status")
    };
    assert_eq!((q.state.as_str(), q.quick), ("running", true));
    assert_eq!((q.nodes_up, q.nodes_total), (3, 3));
    assert_eq!(q.nodes[0].url, "http://127.0.0.1:9001");
    assert!(q.nodes[0].log.ends_with("n1/s3d.log"));
    assert_eq!(q.services[2].url.as_deref(), Some("http://127.0.0.1:8081"));
    assert!(q.services[3].pid.is_none(), "the proxy was never started");
    let apps = q.apps_config.expect("what the apps use");
    assert!(apps.uses_local);
    assert_eq!(apps.token, "http://127.0.0.1:8081");
    let Body::DevStatus(stopped) = doc(fixture!("dev-status-stopped.json")).body else {
        panic!("not a dev status")
    };
    assert_eq!(stopped.state, "stopped");
    assert!(stopped.nodes.is_empty() && stopped.mode.is_empty());
    let Body::DevStatus(old) = doc(fixture!("dev-status.json")).body else {
        panic!("not a dev status")
    };
    assert_eq!(old.nodes[0].admin.as_ref().and_then(|a| a.role.as_deref()), Some("leader"));
}

#[test]
fn the_keys_name_every_endpoint_and_a_test_drive_comes_masked_unless_revealed() {
    let Body::DevKeys(k) = doc(fixture!("dev-keys.json")).body else {
        panic!("not dev keys")
    };
    assert_eq!(k.token_url.as_deref(), Some("http://127.0.0.1:8081"));
    assert_eq!(k.s3_endpoint, "http://127.0.0.1:9000");
    assert_eq!(k.nodes.len(), 3);
    assert_eq!(k.nodes[2].s3_url, "http://127.0.0.1:9003");
    assert!(!k.secrets_shown);
    let d = &k.drives[0];
    assert_eq!((d.id.as_str(), d.bucket.as_str()), ("d_7f3a", "d-7f3a"));
    assert_eq!(d.secret_access_key.expose(), MASK);
    assert!(d.masked());
    assert_eq!(k.variables[1].name, "AZLIN_TOKEN_URL");
    let Body::DevKeys(shown) = doc(fixture!("dev-keys-shown.json")).body else {
        panic!("not dev keys")
    };
    assert!(shown.secrets_shown && !shown.drives[0].masked());
    // ARCH27 RF10: the shown secrets are in the model, never in its Debug
    let secret = shown.drives[0].secret_access_key.expose().clone();
    assert!(!secret.is_empty() && secret != MASK);
    assert!(!format!("{shown:?}").contains(&secret), "{shown:?}");
}

#[test]
fn the_logs_of_the_local_environment_come_per_process() {
    let Body::DevLogs(l) = doc(fixture!("dev-logs.json")).body else {
        panic!("not dev logs")
    };
    let names: Vec<&str> = l.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["n1", "n2", "n3", "sqld", "lb", "token", "proxy"]);
    assert_eq!(l.files[0].lines.len(), 2);
}

#[test]
fn a_cash_code_shows_its_checkout_and_whether_it_can_be_activated() {
    let Body::CashShow(c) = doc(fixture!("payments-cash-show.json")).body else {
        panic!("not a payments cash show document")
    };
    assert!(c.reads && c.can_activate && c.problems.is_empty());
    assert_eq!(c.mac, "ok");
    assert_eq!(c.checkout_id.as_deref(), Some("ck_aaaqeayeaudaocajbifqydiob4"));
    assert_eq!((c.amount_cents, c.amount_matches), (Some(1188), Some(true)));
    assert_eq!(c.status.as_deref(), Some("awaiting_cash"));
    let k = c.checkout.as_ref().expect("its checkout");
    assert_eq!((k.method.as_str(), k.tier.as_str(), k.months), ("cash", "100GB", 12));
    for (text, action, destructive) in [
        (fixture!("payments-cash-activate-plan.json"), "payments cash activate", false),
        (fixture!("payments-cash-reject-plan.json"), "payments cash reject", true),
    ] {
        let Body::Action(a) = doc(text).body else {
            panic!("{action}: not an action document")
        };
        assert_eq!(a.action, action);
        assert!(a.dry_run && !a.done, "{action}: a plan");
        assert_eq!(a.destructive, destructive, "{action}");
    }
    assert!(!fixture!("payments-cash-show.json").contains("\"drive"), "unlinkable (D37)");
}

#[test]
fn a_drive_s_ban_shows_and_its_actions_plan_first() {
    let banned = fixture!("incident-drive.json").replacen(
        "\"status\":\"active\"",
        "\"status\":\"active\",\"ban_reason\":\"spam\",\"ban_until\":1760072800",
        1,
    );
    let Body::IncidentDrive(d) = doc(&banned).body else {
        panic!("not an incident drive document")
    };
    assert_eq!(d.drive.ban_reason.as_deref(), Some("spam"));
    assert_eq!(d.drive.ban_until, Some(1_760_072_800));
    let Body::IncidentDrive(plain) = doc(fixture!("incident-drive.json")).body else {
        panic!("not an incident drive document")
    };
    assert_eq!((plain.drive.ban_reason, plain.drive.ban_until), (None, None));
    for (text, action, destructive) in [
        (fixture!("drives-ban-plan.json"), "drives ban", true),
        (fixture!("drives-unban-plan.json"), "drives unban", false),
        (fixture!("drives-delete-objects-plan.json"), "drives delete-objects", true),
    ] {
        let Body::Action(a) = doc(text).body else {
            panic!("{action}: not an action document")
        };
        assert_eq!(a.action, action);
        assert!(a.dry_run && !a.done, "{action}: a plan");
        assert_eq!(a.destructive, destructive, "{action}");
    }
    let plan = fixture!("drives-delete-objects-plan.json");
    assert!(!plan.contains(".mkv") && !plan.contains("name"), "no file names: the operator never sees them");
}

#[test]
fn a_message_quoting_commands_keeps_its_words_and_loses_the_commands() {
    assert_eq!(
        without_commands(
            "no secrets repo: `azctl config set secrets.repo <git-url|path>` or `azctl secrets init --local`"
        ),
        "no secrets repo"
    );
    assert_eq!(without_commands("the key is missing (run `azctl keys make`)"), "the key is missing");
    assert_eq!(without_commands("`azctl` is too old"), "azctl is too old", "a name is no command");
    assert_eq!(without_commands("connection refused"), "connection refused");
    assert_eq!(without_commands("no jwt-seed for env trial: run `azctl init`"), "no jwt-seed for env trial");
}

/// azctl writes its prose for a person at a terminal and quotes the commands to type. AzCtl
/// shows the same prose without them: the page offers the action itself.
#[test]
fn every_way_azctl_quotes_a_command_reads_without_it() {
    let cases = [
        // a command in brackets goes with its brackets
        (
            "Look at the node's last boot (`azctl node logs 3 --boot`). If the server hangs, reset it (`azctl node reset`); if it is gone, replace it (`azctl node replace`).",
            "Look at the node's last boot. If the server hangs, reset it; if it is gone, replace it.",
        ),
        // the clause about the command goes, the rest of the sentence stays
        (
            "Nothing to do unless it stays: `azctl repair status` shows the backlog.",
            "Nothing to do unless it stays.",
        ),
        ("Nothing to do; `azctl repair status` shows the progress.", "Nothing to do."),
        (
            "`azctl scrub start --disk <id> --deep`; many findings on one disk: look at its SMART values.",
            "many findings on one disk: look at its SMART values.",
        ),
        ("`azctl offsite status`", ""),
        (
            "test alert recorded: the watcher sends it on its next run (within 5 minutes); `azctl alerts list` shows when it went out",
            "test alert recorded: the watcher sends it on its next run (within 5 minutes)",
        ),
        (
            "the cloud API holds the failover zone and the configured legacy API does not: `azctl providers set dns1 --set api=cloud`",
            "the cloud API holds the failover zone and the configured legacy API does not",
        ),
        // other quoted words stay; only the command and its separator go
        (
            "Check that the node reaches its time servers (node.toml `ntp`, `azctl firewall status`).",
            "Check that the node reaches its time servers (node.toml `ntp`).",
        ),
        (
            "only the token stands in front of them (node.toml [firewall] enabled = true, `azctl node provision` with envs.<env>.node_firewall)",
            "only the token stands in front of them (node.toml [firewall] enabled = true)",
        ),
        (
            "Turn on the node firewall (`azctl firewall enable`) or configure the provider's firewall.",
            "Turn on the node firewall or configure the provider's firewall.",
        ),
        // a lead word that only introduced the command goes with it
        (
            "the dev environment runs on port base 8000, AZLIN_DEV_PORT_BASE asks for 9000: unset it, or `azctl dev down` first",
            "the dev environment runs on port base 8000, AZLIN_DEV_PORT_BASE asks for 9000: unset it",
        ),
        ("reset it with `azctl node reset` if it hangs", "reset it if it hangs"),
        // a command a sentence cannot lose is named, never quoted as something to type
        (
            "customers of older versions keep their prices until `azctl prices schedule` moves them, with notice",
            "customers of older versions keep their prices until prices schedule moves them, with notice",
        ),
    ];
    for (azctls, shown) in cases {
        assert_eq!(without_commands(azctls), shown, "from {azctls:?}");
        assert!(!without_commands(azctls).contains("azctl "), "{azctls:?}");
    }
}

/// azctl does not always quote its commands: an unquoted `azctl <command> ...` goes the same
/// way, a text that is nothing but a command goes whole, and azctl's name before anything but
/// a command stays.
#[test]
fn an_unquoted_command_reads_without_it_too() {
    let cases = [
        (
            "n1 (qemu-x86-v1-virtio) installs v0.4.0 only when its desired_release names it: azctl rollout start",
            "n1 (qemu-x86-v1-virtio) installs v0.4.0 only when its desired_release names it",
        ),
        ("azctl disk weight 4 500", ""),
        ("azctl disk replace <serial of d1> (or try again: azctl disk burnin n1 d1)", ""),
        ("azctl build --image generic-x86-v1 --offline at tag v0.6.0", ""),
        (
            "the map has it in, but this node never burned it in: azctl disk state 4 draining, then azctl disk burnin n1 d1",
            "the map has it in, but this node never burned it in",
        ),
        (
            "n3 has no admin token: it cannot be anchored from here (the hard reset: azctl node move n3 <its server> --keep-data)",
            "n3 has no admin token: it cannot be anchored from here (the hard reset)",
        ),
        // azctl's name before what it does is no command
        ("azctl prepares the returns; you file them in Mein ELSTER", "azctl prepares the returns; you file them in Mein ELSTER"),
        ("azctl has no command that purges early.", "azctl has no command that purges early."),
    ];
    for (azctls, shown) in cases {
        assert_eq!(without_commands(azctls), shown, "from {azctls:?}");
    }
}

/// What finishes a run that stopped halfway: azctl names the command; AzCtl keeps only the
/// words a person acts on and shows nothing when the command was all.
#[test]
fn the_next_step_of_a_halfway_run_shows_without_its_command() {
    assert_eq!(next_words("azctl status b1"), None);
    assert_eq!(
        next_words("azctl server add --name s2 ... again is refused; finish by hand: node.toml, secrets, draft")
            .as_deref(),
        Some("finish by hand: node.toml, secrets, draft")
    );
    assert_eq!(next_words("ask the provider; then `azctl block secret-rotate b1`").as_deref(), Some("ask the provider"));
}

/// TESTREVIEW27 model_tests.rs:945: every fixture file - not only the ones the table above
/// names; 37 were in no test - reads as a document of the command its file is named after (or
/// as an error document), never as "no document of this contract", never as a command AzCtl
/// has no page for; a `-plan` file is a dry run. The test below accepted a fixture that did not
/// read at all.
#[test]
fn every_fixture_file_is_a_document_of_its_command() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut read = 0;
    for entry in std::fs::read_dir(&dir).expect("the fixtures") {
        let path = entry.expect("an entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
        let text = std::fs::read_to_string(&path).expect("a fixture");
        let raw: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        let command = raw["command"].as_str().unwrap_or_default().to_string();
        assert!(
            !command.is_empty() && stem.starts_with(&command.replace(' ', "-")),
            "{stem}.json is a document of `{command}`: name it after its command"
        );
        match parse(&text, Some(0)) {
            Parsed::Doc(d) => {
                assert_eq!(d.head.command.as_deref(), Some(command.as_str()), "{stem}");
                assert_eq!(d.head.contract, CONTRACT, "{stem}");
                assert!(!matches!(d.body, Body::Other(_)), "{stem}: read as a command AzCtl has no page for");
                if let Body::Action(a) = &d.body {
                    if stem.ends_with("-plan") {
                        assert!(a.dry_run && !a.done, "{stem}: a plan is a dry run");
                    }
                }
            }
            Parsed::Error(f) => assert!(!f.kind.is_empty(), "{stem}: an error document names its kind"),
            Parsed::Bad(why) => panic!("{stem}.json does not read: {why}"),
        }
        read += 1;
    }
    assert!(read > 150, "{read} fixtures");
}

/// No document AzCtl reads shows a command to type: every fixture parsed, every word of it.
#[test]
fn no_fixture_shows_a_command_to_type_once_read() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut read = 0;
    for entry in std::fs::read_dir(&dir).expect("the fixtures") {
        let path = entry.expect("an entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("a fixture");
        let shown = format!("{:?}", parse(&text, Some(0)));
        assert!(!shown.contains("`azctl "), "{}: {shown}", path.display());
        for command in AZCTL_COMMANDS {
            assert!(!shown.contains(&format!("azctl {command} ")), "{}: {shown}", path.display());
        }
        read += 1;
    }
    assert!(read > 100, "{read} fixtures");
}

/// The Local page's typed answers: a start and an evacuation are the action documents the CLI
/// prints, a new disk or server an action document of its own with what it did, the moves a
/// body of their own that reads the same as the CLI's document.
#[test]
fn the_local_environments_typed_answers_are_documents_the_pages_read() {
    use crate::runner::Answer;
    let mut a = azctl::api::Action::new("dev up", false, "Started the local environment: 1 of 1 nodes up");
    a.finish(serde_json::json!({ "already_up": false }));
    let Parsed::Doc(d) = of_answer(Ok(Answer::Action(a)), Some("dev"), "dev up") else {
        panic!("a typed answer is a document")
    };
    match d.body {
        Body::Action(x) => {
            assert!(x.done && !x.dry_run);
            assert_eq!(x.summary, "Started the local environment: 1 of 1 nodes up");
        }
        other => panic!("not an action: {other:?}"),
    }
    let added = azctl::api::DiskAdded {
        node: "n1".into(),
        label: "azlin-data3".into(),
        bay: 3,
        tag: None,
        size_bytes: None,
        store: azctl::api::StoreKind::Block,
        rebalancing: true,
        map_epoch: None,
    };
    let Parsed::Doc(d) = of_answer(Ok(Answer::DiskAdded(added.clone())), Some("dev"), "dev disk add") else {
        panic!("a typed answer is a document")
    };
    match d.body {
        Body::Action(x) => {
            assert!(x.done);
            assert_eq!(x.action, "dev disk add");
            assert_eq!(x.summary, added.summary());
            assert_eq!(x.result["label"], "azlin-data3");
        }
        other => panic!("not an action: {other:?}"),
    }
    let moves: azctl::api::RebalanceDoc = serde_json::from_str(fixture!("dev-rebalance.json")).unwrap();
    let Parsed::Doc(d) = of_answer(Ok(Answer::Rebalance(moves.clone())), Some("dev"), "dev rebalance") else {
        panic!("a typed answer is a document")
    };
    assert_eq!(d.body, Body::Rebalance(moves));
    assert_eq!(doc(fixture!("dev-rebalance.json")).body, d.body, "the CLI's document reads the same");
}

/// The light's document says how the environment was started: its preset, its store, whether
/// its VMs take a new disk, what each node has.
#[test]
fn the_quick_status_names_the_preset_the_store_and_the_disks() {
    let Body::DevStatus(q) = doc(fixture!("dev-status-quick.json")).body else {
        panic!("a dev status")
    };
    assert_eq!(q.preset, None);
    assert_eq!(q.store, "block");
    assert!(!q.hotplug);
    assert_eq!((q.disks_per_node, q.vm_memory_mb), (2, 1024));
}

/// TESTREVIEW27 model_tests.rs:1028: the GUI's audit model is `#[serde(default)]`, and the test
/// below feeds it hand-written JSON, so an azctl that renamed `chain` would show a tampered chain
/// as fine. Here azctl's own document, as the CLI prints it, reads with its broken chain.
#[test]
fn azctls_audit_doc_reads_with_its_broken_chain() {
    let cli = azctl::api::AuditDoc {
        days: azctl::api::Days::new(30),
        action: None,
        entries: vec![azctl::api::AuditEntry {
            at: 1,
            actor: "felix".into(),
            action: "block rekey".into(),
            detail: Some("b1".into()),
            key_id: Some("op-1a2b".into()),
        }],
        truncated: false,
        chain: "row 7 was changed after it was written".into(),
    };
    let mut v = serde_json::to_value(&cli).unwrap();
    for (k, val) in [
        ("contract", serde_json::json!(1)),
        ("command", serde_json::json!("audit")),
        ("env", serde_json::json!("live")),
        ("at", serde_json::json!(1)),
    ] {
        v[k] = val;
    }
    let Body::Audit(a) = doc(&v.to_string()).body else {
        panic!("not an audit")
    };
    assert!(a.chain_broken(), "{a:?}");
    assert_eq!(a.entries[0].key_id.as_deref(), Some("op-1a2b"));
    assert_eq!(a.entries.len(), 1);
}

/// The operator actions name the key that signed each row, and say where the signed chain
/// breaks (M13); an azctl from before signed rows says nothing of a chain.
#[test]
fn the_audit_names_each_rows_key_and_where_its_chain_breaks() {
    let json = r#"{"contract":1,"command":"audit","env":"live","at":1,"days":30,"action":null,"entries":[{"at":1,"actor":"felix","action":"block rekey","detail":"b1","key_id":"op-1a2b"}],"truncated":false,"chain":"row 7 was changed after it was written"}"#;
    let Body::Audit(a) = doc(json).body else {
        panic!("not an audit")
    };
    assert_eq!(a.entries[0].key_id.as_deref(), Some("op-1a2b"));
    assert!(a.chain_broken());
    let Body::Audit(old) = doc(fixture!("audit.json")).body else {
        panic!("not an audit")
    };
    assert!(!old.chain_broken());
}
