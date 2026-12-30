//! What an owner does for somebody else, and what each of them does against an order that a thief has given. Every entry here is a
//! real one, signed with real keys, and each goes through the rules by which every server and every device goes.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Instant,
};

use azlin_chain::Restores;
use azlin_client::{
    enroll::{
        delete_account, make_private, missing_wraps, new_ways, person_key, refuse, remove_member,
        resume_member, set_role, stop, suspend_member, take_out_for, AdminOrder, DeviceNote,
        Foreknown, GivenRole, Inside, InvitedAs, Needs, NewAccount, NewDevice, NewInvitation,
        NewPerson, NewWays, NoEntry, NoHelp, NoPersonKey, NoStop, NotAnew, NotLetIn, NotWelcome,
        OldDevices, OwnDevice, Renewed, SeenAnswer, SeenCode, Sooner, Standing, Theirs, Vouched,
        WayBack, WayStanding, WithKey,
    },
    new_keys::{
        names::{EntryNames, Name},
        JustRead,
    },
    signed_in::{
        MemberList, NewSpace, NoSpaceKey, OpensWith, RightChange, SharedAs, SharedWith, SpaceKeys,
        TeamLog,
    },
};
use azlin_keys::{
    strong::{
        recovery::{StrongCode, WayForm, WayOwner},
        KeyBundle, StrongKeys,
    },
    EntropyError,
};
use azlin_regbase::{Place, SignatureSet};
use azlin_seams::{
    sim::Rng, AccountId, AccountKind, ChainSeq, Entropy, Epoch, GroupId, KeyId, MemberId, SpaceId,
    Stamp,
};
use azlin_spaces::{write_entry, EntryText, SpaceKind, SPACE_CHAIN_DOMAIN};
use azlin_teamlog::{MemberState, Refusal, Role, TeamState, TrustedKeys, Wipe};
use azlin_wire::{
    values::{List, SealedNote, Setting, Signatures, SpaceEntryBytes},
    verbs::{MissingWrap, SpaceEntry, SpaceRow, TeamChange, TeamRow, WrapKind, WrappedKey},
};
use azul_crypto::policy::Policy;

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

/// The names with which Anna opens her account.
fn annas_name() -> EntryNames {
    EntryNames::Person {
        name: Name::new("Anna").unwrap(),
        mail: None,
        device: None,
    }
}

const A_DAY: u64 = 24 * 60 * 60;

/// Two weeks later everybody has been in his role for more than the seven days that the rules ask for.
const LATER: u64 = 14 * A_DAY;

/// The space that Anna shares with Bob, and the one in which she is alone.
const PLANS: SpaceId = SpaceId::from_bytes([0x51; 16]);
const DIARY: SpaceId = SpaceId::from_bytes([0x52; 16]);

/// What the servers have of Anna's account.
struct Account {
    number: AccountId,
    team: Vec<TeamRow>,
    spaces: BTreeMap<SpaceId, Vec<SpaceRow>>,
    wraps: Vec<WrappedKey>,
    /// The note beside the newest entry that lets a device in.
    note: Option<SealedNote>,
}

impl Account {
    /// Anna's account, opened on her phone.
    fn of_anna(kind: AccountKind) -> (NewAccount, Account) {
        let anna = NewAccount::draw(kind, &annas_name(), at(0), &mut drawn(1)).unwrap();
        let mut account = Account {
            number: anna.account(),
            team: Vec::new(),
            spaces: BTreeMap::new(),
            wraps: Vec::new(),
            note: None,
        };
        let first = anna.first_change(WayForm::ForTests, &mut drawn(2)).unwrap();
        account.takes(&first, at(0));
        (anna, account)
    }

    /// Takes a change that the rules allow.
    fn takes(&mut self, change: &TeamChange, time: Stamp) {
        for entry in change.entries.as_slice() {
            let seq = ChainSeq::new(self.team.len() as u64);
            let entry = entry.clone();
            self.team.push(TeamRow { seq, time, entry });
        }
        let _checked = self.log(time);
        self.wraps.extend_from_slice(change.keys.as_slice());
        if let Setting::Is(note) = &change.note {
            self.note = Some(note.clone());
        }
    }

    /// The team log, read to its end by somebody who knew nothing before. Its end was signed at that time.
    fn log(&self, signed: Stamp) -> TeamLog {
        let mut log = TeamLog::new(self.number, TrustedKeys::none());
        log.take(&self.team, signed).unwrap();
        log
    }

    /// The team as it is at that time.
    fn team(&self, now: Stamp) -> TeamState {
        self.log(now).at(now)
    }

    /// Where the newest entry stands.
    fn last(&self, now: Stamp) -> Place {
        self.log(now).place().unwrap()
    }

    fn role_of(&self, member: &MemberId, now: Stamp) -> Role {
        self.team(now).member(member).unwrap().role
    }

    /// What this device does with everything that it has read.
    fn inside<T>(&self, me: &OwnDevice, now: Stamp, does: impl FnOnce(&Inside<'_>) -> T) -> T {
        does(&Inside::of(&self.log(now), me, now).unwrap())
    }

    /// The same for a device that has the key of its person. It does not know what the servers have.
    fn with_key<T>(
        &self,
        me: &OwnDevice,
        person: &KeyBundle,
        now: Stamp,
        does: impl FnOnce(&WithKey<'_>) -> T,
    ) -> T {
        let stored = BTreeSet::new();
        does(&WithKey::of(&self.log(now), me, person, &stored, now).unwrap())
    }

    /// One person is enough for this order, and his device sends it.
    fn does<W: std::fmt::Debug>(
        &mut self,
        me: &OwnDevice,
        now: Stamp,
        makes: impl FnOnce(&Inside<'_>, &mut Drawn) -> Result<AdminOrder, W>,
    ) -> Needs {
        let (change, needs) = self.inside(me, now, |inside| {
            let order = makes(inside, &mut drawn(now.as_secs())).unwrap();
            let needs = order.needs(inside).unwrap();
            (order.change(inside).unwrap(), needs)
        });
        self.takes(&change, now);
        needs
    }

    /// Anna invites somebody, compares the words, and he comes in. Then she gives him this role.
    fn gets(&mut self, anna: &NewAccount, role: GivenRole, seed: u64, now: u64) -> NewPerson {
        let phone = anna.first_device();
        let (none, ent) = (BTreeSet::new(), &mut drawn(seed));
        let new = NewInvitation::draw(InvitedAs::Member, none, ent).unwrap();
        let change = self.inside(phone, at(now), |inside| new.change(inside, ent).unwrap());
        self.takes(&change, at(now));
        let invitation = new.invitation(&self.team(at(now))).unwrap();
        let person = NewPerson::draw(invitation, ent).unwrap();
        let answer = person.answer().unwrap().squares().unwrap().join("\n");
        let compared = SeenAnswer::from_text(&answer).unwrap().same_words();
        let welcome = self.inside(phone, at(now), |inside| {
            compared.welcome(inside, ent).unwrap()
        });
        let change = person.change(&welcome, WayForm::ForTests, ent).unwrap();
        self.takes(&change, at(now));
        let member = person.invitation().member;
        match role {
            GivenRole::Member => {}
            GivenRole::Owner
            | GivenRole::Admin
            | GivenRole::GroupAdmin { .. }
            | GivenRole::Helpdesk { .. }
            | GivenRole::Guest => {
                self.does(phone, at(now), |inside, ent| {
                    set_role(&member, role, inside, ent)
                });
            }
        }
        person
    }

    /// A device of Anna's makes a space with its first key.
    fn has(&mut self, space: SpaceId, me: &OwnDevice, now: Stamp) {
        let log = self.log(now);
        let new = NewSpace::make(space, SpaceKind::Shared, &log, me, now, &mut drawn(3)).unwrap();
        self.wraps.extend_from_slice(new.change().keys.as_slice());
        let first = SpaceRow {
            seq: ChainSeq::MIN,
            time: now,
            entry: new.change().entry.clone(),
        };
        self.spaces.insert(space, vec![first]);
    }

    fn list(&self, space: SpaceId, signed: Stamp) -> MemberList {
        let log = self.log(signed);
        let mut list = MemberList::new(space, &log);
        list.take(&self.spaces[&space], &log, signed).unwrap();
        list
    }

    /// Reads both lists, and lets a device do something with them at once.
    fn reads<T>(
        &self,
        space: SpaceId,
        me: &OwnDevice,
        now: Stamp,
        does: impl FnOnce(&JustRead<'_>) -> T,
    ) -> T {
        let (log, list) = (self.log(now), self.list(space, now));
        let restores = Arc::new(Restores::new());
        does(&JustRead::of(&log, &list, restores, me, now).unwrap())
    }

    /// The keys of a space that somebody opens who has everything that the servers have.
    fn opens(&self, space: SpaceId, member: MemberId, person: &KeyBundle, now: Stamp) -> SpaceKeys {
        let person = OpensWith::new(member, [person]).unwrap();
        SpaceKeys::open(self.list(space, now).state(), &person, &self.wraps, now).unwrap()
    }

    /// Anna lets somebody into "Plans".
    fn shares_plans(&mut self, anna: &NewAccount, with: MemberId, now: Stamp) {
        let phone = anna.first_device();
        let keys = self.opens(PLANS, anna.member(), anna.person(), now);
        let (to, role) = (SharedWith::Member(with), SharedAs::Editor);
        let change = self.reads(PLANS, phone, now, |lists| {
            RightChange::gives(lists, &keys, to, role, &mut drawn(4)).unwrap()
        });
        let place = self.list(PLANS, now).place().unwrap();
        let text = EntryText {
            space: PLANS,
            seq: place.seq.next().unwrap(),
            prev: place.hash,
            epoch: place.restores,
            signer: phone.id(),
            team: self.last(now),
            op: change.op.clone(),
        };
        let key = phone.signing_key().unwrap();
        let written = write_entry(&text).unwrap();
        let signatures: SignatureSet = key
            .sign(&SPACE_CHAIN_DOMAIN, &written, &mut drawn(5))
            .unwrap();
        let entry = SpaceEntry {
            entry: SpaceEntryBytes::new(text.preimage().unwrap()).unwrap(),
            signatures: Signatures::new(signatures.as_bytes().to_vec()).unwrap(),
            cosigners: List::new(Vec::new()).unwrap(),
            passkeys: List::new(Vec::new()).unwrap(),
        };
        let row = SpaceRow {
            seq: text.seq,
            time: now,
            entry,
        };
        self.spaces.get_mut(&PLANS).unwrap().push(row);
        self.wraps.extend_from_slice(&change.keys);
    }
}

/// Anna with her phone, and Bob, who has been the second owner for two weeks.
fn two_owners() -> (NewAccount, NewPerson, Account) {
    let (anna, mut account) = Account::of_anna(AccountKind::Family);
    let bob = account.gets(&anna, GivenRole::Owner, 20, 100);
    let bobs = bob.invitation().member;
    assert_eq!(account.role_of(&bobs, at(LATER)), Role::Owner);
    (anna, bob, account)
}

fn device(seed: u64) -> NewDevice {
    NewDevice::draw(None, Instant::now(), &mut drawn(seed)).unwrap()
}

/// Two people have compared the words on both screens.
fn vouched(device: &NewDevice) -> Vouched {
    SeenCode::new(device.code(Instant::now()).unwrap()).same_words()
}

/// The paper that Anna has printed with her account.
fn old_paper(anna: &NewAccount) -> WayBack {
    way(anna, anna.paper())
}

fn way(anna: &NewAccount, code: &StrongCode) -> WayBack {
    let owner = WayOwner {
        account: anna.account(),
        member: anna.member(),
    };
    WayBack::by_code(&owner, code, WayForm::ForTests, at(0)).unwrap()
}

/// The id of the key to which something for a person is sealed.
fn id_of(person: &KeyBundle) -> KeyId {
    let keys = StrongKeys::from_bundle(person).unwrap();
    KeyId::of_kem(&keys.public().unwrap().kem)
}

fn day_after(now: u64) -> Stamp {
    at(now + A_DAY)
}

/// It waits, and it would count at once with a finger on a passkey.
fn waits_for_a_day(needs: Needs) -> bool {
    matches!(
        needs,
        Needs::Time {
            sooner: Sooner::WithPasskeys,
            ..
        }
    )
}

/// Somebody has hacked Bob's computer, and lets a device of his own in as one of Anna's. Nobody has put a finger on a passkey, so it
/// waits for a day, and all devices show it.
#[test]
fn a_stop_ends_a_waiting_entry_on_every_device() {
    let (anna, bob, mut account) = two_owners();
    let (hacked, phone) = (bob.first_device(), anna.first_device());
    let thief = device(30);
    let needs = account.does(hacked, at(LATER), |inside, ent| {
        vouched(&thief).let_in_for(&anna.member(), inside, ent)
    });
    assert!(waits_for_a_day(needs), "{needs:?}");
    let entry = account.last(at(LATER));
    let standing = |account: &Account, now: Stamp| {
        let team = account.team(now);
        thief.standing(&team, &anna.account(), now).unwrap()
    };
    let waits = Standing::Waits {
        member: anna.member(),
        until: day_after(LATER),
    };
    assert_eq!(standing(&account, at(LATER)), waits);
    assert_eq!(account.team(at(LATER)).waiting().count(), 1);

    // Anna sees it on her phone an hour later. One device of hers is enough.
    let an_hour = at(LATER + 3600);
    let needs = account.does(phone, an_hour, |inside, ent| stop(&entry, inside, ent));
    assert_eq!(needs, Needs::OnlySending);

    // Every device reads the same log, also the one of the thief: it is out, and it does not come in when the day is over.
    for now in [an_hour, day_after(LATER), day_after(LATER + 3600)] {
        let team = account.team(now);
        assert_eq!(team.waiting().count(), 0);
        assert_eq!(standing(&account, now), Standing::Out);
        assert!(!team.device_is_active_at(&thief.own().id(), now));
    }
    // Pressed a second time on another screen.
    let again = account.inside(hacked, an_hour, |inside| {
        stop(&entry, inside, &mut drawn(31)).err()
    });
    assert_eq!(again, Some(NoStop::NotWaiting));
}

/// Without a stop the same order counts a day later, and then it is too late for one.
#[test]
fn what_nobody_stops_counts_and_is_taken_back_with_an_order_of_its_own() {
    let (anna, bob, mut account) = two_owners();
    let tablet = device(30);
    account.does(bob.first_device(), at(LATER), |inside, ent| {
        vouched(&tablet).let_in_for(&anna.member(), inside, ent)
    });
    let entry = account.last(at(LATER));
    let now = day_after(LATER);
    assert!(account
        .team(now)
        .device_is_active_at(&tablet.own().id(), now));
    let late = account.inside(anna.first_device(), now, |inside| {
        stop(&entry, inside, &mut drawn(31)).err()
    });
    assert_eq!(late, Some(NoStop::NotWaiting));

    let one = Theirs::One(tablet.own().id());
    let needs = account.does(bob.first_device(), now, |inside, ent| {
        take_out_for(one, Wipe::Keep, inside, ent)
    });
    assert_eq!(needs, Needs::OnlySending);
    assert!(!account
        .team(now)
        .device_is_active_at(&tablet.own().id(), now));
}

/// Whoever has hacked Bob's computer takes Anna's phone out first, so that she sees nothing, and then lets his own device in as hers.
/// She has no device any more. She has her paper.
#[test]
fn the_paper_stops_a_device_of_a_thief() {
    let (anna, bob, mut account) = two_owners();
    let hacked = bob.first_device();
    let thief = device(30);
    account.does(hacked, at(LATER), |inside, ent| {
        take_out_for(Theirs::All(anna.member()), Wipe::Keep, inside, ent)
    });
    account.does(hacked, at(LATER + 1), |inside, ent| {
        vouched(&thief).let_in_for(&anna.member(), inside, ent)
    });
    let (entry, now) = (account.last(at(LATER + 1)), at(LATER + 3600));
    let on_her_phone = account.inside(anna.first_device(), now, |inside| {
        stop(&entry, inside, &mut drawn(31)).err()
    });
    assert_eq!(on_her_phone, Some(NoStop::Entry(NoEntry::NotIn)));

    let paper = old_paper(&anna);
    let team = account.team(now);
    let change = paper.stop(&entry, &team, now, &mut drawn(32)).unwrap();
    account.takes(&change, now);
    let later = day_after(LATER + 3600);
    let stands = thief.standing(&account.team(later), &anna.account(), later);
    assert_eq!(stands, Ok(Standing::Out));
    let again = paper.stop(&entry, &account.team(now), now, &mut drawn(33));
    assert_eq!(again.err(), Some(NoStop::NotWaiting));
}

/// A stranger has a copy of Anna's paper. Bob stops his computer once, and has peace for a month.
#[test]
fn a_paper_that_somebody_above_has_stopped_brings_nobody_in_for_a_month() {
    let (anna, bob, mut account) = two_owners();
    let (paper, start, stay) = (old_paper(&anna), at(LATER), OldDevices::Stay);
    let comes = |account: &Account, seed: u64, now: Stamp| {
        let stranger = device(seed);
        let team = account.team(now);
        paper.bring_in(&team, stranger.own(), stay, now, &mut drawn(seed))
    };
    assert_eq!(paper.barred_until(&account.team(start), start), None);
    let change = comes(&account, 34, start).unwrap();
    account.takes(&change, start);
    let (entry, now) = (account.last(start), at(LATER + 3600));
    account.does(bob.first_device(), now, |inside, ent| {
        stop(&entry, inside, ent)
    });

    let until = at(LATER + 3600 + 30 * A_DAY);
    assert_eq!(paper.barred_until(&account.team(now), now), Some(until));
    let another = way(&anna, &StrongCode::generate(&mut drawn(37)).unwrap());
    assert_eq!(another.barred_until(&account.team(now), now), None);
    let again = comes(&account, 35, now).err();
    let barred = Refusal::WayIsBarred { until };
    assert_eq!(again, Some(NoEntry::Refused(barred)));
    // It is her paper, and it does not end with that.
    let team = account.team(until);
    assert_eq!(paper.standing(&team), WayStanding::Counts);
    assert_eq!(paper.barred_until(&team, until), None);
    assert!(comes(&account, 36, until).is_ok());
}

/// Ben's laptop was only in the other office. Anna ends the suspension, and it takes a day, because nobody has a passkey here.
#[test]
fn somebody_who_was_suspended_goes_on_with_what_he_had() {
    let (anna, mut account) = Account::of_anna(AccountKind::Family);
    let ben = account.gets(&anna, GivenRole::Member, 20, 100);
    let (phone, member, his) = (
        anna.first_device(),
        ben.invitation().member,
        ben.first_device(),
    );
    let state = |account: &Account, now: Stamp| {
        let team = account.team(now);
        let is_active = team.device_is_active_at(&his.id(), now);
        (team.member(&member).unwrap().state, is_active)
    };
    let now = at(LATER);
    let not_suspended = account.inside(phone, now, |inside| {
        resume_member(&member, inside, &mut drawn(37)).err()
    });
    assert!(matches!(not_suspended, Some(NoEntry::Refused(_))));
    let needs = account.does(phone, now, |inside, ent| {
        suspend_member(&member, inside, ent)
    });
    assert_eq!(needs, Needs::OnlySending);
    assert_eq!(state(&account, now).0, MemberState::Suspended);
    let himself = account.log(now);
    let himself = Inside::of(&himself, his, now).unwrap();
    assert!(resume_member(&member, &himself, &mut drawn(38)).is_err());

    let now = at(LATER + 3600);
    let needs = account.does(phone, now, |inside, ent| {
        resume_member(&member, inside, ent)
    });
    assert!(waits_for_a_day(needs), "{needs:?}");
    assert_eq!(state(&account, now).0, MemberState::Suspended);
    let next_day = day_after(LATER + 3600);
    assert_eq!(state(&account, next_day), (MemberState::Active, true));
}

/// Somebody has Anna's only phone. He orders a new paper for her, so that hers ends in 30 days, and he keeps the new one.
#[test]
fn the_paper_stands_above_a_phone() {
    let (anna, mut account) = Account::of_anna(AccountKind::Personal);
    let phone = anna.first_device();
    let paper = old_paper(&anna);
    let his = way(&anna, &StrongCode::generate(&mut drawn(40)).unwrap());
    let ways = [his.public().unwrap()];
    let change = account.with_key(phone, anna.person(), at(100), |inside| {
        new_ways(inside, &ways, &mut drawn(41)).unwrap()
    });
    account.takes(&change, at(100));
    let set = account.last(at(100));
    let team = account.team(at(200));
    let change = paper.stop(&set, &team, at(200), &mut drawn(42)).unwrap();
    account.takes(&change, at(200));
    let in_a_month = at(200 + 31 * A_DAY);
    let team = account.team(in_a_month);
    assert_eq!(paper.standing(&team), WayStanding::Counts);
    assert_eq!(his.standing(&team), WayStanding::NotKnown);

    // Then she comes back with the paper. The phone cannot stop that.
    let laptop = device(43);
    let stay = OldDevices::Stay;
    let change = paper.bring_in(&team, laptop.own(), stay, in_a_month, &mut drawn(44));
    account.takes(&change.unwrap(), in_a_month);
    let laptops = account.last(in_a_month);
    let refused = account.inside(phone, in_a_month, |inside| {
        stop(&laptops, inside, &mut drawn(45)).err()
    });
    assert!(
        matches!(refused, Some(NoStop::Entry(NoEntry::Refused(_)))),
        "{refused:?}"
    );
}

/// A code with other words on the other screen. Anna's phone says no, and her laptop does not take the same code an hour later.
#[test]
fn a_refused_device_does_not_come_in_through_another_one() {
    let (anna, mut account) = Account::of_anna(AccountKind::Personal);
    let phone = anna.first_device();
    let let_in = |account: &Account, me: &OwnDevice, new: &NewDevice, now: Stamp| {
        let note = DeviceNote {
            team: account.last(now),
            spaces: Vec::new(),
        };
        account.with_key(me, anna.person(), now, |inside| {
            vouched(new).let_in(inside, &note, &mut drawn(now.as_secs()))
        })
    };
    let laptop = device(50);
    let change = let_in(&account, phone, &laptop, at(100)).unwrap();
    account.takes(&change, at(100));

    let foreign = device(51);
    let code = SeenCode::new(foreign.code(Instant::now()).unwrap());
    let change = account.inside(phone, at(200), |inside| {
        refuse(&code, inside, &mut drawn(52)).unwrap()
    });
    account.takes(&change, at(200));
    let refused = let_in(&account, laptop.own(), &foreign, at(3800)).err();
    let why = NotLetIn::Entry(NoEntry::Refused(Refusal::KeyRefused));
    assert_eq!(refused, Some(why));

    // Whoever is in the log is not refused but taken out.
    let code = SeenCode::new(laptop.code(Instant::now()).unwrap());
    let refused = account.inside(phone, at(3900), |inside| {
        refuse(&code, inside, &mut drawn(53)).err()
    });
    let refused_by_the_rules = |why: &NotLetIn| matches!(why, NotLetIn::Entry(NoEntry::Refused(_)));
    assert!(
        refused.as_ref().is_some_and(refused_by_the_rules),
        "{refused:?}"
    );
}

/// What Anna has after the fire, from the first order of Bob to her new paper.
struct Back {
    laptop: OwnDevice,
    renewed: Renewed,
    new_paper: WayBack,
    now: u64,
}

/// Anna has lost the phone and the paper in a fire. Bob brings her new laptop in, and the laptop makes her next key.
fn comes_back(anna: &NewAccount, bob: &NewPerson, account: &mut Account) -> Back {
    let (member, bobs) = (anna.member(), bob.first_device());
    let laptop = device(60);
    let needs = account.does(bobs, at(LATER), |inside, ent| {
        take_out_for(Theirs::All(member), Wipe::Keep, inside, ent)
    });
    assert_eq!(needs, Needs::OnlySending);
    let burned = anna.first_device().id();
    let team = account.team(at(LATER));
    assert!(!team.device_is_active_at(&burned, at(LATER)));

    let needs = account.does(bobs, at(LATER + 60), |inside, ent| {
        vouched(&laptop).let_in_for(&member, inside, ent)
    });
    assert!(waits_for_a_day(needs), "{needs:?}");
    // The laptop hears how long the log was, and nothing about the spaces of Bob.
    let log = account.log(at(LATER + 60));
    let policy = Policy::strongest().at(at(LATER).as_secs());
    let (own, came) = (laptop.own(), account.note.as_ref());
    let named = log.note_for(&own.id());
    let note = DeviceNote::open(&policy, &anna.account(), own, named.as_ref(), came);
    let Ok(Foreknown::Places(note)) = note else {
        panic!("{note:?}");
    };
    assert_eq!(note.team.seq.next(), Some(log.place().unwrap().seq));
    assert_eq!(note.spaces, Vec::new());

    // It makes no key as long as somebody can stop it.
    let early = account.inside(own, at(LATER + 120), |inside| {
        Renewed::anew(inside, OldDevices::Stay, NewWays::AsBefore, &mut drawn(61)).err()
    });
    assert_eq!(early, Some(NotAnew::Entry(NoEntry::NotIn)));

    let now = LATER + 60 + A_DAY;
    let team = account.team(at(now));
    let none = person_key(&team, own, &account.wraps, at(now)).err();
    assert_eq!(none, Some(NoPersonKey::NotGiven));
    let new_paper = way(anna, &StrongCode::generate(&mut drawn(62)).unwrap());
    let ways = [new_paper.public().unwrap()];
    let renewed = account.inside(own, at(now), |inside| {
        let ways = NewWays::These(&ways);
        Renewed::anew(inside, OldDevices::Stay, ways, &mut drawn(63)).unwrap()
    });
    account.takes(renewed.change(), at(now));
    Back {
        laptop: laptop.into_own(),
        renewed,
        new_paper,
        now,
    }
}

#[test]
fn a_second_owner_brings_a_colleague_back_who_has_lost_everything() {
    let (anna, bob, mut account) = two_owners();
    let back = comes_back(&anna, &bob, &mut account);
    let now = at(back.now);
    let team = account.team(now);
    let key = back.renewed.person().signer().verify_key();
    assert_ne!(key, anna.person().signer().verify_key());

    // The laptop has her key, and so has the new paper. Both count at once, because Bob has let the laptop in after all others were
    // out. The old paper is worth nothing any more.
    let on_laptop = person_key(&team, &back.laptop, &account.wraps, now).unwrap();
    assert_eq!(on_laptop.signer().verify_key(), key);
    assert_eq!(back.new_paper.standing(&team), WayStanding::Counts);
    let by_paper = back.new_paper.person_key(&team, &account.wraps, now);
    assert_eq!(by_paper.unwrap().signer().verify_key(), key);
    assert_eq!(old_paper(&anna).standing(&team), WayStanding::NotKnown);

    // She is who she was: an owner, with the number that she had.
    let row = team.member(&anna.member()).unwrap();
    assert_eq!((row.role, row.state), (Role::Owner, MemberState::Active));
    // The next key goes the usual way.
    let next = account.with_key(&back.laptop, &on_laptop, now, |inside| {
        Renewed::make(inside, NewWays::AsBefore, &mut drawn(64)).unwrap()
    });
    account.takes(next.change(), now);
}

/// Bob gives her nothing by hand. His laptop sees that somebody in "Plans" has another key, and seals the key of the space to it.
#[test]
fn after_that_her_files_open_again() {
    let (anna, bob, mut account) = two_owners();
    let (phone, member) = (anna.first_device(), anna.member());
    let soon = at(2 * A_DAY);
    account.has(PLANS, phone, soon);
    account.has(DIARY, phone, soon);
    account.shares_plans(&anna, bob.invitation().member, at(2 * A_DAY + 60));
    let hers = account.opens(PLANS, member, anna.person(), at(3 * A_DAY));
    let plans = hers.newest().unwrap().key_id();

    let back = comes_back(&anna, &bob, &mut account);
    let now = at(back.now + 60);
    let person = back.renewed.person();
    let not_given = NoSpaceKey::NotGiven {
        epoch: Epoch::FIRST,
    };
    let opened = |account: &Account, space| {
        let keys = account.opens(space, member, person, now);
        keys.newest().map(|key| key.key_id())
    };
    assert_eq!(opened(&account, PLANS), Err(not_given));

    // The servers name the key of Anna among those that miss the key of the space.
    let missing = [MissingWrap {
        kind: WrapKind::SpaceKey,
        recipient: id_of(person),
    }];
    let bobs = account.opens(PLANS, bob.invitation().member, bob.person(), now);
    let given = account.reads(PLANS, bob.first_device(), now, |lists| {
        lists
            .space_keys_for_others(&bobs, &missing, &mut drawn(70))
            .unwrap()
    });
    for part in &given {
        account.wraps.extend_from_slice(part.keys.as_slice());
    }
    assert_eq!(opened(&account, PLANS), Ok(plans));

    // Nobody else was in her diary, so nobody can give her that key.
    assert_eq!(opened(&account, DIARY), Err(not_given));
    // The old paper does not open the new key.
    let team = account.team(now);
    let paper = old_paper(&anna);
    assert!(paper.person_key(&team, &account.wraps, now).is_err());

    // It opens the one that she had when it was made. With that key her diary opens too.
    let old = paper.person_keys(&account.log(now), &account.wraps, now);
    let [old] = old.unwrap().try_into().unwrap();
    assert_eq!(
        old.signer().verify_key(),
        anna.person().signer().verify_key()
    );
    let both = OpensWith::new(member, [person, &old]).unwrap();
    let list = account.list(DIARY, now);
    let diary = SpaceKeys::open(list.state(), &both, &account.wraps, now).unwrap();
    assert!(diary.newest().is_ok());
}

/// Anna has lost her phone. Her paper brings a tablet in, which waits for two days, and Bob lets a laptop in, which waits for one. The
/// laptop makes no key of its own on the second day, because the tablet will open the one that she has.
#[test]
fn no_new_key_while_her_paper_brings_a_device_in() {
    let (anna, bob, mut account) = two_owners();
    let (member, bobs, start) = (anna.member(), bob.first_device(), at(LATER));
    let (tablet, laptop) = (device(110), device(111));
    account.does(bobs, start, |inside, ent| {
        take_out_for(Theirs::All(member), Wipe::Keep, inside, ent)
    });
    let (team, stay) = (account.team(start), OldDevices::Stay);
    let change = old_paper(&anna).bring_in(&team, tablet.own(), stay, start, &mut drawn(112));
    account.takes(&change.unwrap(), start);
    account.does(bobs, start, |inside, ent| {
        vouched(&laptop).let_in_for(&member, inside, ent)
    });

    let anew = |others| {
        account.inside(laptop.own(), day_after(LATER), |inside| {
            Renewed::anew(inside, others, NewWays::AsBefore, &mut drawn(113)).err()
        })
    };
    let until = at(LATER + 2 * A_DAY);
    assert_eq!(anew(stay), Some(NotAnew::AnotherComes { until }));
    // Somebody else has her paper, and the tablet is not hers. She says so, and gets her key. The tablet still waits: her paper stands above
    // her own device. A program prints a new paper with it, and that one ends what the old one has begun.
    assert_eq!(anew(OldDevices::Out { wipe: Wipe::Keep }), None);
}

/// Bob lets a laptop and a phone of hers in on one day. Neither of them has her key, and the log does not say so. She takes one of them
/// out on the other.
#[test]
fn of_two_new_devices_one_makes_the_key() {
    let (anna, bob, mut account) = two_owners();
    let (member, bobs) = (anna.member(), bob.first_device());
    let new = [device(120), device(121)];
    account.does(bobs, at(LATER), |inside, ent| {
        take_out_for(Theirs::All(member), Wipe::Keep, inside, ent)
    });
    for one in &new {
        account.does(bobs, at(LATER), |inside, ent| {
            vouched(one).let_in_for(&member, inside, ent)
        });
    }
    let now = day_after(LATER);
    let anew = |account: &Account, on: &NewDevice, others| {
        account.inside(on.own(), now, |inside| {
            Renewed::anew(inside, others, NewWays::AsBefore, &mut drawn(122))
        })
    };
    for one in &new {
        let refused = anew(&account, one, OldDevices::Stay).err();
        assert_eq!(refused, Some(NotAnew::AnotherCounts));
    }
    let [laptop, phone] = &new;
    let renewed = anew(&account, laptop, OldDevices::Out { wipe: Wipe::Keep }).unwrap();
    account.takes(renewed.change(), now);
    let team = account.team(now);
    assert!(!team.device_is_active_at(&phone.own().id(), now));
    let key = person_key(&team, laptop.own(), &account.wraps, now).unwrap();
    assert_eq!(
        key.signer().verify_key(),
        renewed.person().signer().verify_key()
    );
}

/// Her phone is only at home. Then it gives her key to the new laptop, and nothing is lost.
#[test]
fn no_new_key_as_long_as_another_device_has_the_old_one() {
    let (anna, bob, mut account) = two_owners();
    let laptop = device(80);
    account.does(bob.first_device(), at(LATER), |inside, ent| {
        vouched(&laptop).let_in_for(&anna.member(), inside, ent)
    });
    let now = day_after(LATER);
    let new_paper = way(&anna, &StrongCode::generate(&mut drawn(81)).unwrap());
    let ways = [new_paper.public().unwrap()];
    let anew = |others| {
        account.inside(laptop.own(), now, |inside| {
            Renewed::anew(inside, others, NewWays::These(&ways), &mut drawn(82))
        })
    };
    assert_eq!(anew(OldDevices::Stay).err(), Some(NotAnew::AnotherCounts));

    let missing = [MissingWrap {
        kind: WrapKind::MemberKey,
        recipient: laptop_kem(&laptop),
    }];
    let phone = anna.first_device();
    let given = account.with_key(phone, anna.person(), now, |inside| {
        missing_wraps(inside, &missing, &mut drawn(83)).unwrap()
    });
    let mut wraps = account.wraps.clone();
    wraps.extend(given.unwrap().keys.into_vec());
    let team = account.team(now);
    let key = person_key(&team, laptop.own(), &wraps, now).unwrap();
    assert_eq!(
        key.signer().verify_key(),
        anna.person().signer().verify_key()
    );

    // She says that the phone is gone after all. It goes out in the same change. Her key was not due when the laptop came, so the new
    // paper waits: a laptop that Bob has brought in must not end her old paper on its own.
    let renewed = anew(OldDevices::Out { wipe: Wipe::Keep }).unwrap();
    account.takes(renewed.change(), now);
    let team = account.team(now);
    assert!(!team.device_is_active_at(&phone.id(), now));
    assert_eq!(old_paper(&anna).standing(&team), WayStanding::Counts);
    let waits = new_paper.standing(&team);
    assert!(matches!(waits, WayStanding::Waits { .. }), "{waits:?}");
    // Both papers open the new key meanwhile.
    let key = renewed.person().signer().verify_key();
    for paper in [old_paper(&anna), new_paper] {
        let opened = paper.person_key(&team, &account.wraps, now).unwrap();
        assert_eq!(opened.signer().verify_key(), key);
    }
}

fn laptop_kem(device: &NewDevice) -> KeyId {
    let keys = device.own().strong().unwrap();
    KeyId::of_kem(&keys.public().unwrap().kem)
}

/// Who has got a role yesterday does nothing with it against the people who were there before him.
#[test]
fn a_new_owner_waits_for_a_week_before_he_acts_for_somebody_else() {
    let (anna, mut account) = Account::of_anna(AccountKind::Family);
    let bob = account.gets(&anna, GivenRole::Owner, 20, 100);
    let now = at(100 + 3 * A_DAY);
    let bobs = bob.first_device();
    assert_eq!(account.role_of(&bob.invitation().member, now), Role::Owner);
    let too_new = |why: Option<NoHelp>| {
        let is = matches!(
            why,
            Some(NoHelp::Entry(NoEntry::Refused(
                Refusal::TooNewInTheRole { .. }
            )))
        );
        assert!(is, "{why:?}");
    };
    account.inside(bobs, now, |inside| {
        let ent = &mut drawn(90);
        let all = Theirs::All(anna.member());
        too_new(take_out_for(all, Wipe::Keep, inside, ent).err());
        let foreign = vouched(&device(91)).let_in_for(&anna.member(), inside, ent);
        too_new(foreign.err());
    });
}

/// Carl is a member and no more. Dora is an administrator, and Anna is an owner.
#[test]
fn nobody_acts_against_somebody_above_him() {
    let (anna, mut account) = Account::of_anna(AccountKind::Family);
    let carl = account.gets(&anna, GivenRole::Member, 20, 100);
    let dora = account.gets(&anna, GivenRole::Admin, 30, 200);
    let now = at(LATER);
    let (annas, carls) = (anna.member(), carl.invitation().member);
    let refused = |me: &OwnDevice, whom: &MemberId| {
        account.inside(me, now, |inside| {
            let ent = &mut drawn(92);
            let all = Theirs::All(*whom);
            let orders = [
                take_out_for(all, Wipe::Keep, inside, ent).err(),
                vouched(&device(93)).let_in_for(whom, inside, ent).err(),
                set_role(whom, GivenRole::Guest, inside, ent)
                    .err()
                    .map(NoHelp::Entry),
                suspend_member(whom, inside, ent).err().map(NoHelp::Entry),
                remove_member(whom, inside, ent).err().map(NoHelp::Entry),
            ];
            for (number, why) in orders.iter().enumerate() {
                let is = matches!(why, Some(NoHelp::Entry(NoEntry::Refused(_))));
                assert!(is, "the order {number}: {why:?}");
            }
        });
    };
    refused(carl.first_device(), &annas);
    refused(carl.first_device(), &dora.invitation().member);
    refused(dora.first_device(), &annas);

    // For Carl she can do each of them.
    account.inside(dora.first_device(), now, |inside| {
        let ent = &mut drawn(94);
        let all = Theirs::All(carls);
        assert!(take_out_for(all, Wipe::Keep, inside, ent).is_ok());
        assert!(vouched(&device(95)).let_in_for(&carls, inside, ent).is_ok());
        assert!(suspend_member(&carls, inside, ent).is_ok());
        assert!(remove_member(&carls, inside, ent).is_ok());
    });
}

/// For the own devices the key of the person goes along, so these orders are not for them.
#[test]
fn the_own_devices_go_another_way() {
    let (anna, bob, mut account) = two_owners();
    let (phone, now) = (anna.first_device(), at(LATER));
    account.inside(phone, now, |inside| {
        let ent = &mut drawn(96);
        let mut out = |whom| take_out_for(whom, Wipe::Keep, inside, ent).err();
        assert_eq!(out(Theirs::All(anna.member())), Some(NoHelp::Yourself));
        assert_eq!(out(Theirs::One(phone.id())), Some(NoHelp::Yourself));
        let nobody = device(97);
        assert_eq!(out(Theirs::One(nobody.own().id())), Some(NoHelp::NoneThere));
        let own = vouched(&nobody).let_in_for(&anna.member(), inside, &mut drawn(98));
        assert_eq!(own.err(), Some(NoHelp::Yourself));
    });
    // Everybody who wants to be sure can press "all devices out" twice.
    let all = Theirs::All(anna.member());
    let bobs = bob.first_device();
    account.does(bobs, now, |inside, ent| {
        take_out_for(all, Wipe::Keep, inside, ent)
    });
    let again = account.inside(bobs, now, |inside| {
        take_out_for(all, Wipe::Keep, inside, &mut drawn(99)).err()
    });
    assert_eq!(again, Some(NoHelp::NoneThere));
}

#[test]
fn roles_are_given_and_taken_and_the_last_owner_stays() {
    let (anna, mut account) = Account::of_anna(AccountKind::Family);
    let (phone, annas) = (anna.first_device(), anna.member());
    let carl = account.gets(&anna, GivenRole::Member, 20, 100);
    let carls = carl.invitation().member;

    // Everybody may see that he gets more rights, and has a day for it.
    let now = at(LATER);
    let needs = account.does(phone, now, |inside, ent| {
        set_role(&carls, GivenRole::Admin, inside, ent)
    });
    assert!(waits_for_a_day(needs), "{needs:?}");
    assert_eq!(account.role_of(&carls, now), Role::Member);
    assert_eq!(account.role_of(&carls, day_after(LATER)), Role::Admin);

    let now = at(2 * LATER);
    let of = GroupId::from_bytes([0x61; 16]);
    account.inside(phone, now, |inside| {
        let ent = &mut drawn(100);
        // Nobody changes his own role, and no order names a group that is not there.
        let own = set_role(&annas, GivenRole::Member, inside, ent);
        assert!(matches!(own, Err(NoEntry::Refused(_))), "{own:?}");
        let nowhere = set_role(&carls, GivenRole::Helpdesk { of }, inside, ent);
        assert!(matches!(nowhere, Err(NoEntry::Refused(_))), "{nowhere:?}");
        // The end of the account takes a finger, also when only one person is an owner.
        let end = delete_account(inside, ent).unwrap();
        assert_eq!(end.needs(inside), Ok(Needs::Passkeys));
        assert!(end.change(inside).is_err());
    });

    account.does(phone, now, |inside, ent| remove_member(&carls, inside, ent));
    let gone = account.team(day_after(2 * LATER));
    let state = gone.member(&carls).unwrap().state;
    assert_eq!(state, MemberState::Removed);
    let his = carl.first_device().id();
    assert!(!gone.device_is_active_at(&his, day_after(2 * LATER)));
}

/// In a company everybody is managed from his first day on. Anna gives that up for Carl.
#[test]
fn a_company_can_give_up_the_files_of_a_person() {
    let (anna, mut account) = Account::of_anna(AccountKind::Business);
    let carl = account.gets(&anna, GivenRole::Member, 20, 100);
    let carls = carl.invitation().member;
    let is_managed = |account: &Account| account.team(at(300)).member(&carls).unwrap().managed;
    assert!(is_managed(&account));
    let needs = account.does(anna.first_device(), at(200), |inside, ent| {
        make_private(&carls, inside, ent)
    });
    assert_eq!(needs, Needs::OnlySending);
    assert!(!is_managed(&account));
}

/// Bob's computer is hacked and lets a device in as one of Anna's. An hour later the servers lose the time, so each end of the log
/// says that minute from then on, and three hours later Anna says stop.
#[test]
fn a_stop_is_signed_behind_an_old_end() {
    let (anna, bob, mut account) = two_owners();
    let thief = device(30);
    account.does(bob.first_device(), at(LATER), |inside, ent| {
        vouched(&thief).let_in_for(&anna.member(), inside, ent)
    });
    let entry = account.last(at(LATER));
    let (stands_still, now) = (at(LATER + 3600), at(LATER + 4 * 3600));
    let log = account.log(stands_still);
    let inside = Inside::of(&log, anna.first_device(), now).unwrap();
    let order = stop(&entry, &inside, &mut drawn(31)).unwrap();
    assert_eq!(order.needs(&inside), Ok(Needs::OnlySending));

    // The servers write the minute beside it at which their time stands still.
    account.takes(&order.change(&inside).unwrap(), stands_still);
    let stands = thief.standing(&account.team(stands_still), &anna.account(), stands_still);
    assert_eq!(stands, Ok(Standing::Out));
}

/// An invitation gives something, and the person who would sign it can be out since the end of the log.
#[test]
fn an_invitation_is_not() {
    let (anna, account) = Account::of_anna(AccountKind::Family);
    let new = NewInvitation::draw(InvitedAs::Member, BTreeSet::new(), &mut drawn(5)).unwrap();
    let log = account.log(at(0));
    let invites = |now| {
        let inside = Inside::of(&log, anna.first_device(), now).unwrap();
        new.change(&inside, &mut drawn(6)).err()
    };
    assert_eq!(invites(at(600)), None);
    assert_eq!(invites(at(601)), Some(NoEntry::LogOld));
}

/// The same for whoever answers an invitation. Anna signs beside his first entry, and no rule is asked at that moment.
#[test]
fn nobody_is_welcomed_behind_an_old_end() {
    let (anna, mut account) = Account::of_anna(AccountKind::Family);
    let (phone, ent) = (anna.first_device(), &mut drawn(5));
    let new = NewInvitation::draw(InvitedAs::Member, BTreeSet::new(), ent).unwrap();
    let change = account.inside(phone, at(0), |inside| new.change(inside, ent).unwrap());
    account.takes(&change, at(0));
    let bob = NewPerson::draw(new.invitation(&account.team(at(0))).unwrap(), ent).unwrap();
    let answer = bob.answer().unwrap().squares().unwrap().join("\n");
    let compared = SeenAnswer::from_text(&answer).unwrap().same_words();
    let log = account.log(at(0));
    let welcomed = |now| {
        let inside = Inside::of(&log, phone, now).unwrap();
        compared.welcome(&inside, &mut drawn(6)).err()
    };
    assert_eq!(welcomed(at(600)), None);
    let why = NotWelcome::Entry(NoEntry::LogOld);
    assert_eq!(welcomed(at(601)), Some(why));
}
