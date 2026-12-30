use super::*;

/// A patch that sets one rule to its strictest value.
fn strictest(field: PolicyField) -> PolicyPatch {
    let nothing = PolicyPatch::default();
    match field {
        PolicyField::MaxDevices => PolicyPatch { max_devices: Some(2), ..nothing },
        PolicyField::CredentialHours => PolicyPatch { credential_hours: Some(1), ..nothing },
        PolicyField::DeviceApproval => PolicyPatch { device_approval: Some(Approval::SelfOnly), ..nothing },
        PolicyField::SsoRequired => PolicyPatch { sso_required: Some(true), ..nothing },
        PolicyField::Audit => PolicyPatch { audit: Some(Audit::AccessFull), ..nothing },
        PolicyField::BrowserDevices => PolicyPatch { browser_devices: Some(false), ..nothing },
        PolicyField::ExternalSharing => PolicyPatch { external_sharing: Some(Sharing::SameWorkspaceOnly), ..nothing },
    }
}

/// The loosest rules that an account can have.
fn loosest() -> Policy {
    Policy { max_devices: 50, credential_hours: 12, device_approval: Approval::SelfOrQuorum, sso_required: false, audit: Audit::None, browser_devices: true, external_sharing: Sharing::Allowed }
}

#[test]
fn each_rule_of_the_window_is_one_rule_of_the_one_list() {
    for field in POLICY_FIELDS {
        let patch = strictest(field);
        assert_eq!(patch.sets(), [field]);
        assert_eq!(patch.as_signed().sets(), [field.rule()], "{field:?} is another rule in the team log");
        let strict = patch.with_field(field, &loosest());
        assert_ne!(strict, loosest());
        assert!(field.at_least_as_strict(&loosest(), &strict) && !field.at_least_as_strict(&strict, &loosest()), "{field:?}");
        for other in POLICY_FIELDS.into_iter().filter(|other| *other != field) {
            assert_eq!(patch.with_field(other, &loosest()), loosest(), "{field:?} changed {other:?}");
            assert!(other.at_least_as_strict(&strict, &loosest()));
        }
        assert_eq!(strict.stricter_of(&loosest()), strict);
        assert_eq!(loosest().stricter_of(&strict), strict);
    }
}

#[test]
fn a_new_workspace_starts_with_the_rules_of_a_business() {
    let theirs = Policy::of(&azlin_policy::Policy::defaults(AccountKind::Business));
    let ours = Policy::business();
    assert_eq!(Policy { credential_hours: theirs.credential_hours, ..ours.clone() }, theirs);
    assert_eq!(ours.credential_hours, 12, "room for a group to make it shorter");
    assert_eq!(PolicyPatch::of(&ours).check_range(), Ok(()));
}

#[test]
fn a_rule_of_one_device_does_not_exist() {
    for (patch, rule, min, max) in [
        (PolicyPatch { max_devices: Some(1), ..PolicyPatch::default() }, "devices", "2", "50"),
        (PolicyPatch { credential_hours: Some(0), ..PolicyPatch::default() }, "signin", "1", "12"),
        (PolicyPatch { credential_hours: Some(13), ..PolicyPatch::default() }, "signin", "1", "12"),
    ] {
        let words = patch.check_range().expect_err("out of its range");
        assert_eq!((words.get("rule"), words.get("min"), words.get("max")), (Some(rule), Some(min), Some(max)), "{patch:?}");
    }
}

/// The files of the workspaces that are there have these words.
#[test]
fn the_rules_are_saved_with_the_words_they_always_had() {
    let saved = serde_json::to_value(Policy::business()).expect("the rules");
    assert_eq!(
        saved,
        serde_json::json!({
            "max_devices": 10, "credential_hours": 12, "device_approval": "SelfOrQuorum", "sso_required": false, "audit": "AccessSummary",
            "browser_devices": true, "external_sharing": "SameWorkspaceOnly",
        })
    );
    assert_eq!(serde_json::from_value::<Policy>(saved).expect("the same rules"), Policy::business());
    for field in POLICY_FIELDS {
        let text = serde_json::to_string(&strictest(field)).expect("a patch");
        assert_eq!(serde_json::from_str::<PolicyPatch>(&text).expect("the same patch"), strictest(field), "{text}");
    }
    assert_eq!(serde_json::from_str::<PolicyPatch>("{}").expect("no rule"), PolicyPatch::default());
    assert!(serde_json::from_str::<PolicyPatch>(r#"{"audit": "Everything"}"#).is_err());
}
