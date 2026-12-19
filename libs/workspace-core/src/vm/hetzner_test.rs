//! The Hetzner client against small documents in the shape of the API description: the catalog,
//! the two calls of an order, the errors, the reverse name and the delete. The full flow against
//! the simulator with a ledger is in `azlin-workspace-testbeds` (`vm_hetzner_tests.rs`).

use azul_storage::transport::Method;
use serde_json::{json, Value};

use super::*;
use crate::{
    limits::Limits,
    stalwart_plan::Secret,
    vm::stub_net_test::{body_of, empty, header_of, lost, path_of, query_of, reply, reply_with, Stub},
};

const TOKEN: &str = "htz-token-that-must-never-be-shown-0123456789abcdef";
const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGxl2Z3p3W3hE2m2a1xW1x4Yx5mX0Z0x0zT0zQ0zQ0z azworkspace";

fn client(stub: &Stub) -> Hetzner<'_> {
    Hetzner::production(stub, Secret::new(TOKEN), Limits::default())
}

fn request() -> CreateRequest {
    CreateRequest { name: "azlin-a1b2c3".to_string(), region: "fsn1".to_string(), size: "cpx12".to_string(), image: ImageWish::Debian12, ssh_public_key: KEY.to_string(), user_data: None }
}

fn server_json(id: u64, status: &str) -> Value {
    json!({ "id": id, "name": "azlin-a1b2c3", "status": status, "public_net": { "ipv4": { "ip": "203.0.113.10" }, "ipv6": { "ip": "2a01:4f8:c17:1::/64" } } })
}

fn kind(name: &str, cores: u64, memory: f64, disk: u64, prices: &[(&str, &str)], places: Option<&[(&str, bool)]>) -> Value {
    let prices: Vec<Value> = prices
        .iter()
        .map(|(place, net)| json!({ "location": place, "price_hourly": { "net": "0.0087000000", "gross": "0.0104" }, "price_monthly": { "net": net, "gross": "9.9999" } }))
        .collect();
    let mut value = json!({ "id": 1, "name": name, "cores": cores, "memory": memory, "disk": disk, "architecture": "x86", "deprecated": false, "prices": prices });
    if let Some(places) = places {
        value["locations"] = Value::Array(places.iter().map(|(n, ok)| json!({ "id": 1, "name": n, "available": ok })).collect());
    }
    value
}

fn catalog_site(types: Vec<Value>, next_page: Option<u64>) -> Stub {
    Stub::new(move |call| match path_of(call).as_str() {
        "/v1/pricing" => reply(200, &json!({ "pricing": { "currency": "EUR", "vat_rate": "19.00" } })),
        "/v1/locations" => reply(200, &json!({ "locations": [{ "id": 1, "name": "fsn1", "city": "Falkenstein", "country": "DE" }, { "id": 3, "name": "hel1", "city": "Helsinki", "country": "FI" }] })),
        "/v1/server_types" => reply(200, &json!({ "server_types": types, "meta": { "pagination": { "page": 1, "next_page": next_page } } })),
        _ => empty(404),
    })
}

#[test]
fn the_catalog_has_the_net_monthly_price_in_the_account_currency_and_only_sizes_that_fit_a_mail_server() {
    let types = vec![
        kind("cpx12", 1, 2.0, 40, &[("fsn1", "5.4900000000"), ("hel1", "4.9900000000")], Some(&[("fsn1", true), ("hel1", false)])),
        kind("cx11", 1, 0.5, 10, &[("fsn1", "1.0000000000")], None),
        kind("ccx63", 48, 192.0, 960, &[("fsn1", "300.0000000000")], None),
    ];
    let stub = catalog_site(types, None);
    let offers = client(&stub).catalog().unwrap();
    assert_eq!(offers.len(), 2, "the half gigabyte and the 192 GB machines are not offered: {offers:?}");
    // cheapest first
    assert_eq!((offers[0].region.id.as_str(), offers[0].price.monthly.to_string()), ("hel1", "4.99".to_string()));
    assert_eq!(offers[0].stock, Stock::OutOfStock);
    assert_eq!((offers[1].region.id.as_str(), offers[1].price.monthly.to_string()), ("fsn1", "5.49".to_string()));
    assert_eq!(offers[1].stock, Stock::InStock);
    let first = &offers[1];
    assert_eq!((first.size.cpus, first.size.memory_mb, first.size.disk_gb, first.size.arch), (1, 2048, 40, Arch::X86));
    assert_eq!((first.region.city.as_str(), first.region.country.as_str()), ("Falkenstein", "DE"));
    assert_eq!((first.price.currency.as_str(), first.price.tax, first.ipv4_included), ("EUR", Tax::Excluded, true));
    assert_eq!(first.price.hourly.map(|h| h.to_string()), Some("0.0087".to_string()));
}

#[test]
fn a_place_the_list_does_not_name_is_out_of_stock_and_a_type_with_no_list_is_unknown() {
    let types = vec![kind("cpx12", 1, 2.0, 40, &[("fsn1", "5.49"), ("hel1", "4.99")], Some(&[("fsn1", true)])), kind("cx22", 2, 4.0, 40, &[("fsn1", "3.79")], None)];
    let stub = catalog_site(types, None);
    let offers = client(&stub).catalog().unwrap();
    let stock = |size: &str, place: &str| offers.iter().find(|o| o.size.id == size && o.region.id == place).unwrap().stock;
    assert_eq!(stock("cpx12", "hel1"), Stock::OutOfStock);
    assert_eq!(stock("cpx12", "fsn1"), Stock::InStock);
    assert_eq!(stock("cx22", "fsn1"), Stock::Unknown);
}

#[test]
fn a_type_that_is_deprecated_or_has_no_price_in_a_known_place_is_not_offered() {
    let mut old = kind("cx21", 2, 4.0, 40, &[("fsn1", "5.00")], None);
    old["deprecated"] = json!(true);
    let elsewhere = kind("cx32", 2, 4.0, 40, &[("ash", "6.00")], None);
    let stub = catalog_site(vec![old, elsewhere], None);
    assert!(client(&stub).catalog().unwrap().is_empty());
}

#[test]
fn the_catalog_follows_the_next_page_and_stops_at_the_cap_of_pages() {
    let stub = Stub::new(|call| match path_of(call).as_str() {
        "/v1/pricing" => reply(200, &json!({ "pricing": { "currency": "EUR" } })),
        "/v1/locations" => reply(200, &json!({ "locations": [] })),
        _ => {
            let page: u64 = query_of(call).split('&').find_map(|p| p.strip_prefix("page=")).and_then(|p| p.parse().ok()).unwrap_or(1);
            // a list that never ends
            reply(200, &json!({ "server_types": [], "meta": { "pagination": { "page": page, "next_page": page + 1 } } }))
        }
    });
    client(&stub).catalog().unwrap();
    assert_eq!(stub.count(Method::Get, "/v1/server_types"), MAX_PAGES);
}

#[test]
fn a_currency_that_is_no_code_stops_the_catalog_instead_of_guessing() {
    let stub = Stub::new(|_| reply(200, &json!({ "pricing": { "currency": "euro" } })));
    let words = client(&stub).catalog().unwrap_err();
    assert_eq!(words.key, "azworkspace-vm-answer-unreadable");
}

#[test]
fn an_order_registers_the_key_then_orders_the_server_with_its_id_and_no_password() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Post, "/v1/ssh_keys") => reply(201, &json!({ "ssh_key": { "id": 4711, "name": "azlin-a1b2c3" } })),
        (Method::Post, "/v1/servers") => reply(201, &json!({ "server": server_json(42, "initializing"), "action": { "id": 1, "status": "running" }, "root_password": null })),
        _ => empty(404),
    });
    let Created::Accepted { server, key_id } = client(&stub).create(&request()) else { panic!("not accepted") };
    assert_eq!(stub.trail(), vec!["POST /v1/ssh_keys", "POST /v1/servers"]);
    assert_eq!((server.id.as_str(), server.name.as_str(), server.state.clone()), ("42", "azlin-a1b2c3", ServerState::Creating));
    assert_eq!(server.ipv4.map(|a| a.to_string()), Some("203.0.113.10".to_string()));
    assert_eq!(server.ipv6.map(|a| a.to_string()), Some("2a01:4f8:c17:1::".to_string()));
    assert_eq!(key_id, Some("4711".to_string()));
    let calls = stub.calls();
    assert_eq!(body_of(&calls[0]), json!({ "name": "azlin-a1b2c3", "public_key": KEY, "labels": { "managed-by": "azworkspace" } }));
    let order = body_of(&calls[1]);
    assert_eq!(order["server_type"], "cpx12");
    assert_eq!(order["location"], "fsn1");
    assert_eq!(order["image"], "debian-12");
    assert_eq!(order["ssh_keys"], json!([4711]));
    assert_eq!(order["name"], "azlin-a1b2c3");
    assert!(order.get("user_data").is_none() && order.get("root_password").is_none(), "no password is made: {order}");
}

#[test]
fn a_key_that_is_in_the_project_already_is_used_and_is_not_deleted_with_the_server() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Post, "/v1/ssh_keys") => reply(409, &json!({ "error": { "code": "uniqueness_error", "message": "SSH key with the same fingerprint already exists" } })),
        (Method::Get, "/v1/ssh_keys") => reply(
            200,
            &json!({ "ssh_keys": [{ "id": 1, "public_key": "ssh-rsa AAAAother x" }, { "id": 99, "public_key": "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGxl2Z3p3W3hE2m2a1xW1x4Yx5mX0Z0x0zT0zQ0zQ0z another-comment" }], "meta": { "pagination": { "next_page": null } } }),
        ),
        (Method::Post, "/v1/servers") => reply(201, &json!({ "server": server_json(42, "initializing") })),
        (Method::Delete, _) => empty(200),
        _ => empty(404),
    });
    let hetzner = client(&stub);
    let Created::Accepted { server, key_id } = hetzner.create(&request()) else { panic!("not accepted") };
    assert_eq!(key_id, None, "the key was not made by the app");
    let order = body_of(&stub.calls().into_iter().find(|c| path_of(c) == "/v1/servers").unwrap());
    assert_eq!(order["ssh_keys"], json!([99]));
    assert_eq!(hetzner.delete(&server.id, key_id.as_deref()).unwrap(), Deleted::Done);
    assert_eq!(stub.count(Method::Delete, "/v1/ssh_keys/99"), 0);
    assert_eq!(stub.count(Method::Delete, "/v1/servers/42"), 1);
}

#[test]
fn a_refusal_is_a_refusal_and_the_key_made_for_it_is_taken_back() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Post, "/v1/ssh_keys") => reply(201, &json!({ "ssh_key": { "id": 4711 } })),
        (Method::Post, "/v1/servers") => reply(412, &json!({ "error": { "code": "resource_unavailable", "message": "server type cpx12 is unavailable in fsn1" } })),
        (Method::Delete, _) => empty(200),
        _ => empty(404),
    });
    let Created::Refused(words) = client(&stub).create(&request()) else { panic!("not refused") };
    assert_eq!(words.key, "azworkspace-vm-err-unavailable");
    assert_eq!(stub.count(Method::Post, "/v1/servers"), 1);
    assert_eq!(stub.count(Method::Delete, "/v1/ssh_keys/4711"), 1);
}

#[test]
fn a_quota_a_missing_right_and_a_bad_token_are_told_apart_on_the_order() {
    for (status, code, key) in [(403, "resource_limit_exceeded", "azworkspace-vm-err-quota"), (403, "forbidden", "azworkspace-vm-err-permission"), (401, "unauthorized", "azworkspace-vm-err-token"), (422, "invalid_input", "azworkspace-vm-err-invalid"), (409, "uniqueness_error", "azworkspace-vm-err-duplicate")] {
        let stub = Stub::new(move |call| match path_of(call).as_str() {
            "/v1/ssh_keys" => reply(201, &json!({ "ssh_key": { "id": 7 } })),
            "/v1/servers" => reply(status, &json!({ "error": { "code": code, "message": "x" } })),
            _ => empty(200),
        });
        let Created::Refused(words) = client(&stub).create(&request()) else { panic!("{code}: not refused") };
        assert_eq!(words.key, key, "{status} {code}");
    }
}

#[test]
fn a_failure_on_the_providers_side_or_a_lost_answer_is_unknown_and_the_call_is_not_repeated() {
    let sick = Stub::new(|call| match path_of(call).as_str() {
        "/v1/ssh_keys" => reply(201, &json!({ "ssh_key": { "id": 7 } })),
        _ => reply(503, &json!({ "error": { "code": "unavailable", "message": "try later" } })),
    });
    let Created::Unknown(words) = client(&sick).create(&request()) else { panic!("not unknown") };
    assert_eq!(words.key, "azworkspace-vm-err-server");
    assert_eq!(sick.count(Method::Post, "/v1/servers"), 1);
    assert_eq!(sick.count(Method::Delete, "/v1/ssh_keys/7"), 0, "the key stays: the server may exist");

    let cut = Stub::new(|call| match path_of(call).as_str() {
        "/v1/ssh_keys" => reply(201, &json!({ "ssh_key": { "id": 7 } })),
        _ => lost(),
    });
    let Created::Unknown(words) = client(&cut).create(&request()) else { panic!("not unknown") };
    assert_eq!(words.key, "azworkspace-vm-unreachable");
    assert_eq!(cut.count(Method::Post, "/v1/servers"), 1);
}

#[test]
fn a_good_status_with_an_answer_that_cannot_be_read_is_unknown() {
    let stub = Stub::new(|call| match path_of(call).as_str() {
        "/v1/ssh_keys" => reply(201, &json!({ "ssh_key": { "id": 7 } })),
        _ => Ok(azul_storage::transport::HttpReply { status: 201, headers: Vec::new(), body: b"<html>gateway</html>".to_vec() }),
    });
    let Created::Unknown(words) = client(&stub).create(&request()) else { panic!("not unknown") };
    assert_eq!(words.key, "azworkspace-vm-answer-unreadable");
}

#[test]
fn a_key_that_cannot_be_registered_stops_before_any_server_is_ordered() {
    let cut = Stub::new(|_| lost());
    let Created::Refused(words) = client(&cut).create(&request()) else { panic!("not refused") };
    assert_eq!(words.key, "azworkspace-vm-unreachable");
    assert_eq!(cut.count(Method::Post, "/v1/servers"), 0);

    let refused = Stub::new(|_| reply(403, &json!({ "error": { "code": "forbidden", "message": "insufficient permissions" } })));
    let Created::Refused(words) = client(&refused).create(&request()) else { panic!("not refused") };
    assert_eq!(words.key, "azworkspace-vm-err-permission");
    assert_eq!(refused.count(Method::Post, "/v1/servers"), 0);
}

#[test]
fn the_state_of_a_server_is_read_by_id_and_by_name() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Get, "/v1/servers/42") => reply(200, &json!({ "server": server_json(42, "running") })),
        (Method::Get, "/v1/servers/43") => reply(404, &json!({ "error": { "code": "not_found", "message": "server not found" } })),
        (Method::Get, "/v1/servers") => reply(200, &json!({ "servers": [{ "id": 8, "name": "azlin-other", "status": "off" }, server_json(42, "running")] })),
        _ => empty(404),
    });
    let hetzner = client(&stub);
    let view = hetzner.view("42").unwrap().unwrap();
    assert!(view.is_ready());
    assert_eq!(hetzner.view("43").unwrap(), None);
    let found = hetzner.find("azlin-a1b2c3").unwrap().unwrap();
    assert_eq!(found.id, "42");
    assert!(query_of(stub.calls().last().unwrap()).contains("name=azlin-a1b2c3"));
    assert_eq!(hetzner.find("azlin-nothing").unwrap(), None);
}

#[test]
fn every_status_of_a_server_is_one_of_the_states_the_app_knows() {
    for (status, expected) in [
        ("initializing", ServerState::Creating),
        ("starting", ServerState::Creating),
        ("running", ServerState::Running),
        ("off", ServerState::Stopped),
        ("stopping", ServerState::Stopped),
        ("deleting", ServerState::Deleting),
        ("unknown", ServerState::Broken("unknown".to_string())),
    ] {
        assert_eq!(server_of(&server_json(1, status)).unwrap().state, expected, "{status}");
    }
    // the unspecified address a provider writes for "not yet" is no address
    let mut pending = server_json(1, "initializing");
    pending["public_net"]["ipv4"]["ip"] = json!("0.0.0.0");
    assert_eq!(server_of(&pending).unwrap().ipv4, None);
}

#[test]
fn an_id_that_could_bend_a_path_is_refused_before_any_call() {
    let stub = Stub::new(|_| empty(200));
    let hetzner = client(&stub);
    let long = "9".repeat(65);
    for bad in ["../servers", "42/actions", "", "a b", "42?x=1", long.as_str()] {
        assert_eq!(hetzner.view(bad).unwrap_err().key, "azworkspace-vm-id-bad", "{bad:?}");
        assert_eq!(hetzner.delete(bad, None).unwrap_err().key, "azworkspace-vm-id-bad");
    }
    assert!(stub.calls().is_empty());
}

#[test]
fn the_reverse_name_is_set_with_the_action_and_a_bad_name_is_refused_before_any_call() {
    let stub = Stub::new(|_| reply(201, &json!({ "action": { "id": 5, "status": "running" } })));
    let hetzner = client(&stub);
    let view = server_of(&server_json(42, "running")).unwrap();
    assert_eq!(hetzner.set_rdns(&view, "Mail.Example.ORG.").unwrap(), Rdns::Set);
    let call = stub.calls().remove(0);
    assert_eq!(path_of(&call), "/v1/servers/42/actions/change_dns_ptr");
    assert_eq!(body_of(&call), json!({ "ip": "203.0.113.10", "dns_ptr": "mail.example.org" }));
    let long = format!("{}.example.org", "a".repeat(64));
    for bad in ["localhost", "mail example.org", "-a.example.org", "a..example.org", long.as_str()] {
        assert_eq!(hetzner.set_rdns(&view, bad).unwrap_err().key, "azworkspace-vm-rdns-name-bad", "{bad}");
    }
    assert_eq!(stub.calls().len(), 1);
    let mut no_address = view;
    no_address.ipv4 = None;
    assert_eq!(hetzner.set_rdns(&no_address, "mail.example.org").unwrap_err().key, "azworkspace-vm-rdns-no-server");
}

#[test]
fn a_delete_is_idempotent_and_takes_back_the_key_the_app_made() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Delete, "/v1/servers/42") => reply(200, &json!({ "action": { "id": 9 } })),
        (Method::Delete, "/v1/servers/43") => reply(404, &json!({ "error": { "code": "not_found", "message": "gone" } })),
        (Method::Delete, "/v1/ssh_keys/4711") => empty(204),
        _ => empty(500),
    });
    let hetzner = client(&stub);
    assert_eq!(hetzner.delete("42", Some("4711")).unwrap(), Deleted::Done);
    assert_eq!(hetzner.delete("43", None).unwrap(), Deleted::AlreadyGone);
    assert_eq!(stub.trail(), vec!["DELETE /v1/servers/42", "DELETE /v1/ssh_keys/4711", "DELETE /v1/servers/43"]);
    // a refusal of the delete is told, and the key is kept
    let refusing = Stub::new(|_| reply(403, &json!({ "error": { "code": "forbidden", "message": "no" } })));
    assert_eq!(client(&refusing).delete("42", Some("4711")).unwrap_err().key, "azworkspace-vm-err-permission");
    assert_eq!(refusing.calls().len(), 1);
}

#[test]
fn a_rate_limit_says_how_long_to_wait_and_a_bad_token_says_so() {
    let limited = Stub::new(|_| reply_with(429, &[("Retry-After", "17"), ("RateLimit-Reset", "1796000000")], &json!({ "error": { "code": "rate_limit_exceeded", "message": "slow down" } })));
    let words = client(&limited).catalog().unwrap_err();
    assert_eq!((words.key.as_str(), words.get("seconds")), ("azworkspace-vm-err-rate", Some("17")));
    let wait = Stub::new(|_| reply_with(429, &[("Retry-After", "999999")], &json!({ "error": { "code": "rate_limit_exceeded", "message": "slow" } })));
    assert_eq!(client(&wait).catalog().unwrap_err().get("seconds"), Some("3600"), "a wait is cut at an hour");
    let refused = Stub::new(|_| reply(401, &json!({ "error": { "code": "unauthorized", "message": "unable to authenticate" } })));
    assert_eq!(client(&refused).verify_token().unwrap_err().key, "azworkspace-vm-err-token");
}

#[test]
fn a_token_that_may_only_read_is_found_by_a_harmless_write() {
    let probe = |status: u16| {
        Stub::new(move |call| match (call.method, path_of(call).as_str()) {
            (Method::Get, "/v1/servers") => reply(200, &json!({ "servers": [] })),
            (Method::Post, "/v1/ssh_keys") => reply(status, &json!({ "error": { "code": "x", "message": "y" } })),
            _ => empty(404),
        })
    };
    assert_eq!(client(&probe(403)).verify_token().unwrap(), TokenState::ReadOnly);
    assert_eq!(client(&probe(422)).verify_token().unwrap(), TokenState::Works);
    // the probe never carries a key and is never a server
    let stub = probe(422);
    client(&stub).verify_token().unwrap();
    assert_eq!(stub.count(Method::Post, "/v1/servers"), 0);
    let probe_call = stub.calls().into_iter().find(|c| c.method == Method::Post).unwrap();
    assert_eq!(body_of(&probe_call)["public_key"], "");
}

#[test]
fn the_token_is_in_the_authorization_header_and_nowhere_else() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Post, "/v1/ssh_keys") => reply(201, &json!({ "ssh_key": { "id": 4711 } })),
        (Method::Post, "/v1/servers") => reply(201, &json!({ "server": server_json(42, "initializing") })),
        (Method::Get, "/v1/servers/42") => reply(200, &json!({ "server": server_json(42, "running") })),
        // a provider that echoes what it was sent: the words must not carry the token
        (Method::Delete, _) => reply(400, &json!({ "error": { "code": "invalid_input", "message": format!("bad request from {TOKEN}") } })),
        _ => empty(404),
    });
    let hetzner = client(&stub);
    let _ = hetzner.create(&request());
    let _ = hetzner.view("42");
    let words = hetzner.delete("42", None).unwrap_err();
    for call in stub.calls() {
        assert_eq!(header_of(&call, "Authorization"), Some(format!("Bearer {TOKEN}").as_str()));
        assert!(!call.url.contains(TOKEN) && !String::from_utf8_lossy(&call.body).contains(TOKEN), "{}", call.url);
        assert!(call.headers.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("authorization")).all(|(_, v)| !v.contains(TOKEN)));
        assert!(!format!("{call:?}").contains(TOKEN), "the Debug text of a call hides the token");
    }
    let shown = format!("{words:?} {}", words.get("message").unwrap_or_default());
    assert!(!shown.contains(TOKEN), "{shown}");
}

#[test]
fn the_real_service_is_https_only_and_a_local_stack_may_use_the_loopback() {
    let stub = Stub::new(|_| reply(200, &json!({ "servers": [] })));
    let plain = Hetzner::new(&stub, Secret::new(TOKEN), Endpoint::production("http://api.hetzner.cloud/v1"), Limits::default());
    assert_eq!(plain.verify_token().unwrap_err().key, "azworkspace-vm-url-refused");
    let elsewhere = Hetzner::new(&stub, Secret::new(TOKEN), Endpoint::local("http://example.org/v1"), Limits::default());
    assert_eq!(elsewhere.verify_token().unwrap_err().key, "azworkspace-vm-url-refused");
    assert!(stub.calls().is_empty(), "nothing left this computer");
    let local = Hetzner::new(&stub, Secret::new(TOKEN), Endpoint::local("http://127.0.0.1:9000/v1"), Limits::default());
    assert!(local.verify_token().is_ok());
}

#[test]
fn an_order_with_a_host_key_sends_the_cloud_config_as_it_is() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Post, "/v1/ssh_keys") => reply(201, &json!({ "ssh_key": { "id": 4711, "name": "azlin-a1b2c3" } })),
        (Method::Post, "/v1/servers") => reply(201, &json!({ "server": server_json(42, "initializing"), "action": { "id": 1, "status": "running" }, "root_password": null })),
        _ => empty(404),
    });
    let provider = client(&stub);
    assert!(provider.takes_user_data());
    let request = CreateRequest { user_data: Some(Secret::new("#cloud-config\nssh_deletekeys: true\n")), ..request() };
    assert!(matches!(provider.create(&request), Created::Accepted { .. }));
    assert_eq!(body_of(&stub.calls()[1])["user_data"], json!("#cloud-config\nssh_deletekeys: true\n"));
}
