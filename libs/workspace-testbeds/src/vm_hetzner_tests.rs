//! The Hetzner Cloud details of an order against the simulator: net prices in euro, the stock the
//! provider lists, the key that is registered first, a key that is in the project already, the
//! reverse name as an action, and the documented 412 of a size that is gone. The questions every
//! provider gets are in `vm_sim_test.rs`.

use azul_storage::transport::Method;
use azworkspace_core::vm::{
    model::{CreateRequest, ImageWish, Stock, Tax},
    order::{ConfirmedDelete, DeleteOrder, Deletion, Orderer, VmJournal},
    provider::Created,
};

use crate::vm_sim::Dialect;
use crate::vm_sim::vm_sim_test::{accepted, key_line, ready, Bench, Up, NOW};

fn bench() -> Bench {
    Bench::new(Dialect::Hetzner)
}

#[test]
fn the_catalog_has_the_net_monthly_price_in_euro_for_each_place_and_the_stock_the_provider_lists() {
    let bench = bench();
    let offers = bench.provider().catalog().unwrap();
    let rows: Vec<(String, String, String, Stock)> = offers.iter().map(|o| (o.size.id.clone(), o.region.id.clone(), o.price.monthly.to_string(), o.stock)).collect();
    assert_eq!(
        rows,
        vec![
            ("cx23".to_string(), "fsn1".to_string(), "3.79".to_string(), Stock::InStock),
            ("cx23".to_string(), "hel1".to_string(), "3.79".to_string(), Stock::OutOfStock),
            ("cpx12".to_string(), "fsn1".to_string(), "5.49".to_string(), Stock::InStock),
            ("cpx12".to_string(), "hel1".to_string(), "5.49".to_string(), Stock::InStock),
        ],
        "the half gigabyte size and the 192 GB size are not offered"
    );
    assert!(offers.iter().all(|o| o.price.tax == Tax::Excluded && o.price.currency == "EUR" && o.ipv4_included));
    assert_eq!((offers[0].region.city.as_str(), offers[0].region.country.as_str()), ("Falkenstein", "DE"));
}

#[test]
fn the_key_is_registered_first_and_the_server_is_made_once_with_that_key() {
    let bench = bench();
    let provider = bench.provider();
    let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
    let journal = VmJournal::new(&bench.store);
    let key = key_line();
    let seq = accepted(orderer.place(bench.confirmed(&bench.offer()), &key, &journal, NOW));
    let _ = ready(orderer.follow(seq, &journal, &bench.pace, &Up, None));
    let calls = bench.sim.calls();
    let at = |method: Method, path: &str| calls.iter().position(|(m, p)| *m == method && p == path).unwrap_or_else(|| panic!("no {method:?} {path}"));
    assert!(at(Method::Post, "/v1/ssh_keys") < at(Method::Post, "/v1/servers"), "the key comes before the server");
    assert_eq!(bench.sim.count(Method::Post, "/v1/servers"), 1);
    let keys = bench.sim.keys();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].public_key, key);
    assert_eq!(bench.sim.servers()[0].key_ids, vec![keys[0].id.clone()]);
    // the key has the name of the server: the user finds both in the panel
    assert_eq!(keys[0].name, bench.sim.servers()[0].name);
}

#[test]
fn a_key_that_is_in_the_project_already_is_used_and_is_still_there_after_the_delete() {
    let bench = bench();
    let key = key_line();
    let old = bench.sim.add_key("my-laptop", &key);
    let provider = bench.provider();
    let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
    let journal = VmJournal::new(&bench.store);
    let seq = accepted(orderer.place(bench.confirmed(&bench.offer()), &key, &journal, NOW));
    let _ = ready(orderer.follow(seq, &journal, &bench.pace, &Up, None));
    assert_eq!(bench.sim.keys().len(), 1, "the project has the one key it had");
    assert_eq!(bench.sim.servers()[0].key_ids, vec![old.clone()]);
    let delete = DeleteOrder::from_intent(&journal.intent(seq).unwrap()).unwrap();
    assert_eq!(orderer.delete(ConfirmedDelete::press(&delete, &delete.shown()).unwrap(), &journal), Deletion::Deleted);
    assert_eq!(bench.sim.keys().len(), 1, "a key the user made is never deleted by the app");
    assert_eq!(bench.sim.keys()[0].id, old);
}

#[test]
fn the_reverse_name_is_one_action_on_the_server() {
    let bench = bench();
    let (seq, _) = crate::vm_sim::vm_sim_test::order_one(&bench);
    let provider = bench.provider();
    let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
    let journal = VmJournal::new(&bench.store);
    let id = journal.intent(seq).unwrap().server_id.unwrap();
    orderer.set_reverse(seq, "mail.example.org", &journal).unwrap();
    assert_eq!(bench.sim.count(Method::Post, &format!("/v1/servers/{id}/actions/change_dns_ptr")), 1);
}

#[test]
fn a_size_that_is_gone_at_the_call_is_the_documented_412_with_its_code() {
    let bench = bench();
    bench.sim.set_stock("cx23", "fsn1", false);
    let request = CreateRequest { name: "azlin-abc123".to_string(), region: "fsn1".to_string(), size: "cx23".to_string(), image: ImageWish::Debian12, ssh_public_key: key_line(), user_data: None };
    let Created::Refused(words) = bench.provider().create(&request) else { panic!("refused") };
    assert_eq!(words.key, "azworkspace-vm-err-unavailable");
    assert_eq!((words.get("status"), words.get("code")), (Some("412"), Some("resource_unavailable")));
    assert_eq!(bench.sim.servers_made(), 0);
    assert!(bench.sim.keys().is_empty(), "the key made for this order is taken back");
}
