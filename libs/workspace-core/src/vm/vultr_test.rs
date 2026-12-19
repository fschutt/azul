//! The Vultr client against small documents in the shape of its API description (a mirror of the
//! OpenAPI file: Vultr's own pages did not answer the reading tool). The full flow against the
//! simulator is in `azlin-workspace-testbeds` (`vm_vultr_tests.rs`).

use azul_storage::transport::Method;
use serde_json::{json, Value};

use super::*;
use crate::{
    limits::Limits,
    stalwart_plan::Secret,
    vm::stub_net_test::{body_of, empty, header_of, lost, path_of, query_of, reply, reply_with, Stub},
};

const TOKEN: &str = "VULTRKEYTHATMUSTNEVERBESHOWN0123456789ABCDEFGH";
const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGxl2Z3p3W3hE2m2a1xW1x4Yx5mX0Z0x0zT0zQ0zQ0z azworkspace";
const INSTANCE: &str = "cb676a46-66fd-4dfb-b839-443f2e6c0b60";
const KEY_ID: &str = "563d1a6b-e5ad-4d17-9d0e-a3b2c4f08d11";

fn client(stub: &Stub) -> Vultr<'_> {
    Vultr::production(stub, Secret::new(TOKEN), Limits::default())
}

fn request() -> CreateRequest {
    CreateRequest { name: "azlin-a1b2c3".to_string(), region: "ams".to_string(), size: "vc2-1c-1gb".to_string(), image: ImageWish::Debian12, ssh_public_key: KEY.to_string(), user_data: None }
}

fn instance(status: &str, power: &str, server: &str, ip: &str) -> Value {
    json!({ "id": INSTANCE, "label": "azlin-a1b2c3", "status": status, "power_status": power, "server_status": server, "main_ip": ip, "v6_main_ip": "2001:19f0:5000:1::1", "region": "ams" })
}

fn systems() -> Value {
    json!({ "os": [
        { "id": 999, "name": "Debian 12 i386", "arch": "i386", "family": "debian" },
        { "id": 2136, "name": "Debian 12 x64 (bookworm)", "arch": "x64", "family": "debian" },
        { "id": 2284, "name": "Ubuntu 24.04 LTS x64", "arch": "x64", "family": "ubuntu" },
    ], "meta": { "total": 3, "links": { "next": "", "prev": "" } } })
}

fn catalog_site() -> Stub {
    Stub::new(|call| match path_of(call).as_str() {
        "/v2/regions" => reply(200, &json!({ "regions": [{ "id": "ams", "city": "Amsterdam", "country": "NL" }, { "id": "ewr", "city": "New Jersey", "country": "US" }], "meta": { "links": { "next": "" } } })),
        "/v2/plans" => reply(
            200,
            &json!({ "plans": [
                { "id": "vc2-1c-1gb", "vcpu_count": 1, "ram": 1024, "disk": 25, "monthly_cost": 5, "hourly_cost": 0.007, "type": "vc2", "locations": ["ams", "ewr", "nowhere"] },
                { "id": "vc2-1c-0.5gb-v6", "vcpu_count": 1, "ram": 512, "disk": 10, "monthly_cost": 2.5, "type": "vc2", "locations": ["ams"] },
                { "id": "vc2-2c-4gb", "vcpu_count": 2, "ram": 4096, "disk": 80, "monthly_cost": 20, "type": "vc2", "locations": ["ams"] },
                { "id": "vc2-24c-97gb", "vcpu_count": 24, "ram": 98304, "disk": 1600, "monthly_cost": 480, "type": "vc2", "locations": ["ams"] },
            ], "meta": { "links": { "next": "" } } }),
        ),
        _ => empty(404),
    })
}

#[test]
fn the_catalog_lists_the_plans_that_fit_with_their_places_in_dollars() {
    let stub = catalog_site();
    let offers = client(&stub).catalog().unwrap();
    // two places for the 1 GB plan, one for the 4 GB plan; the half gigabyte, the 97 GB plan and the unknown place are left out
    let shown: Vec<(String, String, String)> = offers.iter().map(|o| (o.size.id.clone(), o.region.id.clone(), o.price.monthly.to_string())).collect();
    assert_eq!(
        shown,
        vec![("vc2-1c-1gb".to_string(), "ams".to_string(), "5.00".to_string()), ("vc2-1c-1gb".to_string(), "ewr".to_string(), "5.00".to_string()), ("vc2-2c-4gb".to_string(), "ams".to_string(), "20.00".to_string())]
    );
    let first = &offers[0];
    assert_eq!((first.price.currency.as_str(), first.price.tax, first.stock, first.ipv4_included), ("USD", Tax::Excluded, Stock::Unknown, true));
    assert_eq!((first.size.cpus, first.size.memory_mb, first.size.disk_gb), (1, 1024, 25));
    assert_eq!((first.region.city.as_str(), first.region.country.as_str()), ("Amsterdam", "NL"));
    assert_eq!(first.price.hourly.map(|h| h.to_string()), Some("0.007".to_string()));
}

#[test]
fn the_catalog_follows_the_cursor_and_stops_at_the_cap_of_pages() {
    let stub = Stub::new(|call| match path_of(call).as_str() {
        "/v2/regions" => reply(200, &json!({ "regions": [], "meta": { "links": { "next": "" } } })),
        _ => reply(200, &json!({ "plans": [], "meta": { "links": { "next": "more" } } })),
    });
    client(&stub).catalog().unwrap();
    assert_eq!(stub.count(Method::Get, "/v2/plans"), MAX_PAGES);
    assert!(stub.calls().iter().filter(|c| path_of(c) == "/v2/plans").skip(1).all(|c| query_of(c).contains("cursor=more")));
}

fn order_site(on_instance: fn() -> Result<azul_storage::transport::HttpReply, String>) -> Stub {
    Stub::new(move |call| match (call.method, path_of(call).as_str()) {
        (Method::Get, "/v2/os") => reply(200, &systems()),
        (Method::Post, "/v2/ssh-keys") => reply(201, &json!({ "ssh_key": { "id": KEY_ID, "name": "azlin-a1b2c3" } })),
        (Method::Post, "/v2/instances") => on_instance(),
        (Method::Delete, _) => empty(204),
        _ => empty(404),
    })
}

#[test]
fn an_order_finds_the_system_registers_the_key_then_orders_with_the_key_id_and_no_password() {
    let stub = order_site(|| reply(202, &json!({ "instance": instance("pending", "running", "none", "0.0.0.0") })));
    let Created::Accepted { server, key_id } = client(&stub).create(&request()) else { panic!("not accepted") };
    assert_eq!(stub.trail(), vec!["GET /v2/os", "POST /v2/ssh-keys", "POST /v2/instances"]);
    assert_eq!((server.id.as_str(), server.name.as_str(), server.state.clone()), (INSTANCE, "azlin-a1b2c3", ServerState::Creating));
    assert_eq!(server.ipv4, None, "0.0.0.0 is a provider's \"not yet\", not an address");
    assert_eq!(key_id.as_deref(), Some(KEY_ID));
    let calls = stub.calls();
    assert_eq!(body_of(&calls[1]), json!({ "name": "azlin-a1b2c3", "ssh_key": KEY }));
    let order = body_of(&calls[2]);
    assert_eq!(order["os_id"], 2136, "the id comes from the list, found by name");
    assert_eq!((order["region"].as_str(), order["plan"].as_str(), order["label"].as_str(), order["hostname"].as_str()), (Some("ams"), Some("vc2-1c-1gb"), Some("azlin-a1b2c3"), Some("azlin-a1b2c3")));
    assert_eq!(order["sshkey_id"], json!([KEY_ID]));
    assert_eq!((order["enable_ipv6"].clone(), order["backups"].clone()), (json!(true), json!("disabled")));
    assert!(order.get("user_data").is_none() && order.get("default_password").is_none());
}

#[test]
fn the_system_is_chosen_by_name_and_x64() {
    let stub = order_site(|| reply(202, &json!({ "instance": instance("pending", "running", "none", "0.0.0.0") })));
    let mut ubuntu = request();
    ubuntu.image = ImageWish::Ubuntu2404;
    let _ = client(&stub).create(&ubuntu);
    let order = body_of(stub.calls().last().unwrap());
    assert_eq!(order["os_id"], 2284);
}

#[test]
fn a_system_the_list_does_not_have_stops_the_order_before_anything_is_made() {
    let stub = Stub::new(|call| match path_of(call).as_str() {
        "/v2/os" => reply(200, &json!({ "os": [{ "id": 1, "name": "Debian 11 x64", "arch": "x64" }] })),
        _ => empty(500),
    });
    let Created::Refused(words) = client(&stub).create(&request()) else { panic!("not refused") };
    assert_eq!((words.key.as_str(), words.get("image")), ("azworkspace-vm-image-missing", Some("Debian 12")));
    assert_eq!(stub.trail(), vec!["GET /v2/os"]);
}

#[test]
fn a_key_that_is_in_the_account_already_is_used_and_not_deleted_with_the_server() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Get, "/v2/os") => reply(200, &systems()),
        (Method::Post, "/v2/ssh-keys") => reply(400, &json!({ "error": "SSH key already exists", "status": 400 })),
        (Method::Get, "/v2/ssh-keys") => reply(200, &json!({ "ssh_keys": [{ "id": "other", "ssh_key": "ssh-rsa AAAAother x" }, { "id": "earlier", "ssh_key": format!("{KEY} renamed") }], "meta": { "links": { "next": "" } } })),
        (Method::Post, "/v2/instances") => reply(202, &json!({ "instance": instance("pending", "running", "none", "0.0.0.0") })),
        (Method::Delete, _) => empty(204),
        _ => empty(404),
    });
    let vultr = client(&stub);
    let Created::Accepted { server, key_id } = vultr.create(&request()) else { panic!("not accepted") };
    assert_eq!(key_id, None);
    assert_eq!(body_of(stub.calls().last().unwrap())["sshkey_id"], json!(["earlier"]));
    assert_eq!(vultr.delete(&server.id, key_id.as_deref()).unwrap(), Deleted::Done);
    assert_eq!(stub.count(Method::Delete, "/v2/ssh-keys/earlier"), 0);
}

#[test]
fn a_refusal_is_a_refusal_and_the_key_made_for_it_is_taken_back() {
    let stub = order_site(|| reply(400, &json!({ "error": "Server add failed: this plan is not available in that region", "status": 400 })));
    let Created::Refused(words) = client(&stub).create(&request()) else { panic!("not refused") };
    assert_eq!(words.key, "azworkspace-vm-err-unavailable");
    assert_eq!(stub.count(Method::Post, "/v2/instances"), 1);
    assert_eq!(stub.count(Method::Delete, &format!("/v2/ssh-keys/{KEY_ID}")), 1);
}

#[test]
fn a_failure_on_the_providers_side_or_a_lost_answer_is_unknown_and_the_call_is_not_repeated() {
    let sick = order_site(|| reply(502, &json!({ "error": "bad gateway", "status": 502 })));
    let Created::Unknown(words) = client(&sick).create(&request()) else { panic!("not unknown") };
    assert_eq!(words.key, "azworkspace-vm-err-server");
    assert_eq!(sick.count(Method::Post, "/v2/instances"), 1);
    assert_eq!(sick.count(Method::Delete, &format!("/v2/ssh-keys/{KEY_ID}")), 0, "the key stays: the server may exist");
    let cut = order_site(lost);
    assert!(matches!(client(&cut).create(&request()), Created::Unknown(_)));
    assert_eq!(cut.count(Method::Post, "/v2/instances"), 1);
}

#[test]
fn the_states_of_an_instance_are_the_states_the_app_knows() {
    for (status, power, server, expected) in [
        ("pending", "running", "none", ServerState::Creating),
        ("active", "running", "installingbooting", ServerState::Creating),
        ("active", "running", "ok", ServerState::Running),
        ("active", "stopped", "ok", ServerState::Stopped),
        ("resizing", "running", "ok", ServerState::Creating),
        ("suspended", "stopped", "none", ServerState::Broken("suspended".to_string())),
    ] {
        assert_eq!(server_of(&instance(status, power, server, "203.0.113.20")).unwrap().state, expected, "{status} {power} {server}");
    }
    let running = server_of(&instance("active", "running", "ok", "203.0.113.20")).unwrap();
    assert!(running.is_ready());
    assert_eq!(running.ipv6.map(|a| a.to_string()), Some("2001:19f0:5000:1::1".to_string()));
}

#[test]
fn an_instance_is_read_by_id_and_found_by_its_label() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Get, p) if p == format!("/v2/instances/{INSTANCE}") => reply(200, &json!({ "instance": instance("active", "running", "ok", "203.0.113.20") })),
        (Method::Get, "/v2/instances/gone") => reply(404, &json!({ "error": "Invalid instance ID.", "status": 404 })),
        (Method::Get, "/v2/instances") => reply(200, &json!({ "instances": [instance("active", "running", "ok", "203.0.113.20")], "meta": { "links": { "next": "" } } })),
        _ => empty(404),
    });
    let vultr = client(&stub);
    assert!(vultr.view(INSTANCE).unwrap().unwrap().is_ready());
    assert_eq!(vultr.view("gone").unwrap(), None);
    assert_eq!(vultr.find("azlin-a1b2c3").unwrap().unwrap().id, INSTANCE);
    assert!(query_of(stub.calls().last().unwrap()).contains("label=azlin-a1b2c3"));
    assert_eq!(vultr.find("azlin-other").unwrap(), None, "the label must be the whole name");
    assert_eq!(vultr.view("../account").unwrap_err().key, "azworkspace-vm-id-bad");
}

#[test]
fn the_reverse_name_is_posted_to_the_instance_and_an_empty_answer_is_a_good_answer() {
    let stub = Stub::new(|_| empty(204));
    let view = server_of(&instance("active", "running", "ok", "203.0.113.20")).unwrap();
    assert_eq!(client(&stub).set_rdns(&view, "mail.example.org").unwrap(), Rdns::Set);
    let call = stub.calls().remove(0);
    assert_eq!(path_of(&call), format!("/v2/instances/{INSTANCE}/ipv4/reverse"));
    assert_eq!(body_of(&call), json!({ "ip": "203.0.113.20", "reverse": "mail.example.org" }));
}

#[test]
fn a_delete_is_idempotent_and_takes_back_the_key_the_app_made() {
    let stub = Stub::new(|call| match path_of(call).as_str() {
        p if p == format!("/v2/instances/{INSTANCE}") => empty(204),
        "/v2/instances/gone" => reply(404, &json!({ "error": "Invalid instance ID.", "status": 404 })),
        _ => empty(204),
    });
    let vultr = client(&stub);
    assert_eq!(vultr.delete(INSTANCE, Some(KEY_ID)).unwrap(), Deleted::Done);
    assert_eq!(vultr.delete("gone", None).unwrap(), Deleted::AlreadyGone);
    assert_eq!(stub.trail(), vec![format!("DELETE /v2/instances/{INSTANCE}"), format!("DELETE /v2/ssh-keys/{KEY_ID}"), "DELETE /v2/instances/gone".to_string()]);
}

#[test]
fn a_bad_key_a_rate_limit_and_a_missing_right_are_told_in_words() {
    let refused = Stub::new(|_| reply(401, &json!({ "error": "Invalid API token.", "status": 401 })));
    assert_eq!(client(&refused).verify_token().unwrap_err().key, "azworkspace-vm-err-token");
    let limited = Stub::new(|_| reply_with(429, &[("Retry-After", "2")], &json!({ "error": "Too many requests", "status": 429 })));
    let words = client(&limited).catalog().unwrap_err();
    assert_eq!((words.key.as_str(), words.get("seconds")), ("azworkspace-vm-err-rate", Some("2")));
    let denied = Stub::new(|_| reply(403, &json!({ "error": "Unauthorized IP address: 198.51.100.7", "status": 403 })));
    assert_eq!(client(&denied).verify_token().unwrap_err().key, "azworkspace-vm-err-permission");
}

#[test]
fn a_key_works_when_the_account_answers() {
    let stub = Stub::new(|_| reply(200, &json!({ "account": { "name": "x", "acls": ["subscriptions"] } })));
    assert_eq!(client(&stub).verify_token().unwrap(), TokenState::Works);
    assert_eq!(stub.trail(), vec!["GET /v2/account"]);
}

#[test]
fn the_token_is_in_the_authorization_header_and_nowhere_else() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Get, "/v2/os") => reply(200, &systems()),
        (Method::Post, "/v2/ssh-keys") => reply(201, &json!({ "ssh_key": { "id": KEY_ID } })),
        (Method::Post, "/v2/instances") => reply(202, &json!({ "instance": instance("pending", "running", "none", "0.0.0.0") })),
        (Method::Delete, _) => reply(400, &json!({ "error": format!("bad request {TOKEN}"), "status": 400 })),
        _ => empty(404),
    });
    let vultr = client(&stub);
    let _ = vultr.create(&request());
    let words = vultr.delete(INSTANCE, None).unwrap_err();
    for call in stub.calls() {
        assert_eq!(header_of(&call, "Authorization"), Some(format!("Bearer {TOKEN}").as_str()));
        assert!(!call.url.contains(TOKEN) && !String::from_utf8_lossy(&call.body).contains(TOKEN));
        assert!(!format!("{call:?}").contains(TOKEN));
    }
    assert!(!format!("{words:?}").contains(TOKEN));
}

#[test]
fn the_plan_of_two_and_a_half_dollars_has_no_ipv4_address_and_is_marked_so() {
    // a plan that is small and has no address cannot be one that fits; the flag follows the price
    let stub = Stub::new(|call| match path_of(call).as_str() {
        "/v2/regions" => reply(200, &json!({ "regions": [{ "id": "ams", "city": "Amsterdam", "country": "NL" }] })),
        _ => reply(200, &json!({ "plans": [{ "id": "vc2-1c-1gb-v6", "vcpu_count": 1, "ram": 1024, "disk": 25, "monthly_cost": 2.5, "locations": ["ams"] }] })),
    });
    let offers = client(&stub).catalog().unwrap();
    assert_eq!(offers.len(), 1);
    assert!(!offers[0].ipv4_included);
}

#[test]
fn an_order_with_a_host_key_sends_the_cloud_config_in_base64() {
    use base64::Engine as _;
    let stub = order_site(|| reply(202, &json!({ "instance": instance("pending", "running", "none", "0.0.0.0") })));
    let provider = client(&stub);
    assert!(provider.takes_user_data());
    let request = CreateRequest { user_data: Some(Secret::new("#cloud-config\nssh_deletekeys: true\n")), ..request() };
    assert!(matches!(provider.create(&request), Created::Accepted { .. }));
    let sent = body_of(&stub.calls()[2])["user_data"].as_str().unwrap().to_string();
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(sent).unwrap(), "#cloud-config\nssh_deletekeys: true\n".as_bytes());
}
