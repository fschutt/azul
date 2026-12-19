//! The DigitalOcean client against small documents in the shape of its API reference: the catalog
//! with its stock, the two calls of an order, the errors, the reverse name by renaming and the
//! delete. The full flow against the simulator is in `azlin-workspace-testbeds`
//! (`vm_digitalocean_tests.rs`).

use azul_storage::transport::Method;
use serde_json::{json, Value};

use super::*;
use crate::{
    limits::Limits,
    stalwart_plan::Secret,
    vm::stub_net_test::{body_of, empty, header_of, lost, path_of, query_of, reply, reply_with, Stub},
};

const TOKEN: &str = "digitalocean-token-that-must-never-be-shown-0123456789abcdef";
const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGxl2Z3p3W3hE2m2a1xW1x4Yx5mX0Z0x0zT0zQ0zQ0z azworkspace";

fn client(stub: &Stub) -> DigitalOcean<'_> {
    DigitalOcean::production(stub, Secret::new(TOKEN), Limits::default())
}

fn request() -> CreateRequest {
    CreateRequest { name: "azlin-a1b2c3".to_string(), region: "fra1".to_string(), size: "s-1vcpu-1gb".to_string(), image: ImageWish::Debian12, ssh_public_key: KEY.to_string(), user_data: None }
}

fn droplet(status: &str, public: Option<&str>) -> Value {
    let v4 = match public {
        Some(ip) => json!([{ "ip_address": "10.128.192.124", "type": "private" }, { "ip_address": ip, "type": "public" }]),
        None => json!([]),
    };
    let v6 = if public.is_some() { json!([{ "ip_address": "2001:db8:1::1", "type": "public" }]) } else { json!([]) };
    json!({ "id": 3_164_444, "name": "azlin-a1b2c3", "status": status, "networks": { "v4": v4, "v6": v6 } })
}

fn catalog_site() -> Stub {
    Stub::new(|call| match path_of(call).as_str() {
        "/v2/regions" => reply(
            200,
            &json!({ "regions": [
                { "slug": "fra1", "name": "Frankfurt 1", "available": true, "sizes": ["s-1vcpu-1gb", "s-2vcpu-2gb", "s-1vcpu-512mb-10gb"] },
                { "slug": "ams3", "name": "Amsterdam 3", "available": true, "sizes": ["s-1vcpu-1gb"] },
                { "slug": "zzz9", "name": "Newtown 9", "available": true, "sizes": ["s-1vcpu-1gb"] },
            ], "links": {}, "meta": { "total": 3 } }),
        ),
        "/v2/sizes" => reply(
            200,
            &json!({ "sizes": [
                { "slug": "s-1vcpu-1gb", "memory": 1024, "vcpus": 1, "disk": 25, "price_monthly": 6.0, "price_hourly": 0.00893, "regions": ["fra1", "ams3", "zzz9"], "available": true },
                { "slug": "s-2vcpu-2gb", "memory": 2048, "vcpus": 2, "disk": 60, "price_monthly": 18.0, "price_hourly": 0.02679, "regions": ["fra1", "ams3"], "available": true },
                { "slug": "s-1vcpu-512mb-10gb", "memory": 512, "vcpus": 1, "disk": 10, "price_monthly": 4.0, "price_hourly": 0.006, "regions": ["fra1"], "available": true },
                { "slug": "c-4", "memory": 8192, "vcpus": 4, "disk": 50, "price_monthly": 84.0, "price_hourly": 0.125, "regions": ["fra1"], "available": true },
            ], "links": {}, "meta": { "total": 4 } }),
        ),
        _ => empty(404),
    })
}

#[test]
fn the_catalog_has_the_basic_sizes_that_fit_with_the_stock_of_each_place() {
    let stub = catalog_site();
    let offers = client(&stub).catalog().unwrap();
    let shown: Vec<(String, String, String, Stock)> = offers.iter().map(|o| (o.size.id.clone(), o.region.id.clone(), o.price.monthly.to_string(), o.stock)).collect();
    assert_eq!(
        shown,
        vec![
            ("s-1vcpu-1gb".to_string(), "ams3".to_string(), "6.00".to_string(), Stock::InStock),
            ("s-1vcpu-1gb".to_string(), "fra1".to_string(), "6.00".to_string(), Stock::InStock),
            ("s-1vcpu-1gb".to_string(), "zzz9".to_string(), "6.00".to_string(), Stock::InStock),
            // the region does not list this size: out of stock there
            ("s-2vcpu-2gb".to_string(), "ams3".to_string(), "18.00".to_string(), Stock::OutOfStock),
            ("s-2vcpu-2gb".to_string(), "fra1".to_string(), "18.00".to_string(), Stock::InStock),
        ],
        "the 512 MB and the 8 GB dedicated sizes are not offered"
    );
    let frankfurt = offers.iter().find(|o| o.region.id == "fra1").unwrap();
    assert_eq!((frankfurt.region.city.as_str(), frankfurt.region.country.as_str()), ("Frankfurt", "DE"));
    assert_eq!((frankfurt.price.currency.as_str(), frankfurt.price.tax, frankfurt.ipv4_included), ("USD", Tax::Excluded, true));
    assert_eq!(frankfurt.price.hourly.map(|h| h.to_string()), Some("0.00893".to_string()));
}

#[test]
fn a_place_that_is_not_in_the_table_keeps_its_name_and_has_no_country() {
    let stub = catalog_site();
    let offers = client(&stub).catalog().unwrap();
    let unknown = offers.iter().find(|o| o.region.id == "zzz9").unwrap();
    assert_eq!((unknown.region.city.as_str(), unknown.region.country.as_str()), ("Newtown", ""));
    assert_eq!(unknown.region.place(), "Newtown");
}

#[test]
fn a_size_marked_unavailable_or_in_a_closed_region_is_out_of_stock() {
    let stub = Stub::new(|call| match path_of(call).as_str() {
        "/v2/regions" => reply(200, &json!({ "regions": [{ "slug": "fra1", "name": "Frankfurt 1", "available": false, "sizes": ["s-1vcpu-1gb"] }, { "slug": "ams3", "name": "Amsterdam 3", "available": true, "sizes": ["s-1vcpu-1gb"] }] })),
        _ => reply(200, &json!({ "sizes": [{ "slug": "s-1vcpu-1gb", "memory": 1024, "vcpus": 1, "disk": 25, "price_monthly": 6.0, "regions": ["fra1", "ams3"], "available": false }] })),
    });
    let offers = client(&stub).catalog().unwrap();
    assert!(offers.iter().all(|o| o.stock == Stock::OutOfStock));
}

#[test]
fn the_catalog_follows_the_next_page_and_stops_at_the_cap_of_pages() {
    let stub = Stub::new(|_| reply(200, &json!({ "regions": [], "sizes": [], "links": { "pages": { "next": "https://api.digitalocean.com/v2/sizes?page=2" } } })));
    client(&stub).catalog().unwrap();
    assert_eq!(stub.count(Method::Get, "/v2/regions"), MAX_PAGES);
    assert_eq!(stub.count(Method::Get, "/v2/sizes"), MAX_PAGES);
}

fn order_site(on_droplet: fn() -> Result<azul_storage::transport::HttpReply, String>) -> Stub {
    Stub::new(move |call| match (call.method, path_of(call).as_str()) {
        (Method::Post, "/v2/account/keys") => reply(201, &json!({ "ssh_key": { "id": 512_189, "fingerprint": "3b:16:bf", "name": "azlin-a1b2c3" } })),
        (Method::Post, "/v2/droplets") => on_droplet(),
        (Method::Delete, _) => empty(204),
        _ => empty(404),
    })
}

#[test]
fn an_order_registers_the_key_then_orders_the_droplet_with_its_id_and_no_password() {
    let stub = order_site(|| reply(202, &json!({ "droplet": droplet("new", None), "links": { "actions": [{ "id": 1, "rel": "create" }] } })));
    let Created::Accepted { server, key_id } = client(&stub).create(&request()) else { panic!("not accepted") };
    assert_eq!(stub.trail(), vec!["POST /v2/account/keys", "POST /v2/droplets"]);
    assert_eq!((server.id.as_str(), server.name.as_str(), server.state.clone(), server.ipv4), ("3164444", "azlin-a1b2c3", ServerState::Creating, None));
    assert_eq!(key_id.as_deref(), Some("512189"));
    let calls = stub.calls();
    assert_eq!(body_of(&calls[0]), json!({ "name": "azlin-a1b2c3", "public_key": KEY }));
    let order = body_of(&calls[1]);
    assert_eq!((order["region"].as_str(), order["size"].as_str(), order["image"].as_str(), order["name"].as_str()), (Some("fra1"), Some("s-1vcpu-1gb"), Some("debian-12-x64"), Some("azlin-a1b2c3")));
    assert_eq!(order["ssh_keys"], json!([512_189]));
    assert_eq!((order["ipv6"].clone(), order["backups"].clone(), order["monitoring"].clone(), order["tags"].clone()), (json!(true), json!(false), json!(false), json!(["azworkspace"])));
    assert!(order.get("user_data").is_none() && order.get("password").is_none());
}

#[test]
fn the_ubuntu_image_has_its_own_slug() {
    let stub = order_site(|| reply(202, &json!({ "droplet": droplet("new", None) })));
    let mut ubuntu = request();
    ubuntu.image = ImageWish::Ubuntu2404;
    let _ = client(&stub).create(&ubuntu);
    assert_eq!(body_of(stub.calls().last().unwrap())["image"], "ubuntu-24-04-x64");
}

#[test]
fn a_key_that_is_in_the_account_already_is_used_and_not_deleted_with_the_droplet() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Post, "/v2/account/keys") => reply(422, &json!({ "id": "unprocessable_entity", "message": "SSH Key is already in use on your account" })),
        (Method::Get, "/v2/account/keys") => reply(200, &json!({ "ssh_keys": [{ "id": 1, "public_key": "ssh-rsa AAAAother x" }, { "id": 777, "public_key": format!("{KEY} earlier") }], "links": {} })),
        (Method::Post, "/v2/droplets") => reply(202, &json!({ "droplet": droplet("new", None) })),
        (Method::Delete, _) => empty(204),
        _ => empty(404),
    });
    let digitalocean = client(&stub);
    let Created::Accepted { server, key_id } = digitalocean.create(&request()) else { panic!("not accepted") };
    assert_eq!(key_id, None);
    assert_eq!(body_of(stub.calls().last().unwrap())["ssh_keys"], json!([777]));
    assert_eq!(digitalocean.delete(&server.id, key_id.as_deref()).unwrap(), Deleted::Done);
    assert_eq!(stub.count(Method::Delete, "/v2/account/keys/777"), 0);
}

#[test]
fn a_limit_an_unavailable_size_and_a_missing_right_are_told_apart_and_the_key_is_taken_back() {
    for (status, id, message, key) in [
        (422, "unprocessable_entity", "creating this/these droplet(s) will exceed your droplet limit", "azworkspace-vm-err-quota"),
        (422, "unprocessable_entity", "Size is not available in this region.", "azworkspace-vm-err-unavailable"),
        (403, "forbidden", "You do not have access for the attempted action.", "azworkspace-vm-err-permission"),
        (401, "unauthorized", "Unable to authenticate you", "azworkspace-vm-err-token"),
    ] {
        let stub = Stub::new(move |call| match (call.method, path_of(call).as_str()) {
            (Method::Post, "/v2/account/keys") => reply(201, &json!({ "ssh_key": { "id": 512_189 } })),
            (Method::Post, "/v2/droplets") => reply(status, &json!({ "id": id, "message": message })),
            _ => empty(204),
        });
        let Created::Refused(words) = client(&stub).create(&request()) else { panic!("{message}: not refused") };
        assert_eq!(words.key, key, "{message}");
        assert_eq!(stub.count(Method::Post, "/v2/droplets"), 1);
        assert_eq!(stub.count(Method::Delete, "/v2/account/keys/512189"), 1, "{message}");
    }
}

#[test]
fn a_failure_on_the_providers_side_or_a_lost_answer_is_unknown_and_the_call_is_not_repeated() {
    let sick = order_site(|| reply(500, &json!({ "id": "server_error", "message": "Server was unable to give you a response." })));
    let Created::Unknown(words) = client(&sick).create(&request()) else { panic!("not unknown") };
    assert_eq!(words.key, "azworkspace-vm-err-server");
    assert_eq!(sick.count(Method::Post, "/v2/droplets"), 1);
    assert_eq!(sick.count(Method::Delete, "/v2/account/keys/512189"), 0, "the key stays: the Droplet may exist");
    let cut = order_site(lost);
    assert!(matches!(client(&cut).create(&request()), Created::Unknown(_)));
    assert_eq!(cut.count(Method::Post, "/v2/droplets"), 1);
}

#[test]
fn the_public_address_is_read_from_the_networks_and_the_private_one_is_not_taken() {
    let ready = server_of(&droplet("active", Some("203.0.113.30"))).unwrap();
    assert!(ready.is_ready());
    assert_eq!(ready.ipv4.map(|a| a.to_string()), Some("203.0.113.30".to_string()));
    assert_eq!(ready.ipv6.map(|a| a.to_string()), Some("2001:db8:1::1".to_string()));
    let mut private_only = droplet("active", Some("203.0.113.30"));
    private_only["networks"]["v4"] = json!([{ "ip_address": "10.128.192.124", "type": "private" }]);
    assert_eq!(server_of(&private_only).unwrap().ipv4, None);
    for (status, expected) in [("new", ServerState::Creating), ("active", ServerState::Running), ("off", ServerState::Stopped), ("archive", ServerState::Broken("archive".to_string()))] {
        assert_eq!(server_of(&droplet(status, None)).unwrap().state, expected, "{status}");
    }
}

#[test]
fn a_droplet_is_read_by_id_and_found_by_the_tag_and_the_whole_name() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Get, "/v2/droplets/3164444") => reply(200, &json!({ "droplet": droplet("active", Some("203.0.113.30")) })),
        (Method::Get, "/v2/droplets/1") => reply(404, &json!({ "id": "not_found", "message": "The resource you requested could not be found." })),
        (Method::Get, "/v2/droplets") => reply(200, &json!({ "droplets": [droplet("active", Some("203.0.113.30"))], "links": {} })),
        _ => empty(404),
    });
    let digitalocean = client(&stub);
    assert!(digitalocean.view("3164444").unwrap().unwrap().is_ready());
    assert_eq!(digitalocean.view("1").unwrap(), None);
    assert_eq!(digitalocean.find("azlin-a1b2c3").unwrap().unwrap().id, "3164444");
    assert!(query_of(stub.calls().last().unwrap()).contains("tag_name=azworkspace"));
    assert_eq!(digitalocean.find("azlin-other").unwrap(), None);
    assert_eq!(digitalocean.view("1/../2").unwrap_err().key, "azworkspace-vm-id-bad");
}

#[test]
fn the_reverse_name_is_made_by_naming_the_droplet_after_the_mail_name() {
    let stub = Stub::new(|_| reply(201, &json!({ "action": { "id": 9, "status": "in-progress", "type": "rename" } })));
    let view = server_of(&droplet("active", Some("203.0.113.30"))).unwrap();
    assert_eq!(client(&stub).set_rdns(&view, "Mail.Example.org").unwrap(), Rdns::Set);
    let call = stub.calls().remove(0);
    assert_eq!(path_of(&call), "/v2/droplets/3164444/actions");
    assert_eq!(body_of(&call), json!({ "type": "rename", "name": "mail.example.org" }));
    assert_eq!(client(&stub).set_rdns(&view, "not a name").unwrap_err().key, "azworkspace-vm-rdns-name-bad");
    assert_eq!(stub.calls().len(), 1);
}

#[test]
fn a_delete_is_idempotent_and_takes_back_the_key_the_app_made() {
    let stub = Stub::new(|call| match path_of(call).as_str() {
        "/v2/droplets/42" => empty(204),
        "/v2/droplets/43" => reply(404, &json!({ "id": "not_found", "message": "gone" })),
        _ => empty(204),
    });
    let digitalocean = client(&stub);
    assert_eq!(digitalocean.delete("42", Some("512189")).unwrap(), Deleted::Done);
    assert_eq!(digitalocean.delete("43", None).unwrap(), Deleted::AlreadyGone);
    assert_eq!(stub.trail(), vec!["DELETE /v2/droplets/42", "DELETE /v2/account/keys/512189", "DELETE /v2/droplets/43"]);
}

#[test]
fn a_token_that_cannot_write_is_found_by_a_harmless_write_and_a_wrong_token_is_told() {
    let probe = |status: u16| {
        Stub::new(move |call| match (call.method, path_of(call).as_str()) {
            (Method::Get, "/v2/droplets") => reply(200, &json!({ "droplets": [] })),
            (Method::Post, "/v2/account/keys") => reply(status, &json!({ "id": "x", "message": "y" })),
            _ => empty(404),
        })
    };
    assert_eq!(client(&probe(403)).verify_token().unwrap(), TokenState::ReadOnly);
    assert_eq!(client(&probe(422)).verify_token().unwrap(), TokenState::Works);
    let stub = probe(422);
    client(&stub).verify_token().unwrap();
    assert_eq!(stub.count(Method::Post, "/v2/droplets"), 0);
    assert_eq!(body_of(stub.calls().iter().find(|c| c.method == Method::Post).unwrap())["public_key"], "");
    let wrong = Stub::new(|_| reply(401, &json!({ "id": "unauthorized", "message": "Unable to authenticate you" })));
    assert_eq!(client(&wrong).verify_token().unwrap_err().key, "azworkspace-vm-err-token");
}

#[test]
fn a_rate_limit_says_how_long_to_wait() {
    let stub = Stub::new(|_| reply_with(429, &[("Retry-After", "30"), ("ratelimit-reset", "1796000000")], &json!({ "id": "too_many_requests", "message": "API Rate limit exceeded." })));
    let words = client(&stub).catalog().unwrap_err();
    assert_eq!((words.key.as_str(), words.get("seconds")), ("azworkspace-vm-err-rate", Some("30")));
}

#[test]
fn the_token_is_in_the_authorization_header_and_nowhere_else() {
    let stub = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Post, "/v2/account/keys") => reply(201, &json!({ "ssh_key": { "id": 512_189 } })),
        (Method::Post, "/v2/droplets") => reply(202, &json!({ "droplet": droplet("new", None) })),
        (Method::Delete, _) => reply(400, &json!({ "id": "bad_request", "message": format!("bad request {TOKEN}") })),
        _ => empty(404),
    });
    let digitalocean = client(&stub);
    let _ = digitalocean.create(&request());
    let words = digitalocean.delete("3164444", None).unwrap_err();
    for call in stub.calls() {
        assert_eq!(header_of(&call, "Authorization"), Some(format!("Bearer {TOKEN}").as_str()));
        assert!(!call.url.contains(TOKEN) && !String::from_utf8_lossy(&call.body).contains(TOKEN));
        assert!(!format!("{call:?}").contains(TOKEN));
    }
    assert!(!format!("{words:?}").contains(TOKEN));
}

#[test]
fn an_order_with_a_host_key_sends_the_cloud_config_as_it_is() {
    let stub = order_site(|| reply(202, &json!({ "droplet": droplet("new", None), "links": { "actions": [{ "id": 1, "rel": "create" }] } })));
    let provider = client(&stub);
    assert!(provider.takes_user_data());
    let request = CreateRequest { user_data: Some(Secret::new("#cloud-config\nssh_deletekeys: true\n")), ..request() };
    assert!(matches!(provider.create(&request), Created::Accepted { .. }));
    assert_eq!(body_of(&stub.calls()[1])["user_data"], json!("#cloud-config\nssh_deletekeys: true\n"));
}
