//! The rules of an account in the columns of the registry.

use azlin_cluster_map::map::CLUSTER_VERSION;
use azlin_policy::{Field, Policy, PolicyPatch};
use azlin_regbase::AccountKind;
use azlin_seams::hash48;

use super::*;
use crate::canon::{from_slice, to_vec};

const KINDS: [AccountKind; 4] = [
    AccountKind::Personal,
    AccountKind::Family,
    AccountKind::Team,
    AccountKind::Business,
];

/// The columns have the values of the table in `libs/policy`, for each kind.
#[test]
fn an_account_begins_with_the_rules_of_its_kind() {
    for kind in KINDS {
        let rules = Policy::defaults(kind);
        let row = ByKind.policy_for(kind);
        assert_eq!(row.core.credential_ttl, rules.credential_ttl);
        assert_eq!(
            row.core.device_approval.as_str(),
            rules.device_approval.as_str()
        );
        assert_eq!(
            row.core.max_devices_per_member,
            rules.max_devices_per_member
        );
        assert_eq!(row.core.audit_level.as_str(), rules.audit_level.as_str());
        assert_eq!(row.core.admin_quorum, rules.admin_quorum.get());
        assert_eq!(
            row.core.external_sharing.as_str(),
            rules.external_sharing.as_str()
        );
    }
    assert_ne!(
        ByKind.policy_for(AccountKind::Personal),
        ByKind.policy_for(AccountKind::Business),
        "a company does not begin with the rules of one person"
    );
}

/// Every table of rules that a release had, with the first `cluster_version` for which it counts. The newest one stands last.
const TABLES: [(u32, &str); 1] = [(
    1,
    // It comes from the first run of this test.
    "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
)];

/// Every server fills the row of a new account from the table of its own program, and compares the first entry with it. During an update two
/// programs run side by side. Example: in the new one a team begins with two admins. One server takes the first entry of a team and another
/// refuses it, and from then on they do not have the same rows.
#[test]
fn a_new_table_of_rules_needs_a_new_cluster_version() {
    let rows = KINDS.map(|kind| {
        let row = to_vec(&ByKind.policy_for(kind));
        [row, to_vec(&min_client(&Policy::defaults(kind)))].concat()
    });
    let parts: Vec<&[u8]> = rows.iter().map(Vec::as_slice).collect();
    let table = hash48("azlin-test-rules-of-the-kinds", &parts).to_string();

    let versions = TABLES.map(|(version, _)| version);
    assert!(versions.is_sorted_by(|one, next| one < next));
    let (counts_from, newest) = TABLES[TABLES.len() - 1];
    assert!(counts_from <= CLUSTER_VERSION);
    assert_eq!(
        table, newest,
        "The rules of a kind have changed. Do not replace the hash. Raise CLUSTER_VERSION and add a line for it. The new rules count when the \
         `cluster_version` of the signed map is that high, and until then every server goes on with the old ones."
    );
}

/// "No version" and "any version" are one thing in the row, so a refresh has one case to ask.
#[test]
fn the_oldest_program_has_a_column_only_when_somebody_set_it() {
    let mut rules = Policy::defaults(AccountKind::Team);
    assert_eq!(min_client(&rules), None);
    rules.min_client = ClientVersion::new(2, 1, 0);
    assert_eq!(min_client(&rules), Some(ClientVersion::new(2, 1, 0)));
}

/// What the registry does not read itself lies in the rest, and a store gives it back. Example: a company turns watermarks on for all
/// links. The registry does not know the word, and the row changes all the same.
#[test]
fn every_rule_that_has_no_column_is_in_the_rest() {
    let before = Policy::defaults(AccountKind::Business);
    let row = AccountPolicy::from(&before);
    assert_eq!(from_slice(&to_vec(&row)), Ok(row.clone()));

    let mut after = before.clone();
    after.link_policy.force_watermark = !after.link_policy.force_watermark;
    let changed = AccountPolicy::from(&after);
    assert_eq!(changed.core, row.core);
    assert_ne!(changed.rest, row.rest);

    let mut after = before;
    after.request_policy.max_files ^= 1;
    let changed = AccountPolicy::from(&after);
    assert_eq!(changed.core, row.core);
    assert_ne!(changed.rest, row.rest);
}

/// The patch of the rest sets each rule for links and for requests, so that no value of the account is missing in it.
#[test]
fn the_rest_sets_every_rule_that_it_stands_for() {
    let rules = Policy::defaults(AccountKind::Team);
    let patch = PolicyPatch {
        link_policy: every_link_rule(&rules.link_policy),
        request_policy: every_request_rule(&rules.request_policy),
        ..PolicyPatch::none()
    };
    let expected: Vec<Field> = Field::ALL
        .iter()
        .copied()
        .filter(|field| {
            field.name().starts_with("link_policy.") || field.name().starts_with("request_policy.")
        })
        .collect();
    assert_eq!(patch.sets(), expected);
    let mut other = rules.clone();
    other.link_policy = Policy::defaults(AccountKind::Personal).link_policy;
    other.request_policy = Policy::defaults(AccountKind::Personal).request_policy;
    assert_eq!(azlin_policy::apply(&other, &patch), rules);
}
