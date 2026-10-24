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
    crate::l10n::in_english();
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
    crate::l10n::in_english();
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
