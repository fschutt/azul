//! A space whose only manager is gone gets a new one from an owner of the account, who never was in it. Every entry here is
//! a real one, signed with real keys, and the lists are read as a device reads them.

use std::{collections::BTreeSet, sync::Arc};

use azlin_chain::Restores;
use azlin_client::{
    enroll::{
        remove_member, Inside, InvitedAs, Needs, NewAccount, NewInvitation, NewPerson, OwnDevice,
        SeenAnswer, Sooner,
    },
    new_keys::{
        names::{EntryNames, Name},
        JustRead,
    },
    signed_in::{
        names_manager, orders::NoOrder, MemberList, NewManager, NewSpace, NoSpaceKey, NotNamed,
        OpensWith, RightChange, SharedAs, SharedWith, SpaceKeys, TeamLog, Who,
    },
};
use azlin_keys::{
    strong::{recovery::WayForm, KeyBundle, StrongKeys},
    EntropyError,
};
use azlin_seams::{
    sim::Rng, AccountKind, ChainSeq, Entropy, Epoch, KeyId, MemberId, SpaceId, Stamp,
};
use azlin_spaces::{
    write_entry, EntryText, GrantRole, Grantee, SpaceKind, SpaceOp, SpaceOpName, SpaceRefusal,
    SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::TrustedKeys;
use azlin_wire::{
    values::{List, Signatures, SpaceEntryBytes},
    verbs::{
        GrantSet, MissingWrap, SpaceEntry, SpaceRow, TeamChange, TeamRow, WrapKind, WrappedKey,
    },
};

const PLANS: SpaceId = SpaceId::from_bytes([0x51; 16]);
const A_DAY: u64 = 24 * 60 * 60;

/// Random bytes that are the same in each run.
struct Drawn(Rng);

impl Entropy for Drawn {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        self.0.fill_bytes(out);
        Ok(())
    }
}

fn drawn(seed: u64) -> Drawn {
    Drawn(Rng::new(seed))
}

fn at(seconds: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + seconds)
}

/// Anna's account, and "Plans" in it, as the servers have them.
struct Account {
    anna: NewAccount,
    team: Vec<TeamRow>,
    plans: Vec<SpaceRow>,
    wraps: Vec<WrappedKey>,
}

/// The people in the account beside Anna.
struct People {
    /// He writes in "Plans".
    bob: NewPerson,
    /// She is not in it.
    carol: NewPerson,
    /// He has made "Plans", and he alone manages it.
    dave: NewPerson,
}

fn number_of(person: &NewPerson) -> MemberId {
    person.invitation().member
}

impl Account {
    fn new() -> (Account, People) {
        let name = EntryNames::Person {
            name: Name::new("Anna").unwrap(),
            mail: None,
            device: None,
        };
        let anna = NewAccount::draw(AccountKind::Family, &name, at(0), &mut drawn(1)).unwrap();
        let first = anna.first_change(WayForm::ForTests, &mut drawn(2)).unwrap();
        let mut account = Account {
            anna,
            team: Vec::new(),
            plans: Vec::new(),
            wraps: Vec::new(),
        };
        account.takes(&first, at(0));
        let people = People {
            bob: account.lets_in(10, at(10)),
            carol: account.lets_in(20, at(20)),
            dave: account.lets_in(30, at(30)),
        };

        let (log, by) = (account.log(at(100)), people.dave.first_device());
        let plans = NewSpace::make(PLANS, SpaceKind::Shared, &log, by, at(100), &mut drawn(3));
        let plans = plans.unwrap();
        account.plans_takes(
            &plans.change().entry,
            plans.change().keys.as_slice(),
            at(100),
        );
        account.is_given(
            &people.dave,
            number_of(&people.bob),
            SharedAs::Editor,
            at(200),
        );
        (account, people)
    }

    fn takes(&mut self, change: &TeamChange, time: Stamp) {
        for entry in change.entries.as_slice() {
            let seq = ChainSeq::new(self.team.len() as u64);
            let entry = entry.clone();
            self.team.push(TeamRow { seq, time, entry });
        }
    }

    fn plans_takes(&mut self, entry: &SpaceEntry, keys: &[WrappedKey], time: Stamp) {
        let seq = ChainSeq::new(self.plans.len() as u64);
        let entry = entry.clone();
        self.plans.push(SpaceRow { seq, time, entry });
        self.wraps.extend_from_slice(keys);
    }

    /// Both lists, read to their end with a head that was signed at that time.
    fn log(&self, now: Stamp) -> TeamLog {
        let mut log = TeamLog::new(self.anna.account(), TrustedKeys::none());
        log.take(&self.team, now).unwrap();
        log
    }

    fn list(&self, now: Stamp) -> MemberList {
        let log = self.log(now);
        let mut list = MemberList::new(PLANS, &log);
        list.take(&self.plans, &log, now).unwrap();
        list
    }

    /// What Anna's phone does with the log.
    fn anna_does<T>(&self, now: Stamp, does: impl FnOnce(&Inside<'_>) -> T) -> T {
        does(&Inside::of(&self.log(now), self.anna.first_device(), now).unwrap())
    }

    /// What this device does with both lists.
    fn reads<T>(&self, by: &OwnDevice, now: Stamp, does: impl FnOnce(&JustRead<'_>) -> T) -> T {
        let (log, list) = (self.log(now), self.list(now));
        let restores = Arc::new(Restores::new());
        does(&JustRead::of(&log, &list, restores, by, now).unwrap())
    }

    /// Anna invites somebody, compares the words, and he comes in.
    fn lets_in(&mut self, seed: u64, now: Stamp) -> NewPerson {
        let ent = &mut drawn(seed);
        let new = NewInvitation::draw(InvitedAs::Member, BTreeSet::new(), ent).unwrap();
        let change = self.anna_does(now, |inside| new.change(inside, ent).unwrap());
        self.takes(&change, now);
        let invitation = new.invitation(&self.log(now).at(now)).unwrap();
        let person = NewPerson::draw(invitation, ent).unwrap();
        let answer = person.answer().unwrap().squares().unwrap().join("\n");
        let compared = SeenAnswer::from_text(&answer).unwrap().same_words();
        let welcome = self.anna_does(now, |inside| compared.welcome(inside, ent).unwrap());
        let change = person.change(&welcome, WayForm::ForTests, ent).unwrap();
        self.takes(&change, now);
        person
    }

    /// Dave leaves the company, and Anna takes him out.
    fn loses(&mut self, person: &NewPerson, now: Stamp) {
        let change = self.anna_does(now, |inside| {
            let order = remove_member(&number_of(person), inside, &mut drawn(40)).unwrap();
            order.change(inside).unwrap()
        });
        self.takes(&change, now);
    }

    /// The keys of "Plans" that this person opens with these envelopes.
    fn opens(&self, by: &NewPerson, wraps: &[WrappedKey], now: Stamp) -> SpaceKeys {
        let person = OpensWith::new(number_of(by), [by.person()]).unwrap();
        SpaceKeys::open(self.list(now).state(), &person, wraps, now).unwrap()
    }

    /// A manager gives somebody a right in "Plans", with the key.
    fn is_given(&mut self, by: &NewPerson, to: MemberId, role: SharedAs, now: Stamp) {
        let keys = self.opens(by, &self.wraps, now);
        let device = by.first_device();
        let change = self.reads(device, now, |lists| {
            let to = SharedWith::Member(to);
            RightChange::gives(lists, &keys, to, role, &mut drawn(41)).unwrap()
        });
        let entry = self.signs(device, change.op, now);
        self.plans_takes(&entry, &change.keys, now);
    }

    /// Anna sends the order that names a manager, and the servers take it.
    fn anna_sends(&mut self, order: &NewManager, now: Stamp) {
        let order = self.reads(self.anna.first_device(), now, |lists| {
            order.order(lists).unwrap()
        });
        assert_eq!(order.ask(), GrantSet { space: PLANS });
        assert!(order.change().keys.as_slice().is_empty());
        self.plans_takes(&order.change().entry, &[], now);
    }

    fn signs(&self, by: &OwnDevice, op: SpaceOp, now: Stamp) -> SpaceEntry {
        let last = self.list(now).place().unwrap();
        let text = EntryText {
            space: PLANS,
            seq: last.seq.next().unwrap(),
            prev: last.hash,
            epoch: last.restores,
            signer: by.id(),
            team: self.log(now).place().unwrap(),
            op,
        };
        let written = write_entry(&text).unwrap();
        let key = by.signing_key().unwrap();
        let signatures = key.sign(&SPACE_CHAIN_DOMAIN, &written, &mut drawn(42));
        SpaceEntry {
            entry: SpaceEntryBytes::new(text.preimage().unwrap()).unwrap(),
            signatures: Signatures::new(signatures.unwrap().as_bytes().to_vec()).unwrap(),
            cosigners: List::new(Vec::new()).unwrap(),
            passkeys: List::new(Vec::new()).unwrap(),
        }
    }

    /// Whether this person manages "Plans" then.
    fn is_managed_by(&self, person: &NewPerson, now: Stamp) -> bool {
        let (log, list) = (self.log(now), self.list(now));
        let restores = Arc::new(Restores::new());
        let who = Who::new(&log, &list, restores, now).unwrap();
        let grant = who
            .list()
            .state()
            .grant(&Grantee::Member(number_of(person)));
        grant.is_some_and(|grant| grant.is_active() && grant.role == GrantRole::Manager)
    }
}

/// The name of the key to which something for this person is sealed.
fn sealed_to(person: &KeyBundle) -> KeyId {
    let keys = StrongKeys::from_bundle(person).unwrap();
    KeyId::of_kem(&keys.public().unwrap().kem)
}

/// Dave alone managed "Plans", and he is gone. Anna owns the account and has never been in the space, so she has no key of
/// it. She can name Carol all the same.
#[test]
fn an_admin_names_a_manager_without_the_key() {
    let (mut account, people) = Account::new();
    let carol = number_of(&people.carol);
    let names = |account: &Account, by: &OwnDevice, now| {
        account.reads(by, now, |lists| names_manager(lists, carol, &mut drawn(50)))
    };
    let no_manager = NotNamed::Order(NoOrder::Refused(SpaceRefusal::NotAManager {
        op: SpaceOpName::Grant,
    }));
    let annas = account.anna.first_device();
    // As long as Dave is there the space is his. He gives the key along, and that is another order.
    assert_eq!(names(&account, annas, at(300)).unwrap_err(), no_manager);
    let dave = names(&account, people.dave.first_device(), at(300));
    assert_eq!(dave.unwrap_err(), NotNamed::ManagesItself);

    account.loses(&people.dave, at(400));
    let bobs = people.bob.first_device();
    assert_eq!(names(&account, bobs, at(500)).unwrap_err(), no_manager);
    let order = names(&account, account.anna.first_device(), at(500)).unwrap();
    let in_a_day = Needs::Time {
        until: at(500 + A_DAY),
        sooner: Sooner::WithPasskeys,
    };
    let (needs, passkeys) = account.reads(account.anna.first_device(), at(500), |lists| {
        (order.needs(lists), order.passkeys(lists))
    });
    assert_eq!(needs, Ok(in_a_day));
    assert!(passkeys.is_empty(), "she has set up none");

    account.anna_sends(&order, at(500));
    assert!(!account.is_managed_by(&people.carol, at(600)));
    assert!(account.is_managed_by(&people.carol, at(500 + A_DAY)));
}

/// Carol manages "Plans" from today on and has no key of it. Bob writes in the space. His laptop sees that she has none and
/// seals it to her. From then on she does everything that Dave did.
#[test]
fn the_new_manager_gets_the_key_from_somebody_in_the_space() {
    let (mut account, people) = Account::new();
    account.loses(&people.dave, at(400));
    let annas = account.anna.first_device();
    let order = account.reads(annas, at(500), |lists| {
        names_manager(lists, number_of(&people.carol), &mut drawn(50)).unwrap()
    });
    account.anna_sends(&order, at(500));

    let now = at(600 + A_DAY);
    let has = |account: &Account, by: &NewPerson| {
        let keys = account.opens(by, &account.wraps, now);
        keys.newest().map(|key| key.key_id())
    };
    let epoch = Epoch::FIRST;
    assert_eq!(
        has(&account, &people.carol),
        Err(NoSpaceKey::NotGiven { epoch })
    );
    let bobs = account.opens(&people.bob, &account.wraps, now);
    let missing = [MissingWrap {
        kind: WrapKind::SpaceKey,
        recipient: sealed_to(people.carol.person()),
    }];
    let given = account.reads(people.bob.first_device(), now, |lists| {
        lists.space_keys_for_others(&bobs, &missing, &mut drawn(51))
    });
    for part in &given.unwrap() {
        account.wraps.extend_from_slice(part.keys.as_slice());
    }
    assert_eq!(has(&account, &people.carol), has(&account, &people.bob));

    // She lets Anna in, with the key.
    let anna = account.anna.member();
    account.is_given(&people.carol, anna, SharedAs::Viewer, now);
    let last = account.wraps.last().unwrap();
    assert_eq!(last.recipient, sealed_to(account.anna.person()));
}
