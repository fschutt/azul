//! The delete call of each provider against recorded answers: its address, its failures, the key that goes with the server, and that
//! nothing but a delete is ever sent.

use azul_storage::transport::Method;
use serde_json::{json, Value};

use super::*;
use crate::vm::{
    model::PROVIDERS,
    stub_net_test::{empty, header_of, lost, reply, Stub},
};

const TOKEN: &str = "remove-token-0123456789abcdef";

fn at(stub: &Stub, provider: ProviderId) -> ServerApi<'_> {
    ServerApi::production(provider, stub, Secret::new(TOKEN), Limits::default()).unwrap()
}

fn with_api() -> impl Iterator<Item = ProviderId> {
    PROVIDERS.into_iter().filter(|provider| place_of(*provider).is_some())
}

#[test]
fn each_provider_has_its_own_address_and_the_key_goes_after_the_server() {
    for (provider, trail) in [
        (ProviderId::Hetzner, vec!["DELETE /v1/servers/42", "DELETE /v1/ssh_keys/7"]),
        (ProviderId::Vultr, vec!["DELETE /v2/instances/42", "DELETE /v2/ssh-keys/7"]),
        (ProviderId::DigitalOcean, vec!["DELETE /v2/droplets/42", "DELETE /v2/account/keys/7"]),
        (ProviderId::Linode, vec!["DELETE /v4/linode/instances/42"]),
    ] {
        let stub = Stub::new(|_| empty(204));
        assert_eq!(at(&stub, provider).delete("42", Some("7")), Ok(Deleted::Done), "{provider:?}");
        assert_eq!(stub.trail(), trail);
        for call in stub.calls() {
            assert_eq!(call.method, Method::Delete);
            assert_eq!(header_of(&call, "authorization"), Some(format!("Bearer {TOKEN}").as_str()));
            assert!(call.url.starts_with("https://") && !call.url.contains(TOKEN) && call.body.is_empty());
        }
    }
}

#[test]
fn a_provider_without_a_programming_interface_has_no_client() {
    let stub = Stub::new(|_| empty(204));
    assert!(ServerApi::production(ProviderId::BuyVm, &stub, Secret::new(TOKEN), Limits::default()).is_none());
}

#[test]
fn a_server_the_provider_does_not_know_is_already_gone_and_its_key_is_still_taken_away() {
    let stub = Stub::new(|_| empty(404));
    assert_eq!(at(&stub, ProviderId::Hetzner).delete("42", Some("7")), Ok(Deleted::AlreadyGone));
    assert_eq!(stub.trail(), ["DELETE /v1/servers/42", "DELETE /v1/ssh_keys/7"]);
}

#[test]
fn a_key_that_stays_does_not_make_a_deleted_server_exist() {
    let stub = Stub::new(|call| if call.url.contains("ssh_keys") { empty(500) } else { empty(200) });
    assert_eq!(at(&stub, ProviderId::Hetzner).delete("42", Some("7")), Ok(Deleted::Done));
}

#[test]
fn a_token_that_no_longer_counts_leaves_the_server_to_the_person_and_the_key_stays() {
    let answers: [(ProviderId, Value); 4] = [
        (ProviderId::Hetzner, json!({ "error": { "code": "unauthorized", "message": "unable to authenticate" } })),
        (ProviderId::Vultr, json!({ "error": "Invalid API token.", "status": 401 })),
        (ProviderId::DigitalOcean, json!({ "id": "unauthorized", "message": "Unable to authenticate you" })),
        (ProviderId::Linode, json!({ "errors": [{ "reason": "Invalid Token" }] })),
    ];
    for (provider, body) in answers {
        let stub = Stub::new(move |_| reply(401, &body));
        let Err(NotDeleted::ByHand(words)) = at(&stub, provider).delete("42", Some("7")) else { panic!("{provider:?}") };
        assert_eq!((words.key.as_str(), words.get("provider")), ("azworkspace-vm-err-token", Some(provider.display())));
        assert_eq!(stub.calls().len(), 1, "the key stays while the server does");
    }
}

#[test]
fn a_failure_on_the_providers_side_and_a_lost_answer_may_have_deleted_it() {
    for provider in with_api() {
        for answer in [empty(502), empty(302), lost()] {
            let stub = Stub::new(move |_| answer.clone());
            assert!(matches!(at(&stub, provider).delete("42", Some("7")), Err(NotDeleted::NoAnswer(_))), "{provider:?}");
            assert_eq!(stub.calls().len(), 1, "one call, never repeated");
        }
    }
}

#[test]
fn a_provider_that_asks_to_wait_did_nothing_and_may_do_it_later() {
    let stub = Stub::new(|_| reply(429, &json!({ "error": { "code": "rate_limit_exceeded", "message": "limit" } })));
    assert!(matches!(at(&stub, ProviderId::Hetzner).delete("42", None), Err(NotDeleted::Refused(words)) if words.key == "azworkspace-vm-err-rate"));
}

#[test]
fn an_id_that_could_bend_a_path_is_refused_before_any_call() {
    let stub = Stub::new(|_| empty(204));
    for bad in ["", "..", "1/../2", "1?x=y", "1 2", "1%2f2"] {
        assert!(matches!(at(&stub, ProviderId::Vultr).delete(bad, None), Err(NotDeleted::ByHand(_))), "{bad:?}");
    }
    assert!(stub.calls().is_empty());
    // a key id that could do it is not sent, and the server is deleted all the same
    assert_eq!(at(&stub, ProviderId::Vultr).delete("1", Some("../instances/2")), Ok(Deleted::Done));
    assert_eq!(stub.trail(), ["DELETE /v2/instances/1"]);
}
