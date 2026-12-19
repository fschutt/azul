//! The Vultr details of an order against the simulator: the plans that are listed only where they
//! can be had, the system found by its name, the address that is 0.0.0.0 until the instance is
//! active, and the reverse name. The questions every provider gets are in `vm_sim_test.rs`.

use azul_storage::transport::Method;
use azworkspace_core::vm::{
    model::{CreateRequest, ImageWish, ServerState, Stock},
    provider::Created,
};

use crate::vm_sim::Dialect;
use crate::vm_sim::vm_sim_test::{key_line, order_one, Bench};

fn bench() -> Bench {
    Bench::new(Dialect::Vultr)
}

fn request() -> CreateRequest {
    CreateRequest { name: "azlin-abc123".to_string(), region: "ams".to_string(), size: "vc2-1c-1gb".to_string(), image: ImageWish::Debian12, ssh_public_key: key_line(), user_data: None }
}

#[test]
fn a_plan_is_offered_where_the_provider_lists_it_and_the_stock_is_not_told() {
    let bench = bench();
    let offers = bench.provider().catalog().unwrap();
    let rows: Vec<(String, String, String)> = offers.iter().map(|o| (o.size.id.clone(), o.region.id.clone(), o.price.monthly.to_string())).collect();
    assert_eq!(
        rows,
        vec![
            ("vc2-1c-1gb".to_string(), "ams".to_string(), "5.00".to_string()),
            ("vc2-1c-1gb".to_string(), "ewr".to_string(), "5.00".to_string()),
            ("vc2-1c-1gb".to_string(), "fra".to_string(), "5.00".to_string()),
            ("vc2-1c-2gb".to_string(), "ams".to_string(), "10.00".to_string()),
            ("vc2-1c-2gb".to_string(), "ewr".to_string(), "10.00".to_string()),
        ],
        "the 2 GB plan is not listed in Frankfurt, which is how Vultr says it is not there, and the half gigabyte plan is too small"
    );
    assert!(offers.iter().all(|o| o.stock == Stock::Unknown && o.price.currency == "USD"));
    assert_eq!((offers[1].region.city.as_str(), offers[1].region.country.as_str()), ("New Jersey", "US"));
}

#[test]
fn the_system_is_found_by_its_name_and_the_32_bit_one_is_not_taken() {
    let bench = bench();
    let (_, _) = order_one(&bench);
    assert!(bench.sim.count(Method::Get, "/v2/os") >= 1);
    assert_eq!(bench.sim.servers()[0].image, "debian-12", "the 64 bit Debian 12, not the 32 bit one");
}

#[test]
fn the_address_is_zero_until_the_instance_is_active_and_then_it_is_the_real_one() {
    let bench = bench();
    bench.sim.slow_provisioning(2);
    let provider = bench.provider();
    let Created::Accepted { server, key_id } = provider.create(&request()) else { panic!("accepted") };
    assert_eq!(server.state, ServerState::Creating);
    assert_eq!(server.ipv4, None, "0.0.0.0 is not an address");
    assert!(key_id.is_some(), "the key the app made is remembered for the delete");
    for _ in 0..2 {
        let view = provider.view(&server.id).unwrap().unwrap();
        assert_eq!((view.state, view.ipv4), (ServerState::Creating, None));
    }
    let view = provider.view(&server.id).unwrap().unwrap();
    assert_eq!(view.state, ServerState::Running);
    assert_eq!(view.ipv4.map(|a| a.to_string()), Some(bench.sim.servers()[0].ipv4.clone()));
}

#[test]
fn the_reverse_name_is_a_call_on_the_address_of_the_instance() {
    let bench = bench();
    let (seq, _) = order_one(&bench);
    let provider = bench.provider();
    let orderer = azworkspace_core::vm::order::Orderer::new(provider.as_ref(), bench.settings.clone());
    let journal = azworkspace_core::vm::order::VmJournal::new(&bench.store);
    let id = journal.intent(seq).unwrap().server_id.unwrap();
    orderer.set_reverse(seq, "mail.example.org", &journal).unwrap();
    assert_eq!(bench.sim.count(Method::Post, &format!("/v2/instances/{id}/ipv4/reverse")), 1);
}

#[test]
fn a_plan_that_is_gone_at_the_call_is_a_refusal_in_the_words_of_the_app() {
    let bench = bench();
    bench.sim.set_stock("vc2-1c-1gb", "ams", false);
    let Created::Refused(words) = bench.provider().create(&request()) else { panic!("refused") };
    assert_eq!(words.key, "azworkspace-vm-err-unavailable");
    assert_eq!(bench.sim.servers_made(), 0);
    assert!(bench.sim.keys().is_empty(), "the key made for this order is taken back");
}
