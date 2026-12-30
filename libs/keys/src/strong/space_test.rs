//! The keys of a space: who opens which, what a planted key is worth, and which wraps are made. All keys are made
//! from fixed seeds.

use super::check::Expected;
use super::hierarchy::new_group_key;
use super::space::*;
use super::*;
use crate::ids::{Epoch, KeyId, SpaceId};
use crate::seam::{FailingEntropy, SeededEntropy};
use std::collections::BTreeSet;

struct Party {
    id: DeviceId,
    keys: StrongKeys,
    kem: KemPublic,
}

fn party(n: u8) -> Party {
    let bundle = KeyBundle::generate(&mut SeededEntropy::from_u64(u64::from(n))).expect("a bundle");
    let keys = StrongKeys::from_bundle(&bundle).expect("keys");
    let kem = keys.public().expect("public halves").kem;
    Party { id: DeviceId::from_bytes([n; 16]), keys, kem }
}

/// A space with its list and what the server has stored.
struct Plans {
    policy: Policy,
    anna: Party,
    list: Vec<NamedSpaceKey>,
    newest: SpaceKey,
    stored: Vec<KeyWrap>,
    ent: SeededEntropy,
}

impl Plans {
    /// The space with its first key, wrapped to these.
    fn new(receivers: &[&KemPublic]) -> Plans {
        let mut ent = SeededEntropy::from_u64(99);
        let newest = first_space_key(&SpaceId::from_bytes([9; 16]), &mut ent).expect("a key");
        let list = vec![NamedSpaceKey::of(&newest)];
        let mut plans = Plans { policy: Policy::strongest(), anna: party(1), list, newest, stored: Vec::new(), ent };
        plans.store(receivers, OlderKey::First);
        plans
    }

    fn now(&self, receivers: &[&KemPublic]) -> SpaceNow {
        let newest = *self.list.last().expect("a key");
        SpaceNow { newest, receivers: receivers.iter().map(|key| (*key).clone()).collect() }
    }

    fn names(&self) -> BTreeSet<WrapName> {
        self.stored.iter().map(|wrap| wrap.name).collect()
    }

    /// Makes the wraps that are missing and stores them. The answer is how many it made.
    fn store(&mut self, receivers: &[&KemPublic], older: OlderKey<'_>) -> usize {
        let now = self.now(receivers);
        let signer = Signer { device: &self.anna.id, keys: &self.anna.keys };
        let made = make_missing(&self.policy, &now, &self.newest, older, &self.names(), &signer, &mut self.ent).expect("wraps");
        let count = made.len();
        self.stored.extend(made);
        count
    }

    /// Somebody was taken out: the next key, for those who stay. `linked` as in a space where whoever comes later
    /// may read what is older.
    fn next(&mut self, receivers: &[&KemPublic], linked: bool) {
        let next = next_space_key(&self.newest, DedupChoice::Carry, &mut self.ent).expect("a key");
        let older = std::mem::replace(&mut self.newest, next);
        self.list.push(NamedSpaceKey::of(&self.newest));
        self.store(receivers, if linked { OlderKey::Linked(&older) } else { OlderKey::Unlinked });
    }

    fn open(&self, mine: &[&KemSecret]) -> Opened<SpaceKey> {
        open_space_keys(&self.policy, &self.list, &self.stored, mine).expect("keys")
    }

    /// The numbers of the keys that somebody opens.
    fn reach(&self, mine: &[&KemSecret]) -> Vec<u32> {
        let opened = self.open(mine);
        assert_eq!(opened.failed, vec![]);
        opened.keys.keys().map(|epoch| epoch.get()).collect()
    }
}

// ---- who opens what ----------------------------------------------------------------------------------------

#[test]
fn a_new_space_opens_for_a_device_a_person_and_the_people_of_a_group() {
    let (bob, eve) = (party(2), party(3));
    let (sales, key_of_sales) = new_group_key(STRONG_SUITE, &mut SeededEntropy::from_u64(7)).expect("a group key");
    let plans = Plans::new(&[&bob.kem, &sales]);
    assert_eq!(plans.stored.len(), 2);
    for me in [bob.keys.kem_secret(), &key_of_sales] {
        let opened = plans.open(&[me]);
        let key = &opened.keys[&Epoch::FIRST];
        assert_eq!(key.to_plaintext().expose(), plans.newest.to_plaintext().expose());
    }
    assert_eq!(plans.reach(&[eve.keys.kem_secret()]), Vec::<u32>::new());
}

#[test]
fn one_wrap_opens_the_whole_past_and_without_links_only_the_newest_key() {
    let (bob, carol) = (party(2), party(3));
    for (linked, carols) in [(true, vec![1, 2, 3]), (false, vec![3])] {
        let mut plans = Plans::new(&[&bob.kem]);
        plans.next(&[&bob.kem], linked);
        plans.next(&[&bob.kem, &carol.kem], linked);
        assert_eq!(plans.reach(&[carol.keys.kem_secret()]), carols, "linked: {linked}");
        assert_eq!(plans.reach(&[bob.keys.kem_secret()]), vec![1, 2, 3]);
    }
}

#[test]
fn who_was_taken_out_opens_no_later_key() {
    let people: Vec<Party> = (10..16).map(party).collect();
    for seed in 0..12u64 {
        let mut dice = SeededEntropy::from_u64(1_000 + seed);
        let mut roll = || {
            let mut byte = [0u8; 1];
            dice.fill(&mut byte).expect("a byte");
            usize::from(byte[0])
        };
        let mut inside: BTreeSet<usize> = (0..people.len()).collect();
        let all: Vec<&KemPublic> = people.iter().map(|one| &one.kem).collect();
        let mut plans = Plans::new(&all);
        // The last key that each of them got.
        let mut last = vec![1u32; people.len()];
        for _ in 0..4 {
            let who = roll() % people.len();
            if !inside.remove(&who) {
                inside.insert(who);
            }
            let receivers: Vec<&KemPublic> = inside.iter().map(|n| &people[*n].kem).collect();
            plans.next(&receivers, true);
            for n in &inside {
                last[*n] = plans.newest.epoch.get();
            }
        }
        for (n, one) in people.iter().enumerate() {
            let reach = plans.reach(&[one.keys.kem_secret()]);
            assert_eq!(reach, (1..=last[n]).collect::<Vec<_>>(), "seed {seed}, person {n}");
        }
    }
}

#[test]
fn who_waits_for_a_wrap_of_the_newest_key_still_reads_what_is_old() {
    // Bob's own key was due when key 2 was made, so there is no wrap for him.
    let (bob, carol) = (party(2), party(3));
    let mut plans = Plans::new(&[&bob.kem, &carol.kem]);
    plans.next(&[&carol.kem], true);
    assert_eq!(plans.reach(&[bob.keys.kem_secret()]), vec![1]);
    // His new key gets the wrap, and with it he reads everything.
    let new = party(20);
    assert_eq!(plans.store(&[&carol.kem, &new.kem], OlderKey::Stored), 1);
    assert_eq!(plans.reach(&[new.keys.kem_secret()]), vec![1, 2]);
}

// ---- keys that do not count --------------------------------------------------------------------------------

#[test]
fn a_key_that_the_list_does_not_name_is_refused() {
    // Eve was taken out. She knows key 1, makes a key 2 of her own and has it put beside the good wraps.
    let (bob, eve) = (party(2), party(3));
    let mut plans = Plans::new(&[&bob.kem, &eve.kem]);
    let hers = next_space_key(&plans.newest, DedupChoice::Carry, &mut SeededEntropy::from_u64(5)).expect("a key");
    let now = SpaceNow { newest: NamedSpaceKey::of(&hers), receivers: vec![bob.kem.clone()] };
    let signer = Signer { device: &eve.id, keys: &eve.keys };
    let ent = &mut SeededEntropy::from_u64(6);
    let planted = make_missing(&plans.policy, &now, &hers, OlderKey::Linked(&plans.newest), &BTreeSet::new(), &signer, ent).expect("wraps");

    // No entry names a key 2 yet: her wraps are left aside.
    let of_key_1 = plans.stored.clone();
    plans.stored.extend(planted.clone());
    assert_eq!(plans.reach(&[bob.keys.kem_secret()]), vec![1]);

    // Now the list names the real one, and hers says about itself that another key is inside.
    plans.stored = of_key_1.clone();
    plans.next(&[&bob.kem], true);
    let real = std::mem::replace(&mut plans.stored, of_key_1);
    plans.stored.extend(planted);
    let opened = plans.open(&[bob.keys.kem_secret()]);
    assert_eq!(opened.keys.keys().copied().collect::<Vec<_>>(), vec![Epoch::FIRST]);
    let [failed] = opened.failed.as_slice() else { panic!("{:?}", opened.failed) };
    assert_eq!((failed.made_by, &failed.why), (eve.id, &StrongError::CtxMismatch));
    // With the good ones beside them, he has everything.
    plans.stored.extend(real);
    assert_eq!(plans.open(&[bob.keys.kem_secret()]).keys.len(), 2);
}

/// Eve makes the wraps of key 2. Here is her own key, in an envelope that says "the key 2 that the list names".
#[test]
fn an_envelope_that_lies_about_the_key_inside_names_the_device_that_made_it() {
    let (bob, eve) = (party(2), party(3));
    let mut plans = Plans::new(&[&bob.kem, &eve.kem]);
    let hers = next_space_key(&plans.newest, DedupChoice::Carry, &mut SeededEntropy::from_u64(5)).expect("a key");
    plans.next(&[&bob.kem, &eve.kem], true);
    let signer = Signer { device: &eve.id, keys: &eve.keys };
    let to_bob = WrapName::Key { epoch: hers.epoch, to: KeyId::of_kem(&bob.kem) };
    for bad in plans.stored.iter_mut().filter(|wrap| wrap.name == to_bob) {
        let ctx = plans.list[1].ctx(&to_bob);
        let target = Target { to: &bob.kem, ctx: &ctx };
        bad.envelope = wrap(&plans.policy, &target, hers.to_plaintext().expose(), &signer, &mut SeededEntropy::from_u64(6)).expect("sealed");
    }
    let opened = plans.open(&[bob.keys.kem_secret()]);
    assert_eq!(opened.keys.keys().copied().collect::<Vec<_>>(), vec![Epoch::FIRST]);
    let why = StrongError::Key(KeyError::BundleMismatch);
    assert_eq!(opened.failed, vec![WrapFailed { name: to_bob, made_by: eve.id, why }]);
}

#[test]
fn a_good_older_key_goes_to_a_later_key_when_its_link_is_bad() {
    // Eve made key 2, and what she sealed to it as "key 1" is some other key.
    let (bob, eve, carol) = (party(2), party(3), party(4));
    let mut plans = Plans::new(&[&bob.kem, &eve.kem]);
    let key_1 = plans.newest.duplicate();
    plans.next(&[&bob.kem, &eve.kem], true);
    let other = SpaceKey::generate(&plans.list[0].space, Epoch::FIRST, DedupChoice::Fresh, None, &mut SeededEntropy::from_u64(5)).expect("a key");
    let (link_key, _) = kem_of(&plans.newest.chain_secret()).expect("the key of the link");
    let link = WrapName::Older { epoch: Epoch::FIRST, to: KeyId::of_kem(&link_key) };
    let signer = Signer { device: &eve.id, keys: &eve.keys };
    for bad in plans.stored.iter_mut().filter(|wrap| wrap.name == link) {
        let ctx = plans.list[0].ctx(&link);
        let target = Target { to: &link_key, ctx: &ctx };
        bad.envelope = wrap(&plans.policy, &target, other.to_plaintext().expose(), &signer, &mut SeededEntropy::from_u64(6)).expect("sealed");
    }

    // Bob has key 1 from his own wrap, and is told all the same.
    let opened = plans.open(&[bob.keys.kem_secret()]);
    assert_eq!(opened.keys.len(), 2);
    assert_eq!(opened.failed.iter().map(|bad| (bad.name, bad.made_by)).collect::<Vec<_>>(), vec![(link, eve.id)]);

    // Eve is out. Bob makes key 3, links key 2 to it, and key 1 as well.
    plans.next(&[&bob.kem], true);
    assert_eq!(plans.store(&[&bob.kem], OlderKey::Linked(&key_1)), 1);
    // Carol comes and reads the whole past.
    plans.store(&[&bob.kem, &carol.kem], OlderKey::Stored);
    let opened = plans.open(&[carol.keys.kem_secret()]);
    assert_eq!(opened.keys.len(), 3);
    assert_eq!(opened.keys[&Epoch::FIRST].key_id(), key_1.key_id());
}

#[test]
fn a_wrap_opens_only_as_the_key_that_it_names() {
    let bob = party(2);
    let mut plans = Plans::new(&[&bob.kem]);
    plans.next(&[&bob.kem], true);
    let me = bob.keys.kem_secret();
    let wrap = plans.stored.last().expect("a wrap").clone();
    let real = plans.list[1];
    let open = |named: NamedSpaceKey| open_space_keys(&plans.policy, &[named], std::slice::from_ref(&wrap), &[me]).expect("keys");
    assert_eq!(open(real).keys.len(), 1);
    let elsewhere = NamedSpaceKey { space: SpaceId::from_bytes([8; 16]), ..real };
    let another = NamedSpaceKey { id: plans.list[0].id, ..real };
    for other in [elsewhere, another] {
        let opened = open(other);
        assert_eq!(opened.keys.len(), 0);
        assert_eq!(opened.failed.iter().map(|failed| &failed.why).collect::<Vec<_>>(), vec![&StrongError::CtxMismatch]);
    }
}

// ---- making wraps ------------------------------------------------------------------------------------------

#[test]
fn every_wrap_passes_the_check_of_the_server_and_fits_into_a_message() {
    let (bob, carol) = (party(2), party(3));
    let mut plans = Plans::new(&[&bob.kem]);
    plans.next(&[&bob.kem, &carol.kem], true);
    assert_eq!(plans.stored.len(), 1 + 3, "one link, and one wrap for each");
    let keys = plans.anna.keys.public().expect("public").verify;
    for wrap in &plans.stored {
        let named = plans.list.iter().find(|key| key.epoch == wrap.name.epoch()).expect("a key of the list");
        let (ctx, to) = (named.ctx(&wrap.name), wrap.name.to());
        let expected = Expected { ctx: &ctx, to: &to, signer: &plans.anna.id, keys: &keys };
        assert_eq!(wrap.envelope.check(&plans.policy, &expected), Ok(()));
        assert!(wrap.envelope.to_bytes().len() <= ENVELOPE_MOST);
    }
}

#[test]
fn a_wrap_that_comes_later_is_the_only_one_that_is_made() {
    let (bob, carol) = (party(2), party(3));
    let mut plans = Plans::new(&[&bob.kem]);
    plans.next(&[&bob.kem], true);
    assert_eq!(plans.store(&[&bob.kem, &carol.kem], OlderKey::Stored), 1);
    assert_eq!(plans.store(&[&bob.kem, &carol.kem], OlderKey::Stored), 0);
    assert_eq!(plans.reach(&[carol.keys.kem_secret()]), vec![1, 2]);
}

#[test]
fn a_failed_random_source_makes_no_key_and_no_wrap() {
    let (anna, bob, carol) = (party(1), party(2), party(3));
    let policy = Policy::strongest();
    let space = SpaceId::from_bytes([9; 16]);
    let first = first_space_key(&space, &mut SeededEntropy::from_u64(1)).expect("a key");
    let signer = Signer { device: &anna.id, keys: &anna.keys };
    let attempt = |bytes: usize| {
        let mut ent = FailingEntropy::after(bytes);
        let next = next_space_key(&first, DedupChoice::Fresh, &mut ent)?;
        let receivers = vec![bob.kem.clone(), carol.kem.clone()];
        let now = SpaceNow { newest: NamedSpaceKey::of(&next), receivers };
        make_missing(&policy, &now, &next, OlderKey::Linked(&first), &BTreeSet::new(), &signer, &mut ent)
    };
    let mut bytes = 0;
    while let Err(why) = attempt(bytes) {
        let of_the_source = matches!(why, StrongError::Entropy(_) | StrongError::Key(KeyError::Entropy(_)));
        assert!(of_the_source, "{bytes}: {why:?}");
        bytes += 24;
        assert!(bytes < 4_000, "it never has enough");
    }
    assert!(bytes > 64);
    assert_eq!(attempt(bytes).map(|made| made.len()), Ok(3));
}

#[test]
fn a_key_that_does_not_fit_the_list_or_the_one_before_is_refused() {
    let (anna, bob) = (party(1), party(2));
    let mut plans = Plans::new(&[&bob.kem]);
    let first = plans.newest.duplicate();
    plans.next(&[&bob.kem], true);
    let second = plans.newest.duplicate();
    plans.next(&[&bob.kem], true);
    let third = &plans.newest;
    let now = plans.now(&[&bob.kem]);
    let signer = Signer { device: &anna.id, keys: &anna.keys };
    let refusal = |key: &SpaceKey, older: OlderKey<'_>| {
        // The source has no byte to give: it is refused before anything is drawn.
        let made = make_missing(&plans.policy, &now, key, older, &BTreeSet::new(), &signer, &mut FailingEntropy::after(0));
        made.err()
    };
    let (other_key, wrong_order) = (Some(StrongError::Key(KeyError::BundleMismatch)), Some(StrongError::Key(KeyError::NotNextEpoch)));
    assert_eq!(refusal(&second, OlderKey::Linked(&first)), other_key);
    assert_eq!(refusal(third, OlderKey::First), wrong_order);
    assert_eq!(refusal(third, OlderKey::Linked(third)), wrong_order);
    let of_another_space = first_space_key(&SpaceId::from_bytes([8; 16]), &mut SeededEntropy::from_u64(3)).expect("a key");
    assert_eq!(refusal(third, OlderKey::Linked(&of_another_space)), Some(StrongError::Key(KeyError::WrongSpace)));
}
