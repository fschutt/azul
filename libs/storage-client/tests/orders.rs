//! The orders about a space that give nobody a right. Every entry here is a real one, signed with real keys by the devices
//! of Anna, and the lists are read as a device reads them.

use std::{collections::BTreeSet, sync::Arc, time::Instant};

use azlin_chain::Restores;
use azlin_client::{
    enroll::{DeviceNote, NewAccount, NewDevice, OwnDevice, SeenCode, WithKey},
    new_keys::{
        names::{EntryNames, Name},
        JustRead,
    },
    signed_in::{
        orders::{
            add_log_end, end_request, keep, set_history, stop, Counts, KeepOrder, NoOrder,
            PasskeyAsked,
        },
        MemberList, NewSpace, TeamLog, Who,
    },
};
use azlin_keys::{strong::recovery::WayForm, EntropyError};
use azlin_regbase::{
    LogName, PasskeyDocument, PasskeyId, PasskeyProof, PasskeySignature, Place, RecordNumber,
    RecordPlace, RequestId,
};
use azlin_seams::{
    sim::Rng, AccountKind, ChainSeq, Entropy, Epoch, GroupId, Hash48, SpaceId, Stamp,
};
use azlin_spaces::{
    write_entry, EntryText, Fits, GrantRole, GrantTo, Grantee, HistoryDays, HistoryMode, Keep,
    LockDays, LockRule, Payer, SpaceKind, SpaceOp, SpaceOpName, SpaceRefusal, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::{
    canonical_of, entry_bytes, DecodedEntry, Op, Signer, TrustedKeys, TEAM_LOG_DOMAIN,
};
use azlin_wire::{
    values::{List, Setting, Signatures, SpaceEntryBytes, TeamEntryBytes},
    verbs::{GrantRevoke, RetentionSet, SpaceEntry, SpaceRow, TeamEntry, TeamRow},
};

const PLANS: SpaceId = SpaceId::from_bytes([0x51; 16]);
/// A group of the account. Anna is not in it.
const LEADS: GroupId = GroupId::from_bytes([0x61; 16]);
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

/// The names with which somebody opens an account. Her device has none here.
fn called(person: &str) -> EntryNames {
    EntryNames::Person {
        name: Name::new(person).unwrap(),
        mail: None,
        device: None,
    }
}

fn at(seconds: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + seconds)
}

/// Anna, with a phone and a laptop, and what the servers have. She has no passkey yet.
struct Anna {
    new: NewAccount,
    laptop: OwnDevice,
    team: Vec<TeamRow>,
    plans: Vec<SpaceRow>,
}

impl Anna {
    /// The phone opens the account, lets the laptop in at 60, and makes a group at 70. The laptop makes "Plans" at 100.
    fn with_plans() -> Anna {
        let new =
            NewAccount::draw(AccountKind::Personal, &called("Anna"), at(0), &mut drawn(1)).unwrap();
        let laptop = NewDevice::draw(None, Instant::now(), &mut drawn(2)).unwrap();
        let code = laptop.code(Instant::now()).unwrap();
        let mut anna = Anna {
            laptop: laptop.into_own(),
            team: Vec::new(),
            plans: Vec::new(),
            new,
        };
        let first = anna.new.first_change(WayForm::ForTests, &mut drawn(3));
        anna.team_takes(first.unwrap().entries.as_slice(), at(0));
        let note = DeviceNote {
            team: anna.log(at(1)).place().unwrap(),
            spaces: Vec::new(),
        };
        let vouched = SeenCode::new(code).same_words();
        let change = {
            let (log, stored) = (anna.log(at(60)), BTreeSet::new());
            let person = anna.new.person();
            let inside = WithKey::of(&log, anna.phone(), person, &stored, at(60)).unwrap();
            let change = vouched.let_in(&inside, &note, &mut drawn(4));
            change.unwrap()
        };
        anna.team_takes(change.entries.as_slice(), at(60));
        anna.makes_leads(at(70));

        let log = anna.log(at(100));
        let kind = SpaceKind::Shared;
        let plans = NewSpace::make(PLANS, kind, &log, &anna.laptop, at(100), &mut drawn(5));
        anna.plans_takes(&plans.unwrap().change().entry, at(100));
        anna
    }

    fn phone(&self) -> &OwnDevice {
        self.new.first_device()
    }

    fn team_takes(&mut self, entries: &[TeamEntry], time: Stamp) {
        for entry in entries {
            let seq = ChainSeq::new(self.team.len() as u64 + 1);
            let entry = entry.clone();
            self.team.push(TeamRow { seq, time, entry });
        }
    }

    fn plans_takes(&mut self, entry: &SpaceEntry, time: Stamp) {
        let seq = ChainSeq::new(self.plans.len() as u64 + 1);
        let entry = entry.clone();
        self.plans.push(SpaceRow { seq, time, entry });
    }

    fn makes_leads(&mut self, now: Stamp) {
        let place = self.log(now).place().unwrap();
        let bytes = entry_bytes(&DecodedEntry {
            account: self.new.account(),
            seq: place.seq.next().unwrap(),
            prev: place.hash,
            at: now,
            epoch: place.restores,
            signer: Signer::Device(self.phone().id()),
            op: Op::GroupCreate {
                group: LEADS,
                parent: None,
            },
            names: None,
        });
        let bytes = bytes.unwrap();
        let key = self.phone().signing_key().unwrap();
        let text = canonical_of(&bytes).unwrap();
        let signatures = key.sign(&TEAM_LOG_DOMAIN, text, &mut drawn(6)).unwrap();
        let entry = TeamEntry {
            entry: TeamEntryBytes::new(bytes).unwrap(),
            signatures: Signatures::new(signatures.as_bytes().to_vec()).unwrap(),
            cosigners: List::new(Vec::new()).unwrap(),
            passkeys: List::new(Vec::new()).unwrap(),
            names: Setting::Unset,
        };
        self.team_takes(&[entry], now);
    }

    /// The team log, read to its end with a head that was signed at that time.
    fn log(&self, signed: Stamp) -> TeamLog {
        let mut log = TeamLog::new(self.new.account(), TrustedKeys::none());
        log.take(&self.team, signed).unwrap();
        log
    }

    /// The same for the member list of "Plans".
    fn list(&self, signed: Stamp) -> MemberList {
        let log = self.log(signed);
        let mut list = MemberList::new(PLANS, &log);
        list.take(&self.plans, &log, signed).unwrap();
        list
    }

    /// Her phone reads both lists, and does something with them at once.
    fn reads<T>(&self, now: Stamp, does: impl FnOnce(&JustRead<'_>) -> T) -> T {
        let (log, list) = (self.log(now), self.list(now));
        let restores = Arc::new(Restores::new());
        does(&JustRead::of(&log, &list, restores, self.phone(), now).unwrap())
    }

    /// A program on the laptop writes an order into the list, without a passkey. Gives the place of the entry.
    fn laptop_writes(&mut self, op: SpaceOp, now: Stamp) -> Place {
        let last = self.list(now).place().unwrap();
        let text = EntryText {
            space: PLANS,
            seq: last.seq.next().unwrap(),
            prev: last.hash,
            epoch: last.restores,
            signer: self.laptop.id(),
            team: self.log(now).place().unwrap(),
            op,
        };
        let key = self.laptop.signing_key().unwrap();
        let written = write_entry(&text).unwrap();
        let signatures = key.sign(&SPACE_CHAIN_DOMAIN, &written, &mut drawn(7));
        let entry = SpaceEntry {
            entry: SpaceEntryBytes::new(text.preimage().unwrap()).unwrap(),
            signatures: Signatures::new(signatures.unwrap().as_bytes().to_vec()).unwrap(),
            cosigners: List::new(Vec::new()).unwrap(),
            passkeys: List::new(Vec::new()).unwrap(),
        };
        self.plans_takes(&entry, now);
        self.list(now).place().unwrap()
    }

    /// The group "Leads" manages "Plans". As no passkey signs it, it counts a day later.
    fn laptop_lets_leads_manage(&mut self, now: Stamp) -> Place {
        let op = SpaceOp::Grant {
            to: GrantTo::Group(LEADS),
            role: GrantRole::Manager,
            cap_bytes: None,
            payer: Payer::Owner,
        };
        self.laptop_writes(op, now)
    }

    /// What somebody knows who has read both lists at that time.
    fn who(&self, now: Stamp) -> Who {
        let (log, list) = (self.log(now), self.list(now));
        Who::new(&log, &list, Arc::new(Restores::new()), now).unwrap()
    }

    /// Whether "Leads" manages "Plans" then.
    fn leads_manage(&self, now: Stamp) -> bool {
        let who = self.who(now);
        let grant = who.list().state().grant(&Grantee::Group(LEADS));
        grant.is_some_and(|grant| grant.is_active() && grant.role == GrantRole::Manager)
    }

    /// The orders that wait at that time.
    fn waiting(&self, now: Stamp) -> Vec<Place> {
        let who = self.who(now);
        let waiting = who.list().state().waiting();
        waiting.map(|order| order.place).collect()
    }
}

/// Old versions stay for so many days.
fn days(days: u16) -> Keep {
    Keep::History {
        days: HistoryDays::new(days).unwrap(),
    }
}

/// Nobody deletes a new file for so many days.
fn lock(days: u16) -> Keep {
    let days = LockDays::new(days).unwrap();
    Keep::NewObjects {
        rule: LockRule::Governance { days },
    }
}

/// A program on Anna's laptop lets a group manage "Plans". Her phone shows the order, she stops it, and it never counts.
#[test]
fn a_manager_stops_a_waiting_order() {
    let mut anna = Anna::with_plans();
    let waiting = anna.laptop_lets_leads_manage(at(200));
    let mut untouched = Anna::with_plans();
    untouched.laptop_lets_leads_manage(at(200));
    assert!(untouched.leads_manage(at(300 + A_DAY)), "it would count");

    assert_eq!(anna.waiting(at(300)), [waiting]);
    let order = anna.reads(at(300), |lists| stop(lists, &waiting, &mut drawn(8)));
    let order = order.unwrap();
    assert_eq!(order.ask(), GrantRevoke { space: PLANS });
    assert_eq!(order.counts(), Counts::AtOnce);
    assert_eq!(order.place().fits(&anna.list(at(300))), Fits::NotReadYet);
    anna.plans_takes(&order.change().entry, at(301));
    assert_eq!(order.place().fits(&anna.list(at(302))), Fits::Same);
    assert!(anna.waiting(at(302)).is_empty());
    assert!(!anna.leads_manage(at(300 + A_DAY)));

    // The notice still stands on her screen, and she presses "Stop" once more.
    let again = anna.reads(at(303), |lists| stop(lists, &waiting, &mut drawn(9)));
    let late = NoOrder::Refused(SpaceRefusal::DoesNotWait);
    assert_eq!(again.unwrap_err(), late);
}

/// Anna has given "Plans" to the group "Leads" and has left it. The account is still hers, and the space is not.
#[test]
fn whoever_is_no_manager_cannot() {
    let mut anna = Anna::with_plans();
    anna.laptop_lets_leads_manage(at(200));
    let leaves = SpaceOp::Revoke {
        grantee: Grantee::Member(anna.new.member()),
    };
    anna.laptop_writes(leaves, at(300 + A_DAY));

    let refused = |op: SpaceOpName| Some(NoOrder::Refused(SpaceRefusal::NotAManager { op }));
    anna.reads(at(400 + A_DAY), |lists| {
        let ent = &mut drawn(10);
        let history = set_history(lists, HistoryMode::Forward, ent).err();
        assert_eq!(history, refused(SpaceOpName::History));
        // She hears it before anybody asks for her passkey.
        for keeps in [days(14), lock(30)] {
            assert_eq!(
                keep(lists, keeps, ent).err(),
                refused(SpaceOpName::Keep),
                "{keeps:?}"
            );
        }
        let request = end_request(lists, RequestId::from_bytes([1; 16]), ent).err();
        assert_eq!(request, refused(SpaceOpName::RequestEnd));
        let log = LogName::from_bytes([2; 16]);
        let end = RecordPlace {
            number: RecordNumber::FIRST,
            running: Hash48::from_bytes([3; 48]),
        };
        let end = add_log_end(lists, Epoch::FIRST, log, end, ent).err();
        assert_eq!(end, refused(SpaceOpName::LogEndAdd));
    });
}

fn needs_a_passkey(order: Result<KeepOrder, NoOrder>) -> PasskeyAsked<RetentionSet> {
    match order.unwrap() {
        KeepOrder::NeedsAPasskey(asked) => asked,
        KeepOrder::Ready(order) => panic!("it went without a passkey: {order:?}"),
    }
}

/// An answer that no passkey has given.
fn made_up() -> PasskeyProof {
    let document = || PasskeyDocument::new(vec![2; 8]).unwrap();
    PasskeyProof {
        passkey: PasskeyId::new(vec![1; 8]).unwrap(),
        client_data: document(),
        authenticator_data: document(),
        signature: PasskeySignature::new(vec![3; 8]).unwrap(),
    }
}

/// A program on Anna's phone wants to empty the history of "Plans". It comes no further than the question for her passkey.
/// A lock on new files takes nothing away, so nobody asks for one.
#[test]
fn what_takes_something_away_needs_a_passkey_and_a_lock_does_not() {
    let mut anna = Anna::with_plans();
    let lock = anna.reads(at(200), |lists| keep(lists, lock(30), &mut drawn(11)));
    let KeepOrder::Ready(lock) = lock.unwrap() else {
        panic!("it takes nothing away");
    };
    assert_eq!(lock.ask(), RetentionSet { space: PLANS });
    assert_eq!(lock.counts(), Counts::AtOnce);

    let ask = |lists: &JustRead<'_>| keep(lists, days(14), &mut drawn(12));
    let asked = needs_a_passkey(anna.reads(at(200), ask));
    assert_eq!(asked.until(), at(200 + 2 * A_DAY));
    assert!(asked.passkeys().is_empty(), "she has set up none yet");
    let answer = anna.reads(at(260), |lists| asked.clone().answered(lists, made_up()));
    assert_eq!(answer.unwrap_err(), NoOrder::AnotherPasskey);

    // While she looks for her key another entry comes into the list. A passkey says yes to one place only.
    anna.plans_takes(&lock.change().entry, at(270));
    let late = anna.reads(at(300), |lists| asked.clone().answered(lists, made_up()));
    assert_eq!(late.unwrap_err(), NoOrder::ListMoved);
    let again = needs_a_passkey(anna.reads(at(300), ask));
    assert_ne!(again.hash(), asked.hash());
}
