//! Deleting a server that an earlier version of the app ordered, with the real client of the app against the simulator of each provider:
//! only the server of the list goes, its key goes with it, and an answer that is lost or a token of another account never counts as done.

use std::sync::Arc;

use azul_storage::transport::Method;
use azworkspace_core::{
    limits::Limits,
    registrar::{MemoryJournal, Money},
    stalwart_plan::Secret,
    vm::{
        model::ProviderId,
        ordered::{delete, ConfirmedDelete, DeleteOrder, Deletion, VmIntent, VmJournal, VmJournalFile, VmState},
        remove::{place_of, ServerApi},
    },
};

use super::*;
use crate::net::VirtualNet;

fn provider_of(dialect: Dialect) -> ProviderId {
    match dialect {
        Dialect::Hetzner => ProviderId::Hetzner,
        Dialect::Vultr => ProviderId::Vultr,
        Dialect::DigitalOcean => ProviderId::DigitalOcean,
        Dialect::Linode => ProviderId::Linode,
    }
}

/// An account with the server of the list and one that somebody else made, and the list.
struct Account {
    net: VirtualNet,
    sim: VmSim,
    store: MemoryJournal,
}

impl Account {
    fn new(dialect: Dialect) -> Account {
        let (net, sim, store) = (VirtualNet::new(), VmSim::new(dialect), MemoryJournal::new());
        net.add(dialect.host(), Arc::new(sim.clone()));
        let _foreign = sim.place("somebody-elses");
        let ours = VmIntent {
            seq: 1,
            provider: provider_of(dialect),
            name: "azlin-a1b2c3".to_string(),
            region: "r1".to_string(),
            size: "s1".to_string(),
            price: Money::from_units(5),
            currency: "EUR".to_string(),
            at: 1_796_000_000,
            state: VmState::Ready,
            server_id: Some(sim.place("azlin-a1b2c3")),
            key_id: sim.place_key(),
            ipv4: Some("203.0.113.10".to_string()),
            delete_lost: false,
        };
        store.put(&serde_json::to_vec(&VmJournalFile { intents: vec![ours], ..VmJournalFile::new() }).unwrap());
        Account { net, sim, store }
    }

    fn end(&self, token: &str) -> Deletion {
        let journal = VmJournal::new(&self.store);
        let order = DeleteOrder::from_intent(&journal.intent(1).unwrap()).unwrap();
        let confirmed = ConfirmedDelete::press(&order, &order.shown()).unwrap();
        let at = ServerApi::production(provider_of(self.sim.dialect()), &self.net, Secret::new(token), Limits::default()).unwrap();
        delete(&at, confirmed, &journal)
    }

    fn state(&self) -> VmState {
        VmJournal::new(&self.store).intent(1).unwrap().state
    }

    fn names(&self) -> Vec<String> {
        self.sim.servers().into_iter().map(|server| server.name).collect()
    }
}

#[test]
fn the_places_of_the_app_are_the_places_of_the_simulator() {
    for dialect in Dialect::all() {
        let place = place_of(provider_of(dialect)).unwrap();
        let host = format!("https://{}", dialect.host());
        let version = place.base.strip_prefix(&host).unwrap();
        assert_eq!(format!("{version}{}/", place.servers), dialect.servers_path());
        assert_eq!(place.keys.map(|keys| format!("{version}{keys}/")).as_deref(), dialect.keys_path());
    }
}

#[test]
fn a_delete_takes_the_server_of_the_list_and_its_key_and_nothing_else() {
    for dialect in Dialect::all() {
        let account = Account::new(dialect);
        assert_eq!(account.end(TOKEN), Deletion::Deleted, "{dialect:?}");
        assert_eq!((account.names(), account.state()), (vec!["somebody-elses".to_string()], VmState::Deleted));
        assert!(account.sim.keys().is_empty());
        assert!(account.sim.calls().iter().all(|(method, _)| *method == Method::Delete), "nothing but a delete is ever sent");
    }
}

#[test]
fn a_refusal_and_a_wrong_token_leave_the_server_in_the_list() {
    for dialect in Dialect::all() {
        let account = Account::new(dialect);
        account.sim.trouble_next(Trouble::Refuses(423));
        assert!(matches!(account.end(TOKEN), Deletion::Failed(_)), "{dialect:?}");
        assert!(matches!(account.end("another-token-0123456789"), Deletion::ByHand(words) if words.key == "azworkspace-vm-err-token"));
        assert_eq!((account.names().len(), account.state()), (2, VmState::Ready));
    }
}

#[test]
fn a_failure_after_the_work_is_not_called_done_and_the_next_try_finds_it_gone() {
    for dialect in Dialect::all() {
        let account = Account::new(dialect);
        account.sim.trouble_next(Trouble::FailsAfterwards);
        assert!(matches!(account.end(TOKEN), Deletion::Failed(_)), "{dialect:?}");
        assert_eq!(account.state(), VmState::Deleting);
        assert_eq!(account.end(TOKEN), Deletion::Deleted);
    }
}

#[test]
fn a_token_of_another_account_proves_nothing() {
    for dialect in Dialect::all() {
        let account = Account::new(dialect);
        let elsewhere = VmSim::new(dialect);
        account.net.add(dialect.host(), Arc::new(elsewhere));
        assert!(matches!(account.end(TOKEN), Deletion::NotKnown(_)), "{dialect:?}");
        assert_eq!((account.names().len(), account.state()), (2, VmState::Ready));
    }
}
