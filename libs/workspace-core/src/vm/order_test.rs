//! The order engine against a scripted provider that counts every call: the confirmation, the
//! caps, the journal, the one create call that is never repeated, the crash and the resume, the
//! waiting, the reverse name and the delete. The providers' own JSON is tested in their files and
//! against their simulators in `azlin-workspace-testbeds`.

use std::{collections::VecDeque, net::Ipv4Addr, sync::Mutex};

use super::*;
use crate::{
    registrar::MemoryJournal,
    ssh_keys,
    timing::CountingPace,
    vm::model::{Arch, Deleted, Price, Rdns, Region, SizeInfo, TokenState},
    words::Outcome,
};

const NOW: i64 = 1_796_000_000;

fn region() -> Region {
    Region { id: "fsn1".to_string(), city: "Falkenstein".to_string(), country: "DE".to_string() }
}

fn size() -> SizeInfo {
    SizeInfo { id: "cx22".to_string(), cpus: 2, memory_mb: 4096, disk_gb: 40, arch: Arch::X86 }
}

fn offer(price: &str, currency: &str) -> Offer {
    Offer {
        provider: ProviderId::Hetzner,
        region: region(),
        size: size(),
        price: Price { monthly: Money::parse(price).unwrap(), currency: currency.to_string(), hourly: None, tax: Tax::Excluded },
        stock: Stock::InStock,
        ipv4_included: true,
    }
}

fn running(id: &str, name: &str) -> ServerView {
    ServerView { id: id.to_string(), name: name.to_string(), state: ServerState::Running, ipv4: Some(Ipv4Addr::new(203, 0, 113, 10)), ipv6: None }
}

fn creating(id: &str, name: &str) -> ServerView {
    ServerView { id: id.to_string(), name: name.to_string(), state: ServerState::Creating, ipv4: None, ipv6: None }
}

enum Script {
    Accept,
    Refuse(Words),
    Lose,
}

struct FakeState {
    offers: Vec<Offer>,
    script: Script,
    creates: Vec<CreateRequest>,
    /// What `view` answers, one per call; the last one stays.
    views: VecDeque<Option<ServerView>>,
    found: Option<ServerView>,
    rdns: Result<Rdns, Words>,
    rdns_calls: Vec<(String, String)>,
    deletes: Vec<(String, Option<String>)>,
    delete_answer: Result<Deleted, Words>,
    catalog_calls: u32,
    view_error: bool,
}

struct Fake {
    state: Mutex<FakeState>,
}

impl Fake {
    fn new() -> Fake {
        Fake {
            state: Mutex::new(FakeState {
                offers: vec![offer("3.79", "EUR")],
                script: Script::Accept,
                creates: Vec::new(),
                views: VecDeque::new(),
                found: None,
                rdns: Ok(Rdns::Set),
                rdns_calls: Vec::new(),
                deletes: Vec::new(),
                delete_answer: Ok(Deleted::Done),
                catalog_calls: 0,
                view_error: false,
            }),
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut FakeState) -> T) -> T {
        f(&mut self.state.lock().unwrap())
    }

    fn creates(&self) -> Vec<CreateRequest> {
        self.with(|s| s.creates.clone())
    }
}

impl VmProvider for Fake {
    fn id(&self) -> ProviderId {
        ProviderId::Hetzner
    }

    fn verify_token(&self) -> Outcome<TokenState> {
        Ok(TokenState::Works)
    }

    fn catalog(&self) -> Outcome<Vec<Offer>> {
        self.with(|s| {
            s.catalog_calls += 1;
            Ok(s.offers.clone())
        })
    }

    fn takes_user_data(&self) -> bool {
        true
    }

    fn create(&self, request: &CreateRequest) -> Created {
        self.with(|s| {
            s.creates.push(request.clone());
            match &s.script {
                Script::Accept => Created::Accepted { server: creating("77", &request.name), key_id: Some("key-9".to_string()) },
                Script::Refuse(words) => Created::Refused(words.clone()),
                Script::Lose => Created::Unknown(Words::new("azworkspace-vm-unreachable")),
            }
        })
    }

    fn view(&self, id: &str) -> Outcome<Option<ServerView>> {
        self.with(|s| {
            if s.view_error {
                return Err(Words::new("azworkspace-vm-unreachable"));
            }
            let next = if s.views.len() > 1 { s.views.pop_front().unwrap() } else { s.views.front().cloned().unwrap_or_else(|| Some(running(id, "azlin-x"))) };
            Ok(next)
        })
    }

    fn find(&self, _name: &str) -> Outcome<Option<ServerView>> {
        self.with(|s| Ok(s.found.clone()))
    }

    fn set_rdns(&self, server: &ServerView, name: &str) -> Outcome<Rdns> {
        self.with(|s| {
            s.rdns_calls.push((server.id.clone(), name.to_string()));
            s.rdns.clone()
        })
    }

    fn delete(&self, id: &str, key_id: Option<&str>) -> Outcome<Deleted> {
        self.with(|s| {
            s.deletes.push((id.to_string(), key_id.map(str::to_string)));
            s.delete_answer.clone()
        })
    }
}

struct Port(bool, Mutex<u64>);

impl Reach for Port {
    fn can_connect(&self, _host: &str, _port: u16) -> bool {
        *self.1.lock().unwrap() += 1;
        self.0
    }
}

fn key() -> String {
    ssh_keys::generate("azlin-test").unwrap().public_line
}

fn confirmed(fake: &Fake, price: &str) -> Confirmed {
    let settings = OrderSettings::default();
    let order = Order::from_offer(&offer(price, "EUR"), ImageWish::Debian12, &settings).unwrap();
    let _ = fake;
    Confirmed::press(&order, &order.shown()).unwrap()
}

#[test]
fn what_the_screen_showed_is_what_confirms_and_nothing_else_does() {
    let order = Order::from_offer(&offer("3.79", "EUR"), ImageWish::Debian12, &OrderSettings::default()).unwrap();
    let shown = order.shown();
    assert_eq!(shown.provider, "Hetzner Cloud");
    assert_eq!(shown.place, "Falkenstein (DE)");
    assert_eq!(shown.size, "2 CPU, 4 GB RAM, 40 GB disk");
    assert_eq!((shown.price.as_str(), shown.currency.as_str(), shown.system.as_str()), ("3.79", "EUR", "Debian 12"));
    assert!(Confirmed::press(&order, &shown).is_ok());
    let edits: [fn(&mut Shown); 6] = [
        |s| s.price = "3.78".to_string(),
        |s| s.currency = "USD".to_string(),
        |s| s.place = "Nuremberg (DE)".to_string(),
        |s| s.provider = "Vultr".to_string(),
        |s| s.size = "1 CPU, 1 GB RAM, 25 GB disk".to_string(),
        |s| s.system = "Ubuntu 24.04".to_string(),
    ];
    for edit in edits {
        let mut changed = shown.clone();
        edit(&mut changed);
        let refused = Confirmed::press(&order, &changed).unwrap_err();
        assert_eq!(refused.key, "azworkspace-vm-confirm-mismatch");
    }
}

#[test]
fn the_confirmation_sentence_names_the_price_and_says_tax_is_added_when_it_is() {
    let order = Order::from_offer(&offer("3.79", "EUR"), ImageWish::Debian12, &OrderSettings::default()).unwrap();
    let words = order.confirm_words();
    assert_eq!(words.key, "azworkspace-vm-confirm-tax");
    assert_eq!(words.get("price"), Some("3.79"));
    assert_eq!(words.get("currency"), Some("EUR"));
    assert_eq!(words.get("provider"), Some("Hetzner Cloud"));
    let mut included = offer("3.79", "EUR");
    included.price.tax = Tax::Included;
    let order = Order::from_offer(&included, ImageWish::Debian12, &OrderSettings::default()).unwrap();
    assert_eq!(order.confirm_words().key, "azworkspace-vm-confirm");
    assert_eq!(order.button_words().get("price"), Some("3.79"));
}

#[test]
fn an_offer_with_no_stock_or_no_price_or_over_a_cap_is_no_order() {
    let settings = OrderSettings::default();
    let mut none = offer("3.79", "EUR");
    none.stock = Stock::OutOfStock;
    assert_eq!(Order::from_offer(&none, ImageWish::Debian12, &settings).unwrap_err().key, "azworkspace-vm-order-out-of-stock");
    assert_eq!(Order::from_offer(&offer("0", "EUR"), ImageWish::Debian12, &settings).unwrap_err().key, "azworkspace-vm-order-no-price");
    assert_eq!(Order::from_offer(&offer("25.01", "EUR"), ImageWish::Debian12, &settings).unwrap_err().key, "azworkspace-vm-over-cap");
    assert!(Order::from_offer(&offer("25.00", "EUR"), ImageWish::Debian12, &settings).is_ok());
    assert_eq!(Order::from_offer(&offer("5", "CHF"), ImageWish::Debian12, &settings).unwrap_err().key, "azworkspace-vm-cap-none");
}

#[test]
fn an_order_makes_one_server_with_the_key_and_no_password_and_saves_the_receipt() {
    let fake = Fake::new();
    fake.with(|s| s.views = VecDeque::from([Some(creating("77", "azlin-x")), Some(creating("77", "azlin-x")), Some(running("77", "azlin-x"))]));
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let pair_key = key();
    let Placed::Accepted(seq) = orderer.place(confirmed(&fake, "3.79"), &pair_key, &journal, NOW) else { panic!("expected an accepted order") };
    let creates = fake.creates();
    assert_eq!(creates.len(), 1);
    assert_eq!(creates[0].ssh_public_key, pair_key.trim());
    assert!(creates[0].name.starts_with("azlin-") && creates[0].name.len() == 12, "{}", creates[0].name);
    assert_eq!((creates[0].region.as_str(), creates[0].size.as_str(), creates[0].image), ("fsn1", "cx22", ImageWish::Debian12));
    let pace = CountingPace::at(NOW);
    let up = Port(true, Mutex::new(0));
    let Followed::Ready { receipt, ssh_up } = orderer.follow(seq, &journal, &pace, &up, Some("mail.example.org")) else { panic!("expected a ready server") };
    assert!(ssh_up);
    assert_eq!((receipt.server_id.as_str(), receipt.ipv4.as_str(), receipt.currency.as_str()), ("77", "203.0.113.10", "EUR"));
    assert_eq!(receipt.monthly.to_string(), "3.79");
    assert_eq!(pace.slept(), 10, "two polls that said creating, five seconds each");
    let file = journal.read().unwrap();
    assert_eq!(file.receipts.len(), 1);
    assert_eq!(file.intents[0].state, VmState::Ready);
    assert_eq!(file.intents[0].key_id.as_deref(), Some("key-9"));
    assert_eq!(file.intents[0].rdns, RdnsState::Set("mail.example.org".to_string()));
    assert_eq!(fake.with(|s| s.rdns_calls.clone()), vec![("77".to_string(), "mail.example.org".to_string())]);
}

#[test]
fn a_double_click_makes_one_server() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let (first, second) = (confirmed(&fake, "3.79"), confirmed(&fake, "3.79"));
    let key = key();
    assert!(matches!(orderer.place(first, &key, &journal, NOW), Placed::Accepted(_)));
    let Placed::Refused(words) = orderer.place(second, &key, &journal, NOW + 1) else { panic!("the second click must be refused") };
    assert_eq!(words.key, "azworkspace-vm-order-open");
    assert_eq!(fake.creates().len(), 1);
}

#[test]
fn a_lost_answer_is_never_sent_again_and_the_server_is_found_by_its_name() {
    let fake = Fake::new();
    fake.with(|s| s.script = Script::Lose);
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let key = key();
    let Placed::Unknown(_) = orderer.place(confirmed(&fake, "3.79"), &key, &journal, NOW) else { panic!("the answer was lost") };
    let name = fake.creates()[0].name.clone();
    // a new click does not make a second server while the first is not known
    assert!(matches!(orderer.place(confirmed(&fake, "3.79"), &key, &journal, NOW + 5), Placed::Refused(_)));
    assert_eq!(fake.creates().len(), 1);
    // the provider had made it after all
    fake.with(|s| s.found = Some(creating("88", &name)));
    let looked = orderer.recover(&journal);
    assert_eq!(looked.len(), 1);
    assert!(matches!(&looked[0].1, Looked::Found(view) if view.id == "88"));
    assert_eq!(journal.read().unwrap().intents[0].state, VmState::Pending);
    fake.with(|s| s.views = VecDeque::from([Some(running("88", &name))]));
    let pace = CountingPace::at(NOW);
    assert!(matches!(orderer.follow(1, &journal, &pace, &Port(true, Mutex::new(0)), None), Followed::Ready { .. }));
    assert_eq!(fake.creates().len(), 1, "no call was made again at any step");
}

#[test]
fn a_lost_answer_with_no_server_stays_open_until_the_user_looked_and_said_so() {
    let fake = Fake::new();
    fake.with(|s| s.script = Script::Lose);
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let key = key();
    assert!(matches!(orderer.place(confirmed(&fake, "3.79"), &key, &journal, NOW), Placed::Unknown(_)));
    let looked = orderer.recover(&journal);
    assert!(matches!(&looked[0].1, Looked::DoNotKnow(words) if words.key == "azworkspace-vm-unknown"));
    assert!(matches!(orderer.place(confirmed(&fake, "3.79"), &key, &journal, NOW + 9), Placed::Refused(_)));
    assert_eq!(fake.creates().len(), 1);
    assert!(journal.dismiss(1).unwrap());
    fake.with(|s| s.script = Script::Accept);
    assert!(matches!(orderer.place(confirmed(&fake, "3.79"), &key, &journal, NOW + 20), Placed::Accepted(2)));
    assert_eq!(fake.creates().len(), 2);
}

#[test]
fn a_crash_between_the_intent_and_the_answer_is_resumed_from_the_journal() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    // the app died after it wrote the intent: the state is `Sent`, no id is known
    let mut file = VmJournalFile::new();
    file.intents.push(VmIntent {
        seq: 1,
        provider: ProviderId::Hetzner,
        name: "azlin-a1b2c3".to_string(),
        region: "fsn1".to_string(),
        size: "cx22".to_string(),
        image: ImageWish::Debian12,
        price: Money::parse("3.79").unwrap(),
        currency: "EUR".to_string(),
        at: NOW,
        state: VmState::Sent,
        server_id: None,
        key_id: None,
        ipv4: None,
        ipv6: None,
        rdns: RdnsState::Open,
        host_key: None,
        delete_lost: false,
    });
    store.put(&serde_json::to_vec(&file).unwrap());
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    // a new order is refused while the old one is open
    assert!(matches!(orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW + 60), Placed::Refused(w) if w.key == "azworkspace-vm-order-open"));
    fake.with(|s| s.found = Some(running("55", "azlin-a1b2c3")));
    let looked = orderer.recover(&journal);
    assert!(matches!(&looked[0].1, Looked::Found(_)));
    let pace = CountingPace::at(NOW + 60);
    let Followed::Ready { receipt, .. } = orderer.follow(1, &journal, &pace, &Port(true, Mutex::new(0)), None) else { panic!("expected a ready server") };
    assert_eq!(receipt.server_id, "55");
    assert!(fake.creates().is_empty(), "resuming never orders again");
}

#[test]
fn a_journal_that_cannot_be_saved_or_read_makes_no_call() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    store.refuse_next_saves(1);
    let Placed::Refused(words) = orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW) else { panic!("refused") };
    assert_eq!(words.key, "azworkspace-vm-journal-write");
    store.put(b"{ this is not a journal");
    let Placed::Refused(words) = orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW) else { panic!("refused") };
    assert_eq!(words.key, "azworkspace-vm-journal-unreadable");
    assert!(fake.creates().is_empty());
}

#[test]
fn a_journal_of_another_kind_or_a_newer_version_is_not_taken_for_empty() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let mut file = VmJournalFile::new();
    file.header.fmt_ver = 9;
    store.put(&serde_json::to_vec(&file).unwrap());
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    assert!(matches!(orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW), Placed::Refused(_)));
    assert!(fake.creates().is_empty());
}

#[test]
fn a_changed_price_or_no_stock_or_a_vanished_offer_orders_nothing() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    fake.with(|s| s.offers = vec![offer("4.49", "EUR")]);
    let Placed::PriceChanged(fresh) = orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW) else { panic!("price changed") };
    assert_eq!(fresh.price.monthly.to_string(), "4.49");
    let mut out = offer("3.79", "EUR");
    out.stock = Stock::OutOfStock;
    fake.with(|s| s.offers = vec![out]);
    assert!(matches!(orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW), Placed::NotAvailable(w) if w.key == "azworkspace-vm-order-out-of-stock"));
    fake.with(|s| s.offers = Vec::new());
    assert!(matches!(orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW), Placed::NotAvailable(w) if w.key == "azworkspace-vm-order-gone"));
    assert!(fake.creates().is_empty());
    assert!(journal.read().unwrap().intents.is_empty(), "nothing was written for an order that was not sent");
}

#[test]
fn a_currency_change_is_a_price_change_too() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    fake.with(|s| s.offers = vec![offer("3.79", "USD")]);
    assert!(matches!(orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW), Placed::PriceChanged(_)));
    assert!(fake.creates().is_empty());
}

#[test]
fn the_cap_for_all_servers_counts_what_is_already_running_and_what_is_open() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let mut settings = OrderSettings::default();
    settings.caps[0].per_server = Money::from_units(25);
    settings.caps[0].total = Money::from_units(30);
    let orderer = Orderer::new(&fake, settings.clone());
    let key = key();
    // a first server of 20 EUR is running
    fake.with(|s| s.offers = vec![offer("20", "EUR")]);
    let order = Order::from_offer(&offer("20", "EUR"), ImageWish::Debian12, &settings).unwrap();
    let Placed::Accepted(seq) = orderer.place(Confirmed::press(&order, &order.shown()).unwrap(), &key, &journal, NOW) else { panic!("accepted") };
    let pace = CountingPace::at(NOW);
    assert!(matches!(orderer.follow(seq, &journal, &pace, &Port(true, Mutex::new(0)), None), Followed::Ready { .. }));
    assert_eq!(journal.read().unwrap().committed("EUR").to_string(), "20.00");
    // a second one of 12 EUR would make 32 over the cap of 30
    fake.with(|s| s.offers = vec![offer("12", "EUR")]);
    let order = Order::from_offer(&offer("12", "EUR"), ImageWish::Debian12, &settings).unwrap();
    let Placed::Refused(words) = orderer.place(Confirmed::press(&order, &order.shown()).unwrap(), &key, &journal, NOW + 100) else { panic!("over the total") };
    assert_eq!(words.key, "azworkspace-vm-over-total");
    assert_eq!(words.get("committed"), Some("20.00"));
    // one of 10 fits exactly
    fake.with(|s| s.offers = vec![offer("10", "EUR")]);
    let order = Order::from_offer(&offer("10", "EUR"), ImageWish::Debian12, &settings).unwrap();
    assert!(matches!(orderer.place(Confirmed::press(&order, &order.shown()).unwrap(), &key, &journal, NOW + 200), Placed::Accepted(2)));
    // the cap of the other currencies is not touched
    assert_eq!(journal.read().unwrap().committed("USD").to_string(), "0.00");
}

#[test]
fn a_refusal_of_the_provider_makes_the_order_failed_and_frees_the_next_one() {
    let fake = Fake::new();
    fake.with(|s| s.script = Script::Refuse(Words::new("azworkspace-vm-err-unavailable")));
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let key = key();
    let Placed::Failed(words) = orderer.place(confirmed(&fake, "3.79"), &key, &journal, NOW) else { panic!("failed") };
    assert_eq!(words.key, "azworkspace-vm-err-unavailable");
    assert_eq!(journal.read().unwrap().intents[0].state, VmState::Failed);
    assert_eq!(journal.read().unwrap().committed("EUR").to_string(), "0.00");
    fake.with(|s| s.script = Script::Accept);
    assert!(matches!(orderer.place(confirmed(&fake, "3.79"), &key, &journal, NOW + 30), Placed::Accepted(2)));
}

#[test]
fn a_key_that_is_no_key_or_has_two_lines_is_refused_before_anything_is_sent() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let two_lines = format!("{}\nssh-rsa AAAA", key());
    let too_long = "ssh-ed25519 AAAA".repeat(300);
    for bad in ["", "hunter2", "ssh-ed25519", "ssh-ed25519 !!!notbase64!!!", two_lines.as_str(), too_long.as_str()] {
        let Placed::Refused(words) = orderer.place(confirmed(&fake, "3.79"), bad, &journal, NOW) else { panic!("{bad:?} must be refused") };
        assert_eq!(words.key, "azworkspace-vm-key-bad");
    }
    assert!(fake.creates().is_empty());
}

#[test]
fn the_catalog_is_asked_again_before_every_order_and_only_there() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let _ = orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW);
    assert_eq!(fake.with(|s| s.catalog_calls), 1);
}

#[test]
fn waiting_stops_at_a_broken_server_and_a_server_that_is_gone() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let Placed::Accepted(seq) = orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW) else { panic!("accepted") };
    let broken = ServerView { state: ServerState::Broken("error".to_string()), ..creating("77", "azlin-x") };
    fake.with(|s| s.views = VecDeque::from([Some(broken)]));
    let pace = CountingPace::at(NOW);
    let Followed::NeedsYou(words) = orderer.follow(seq, &journal, &pace, &Port(true, Mutex::new(0)), None) else { panic!("needs the user") };
    assert_eq!(words.key, "azworkspace-vm-broken");
    assert_eq!(journal.read().unwrap().intents[0].state, VmState::Pending, "the order stays open: the server may bill");
    fake.with(|s| s.views = VecDeque::from([None]));
    assert!(matches!(orderer.follow(seq, &journal, &pace, &Port(true, Mutex::new(0)), None), Followed::Gone(_)));
}

#[test]
fn waiting_gives_up_after_fifteen_minutes_and_after_three_failed_asks() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let Placed::Accepted(seq) = orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW) else { panic!("accepted") };
    fake.with(|s| s.views = VecDeque::from([Some(creating("77", "azlin-x"))]));
    let pace = CountingPace::at(NOW);
    let Followed::TimedOut(words) = orderer.follow(seq, &journal, &pace, &Port(true, Mutex::new(0)), None) else { panic!("timed out") };
    assert_eq!(words.key, "azworkspace-vm-poll-timeout");
    assert_eq!(pace.slept(), POLL_FOR_SECS);
    assert_eq!(journal.read().unwrap().intents[0].state, VmState::Pending);
    fake.with(|s| s.view_error = true);
    let pace = CountingPace::at(NOW);
    assert!(matches!(orderer.follow(seq, &journal, &pace, &Port(true, Mutex::new(0)), None), Followed::Unreachable(_)));
}

#[test]
fn a_server_whose_ssh_port_is_slow_is_ready_after_four_minutes_with_ssh_not_up() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let Placed::Accepted(seq) = orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW) else { panic!("accepted") };
    let pace = CountingPace::at(NOW);
    let port = Port(false, Mutex::new(0));
    let Followed::Ready { ssh_up, .. } = orderer.follow(seq, &journal, &pace, &port, None) else { panic!("ready") };
    assert!(!ssh_up);
    assert_eq!(pace.slept(), SSH_WAIT_SECS);
    assert_eq!(*port.1.lock().unwrap(), SSH_WAIT_SECS / POLL_EVERY_SECS + 1);
}

#[test]
fn the_reverse_name_is_set_where_the_provider_allows_and_the_state_says_what_came_of_it() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let Placed::Accepted(seq) = orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW) else { panic!("accepted") };
    let pace = CountingPace::at(NOW);
    assert!(matches!(orderer.follow(seq, &journal, &pace, &Port(true, Mutex::new(0)), None), Followed::Ready { .. }));
    assert_eq!(journal.intent(seq).unwrap().rdns, RdnsState::Open, "no mail host was given: nothing was tried");
    fake.with(|s| s.rdns = Ok(Rdns::NeedsForwardRecord));
    assert_eq!(orderer.set_reverse(seq, "mail.example.org", &journal).unwrap(), RdnsState::NeedsForwardRecord);
    fake.with(|s| s.rdns = Ok(Rdns::NotByApi));
    assert_eq!(orderer.set_reverse(seq, "mail.example.org", &journal).unwrap(), RdnsState::Manual);
    fake.with(|s| s.rdns = Err(Words::new("azworkspace-vm-err-invalid").arg("message", "bad name")));
    assert!(matches!(orderer.set_reverse(seq, "mail.example.org", &journal).unwrap(), RdnsState::Refused(text) if text.contains("bad name")));
    fake.with(|s| s.rdns = Ok(Rdns::Set));
    assert_eq!(orderer.set_reverse(seq, "mail.example.org", &journal).unwrap(), RdnsState::Set("mail.example.org".to_string()));
    assert_eq!(journal.intent(seq).unwrap().rdns, RdnsState::Set("mail.example.org".to_string()));
}

fn running_server(fake: &Fake, store: &MemoryJournal) -> VmIntent {
    let journal = VmJournal::new(store);
    let orderer = Orderer::new(fake, OrderSettings::default());
    let Placed::Accepted(seq) = orderer.place(confirmed(fake, "3.79"), &key(), &journal, NOW) else { panic!("accepted") };
    let pace = CountingPace::at(NOW);
    assert!(matches!(orderer.follow(seq, &journal, &pace, &Port(true, Mutex::new(0)), None), Followed::Ready { .. }));
    journal.intent(seq).unwrap()
}

#[test]
fn a_delete_needs_its_own_confirmation_and_takes_the_key_with_it() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let intent = running_server(&fake, &store);
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let order = DeleteOrder::from_intent(&intent).unwrap();
    let shown = order.shown();
    assert_eq!((shown.provider.as_str(), shown.address.as_str()), ("Hetzner Cloud", "203.0.113.10"));
    assert_eq!(shown.name, intent.name);
    assert_eq!(order.confirm_words().key, "azworkspace-vm-delete-confirm");
    let mut wrong = shown.clone();
    wrong.address = "203.0.113.11".to_string();
    assert_eq!(ConfirmedDelete::press(&order, &wrong).unwrap_err().key, "azworkspace-vm-end-mismatch");
    assert!(fake.with(|s| s.deletes.is_empty()));
    let confirmed = ConfirmedDelete::press(&order, &shown).unwrap();
    assert_eq!(orderer.delete(confirmed, &journal), Deletion::Deleted);
    assert_eq!(fake.with(|s| s.deletes.clone()), vec![("77".to_string(), Some("key-9".to_string()))]);
    let after = journal.intent(intent.seq).unwrap();
    assert_eq!(after.state, VmState::Deleted);
    assert_eq!(journal.read().unwrap().committed("EUR").to_string(), "0.00", "a deleted server no longer counts against the cap");
    // a deleted server cannot be deleted again by a screen that still shows it
    assert!(DeleteOrder::from_intent(&after).is_err());
}

#[test]
fn a_server_that_is_not_in_the_journal_cannot_be_deleted_by_the_app() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let intent = running_server(&fake, &store);
    let other_store = MemoryJournal::new();
    let other_journal = VmJournal::new(&other_store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let order = DeleteOrder::from_intent(&intent).unwrap();
    let confirmed = ConfirmedDelete::press(&order, &order.shown()).unwrap();
    assert!(matches!(orderer.delete(confirmed, &other_journal), Deletion::Refused(w) if w.key == "azworkspace-vm-delete-not-ours"));
    assert!(fake.with(|s| s.deletes.is_empty()));
    // an intent made up by hand, with the id of a server of someone else, is no better
    let mut forged = intent.clone();
    forged.server_id = Some("1".to_string());
    let order = DeleteOrder::from_intent(&forged).unwrap();
    let confirmed = ConfirmedDelete::press(&order, &order.shown()).unwrap();
    let journal = VmJournal::new(&store);
    assert!(matches!(orderer.delete(confirmed, &journal), Deletion::Refused(_)));
    assert!(fake.with(|s| s.deletes.is_empty()));
}

#[test]
fn a_delete_that_fails_leaves_the_order_deleting_and_the_cost_counted() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let intent = running_server(&fake, &store);
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    fake.with(|s| s.delete_answer = Err(Words::new("azworkspace-vm-err-server")));
    let order = DeleteOrder::from_intent(&intent).unwrap();
    let confirmed = ConfirmedDelete::press(&order, &order.shown()).unwrap();
    assert!(matches!(orderer.delete(confirmed, &journal), Deletion::Failed(_)));
    assert_eq!(journal.intent(intent.seq).unwrap().state, VmState::Deleting);
    assert_eq!(journal.read().unwrap().committed("EUR").to_string(), "3.79");
    // the user may try again: it is its own confirmation, and the server already gone is done
    fake.with(|s| s.delete_answer = Ok(Deleted::AlreadyGone));
    let again = DeleteOrder::from_intent(&journal.intent(intent.seq).unwrap()).unwrap();
    let confirmed = ConfirmedDelete::press(&again, &again.shown()).unwrap();
    assert_eq!(orderer.delete(confirmed, &journal), Deletion::Deleted);
}

#[test]
fn an_order_with_no_server_has_nothing_to_delete() {
    let intent = VmIntent {
        seq: 1,
        provider: ProviderId::Hetzner,
        name: "azlin-aaaaaa".to_string(),
        region: "fsn1".to_string(),
        size: "cx22".to_string(),
        image: ImageWish::Debian12,
        price: Money::from_units(4),
        currency: "EUR".to_string(),
        at: NOW,
        state: VmState::Unknown,
        server_id: None,
        key_id: None,
        ipv4: None,
        ipv6: None,
        rdns: RdnsState::Open,
        host_key: None,
        delete_lost: false,
    };
    assert_eq!(DeleteOrder::from_intent(&intent).unwrap_err().key, "azworkspace-vm-delete-no-server");
}

#[test]
fn the_settings_are_cut_to_their_range_and_the_changes_are_told() {
    let settings = OrderSettings {
        caps: vec![
            Cap { currency: "eur".to_string(), per_server: Money::from_units(0), total: Money::from_units(5) },
            Cap { currency: "EUR".to_string(), per_server: Money::from_units(10), total: Money::from_units(10) },
            Cap { currency: "usd".to_string(), per_server: Money::from_units(5000), total: Money::from_units(9000) },
            Cap { currency: "US".to_string(), per_server: Money::from_units(5), total: Money::from_units(5) },
        ],
    };
    let (clamped, said) = settings.clamped();
    assert_eq!(clamped.caps.len(), 2, "the second EUR line and the line of two letters are dropped");
    assert_eq!(clamped.caps[0].currency, "EUR");
    assert_eq!(clamped.caps[0].per_server.to_string(), "1.00");
    assert_eq!(clamped.caps[0].total.to_string(), "5.00");
    assert_eq!(clamped.caps[1].per_server.to_string(), MAX_CAP_UNITS.to_string() + ".00");
    assert!(said.iter().any(|w| w.key == "azworkspace-vm-cap-currency-bad"));
    assert!(said.iter().any(|w| w.key == "azworkspace-vm-cap-changed"));
    let many = OrderSettings { caps: (0..20u8).map(|i| Cap { currency: format!("A{}{}", (b'A' + i) as char, 'A'), per_server: Money::from_units(5), total: Money::from_units(5) }).collect() };
    let (clamped, said) = many.clamped();
    assert_eq!(clamped.caps.len(), MAX_CAPS);
    assert!(said.iter().any(|w| w.key == "azworkspace-vm-cap-too-many"));
}

#[test]
fn the_journal_keeps_its_size_and_never_drops_an_order_that_may_cost_money() {
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let mut file = VmJournalFile::new();
    for seq in 1..=(MAX_JOURNAL_ORDERS as u64 + 20) {
        file.intents.push(VmIntent {
            seq,
            provider: ProviderId::Hetzner,
            name: format!("azlin-{seq:06x}"),
            region: "fsn1".to_string(),
            size: "cx22".to_string(),
            image: ImageWish::Debian12,
            price: Money::from_units(4),
            currency: "EUR".to_string(),
            at: NOW,
            state: if seq == 1 { VmState::Ready } else { VmState::Failed },
            server_id: Some(seq.to_string()),
            key_id: None,
            ipv4: None,
            ipv6: None,
            rdns: RdnsState::Open,
            host_key: None,
            delete_lost: false,
        });
    }
    store.put(&serde_json::to_vec(&file).unwrap());
    let fake = Fake::new();
    let orderer = Orderer::new(&fake, OrderSettings::default());
    let _ = orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW);
    let after = journal.read().unwrap();
    assert!(after.intents.len() <= MAX_JOURNAL_ORDERS + 1);
    assert!(after.intents.iter().any(|i| i.seq == 1 && i.state == VmState::Ready), "the running server stays");
}

#[test]
fn the_order_carries_its_host_key_and_the_journal_keeps_only_the_public_half() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let journal = VmJournal::new(&store);
    let orderer = Orderer::new(&fake, OrderSettings::default());
    assert!(matches!(orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW), Placed::Accepted(1)));
    let sent = fake.creates();
    let data = sent[0].user_data.as_ref().expect("the order carries user data").expose().to_string();
    assert!(data.starts_with("#cloud-config\n") && data.contains("BEGIN OPENSSH PRIVATE KEY"));
    let public = journal.intent(1).unwrap().host_key.expect("the journal keeps the public line");
    assert!(public.starts_with("ssh-ed25519 ") && data.ends_with(&format!("ed25519_public: {public}\n")));
    // the journal, its file and the request as a log shows it hold no private key
    let file = String::from_utf8(store.load().unwrap().unwrap()).unwrap();
    assert!(file.contains(&public) && !file.contains("PRIVATE") && !file.contains("cloud-config"));
    assert!(!format!("{:?}", sent[0]).contains("PRIVATE"));
}

/// Ends the server of `seq` as the person sees it in the journal now.
fn end(fake: &Fake, journal: &VmJournal<'_>, seq: u64) -> Deletion {
    let order = DeleteOrder::from_intent(&journal.intent(seq).unwrap()).unwrap();
    Orderer::new(fake, OrderSettings::default()).delete(ConfirmedDelete::press(&order, &order.shown()).unwrap(), journal)
}

#[test]
fn a_server_that_the_token_does_not_know_is_not_taken_for_ended() {
    let fake = Fake::new();
    let store = MemoryJournal::new();
    let intent = running_server(&fake, &store);
    let journal = VmJournal::new(&store);
    // the token of another project: the provider answers as if there were no such server
    fake.with(|s| s.delete_answer = Ok(Deleted::AlreadyGone));
    assert!(matches!(end(&fake, &journal, intent.seq), Deletion::NotKnown(words) if words.key == "azworkspace-vm-end-not-known"));
    assert_eq!(journal.intent(intent.seq).unwrap(), intent, "the order is as it was, and it still counts");
    // a token that is refused is no lost answer: the next one that does not know the server proves nothing either
    fake.with(|s| s.delete_answer = Err(Words::new("azworkspace-vm-err-token")));
    assert!(matches!(end(&fake, &journal, intent.seq), Deletion::Failed(_)));
    fake.with(|s| s.delete_answer = Ok(Deleted::AlreadyGone));
    assert!(matches!(end(&fake, &journal, intent.seq), Deletion::NotKnown(_)));
    assert_eq!(journal.read().unwrap().committed("EUR").to_string(), "3.79");
    // the person looked at the account
    assert_eq!(journal.gone(intent.seq), Ok(true));
    assert_eq!(journal.intent(intent.seq).unwrap().state, VmState::Deleted);
    assert_eq!(journal.gone(intent.seq), Ok(false), "once");
}

#[test]
fn a_worker_that_still_waits_does_not_bring_an_ended_order_back() {
    for ended in [VmState::Deleting, VmState::Deleted] {
        let fake = Fake::new();
        let store = MemoryJournal::new();
        let journal = VmJournal::new(&store);
        let orderer = Orderer::new(&fake, OrderSettings::default());
        let Placed::Accepted(seq) = orderer.place(confirmed(&fake, "3.79"), &key(), &journal, NOW) else { panic!("accepted") };
        // the person ends it while the worker waits for the port of ssh
        struct Ends<'a>(&'a VmJournal<'a>, u64, VmState);
        impl Reach for Ends<'_> {
            fn can_connect(&self, _host: &str, _port: u16) -> bool {
                self.0.change(self.1, |i| i.state = self.2).unwrap();
                true
            }
        }
        let pace = CountingPace::at(NOW);
        assert_eq!(orderer.follow(seq, &journal, &pace, &Ends(&journal, seq, ended), Some("mail.example.org")), Followed::Ended);
        assert_eq!(journal.intent(seq).unwrap().state, ended);
        assert!(journal.read().unwrap().receipts.is_empty());
        assert_eq!(orderer.follow(seq, &journal, &pace, &Port(true, Mutex::new(0)), None), Followed::Ended, "a worker that starts late");
        assert_eq!(journal.intent(seq).unwrap().state, ended);
    }
}
