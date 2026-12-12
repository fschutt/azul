//! Which account serves which repository: the four steps, the ambiguity that is never guessed,
//! and the glob.

use super::*;
use crate::accounts::{Account, Index, SignIn};
use crate::model::ForgeKind;

const NOW: i64 = 1_800_000_000_000;

fn acct(forge: ForgeKind, host: &str, login: &str) -> Account {
    Account::new(forge, host, login, SignIn::Pasted, NOW)
}

fn with_orgs(mut a: Account, orgs: &[&str]) -> Account {
    a.orgs = orgs.iter().map(|o| (*o).to_string()).collect();
    a
}

fn id(host: &str, login: &str) -> AccountId {
    AccountId::of(host, login)
}

fn chosen(index: &Index, host: &str, path: Option<&str>) -> Option<(AccountId, Why)> {
    match choose(index, host, path) {
        Choice::Account { id, why } => Some((id, why)),
        _ => None,
    }
}

fn two_on_github() -> Index {
    let mut index = Index::default();
    index.upsert(with_orgs(acct(ForgeKind::Github, "github.com", "mia-k"), &["oss-club"])).expect("added");
    index.upsert(with_orgs(acct(ForgeKind::Github, "github.com", "mia-work"), &["acme"])).expect("added");
    index
}

#[test]
fn a_pin_wins_over_everything() {
    let mut index = two_on_github();
    index.add_pin("github.com/acme/*", &id("github.com", "mia-k")).expect("pin");
    // The organisation says mia-work; the pin says mia-k.
    assert_eq!(
        chosen(&index, "github.com", Some("acme/api.git")),
        Some((id("github.com", "mia-k"), Why::Pin(String::from("github.com/acme/*"))))
    );
    // Another organisation falls through to the next steps.
    assert_eq!(
        chosen(&index, "github.com", Some("oss-club/tool")).map(|(a, _)| a),
        Some(id("github.com", "mia-k"))
    );
}

#[test]
fn the_most_specific_pin_wins_and_ties_go_to_the_first() {
    let mut index = two_on_github();
    index.add_pin("github.com/acme/*", &id("github.com", "mia-work")).expect("pin");
    index.add_pin("github.com/acme/hobby", &id("github.com", "mia-k")).expect("pin");
    assert_eq!(
        chosen(&index, "github.com", Some("acme/hobby")).map(|(a, _)| a),
        Some(id("github.com", "mia-k"))
    );
    assert_eq!(
        chosen(&index, "github.com", Some("acme/api")).map(|(a, _)| a),
        Some(id("github.com", "mia-work"))
    );
    let mut tie = two_on_github();
    tie.add_pin("github.com/a*/x", &id("github.com", "mia-k")).expect("pin");
    tie.add_pin("github.com/*c/x", &id("github.com", "mia-work")).expect("pin");
    assert_eq!(
        chosen(&tie, "github.com", Some("ac/x")).map(|(a, _)| a),
        Some(id("github.com", "mia-k")),
        "equal specificity: the first written"
    );
}

#[test]
fn a_pin_may_name_a_whole_organisation() {
    let mut index = two_on_github();
    index.add_pin("github.com/acme", &id("github.com", "mia-work")).expect("pin");
    assert_eq!(
        chosen(&index, "github.com", Some("acme/anything")).map(|(_, w)| w),
        Some(Why::Pin(String::from("github.com/acme")))
    );
    // A name that only starts with the pin's is not under it.
    assert_ne!(
        chosen(&index, "github.com", Some("acmeother/x")).map(|(_, why)| why),
        Some(Why::Pin(String::from("github.com/acme")))
    );
}

#[test]
fn what_worked_before_comes_next() {
    let mut index = two_on_github();
    index.record_probe("github.com", "friends/lib", &id("github.com", "mia-work"), NOW);
    assert_eq!(
        chosen(&index, "github.com", Some("Friends/Lib.git")),
        Some((id("github.com", "mia-work"), Why::Probe))
    );
    // A 404 later: the caller forgets it and the choice falls to ambiguity.
    index.forget_probe("github.com", "friends/lib");
    assert!(matches!(choose(&index, "github.com", Some("friends/lib")), Choice::Ambiguous(_)));
}

#[test]
fn the_organisation_decides_and_the_owners_own_name_outranks_it() {
    let index = two_on_github();
    assert_eq!(
        chosen(&index, "github.com", Some("acme/api")),
        Some((id("github.com", "mia-work"), Why::Organisation))
    );
    assert_eq!(
        chosen(&index, "github.com", Some("mia-k/dotfiles")),
        Some((id("github.com", "mia-k"), Why::Personal))
    );
    // A repository under an organisation both belong to is ambiguous, not guessed.
    let mut both = two_on_github();
    both.accounts[0].orgs.push(String::from("acme"));
    match choose(&both, "github.com", Some("acme/api")) {
        Choice::Ambiguous(ids) => assert_eq!(ids.len(), 2),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_gitlab_group_above_the_repository_counts() {
    let mut index = Index::default();
    index.upsert(with_orgs(acct(ForgeKind::Gitlab, "gitlab.com", "mia"), &["platform"])).expect("added");
    index.upsert(acct(ForgeKind::Gitlab, "gitlab.com", "other")).expect("added");
    assert_eq!(
        chosen(&index, "gitlab.com", Some("platform/team/deep/api")),
        Some((id("gitlab.com", "mia"), Why::Organisation))
    );
}

#[test]
fn the_default_of_the_host_and_the_only_account_come_last() {
    let mut index = two_on_github();
    // Two accounts, nothing decides: ambiguous.
    match choose(&index, "github.com", Some("stranger/repo")) {
        Choice::Ambiguous(ids) => assert_eq!(ids.len(), 2),
        other => panic!("{other:?}"),
    }
    index.set_host_default("github.com", &id("github.com", "mia-k")).expect("default");
    assert_eq!(
        chosen(&index, "github.com", Some("stranger/repo")),
        Some((id("github.com", "mia-k"), Why::HostDefault))
    );
    let mut one = Index::default();
    one.upsert(acct(ForgeKind::Github, "github.com", "solo")).expect("added");
    assert_eq!(
        chosen(&one, "github.com", Some("stranger/repo")),
        Some((id("github.com", "solo"), Why::OnlyAccount))
    );
}

#[test]
fn git_without_a_path_uses_the_host_alone() {
    let index = two_on_github();
    // Without a path there is nothing to match a pin or an organisation: two accounts, ambiguous.
    assert!(matches!(choose(&index, "github.com", None), Choice::Ambiguous(_)));
    let mut one = Index::default();
    one.upsert(acct(ForgeKind::Github, "github.com", "solo")).expect("added");
    assert_eq!(chosen(&one, "github.com", None).map(|(a, _)| a), Some(id("github.com", "solo")));
}

#[test]
fn another_host_has_no_account_and_a_signed_out_one_is_not_used() {
    let mut index = two_on_github();
    assert_eq!(choose(&index, "gitlab.com", Some("a/b")), Choice::NoAccount);
    assert_eq!(choose(&index, "", Some("a/b")), Choice::NoAccount);
    index.set_state(&id("github.com", "mia-work"), AccountState::SignedOut);
    // Only mia-k is usable now, so the organisation of the signed-out account falls to it.
    assert_eq!(
        chosen(&index, "github.com", Some("acme/api")),
        Some((id("github.com", "mia-k"), Why::OnlyAccount))
    );
    index.set_state(&id("github.com", "mia-k"), AccountState::SignedOut);
    assert_eq!(choose(&index, "github.com", Some("acme/api")), Choice::NoAccount);
}

#[test]
fn an_account_that_needs_attention_is_still_chosen() {
    let mut index = two_on_github();
    index.set_state(&id("github.com", "mia-work"), AccountState::NeedsAttention);
    assert_eq!(
        chosen(&index, "github.com", Some("acme/api")).map(|(a, _)| a),
        Some(id("github.com", "mia-work")),
        "the row is red; the user fixes it, the choice does not move"
    );
}

#[test]
fn the_codes_are_stable() {
    assert_eq!(Why::Probe.code(), "why-probe");
    assert_eq!(Why::Pin(String::new()).code(), "why-pin");
    assert_eq!(Choice::NoAccount.account(), None);
}

#[test]
fn credential_targets_are_read_like_remotes() {
    assert_eq!(
        credential_target("GitHub.com", Some("Acme/API.git")),
        Ok((String::from("github.com"), Some(String::from("acme/api"))))
    );
    assert_eq!(credential_target("github.com", None), Ok((String::from("github.com"), None)));
    assert!(credential_target("", None).is_err());
}

#[test]
fn glob_star_stays_in_a_segment_and_double_star_crosses() {
    assert!(glob("github.com/acme/*", "github.com/acme/api"));
    assert!(!glob("github.com/acme/*", "github.com/acme/api/sub"));
    assert!(glob("github.com/acme/**", "github.com/acme/api/sub"));
    assert!(glob("github.com/*/api", "github.com/acme/api"));
    assert!(!glob("github.com/*/api", "github.com/a/b/api"));
    assert!(glob("github.com/**/api", "github.com/a/b/api"));
    assert!(glob("github.com/ac?e/api", "github.com/acme/api"));
    assert!(!glob("github.com/ac?e/api", "github.com/ac/e/api"));
    assert!(glob("*", "abc"));
    assert!(!glob("*", "a/c"));
    assert!(glob("", ""));
    assert!(!glob("", "x"));
    assert!(glob("a*b*c", "aXXbYYc"));
    assert!(!glob("a*b*c", "aXXbYY"));
}

#[test]
fn glob_is_fast_on_hostile_patterns() {
    let pattern = "*".repeat(400) + "x";
    let text = "a".repeat(2000);
    assert!(!glob(&pattern, &text));
}

#[test]
fn pins_match_case_insensitively_and_by_parent() {
    assert!(pin_matches("GitHub.com/Acme/*", "github.com/acme/api"));
    assert!(pin_matches("github.com/acme/", "github.com/acme/api"));
    assert!(pin_matches("github.com/acme/api", "github.com/acme/api"));
    assert!(!pin_matches("github.com/acme", "github.com/acmecorp/api"));
    assert!(!pin_matches("gitlab.com/acme", "github.com/acme/api"));
}
