//! The key of a person when it changes: a burned laptop, a stolen one, a new code, a power cut after
//! every step. `Server` keeps only envelopes; what the team log says after an entry is a
//! [`Person`]. The other half of the story, with the entries and a node, is in the enrolment.

use std::collections::BTreeSet;

use azul_crypto::sig::{sign, verify};

use super::person::*;
use super::recovery::*;
use super::*;
use crate::ids::{AccountId, ChainSeq, Epoch, KeyId, MemberId};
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

/// Every device that ever stood in the log. An envelope is looked up at the place of its entry, where
/// the laptop that burned later still counted.
fn log_of(devices: &[&Laptop]) -> MapStrongDirectory {
    let mut dir = MapStrongDirectory::new();
    for device in devices {
        dir.insert_active(device.id, device.keys.public().expect("public").verify);
    }
    dir
}

/// Key `number` of Anna, and what the log says about it.
fn person_key(number: u32) -> (KeyBundle, PersonKey) {
    let bundle = KeyBundle::generate(&mut ent(2000 + u64::from(number))).expect("a bundle");
    let keys = StrongKeys::from_bundle(&bundle).and_then(|keys| keys.public()).expect("public");
    (bundle, PersonKey { epoch: epoch(number), keys, since: ChainSeq::new(u64::from(number)) })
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
    Person { member: anna(), key: key.clone(), devices: devices.iter().map(|device| device.in_the_log()).collect(), ways }
}

#[derive(Clone, Default)]
struct Server(BTreeMap<WrapName, StrongEnvelope>);

impl Server {
    fn store(&mut self, wraps: Vec<PersonWrap>) {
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

    fn for_way(&self, number: Epoch, keys: &WayKeys) -> Option<&StrongEnvelope> {
        let to = KeyId::of_kem(&keys.public().expect("public").seal);
        self.0.get(&WrapName::Key { epoch: number, to })
    }

    fn for_device(&self, number: Epoch, device: &Laptop) -> Option<&StrongEnvelope> {
        self.0.get(&WrapName::Key { epoch: number, to: KeyId::of_kem(&device.in_the_log().kem) })
    }
}

/// The key of a space, sealed to a key of Anna.
fn plans(key: &PersonKey, by: &Laptop) -> StrongEnvelope {
    let ctx = Ctx::space_epoch(&SpaceId::from_bytes([9; 16]), key.epoch);
    wrap(&policy(), &Target { to: &key.keys.kem, ctx: &ctx }, b"the key of the space", &by.signer(), &mut ent(77)).expect("sealed")
}

fn opens_plans(sealed: &StrongEnvelope, with: &KeyBundle, dir: &MapStrongDirectory) -> bool {
    let keys = StrongKeys::from_bundle(with).expect("keys");
    open(&policy(), sealed, &keys, sealed.ctx(), dir, VerifyAt::Now).is_ok_and(|plain| plain.as_slice() == b"the key of the space")
}

/// Walks from `newest` down the links to key 1. `history` is what the log says about each key.
fn all_keys(server: &Server, newest: KeyBundle, named: &PersonKey, history: &[&PersonKey], dir: &MapStrongDirectory) -> Vec<KeyBundle> {
    let mut keys = vec![newest];
    let mut at = named.epoch;
    while let Some(before) = at.prev() {
        let link = server.0.get(&WrapName::Older { epoch: before }).expect("a link");
        let older = history.iter().find(|key| key.epoch == before).expect("the log names it");
        let newer = keys.last().expect("a key");
        let key = open_older(&policy(), link, newer, &anna(), older, dir, VerifyAt::Now).expect("the link opens");
        keys.push(key);
        at = before;
    }
    keys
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
    let at_the_time = log_of(&[&laptop]);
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
    let key_1 = open_with_way(&policy(), sealed, &way, &named_1.keys, &at_the_time, VerifyAt::ChainSeq(named_1.since)).expect("the key of Anna");
    assert!(opens_plans(&old_plans, &key_1, &at_the_time));

    // Its first change: a new key and a new set of ways, in one step.
    let (key_2, named_2) = person_key(2);
    let second = ways(2);
    let day_3 = person(&named_2, &[&new], standing(&second, &[]));
    let older = Older::Held { key: &key_1, named: &named_1 };
    server.store(make_missing(&policy(), &day_3, &key_2, older, &server.names(), &new.signer(), &mut ent(3)).expect("sealed"));
    server.delete_what_may_go(&day_3);

    // The new laptop reads the old files and the new ones. So does the new paper, without the laptop.
    let dir = log_of(&[&device(1), &new]);
    let new_plans = plans(&named_2, &new);
    let on_the_laptop = open_on_device(&policy(), server.for_device(epoch(2), &new).expect("an envelope"), &new.keys, &anna(), &named_2, &dir, VerifyAt::Now).expect("opens");
    let [new_paper, new_contacts] = &second.keys;
    let with = |way: &WayKeys| open_with_way(&policy(), server.for_way(epoch(2), way).expect("an envelope"), way, &named_2.keys, &dir, VerifyAt::Now).expect("opens");
    for newest in [on_the_laptop, with(new_paper), with(new_contacts)] {
        let keys = all_keys(&server, newest, &named_2, &[&named_1], &dir);
        assert!(opens_plans(&new_plans, &keys[0], &dir));
        assert!(opens_plans(&old_plans, &keys[1], &dir));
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
        Store(PersonWrap),
        TheEntryCounts,
        Delete(WrapName),
    }
    // Anna has a laptop and a phone. The laptop is stolen; the phone takes it out and makes key 2 and a
    // new set of ways that counts at once.
    let (laptop, phone) = (device(1), device(2));
    let dir = log_of(&[&laptop, &phone]);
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
    assert_eq!(gone.len(), 4, "key 1 for the laptop, the phone, the old paper and the old contacts");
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
        let mut opened = vec![open_on_device(&policy(), server.for_device(named.epoch, &phone).expect("for the phone"), &phone.keys, &anna(), named, &dir, VerifyAt::Now)];
        opened.extend(ways.keys.iter().map(|way| open_with_way(&policy(), server.for_way(named.epoch, way).expect("for the way"), way, &named.keys, &dir, VerifyAt::Now)));
        for newest in opened {
            let keys = all_keys(&server, newest.expect("the newest key"), named, &[&named_1], &dir);
            assert!(opens_plans(&old_plans, keys.last().expect("key 1"), &dir), "after step {cut}");
        }
        // Deleting goes on from here and never takes something that is still needed.
        let MayGo::These(rest) = may_go(person, &server.names()) else { panic!("after step {cut}") };
        if person.key.epoch == epoch(1) {
            assert!(rest.is_empty(), "the entry does not count yet, so all of the old ones stay");
        } else {
            server.delete_what_may_go(person);
            assert_eq!(server.0.len(), 4, "key 2 for the phone and the two ways, and the link");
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
fn after_a_new_code_the_old_one_opens_nothing() {
    // Anna lost the paper in the train and made a new one. This server is hacked and keeps every old envelope.
    let phone = device(2);
    let dir = log_of(&[&phone]);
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
    for (name, envelope) in &hacked.0 {
        let opened = open_with_way(&policy(), envelope, &finder, &named_2.keys, &dir, VerifyAt::Now);
        assert!(opened.is_err(), "{name:?}");
    }
    // The envelope from before still opens key 1: that is what he could read before. Key 1 opens neither
    // the new key of the space nor the link, which goes from key 2 to key 1 and not back.
    let from_before = hacked.for_way(epoch(1), &finder).expect("the hacked server kept it");
    let key_1 = open_with_way(&policy(), from_before, &finder, &named_1.keys, &dir, VerifyAt::Now).expect("opens");
    assert!(!opens_plans(&new_plans, &key_1, &dir));
    let link = &hacked.0[&WrapName::Older { epoch: epoch(1) }];
    assert!(open_older(&policy(), link, &key_1, &anna(), &named_1, &dir, VerifyAt::Now).is_err());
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
    dir: MapStrongDirectory,
    named: [PersonKey; 2],
    out: Laptop,
    phone: Laptop,
}

fn one_is_out() -> OneIsOut {
    let (out, phone) = (device(1), device(2));
    let dir = log_of(&[&out, &phone]);
    let (key_1, named_1) = person_key(1);
    let (key_2, named_2) = person_key(2);
    let set = ways(1);
    let before = person(&named_1, &[&out, &phone], standing(&set, &[]));
    let after = person(&named_2, &[&phone], standing(&set, &[]));
    let mut server = Server::default();
    server.store(make_missing(&policy(), &before, &key_1, Older::First, &server.names(), &out.signer(), &mut ent(1)).expect("sealed"));
    let older = Older::Held { key: &key_1, named: &named_1 };
    server.store(make_missing(&policy(), &after, &key_2, older, &server.names(), &phone.signer(), &mut ent(2)).expect("sealed"));
    OneIsOut { server, dir, named: [named_1, named_2], out, phone }
}

/// What the device that is out has, with every envelope that it can open and every link from there.
fn has_only_the_first_key(now: &OneIsOut) {
    let [named_1, named_2] = &now.named;
    let mut opened = 0;
    let mut has = None;
    for envelope in now.server.0.values() {
        for named in &now.named {
            if let Ok(key) = open_on_device(&policy(), envelope, &now.out.keys, &anna(), named, &now.dir, VerifyAt::Now) {
                assert_eq!(named.epoch, epoch(1));
                opened += 1;
                has = Some(key);
            }
        }
    }
    assert_eq!(opened, 1, "the envelope from before, which it had already");
    let key_1 = has.expect("key 1");
    assert!(opens_plans(&plans(named_1, &now.phone), &key_1, &now.dir), "what it could read before");
    assert!(!opens_plans(&plans(named_2, &now.phone), &key_1, &now.dir), "what is written after the new key");
    for envelope in now.server.0.values() {
        for named in &now.named {
            assert!(open_older(&policy(), envelope, &key_1, &anna(), named, &now.dir, VerifyAt::Now).is_err());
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
    assert!(open_on_device(&policy(), sealed, &now.phone.keys, &anna(), named_2, &now.dir, VerifyAt::Now).is_ok());
    assert!(now.server.for_device(epoch(2), &now.out).is_none());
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
    let dir = log_of(&[&phone]);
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
        let newest = open_with_way(&policy(), server.for_way(epoch(2), way).expect("an envelope"), way, &named_2.keys, &dir, VerifyAt::Now).expect("opens");
        let keys = all_keys(server, newest, &named_2, &[&named_1], &dir);
        assert!(opens_plans(&old_plans, &keys[1], &dir));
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

#[test]
fn a_thief_who_seals_rubbish_to_the_paper_does_not_close_it() {
    // The thief has Anna's phone. He makes a new key and puts another key into the envelope for the paper.
    let (laptop, phone) = (device(1), device(2));
    let dir = log_of(&[&laptop, &phone]);
    let (key_1, named_1) = person_key(1);
    let (key_2, named_2) = person_key(2);
    let set = ways(1);
    let before = person(&named_1, &[&laptop, &phone], standing(&set, &[]));
    let after = person(&named_2, &[&phone], standing(&set, &[]));
    let mut server = Server::default();
    server.store(make_missing(&policy(), &before, &key_1, Older::First, &server.names(), &laptop.signer(), &mut ent(1)).expect("sealed"));
    let old_plans = plans(&named_1, &laptop);
    let older = Older::Held { key: &key_1, named: &named_1 };
    server.store(make_missing(&policy(), &after, &key_2, older, &server.names(), &phone.signer(), &mut ent(2)).expect("sealed"));
    let [paper, _] = &set.keys;
    let to = paper.public().expect("public");
    let (rubbish, _) = person_key(99);
    let envelope = seal_to_way(&policy(), &rubbish, &anna(), &to, &phone.signer(), &mut ent(3)).expect("sealed");
    server.0.insert(WrapName::Key { epoch: epoch(2), to: KeyId::of_kem(&to.seal) }, envelope);
    server.delete_what_may_go(&after);

    // The paper sees that this is not the key in the log, and the one from before is still there.
    let bad = open_with_way(&policy(), server.for_way(epoch(2), paper).expect("the rubbish"), paper, &named_2.keys, &dir, VerifyAt::Now);
    assert_eq!(bad.err(), Some(StrongError::Key(KeyError::BundleMismatch)));
    let good = open_with_way(&policy(), server.for_way(epoch(1), paper).expect("from before"), paper, &named_1.keys, &dir, VerifyAt::Now).expect("opens");
    assert!(opens_plans(&old_plans, &good, &dir));
    // The devices do not need the older one: they have the link.
    assert!(server.for_device(epoch(1), &phone).is_none());
}

#[test]
fn a_device_that_never_had_the_older_key_makes_no_link_and_the_old_envelopes_stay() {
    // The laptop burned, and a second owner let the new one in at once. It never saw key 1.
    let (laptop, new) = (device(1), device(2));
    let dir = log_of(&[&laptop, &new]);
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
    let key_1 = open_with_way(&policy(), server.for_way(epoch(1), paper).expect("still there"), paper, &named_1.keys, &dir, VerifyAt::Now).expect("opens");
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
