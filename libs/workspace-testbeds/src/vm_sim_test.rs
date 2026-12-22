//! The app's server-ordering code against the four provider simulators, one after the other and
//! with the same questions: the catalog, the token, a whole order, a lost answer, the quota, the
//! stock, the rate limit, slow provisioning, the reverse name, the delete, and a crash that is
//! resumed from the journal file. Nothing here talks to a real provider. The only thing that
//! "bills" is the ledger of the simulator, and the rule that every test proves is the same: one
//! confirmed order makes at most one server.
//!
//! What a simulator proves is that the app's code does the right thing against the documented
//! behaviour of the provider. It does not prove how the provider really behaves: the README lists
//! where the simulators were written from documentation and where they had to guess.
//!
//! The dialect-specific details are in `vm_hetzner_tests.rs`, `vm_vultr_tests.rs`,
//! `vm_digitalocean_tests.rs` and `vm_linode_tests.rs`. The helpers here are shared with them.

use std::sync::Arc;

use azul_storage::{
    testing::TempDir,
    transport::{Method, Transport},
};
use azworkspace_core::{
    limits::Limits,
    registrar::{FileJournal, MemoryJournal, Money},
    ssh_keys,
    stalwart_plan::Secret,
    stalwart_ssh::Reach,
    timing::CountingPace,
    vm::{
        digitalocean::DigitalOcean,
        hetzner::Hetzner,
        linode::Linode,
        model::{ImageWish, Offer, ProviderId, RdnsState, TokenState},
        order::{Cap, Confirmed, ConfirmedDelete, DeleteOrder, Deletion, Followed, Looked, Order, OrderSettings, Orderer, Placed, VmJournal, VmReceipt, VmState},
        picker::{pick, Badge, Wish},
        provider::{Created, VmProvider},
        vultr::Vultr,
    },
};

use crate::{
    faults::{FlakyNet, Lose},
    net::VirtualNet,
    vm_sim::{Dialect, Trouble, VmSim, TOKEN},
};

pub(crate) const NOW: i64 = 1_796_000_000;

/// The provider of a dialect.
pub(crate) fn provider_id(dialect: Dialect) -> ProviderId {
    match dialect {
        Dialect::Hetzner => ProviderId::Hetzner,
        Dialect::Vultr => ProviderId::Vultr,
        Dialect::DigitalOcean => ProviderId::DigitalOcean,
        Dialect::Linode => ProviderId::Linode,
    }
}

/// The place and the size the tests order: the cheapest that is in stock.
pub(crate) fn default_choice(dialect: Dialect) -> (&'static str, &'static str, &'static str) {
    match dialect {
        Dialect::Hetzner => ("fsn1", "cx23", "3.79"),
        Dialect::Vultr => ("ams", "vc2-1c-1gb", "5.00"),
        Dialect::DigitalOcean => ("fra1", "s-1vcpu-1gb", "6.00"),
        Dialect::Linode => ("de-fra-2", "g6-nanode-1", "5.00"),
    }
}

/// The client of a dialect, with the token it is given.
pub(crate) fn provider_with<'a>(dialect: Dialect, net: &'a dyn Transport, token: &str) -> Box<dyn VmProvider + 'a> {
    let secret = Secret::new(token);
    let limits = Limits::default();
    match dialect {
        Dialect::Hetzner => Box::new(Hetzner::production(net, secret, limits)),
        Dialect::Vultr => Box::new(Vultr::production(net, secret, limits)),
        Dialect::DigitalOcean => Box::new(DigitalOcean::production(net, secret, limits)),
        Dialect::Linode => Box::new(Linode::production(net, secret, limits)),
    }
}

/// A public key line the app accepts.
pub(crate) fn key_line() -> String {
    ssh_keys::generate("azlin-test").unwrap().public_line
}

/// The SSH port answers.
pub(crate) struct Up;

impl Reach for Up {
    fn can_connect(&self, _host: &str, _port: u16) -> bool {
        true
    }
}

/// Everything one test needs: a network with the simulator at the real host name, a journal in
/// memory, the caps, and a clock that only counts.
pub(crate) struct Bench {
    pub dialect: Dialect,
    pub net: VirtualNet,
    pub sim: VmSim,
    pub store: MemoryJournal,
    pub settings: OrderSettings,
    pub pace: CountingPace,
}

impl Bench {
    pub(crate) fn new(dialect: Dialect) -> Bench {
        let net = VirtualNet::new();
        let sim = VmSim::new(dialect);
        net.add(dialect.host(), Arc::new(sim.clone()));
        Bench { dialect, net, sim, store: MemoryJournal::new(), settings: OrderSettings::default(), pace: CountingPace::at(NOW) }
    }

    /// The client of the provider with the right token.
    pub(crate) fn provider(&self) -> Box<dyn VmProvider + '_> {
        provider_with(self.dialect, &self.net, TOKEN)
    }

    /// The offer of the default choice, as the catalog lists it.
    pub(crate) fn offer(&self) -> Offer {
        let (place, size, _) = default_choice(self.dialect);
        self.offer_at(place, size)
    }

    pub(crate) fn offer_at(&self, place: &str, size: &str) -> Offer {
        let all = self.provider().catalog().unwrap();
        all.into_iter().find(|o| o.region.id == place && o.size.id == size).unwrap_or_else(|| panic!("{:?}: no offer {size} at {place}", self.dialect))
    }

    /// The user pressed the button of the confirmation screen.
    pub(crate) fn confirmed(&self, offer: &Offer) -> Confirmed {
        let order = Order::from_offer(offer, ImageWish::Debian12, &self.settings).unwrap();
        Confirmed::press(&order, &order.shown()).unwrap()
    }

    /// The path of the call that reads one server.
    pub(crate) fn server_path(&self, id: &str) -> String {
        format!("{}/{id}", self.dialect.create_path())
    }
}

pub(crate) fn accepted(placed: Placed) -> u64 {
    match placed {
        Placed::Accepted(seq) => seq,
        other => panic!("not accepted: {other:?}"),
    }
}

pub(crate) fn ready(followed: Followed) -> (VmReceipt, bool) {
    match followed {
        Followed::Ready { receipt, ssh_up } => (*receipt, ssh_up),
        other => panic!("not ready: {other:?}"),
    }
}

/// A whole order, the way the app does it, with the default choice: place and follow.
pub(crate) fn order_one(bench: &Bench) -> (u64, VmReceipt) {
    let provider = bench.provider();
    let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
    let journal = VmJournal::new(&bench.store);
    let seq = accepted(orderer.place(bench.confirmed(&bench.offer()), &key_line(), &journal, NOW));
    let (receipt, _) = ready(orderer.follow(seq, &journal, &bench.pace, &Up, None));
    (seq, receipt)
}

#[test]
fn every_catalog_lists_only_sizes_for_a_mail_server_in_the_currency_of_the_account_cheapest_first() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        let offers = bench.provider().catalog().unwrap();
        assert!(offers.len() >= 4, "{dialect:?}: {offers:?}");
        for offer in &offers {
            assert_eq!(offer.provider, provider_id(dialect));
            assert_eq!(offer.price.currency, dialect.currency(), "{dialect:?}");
            assert!(offer.size.fits_mail(), "{dialect:?}: {:?}", offer.size);
        }
        let prices: Vec<Money> = offers.iter().map(|o| o.price.monthly).collect();
        assert!(prices.windows(2).all(|w| w[0] <= w[1]), "{dialect:?}: {prices:?}");
        // the default choice is in the list at the price the simulator sells it for
        let (_, _, price) = default_choice(dialect);
        assert_eq!(bench.offer().price.monthly, Money::parse(price).unwrap(), "{dialect:?}");
    }
}

#[test]
fn a_wrong_token_is_told_and_the_right_one_works() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        assert_eq!(bench.provider().verify_token().unwrap(), TokenState::Works, "{dialect:?}");
        let wrong = provider_with(dialect, &bench.net, "a-token-of-another-account-0000000000");
        let words = wrong.verify_token().unwrap_err();
        assert_eq!(words.key, "azworkspace-vm-err-token", "{dialect:?}");
        let words = wrong.catalog().unwrap_err();
        assert_eq!(words.key, "azworkspace-vm-err-token", "{dialect:?}");
        // nothing was made by the calls of a wrong token
        assert_eq!(bench.sim.servers_made(), 0);
    }
}

#[test]
fn a_token_that_may_only_read_cannot_order_and_nothing_is_billed() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        bench.sim.add_read_only_token("read-only-token-0123456789abcdef");
        let reader = provider_with(dialect, &bench.net, "read-only-token-0123456789abcdef");
        // Hetzner and DigitalOcean tell it at once; Vultr and Linode have no way to tell before an order
        let expected = match dialect {
            Dialect::Hetzner | Dialect::DigitalOcean => TokenState::ReadOnly,
            Dialect::Vultr | Dialect::Linode => TokenState::Works,
        };
        assert_eq!(reader.verify_token().unwrap(), expected, "{dialect:?}");
        let orderer = Orderer::new(reader.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        let Placed::Failed(words) = orderer.place(bench.confirmed(&bench.offer()), &key_line(), &journal, NOW) else { panic!("{dialect:?}: a reader must not order") };
        assert_eq!(words.key, "azworkspace-vm-err-permission", "{dialect:?}");
        assert_eq!(bench.sim.servers_made(), 0, "{dialect:?}");
        assert_eq!(journal.read().unwrap().intents[0].state, VmState::Failed);
    }
}

#[test]
fn a_whole_order_makes_one_server_at_the_price_that_was_shown_and_a_receipt() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        bench.sim.slow_provisioning(3);
        let offer = bench.offer();
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        let key = key_line();
        let seq = accepted(orderer.place(bench.confirmed(&offer), &key, &journal, NOW));
        // right after the order the server exists and is billed, and is not up yet
        assert_eq!(bench.sim.servers_made(), 1, "{dialect:?}");
        let (receipt, ssh_up) = ready(orderer.follow(seq, &journal, &bench.pace, &Up, None));
        assert!(ssh_up);
        // the poll waited for the server: three polls said "being made", five seconds each
        assert_eq!(bench.pace.slept(), 15, "{dialect:?}");

        let ledger = bench.sim.ledger();
        assert_eq!(ledger.len(), 1, "{dialect:?}");
        let charge = &ledger[0];
        assert_eq!(Money::parse(&charge.monthly).unwrap(), offer.price.monthly, "{dialect:?}: the bill is the price that was shown");
        assert_eq!(charge.currency, offer.price.currency);
        assert_eq!((charge.place.as_str(), charge.size.as_str()), (offer.region.id.as_str(), offer.size.id.as_str()));
        assert!(!charge.ended);

        let servers = bench.sim.servers();
        assert_eq!(servers.len(), 1);
        let server = &servers[0];
        assert!(server.name.starts_with("azlin-") && server.name.len() == "azlin-".len() + 6, "{dialect:?}: {}", server.name);
        assert!(!server.password_asked, "{dialect:?}: the app never asks for a password");
        assert_eq!(server.image, "debian-12");
        // the receipt says what was made and where
        assert_eq!(receipt.provider, provider_id(dialect));
        assert_eq!((receipt.name.as_str(), receipt.ipv4.as_str()), (server.name.as_str(), server.ipv4.as_str()));
        assert_eq!((receipt.monthly, receipt.currency.as_str()), (offer.price.monthly, offer.price.currency.as_str()));
        // and the journal agrees: one order, ready, with the address
        let file = journal.read().unwrap();
        assert_eq!(file.intents.len(), 1);
        assert_eq!((file.intents[0].state, file.intents[0].ipv4.as_deref()), (VmState::Ready, Some(server.ipv4.as_str())));
        assert_eq!(file.committed(dialect.currency()), offer.price.monthly);
    }
}

#[test]
fn a_second_press_while_an_order_is_open_makes_no_second_server() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        let offer = bench.offer();
        let _ = accepted(orderer.place(bench.confirmed(&offer), &key_line(), &journal, NOW));
        let Placed::Refused(words) = orderer.place(bench.confirmed(&offer), &key_line(), &journal, NOW + 1) else { panic!("{dialect:?}: a second order while the first is open") };
        assert_eq!(words.key, "azworkspace-vm-order-open", "{dialect:?}");
        assert_eq!(bench.sim.servers_made(), 1, "{dialect:?}");
        assert_eq!(bench.sim.count(Method::Post, dialect.create_path()), 1, "{dialect:?}: one billed call");
    }
}

#[test]
fn the_cap_of_the_user_is_kept_before_any_call_that_bills() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        let offer = bench.offer();
        let low = OrderSettings { caps: vec![Cap { currency: dialect.currency().to_string(), per_server: Money::parse("1.00").unwrap(), total: Money::from_units(100) }] };
        // the screen does not even offer the order
        assert_eq!(Order::from_offer(&offer, ImageWish::Debian12, &low).unwrap_err().key, "azworkspace-vm-over-cap", "{dialect:?}");
        // and an order made under a higher cap is refused by an engine with a lower one: the cap is read again at the call
        let order = Order::from_offer(&offer, ImageWish::Debian12, &bench.settings).unwrap();
        let confirmed = Confirmed::press(&order, &order.shown()).unwrap();
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), low);
        let journal = VmJournal::new(&bench.store);
        let Placed::Refused(words) = orderer.place(confirmed, &key_line(), &journal, NOW) else { panic!("{dialect:?}: refused") };
        assert_eq!(words.key, "azworkspace-vm-over-cap", "{dialect:?}");
        assert!(bench.sim.calls().iter().all(|(method, _)| *method == Method::Get), "{dialect:?}: only reads were sent");
        assert_eq!(bench.sim.servers_made(), 0);
        assert!(journal.read().unwrap().intents.is_empty());
    }
}

#[test]
fn a_lost_answer_after_the_work_is_found_again_by_its_name_and_never_ordered_twice() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        // the provider makes the server and then answers with a failure of its own
        bench.sim.fail_after_work(Method::Post, dialect.create_path(), 1, 503);
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        let offer = bench.offer();
        let Placed::Unknown(words) = orderer.place(bench.confirmed(&offer), &key_line(), &journal, NOW) else { panic!("{dialect:?}: unknown") };
        assert_eq!(words.key, "azworkspace-vm-err-server", "{dialect:?}");
        assert_eq!(bench.sim.servers_made(), 1, "{dialect:?}: the server exists");
        // the app does not order again, whatever the user presses
        let Placed::Refused(refused) = orderer.place(bench.confirmed(&offer), &key_line(), &journal, NOW + 5) else { panic!("{dialect:?}: refused") };
        assert_eq!(refused.key, "azworkspace-vm-order-open");
        // it looks: the server is there, the order goes on as if the answer had come
        let looked = orderer.recover(&journal);
        assert_eq!(looked.len(), 1);
        let Looked::Found(view) = &looked[0].1 else { panic!("{dialect:?}: found: {:?}", looked[0].1) };
        assert!(view.name.starts_with("azlin-"));
        let seq = looked[0].0.seq;
        let (receipt, _) = ready(orderer.follow(seq, &journal, &bench.pace, &Up, None));
        assert_eq!(receipt.name, view.name);
        assert_eq!(bench.sim.servers_made(), 1, "{dialect:?}: one order, one server");
        assert_eq!(bench.sim.count(Method::Post, dialect.create_path()), 1);
    }
}

#[test]
fn a_failure_before_the_work_leaves_nothing_billed_and_the_user_decides_what_comes_next() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        bench.sim.reject_next(Method::Post, dialect.create_path(), 1, 500, &serde_json::json!({}));
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        let offer = bench.offer();
        let Placed::Unknown(_) = orderer.place(bench.confirmed(&offer), &key_line(), &journal, NOW) else { panic!("{dialect:?}: a 500 may have worked, so it is unknown") };
        assert_eq!(bench.sim.servers_made(), 0);
        // the looking finds nothing and says so: it does not say "it did not happen"
        let looked = orderer.recover(&journal);
        let Looked::DoNotKnow(words) = &looked[0].1 else { panic!("{dialect:?}: do not know") };
        assert_eq!(words.key, "azworkspace-vm-unknown");
        // only the user closes it, after looking at the account
        let seq = looked[0].0.seq;
        assert!(journal.dismiss(seq).unwrap());
        let seq = accepted(orderer.place(bench.confirmed(&offer), &key_line(), &journal, NOW + 60));
        let _ = ready(orderer.follow(seq, &journal, &bench.pace, &Up, None));
        assert_eq!(bench.sim.servers_made(), 1, "{dialect:?}");
    }
}

#[test]
fn a_call_that_is_lost_on_the_network_is_never_sent_again_and_a_crash_resumes_from_the_file() {
    for dialect in Dialect::all() {
        for (lose, made) in [(Lose::After, 1usize), (Lose::Before, 0usize)] {
            let bench = Bench::new(dialect);
            let flaky = FlakyNet::new(&bench.net);
            flaky.lose(Method::Post, dialect.create_path(), lose, 1);
            let dir = TempDir::new("vm-sim-crash");
            let path = dir.path().join("vm").join("journal.json");
            let offer = bench.offer();
            {
                let provider = provider_with(dialect, &flaky, TOKEN);
                let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
                let store = FileJournal::new(&path);
                let journal = VmJournal::new(&store);
                let Placed::Unknown(words) = orderer.place(bench.confirmed(&offer), &key_line(), &journal, NOW) else { panic!("{dialect:?} {lose:?}: unknown") };
                assert_eq!(words.key, "azworkspace-vm-unreachable", "{dialect:?} {lose:?}");
                // the app is closed here: everything is dropped
            }
            assert_eq!(bench.sim.servers_made(), made, "{dialect:?} {lose:?}");
            assert_eq!(flaky.lost().len(), 1);

            // the next start: a new journal over the same file, a new client
            let provider = provider_with(dialect, &bench.net, TOKEN);
            let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
            let store = FileJournal::new(&path);
            let journal = VmJournal::new(&store);
            assert_eq!(journal.read().unwrap().intents[0].state, VmState::Unknown, "{dialect:?} {lose:?}");
            let looked = orderer.recover(&journal);
            match (lose, &looked[0].1) {
                (Lose::After, Looked::Found(_)) => {
                    let (receipt, _) = ready(orderer.follow(looked[0].0.seq, &journal, &bench.pace, &Up, None));
                    assert_eq!(receipt.provider, provider_id(dialect));
                }
                (Lose::Before, Looked::DoNotKnow(_)) => {}
                (_, other) => panic!("{dialect:?} {lose:?}: {other:?}"),
            }
            assert_eq!(bench.sim.servers_made(), made, "{dialect:?} {lose:?}: the resume ordered nothing");
            assert_eq!(bench.sim.count(Method::Post, dialect.create_path()), made, "{dialect:?} {lose:?}");
        }
    }
}

#[test]
fn a_quota_and_a_size_that_is_gone_are_told_in_the_words_of_the_app_and_bill_nothing() {
    for dialect in Dialect::all() {
        for (trouble, key) in [(Trouble::Quota, "azworkspace-vm-err-quota"), (Trouble::Unavailable, "azworkspace-vm-err-unavailable"), (Trouble::DuplicateName, "azworkspace-vm-err-duplicate"), (Trouble::Invalid("size is wrong".to_string()), "azworkspace-vm-err-invalid")] {
            let bench = Bench::new(dialect);
            bench.sim.reject_next_with(Method::Post, dialect.create_path(), 1, trouble.clone());
            let provider = bench.provider();
            let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
            let journal = VmJournal::new(&bench.store);
            let Placed::Failed(words) = orderer.place(bench.confirmed(&bench.offer()), &key_line(), &journal, NOW) else { panic!("{dialect:?} {trouble:?}: failed") };
            assert_eq!(words.key, key, "{dialect:?} {trouble:?}");
            assert_eq!(bench.sim.servers_made(), 0);
            assert_eq!(journal.read().unwrap().intents[0].state, VmState::Failed);
            // a refusal frees the next order: the same offer can be ordered again, with a new confirmation
            let seq = accepted(orderer.place(bench.confirmed(&bench.offer()), &key_line(), &journal, NOW + 60));
            let _ = ready(orderer.follow(seq, &journal, &bench.pace, &Up, None));
            assert_eq!(bench.sim.servers_made(), 1);
            // and a key that was registered for the refused order is not left behind
            if dialect != Dialect::Linode {
                assert_eq!(bench.sim.keys().len(), 1, "{dialect:?} {trouble:?}: only the key of the server that exists");
            }
        }
    }
}

#[test]
fn the_account_limit_of_servers_is_a_refusal_of_the_provider_and_is_told_so() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        bench.sim.limit_servers(1);
        let _ = order_one(&bench);
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        let Placed::Failed(words) = orderer.place(bench.confirmed(&bench.offer()), &key_line(), &journal, NOW + 100) else { panic!("{dialect:?}: quota") };
        assert_eq!(words.key, "azworkspace-vm-err-quota", "{dialect:?}");
        assert_eq!(bench.sim.servers_made(), 1, "{dialect:?}");
    }
}

#[test]
fn stock_that_ran_out_after_the_user_looked_is_told_before_anything_is_sent() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        let (place, size, _) = default_choice(dialect);
        let offer = bench.offer();
        let confirmed = bench.confirmed(&offer);
        bench.sim.set_stock(size, place, false);
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        match (dialect, orderer.place(confirmed, &key_line(), &journal, NOW)) {
            // Hetzner and DigitalOcean list the stock: the order is turned back before the call
            (Dialect::Hetzner | Dialect::DigitalOcean, Placed::NotAvailable(words)) => assert_eq!(words.key, "azworkspace-vm-order-out-of-stock", "{dialect:?}"),
            // Vultr stops listing the plan at the place
            (Dialect::Vultr, Placed::NotAvailable(words)) => assert_eq!(words.key, "azworkspace-vm-order-gone"),
            // Linode has no stock list: the order is sent and the provider says no
            (Dialect::Linode, Placed::Failed(words)) => assert_eq!(words.key, "azworkspace-vm-err-unavailable"),
            (_, other) => panic!("{dialect:?}: {other:?}"),
        }
        assert_eq!(bench.sim.servers_made(), 0, "{dialect:?}");
        assert!(journal.read().unwrap().intents.iter().all(|i| !i.state.open()), "{dialect:?}: no order stays open");
    }
}

#[test]
fn a_price_that_changed_after_the_user_looked_asks_again_and_bills_nothing() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        let (_, size, _) = default_choice(dialect);
        let offer = bench.offer();
        let confirmed = bench.confirmed(&offer);
        bench.sim.reprice(size, "9.99");
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        let Placed::PriceChanged(fresh) = orderer.place(confirmed, &key_line(), &journal, NOW) else { panic!("{dialect:?}: price changed") };
        assert_eq!(fresh.price.monthly, Money::parse("9.99").unwrap());
        assert_eq!(bench.sim.servers_made(), 0);
        assert!(journal.read().unwrap().intents.is_empty(), "{dialect:?}: nothing was written for an order that was not sent");
    }
}

#[test]
fn a_rate_limit_is_told_with_the_seconds_to_wait_and_the_next_call_goes_through() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        bench.sim.rate_limit_next(1, 42);
        let provider = bench.provider();
        let words = provider.catalog().unwrap_err();
        assert_eq!(words.key, "azworkspace-vm-err-rate", "{dialect:?}");
        assert_eq!(words.get("seconds"), Some("42"), "{dialect:?}");
        assert!(provider.catalog().is_ok());
        // a 429 on the billed call is a refusal that did not bill: the order may be tried again by the user
        bench.sim.reject_next(Method::Post, dialect.create_path(), 1, 429, &serde_json::json!({ "error": { "code": "rate_limit_exceeded", "message": "slow down" }, "errors": [{ "reason": "Too many requests" }], "id": "too_many_requests", "message": "slow down" }));
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        let Placed::Failed(words) = orderer.place(bench.confirmed(&bench.offer()), &key_line(), &journal, NOW) else { panic!("{dialect:?}: rate") };
        assert_eq!(words.key, "azworkspace-vm-err-rate", "{dialect:?}");
        assert_eq!(bench.sim.servers_made(), 0);
    }
}

#[test]
fn a_server_that_is_slow_to_come_up_times_out_after_fifteen_minutes_and_is_picked_up_again() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        bench.sim.slow_provisioning(200);
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        let seq = accepted(orderer.place(bench.confirmed(&bench.offer()), &key_line(), &journal, NOW));
        let Followed::TimedOut(words) = orderer.follow(seq, &journal, &bench.pace, &Up, None) else { panic!("{dialect:?}: timed out") };
        assert_eq!(words.key, "azworkspace-vm-poll-timeout", "{dialect:?}");
        assert_eq!(bench.pace.slept(), 900, "{dialect:?}");
        assert!(journal.intent(seq).unwrap().state.open(), "the order stays open: it may still come up");
        // the next start looks again and the server is up by now
        let (receipt, _) = ready(orderer.follow(seq, &journal, &bench.pace, &Up, None));
        assert_eq!(receipt.provider, provider_id(dialect));
        assert_eq!(bench.sim.servers_made(), 1, "{dialect:?}: waiting never orders");
    }
}

#[test]
fn the_reverse_name_is_set_where_the_api_allows_and_the_answer_says_what_is_left() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        let (seq, _) = order_one(&bench);
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        let first = orderer.set_reverse(seq, "mail.example.org", &journal).unwrap();
        match dialect {
            // Linode wants the address record of the name first
            Dialect::Linode => {
                assert_eq!(first, RdnsState::NeedsForwardRecord);
                assert_eq!(bench.sim.servers()[0].rdns, None);
                bench.sim.add_forward_record("mail.example.org");
                assert_eq!(orderer.set_reverse(seq, "mail.example.org", &journal).unwrap(), RdnsState::Set("mail.example.org".to_string()));
            }
            _ => assert_eq!(first, RdnsState::Set("mail.example.org".to_string()), "{dialect:?}"),
        }
        assert_eq!(bench.sim.servers()[0].rdns.as_deref(), Some("mail.example.org"), "{dialect:?}");
        assert_eq!(journal.intent(seq).unwrap().rdns, RdnsState::Set("mail.example.org".to_string()));
    }
}

#[test]
fn a_ready_server_sets_the_reverse_name_by_itself_when_the_mail_name_is_known() {
    for dialect in [Dialect::Hetzner, Dialect::Vultr, Dialect::DigitalOcean] {
        let bench = Bench::new(dialect);
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        let seq = accepted(orderer.place(bench.confirmed(&bench.offer()), &key_line(), &journal, NOW));
        let _ = ready(orderer.follow(seq, &journal, &bench.pace, &Up, Some("mail.example.org")));
        assert_eq!(bench.sim.servers()[0].rdns.as_deref(), Some("mail.example.org"), "{dialect:?}");
        assert_eq!(journal.intent(seq).unwrap().rdns, RdnsState::Set("mail.example.org".to_string()), "{dialect:?}");
    }
}

#[test]
fn a_delete_needs_its_own_confirmation_ends_the_bill_and_takes_back_the_key_of_the_app() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        let (seq, _) = order_one(&bench);
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        let delete = DeleteOrder::from_intent(&journal.intent(seq).unwrap()).unwrap();
        // a confirmation of another screen is not a confirmation
        let mut wrong = delete.shown();
        wrong.name = "azlin-000000".to_string();
        assert_eq!(ConfirmedDelete::press(&delete, &wrong).unwrap_err().key, "azworkspace-vm-end-mismatch");
        assert_eq!(bench.sim.servers().len(), 1);
        let confirmed = ConfirmedDelete::press(&delete, &delete.shown()).unwrap();
        assert_eq!(orderer.delete(confirmed, &journal), Deletion::Deleted, "{dialect:?}");
        assert!(bench.sim.servers().is_empty(), "{dialect:?}");
        let ledger = bench.sim.ledger();
        assert!(ledger.len() == 1 && ledger[0].ended, "{dialect:?}: the bill ended");
        assert_eq!(journal.intent(seq).unwrap().state, VmState::Deleted);
        assert_eq!(journal.read().unwrap().committed(dialect.currency()), Money::from_units(0));
        assert!(bench.sim.keys().is_empty(), "{dialect:?}: the key the app registered is gone");
        // a second delete of the same order has no server to ask for
        assert_eq!(DeleteOrder::from_intent(&journal.intent(seq).unwrap()).unwrap_err().key, "azworkspace-vm-delete-no-server");
    }
}

#[test]
fn a_server_the_app_did_not_make_cannot_be_deleted_by_the_app() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        let foreign = bench.sim.add_foreign_server("the-users-own-server");
        assert!(!foreign.is_empty(), "{dialect:?}");
        let (seq, _) = order_one(&bench);
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        // a delete from the journal of another run does not know this order: nothing is sent
        let other_store = MemoryJournal::new();
        let other = VmJournal::new(&other_store);
        let intent = VmJournal::new(&bench.store).intent(seq).unwrap();
        let delete = DeleteOrder::from_intent(&intent).unwrap();
        let confirmed = ConfirmedDelete::press(&delete, &delete.shown()).unwrap();
        assert!(matches!(orderer.delete(confirmed, &other), Deletion::Refused(_)), "{dialect:?}");
        assert_eq!(bench.sim.servers().len(), 2, "{dialect:?}");
        assert_eq!(bench.sim.count(Method::Delete, &bench.server_path(&foreign)), 0);
        assert_eq!(bench.sim.count(Method::Delete, &bench.server_path(&intent.server_id.clone().unwrap())), 0);
    }
}

/// A token of another project does not know the server either, and that one still costs money. So "not there" closes nothing by itself: the person looks
/// at the provider's page and says that it is gone. Then it is out of the list and off the bill.
#[test]
fn a_server_that_is_gone_already_is_closed_when_the_person_says_so() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        let (seq, _) = order_one(&bench);
        let provider = bench.provider();
        let orderer = Orderer::new(provider.as_ref(), bench.settings.clone());
        let journal = VmJournal::new(&bench.store);
        let intent = journal.intent(seq).unwrap();
        // the user deleted it in the provider's panel
        let id = intent.server_id.clone().unwrap();
        provider.delete(&id, None).unwrap();
        let delete = DeleteOrder::from_intent(&intent).unwrap();
        let confirmed = ConfirmedDelete::press(&delete, &delete.shown()).unwrap();
        let answer = orderer.delete(confirmed, &journal);
        assert!(matches!(&answer, Deletion::NotKnown(words) if words.key == "azworkspace-vm-end-not-known"), "{dialect:?} {answer:?}");
        assert_eq!(journal.intent(seq).unwrap().state, intent.state, "{dialect:?}");
        assert!(journal.gone(seq).unwrap());
        assert_eq!(journal.intent(seq).unwrap().state, VmState::Deleted);
        assert_eq!(journal.read().unwrap().committed(dialect.currency()), Money::from_units(0), "{dialect:?}");
    }
}

#[test]
fn the_rows_of_the_picker_come_from_the_real_catalog_with_the_facts_before_the_order() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        let offers = bench.provider().catalog().unwrap();
        let picked = pick(&offers, &Wish::default());
        assert_eq!(picked.rows.len(), offers.len().min(azworkspace_core::vm::picker::MAX_ROWS), "{dialect:?}");
        for row in &picked.rows {
            assert_eq!(row.facts.provider, provider_id(dialect));
            assert_eq!(row.badges.contains(&Badge::NoMail), dialect == Dialect::DigitalOcean, "{dialect:?}: only DigitalOcean cannot send mail at all");
            // the price on the row is the provider's own, not the rough euro value used for the sort
            assert_eq!(row.offer.price.currency, dialect.currency());
        }
        // the user sees the stock the provider showed: Hetzner lists it, Linode does not
        let out = picked.rows.iter().filter(|r| r.badges.contains(&Badge::OutOfStock)).count();
        match dialect {
            Dialect::Hetzner | Dialect::DigitalOcean => assert_eq!(out, 1, "{dialect:?}"),
            Dialect::Vultr | Dialect::Linode => assert_eq!(out, 0, "{dialect:?}"),
        }
    }
}

#[test]
fn what_the_app_sends_never_holds_a_password_and_the_token_only_travels_in_the_header() {
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        let _ = order_one(&bench);
        for seen in bench.net.seen() {
            assert!(!seen.path.contains(TOKEN), "{dialect:?}: the token is in a path");
            assert_ne!(seen.status, 401, "{dialect:?}: every call carried the token");
        }
        assert!(bench.sim.servers().iter().all(|s| !s.password_asked), "{dialect:?}");
    }
}

#[test]
fn a_created_answer_is_what_the_provider_says_and_is_not_trusted_for_more() {
    // the provider's answer to a create is read as a server; one with no address yet is "being made"
    for dialect in Dialect::all() {
        let bench = Bench::new(dialect);
        let provider = bench.provider();
        let request = azworkspace_core::vm::model::CreateRequest {
            name: "azlin-abc123".to_string(),
            region: default_choice(dialect).0.to_string(),
            size: default_choice(dialect).1.to_string(),
            image: ImageWish::Debian12,
            ssh_public_key: key_line(),
            user_data: None,
        };
        let Created::Accepted { server, .. } = provider.create(&request) else { panic!("{dialect:?}: accepted") };
        assert_eq!(server.name, "azlin-abc123");
        assert!(!server.is_ready(), "{dialect:?}: a server that was just ordered is not up");
    }
}
