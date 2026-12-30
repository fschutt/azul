//! The key of a person when it changes: a burned laptop, a stolen one, a new code, a power cut after
//! every step. `Server` keeps only envelopes; what the team log says after an entry is a
//! [`Person`]. The other half of the story, with the entries and a node, is in the enrolment.

use std::collections::{BTreeMap, BTreeSet};

use azul_crypto::sig::{sign, verify};

use super::hierarchy::new_group_key;
use super::person::*;
use super::recovery::*;
use super::*;
use crate::ids::{AccountId, Epoch, MemberId, SpaceId};
use crate::seam::{FailingEntropy, SeededEntropy};

/// The name of a signed text that exists only here.
const DOMAIN: &str = "azlin-test-entry-v1";

fn policy() -> Policy {
    Policy::strongest()
}

fn anna() -> MemberId {
    MemberId::from_bytes([7u8; 16])
}

fn owner() -> WayOwner {
    WayOwner { account: AccountId::from_bytes([1u8; 16]), member: anna() }
}

fn epoch(number: u32) -> Epoch {
    Epoch::new(number).expect("an epoch")
}

/// A random source of its own for every use.
fn ent(seed: u64) -> SeededEntropy {
    SeededEntropy::from_u64(seed)
}

struct Laptop {
    id: DeviceId,
    keys: StrongKeys,
}

fn device(number: u8) -> Laptop {
    let bundle = KeyBundle::generate(&mut ent(1000 + u64::from(number))).expect("a bundle");
    Laptop { id: DeviceId::from_bytes([number; 16]), keys: StrongKeys::from_bundle(&bundle).expect("keys") }
}

impl Laptop {
    fn in_the_log(&self) -> PersonDevice {
        PersonDevice { device: self.id, kem: self.keys.public().expect("public").kem }
    }

    fn signer(&self) -> Signer<'_> {
        Signer { device: &self.id, keys: &self.keys }
    }
}

/// Key `number` of Anna, and what the log says about it.
fn person_key(number: u32) -> (KeyBundle, PersonKey) {
    let bundle = KeyBundle::generate(&mut ent(2000 + u64::from(number))).expect("a bundle");
    let keys = StrongKeys::from_bundle(&bundle).and_then(|keys| keys.public()).expect("public");
    (bundle, PersonKey { epoch: epoch(number), keys })
}

/// The ways of one set: a paper and the contacts.
struct Ways {
    paper: Zeroizing<String>,
    keys: [WayKeys; 2],
    set: WaySet,
}

fn ways(number: u32) -> Ways {
    let seed = 3000 + 10 * u64::from(number);
    let code = StrongCode::generate(&mut ent(seed)).expect("a code");
    let contacts = ContactsSecret::generate(&mut ent(seed + 1)).expect("a secret");
    let keys = [
        WayKeys::of_code(&policy(), &code, &owner(), WayForm::ForTests).expect("keys"),
        WayKeys::of_contacts(&policy(), &contacts, &owner(), WayForm::ForTests).expect("keys"),
    ];
    let public = keys.iter().map(|keys| keys.public().expect("public")).collect();
    Ways { paper: code.to_text(), keys, set: WaySet::new(SetNumber(number), public).expect("a set") }
}

fn standing(counts: &Ways, waiting: &[&Ways]) -> StandingWays {
    StandingWays::new(counts.set.clone(), waiting.iter().map(|ways| ways.set.clone()).collect()).expect("sets")
}

fn person(key: &PersonKey, devices: &[&Laptop], ways: StandingWays) -> Person {
    Person { member: anna(), key: key.clone(), devices: devices.iter().map(|device| device.in_the_log()).collect(), ways, company: None }
}

#[derive(Clone, Default)]
struct Server(BTreeMap<WrapName, StrongEnvelope>);

impl Server {
    fn store(&mut self, wraps: Vec<KeyWrap>) {
        self.0.extend(wraps.into_iter().map(|wrap| (wrap.name, wrap.envelope)));
    }

    fn names(&self) -> BTreeSet<WrapName> {
        self.0.keys().copied().collect()
    }

    fn delete_what_may_go(&mut self, person: &Person) {
        let MayGo::These(names) = may_go(person, &self.names()) else {
            panic!("somebody does not have the newest key");
        };
        self.0.retain(|name, _| !names.contains(name));
    }

    fn all(&self) -> Vec<KeyWrap> {
        self.0.iter().map(|(name, envelope)| KeyWrap { name: *name, envelope: envelope.clone() }).collect()
    }

    fn get(&self, epoch: Epoch, to: &KemPublic) -> Option<KeyWrap> {
        let name = WrapName::Key { epoch, to: KeyId::of_kem(to) };
        self.0.get(&name).map(|envelope| KeyWrap { name, envelope: envelope.clone() })
    }

    fn for_way(&self, number: Epoch, keys: &WayKeys) -> Option<KeyWrap> {
        self.get(number, &keys.public().expect("public").seal)
    }

    fn for_device(&self, number: Epoch, device: &Laptop) -> Option<KeyWrap> {
        self.get(number, &device.in_the_log().kem)
    }

    /// The link to key `number`.
    fn link_to(&self, number: Epoch) -> Option<KeyWrap> {
        self.all().into_iter().find(|wrap| matches!(wrap.name, WrapName::Older { epoch, .. } if epoch == number))
    }
}

fn open_one(wrap: &KeyWrap, named: &PersonKey, me: &KemSecret) -> Result<KeyBundle, StrongError> {
    open_person_key(&policy(), wrap, &anna(), named, me)
}

/// Every key of Anna that somebody reaches with one secret. No envelope that he tried was a bad one.
fn all_keys(server: &Server, history: &[&PersonKey], me: &KemSecret) -> BTreeMap<Epoch, KeyBundle> {
    let named: Vec<PersonKey> = history.iter().map(|key| (*key).clone()).collect();
    let opened = open_person_keys(&policy(), &anna(), &named, &server.all(), &[me]).expect("keys");
    assert_eq!(opened.failed, vec![]);
    opened.keys
}

/// The key of a space, sealed to a key of Anna.
fn plans(key: &PersonKey, by: &Laptop) -> StrongEnvelope {
    let ctx = Ctx { of: Holds::Space(SpaceId::from_bytes([9; 16])), epoch: key.epoch, key: KeyId::from_bytes([1; 32]) };
    wrap(&policy(), &Target { to: &key.keys.kem, ctx: &ctx }, b"the key of the space", &by.signer(), &mut ent(77)).expect("sealed")
}

fn opens_plans(sealed: &StrongEnvelope, with: &KeyBundle) -> bool {
    let keys = StrongKeys::from_bundle(with).expect("keys");
    unseal(&policy(), sealed, sealed.ctx(), keys.kem_secret()).is_ok_and(|plain| plain.as_slice() == b"the key of the space")
}

#[test]
fn the_only_laptop_burns_and_the_paper_code_brings_a_new_one() {
    // The first day: one laptop, a paper and three contacts.
    let laptop = device(1);
    let (key_1, named_1) = person_key(1);
    let first = ways(1);
    let day_1 = person(&named_1, &[&laptop], standing(&first, &[]));
    let mut server = Server::default();
    server.store(make_missing(&policy(), &day_1, &key_1, Older::First, &server.names(), &laptop.signer(), &mut ent(1)).expect("sealed"));
    let old_plans = plans(&named_1, &laptop);

    // The laptop burns. What is left is the paper: the code, the account and the member.
    let paper = first.paper.to_lowercase().replace('-', " ");
    drop((laptop, key_1));

    // The new laptop types the code. It has asked nobody anything yet, and has both key pairs.
    let new = device(2);
    let code = StrongCode::parse(&paper).expect("the code");
    let way = WayKeys::of_code(&policy(), &code, &owner(), WayForm::ForTests).expect("keys");
    let public = way.public().expect("public");
    let in_the_log = day_1.ways.counts().ways().iter().find(|way| way.way == Way::Code).expect("the paper stands in the log");
    assert_eq!(&public, in_the_log);

    // It signs the entry that lets it in, and the public key in the log verifies it.
    let entry = b"device_add: the new laptop of Anna";
    let mut random = ent(2);
    let signed = sign(&policy(), way.signing_keys(), DOMAIN, entry, &mut EntropyRng::new(&mut random)).expect("signed");
    assert!(matches!(verify(&policy(), &in_the_log.sign, DOMAIN, entry, &signed), Verdict::Verified(_)));

    // After the wait it gets the envelope of the way and has the key of Anna.
    let sealed = server.for_way(epoch(1), &way).expect("an envelope for the paper");
    let key_1 = open_one(&sealed, &named_1, way.seal_secret()).expect("the key of Anna");
    assert!(opens_plans(&old_plans, &key_1));

    // Its first change: a new key and a new set of ways, in one step.
    let (key_2, named_2) = person_key(2);
    let second = ways(2);
    let day_3 = person(&named_2, &[&new], standing(&second, &[]));
    let older = Older::Held { key: &key_1, named: &named_1 };
    server.store(make_missing(&policy(), &day_3, &key_2, older, &server.names(), &new.signer(), &mut ent(3)).expect("sealed"));
    server.delete_what_may_go(&day_3);

    // The new laptop reads the old files and the new ones. So does the new paper, without the laptop.
    let new_plans = plans(&named_2, &new);
    let [new_paper, new_contacts] = &second.keys;
    for me in [new.keys.kem_secret(), new_paper.seal_secret(), new_contacts.seal_secret()] {
        let keys = all_keys(&server, &[&named_1, &named_2], me);
        assert!(opens_plans(&new_plans, &keys[&epoch(2)]));
        assert!(opens_plans(&old_plans, &keys[&epoch(1)]));
    }
    // An honest server has no envelope left that the old ways or the burned laptop open.
    for number in [1, 2] {
        assert!(first.keys.iter().all(|way| server.for_way(epoch(number), way).is_none()));
        assert!(server.for_device(epoch(number), &device(1)).is_none());
    }
}

#[test]
fn the_power_goes_off_after_each_step_and_the_person_opens_everything() {
    enum Step {
        Store(KeyWrap),
        TheEntryCounts,
        Delete(WrapName),
    }
    // Anna has a laptop and a phone. The laptop is stolen; the phone takes it out and makes key 2 and a
    // new set of ways that counts at once.
    let (laptop, phone) = (device(1), device(2));
    let (key_1, named_1) = person_key(1);
    let (key_2, named_2) = person_key(2);
    let (old, new) = (ways(1), ways(2));
    let before = person(&named_1, &[&laptop, &phone], standing(&old, &[]));
    let after = person(&named_2, &[&phone], standing(&new, &[]));
    let mut start = Server::default();
    start.store(make_missing(&policy(), &before, &key_1, Older::First, &start.names(), &phone.signer(), &mut ent(1)).expect("sealed"));
    let old_plans = plans(&named_1, &phone);

    let older = Older::Held { key: &key_1, named: &named_1 };
    let made = make_missing(&policy(), &after, &key_2, older, &start.names(), &phone.signer(), &mut ent(2)).expect("sealed");
    let mut all = start.clone();
    all.store(made.clone());
    let MayGo::These(gone) = may_go(&after, &all.names()) else { panic!("everything is stored") };
    assert_eq!(gone.len(), 3, "key 1 for the laptop, the old paper and the old contacts");
    let steps: Vec<Step> = made.into_iter().map(Step::Store).chain([Step::TheEntryCounts]).chain(gone.into_iter().map(Step::Delete)).collect();

    for cut in 0..=steps.len() {
        let mut server = start.clone();
        let mut now = (&before, &named_1, &old);
        for step in &steps[..cut] {
            match step {
                Step::Store(wrap) => server.store(vec![wrap.clone()]),
                Step::TheEntryCounts => now = (&after, &named_2, &new),
                Step::Delete(name) => assert!(server.0.remove(name).is_some()),
            }
        }
        // The power is back. Whoever counts now opens the newest key and everything below it.
        let (person, named, ways) = now;
        for me in ways.keys.iter().map(WayKeys::seal_secret).chain([phone.keys.kem_secret()]) {
            let keys = all_keys(&server, &[&named_1, &named_2], me);
            assert!(keys.contains_key(&named.epoch), "after step {cut}");
            assert!(opens_plans(&old_plans, &keys[&epoch(1)]), "after step {cut}");
        }
        // Deleting goes on from here and never takes something that is still needed.
        let MayGo::These(rest) = may_go(person, &server.names()) else { panic!("after step {cut}") };
        if person.key.epoch == epoch(1) {
            assert!(rest.is_empty(), "the entry does not count yet, so all of the old ones stay");
        } else {
            server.delete_what_may_go(person);
            assert_eq!(server.0.len(), 5, "key 2 for the phone and the two ways, the link, and key 1 for the phone");
        }
    }
}

#[test]
fn the_entry_counts_and_an_envelope_is_missing_so_none_is_deleted() {
    let (laptop, phone) = (device(1), device(2));
    let (key_1, named_1) = person_key(1);
    let (key_2, named_2) = person_key(2);
    let set = ways(1);
    let before = person(&named_1, &[&laptop, &phone], standing(&set, &[]));
    let after = person(&named_2, &[&phone], standing(&set, &[]));
    let mut server = Server::default();
    server.store(make_missing(&policy(), &before, &key_1, Older::First, &server.names(), &phone.signer(), &mut ent(1)).expect("sealed"));
    let older = Older::Held { key: &key_1, named: &named_1 };
    let made = make_missing(&policy(), &after, &key_2, older, &server.names(), &phone.signer(), &mut ent(2)).expect("sealed");
    for lost in &made {
        let mut server = server.clone();
        server.store(made.iter().filter(|wrap| wrap.name != lost.name).cloned().collect());
        match (lost.name, may_go(&after, &server.names())) {
            (WrapName::Key { .. }, answer) => assert!(matches!(answer, MayGo::NotYet(_)), "{answer:?}"),
            // Without the link nobody comes from key 2 to key 1, so every envelope with key 1 stays.
            (WrapName::Older { .. }, answer) => assert_eq!(answer, MayGo::These(vec![])),
        }
    }
}

#[test]
fn the_cards_of_the_contacts_stay_good_through_a_new_paper() {
    // Anna has a new paper, and the set with it waits. Then her laptop is stolen, and the phone makes key 2.
    let (laptop, phone) = (device(1), device(2));
    let (key_1, named_1) = person_key(1);
    let (key_2, named_2) = person_key(2);
    let (old, new) = (ways(1), ways(2));
    let [_, contacts] = &old.keys;
    let [new_paper, _] = &new.keys;
    let public = [new_paper, contacts].map(|way| way.public().expect("public"));
    let new_set = WaySet::new(SetNumber(2), public.to_vec()).expect("a set");
    let waits = StandingWays::new(old.set.clone(), vec![new_set.clone()]).expect("sets");
    let mut server = Server::default();
    let before = person(&named_1, &[&laptop, &phone], waits.clone());
    let made = make_missing(&policy(), &before, &key_1, Older::First, &server.names(), &phone.signer(), &mut ent(1)).expect("sealed");
    assert_eq!(made.len(), 5, "two devices, the two papers, and the contacts once");
    server.store(made);
    let older = Older::Held { key: &key_1, named: &named_1 };
    let after = person(&named_2, &[&phone], waits);
    server.store(make_missing(&policy(), &after, &key_2, older, &server.names(), &phone.signer(), &mut ent(2)).expect("sealed"));

    // The new set counts. What was for the old paper goes, and what is for the contacts stays.
    let later = person(&named_2, &[&phone], StandingWays::new(new_set, vec![]).expect("sets"));
    server.delete_what_may_go(&later);
    let [old_paper, _] = &old.keys;
    for number in [1, 2] {
        assert!(server.for_way(epoch(number), old_paper).is_none());
        assert!(server.for_way(epoch(number), contacts).is_some());
    }
    assert_eq!(all_keys(&server, &[&named_1, &named_2], contacts.seal_secret()).len(), 2);
}

#[test]
fn after_a_new_code_the_old_one_opens_nothing() {
    // Anna lost the paper in the train and made a new one. This server is hacked and keeps every old envelope.
    let phone = device(2);
    let (key_1, named_1) = person_key(1);
    let (key_2, named_2) = person_key(2);
    let (lost, new) = (ways(1), ways(2));
    let before = person(&named_1, &[&phone], standing(&lost, &[]));
    let after = person(&named_2, &[&phone], standing(&new, &[]));
    let mut hacked = Server::default();
    hacked.store(make_missing(&policy(), &before, &key_1, Older::First, &hacked.names(), &phone.signer(), &mut ent(1)).expect("sealed"));
    let older = Older::Held { key: &key_1, named: &named_1 };
    hacked.store(make_missing(&policy(), &after, &key_2, older, &hacked.names(), &phone.signer(), &mut ent(2)).expect("sealed"));
    let new_plans = plans(&named_2, &phone);

    let finder = WayKeys::of_code(&policy(), &StrongCode::parse(&lost.paper).expect("the lost paper"), &owner(), WayForm::ForTests).expect("keys");
    // No envelope with key 2 is for him, and none that he gets opens with his key.
    assert!(hacked.for_way(epoch(2), &finder).is_none());
    for wrap in hacked.all() {
        assert!(open_one(&wrap, &named_2, finder.seal_secret()).is_err(), "{:?}", wrap.name);
    }
    // The envelope from before still opens key 1: that is what he could read before. Key 1 opens neither
    // the new key of the space nor the link, which goes from key 2 to key 1 and not back.
    let from_before = hacked.for_way(epoch(1), &finder).expect("the hacked server kept it");
    let key_1 = open_one(&from_before, &named_1, finder.seal_secret()).expect("opens");
    assert!(!opens_plans(&new_plans, &key_1));
    let with_key_1 = StrongKeys::from_bundle(&key_1).expect("keys");
    for wrap in hacked.all() {
        for named in [&named_1, &named_2] {
            assert!(open_one(&wrap, named, with_key_1.kem_secret()).is_err(), "{:?}", wrap.name);
        }
    }
    let reach = all_keys(&hacked, &[&named_1, &named_2], finder.seal_secret());
    assert_eq!(reach.keys().copied().collect::<Vec<_>>(), vec![epoch(1)]);
    // What the lost paper signs is checked with the set that counts, and that is another one.
    let mut random = ent(3);
    let signed = sign(&policy(), finder.signing_keys(), DOMAIN, b"device_add", &mut EntropyRng::new(&mut random)).expect("signed");
    for way in after.ways.counts().ways() {
        assert!(matches!(verify(&policy(), &way.sign, DOMAIN, b"device_add", &signed), Verdict::Unverified(_)));
    }
}

/// The log after one of two devices went out, and what the phone made of it. This server is hacked: it keeps
/// every envelope and gives each of them to the device that is out.
struct OneIsOut {
    server: Server,
    named: [PersonKey; 2],
    out: Laptop,
    phone: Laptop,
}

fn one_is_out() -> OneIsOut {
    let (out, phone) = (device(1), device(2));
    let (key_1, named_1) = person_key(1);
    let (key_2, named_2) = person_key(2);
    let set = ways(1);
    let before = person(&named_1, &[&out, &phone], standing(&set, &[]));
    let after = person(&named_2, &[&phone], standing(&set, &[]));
    let mut server = Server::default();
    server.store(make_missing(&policy(), &before, &key_1, Older::First, &server.names(), &out.signer(), &mut ent(1)).expect("sealed"));
    let older = Older::Held { key: &key_1, named: &named_1 };
    server.store(make_missing(&policy(), &after, &key_2, older, &server.names(), &phone.signer(), &mut ent(2)).expect("sealed"));
    OneIsOut { server, named: [named_1, named_2], out, phone }
}

/// What the device that is out has, with every envelope that it can open and every link from there.
fn has_only_the_first_key(now: &OneIsOut) {
    let [named_1, named_2] = &now.named;
    let keys = all_keys(&now.server, &[named_1, named_2], now.out.keys.kem_secret());
    assert_eq!(keys.keys().copied().collect::<Vec<_>>(), vec![epoch(1)], "the key from before, which it had already");
    let key_1 = &keys[&epoch(1)];
    assert!(opens_plans(&plans(named_1, &now.phone), key_1), "what it could read before");
    assert!(!opens_plans(&plans(named_2, &now.phone), key_1), "what is written after the new key");
    let with_key_1 = StrongKeys::from_bundle(key_1).expect("keys");
    for wrap in now.server.all() {
        for named in &now.named {
            assert!(open_one(&wrap, named, with_key_1.kem_secret()).is_err(), "{:?}", wrap.name);
        }
    }
}

#[test]
fn a_stolen_laptop_opens_no_later_key() {
    has_only_the_first_key(&one_is_out());
}

#[test]
fn a_laptop_that_signed_out_by_itself_opens_no_later_key() {
    // It took itself out and could not make a new key any more. So the phone did it later. Between the two
    // entries the key was due, and nobody sealed anything to it.
    let now = one_is_out();
    has_only_the_first_key(&now);
    let [_, named_2] = &now.named;
    let sealed = now.server.for_device(epoch(2), &now.phone).expect("for the phone");
    assert!(open_one(&sealed, named_2, now.phone.keys.kem_secret()).is_ok());
    assert!(now.server.for_device(epoch(2), &now.out).is_none());
}

#[test]
fn a_managed_person_makes_no_key_without_the_company() {
    let (laptop, phone) = (device(1), device(2));
    let ((key_1, named_1), (key_2, named_2)) = (person_key(1), person_key(2));
    let (recovery, opens) = new_group_key(STRONG_SUITE, &mut ent(9)).expect("the key of the company");
    let managed = |named: &PersonKey, devices: &[&Laptop]| {
        let private = person(named, devices, standing(&ways(1), &[]));
        Person { company: Some(recovery.clone()), ..private }
    };
    let mut server = Server::default();
    let before = managed(&named_1, &[&laptop, &phone]);
    server.store(make_missing(&policy(), &before, &key_1, Older::First, &server.names(), &phone.signer(), &mut ent(1)).expect("sealed"));

    // The laptop is stolen, and the phone makes key 2.
    let after = managed(&named_2, &[&phone]);
    let older = Older::Held { key: &key_1, named: &named_1 };
    let made = make_missing(&policy(), &after, &key_2, older, &server.names(), &phone.signer(), &mut ent(2)).expect("sealed");
    let to_the_company = WrapName::Key { epoch: epoch(2), to: KeyId::of_kem(&recovery) };
    let mut names: BTreeSet<WrapName> = made.iter().map(|wrap| wrap.name).collect();
    assert_eq!(check_nobody_left_out(&after, &names), Ok(()));
    assert!(names.remove(&to_the_company));
    assert_eq!(check_nobody_left_out(&after, &names), Err(LeftOut::Company), "the server does not take the change");
    server.store(made);

    // She has left, and the company opens what she had, also what is older.
    let opened = open_person_keys(&policy(), &anna(), &[named_1, named_2.clone()], &server.all(), &[&opens]).expect("keys");
    assert_eq!(opened.keys.keys().copied().collect::<Vec<Epoch>>(), [epoch(1), epoch(2)]);

    // A private person gives the company none.
    let private = Person { company: None, ..after };
    let made = make_missing(&policy(), &private, &key_2, Older::NotHeld, &BTreeSet::new(), &phone.signer(), &mut ent(3)).expect("sealed");
    assert!(made.iter().all(|wrap| wrap.name != to_the_company));
}

#[test]
fn a_new_key_of_the_person_that_leaves_out_a_way_is_refused() {
    let (laptop, phone) = (device(1), device(2));
    let (key, named) = person_key(1);
    let (counts, waits) = (ways(1), ways(2));
    let now = person(&named, &[&laptop, &phone], standing(&counts, &[&waits]));
    let made = make_missing(&policy(), &now, &key, Older::First, &BTreeSet::new(), &phone.signer(), &mut ent(1)).expect("sealed");
    let names: BTreeSet<WrapName> = made.iter().map(|wrap| wrap.name).collect();
    assert_eq!(check_nobody_left_out(&now, &names), Ok(()));
    assert_eq!(names.len(), 6, "two devices and two ways of two sets");

    let without = |to: KeyId| {
        let mut fewer = names.clone();
        assert!(fewer.remove(&WrapName::Key { epoch: epoch(1), to }));
        check_nobody_left_out(&now, &fewer)
    };
    for ways in [&counts, &waits] {
        for way in &ways.keys {
            let to = KeyId::of_kem(&way.public().expect("public").seal);
            assert_eq!(without(to), Err(LeftOut::Way { set: ways.set.number(), way: way.way() }));
        }
    }
    for device in [&laptop, &phone] {
        assert_eq!(without(KeyId::of_kem(&device.in_the_log().kem)), Err(LeftOut::Device(device.id)));
    }
    // The envelopes of the key before do not count for the new one.
    let (_, named_2) = person_key(2);
    let later = Person { key: named_2, ..now };
    assert_eq!(check_nobody_left_out(&later, &names), Err(LeftOut::Device(laptop.id)));
}

#[test]
fn the_key_changes_while_a_new_set_waits_and_both_sets_open_it() {
    // Anna made a new set with her phone alone, so it counts in 30 days. On day 10 her key changes.
    let phone = device(2);
    let (key_1, named_1) = person_key(1);
    let (key_2, named_2) = person_key(2);
    let (counts, waits) = (ways(1), ways(2));
    let mut server = Server::default();
    let day_0 = person(&named_1, &[&phone], standing(&counts, &[&waits]));
    server.store(make_missing(&policy(), &day_0, &key_1, Older::First, &server.names(), &phone.signer(), &mut ent(1)).expect("sealed"));
    let old_plans = plans(&named_1, &phone);
    let day_10 = person(&named_2, &[&phone], standing(&counts, &[&waits]));
    let older = Older::Held { key: &key_1, named: &named_1 };
    server.store(make_missing(&policy(), &day_10, &key_2, older, &server.names(), &phone.signer(), &mut ent(2)).expect("sealed"));
    server.delete_what_may_go(&day_10);
    let opens_all = |server: &Server, way: &WayKeys| {
        let keys = all_keys(server, &[&named_1, &named_2], way.seal_secret());
        assert!(keys.contains_key(&epoch(2)));
        assert!(opens_plans(&old_plans, &keys[&epoch(1)]));
    };
    for ways in [&counts, &waits] {
        ways.keys.iter().for_each(|way| opens_all(&server, way));
    }

    // Day 30: the new set takes the place of the old one. Its envelopes lie there already.
    let day_30 = person(&named_2, &[&phone], standing(&waits, &[]));
    let made = make_missing(&policy(), &day_30, &key_2, older, &server.names(), &phone.signer(), &mut ent(3)).expect("sealed");
    assert_eq!(made, vec![]);
    server.delete_what_may_go(&day_30);
    waits.keys.iter().for_each(|way| opens_all(&server, way));
    for number in [1, 2] {
        assert!(counts.keys.iter().all(|way| server.for_way(epoch(number), way).is_none()));
    }
}

/// The thief has Anna's phone. It makes key 2, and here is what he puts into one of the envelopes instead.
struct Thief {
    phone: Laptop,
    rubbish: KeyBundle,
}

impl Thief {
    fn seals_rubbish(&self, server: &mut Server, name: WrapName, to: &KemPublic, as_key: &PersonKey) {
        let ctx = as_key.ctx(&anna(), &name);
        let plaintext = self.rubbish.to_plaintext();
        let envelope = wrap(&policy(), &Target { to, ctx: &ctx }, plaintext.expose(), &self.phone.signer(), &mut ent(3)).expect("sealed");
        assert!(server.0.insert(name, envelope).is_some(), "it takes the place of a good one");
    }
}

#[test]
fn a_thief_who_seals_rubbish_to_the_paper_does_not_close_it() {
    let laptop = device(1);
    let thief = Thief { phone: device(2), rubbish: person_key(99).0 };
    let (key_1, named_1) = person_key(1);
    let (key_2, named_2) = person_key(2);
    let set = ways(1);
    let before = person(&named_1, &[&laptop, &thief.phone], standing(&set, &[]));
    let after = person(&named_2, &[&thief.phone], standing(&set, &[]));
    let mut server = Server::default();
    server.store(make_missing(&policy(), &before, &key_1, Older::First, &server.names(), &laptop.signer(), &mut ent(1)).expect("sealed"));
    let old_plans = plans(&named_1, &laptop);
    let older = Older::Held { key: &key_1, named: &named_1 };
    server.store(make_missing(&policy(), &after, &key_2, older, &server.names(), &thief.phone.signer(), &mut ent(2)).expect("sealed"));
    let [paper, _] = &set.keys;
    let to = paper.public().expect("public").seal;
    thief.seals_rubbish(&mut server, WrapName::Key { epoch: epoch(2), to: KeyId::of_kem(&to) }, &to, &named_2);
    server.delete_what_may_go(&after);

    // The paper sees that this is not the key in the log, and whose device made it. The one from before is still there.
    let opened = open_person_keys(&policy(), &anna(), &[named_1, named_2], &server.all(), &[paper.seal_secret()]).expect("keys");
    let [bad] = opened.failed.as_slice() else { panic!("{:?}", opened.failed) };
    assert_eq!((bad.made_by, &bad.why), (thief.phone.id, &StrongError::Key(KeyError::BundleMismatch)));
    assert!(opens_plans(&old_plans, &opened.keys[&epoch(1)]));
}

#[test]
fn a_thief_who_makes_a_link_with_rubbish_does_not_take_the_past_away() {
    let laptop = device(1);
    let thief = Thief { phone: device(2), rubbish: person_key(99).0 };
    let (key_1, named_1) = person_key(1);
    let (key_2, named_2) = person_key(2);
    let (key_3, named_3) = person_key(3);
    let set = ways(1);
    let before = person(&named_1, &[&laptop, &thief.phone], standing(&set, &[]));
    let mut server = Server::default();
    server.store(make_missing(&policy(), &before, &key_1, Older::First, &server.names(), &laptop.signer(), &mut ent(1)).expect("sealed"));
    let old_plans = plans(&named_1, &laptop);
    let with_key_2 = person(&named_2, &[&laptop, &thief.phone], standing(&set, &[]));
    let older = Older::Held { key: &key_1, named: &named_1 };
    server.store(make_missing(&policy(), &with_key_2, &key_2, older, &server.names(), &thief.phone.signer(), &mut ent(2)).expect("sealed"));
    let link = server.link_to(epoch(1)).expect("a link").name;
    thief.seals_rubbish(&mut server, link, &named_2.keys.kem, &named_1);
    server.delete_what_may_go(&with_key_2);

    // The laptop has key 1 from before. When it opens key 2, it sees that the link is bad, and whose device made it.
    let log = [named_1.clone(), named_2.clone(), named_3.clone()];
    let on_the_laptop = |server: &Server| open_person_keys(&policy(), &anna(), &log, &server.all(), &[laptop.keys.kem_secret()]).expect("keys");
    let opened = on_the_laptop(&server);
    let [bad] = opened.failed.as_slice() else { panic!("{:?}", opened.failed) };
    assert_eq!((bad.name, bad.made_by), (link, thief.phone.id));
    let key_1 = &opened.keys[&epoch(1)];

    // Anna takes the phone out and has a new paper. The laptop makes key 3 and seals both older keys to it.
    let fresh = ways(2);
    let with_key_3 = person(&named_3, &[&laptop], standing(&fresh, &[]));
    let older = Older::Held { key: &opened.keys[&epoch(2)], named: &named_2 };
    server.store(make_missing(&policy(), &with_key_3, &key_3, older, &server.names(), &laptop.signer(), &mut ent(4)).expect("sealed"));
    let older = Older::Held { key: key_1, named: &named_1 };
    let again = make_missing(&policy(), &with_key_3, &key_3, older, &server.names(), &laptop.signer(), &mut ent(5)).expect("sealed");
    assert_eq!(again.len(), 1, "a link from key 3 to key 1, beside the bad one");
    server.store(again);
    server.delete_what_may_go(&with_key_3);

    // A year later the laptop is gone. The paper opens what Anna wrote before all this.
    for way in &fresh.keys {
        let opened = open_person_keys(&policy(), &anna(), &log, &server.all(), &[way.seal_secret()]).expect("keys");
        assert_eq!(opened.keys.len(), 3);
        assert!(opens_plans(&old_plans, &opened.keys[&epoch(1)]));
    }
}

#[test]
fn a_device_that_never_had_the_older_key_makes_no_link_and_the_old_envelopes_stay() {
    // The laptop burned, and a second owner let the new one in at once. It never saw key 1.
    let (laptop, new) = (device(1), device(2));
    let (key_1, named_1) = person_key(1);
    let (key_2, named_2) = person_key(2);
    let (old, fresh) = (ways(1), ways(2));
    let before = person(&named_1, &[&laptop], standing(&old, &[]));
    let after = person(&named_2, &[&new], standing(&fresh, &[]));
    let mut server = Server::default();
    server.store(make_missing(&policy(), &before, &key_1, Older::First, &server.names(), &laptop.signer(), &mut ent(1)).expect("sealed"));
    server.store(make_missing(&policy(), &after, &key_2, Older::NotHeld, &server.names(), &new.signer(), &mut ent(2)).expect("sealed"));
    let stored = server.names();
    server.delete_what_may_go(&after);
    assert_eq!(server.names(), stored);

    // Later Anna finds the old paper. It opens key 1, the new laptop makes the link, and then they go.
    let [paper, _] = &old.keys;
    let key_1 = open_one(&server.for_way(epoch(1), paper).expect("still there"), &named_1, paper.seal_secret()).expect("opens");
    let older = Older::Held { key: &key_1, named: &named_1 };
    let link = make_missing(&policy(), &after, &key_2, older, &server.names(), &new.signer(), &mut ent(3)).expect("sealed");
    assert_eq!(link.len(), 1);
    server.store(link);
    server.delete_what_may_go(&after);
    assert!(old.keys.iter().all(|way| server.for_way(epoch(1), way).is_none()));
}

#[test]
fn another_key_than_the_one_in_the_log_is_never_sealed() {
    let phone = device(2);
    let (key_1, named_1) = person_key(1);
    let (key_2, named_2) = person_key(2);
    let (other, named_3) = person_key(3);
    let set = ways(1);
    let after = person(&named_2, &[&phone], standing(&set, &[]));
    let make = |key: &KeyBundle, older: Older<'_>| {
        make_missing(&policy(), &after, key, older, &BTreeSet::new(), &phone.signer(), &mut ent(1)).err()
    };
    let mismatch = Some(StrongError::Key(KeyError::BundleMismatch));
    let not_next = Some(StrongError::Key(KeyError::NotNextEpoch));
    assert_eq!(make(&key_2, Older::Held { key: &key_1, named: &named_1 }), None);
    assert_eq!(make(&other, Older::Held { key: &key_1, named: &named_1 }), mismatch);
    assert_eq!(make(&key_2, Older::Held { key: &other, named: &named_1 }), mismatch);
    assert_eq!(make(&key_2, Older::Held { key: &other, named: &named_3 }), not_next);
    assert_eq!(make(&key_2, Older::First), not_next);
    // "A new key" that is the old one again would leave the stolen laptop in.
    let again = PersonKey { epoch: epoch(1), ..named_2.clone() };
    assert_eq!(make(&key_2, Older::Held { key: &key_2, named: &again }), not_next);
    // No random bytes, no envelope: the change is made whole or not at all.
    let whole = |random: &mut dyn Entropy| {
        let older = Older::Held { key: &key_1, named: &named_1 };
        make_missing(&policy(), &after, &key_2, older, &BTreeSet::new(), &phone.signer(), random)
    };
    let mut counted = ent(1);
    whole(&mut counted).expect("sealed");
    for most in [0, counted.drawn() / 2, counted.drawn() - 1] {
        assert!(matches!(whole(&mut FailingEntropy::after(most)), Err(StrongError::Entropy(_))));
    }
}
