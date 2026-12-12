//! The app's "Continue with Cloudflare" against the sign-in simulator: the whole flow, every way
//! it can be refused, and what a refresh token that rotates does when an answer is lost. Nothing
//! here talks to Cloudflare. The simulator plays the consent page and the user.

use super::*;

use azul_storage::keyring::{KeyringStore, MemoryKeyring};
use azworkspace_core::{
    cloudflare::{Cloudflare, Endpoints},
    cloudflare_signin::{Begin, CloudflareLogin, SignInSetup, Signed, SignedOut},
    limits::Limits,
    stalwart_plan::Secret,
};

use crate::{
    cloudflare_sim::CloudflareSim,
    faults::{FlakyNet, Lose},
};

const ID: &str = "synthetic-client-id";
const BACK: &str = "io.azlin.workspace:/cloudflare";
const SCOPES: [&str; 2] = ["zone:read", "dns_records:edit"];

struct World {
    net: VirtualNet,
    sim: Arc<CloudflareOAuthSim>,
    keyring: MemoryKeyring,
    setup: SignInSetup,
}

fn world() -> World {
    let net = VirtualNet::new();
    let sim = CloudflareOAuthSim::new();
    sim.register_client(ID, &[BACK], &SCOPES);
    sim.mount(&net);
    World { net, sim, keyring: MemoryKeyring::new(), setup: SignInSetup::new(ID, BACK, &SCOPES).unwrap() }
}

/// The user opens the address, says yes, and the browser comes back with this.
fn approved(w: &World, begin: &Begin) -> String {
    w.sim.consent(&begin.url, Consent::Approve).unwrap()
}

/// A whole sign-in; the record is kept the way the app keeps it.
fn sign_in(w: &World) -> Signed {
    let begin = w.setup.begin().unwrap();
    let signed = w.setup.finish(&begin, &approved(w, &begin), &w.net).unwrap();
    if let Some(login) = &signed.login {
        login.save(&w.keyring).unwrap();
    }
    signed
}

fn saved(w: &World) -> CloudflareLogin {
    CloudflareLogin::load(&w.keyring).unwrap().unwrap()
}

#[test]
fn the_whole_sign_in_gives_an_access_token_that_works_and_keeps_only_the_refresh_token() {
    let w = world();
    let signed = sign_in(&w);
    assert!(w.sim.accepts(signed.access_token.expose()));
    assert_eq!(signed.expires_in, Some(3600));
    assert_eq!(signed.scope.as_deref(), Some("zone:read dns_records:edit"));
    assert!(signed.note().is_none());
    // the store holds the refresh token and nothing else of the sign-in
    let login = saved(&w);
    assert_eq!(login.client_id, ID);
    assert_eq!(w.sim.live_refresh_tokens(), vec![login.refresh_token.clone()]);
    let text = w.keyring.get("azworkspace.cloudflare.oauth").unwrap().unwrap();
    assert!(!text.contains(signed.access_token.expose()), "the access token is never written");
    // one call went out, to the token endpoint, and the consent page was the browser's
    let seen = w.net.seen_for(HOST);
    assert_eq!(seen.len(), 1);
    assert_eq!((seen[0].method, seen[0].path.as_str(), seen[0].status), (Method::Post, "/oauth2/token", 200));
    assert_eq!(w.sim.token_calls(), vec![("authorization_code".to_string(), ID.to_string())]);
}

#[test]
fn the_access_token_of_the_sign_in_is_good_for_the_cloudflare_api() {
    let w = world();
    let api = CloudflareSim::new();
    w.net.add("api.cloudflare.com", Arc::new(api.clone()));
    let signed = sign_in(&w);
    api.add_token(signed.access_token.expose());
    let cloudflare = Cloudflare::new(&w.net, Secret::new(signed.access_token.expose()), Endpoints::production(), Limits::default());
    assert!(cloudflare.verify_token().is_ok());
    // a token the service never issued is not
    let other = Cloudflare::new(&w.net, Secret::new("not-issued-0123456789"), Endpoints::production(), Limits::default());
    assert!(other.verify_token().is_err());
}

#[test]
fn the_page_refuses_a_client_it_does_not_know_and_a_return_address_nobody_registered() {
    let w = world();
    let unknown = SignInSetup::new("somebody-else", BACK, &SCOPES).unwrap().begin().unwrap();
    assert_eq!(w.sim.consent(&unknown.url, Consent::Approve).unwrap_err(), "The client is not known.");
    let elsewhere = SignInSetup::new(ID, "https://evil.example/cb", &SCOPES).unwrap().begin().unwrap();
    let page = w.sim.consent(&elsewhere.url, Consent::Approve).unwrap_err();
    assert!(page.contains("not registered"), "the browser is never sent to an address nobody registered: {page}");
    assert!(w.sim.consent("https://dash.cloudflare.com/oauth2/other?x=1", Consent::Approve).is_err());
}

#[test]
fn the_page_wants_pkce_a_code_response_and_a_state_of_eight_characters() {
    let w = world();
    let url = |extra: &str| format!("https://dash.cloudflare.com/oauth2/auth?client_id={ID}&redirect_uri=io.azlin.workspace%3A%2Fcloudflare&scope=zone%3Aread{extra}");
    let ask = |extra: &str| w.sim.consent(&url(extra), Consent::Approve).unwrap();
    assert!(ask("&response_type=code&code_challenge=abc&code_challenge_method=S256&state=abc").contains("error=invalid_state"));
    assert!(ask("&response_type=token&code_challenge=abc&code_challenge_method=S256&state=abcdefgh").contains("error=unsupported_response_type"));
    assert!(ask("&response_type=code&state=abcdefgh").contains("error=invalid_request"));
    assert!(ask("&response_type=code&code_challenge=abc&code_challenge_method=plain&state=abcdefgh").contains("error=invalid_request"));
    assert!(ask("&response_type=code&code_challenge=abc&code_challenge_method=S256&state=abcdefgh").contains("code="));
    // what the app makes passes all of it
    let begin = w.setup.begin().unwrap();
    assert!(approved(&w, &begin).contains("code="));
}

#[test]
fn a_no_from_the_user_comes_back_as_a_no_and_nothing_is_traded() {
    let w = world();
    let begin = w.setup.begin().unwrap();
    let back = w.sim.consent(&begin.url, Consent::Deny).unwrap();
    assert_eq!(w.setup.finish(&begin, &back, &w.net).unwrap_err().key, "azworkspace-cfsign-denied");
    assert!(w.sim.token_calls().is_empty());
    assert!(w.net.seen().is_empty());
}

#[test]
fn a_scope_the_client_may_not_ask_for_comes_back_as_an_error_with_its_name() {
    let w = world();
    let setup = SignInSetup::new(ID, BACK, &["zone:read", "billing:edit"]).unwrap();
    let begin = setup.begin().unwrap();
    let back = w.sim.consent(&begin.url, Consent::Approve).unwrap();
    let said = setup.finish(&begin, &back, &w.net).unwrap_err();
    assert_eq!((said.key.as_str(), said.get("reason")), ("azworkspace-cfsign-error", Some("invalid_scope")));
}

#[test]
fn an_optional_scope_the_user_turned_off_is_not_in_the_granted_scope() {
    let w = world();
    w.sim.user_turns_off("dns_records:edit");
    let signed = sign_in(&w);
    assert_eq!(signed.scope.as_deref(), Some("zone:read"));
    assert_eq!(saved(&w).scope.as_deref(), Some("zone:read"));
}

#[test]
fn an_answer_for_another_sign_in_is_not_traded() {
    let w = world();
    let mine = w.setup.begin().unwrap();
    let other = w.setup.begin().unwrap();
    let back_of_other = approved(&w, &other);
    assert_eq!(w.setup.finish(&mine, &back_of_other, &w.net).unwrap_err().key, "azworkspace-cfsign-state");
    assert!(w.net.seen().is_empty(), "nothing was sent for an answer that is not ours");
    // the real one still works afterwards
    assert!(w.setup.finish(&other, &back_of_other, &w.net).is_ok());
}

#[test]
fn a_code_that_is_traded_with_the_wrong_verifier_is_refused() {
    let w = world();
    let begin = w.setup.begin().unwrap();
    let back = approved(&w, &begin);
    let stolen = Begin { url: begin.url.clone(), state: begin.state.clone(), verifier: Secret::new(&"v".repeat(43)) };
    assert_eq!(w.setup.finish(&stolen, &back, &w.net).unwrap_err().key, "azworkspace-cfsign-code-refused");
    // the code was spent by the wrong try: the right verifier does not bring it back
    assert_eq!(w.setup.finish(&begin, &back, &w.net).unwrap_err().key, "azworkspace-cfsign-code-refused");
}

#[test]
fn a_code_works_once_and_its_second_use_ends_the_sign_in_it_made() {
    let w = world();
    let begin = w.setup.begin().unwrap();
    let back = approved(&w, &begin);
    let first = w.setup.finish(&begin, &back, &w.net).unwrap();
    assert!(w.sim.accepts(first.access_token.expose()));
    assert_eq!(w.setup.finish(&begin, &back, &w.net).unwrap_err().key, "azworkspace-cfsign-code-refused");
    assert!(!w.sim.accepts(first.access_token.expose()), "the replay ended what the first use made");
    assert!(w.sim.live_refresh_tokens().is_empty());
}

#[test]
fn a_sign_in_without_a_refresh_token_is_for_this_session_and_keeps_nothing() {
    let w = world();
    w.sim.give_refresh_tokens(false);
    let signed = sign_in(&w);
    assert!(w.sim.accepts(signed.access_token.expose()));
    assert!(signed.login.is_none());
    assert_eq!(signed.note().unwrap().key, "azworkspace-cfsign-no-refresh");
    assert!(CloudflareLogin::load(&w.keyring).unwrap().is_none());
    assert_eq!(w.setup.access_token(&w.keyring, &w.net).unwrap_err().key, "azworkspace-cfsign-not-signed-in");
}

#[test]
fn a_refresh_that_rotates_saves_the_new_token_and_the_old_one_is_dead() {
    let w = world();
    let first = sign_in(&w);
    let old = saved(&w);
    let token = w.setup.access_token(&w.keyring, &w.net).unwrap();
    assert!(w.sim.accepts(token.expose()));
    assert_ne!(token.expose(), first.access_token.expose());
    let now = saved(&w);
    assert_ne!(now.refresh_token, old.refresh_token, "the new refresh token was saved");
    assert_eq!(w.sim.live_refresh_tokens(), vec![now.refresh_token.clone()]);
    // and again: the chain goes on
    let again = w.setup.access_token(&w.keyring, &w.net).unwrap();
    assert!(w.sim.accepts(again.expose()));
    assert_ne!(saved(&w).refresh_token, now.refresh_token);
}

#[test]
fn a_copy_of_an_old_refresh_token_ends_the_whole_sign_in() {
    let w = world();
    sign_in(&w);
    let backup = saved(&w);
    w.setup.access_token(&w.keyring, &w.net).unwrap();
    let current = saved(&w);
    // somebody restores the copy from a backup, or steals it, and uses it
    backup.save(&w.keyring).unwrap();
    assert_eq!(w.setup.access_token(&w.keyring, &w.net).unwrap_err().key, "azworkspace-cfsign-expired");
    assert!(CloudflareLogin::load(&w.keyring).unwrap().is_none(), "the dead record is taken out");
    // the newest token is dead too: the server cannot tell which holder is the user
    current.save(&w.keyring).unwrap();
    assert_eq!(w.setup.access_token(&w.keyring, &w.net).unwrap_err().key, "azworkspace-cfsign-expired");
    assert!(w.sim.live_refresh_tokens().is_empty());
}

#[test]
fn a_service_that_does_not_rotate_leaves_the_saved_token_alone() {
    let w = world();
    w.sim.rotate_refresh_tokens(false);
    sign_in(&w);
    let before = saved(&w);
    for _ in 0..3 {
        assert!(w.sim.accepts(w.setup.access_token(&w.keyring, &w.net).unwrap().expose()));
    }
    assert_eq!(saved(&w), before);
}

#[test]
fn an_access_token_that_ran_out_is_replaced_by_the_refresh_token() {
    let w = world();
    let first = sign_in(&w);
    w.sim.expire_access_tokens();
    assert!(!w.sim.accepts(first.access_token.expose()));
    let fresh = w.setup.access_token(&w.keyring, &w.net).unwrap();
    assert!(w.sim.accepts(fresh.expose()));
}

#[test]
fn a_grant_the_user_removed_in_the_dashboard_means_signing_in_again() {
    let w = world();
    sign_in(&w);
    w.sim.drop_grants();
    assert_eq!(w.setup.access_token(&w.keyring, &w.net).unwrap_err().key, "azworkspace-cfsign-expired");
    assert!(CloudflareLogin::load(&w.keyring).unwrap().is_none());
    // and a new sign-in works
    let again = sign_in(&w);
    assert!(w.sim.accepts(again.access_token.expose()));
}

#[test]
fn a_client_the_service_does_not_know_any_more_is_a_refusal_that_needs_a_new_sign_in() {
    let w = world();
    sign_in(&w);
    // the owner removed the client at Cloudflare: the saved record is for nothing now
    let gone = VirtualNet::new();
    let empty = CloudflareOAuthSim::new();
    empty.mount(&gone);
    assert_eq!(w.setup.access_token(&w.keyring, &gone).unwrap_err().key, "azworkspace-cfsign-expired");
    assert!(CloudflareLogin::load(&w.keyring).unwrap().is_none());
}

#[test]
fn a_dead_link_or_a_service_that_is_down_keeps_the_sign_in() {
    let w = world();
    sign_in(&w);
    let kept = saved(&w);
    w.net.break_host(HOST, "timed out");
    assert_eq!(w.setup.access_token(&w.keyring, &w.net).unwrap_err().key, "azworkspace-cfsign-unreachable");
    w.net.mend_host(HOST);
    w.sim.token_endpoint_down(true);
    assert_eq!(w.setup.access_token(&w.keyring, &w.net).unwrap_err().key, "azworkspace-cfsign-unreachable");
    assert_eq!(saved(&w), kept, "nothing was lost");
    w.sim.token_endpoint_down(false);
    assert!(w.sim.accepts(w.setup.access_token(&w.keyring, &w.net).unwrap().expose()));
}

#[test]
fn a_call_that_never_arrived_costs_nothing_and_the_next_one_works() {
    let w = world();
    sign_in(&w);
    let flaky = FlakyNet::new(&w.net);
    flaky.lose(Method::Post, "/oauth2/token", Lose::Before, 1);
    assert_eq!(w.setup.access_token(&w.keyring, &flaky).unwrap_err().key, "azworkspace-cfsign-unreachable");
    assert!(w.sim.accepts(w.setup.access_token(&w.keyring, &flaky).unwrap().expose()));
    assert_eq!(flaky.lost().len(), 1);
}

#[test]
fn an_answer_lost_after_the_service_rotated_the_token_costs_one_new_sign_in_and_never_a_wrong_token() {
    // The service replaced the refresh token; the answer never came back, so the app still holds
    // the old one. The next refresh shows the old token to the service, which cannot tell the app
    // from a thief and ends the sign-in. The user signs in again. Whether Cloudflare keeps a short
    // grace window for this is not documented: the owner looks at it with the first real client
    // (README item 9), and until then this is the safe answer.
    let w = world();
    sign_in(&w);
    let flaky = FlakyNet::new(&w.net);
    flaky.lose(Method::Post, "/oauth2/token", Lose::After, 1);
    assert_eq!(w.setup.access_token(&w.keyring, &flaky).unwrap_err().key, "azworkspace-cfsign-unreachable");
    assert!(CloudflareLogin::load(&w.keyring).unwrap().is_some(), "the record stays: the app does not know what the service did");
    assert_eq!(w.setup.access_token(&w.keyring, &flaky).unwrap_err().key, "azworkspace-cfsign-expired");
    assert!(CloudflareLogin::load(&w.keyring).unwrap().is_none());
    assert!(w.sim.valid_access_tokens().is_empty());
    assert!(w.sim.live_refresh_tokens().is_empty());
    let again = sign_in(&w);
    assert!(w.sim.accepts(again.access_token.expose()));
}

#[test]
fn signing_out_ends_the_grant_at_cloudflare_and_takes_the_record_out() {
    let w = world();
    let signed = sign_in(&w);
    assert_eq!(w.setup.sign_out(&w.keyring, &w.net).unwrap(), SignedOut::Done);
    assert_eq!(w.sim.revoked(), 1);
    assert!(!w.sim.accepts(signed.access_token.expose()), "the access token of the grant is dead too");
    assert!(w.sim.live_refresh_tokens().is_empty());
    assert!(CloudflareLogin::load(&w.keyring).unwrap().is_none());
    assert_eq!(w.setup.sign_out(&w.keyring, &w.net).unwrap(), SignedOut::WasNotSignedIn);
    assert_eq!(w.sim.revoked(), 1, "nothing more was sent");
}

#[test]
fn a_sign_out_that_cannot_reach_cloudflare_keeps_the_record_and_the_next_try_works() {
    let w = world();
    sign_in(&w);
    w.net.break_host(HOST, "timed out");
    assert_eq!(w.setup.sign_out(&w.keyring, &w.net).unwrap_err().key, "azworkspace-cfsign-revoke-failed");
    assert!(CloudflareLogin::load(&w.keyring).unwrap().is_some());
    w.net.mend_host(HOST);
    assert_eq!(w.setup.sign_out(&w.keyring, &w.net).unwrap(), SignedOut::Done);
    assert_eq!(w.sim.revoked(), 1);
}

#[test]
fn signing_out_a_grant_that_is_gone_already_is_done() {
    let w = world();
    sign_in(&w);
    w.sim.drop_grants();
    assert_eq!(w.setup.sign_out(&w.keyring, &w.net).unwrap(), SignedOut::Done);
    assert!(CloudflareLogin::load(&w.keyring).unwrap().is_none());
}

#[test]
fn the_app_only_calls_the_two_endpoints_and_puts_no_token_in_an_address() {
    let w = world();
    sign_in(&w);
    w.setup.access_token(&w.keyring, &w.net).unwrap();
    w.setup.sign_out(&w.keyring, &w.net).unwrap();
    let seen = w.net.seen();
    assert_eq!(seen.len(), 3);
    for call in seen {
        assert_eq!(call.host, HOST);
        assert!(matches!(call.path.as_str(), "/oauth2/token" | "/oauth2/revoke"), "{}", call.path);
        assert_eq!(call.method, Method::Post);
    }
}
