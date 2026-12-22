//! The release keys screen without a window: where the keys stand, the development key's form
//! checked, its passphrases never words of the call.

use super::*;
use crate::setup::StepState;
use azctl::api::{ApproverList, ApproverRow};

fn doc(f: impl FnOnce(&mut ReleaseKeysDoc)) -> ReleaseKeysDoc {
    let mut d = ReleaseKeysDoc::default();
    f(&mut d);
    d
}

#[test]
fn the_line_is_done_with_the_production_key_and_an_accepted_approver_list() {
    let _words = crate::l10n::in_english();
    assert_eq!(keys_status(&doc(|_| {})).state, StepState::ToDo);
    let dev_only = doc(|d| d.dev_key = Some("k1".to_string()));
    let st = keys_status(&dev_only);
    assert_eq!(st.state, StepState::ToDo, "customers' releases need the production key");
    assert_eq!(st.detail, t("azctl-setup-relkey-dev-only"));
    let approvers = ApproverList {
        seq: 2,
        approvers: vec![ApproverRow { device_id: "phone-1".to_string(), name: "Phone".to_string(), added: 0 }],
        valid: true,
        problem: None,
    };
    let ready = doc(|d| {
        d.keychain = true;
        d.current = Some("k2".to_string());
        d.approvers = Some(approvers.clone());
    });
    assert_eq!(keys_status(&ready).state, StepState::Done);
    let broken = doc(|d| {
        d.keychain = true;
        d.current = Some("k2".to_string());
        d.approvers = Some(ApproverList { valid: false, ..approvers });
    });
    assert_eq!(keys_status(&broken).state, StepState::ToDo);
}

#[test]
fn the_development_keys_form_is_checked_and_its_passphrases_are_no_words() {
    let _words = crate::l10n::in_english();
    assert!(key_refusal(("", ""), ("s", "s"), "/b", "/c").is_some());
    assert!(key_refusal(("k", "x"), ("s", "s"), "/b", "/c").is_some(), "typed twice differently");
    assert!(key_refusal(("k", "k"), ("k", "k"), "/b", "/c").is_some(), "share B has its own");
    assert!(key_refusal(("k", "k"), ("s", "s"), "", "/c").is_some());
    assert!(key_refusal(("k", "k"), ("s", "s"), "/media/usb", "/media/usb").is_some(), "never B with C");
    assert_eq!(key_refusal(("k", "k"), ("s", "s"), "/media/usb", "/Users/op/print"), None);
    let call = SetupCall::ReleaseKeyNew {
        share_b: in_folder("/media/usb", SHARE_B_FILE),
        share_c: in_folder("/Users/op/print", SHARE_C_FILE),
        dry_run: true,
    };
    assert!(call.args().iter().any(|w| w.ends_with(SHARE_B_FILE)));
    let words = call.args();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    assert_eq!(SetupCall::of_args(&words[1..]), Some(call));
    let mut forms = crate::setup::SetupForms::default();
    forms.set(PASSES, r#"{"key":"k","share":"s"}"#);
    assert_eq!(crate::setup::vars_for(&forms, "setup release-key-new").len(), 1);
}

#[test]
fn the_pairing_and_approver_calls_read_back_from_their_words_and_the_passphrase_is_no_word() {
    use azctl::api::ApproverOp;
    let calls = [
        SetupCall::Approvers,
        SetupCall::PairStart { name: "MacBook Pro (office)".to_string() },
        SetupCall::PairWait,
        SetupCall::PairConfirm { same: true },
        SetupCall::PairConfirm { same: false },
        SetupCall::ApproverChange { op: ApproverOp::Add { device: "d1".to_string() }, ask_phone: false, dry_run: true },
        SetupCall::ApproverChange { op: ApproverOp::Remove { device: "d1".to_string() }, ask_phone: true, dry_run: false },
        SetupCall::ApproverChange {
            op: ApproverOp::Replace { remove: "d1".to_string(), add: "d2".to_string() },
            ask_phone: true,
            dry_run: true,
        },
    ];
    for call in calls {
        let words = call.args();
        assert_eq!(words[0], "setup");
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        assert_eq!(SetupCall::of_args(&words[1..]), Some(call.clone()), "{words:?}");
    }
    let mut forms = crate::setup::SetupForms::default();
    forms.set(APPROVER_PASS, "secret passphrase");
    assert_eq!(crate::setup::vars_for(&forms, APPROVER_CHANGE).len(), 1, "the passphrase goes as the run's variable");
    let change = SetupCall::ApproverChange { op: ApproverOp::Add { device: "d1".to_string() }, ask_phone: false, dry_run: true };
    assert!(!change.args().iter().any(|w| w.contains("secret")));
    assert!(SetupCall::of_args(&["approver-change", "--add", "d1"]).is_none(), "a change is planned or run");
    assert!(SetupCall::of_args(&["pair-confirm", "--same", "maybe"]).is_none());
}

#[test]
fn the_digits_are_shown_in_two_groups_and_the_time_left_never_goes_below_zero() {
    assert_eq!(spaced("042517"), "042 517");
    assert_eq!(spaced("42"), "42");
    assert_eq!(left(118), "1:58");
    assert_eq!(left(5), "0:05");
    assert_eq!(left(-3), "0:00");
}

#[test]
fn a_phone_confirms_a_change_only_when_a_paired_approver_stays_in_the_list() {
    use azctl::api::{ApproverEntry, ApproversDoc, ListView, PairedView};
    let entry = |id: &str, paired: bool| ApproverEntry {
        device_id: id.to_string(),
        name: id.to_string(),
        public_key: String::new(),
        added: 0,
        paired,
    };
    let phone = |id: &str, in_list: bool| PairedView {
        device_id: id.to_string(),
        name: id.to_string(),
        platform: "ios".to_string(),
        method: "face".to_string(),
        tier: "strong".to_string(),
        paired_at: Default::default(),
        in_list,
    };
    let d = ApproversDoc {
        current: Some(ListView { seq: 2, sha256: String::new(), approvers: vec![entry("lost", false), entry("mine", true)] }),
        paired: vec![phone("mine", true), phone("new", false)],
        ..ApproversDoc::default()
    };
    assert!(phone_can_confirm(&d, None));
    assert!(phone_can_confirm(&d, Some("lost")), "the phone in hand confirms the lost one's removal");
    assert!(!phone_can_confirm(&d, Some("mine")), "a phone never confirms its own replacement");
    assert_eq!(not_listed(&d), vec![("new".to_string(), "new".to_string())]);
    assert!(!phone_can_confirm(&ApproversDoc::default(), None), "before the first list nobody confirms");
}

/// K5 (TESTREVIEW27 setup_relkeys_tests.rs:15): approver lists that could not be read leave the
/// line unknown, with why; before the fix they read as "no approver list yet: pair a phone".
#[test]
fn unreadable_approver_lists_are_unknown() {
    let _words = crate::l10n::in_english();
    let unread = doc(|d| {
        d.keychain = true;
        d.current = Some("k2".to_string());
        d.problem = Some("approver_lists: no such table".to_string());
    });
    let st = keys_status(&unread);
    assert_eq!(st.state, StepState::Unknown, "K5: unread lists read as {:?}", st.state);
    assert!(st.detail.contains("no such table"), "{}", st.detail);
    // no list and nothing failed: to do, as before
    let none = doc(|d| {
        d.keychain = true;
        d.current = Some("k2".to_string());
    });
    assert_eq!(keys_status(&none).state, StepState::ToDo);
}
