//! The capability flags: presets per forge, what the UI shows, what a refusal teaches.

use super::*;

#[test]
fn the_list_has_every_capability_once() {
    let mut seen = ALL.to_vec();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), ALL.len());
}

#[test]
fn github_offers_everything() {
    let caps = Capabilities::preset(ForgeKind::Github);
    for c in ALL {
        assert_eq!(caps.get(c), Cap::Yes, "{c:?}");
    }
}

#[test]
fn gitlab_has_graphql_but_not_a_documented_etag() {
    let caps = Capabilities::preset(ForgeKind::Gitlab);
    assert_eq!(caps.get(Capability::Graphql), Cap::Yes);
    assert_eq!(caps.get(Capability::Etag), Cap::Unknown);
    assert_eq!(caps.get(Capability::RequestChanges), Cap::Unknown);
    assert_eq!(caps.get(Capability::AutoMerge), Cap::Yes);
    // An unknown flag is still shown: it is tried once.
    assert!(caps.offers(Capability::Etag));
}

#[test]
fn forgejo_and_bitbucket_have_no_graphql_and_say_so() {
    for forge in [ForgeKind::Forgejo, ForgeKind::Bitbucket] {
        let caps = Capabilities::preset(forge);
        assert_eq!(caps.get(Capability::Graphql), Cap::No);
        assert!(!caps.offers(Capability::Graphql));
    }
    assert!(!Capabilities::preset(ForgeKind::Bitbucket).offers(Capability::ReviewBatch));
}

#[test]
fn a_refusal_hides_the_control_and_a_success_shows_it_again() {
    let mut caps = Capabilities::preset(ForgeKind::Gitlab);
    assert!(caps.offers(Capability::RequestChanges));
    caps.learned_no(Capability::RequestChanges);
    assert!(!caps.offers(Capability::RequestChanges));
    caps.learned_yes(Capability::RequestChanges);
    assert!(caps.offers(Capability::RequestChanges));
}

#[test]
fn an_unknown_forge_shows_everything_until_told_otherwise() {
    let caps = Capabilities::unknown();
    for c in ALL {
        assert_eq!(caps.get(c), Cap::Unknown);
        assert!(caps.offers(c));
    }
}

#[test]
fn flags_round_trip_through_json_with_stable_names() {
    let mut caps = Capabilities::unknown();
    caps.set(Capability::RunsRerun, Cap::No);
    let json = serde_json::to_string(&caps).unwrap_or_default();
    assert!(json.contains("runs-rerun"), "{json}");
    let back: Result<Capabilities, _> = serde_json::from_str(&json);
    assert_eq!(back.ok(), Some(caps));
}
