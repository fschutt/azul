//! S9C-23 `the_old_properties_are_carried_or_gone_on_purpose`: the audit trail from the token server's
//! tests that specify what this module replaces (`azlin-token` `member_tests.rs`, `pending_tests.rs`,
//! `recovery_tests.rs`, the `x_delta_edge_1_*` set of `races_sqlite_tests.rs` and the lockdown tests of
//! `repeats_sqlite_tests.rs`) to the test of this module that carries the property, or the one
//! sentence that says why it is gone (planning/architecture.md section 5.5: no recovery KEY on the
//! server; section 7.5: the hold replaces the recovery-key notice).

use std::fs;
use std::path::PathBuf;

/// What became of an old property.
enum Fate {
    /// A test of this module carries it.
    Carried(&'static str),
    /// It is gone, for this reason (one sentence).
    Gone(&'static str),
}

use Fate::{Carried, Gone};

/// (the old test file, the old test, its fate)
const AUDIT: &[(&str, &str, Fate)] = &[
    // ---- member_tests.rs (4)
    (
        "member_tests",
        "removing_one_member_revokes_its_families_and_credentials_and_sets_removed_at",
        Carried("s9c_14_member_removal_revokes_everything_of_the_member"),
    ),
    (
        "member_tests",
        "a_device_never_removes_its_own_member_nor_one_the_drive_does_not_have",
        Gone("a member is removed by a signed member_remove entry of the team log (5.9), never by a device, and an unknown member is not_found (s9c_14)."),
    ),
    (
        "member_tests",
        "the_member_list_shows_only_members_with_a_live_family",
        Gone("the member list is the reg_member table of the registry, not a query over families, so this module has no list."),
    ),
    (
        "member_tests",
        "the_device_limit_counts_live_families_only",
        Carried("s9c_06_pending_enrollments_are_capped_and_revoked_devices_do_not_count"),
    ),
    // ---- pending_tests.rs (10)
    (
        "pending_tests",
        "a_family_whose_recovery_lockdown_is_pending_gets_no_credentials_and_keeps_its_token",
        Carried("s9c_09_only_an_active_device_claims_and_only_once"),
    ),
    (
        "pending_tests",
        "the_owner_still_refreshes_while_a_recovery_lockdown_is_pending",
        Gone("refresh is S9b's, and a pending device of the person leaves its active devices active (the asker stays active in s9c_10_a_lockdown_cuts_pending_recoveries_too)."),
    ),
    (
        "pending_tests",
        "every_route_but_the_drive_s_status_refuses_a_family_whose_recovery_lockdown_is_pending",
        Gone("there are no HTTP routes, a pending device is refused by state in S9b and S9g, and here its wraps are withheld (s9c_03_the_wrap_is_withheld_until_the_device_is_active)."),
    ),
    (
        "pending_tests",
        "the_owner_still_adds_a_member_while_a_recovery_lockdown_is_pending",
        Gone("members are added by team-log entries (S17) that no pending device of another member can block."),
    ),
    (
        "pending_tests",
        "the_drive_s_status_tells_a_pending_family_its_lockdown_and_nothing_else",
        Carried("s9c_09_only_an_active_device_claims_and_only_once"),
    ),
    (
        "pending_tests",
        "a_voucher_redeemed_while_a_recovery_lockdown_is_pending_leaves_the_drive_frozen",
        Gone("vouchers and the freeze of an account are the lifecycle of S9d, and the enrollment hold freezes nothing in the new model."),
    ),
    (
        "pending_tests",
        "k1_1_a_voucher_redeemed_on_a_drive_the_operator_froze_leaves_it_frozen",
        Gone("the operator's freeze and vouchers are S9d's account lifecycle, not the devices'."),
    ),
    (
        "pending_tests",
        "a_recovery_lockdown_handed_over_on_an_unpaid_drive_leaves_it_read_only",
        Gone("read-only holds of an unpaid account are S9d's, and the hold of an enrollment never changes the account's state."),
    ),
    (
        "pending_tests",
        "a_device_lockdown_leaves_a_pending_recovery_lockdown_its_family_and_its_freeze_alone",
        Gone("the old rule F12 recovery wins is replaced by the hold and the veto of 7.5, so a lockdown revokes pending devices too (X-D-09, s9c_10_a_lockdown_cuts_pending_recoveries_too)."),
    ),
    (
        "pending_tests",
        "every_device_sees_a_pending_recovery_lockdown_in_its_refresh",
        Carried("s9c_25_e2_no_wrap_before_the_hold_ends_on_any_path"),
    ),
    // ---- recovery_tests.rs (19)
    (
        "recovery_tests",
        "a_drive_takes_a_second_recovery_key_with_its_own_id_and_label",
        Gone("there is no recovery key on the server, the recovery code wraps the member key on the client (5.5)."),
    ),
    (
        "recovery_tests",
        "adding_a_recovery_key_takes_a_current_key_s_signature_once_the_drive_has_one",
        Gone("there is no recovery key on the server (5.5)."),
    ),
    (
        "recovery_tests",
        "a_lockdown_signed_by_any_of_the_drive_s_recovery_keys_is_pending",
        Carried("s9c_02_quorum_and_recovery_enrollments_wait_the_hold"),
    ),
    (
        "recovery_tests",
        "a_recovery_key_a_database_writer_planted_locks_nothing_down",
        Gone("there is no recovery key and no row MAC: a row is written only by an applied Raft entry (1.4 rule 3)."),
    ),
    (
        "recovery_tests",
        "the_drive_s_recovery_keys_are_listed_with_their_ids_and_labels",
        Gone("there is no recovery key on the server (5.5)."),
    ),
    (
        "recovery_tests",
        "removing_a_recovery_key_takes_the_drive_token_and_a_current_key_and_never_the_last",
        Gone("there is no recovery key on the server (5.5)."),
    ),
    (
        "recovery_tests",
        "the_recovery_route_replaces_every_key_of_the_drive_with_the_one_given",
        Gone("there is no recovery key on the server (5.5)."),
    ),
    (
        "recovery_tests",
        "replacing_the_recovery_key_takes_the_current_key_s_signature",
        Gone("there is no recovery key on the server (5.5)."),
    ),
    (
        "recovery_tests",
        "cancelling_a_recovery_lockdown_takes_the_recovery_key_s_signature_not_a_device",
        Carried("s9c_04_cancel_is_for_admins_and_the_persons_own_devices"),
    ),
    (
        "recovery_tests",
        "a_cancelled_recovery_lockdown_leaves_an_unpaid_drive_read_only",
        Gone("read-only holds of an unpaid account are S9d's, and cancelling an enrollment never changes the account's state."),
    ),
    (
        "recovery_tests",
        "a_family_whose_recovery_lockdown_is_pending_neither_sees_nor_changes_the_recovery_keys",
        Gone("there is no recovery key on the server (5.5)."),
    ),
    (
        "recovery_tests",
        "a_rotation_macs_the_drives_further_recovery_keys_again",
        Gone("there are no row MACs and no recovery keys: a row is authoritative by Raft order."),
    ),
    (
        "recovery_tests",
        "the_lookup_names_the_drives_of_a_recovery_key_whose_holder_signed_the_challenge",
        Gone("there is no recovery key and no lookup by key on the server (5.5)."),
    ),
    (
        "recovery_tests",
        "a_lookup_without_the_key_s_signature_asks_the_database_nothing_and_answers_alike",
        Gone("there is no recovery lookup on the server (5.5)."),
    ),
    (
        "recovery_tests",
        "a_lookup_takes_only_a_fresh_challenge_of_this_server",
        Gone("the freshness of a node's challenge is the dispatcher's (the hello answer, X-D-07) and the proof's binding is s9c_09_a_wrong_or_foreign_proof_creates_nothing."),
    ),
    (
        "recovery_tests",
        "a_recovery_key_a_database_writer_planted_is_not_found",
        Gone("there is no recovery key on the server (5.5)."),
    ),
    (
        "recovery_tests",
        "the_recovery_routes_are_rate_limited_per_address",
        Gone("rates are azlin-enroll's and the node's (R13) and no registry row holds an address (R1)."),
    ),
    (
        "recovery_tests",
        "a_cancelled_recovery_lockdown_writes_why_the_bucket_is_still_read_only",
        Gone("the account's read-only reasons are S9d's holds, not the devices'."),
    ),
    (
        "recovery_tests",
        "k1_1_a_cancelled_lockdown_leaves_an_operators_freeze",
        Gone("the operator's freeze is S9d's hold and a cancelled enrollment never touches it."),
    ),
    // ---- races_sqlite_tests.rs: the x_delta_edge_1_* set and its sibling
    (
        "races_sqlite_tests",
        "x_delta_edge_1_a_refresh_that_rotated_before_the_removal_committed_gets_no_surviving_credential",
        Carried("s9c_13_device_removal"),
    ),
    (
        "races_sqlite_tests",
        "x_delta_edge2_3_a_refresh_after_the_lead_that_committed_before_a_slow_removal_is_covered",
        Gone("Raft orders a removal and a refresh exactly, so there is no lead window to cover and a credential names its family (D-1c)."),
    ),
    (
        "races_sqlite_tests",
        "x_delta_edge_1_a_refresh_that_meets_the_committed_removal_gets_no_credentials_at_all",
        Gone("a refresh of a revoked device or member is refused by S9b, which reads the state this module writes."),
    ),
    (
        "races_sqlite_tests",
        "x_delta_edge_1_a_lockdown_cuts_a_credential_minted_just_ahead_of_it_and_not_the_askers",
        Carried("s9c_10_lockdown_revokes_every_other_device_of_the_member"),
    ),
    (
        "races_sqlite_tests",
        "x_delta_edge_1_a_lockdown_asked_again_hands_credentials_its_own_revocation_does_not_cut",
        Carried("s9c_11_a_repeated_lockdown_changes_nothing"),
    ),
    (
        "races_sqlite_tests",
        "x_delta_edge_1_the_removal_s_row_covers_the_lead_and_not_a_second_more",
        Gone("a revocation row carries a day and no lead window, because Raft order is exact (1.4 rule 3)."),
    ),
    (
        "races_sqlite_tests",
        "x_delta_edge_1_the_lead_is_not_shorter_than_one_database_call_may_take",
        Gone("there is no database call and no lead in the apply: it is a pure function of the entry."),
    ),
    (
        "races_sqlite_tests",
        "x_delta_edge_1_a_device_added_again_under_the_name_after_the_lead_is_not_cut_off",
        Gone("a removed device id is never reused (a begin of it is device_exists, s9c_07_a_repeated_begin_never_resets_an_enrolled_device), a new device is a new id."),
    ),
    (
        "races_sqlite_tests",
        "x_delta_edge_1_every_writer_of_a_revocation_leads_its_request",
        Gone("every writer of a revocation is one pure apply function, so there is no lead to forget."),
    ),
    // ---- repeats_sqlite_tests.rs: the lockdown tests
    (
        "repeats_sqlite_tests",
        "a_lockdown_whose_writes_fail_after_the_revocation_answers_the_same_device_again",
        Carried("s9c_11_a_repeated_lockdown_changes_nothing"),
    ),
    (
        "repeats_sqlite_tests",
        "a_lockdown_asked_again_after_its_grant_was_used_is_refused",
        Gone("there is no kept answer or grant: a repeat is a no-op and the asker, still active, keeps its credential."),
    ),
    (
        "repeats_sqlite_tests",
        "a_lockdown_asked_again_ten_minutes_later_or_with_another_key_grants_nothing",
        Gone("there is no repeat window and no idempotency key: a repeat changes nothing whenever it comes."),
    ),
];

/// The sources of the tests of this module, read as code (comments blanked, through the lexer of the gate kit).
fn sources() -> Vec<(&'static str, String)> {
    let code = azlin_proto::pins::gate::code;
    vec![
        ("enroll_tests", code(include_str!("enroll_tests.rs"))),
        ("hold_tests", code(include_str!("hold_tests.rs"))),
        ("finish_tests", code(include_str!("finish_tests.rs"))),
        ("lockdown_tests", code(include_str!("lockdown_tests.rs"))),
        ("revoke_tests", code(include_str!("revoke_tests.rs"))),
        ("events_tests", code(include_str!("events_tests.rs"))),
        ("plumbing_tests", code(include_str!("plumbing_tests.rs"))),
        ("matrix_tests", code(include_str!("matrix_tests.rs"))),
    ]
}

/// S9C-23 `the_old_properties_are_carried_or_gone_on_purpose`: every old test of the sources has one
/// row; a row that is carried names a test that exists in this module; a row that is gone says why in
/// one sentence; and the old name is the name of a test that exists in the token server's files.
#[test]
fn s9c_23_the_old_properties_are_carried_or_gone_on_purpose() {
    let count = |file: &str| AUDIT.iter().filter(|(f, _, _)| *f == file).count();
    assert_eq!(count("member_tests"), 4);
    assert_eq!(count("pending_tests"), 10);
    assert_eq!(count("recovery_tests"), 19);
    let edge: Vec<&str> = AUDIT
        .iter()
        .filter(|(f, name, _)| *f == "races_sqlite_tests" && name.starts_with("x_delta_edge"))
        .map(|(_, name, _)| *name)
        .collect();
    assert_eq!(
        edge.iter()
            .filter(|name| name.starts_with("x_delta_edge_1_"))
            .count(),
        8,
        "the x_delta_edge_1_* set has eight tests: {edge:?}"
    );
    assert!(edge.iter().any(|name| name.starts_with("x_delta_edge2_3_")));
    assert_eq!(count("repeats_sqlite_tests"), 3);

    let sources = sources();
    let mut names: Vec<&str> = Vec::new();
    for (_, old, fate) in AUDIT {
        assert!(
            !names.contains(old),
            "the old test {old} has two rows in the audit"
        );
        names.push(old);
        match fate {
            Carried(new) => {
                assert!(new.starts_with("s9c_"), "{new}: tests are named s9c_NN_...");
                let wanted = format!("fn {new}(");
                let found = sources.iter().any(|(_, text)| text.contains(&wanted));
                assert!(found, "{old}: the test {new} does not exist in this module");
            }
            Gone(reason) => {
                assert!(
                    reason.len() >= 20 && reason.ends_with('.'),
                    "{old}: a reason is one sentence"
                );
                assert!(
                    !reason[..reason.len() - 1].contains(". "),
                    "{old}: a reason is ONE sentence: {reason}"
                );
            }
        }
    }

    // the old names are real tests of the token server's files (the table is an audit trail): read
    // where the files are beside this crate, say so where they are not
    let tests_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../azlin-token/src/tests");
    let mut checked = 0;
    for (file, old, _) in AUDIT {
        let path = tests_dir.join(format!("{file}.rs"));
        match fs::read_to_string(&path) {
            Ok(text) => {
                let wanted = format!("fn {old}(");
                assert!(
                    text.contains(&wanted) || text.contains(&format!("fn {old}\n")),
                    "{old} is no test of {file}.rs"
                );
                checked += 1;
            }
            Err(error) => println!("SKIPPED: {} is not readable ({error})", path.display()),
        }
    }
    println!(
        "the audit read {checked} of {} old tests in the token server's files",
        AUDIT.len()
    );
}
