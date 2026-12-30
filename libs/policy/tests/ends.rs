//! Where each rule ends (planning/architecture.md section 5.10, "Every rule has an end in both directions"): each
//! rule at its smallest and its largest value and one step beyond them, in a whole policy and in a change. The values
//! themselves are compared with the table of the plan by tests/doc_table.rs.

mod common;

use std::fmt::Debug;

use azlin_policy::{
    ends, min_client_fits, AdminQuorum, AudienceClass, AudienceSet, AuditLevel, ClientVersion,
    DeviceApproval, ExternalSharing, Field, LinkMakers, ManagedDefault, MinClientAbove,
    OutsideEnds, PaddingPolicy, Policy, PolicyPatch, UpdatePolicy, ANY_CLIENT,
};
use azlin_seams::{ByteCount, Span};
use common::KINDS;

/// One rule: where its value stands in a policy and in a change.
struct Rule<V> {
    field: Field,
    in_policy: fn(&mut Policy, V),
    in_patch: fn(&mut PolicyPatch, V),
}

impl<V: Clone + Debug> Rule<V> {
    /// What a policy of each kind and a change say about this value: the same.
    fn outside(&self, value: &V) -> Vec<OutsideEnds> {
        let mut patch = PolicyPatch::none();
        (self.in_patch)(&mut patch, value.clone());
        let said = patch.outside();
        for kind in KINDS {
            let mut policy = Policy::defaults(kind);
            (self.in_policy)(&mut policy, value.clone());
            assert_eq!(policy.outside(), said, "{}: {value:?}", self.field);
        }
        said
    }

    /// Each of `fine` is accepted, and each of `beyond` is refused with its text, the ends and the name of the
    /// rule, and with no other rule beside it.
    fn has(&self, ends: &str, fine: &[V], beyond: &[(V, &str)]) {
        for value in fine {
            assert_eq!(self.outside(value), Vec::new(), "{}: {value:?}", self.field);
        }
        for (value, text) in beyond {
            assert_eq!(
                self.outside(value),
                vec![OutsideEnds {
                    field: self.field,
                    value: (*text).to_string(),
                    ends: ends.to_string(),
                }],
            );
        }
    }
}

/// One second less than a length of time.
fn second_before(span: Span) -> Span {
    Span::secs(span.as_secs() - 1)
}

/// One second more than a length of time.
fn second_after(span: Span) -> Span {
    Span::secs(span.as_secs() + 1)
}

#[test]
fn a_credential_lives_for_15_minutes_to_12_hours() {
    Rule {
        field: Field::CredentialTtl,
        in_policy: |policy, value| policy.credential_ttl = value,
        in_patch: |patch, value| patch.credential_ttl = Some(value),
    }
    .has(
        "900 s to 43200 s",
        &[Span::minutes(15), Span::hours(1), Span::hours(12)],
        &[
            (Span::ZERO, "0 s"),
            (Span::secs(1), "1 s"),
            (second_before(Span::minutes(15)), "899 s"),
            (second_after(Span::hours(12)), "43201 s"),
            (Span::days(30), "2592000 s"),
        ],
    );
}

#[test]
fn an_escrow_opens_after_24_hours_to_14_days() {
    Rule {
        field: Field::EscrowOpenWait,
        in_policy: |policy, value| policy.escrow_open_wait = value,
        in_patch: |patch, value| patch.escrow_open_wait = Some(value),
    }
    .has(
        "86400 s to 1209600 s",
        &[Span::hours(24), Span::hours(72), Span::days(14)],
        &[
            (Span::ZERO, "0 s"),
            (second_before(Span::hours(24)), "86399 s"),
            (second_after(Span::days(14)), "1209601 s"),
        ],
    );
}

#[test]
fn a_sign_in_of_the_company_lasts_1_hour_to_90_days_or_has_no_limit() {
    Rule {
        field: Field::SsoMaxAge,
        in_policy: |policy, value| policy.sso_max_age = value,
        in_patch: |patch, value| patch.sso_max_age = Some(value),
    }
    .has(
        "3600 s to 7776000 s",
        &[None, Some(Span::hours(1)), Some(Span::days(90))],
        &[
            (Some(Span::ZERO), "0 s"),
            (Some(second_before(Span::hours(1))), "3599 s"),
            (Some(second_after(Span::days(90))), "7776001 s"),
        ],
    );
}

/// With one device nobody could change to a new computer: the old one has to let it in.
#[test]
fn a_member_may_have_2_to_50_devices() {
    Rule {
        field: Field::MaxDevicesPerMember,
        in_policy: |policy, value| policy.max_devices_per_member = value,
        in_patch: |patch, value| patch.max_devices_per_member = Some(value),
    }
    .has(
        "2 to 50",
        &[2, 10, 50],
        &[(0, "0"), (1, "1"), (51, "51"), (u8::MAX, "255")],
    );
}

#[test]
fn every_quorum_that_the_type_can_hold_is_inside_its_ends() {
    let quorums: Vec<AdminQuorum> = (0..=u8::MAX)
        .filter_map(|people| AdminQuorum::new(people).ok())
        .collect();
    assert_eq!(quorums.len(), 8);
    assert_eq!(quorums.first(), Some(&ends::ADMIN_QUORUM.smallest));
    assert_eq!(quorums.last(), Some(&ends::ADMIN_QUORUM.largest));
    Rule {
        field: Field::AdminQuorum,
        in_policy: |policy, value| policy.admin_quorum = value,
        in_patch: |patch, value| patch.admin_quorum = Some(value),
    }
    .has("1 to 8", &quorums, &[]);
}

#[test]
fn a_link_and_a_request_may_live_for_a_day_at_least() {
    let fine = [None, Some(Span::days(1)), Some(Span::days(365))];
    let beyond = [
        (Some(Span::ZERO), "0 s"),
        (Some(second_before(Span::days(1))), "86399 s"),
    ];
    Rule {
        field: Field::LinkMaxExpiry,
        in_policy: |policy, value| policy.link_policy.max_expiry = value,
        in_patch: |patch, value| patch.link_policy.max_expiry = Some(value),
    }
    .has("86400 s or more", &fine, &beyond);
    Rule {
        field: Field::RequestMaxExpiry,
        in_policy: |policy, value| policy.request_policy.max_expiry = value,
        in_patch: |patch, value| patch.request_policy.max_expiry = Some(value),
    }
    .has("86400 s or more", &fine, &beyond);
}

#[test]
fn a_request_takes_one_file_and_one_megabyte_at_least() {
    Rule {
        field: Field::RequestMaxFiles,
        in_policy: |policy, value| policy.request_policy.max_files = value,
        in_patch: |patch, value| patch.request_policy.max_files = Some(value),
    }
    .has("1 or more", &[1, 100, u32::MAX], &[(0, "0")]);
    Rule {
        field: Field::RequestMaxBytes,
        in_policy: |policy, value| policy.request_policy.max_bytes = value,
        in_patch: |patch, value| patch.request_policy.max_bytes = Some(value),
    }
    .has(
        "1048576 B or more",
        &[ByteCount::mib(1), ByteCount::gib(5), ByteCount::MAX],
        &[
            (ByteCount::ZERO, "0 B"),
            (ByteCount::kib(1023), "1047552 B"),
        ],
    );
}

/// The rules that close a door for something new take every value they have.
#[test]
fn a_rule_that_locks_nobody_out_takes_every_value() {
    fn every<V: Clone + Debug>(rule: Rule<V>, values: &[V]) -> Field {
        assert!(values.len() > 1, "{}: {values:?}", rule.field);
        rule.has("any value", values, &[]);
        rule.field
    }
    macro_rules! open {
        ($($variant:ident, $($path:ident).+, $values:expr;)+) => {
            [$(every(
                Rule {
                    field: Field::$variant,
                    in_policy: |policy, value| policy.$($path).+ = value,
                    in_patch: |patch, value| patch.$($path).+ = Some(value),
                },
                $values,
            )),+]
        };
    }
    let both = &[false, true];
    let audiences: Vec<AudienceSet> = AudienceClass::ALL
        .iter()
        .map(|class| AudienceSet::NONE.with(*class))
        .chain([AudienceSet::NONE, AudienceSet::ALL])
        .collect();
    let open = open! {
        DeviceApproval, device_approval, DeviceApproval::ALL;
        ManagedDefault, managed_default, ManagedDefault::ALL;
        SsoRequired, sso_required, both;
        AuditLevel, audit_level, AuditLevel::ALL;
        LinkMakers, link_policy.makers, LinkMakers::ALL;
        LinkAudiences, link_policy.audiences, &audiences;
        LinkPasswordForAnyone, link_policy.password_for_anyone, both;
        LinkForcePreviewOnly, link_policy.force_preview_only, both;
        LinkForceWatermark, link_policy.force_watermark, both;
        LinkForceAppOnly, link_policy.force_app_only, both;
        LinkUploads, link_policy.uploads, both;
        LinkEdit, link_policy.edit, both;
        LinkComments, link_policy.comments, both;
        LinkOpenLogs, link_policy.open_logs, both;
        LinkSlugs, link_policy.slugs, both;
        RequestAllowed, request_policy.allowed, both;
        BrowserDevices, browser_devices, both;
        ExternalSharing, external_sharing, ExternalSharing::ALL;
        Updates, updates, UpdatePolicy::ALL;
        Padding, padding, PaddingPolicy::ALL;
    };
    // Every other rule has an end: the tests above are about nine of them, and the last one about `min_client`.
    let with_ends: Vec<Field> = Field::ALL
        .iter()
        .copied()
        .filter(|field| !open.contains(field))
        .collect();
    assert_eq!(
        with_ends,
        [
            Field::CredentialTtl,
            Field::MaxDevicesPerMember,
            Field::SsoMaxAge,
            Field::EscrowOpenWait,
            Field::AdminQuorum,
            Field::LinkMaxExpiry,
            Field::RequestMaxExpiry,
            Field::RequestMaxFiles,
            Field::RequestMaxBytes,
            Field::MinClient,
        ]
    );
}

/// *Example:* somebody has taken over an admin and sends one change with three rules that would lock everybody
/// out. The refusal names all three, in the order of the table.
#[test]
fn every_value_beyond_its_ends_is_named() {
    let mut patch = PolicyPatch::none();
    patch.max_devices_per_member = Some(0);
    patch.request_policy.max_files = Some(0);
    patch.credential_ttl = Some(Span::secs(1));
    patch.sso_required = Some(true);
    let outside = patch.outside();
    let fields: Vec<Field> = outside.iter().map(|one| one.field).collect();
    assert_eq!(
        fields,
        [
            Field::CredentialTtl,
            Field::MaxDevicesPerMember,
            Field::RequestMaxFiles
        ]
    );
    assert_eq!(
        outside.first().map(ToString::to_string).as_deref(),
        Some("credential_ttl: 1 s is outside of 900 s to 43200 s")
    );
    assert_eq!(PolicyPatch::none().outside(), Vec::new());
}

/// An admin with 2.1.0 may ask for 2.1.0. With 999.0.0 every program would be too old, his own too, and nobody
/// could take the rule back.
#[test]
fn nobody_asks_for_a_newer_program_than_his_own() {
    let own = ClientVersion::new(2, 1, 0);
    for asked in [ANY_CLIENT, ClientVersion::new(2, 0, 9), own] {
        assert_eq!(min_client_fits(asked, own), Ok(()), "{asked}");
    }
    for asked in [
        ClientVersion::new(2, 1, 1),
        ClientVersion::new(2, 2, 0),
        ClientVersion::new(3, 0, 0),
        ClientVersion::new(999, 0, 0),
        ClientVersion::new(u16::MAX, u16::MAX, u16::MAX),
    ] {
        assert_eq!(
            min_client_fits(asked, own),
            Err(MinClientAbove { asked, signer: own }),
            "{asked}"
        );
    }
    let refused = MinClientAbove {
        asked: ClientVersion::new(999, 0, 0),
        signer: own,
    };
    assert_eq!(
        refused.to_string(),
        "the rule asks for version 999.0.0, and the device that signs it has 2.1.0"
    );
}
