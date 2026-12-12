//! The DigitalOcean details of an order against the simulator: the stock read from the places
//! that list a size, the tag that makes a Droplet findable, the reverse name as a rename, and a
//! key that is in the account already. The questions every provider gets are in `vm_sim_test.rs`.

use azul_storage::transport::Method;
use azworkspace_core::vm::{
    digitalocean::APP_TAG,
    facts::{facts_of, MailFit},
    model::{ProviderId, Stock},
    order::{Orderer, VmJournal},
};

use crate::vm_sim::Dialect;
use crate::vm_sim::vm_sim_test::{accepted, key_line, order_one, ready, Bench, Up, NOW};

fn bench() -> Bench {
    Bench::new(Dialect::DigitalOcean)
}

#[test]
fn a_size_is_in_stock_where_the_region_lists_it_and_only_the_small_basic_sizes_are_offered() {
    let bench = bench();
    let offers = bench.provider().catalog().unwrap();
    let rows: Vec<(String, String, String, Stock)> = offers.iter().map(|o| (o.size.id.clone(), o.region.id.clone(), o.price.monthly.to_string(), o.stock)).collect();
    assert_eq!(
        rows,
        vec![
            ("s-1vcpu-1gb".to_string(), "ams3".to_string(), "6.00".to_string(), Stock::InStock),
            ("s-1vcpu-1gb".to_string(), "fra1".to_string(), "6.00".to_string(), Stock::InStock),
            ("s-1vcpu-1gb".to_string(), "nyc3".to_string(), "6.00".to_string(), Stock::InStock),
            ("s-2vcpu-2gb".to_string(), "ams3".to_string(), "18.00".to_string(), Stock::OutOfStock),
            ("s-2vcpu-2gb".to_string(), "fra1".to_string(), "18.00".to_string(), Stock::InStock),
        ],
        "the 512 MB size is too small"
    );
}

#[test]
fn the_droplet_has_the_tag_of_the_app_and_is_found_by_it_and_by_the_whole_name() {
    let bench = bench();
    let (seq, receipt) = order_one(&bench);
    let _ = seq;
    assert_eq!(bench.sim.servers()[0].tags, vec![APP_TAG.to_string()]);
    let provider = bench.provider();
    let found = provider.find(&receipt.name).unwrap().expect("found by tag and name");
    assert_eq!(found.id, receipt.server_id);
    assert!(provider.find("azlin-nothere").unwrap().is_none());
    // a Droplet of the user without the tag is never in the list the app reads, whatever its name
    let foreign = bench.sim.add_foreign_server("azlin-111111");
    assert!(!foreign.is_empty());
    assert!(provider.find("azlin-111111").unwrap().is_none());
}

#[test]
fn the_reverse_name_is_a_rename_of_the_droplet_and_the_provider_panel_says_so() {
    let bench = bench();
    let (seq, _) = order_one(&bench);
    let provider = bench.provider();
    let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
    let journal = VmJournal::new(&bench.store);
    let id = journal.intent(seq).unwrap().server_id.unwrap();
    orderer.set_reverse(seq, "mail.example.org", &journal).unwrap();
    assert_eq!(bench.sim.count(Method::Post, &format!("/v2/droplets/{id}/actions")), 1);
    let server = &bench.sim.servers()[0];
    assert_eq!((server.name.as_str(), server.rdns.as_deref()), ("mail.example.org", Some("mail.example.org")));
}

#[test]
fn a_key_that_is_in_the_account_already_is_used_and_kept() {
    let bench = bench();
    let key = key_line();
    let old = bench.sim.add_key("my-laptop", &key);
    let provider = bench.provider();
    let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
    let journal = VmJournal::new(&bench.store);
    let seq = accepted(orderer.place(bench.confirmed(&bench.offer()), &key, &journal, NOW));
    let _ = ready(orderer.follow(seq, &journal, &bench.pace, &Up, None));
    assert_eq!(bench.sim.keys().len(), 1);
    assert_eq!(bench.sim.servers()[0].key_ids, vec![old]);
}

#[test]
fn this_provider_cannot_send_mail_at_all_and_the_picker_says_so_before_the_order() {
    assert_eq!(facts_of(ProviderId::DigitalOcean).mail_fit(), MailFit::Cannot);
}
