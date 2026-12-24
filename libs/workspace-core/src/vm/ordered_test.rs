//! The list of the servers an earlier version ordered, and deleting one of them, against a provider that counts every call: the
//! confirmation, a lost answer, a provider that does not know the server, a list that cannot be read or saved, and the servers that only
//! the person can end.

use std::sync::Mutex;

use super::*;
use crate::registrar::MemoryJournal;

const NOW: i64 = 1_796_000_000;

fn at_hetzner(seq: u64, state: VmState, server_id: Option<&str>) -> VmIntent {
    VmIntent {
        seq,
        provider: ProviderId::Hetzner,
        name: format!("azlin-{seq:06x}"),
        region: "fsn1".to_string(),
        size: "cx22".to_string(),
        price: Money::parse("3.79").unwrap(),
        currency: "EUR".to_string(),
        at: NOW,
        state,
        server_id: server_id.map(str::to_string),
        key_id: Some("key-9".to_string()),
        ipv4: Some("203.0.113.10".to_string()),
        delete_lost: false,
    }
}

fn holding(intents: Vec<VmIntent>) -> MemoryJournal {
    let store = MemoryJournal::new();
    store.put(&serde_json::to_vec(&VmJournalFile { intents, ..VmJournalFile::new() }).unwrap());
    store
}

type Said = Result<Deleted, NotDeleted>;

struct Fake {
    answer: Mutex<Said>,
    calls: Mutex<Vec<(String, Option<String>)>>,
}

impl Fake {
    fn new(answer: Said) -> Fake {
        Fake { answer: Mutex::new(answer), calls: Mutex::default() }
    }

    fn answers(&self, answer: Said) {
        *self.answer.lock().unwrap() = answer;
    }

    fn calls(&self) -> Vec<(String, Option<String>)> {
        self.calls.lock().unwrap().clone()
    }
}

impl Remover for Fake {
    fn id(&self) -> ProviderId {
        ProviderId::Hetzner
    }

    fn delete(&self, id: &str, key_id: Option<&str>) -> Said {
        self.calls.lock().unwrap().push((id.to_string(), key_id.map(str::to_string)));
        self.answer.lock().unwrap().clone()
    }
}

/// Ends the server of `seq` as the person sees it in the list now.
fn end(fake: &Fake, journal: &VmJournal<'_>, seq: u64) -> Deletion {
    let order = DeleteOrder::from_intent(&journal.intent(seq).unwrap()).unwrap();
    delete(fake, ConfirmedDelete::press(&order, &order.shown()).unwrap(), journal)
}

fn refused() -> Said {
    Err(NotDeleted::Refused(Words::new("azworkspace-vm-err-rate")))
}

fn no_answer() -> Said {
    Err(NotDeleted::NoAnswer(Words::new("azworkspace-vm-unreachable")))
}

#[test]
fn a_delete_needs_its_own_confirmation_and_takes_the_key_with_it() {
    let store = holding(vec![at_hetzner(1, VmState::Ready, Some("77"))]);
    let journal = VmJournal::new(&store);
    let fake = Fake::new(Ok(Deleted::Done));
    let intent = journal.intent(1).unwrap();
    let order = DeleteOrder::from_intent(&intent).unwrap();
    let shown = order.shown();
    assert_eq!((shown.provider.as_str(), shown.name.as_str(), shown.address.as_str()), ("Hetzner Cloud", "azlin-000001", "203.0.113.10"));
    assert_eq!(order.confirm_words(Ending::AtProvider).key, "azworkspace-vm-delete-confirm");
    let mut wrong = shown.clone();
    wrong.address = "203.0.113.11".to_string();
    assert_eq!(ConfirmedDelete::press(&order, &wrong).unwrap_err().key, "azworkspace-vm-end-mismatch");
    assert!(fake.calls().is_empty());
    assert_eq!(delete(&fake, ConfirmedDelete::press(&order, &shown).unwrap(), &journal), Deletion::Deleted);
    assert_eq!(fake.calls(), [("77".to_string(), Some("key-9".to_string()))]);
    let after = journal.intent(1).unwrap();
    assert_eq!((after.state, after.ending()), (VmState::Deleted, Ending::Over));
    assert_eq!(DeleteOrder::from_intent(&after).unwrap_err().key, "azworkspace-vm-delete-no-server");
}

#[test]
fn a_server_that_is_not_in_the_list_cannot_be_deleted_by_the_app() {
    let store = holding(vec![at_hetzner(1, VmState::Ready, Some("77"))]);
    let journal = VmJournal::new(&store);
    let fake = Fake::new(Ok(Deleted::Done));
    let mut forged = journal.intent(1).unwrap();
    forged.server_id = Some("1".to_string());
    let of_another = VmIntent { provider: ProviderId::Vultr, ..journal.intent(1).unwrap() };
    for intent in [forged, of_another, at_hetzner(2, VmState::Ready, Some("78"))] {
        let order = DeleteOrder::from_intent(&intent).unwrap();
        let confirmed = ConfirmedDelete::press(&order, &order.shown()).unwrap();
        assert!(matches!(delete(&fake, confirmed, &journal), Deletion::Refused(w) if w.key == "azworkspace-vm-delete-not-ours"));
    }
    assert!(fake.calls().is_empty());
}

#[test]
fn a_lost_answer_keeps_the_server_in_the_list_and_only_then_not_known_means_gone() {
    let store = holding(vec![at_hetzner(1, VmState::Ready, Some("77"))]);
    let journal = VmJournal::new(&store);
    let fake = Fake::new(no_answer());
    assert!(matches!(end(&fake, &journal, 1), Deletion::Failed(_)));
    let after = journal.intent(1).unwrap();
    assert_eq!((after.state, after.delete_lost, after.ending()), (VmState::Deleting, true, Ending::AtProvider));
    fake.answers(Ok(Deleted::AlreadyGone));
    assert_eq!(end(&fake, &journal, 1), Deletion::Deleted);
}

#[test]
fn a_refusal_after_a_lost_answer_takes_the_mark_back() {
    let store = holding(vec![at_hetzner(1, VmState::Ready, Some("77"))]);
    let journal = VmJournal::new(&store);
    let fake = Fake::new(no_answer());
    assert!(matches!(end(&fake, &journal, 1), Deletion::Failed(_)));
    fake.answers(refused());
    assert!(matches!(end(&fake, &journal, 1), Deletion::Failed(_)));
    assert!(!journal.intent(1).unwrap().delete_lost);
    fake.answers(Ok(Deleted::AlreadyGone));
    assert!(matches!(end(&fake, &journal, 1), Deletion::NotKnown(_)));
}

#[test]
fn a_server_that_the_token_does_not_know_is_not_taken_for_ended() {
    let store = holding(vec![at_hetzner(1, VmState::Ready, Some("77"))]);
    let journal = VmJournal::new(&store);
    let before = journal.intent(1).unwrap();
    // the token of another project: the provider answers as if there were no such server
    let fake = Fake::new(Ok(Deleted::AlreadyGone));
    assert!(matches!(end(&fake, &journal, 1), Deletion::NotKnown(words) if words.key == "azworkspace-vm-end-not-known"));
    assert_eq!(journal.intent(1).unwrap(), before, "the order is as it was");
    // a token that is refused is no lost answer: the next one that does not know the server proves nothing either
    fake.answers(refused());
    assert!(matches!(end(&fake, &journal, 1), Deletion::Failed(_)));
    fake.answers(Ok(Deleted::AlreadyGone));
    assert!(matches!(end(&fake, &journal, 1), Deletion::NotKnown(_)));
    // the person looked at the account
    journal.gone(1).unwrap();
    assert_eq!(journal.intent(1).unwrap().state, VmState::Deleted);
}

#[test]
fn a_mark_that_cannot_be_saved_never_makes_a_server_count_as_deleted() {
    let store = holding(vec![at_hetzner(1, VmState::Ready, Some("77"))]);
    let journal = VmJournal::new(&store);
    let fake = Fake::new(no_answer());
    struct RefusesTheSecondSave<'a>(&'a MemoryJournal, Mutex<u32>);
    impl JournalStore for RefusesTheSecondSave<'_> {
        fn load(&self) -> Outcome<Option<Vec<u8>>> {
            self.0.load()
        }
        fn save(&self, bytes: &[u8]) -> Outcome<()> {
            let mut saves = self.1.lock().unwrap();
            *saves += 1;
            if *saves == 2 {
                return Err(Words::new("azworkspace-reg-journal-write"));
            }
            self.0.save(bytes)
        }
    }
    let full = RefusesTheSecondSave(&store, Mutex::new(0));
    assert!(matches!(end(&fake, &VmJournal::new(&full), 1), Deletion::Failed(_)));
    let after = journal.intent(1).unwrap();
    assert_eq!((after.state, after.delete_lost), (VmState::Deleting, false));
    fake.answers(Ok(Deleted::AlreadyGone));
    assert!(matches!(end(&fake, &journal, 1), Deletion::NotKnown(_)), "the person looks at the account");
}

#[test]
fn a_server_without_a_number_is_ended_by_hand_and_nothing_is_sent() {
    let store = holding(vec![at_hetzner(1, VmState::Unknown, None)]);
    let journal = VmJournal::new(&store);
    let fake = Fake::new(Ok(Deleted::Done));
    let intent = journal.intent(1).unwrap();
    assert_eq!(intent.ending(), Ending::ByHand);
    assert_eq!(DeleteOrder::from_intent(&intent).unwrap().confirm_words(Ending::ByHand).key, "azworkspace-vm-end-by-hand");
    assert!(matches!(end(&fake, &journal, 1), Deletion::ByHand(words) if words.key == "azworkspace-vm-end-by-hand"));
    assert!(fake.calls().is_empty());
    assert_eq!(journal.intent(1).unwrap(), intent);
    journal.gone(1).unwrap();
    assert_eq!(journal.intent(1).unwrap().ending(), Ending::Over);
}

#[test]
fn a_token_that_no_longer_counts_leaves_the_end_to_the_person_and_the_list_as_it_was() {
    let store = holding(vec![at_hetzner(1, VmState::Ready, Some("42"))]);
    let journal = VmJournal::new(&store);
    let fake = Fake::new(Err(NotDeleted::ByHand(Words::new("azworkspace-vm-err-token"))));
    assert!(matches!(end(&fake, &journal, 1), Deletion::ByHand(words) if words.key == "azworkspace-vm-err-token"));
    let after = journal.intent(1).unwrap();
    assert_eq!((after.state, after.delete_lost), (VmState::Ready, false));
}

#[test]
fn a_list_that_cannot_be_saved_or_read_makes_no_call() {
    let store = holding(vec![at_hetzner(1, VmState::Ready, Some("77"))]);
    let journal = VmJournal::new(&store);
    let fake = Fake::new(Ok(Deleted::Done));
    store.refuse_next_saves(1);
    assert!(matches!(end(&fake, &journal, 1), Deletion::Refused(w) if w.key == "azworkspace-vm-journal-write"));
    let order = DeleteOrder::from_intent(&journal.intent(1).unwrap()).unwrap();
    let confirmed = ConfirmedDelete::press(&order, &order.shown()).unwrap();
    store.put(b"{ this is not a list");
    assert!(matches!(delete(&fake, confirmed, &journal), Deletion::Refused(w) if w.key == "azworkspace-vm-journal-unreadable"));
    assert!(fake.calls().is_empty());
}

#[test]
fn a_list_of_a_newer_version_is_not_taken_for_empty() {
    let mut file = VmJournalFile::new();
    file.header.fmt_ver = 9;
    let store = MemoryJournal::new();
    store.put(&serde_json::to_vec(&file).unwrap());
    assert_eq!(VmJournal::new(&store).read().unwrap_err().key, "azworkspace-vm-journal-unreadable");
    assert_eq!(VmJournal::new(&MemoryJournal::new()).read().unwrap(), VmJournalFile::new(), "no file at all is an empty list");
}

#[test]
fn the_list_of_the_version_that_ordered_is_read_and_its_receipts_stay() {
    let store = MemoryJournal::new();
    let header = serde_json::to_value(VmJournalFile::new().header).unwrap();
    let old = serde_json::json!({
        "header": header,
        "intents": [{
            "seq": 3, "provider": "hetzner", "name": "azlin-a1b2c3", "region": "fsn1", "size": "cx22", "image": "debian12", "price": "3.79", "currency": "EUR",
            "at": NOW, "state": "ready", "server_id": "77", "key_id": "9", "ipv4": "203.0.113.10", "ipv6": null, "rdns": "open", "host_key": "ssh-ed25519 AAAA azlin"
        }],
        "receipts": [{ "seq": 3, "text": "as it was" }]
    });
    store.put(&serde_json::to_vec(&old).unwrap());
    let journal = VmJournal::new(&store);
    assert_eq!(journal.intent(3).unwrap().ending(), Ending::AtProvider);
    assert_eq!(journal.read().unwrap().providers_in_use(), [ProviderId::Hetzner]);
    journal.gone(3).unwrap();
    let after = journal.read().unwrap();
    assert_eq!((after.intents[0].state, after.receipts.len()), (VmState::Deleted, 1));
}

#[test]
fn the_list_keeps_its_size_and_never_drops_a_server_that_may_cost_money() {
    let state = |seq: u64| if seq == 1 { VmState::Ready } else { VmState::Failed };
    let store = holding((1..=(MAX_JOURNAL_ORDERS as u64 + 20)).map(|seq| at_hetzner(seq, state(seq), Some("77"))).collect());
    let journal = VmJournal::new(&store);
    journal.gone(MAX_JOURNAL_ORDERS as u64 + 20).unwrap();
    let after = journal.read().unwrap();
    assert_eq!(after.intents.len(), MAX_JOURNAL_ORDERS);
    assert!(after.intents.iter().any(|i| i.seq == 1 && i.state == VmState::Ready), "the server stays");
}

#[test]
fn an_order_that_is_not_in_the_list_is_no_success() {
    let store = holding(Vec::new());
    assert!(VmJournal::new(&store).gone(1).is_err());
}
