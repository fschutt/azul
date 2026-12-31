//! No azul types here: the arguments AzCtl hands azctl, tested without a window.

use super::*;

fn v(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn a_plan_is_the_arguments_with_dry_run_and_the_run_the_same_with_yes() {
    let r = block_order("big-12", "3", "dc-a", false).expect("valid");
    assert_eq!(r.kind, ActionKind::BlockOrder);
    assert_eq!(
        r.args,
        v(&["block", "order", "--type", "big-12", "--count", "3", "--locations", "dc-a"])
    );
    assert_eq!(r.plan_args().last().map(String::as_str), Some("--dry-run"));
    assert_eq!(r.run_args().last().map(String::as_str), Some("--yes"));
    assert!(!r.run_args().iter().any(|a| a == "--dry-run"));
    assert_eq!(run_args_from_plan(&r.plan_args()), r.run_args());
    assert_eq!(r.label(), "block order");
}

#[test]
fn every_command_runs_with_json_and_its_environment_first() {
    assert_eq!(full_args(Some("dev"), &v(&["status"])), v(&["--json", "--env", "dev", "status"]));
    assert_eq!(full_args(None, &v(&["config", "show"])), v(&["--json", "config", "show"]));
}

#[test]
fn the_server_order_checks_its_fields() {
    let _words = crate::l10n::in_english();
    let untyped = block_order("", "3", "", false).expect("the product is the provider's choice");
    assert_eq!(untyped.args, v(&["block", "order", "--count", "3"]), "no --type without a product");
    assert!(block_order("big-12", "three", "", false).is_err());
    assert!(block_order("big-12", "0", "", false).is_err());
    assert!(block_order("big-12", "21", "", false).is_err());
    let r = block_order(" BIG-12 ", "6", " dc-a, dc-c ", true).expect("valid");
    assert_eq!(
        r.args,
        v(&[
            "block",
            "order",
            "--type",
            "BIG-12",
            "--count",
            "6",
            "--locations",
            "dc-a,dc-c",
            "--uplink-10g"
        ])
    );
    let r = block_order("big-12", "3", "", false).expect("valid");
    assert!(!r.args.iter().any(|a| a == "--locations"), "no locations: azctl's choice");
}

/// ARCH27 C43: AzCtl had no field for the rescue system's host key, so its provisioning runs could
/// only warn with the fingerprint they saw. The fingerprint read in the provider's console goes
/// along as `--host-key` (trimmed); left empty, none.
#[test]
fn c43_the_rescue_host_key_read_in_the_console_goes_along() {
    let form = ProvisionForm {
        server: "2345003",
        block: "b1",
        slot: "2",
        boot_disk: "/dev/sda",
        data_disks: "/dev/sdb",
        host_key: " SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8 ",
        ..ProvisionForm::default()
    };
    let r = node_provision(&form).expect("valid");
    assert_eq!(
        r.args[r.args.len() - 2..],
        v(&["--host-key", "SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8"])[..]
    );
    let none = node_provision(&ProvisionForm { host_key: "  ", ..form }).expect("valid");
    assert!(!none.args.iter().any(|a| a == "--host-key"), "{:?}", none.args);
}

#[test]
fn provisioning_takes_a_server_the_provider_has_or_creates_a_virtual_one() {
    let _words = crate::l10n::in_english();
    let dedicated = node_provision(&ProvisionForm {
        server: "2345003",
        block: "b1",
        slot: "2",
        location: "dc-a",
        boot_disk: "/dev/disk/by-id/nvme-a",
        data_disks: "/dev/sdb, /dev/sdc",
        ..ProvisionForm::default()
    })
    .expect("valid");
    assert_eq!(
        dedicated.args,
        v(&[
            "node", "provision", "2345003", "--block", "b1", "--slot", "2", "--boot-disk",
            "/dev/disk/by-id/nvme-a", "--data-disk", "/dev/sdb", "--data-disk", "/dev/sdc"
        ])
    );
    assert!(dedicated.long_running());
    // the metadata SSD, when named, goes along; empty, none (the metadata stays on the data disks)
    let with_ssd = node_provision(&ProvisionForm {
        server: "2345003",
        block: "b1",
        slot: "2",
        boot_disk: "/dev/disk/by-id/nvme-a",
        data_disks: "/dev/sdb",
        meta_disk: " /dev/disk/by-id/nvme-meta ",
        ..ProvisionForm::default()
    })
    .expect("valid");
    assert_eq!(
        with_ssd.args,
        v(&[
            "node", "provision", "2345003", "--block", "b1", "--slot", "2", "--boot-disk",
            "/dev/disk/by-id/nvme-a", "--data-disk", "/dev/sdb", "--meta-disk", "/dev/disk/by-id/nvme-meta"
        ])
    );
    // azctl refuses a dedicated server without its disks: the form says so before
    let no_data = ProvisionForm {
        server: "2345003",
        block: "b1",
        slot: "2",
        boot_disk: "/dev/sda",
        ..ProvisionForm::default()
    };
    assert!(node_provision(&no_data).is_err(), "no data disk");
    assert!(node_provision(&ProvisionForm { boot_disk: "", data_disks: "/dev/sdb", ..no_data }).is_err(), "no boot disk");
    let created = node_provision(&ProvisionForm {
        server: "test-1",
        block: "b2",
        slot: "0",
        create: "small",
        location: "dc-b",
        ip: "203.0.113.9",
        ..ProvisionForm::default()
    })
    .expect("valid");
    assert_eq!(
        created.args,
        v(&[
            "node",
            "provision",
            "test-1",
            "--block",
            "b2",
            "--slot",
            "0",
            "--create",
            "small",
            "--location",
            "dc-b",
            "--ip",
            "203.0.113.9"
        ])
    );
    assert!(node_provision(&ProvisionForm { block: "b1", slot: "0", ..ProvisionForm::default() }).is_err());
    assert!(node_provision(&ProvisionForm { server: "1", slot: "0", ..ProvisionForm::default() }).is_err());
    assert!(node_provision(&ProvisionForm { server: "1", block: "b1", slot: "x", ..ProvisionForm::default() }).is_err());
}

#[test]
fn the_overflow_names_no_key_only_where_and_how() {
    let _words = crate::l10n::in_english();
    let r = overflow_up(&OverflowForm {
        endpoint: "https://s3.example.com",
        bucket: "azlin-overflow",
        ..OverflowForm::default()
    })
    .expect("valid");
    assert_eq!(
        r.args,
        v(&["overflow", "up", "--endpoint", "https://s3.example.com", "--bucket", "azlin-overflow"])
    );
    assert!(!r.args.iter().any(|a| a.contains("key")), "keys come from azctl's secrets");
    let all = overflow_up(&OverflowForm {
        endpoint: "",
        bucket: "",
        name: "b-ovf",
        layout: "4+2",
        server_type: "medium",
        location: "dc-c",
    })
    .expect("valid");
    assert_eq!(
        all.args,
        v(&["overflow", "up", "--name", "b-ovf", "--layout", "4+2", "--server-type", "medium", "--location", "dc-c"])
    );
    assert!(overflow_up(&OverflowForm { layout: "two", ..OverflowForm::default() }).is_err());
}

#[test]
fn releases_disks_secrets_and_customers_build_their_arguments() {
    let _words = crate::l10n::in_english();
    assert_eq!(rollout_start("v0.2.0", "").expect("valid").args, v(&["rollout", "start", "v0.2.0"]));
    assert_eq!(
        rollout_start("v0.2.0", "b1").expect("valid").args,
        v(&["rollout", "start", "v0.2.0", "--block", "b1"])
    );
    assert!(rollout_start(" ", "").is_err());
    assert!(rollout_start("v0.2.0", "").expect("valid").long_running());
    assert_eq!(rollout_halt("").expect("valid").args, v(&["rollout", "halt"]));
    assert_eq!(
        rollout_halt("bad canary").expect("valid").args,
        v(&["rollout", "halt", "--reason", "bad canary"])
    );
    assert!(!rollout_halt("").expect("valid").long_running());
    assert_eq!(rollout_resume().args, v(&["rollout", "resume"]));
    assert_eq!(rollback("v0.1.0", "").expect("valid").args, v(&["rollback", "v0.1.0"]));
    assert_eq!(
        disk_evacuate("n2", "azlin-data1").expect("valid").args,
        v(&["disk", "evacuate", "n2", "azlin-data1"])
    );
    assert!(disk_evacuate("n2", "").is_err());
    assert_eq!(disk_rebalance("n2").expect("valid").args, v(&["disk", "rebalance", "n2"]));
    assert_eq!(
        secrets_rotate("token-master").expect("valid").args,
        v(&["secrets", "rotate", "token-master"])
    );
    assert_eq!(issuer_keys("").expect("valid").args, v(&["secrets", "issuer-keys"]));
    assert_eq!(
        issuer_keys("2027").expect("valid").args,
        v(&["secrets", "issuer-keys", "--year", "2027"])
    );
    assert!(issuer_keys("twenty").is_err());
    assert!(issuer_keys("1999").is_err());
    assert_eq!(revoke("d_7f3a", "").expect("valid").args, v(&["revoke", "d_7f3a"]));
    assert_eq!(
        revoke("d_7f3a", "m_phone").expect("valid").args,
        v(&["revoke", "d_7f3a", "--member", "m_phone"])
    );
    assert!(revoke("", "m").is_err());
    assert_eq!(link_unblock("qq1234").expect("valid").args, v(&["link", "unblock", "qq1234"]));
    assert_eq!(
        reports_decide("1", "copyright: confirmed", true).expect("valid").args,
        v(&["reports", "decide", "1", "copyright: confirmed", "--block"])
    );
    assert_eq!(
        reports_decide("2", "no breach", false).expect("valid").args,
        v(&["reports", "decide", "2", "no breach"])
    );
    assert!(reports_decide("x", "y", false).is_err());
    assert!(reports_decide("1", " ", false).is_err());
}

#[test]
fn a_capacity_suggestion_becomes_the_action_it_names() {
    let order = from_suggestion(&v(&["block", "order", "--count", "3"])).expect("known");
    assert_eq!(order.kind, ActionKind::BlockOrder);
    assert_eq!(order.args, v(&["block", "order", "--count", "3"]), "the suggestion names no product");
    assert_eq!(from_suggestion(&v(&["overflow", "up"])).expect("known").kind, ActionKind::OverflowUp);
    assert!(from_suggestion(&v(&["dev", "down", "--wipe"])).is_none(), "only the actions AzCtl knows");
    assert!(from_suggestion(&v(&["block", "order", "--yes"])).is_none(), "never a suggested --yes");
    assert!(from_suggestion(&[]).is_none());
}

/// Re-key and a server's new database token are planned, then confirmed, never typed.
#[test]
fn a_block_rekey_and_a_servers_new_database_token_are_planned_then_run() {
    let _words = crate::l10n::in_english();
    let rekey = block_rekey(" b1 ").expect("a block");
    assert_eq!(rekey.args, v(&["block", "rekey", "b1"]));
    assert_eq!(rekey.plan_args(), v(&["block", "rekey", "b1", "--dry-run"]));
    assert_eq!(rekey.run_args(), v(&["block", "rekey", "b1", "--yes"]));
    assert!(block_rekey(" ").is_err());
    let give = node_token_give("n2").expect("a node");
    assert_eq!(give.args, v(&["node", "token", "give", "n2"]));
    assert_eq!(give.kind, ActionKind::NodeTokenGive);
    assert!(node_token_give("").is_err());
}

#[test]
fn every_action_has_its_command_path() {
    let kinds = [
        (ActionKind::BlockOrder, "block order"),
        (ActionKind::NodeProvision, "node provision"),
        (ActionKind::OverflowUp, "overflow up"),
        (ActionKind::RolloutStart, "rollout start"),
        (ActionKind::RolloutHalt, "rollout halt"),
        (ActionKind::RolloutResume, "rollout resume"),
        (ActionKind::Rollback, "rollback"),
        (ActionKind::DiskEvacuate, "disk evacuate"),
        (ActionKind::DiskRebalance, "disk rebalance"),
        (ActionKind::SecretsRotate, "secrets rotate"),
        (ActionKind::IssuerKeys, "secrets issuer-keys"),
        (ActionKind::Revoke, "revoke"),
        (ActionKind::LinkUnblock, "link unblock"),
        (ActionKind::ReportsDecide, "reports decide"),
        (ActionKind::PaymentsAccept, "payments accept"),
        (ActionKind::PaymentsStopMandate, "payments stop-mandate"),
        (ActionKind::AuthorityRespond, "authority respond"),
        (ActionKind::NodeAdminRotate, "secrets rotate"),
        (ActionKind::SecretsAnchor, "secrets anchor"),
        (ActionKind::SecretsInit, "secrets init"),
        (ActionKind::ImageActivate, "image activate"),
        (ActionKind::ImageRetire, "image retire"),
        (ActionKind::ImageGc, "image gc"),
        (ActionKind::OffsiteRepair, "offsite repair"),
        (ActionKind::FinanceFiled, "finance filed"),
        (ActionKind::FinancePost, "finance post"),
        (ActionKind::FinanceYearend, "finance yearend"),
        (ActionKind::CashActivate, "payments cash activate"),
        (ActionKind::CashReject, "payments cash reject"),
        (ActionKind::DrivesBan, "drives ban"),
        (ActionKind::DrivesUnban, "drives unban"),
        (ActionKind::DrivesDeleteObjects, "drives delete-objects"),
        (ActionKind::BlockRekey, "block rekey"),
        (ActionKind::NodeTokenGive, "node token give"),
    ];
    for (kind, label) in kinds {
        assert_eq!(kind.label(), label);
    }
}

#[test]
fn payment_actions_take_the_events_id() {
    let _words = crate::l10n::in_english();
    let accept = payments_accept("7", "").expect("valid");
    assert_eq!(accept.kind, ActionKind::PaymentsAccept);
    assert_eq!(accept.args, v(&["payments", "accept", "7"]));
    assert_eq!(accept.plan_args(), v(&["payments", "accept", "7", "--dry-run"]));
    assert_eq!(accept.run_args(), v(&["payments", "accept", "7", "--yes"]));
    assert_eq!(
        payments_accept(" 7 ", " first reversal ").expect("valid").args,
        v(&["payments", "accept", "7", "--note", "first reversal"])
    );
    assert!(payments_accept("seven", "").is_err());
    assert!(payments_accept("0", "").is_err(), "ids start at 1");
    assert!(payments_accept("-3", "").is_err());
    let stop = payments_stop_mandate("9").expect("valid");
    assert_eq!(stop.kind, ActionKind::PaymentsStopMandate);
    assert_eq!(stop.args, v(&["payments", "stop-mandate", "9"]));
    assert!(payments_stop_mandate("").is_err());
    assert!(!stop.long_running());
}

#[test]
fn an_authority_response_names_the_decision_and_what_was_handed_over() {
    let _words = crate::l10n::in_english();
    let r = authority_respond("1", "partially complied", "tier and status of d_7f3a", "")
        .expect("valid");
    assert_eq!(r.kind, ActionKind::AuthorityRespond);
    assert_eq!(
        r.args,
        v(&[
            "authority",
            "respond",
            "1",
            "--decision",
            "partially complied",
            "--provided",
            "tier and status of d_7f3a"
        ])
    );
    assert_eq!(r.run_args().last().map(String::as_str), Some("--yes"));
    let noted = authority_respond("1", "refused", "nothing", " no legal basis named ")
        .expect("valid");
    assert_eq!(
        noted.args[7..],
        ["--notes".to_string(), "no legal basis named".to_string()]
    );
    assert!(authority_respond("1", " ", "nothing", "").is_err(), "a decision");
    assert!(
        authority_respond("1", "refused", "", "").is_err(),
        "what was handed over (\"nothing\" is an answer)"
    );
    assert!(authority_respond("one", "refused", "nothing", "").is_err());
}

#[test]
fn admin_tokens_rotate_and_nodes_anchor_one_by_one_or_all_at_once() {
    let _words = crate::l10n::in_english();
    let one = node_admin_rotate("n1").expect("valid");
    assert_eq!(one.kind, ActionKind::NodeAdminRotate);
    assert_eq!(one.args, v(&["secrets", "rotate", "node-admin", "n1"]));
    assert_eq!(one.plan_args(), v(&["secrets", "rotate", "node-admin", "n1", "--dry-run"]));
    assert_eq!(one.run_args(), v(&["secrets", "rotate", "node-admin", "n1", "--yes"]));
    assert_eq!(one.label(), "secrets rotate");
    assert!(one.long_running(), "it waits on the nodes");
    assert!(node_admin_rotate(" ").is_err());
    let all = node_admin_rotate_all();
    assert_eq!(all.args, v(&["secrets", "rotate", "node-admin", "--all"]));
    assert_eq!(all.run_args(), v(&["secrets", "rotate", "node-admin", "--all", "--yes"]));
    let anchor = secrets_anchor("n2").expect("valid");
    assert_eq!(anchor.kind, ActionKind::SecretsAnchor);
    assert_eq!(anchor.args, v(&["secrets", "anchor", "n2"]));
    assert!(anchor.long_running());
    assert!(secrets_anchor("").is_err());
    assert_eq!(secrets_anchor_all().args, v(&["secrets", "anchor", "--all"]));
    assert_eq!(secrets_anchor_all().label(), "secrets anchor");
}

#[test]
fn the_local_environments_changes_are_plans_with_their_own_labels() {
    let _words = crate::l10n::in_english();
    let wipe = dev_down_wipe();
    assert_eq!(wipe.label(), "dev down");
    assert_eq!(wipe.plan_args(), v(&["dev", "down", "--wipe", "--dry-run"]));
    assert_eq!(wipe.run_args(), v(&["dev", "down", "--wipe", "--yes"]));
    assert!(wipe.long_running(), "stopping every process takes a while");
    let delete = dev_drive_delete(" d_7f3a ").expect("valid");
    assert_eq!(delete.args, v(&["dev", "drive", "delete", "d_7f3a"]));
    assert_eq!(delete.label(), "dev drive delete");
    assert!(dev_drive_delete("  ").is_err());
    assert_eq!(dev_use_local().run_args(), v(&["dev", "use-local", "--yes"]));
    assert_eq!(dev_use_local().kind, ActionKind::DevUseLocal);
    assert_eq!(dev_use_default().plan_args(), v(&["dev", "use-default", "--dry-run"]));
}

#[test]
fn a_return_is_recorded_as_filed_with_its_period_and_reference() {
    let _words = crate::l10n::in_english();
    let oss = finance_filed("oss", "2026-Q4", " BZSt-0001 ").expect("valid");
    assert_eq!(oss.kind, ActionKind::FinanceFiled);
    let want = v(&["finance", "filed", "oss", "2026-Q4", "--reference", "BZSt-0001"]);
    assert_eq!(oss.args, want);
    let ustva = finance_filed("ustva", "2026-10", "").expect("no reference is allowed");
    assert_eq!(ustva.args, v(&["finance", "filed", "ustva", "2026-10"]));
    assert!(finance_filed("vat", "2026-10", "").is_err(), "ustva, oss, zm or ust_annual");
    assert!(finance_filed("oss", " ", "").is_err(), "a period");
    let post = finance_post();
    assert_eq!(post.kind, ActionKind::FinancePost);
    assert_eq!(post.plan_args(), v(&["finance", "post", "--dry-run"]));
    assert!(!post.long_running());
}

#[test]
fn closing_a_year_is_planned_with_its_year() {
    let _words = crate::l10n::in_english();
    let close = finance_yearend(" 2026 ").expect("valid");
    assert_eq!(close.kind, ActionKind::FinanceYearend);
    assert_eq!(
        close.plan_args(),
        v(&["finance", "yearend", "--post", "--year", "2026", "--dry-run"])
    );
    assert_eq!(
        close.run_args(),
        v(&["finance", "yearend", "--post", "--year", "2026", "--yes"])
    );
    assert!(finance_yearend("26").is_err());
    assert!(finance_yearend("").is_err());
}

#[test]
fn cash_actions_take_the_code_what_arrived_in_euros_and_a_reason() {
    let _words = crate::l10n::in_english();
    let code = "AZC1-AAAQ-EAYE-AUDA";
    let a = cash_activate(code, "11.88", false).expect("valid");
    assert_eq!(a.kind, ActionKind::CashActivate);
    assert_eq!(a.args, v(&["payments", "cash", "activate", code, "--received", "1188"]));
    assert_eq!(a.label(), "payments cash activate");
    assert_eq!(a.plan_args().last().map(String::as_str), Some("--dry-run"));
    assert_eq!(cash_activate(code, " 12 ", false).expect("valid").args[5], "1200");
    let short = cash_activate(&format!(" {code} "), "11,8", true).expect("valid");
    assert_eq!(
        short.args,
        v(&["payments", "cash", "activate", code, "--received", "1180", "--accept-short"])
    );
    assert!(cash_activate("", "11.88", false).is_err(), "no code");
    assert!(cash_activate(code, "", false).is_err(), "nothing typed");
    assert!(cash_activate(code, "eleven", false).is_err());
    assert!(cash_activate(code, "11.888", false).is_err(), "cents at most");
    assert!(cash_activate(code, "0", false).is_err(), "something arrived");
    assert!(cash_activate(code, "-5", false).is_err());
    let r = cash_reject(code, " the envelope was empty ").expect("valid");
    assert_eq!(r.kind, ActionKind::CashReject);
    assert_eq!(r.args, v(&["payments", "cash", "reject", code, "--reason", "the envelope was empty"]));
    assert!(cash_reject(code, "  ").is_err());
    assert!(cash_reject("", "why").is_err());
    assert!(cash_reject(code, &"x".repeat(301)).is_err());
    assert!(cash_reject(code, "two\nlines").is_err());
    assert!(!a.long_running() && !r.long_running());
}

#[test]
fn drive_actions_ban_with_a_reason_and_hours_unban_and_delete_by_link_or_keys() {
    let _words = crate::l10n::in_english();
    let b = drives_ban("d_7f3a", " repeated infringing uploads ", " 48 ").expect("valid");
    assert_eq!(b.kind, ActionKind::DrivesBan);
    assert_eq!(b.args, v(&["drives", "ban", "d_7f3a", "--reason", "repeated infringing uploads", "--grace", "48"]));
    assert_eq!(b.plan_args().last().map(String::as_str), Some("--dry-run"));
    assert!(drives_ban("", "x", "48").is_err(), "no drive");
    assert!(drives_ban("d_7f3a", " ", "48").is_err(), "no reason");
    assert!(drives_ban("d_7f3a", "two\nlines", "48").is_err());
    assert!(drives_ban("d_7f3a", &"x".repeat(301), "48").is_err());
    assert!(drives_ban("d_7f3a", "x", "two days").is_err());
    assert!(drives_ban("d_7f3a", "x", "721").is_err());
    assert!(drives_ban("d_7f3a", "x", "-1").is_err());
    assert_eq!(drives_ban("d_7f3a", "x", "0").expect("it locks at once").args[6], "0");
    let u = drives_unban(" d_7f3a ").expect("valid");
    assert_eq!(u.kind, ActionKind::DrivesUnban);
    assert_eq!(u.args, v(&["drives", "unban", "d_7f3a"]));
    assert!(drives_unban("").is_err());
    let link = "https://dl.azlin.io/s/00ff#k=ab";
    let d = drives_delete_objects("d_7f3a", link, "", "reported film").expect("valid");
    assert_eq!(d.kind, ActionKind::DrivesDeleteObjects);
    assert_eq!(d.args, v(&["drives", "delete-objects", "d_7f3a", "--share", link, "--reason", "reported film"]));
    let k = drives_delete_objects("d_7f3a", " ", "data/ab/1, data/cd/2\ndata/ef/3", "x").expect("valid");
    assert_eq!(
        k.args,
        v(&["drives", "delete-objects", "d_7f3a", "--key", "data/ab/1", "--key", "data/cd/2", "--key", "data/ef/3", "--reason", "x"])
    );
    assert!(drives_delete_objects("d_7f3a", link, "data/ab/1", "x").is_err(), "not both");
    assert!(drives_delete_objects("d_7f3a", "", "", "x").is_err(), "neither");
    assert!(drives_delete_objects("d_7f3a", link, "", "").is_err(), "a reason");
    for r in [&b, &u, &d] {
        assert!(!r.long_running());
    }
}

/// An object whose chunks are lost comes back from the off-site copy on a button, not in a
/// terminal: the node, the bucket and the key, each required; planned, then confirmed.
#[test]
fn an_object_is_repaired_from_the_offsite_copy_with_its_node_bucket_and_key() {
    let _words = crate::l10n::in_english();
    let r = offsite_repair(" n1 ", "photos", " 2026/beach.jpg ").unwrap();
    assert_eq!(r.kind, ActionKind::OffsiteRepair);
    assert_eq!(
        r.plan_args(),
        v(&["offsite", "repair", "--node", "n1", "--bucket", "photos", "--key", "2026/beach.jpg", "--dry-run"])
    );
    assert!(offsite_repair("", "photos", "a").is_err(), "the node");
    assert!(offsite_repair("n1", " ", "a").is_err(), "the bucket");
    assert!(offsite_repair("n1", "photos", "").is_err(), "the key");
}

#[test]
fn an_image_is_imported_from_a_run_or_a_folder_and_activated_with_its_approval() {
    let _words = crate::l10n::in_english();
    assert_eq!(image_import("1234", "").unwrap(), v(&["image", "import-ci", "--run", "1234"]));
    assert_eq!(image_import("", "/tmp/ci").unwrap(), v(&["image", "import-ci", "--dir", "/tmp/ci"]));
    assert!(image_import("", "").is_err() && image_import("1", "/x").is_err(), "one of the two");
    let a = image_activate("generic-x86-v1", "v0.5.0", "/tmp/approval.json").expect("valid");
    assert_eq!(a.kind, ActionKind::ImageActivate);
    assert_eq!(
        a.args,
        v(&["image", "activate", "generic-x86-v1", "v0.5.0", "--approval", "/tmp/approval.json", "--confirm", "v0.5.0"])
    );
    assert!(image_activate("generic-x86-v1", "v0.5.0", " ").is_err(), "no approval, no activation");
    assert_eq!(image_retire("generic-x86-v1", "v0.3.0").args, v(&["image", "retire", "generic-x86-v1", "v0.3.0"]));
    assert_eq!(image_gc().plan_args(), v(&["image", "gc", "--dry-run"]));
}

/// Evacuating a disk of the local environment plans first, like every change that takes data
/// off a disk, and runs after the confirm.
#[test]
fn evacuating_a_local_disk_is_a_plan_then_a_confirmed_run() {
    let _words = crate::l10n::in_english();
    let r = dev_disk_evacuate(" n1 ", " azlin-data0 ").expect("valid");
    assert_eq!(r.kind, ActionKind::DevDiskEvacuate);
    assert_eq!(r.label(), "dev disk evacuate");
    assert_eq!(
        r.plan_args(),
        v(&["dev", "disk", "evacuate", "--node", "n1", "--disk", "azlin-data0", "--dry-run"])
    );
    assert_eq!(
        r.run_args(),
        v(&["dev", "disk", "evacuate", "--node", "n1", "--disk", "azlin-data0", "--yes"])
    );
    assert!(dev_disk_evacuate("n1", " ").is_err());
    assert!(dev_disk_evacuate("", "azlin-data0").is_err());
}

/// A server that was taken over names its disk like a switch of azctl. The plan would run without the question.
#[test]
fn a_name_that_starts_like_a_switch_goes_into_no_command() {
    let _words = crate::l10n::in_english();
    assert!(disk_evacuate("n1", "--yes").is_err());
    assert!(disk_evacuate("--env=prod", "azlin-data0").is_err());
    assert!(disk_rebalance(" --yes ").is_err());
    assert!(rollback("--yes", "").is_err());
    assert!(disk_evacuate("n-1", "azlin-data0").is_ok());
}
