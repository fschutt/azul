//! The Linode client against small documents in the shape of its API reference: the catalog with
//! the prices of the places, the single call of an order with the key inside it, the errors, the
//! reverse name that needs the address record first, and the delete. The full flow against the
//! simulator is in `azlin-workspace-testbeds` (`vm_linode_tests.rs`).

use azul_storage::transport::Method;
use serde_json::{json, Value};

use super::*;
use crate::{
    limits::Limits,
    stalwart_plan::Secret,
    vm::stub_net_test::{body_of, empty, header_of, lost, path_of, query_of, reply, reply_with, Stub},
};

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGxl2Z3p3W3hE2m2a1xW1x4Yx5mX0Z0x0zT0zQ0zQ0z azworkspace";

fn client(stub: &Stub) -> Linode<'_> {
    Linode::production(stub, Secret::new(TOKEN), Limits::default())
}

fn request() -> CreateRequest {
    CreateRequest { name: "azlin-a1b2c3".to_string(), region: "de-fra-2".to_string(), size: "g6-nanode-1".to_string(), image: ImageWish::Debian12, ssh_public_key: KEY.to_string(), user_data: None }
}

fn linode(status: &str) -> Value {
    json!({ "id": 123_456, "label": "azlin-a1b2c3", "status": status, "ipv4": ["203.0.113.40"], "ipv6": "2600:3c03::f03c:93ff:fe2f:5e1d/128", "region": "de-fra-2", "type": "g6-nanode-1" })
}

fn error(reason: &str) -> Value {
    json!({ "errors": [{ "field": "label", "reason": reason }] })
}

fn catalog_site() -> Stub {
    Stub::new(|call| match path_of(call).as_str() {
        "/v4/regions" => reply(
            200,
            &json!({ "data": [
                { "id": "de-fra-2", "label": "Frankfurt, DE", "country": "de", "capabilities": ["Linodes", "Block Storage"], "status": "ok" },
                { "id": "br-gru", "label": "Sao Paulo, BR", "country": "br", "capabilities": ["Linodes"], "status": "ok" },
                { "id": "nl-ams", "label": "Amsterdam, NL", "country": "nl", "capabilities": ["Object Storage"], "status": "ok" },
                { "id": "se-sto", "label": "Stockholm, SE", "country": "se", "capabilities": ["Linodes"], "status": "outage" },
            ], "page": 1, "pages": 1, "results": 4 }),
        ),
        "/v4/linode/types" => reply(
            200,
            &json!({ "data": [
                { "id": "g6-nanode-1", "label": "Nanode 1GB", "class": "nanode", "memory": 1024, "vcpus": 1, "disk": 25600, "price": { "hourly": 0.0075, "monthly": 5.0 }, "region_prices": [{ "id": "br-gru", "hourly": 0.009, "monthly": 6.0 }] },
                { "id": "g6-standard-2", "label": "Linode 4GB", "class": "standard", "memory": 4096, "vcpus": 2, "disk": 81920, "price": { "hourly": 0.036, "monthly": 24.0 } },
                { "id": "g6-dedicated-2", "label": "Dedicated 4GB", "class": "dedicated", "memory": 4096, "vcpus": 2, "disk": 81920, "price": { "hourly": 0.054, "monthly": 36.0 } },
                { "id": "g6-standard-32", "label": "Linode 192GB", "class": "standard", "memory": 196608, "vcpus": 32, "disk": 7_864_320, "price": { "hourly": 1.0, "monthly": 960.0 } },
            ], "page": 1, "pages": 1, "results": 4 }),
        ),
        _ => empty(404),
    })
}

#[test]
fn the_catalog_has_the_nanode_and_standard_types_that_fit_with_the_price_of_each_place() {
    let stub = catalog_site();
    let offers = client(&stub).catalog().unwrap();
    let shown: Vec<(String, String, String, Stock)> = offers.iter().map(|o| (o.size.id.clone(), o.region.id.clone(), o.price.monthly.to_string(), o.stock)).collect();
    assert_eq!(
        shown,
        vec![
            ("g6-nanode-1".to_string(), "de-fra-2".to_string(), "5.00".to_string(), Stock::Unknown),
            ("g6-nanode-1".to_string(), "se-sto".to_string(), "5.00".to_string(), Stock::OutOfStock),
            // the place has its own price for the type
            ("g6-nanode-1".to_string(), "br-gru".to_string(), "6.00".to_string(), Stock::Unknown),
            ("g6-standard-2".to_string(), "br-gru".to_string(), "24.00".to_string(), Stock::Unknown),
            ("g6-standard-2".to_string(), "de-fra-2".to_string(), "24.00".to_string(), Stock::Unknown),
            ("g6-standard-2".to_string(), "se-sto".to_string(), "24.00".to_string(), Stock::OutOfStock),
        ],
        "no dedicated type, no 192 GB type, no place without Linodes"
    );
    let frankfurt = &offers[0];
    assert_eq!((frankfurt.region.city.as_str(), frankfurt.region.country.as_str()), ("Frankfurt", "DE"));
    assert_eq!((frankfurt.size.cpus, frankfurt.size.memory_mb, frankfurt.size.disk_gb), (1, 1024, 25), "the disk is given in MB");
    assert_eq!((frankfurt.price.currency.as_str(), frankfurt.price.tax, frankfurt.ipv4_included), ("USD", Tax::Excluded, true));
    assert_eq!(frankfurt.price.hourly.map(|h| h.to_string()), Some("0.0075".to_string()));
    let saopaulo = offers.iter().find(|o| o.region.id == "br-gru" && o.size.id == "g6-nanode-1").unwrap();
    assert_eq!(saopaulo.price.hourly.map(|h| h.to_string()), Some("0.009".to_string()));
}

#[test]
fn the_catalog_reads_every_page_and_stops_at_the_cap_of_pages() {
    let stub = Stub::new(|call| {
        let page: u64 = query_of(call).split('&').find_map(|p| p.strip_prefix("page=")).and_then(|p| p.parse().ok()).unwrap_or(1);
        reply(200, &json!({ "data": [], "page": page, "pages": 1000, "results": 0 }))
    });
    client(&stub).catalog().unwrap();
    assert_eq!(stub.count(Method::Get, "/v4/regions"), MAX_PAGES);
}

#[test]
fn an_order_is_one_call_with_the_key_inside_and_no_password_and_no_key_to_take_back() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Post, "/v4/linode/instances") => reply(200, &linode("provisioning")),
        _ => empty(404),
    });
    let Created::Accepted { server, key_id } = client(&stub).create(&request()) else { panic!("not accepted") };
    assert_eq!(stub.trail(), vec!["POST /v4/linode/instances"], "no key is registered first");
    assert_eq!((server.id.as_str(), server.name.as_str(), server.state.clone()), ("123456", "azlin-a1b2c3", ServerState::Creating));
    assert_eq!(server.ipv4.map(|a| a.to_string()), Some("203.0.113.40".to_string()));
    assert_eq!(server.ipv6.map(|a| a.to_string()), Some("2600:3c03::f03c:93ff:fe2f:5e1d".to_string()));
    assert_eq!(key_id, None);
    let order = body_of(&stub.calls()[0]);
    assert_eq!((order["region"].as_str(), order["type"].as_str(), order["image"].as_str(), order["label"].as_str()), (Some("de-fra-2"), Some("g6-nanode-1"), Some("linode/debian12"), Some("azlin-a1b2c3")));
    assert_eq!(order["authorized_keys"], json!([KEY]));
    assert_eq!((order["booted"].clone(), order["backups_enabled"].clone(), order["tags"].clone()), (json!(true), json!(false), json!(["azworkspace"])));
    assert!(order.get("root_pass").is_none() && order.get("authorized_users").is_none(), "no password is made: {order}");
}

#[test]
fn the_ubuntu_image_has_its_own_id() {
    let stub = Stub::new(|_| reply(200, &linode("provisioning")));
    let mut ubuntu = request();
    ubuntu.image = ImageWish::Ubuntu2404;
    let _ = client(&stub).create(&ubuntu);
    assert_eq!(body_of(&stub.calls()[0])["image"], "linode/ubuntu24.04");
}

#[test]
fn a_limit_a_duplicate_label_a_payment_step_and_a_missing_right_are_told_apart() {
    for (status, reason, key) in [
        (400, "Account Limit reached. Please open a support ticket.", "azworkspace-vm-err-quota"),
        (400, "Label must be unique among your Linodes", "azworkspace-vm-err-duplicate"),
        (400, "A valid payment method is required before you can add a Linode", "azworkspace-vm-err-account-step"),
        (403, "Your OAuth token is not authorized to use this endpoint.", "azworkspace-vm-err-permission"),
        (401, "Invalid OAuth Token", "azworkspace-vm-err-token"),
        (400, "Region is not available for this type", "azworkspace-vm-err-unavailable"),
    ] {
        let stub = Stub::new(move |_| reply(status, &error(reason)));
        let Created::Refused(words) = client(&stub).create(&request()) else { panic!("{reason}: not refused") };
        assert_eq!(words.key, key, "{reason}");
        assert_eq!(stub.calls().len(), 1);
    }
}

#[test]
fn a_failure_on_the_providers_side_or_a_lost_answer_is_unknown_and_the_call_is_not_repeated() {
    let sick = Stub::new(|_| reply(500, &error("Internal server error")));
    let Created::Unknown(words) = client(&sick).create(&request()) else { panic!("not unknown") };
    assert_eq!(words.key, "azworkspace-vm-err-server");
    assert_eq!(sick.calls().len(), 1);
    let cut = Stub::new(|_| lost());
    assert!(matches!(client(&cut).create(&request()), Created::Unknown(_)));
    assert_eq!(cut.calls().len(), 1);
}

#[test]
fn a_good_status_that_has_no_linode_in_it_is_unknown() {
    let stub = Stub::new(|_| reply(200, &json!({ "unexpected": true })));
    let Created::Unknown(words) = client(&stub).create(&request()) else { panic!("not unknown") };
    assert_eq!(words.key, "azworkspace-vm-answer-unreadable");
}

#[test]
fn every_status_of_a_linode_is_one_of_the_states_the_app_knows() {
    for (status, expected) in [
        ("provisioning", ServerState::Creating),
        ("booting", ServerState::Creating),
        ("rebooting", ServerState::Creating),
        ("running", ServerState::Running),
        ("offline", ServerState::Stopped),
        ("shutting_down", ServerState::Stopped),
        ("deleting", ServerState::Deleting),
        ("billing_suspension", ServerState::Broken("billing_suspension".to_string())),
    ] {
        assert_eq!(server_of(&linode(status)).unwrap().state, expected, "{status}");
    }
    assert!(server_of(&linode("running")).unwrap().is_ready());
}

#[test]
fn a_linode_is_read_by_id_and_found_by_its_label_in_a_filter_header() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Get, "/v4/linode/instances/123456") => reply(200, &linode("running")),
        (Method::Get, "/v4/linode/instances/1") => reply(404, &error("Not found")),
        (Method::Get, "/v4/linode/instances") => reply(200, &json!({ "data": [linode("running")], "page": 1, "pages": 1 })),
        _ => empty(404),
    });
    let linode_client = client(&stub);
    assert!(linode_client.view("123456").unwrap().unwrap().is_ready());
    assert_eq!(linode_client.view("1").unwrap(), None);
    assert_eq!(linode_client.find("azlin-a1b2c3").unwrap().unwrap().id, "123456");
    assert_eq!(header_of(stub.calls().last().unwrap(), "X-Filter"), Some(r#"{"label":"azlin-a1b2c3"}"#));
    assert_eq!(linode_client.find("azlin-other").unwrap(), None, "the label must be the whole name");
    assert_eq!(linode_client.view("1/../2").unwrap_err().key, "azworkspace-vm-id-bad");
}

#[test]
fn the_reverse_name_is_put_on_the_address_and_a_missing_address_record_is_not_a_failure() {
    let view = server_of(&linode("running")).unwrap();
    let ok = Stub::new(|_| reply(200, &json!({ "address": "203.0.113.40", "rdns": "mail.example.org" })));
    assert_eq!(client(&ok).set_rdns(&view, "Mail.Example.org").unwrap(), Rdns::Set);
    let call = ok.calls().remove(0);
    assert_eq!((call.method, path_of(&call)), (Method::Put, "/v4/networking/ips/203.0.113.40".to_string()));
    assert_eq!(body_of(&call), json!({ "rdns": "mail.example.org" }));

    let early = Stub::new(|_| reply(400, &json!({ "errors": [{ "field": "rdns", "reason": "Forward DNS must already be set up for reverse DNS to be applied" }] })));
    assert_eq!(client(&early).set_rdns(&view, "mail.example.org").unwrap(), Rdns::NeedsForwardRecord);

    let other = Stub::new(|_| reply(400, &json!({ "errors": [{ "field": "rdns", "reason": "rdns must be a valid domain" }] })));
    assert_eq!(client(&other).set_rdns(&view, "mail.example.org").unwrap_err().key, "azworkspace-vm-err-invalid");

    assert_eq!(client(&ok).set_rdns(&view, "not a name").unwrap_err().key, "azworkspace-vm-rdns-name-bad");
    assert_eq!(ok.calls().len(), 1);
}

#[test]
fn a_delete_is_idempotent_and_has_no_key_to_take_back() {
    let stub = Stub::new(|call| match path_of(call).as_str() {
        "/v4/linode/instances/123456" => reply(200, &json!({})),
        _ => reply(404, &error("Not found")),
    });
    let linode_client = client(&stub);
    assert_eq!(linode_client.delete("123456", None).unwrap(), Deleted::Done);
    assert_eq!(linode_client.delete("9", Some("ignored")).unwrap(), Deleted::AlreadyGone);
    assert_eq!(stub.trail(), vec!["DELETE /v4/linode/instances/123456", "DELETE /v4/linode/instances/9"]);
}

#[test]
fn a_rate_limit_says_how_long_to_wait_and_the_create_limit_is_known() {
    let stub = Stub::new(|_| reply_with(429, &[("Retry-After", "12"), ("X-RateLimit-Reset", "1796000000")], &error("Too many requests")));
    let words = client(&stub).catalog().unwrap_err();
    assert_eq!((words.key.as_str(), words.get("seconds")), ("azworkspace-vm-err-rate", Some("12")));
    // the documented limit: 20 creates in 15 seconds. The app creates one server per confirmation.
    let one = Stub::new(|_| reply(200, &linode("provisioning")));
    let _ = client(&one).create(&request());
    assert_eq!(one.calls().len(), 1);
}

#[test]
fn the_token_is_checked_with_a_harmless_read() {
    let stub = Stub::new(|_| reply(200, &json!({ "data": [], "page": 1, "pages": 1 })));
    assert_eq!(client(&stub).verify_token().unwrap(), TokenState::Works);
    assert_eq!(stub.trail(), vec!["GET /v4/linode/instances"]);
    let wrong = Stub::new(|_| reply(401, &error("Invalid OAuth Token")));
    assert_eq!(client(&wrong).verify_token().unwrap_err().key, "azworkspace-vm-err-token");
}

#[test]
fn the_token_is_in_the_authorization_header_and_nowhere_else() {
    let stub = Stub::new(|call| match call.method {
        Method::Post => reply(200, &linode("provisioning")),
        Method::Delete => reply(400, &error(&format!("bad request {TOKEN}"))),
        _ => reply(200, &linode("running")),
    });
    let linode_client = client(&stub);
    let _ = linode_client.create(&request());
    let _ = linode_client.view("123456");
    let _ = linode_client.find("azlin-a1b2c3");
    let words = linode_client.delete("123456", None).unwrap_err();
    for call in stub.calls() {
        assert_eq!(header_of(&call, "Authorization"), Some(format!("Bearer {TOKEN}").as_str()));
        assert!(!call.url.contains(TOKEN) && !String::from_utf8_lossy(&call.body).contains(TOKEN));
        assert!(call.headers.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("authorization")).all(|(_, v)| !v.contains(TOKEN)));
        assert!(!format!("{call:?}").contains(TOKEN));
    }
    assert!(!format!("{words:?}").contains(TOKEN));
}

#[test]
fn linode_takes_no_user_data_so_its_first_connection_asks_for_the_fingerprint() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Post, "/v4/linode/instances") => reply(200, &linode("provisioning")),
        _ => empty(404),
    });
    let provider = client(&stub);
    assert!(!provider.takes_user_data());
    let request = CreateRequest { user_data: Some(Secret::new("#cloud-config\n")), ..request() };
    assert!(matches!(provider.create(&request), Created::Accepted { .. }));
    let order = body_of(&stub.calls()[0]);
    assert!(order.get("user_data").is_none() && order.get("metadata").is_none(), "{order}");
}
