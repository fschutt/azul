//! The Linode details of an order against the simulator: no stock list, the disk given in
//! megabytes, the key sent inside the one call that makes the Linode, the search by a header, and
//! the reverse name that needs the address record first. The questions every provider gets are in
//! `vm_sim_test.rs`.

use azul_storage::transport::Method;
use azworkspace_core::vm::model::{Stock, Tax};

use crate::vm_sim::Dialect;
use crate::vm_sim::vm_sim_test::{order_one, Bench};

fn bench() -> Bench {
    Bench::new(Dialect::Linode)
}

#[test]
fn the_disk_in_megabytes_is_read_as_gigabytes_and_no_stock_is_claimed() {
    let bench = bench();
    let offers = bench.provider().catalog().unwrap();
    assert_eq!(offers.len(), 6);
    assert!(offers.iter().all(|o| o.stock == Stock::Unknown && o.price.tax == Tax::Excluded && o.price.currency == "USD"));
    let nanode = offers.iter().find(|o| o.size.id == "g6-nanode-1").unwrap();
    assert_eq!((nanode.size.memory_mb, nanode.size.disk_gb, nanode.price.monthly.to_string()), (1024, 25, "5.00".to_string()));
    let first = &offers[0];
    assert_eq!((first.region.id.as_str(), first.region.city.as_str(), first.region.country.as_str()), ("de-fra-2", "Frankfurt", "DE"));
}

#[test]
fn the_key_travels_inside_the_one_call_that_makes_the_linode_and_there_is_no_key_list() {
    let bench = bench();
    let (_, receipt) = order_one(&bench);
    let calls = bench.sim.calls();
    assert!(calls.iter().all(|(_, path)| !path.contains("key")), "no call for a key: {calls:?}");
    assert_eq!(bench.sim.count(Method::Post, "/v4/linode/instances"), 1);
    assert!(bench.sim.keys().is_empty());
    let servers = bench.sim.servers();
    assert_eq!(servers[0].key_ids.len(), 1);
    assert!(servers[0].key_ids[0].starts_with("ssh-ed25519 "), "the line of the public key");
    assert_eq!(receipt.name, servers[0].name);
}

#[test]
fn a_linode_is_found_by_its_label_with_a_filter_header_and_not_by_a_guess() {
    let bench = bench();
    let (_, receipt) = order_one(&bench);
    let provider = bench.provider();
    assert_eq!(provider.find(&receipt.name).unwrap().map(|s| s.id), Some(receipt.server_id.clone()));
    assert!(provider.find("azlin-nothere").unwrap().is_none());
    // a Linode of the user with another label is not mistaken for it
    let _ = bench.sim.add_foreign_server("azlin-111111");
    assert_eq!(provider.find(&receipt.name).unwrap().map(|s| s.id), Some(receipt.server_id));
}
