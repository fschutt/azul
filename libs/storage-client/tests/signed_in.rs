//! What a device believes of the two signed lists of its account: the log of the team, and the member list of a space. The
//! entries are real ones, signed with real keys by the devices of Anna. The servers of these tests hand them out, and do
//! what a server does that somebody has broken into: they show an old list, two different ones, or a wrong time.

mod common;

use std::{collections::BTreeSet, ops::Range, sync::Arc, time::Instant};

use azlin_chain::{
    list_times, ChainId, Head, RestoreRow, Restores, SeenHead, SpaceHead, SpaceLog,
    StampedBeforeHead, TeamHead,
};
use azlin_client::{
    enroll::{
        DeviceNote, NewAccount, NewDevice, OwnDevice, SeenCode, SpaceNote, TakeOut, Whom, WithKey,
    },
    new_keys::{
        names::{EntryNames, Name},
        JustRead,
    },
    signed_in::{
        orders::{set_history, Counts},
        read_space, read_team, BadList, List, MemberList, NewSpace, NoSpaceKey, NotRead, OpensWith,
        Remembered, SpaceKeys, TeamLog, Who, WhyNot,
    },
    Client, Found,
};
use azlin_cluster_map::fixture::map_key;
use azlin_contract::native::Verb;
use azlin_keys::{
    strong::{
        recovery::WayForm,
        space::{first_space_key, make_missing, NamedSpaceKey, OlderKey, SpaceNow},
        KeyBundle, Signer, StrongKeys,
    },
    EntropyError,
};
use azlin_regbase::Place;
use azlin_seams::{
    sim::Rng, AccountKind, ChainSeq, Entropy, Epoch, GroupId, Hash48, RestoreEpoch, SpaceId, Span,
    Stamp,
};
use azlin_spaces::{
    entry_hash, write_entry, EntryText, GrantRole, GrantTo, Grantee, HistoryDays, HistoryMode,
    Keep, Payer, SpaceKind, SpaceOp, SpaceRefusal, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::{
    canonical_of, entry_bytes, DecodedEntry, Op, Refusal, Signer as By, TrustedKeys, Wipe,
    TEAM_LOG_DOMAIN,
};
use azlin_wire::{
    frame::frame,
    values::{Envelope, List as Row, Rows, Setting, Signatures, SpaceEntryBytes, TeamEntryBytes},
    verbs::{
        KeyOf, Reading, Rest, SpaceChainGetAnswer, SpaceEntry, SpaceRow, TeamChange, TeamEntry,
        TeamLogGetAnswer, TeamRow, WrapKind, WrappedKey,
    },
};
use azul_crypto::policy::Policy;
use azul_testroom::Room;
use common::{
    device::settings,
    group::{earlier, later, NOW},
    person::ACCOUNT,
    storage::{Fate, Storage},
    SPACE,
};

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

const A_DAY: u64 = 24 * 60 * 60;

/// Two groups of the account.
const LEADS: GroupId = GroupId::from_bytes([0x61; 16]);
const OTHERS: GroupId = GroupId::from_bytes([0x62; 16]);

/// Anna, with a phone and a laptop, and what the servers have of her account.
#[derive(Clone)]
struct Anna {
    new: Arc<NewAccount>,
    laptop: Arc<OwnDevice>,
    team: Vec<TeamRow>,
    space: Vec<SpaceRow>,
    wraps: Vec<WrappedKey>,
}

impl Anna {
    /// The phone opens the account. After a minute it lets the laptop in.
    fn new() -> Anna {
        let new =
            NewAccount::draw(AccountKind::Personal, &called("Anna"), at(0), &mut drawn(1)).unwrap();
        let laptop = NewDevice::draw(None, Instant::now(), &mut drawn(2)).unwrap();
        let code = laptop.code(Instant::now()).unwrap();
        let mut anna = Anna {
            laptop: Arc::new(laptop.into_own()),
            team: Vec::new(),
            space: Vec::new(),
            wraps: Vec::new(),
            new: Arc::new(new),
        };
        let first = anna.new.first_change(WayForm::ForTests, &mut drawn(3));
        anna.team_takes(&first.unwrap(), at(0));
        let note = DeviceNote {
            team: anna.log().place().unwrap(),
            spaces: Vec::new(),
        };
        let vouched = SeenCode::new(code).same_words();
        let change = anna.inside(at(60), |inside| {
            vouched.let_in(inside, &note, &mut drawn(4)).unwrap()
        });
        anna.team_takes(&change, at(60));
        anna
    }

    fn phone(&self) -> &OwnDevice {
        self.new.first_device()
    }

    fn team_takes(&mut self, change: &TeamChange, time: Stamp) {
        for entry in change.entries.as_slice() {
            let seq = ChainSeq::new(self.team.len() as u64);
            let entry = entry.clone();
            self.team.push(TeamRow { seq, time, entry });
        }
    }

    /// The log, read by somebody who knew nothing before.
    fn log(&self) -> TeamLog {
        self.log_up_to(self.team.len())
    }

    fn log_up_to(&self, entries: usize) -> TeamLog {
        let rows = &self.team[..entries];
        let mut log = TeamLog::new(self.new.account(), TrustedKeys::none());
        log.take(rows, rows.last().unwrap().time).unwrap();
        log
    }

    /// The member list of the space, read together with the log.
    fn list(&self) -> MemberList {
        let log = self.log();
        let mut list = MemberList::new(SPACE, &log);
        let head = self.space.last().unwrap().time;
        list.take(&self.space, &log, head).unwrap();
        list
    }

    /// What the phone does with everything that it has read.
    fn inside<T>(&self, now: Stamp, does: impl FnOnce(&WithKey<'_>) -> T) -> T {
        let mut log = self.log();
        // The end of the log is signed at this moment, also when nothing new is in it.
        log.take(&[], now).unwrap();
        // It does not know what the servers have, so it makes every envelope again.
        let stored = BTreeSet::new();
        does(&WithKey::of(&log, self.phone(), self.new.person(), &stored, now).unwrap())
    }

    /// The phone takes the laptop out. Gives the new keys of Anna.
    fn takes_out_the_laptop(&mut self, now: Stamp) -> KeyBundle {
        let out = self.inside(now, |inside| {
            let whom = Whom::One(self.laptop.id());
            TakeOut::make(inside, whom, Wipe::Keep, &mut drawn(5)).unwrap()
        });
        self.team_takes(out.change(), now);
        out.person().duplicate()
    }

    /// The phone writes this order into the log.
    fn orders(&mut self, op: Op, now: Stamp) {
        let place = self.log().place().unwrap();
        let bytes = entry_bytes(&DecodedEntry {
            account: self.new.account(),
            seq: place.seq.next().unwrap(),
            prev: place.hash,
            at: now,
            epoch: place.restores,
            signer: By::Device(self.phone().id()),
            op,
            names: None,
        });
        let bytes = bytes.unwrap();
        let key = self.phone().signing_key().unwrap();
        let text = canonical_of(&bytes).unwrap();
        let signatures = key.sign(&TEAM_LOG_DOMAIN, text, &mut drawn(6)).unwrap();
        let entry = TeamEntry {
            entry: TeamEntryBytes::new(bytes).unwrap(),
            signatures: Signatures::new(signatures.as_bytes().to_vec()).unwrap(),
            cosigners: Row::new(Vec::new()).unwrap(),
            passkeys: Row::new(Vec::new()).unwrap(),
            names: Setting::Unset,
        };
        let seq = place.seq.next().unwrap();
        let time = now;
        self.team.push(TeamRow { seq, time, entry });
    }

    /// The laptop makes the space.
    fn laptop_makes_the_space(&mut self, now: Stamp) {
        let new = new_space(&self.log(), &self.laptop, now);
        self.wraps.extend_from_slice(new.change().keys.as_slice());
        self.space.push(SpaceRow {
            seq: ChainSeq::MIN,
            time: now,
            entry: new.change().entry.clone(),
        });
    }

    /// The laptop makes a group the manager of the space. No passkey signs that, so it counts a day later.
    fn laptop_grants(&mut self, group: GroupId, now: Stamp) {
        let op = SpaceOp::Grant {
            to: GrantTo::Group(group),
            role: GrantRole::Manager,
            cap_bytes: None,
            payer: Payer::Owner,
        };
        let row = self.laptop_writes(op, now);
        self.space.push(row);
    }

    /// An entry of the laptop for the member list, without a passkey.
    fn laptop_writes(&self, op: SpaceOp, now: Stamp) -> SpaceRow {
        let place = self.list().place().unwrap();
        let text = EntryText {
            space: SPACE,
            seq: place.seq.next().unwrap(),
            prev: place.hash,
            epoch: place.restores,
            signer: self.laptop.id(),
            team: self.log().place().unwrap(),
            op,
        };
        self.laptop_signs(&text, now)
    }

    /// Any entry of the member list, with the signature of the laptop.
    fn laptop_signs(&self, text: &EntryText, now: Stamp) -> SpaceRow {
        let key = self.laptop.signing_key().unwrap();
        let written = write_entry(text).unwrap();
        let signatures = key.sign(&SPACE_CHAIN_DOMAIN, &written, &mut drawn(7));
        let signatures = signatures.unwrap().as_bytes().to_vec();
        SpaceRow {
            seq: text.seq,
            time: now,
            entry: SpaceEntry {
                entry: SpaceEntryBytes::new(text.preimage().unwrap()).unwrap(),
                signatures: Signatures::new(signatures).unwrap(),
                cosigners: Row::new(Vec::new()).unwrap(),
                passkeys: Row::new(Vec::new()).unwrap(),
            },
        }
    }

    /// What somebody says of the lists who has just read them.
    fn who(&self, now: Stamp) -> Who {
        self.who_has_read(now, now)
    }

    /// The same at `now`, when the servers had signed the lists at the time `read`.
    fn who_has_read(&self, read: Stamp, now: Stamp) -> Who {
        let (mut log, mut list) = (self.log(), self.list());
        log.take(&[], read).unwrap();
        list.take(&[], &log, read).unwrap();
        Who::new(&log, &list, Arc::new(Restores::new()), now).unwrap()
    }
}

fn new_space(team: &TeamLog, by: &OwnDevice, now: Stamp) -> NewSpace {
    NewSpace::make(SPACE, SpaceKind::Shared, team, by, now, &mut drawn(8)).unwrap()
}

/// Whether this group manages the space at that time.
fn manages(who: &Who, group: GroupId) -> bool {
    let grant = who.list().state().grant(&Grantee::Group(group));
    grant.is_some_and(|grant| grant.role == GrantRole::Manager)
}

/// The phone has seen that the stolen laptop was taken out. A server shows it the list from before that, with the head
/// that was right then. The laptop would still get every new key.
#[test]
fn a_list_that_ends_before_the_place_we_remember_is_an_alarm() {
    let mut anna = Anna::new();
    let before = anna.team.len();
    anna.takes_out_the_laptop(at(120));
    let known = anna.log().place().unwrap();

    let old = anna.log_up_to(before);
    let laptop = anna.laptop.id();
    assert!(old.at(at(121)).device_is_active_at(&laptop, at(121)));
    let last = old.place().unwrap();
    let refused = old.check_end(&last, Some(&known)).unwrap_err();
    let shown = Some(last.seq);
    assert_eq!(refused, BadList::EndsBefore { known, shown });
    assert!(refused.is_alarm());

    // Without that memory nobody could tell, so it is the memory that counts here and nothing else.
    assert_eq!(old.check_end(&last, None), Ok(()));
    let whole = anna.log();
    assert_eq!(whole.check_end(&known, Some(&known)), Ok(()));
    assert!(!whole.at(at(121)).device_is_active_at(&laptop, at(121)));
}

#[test]
fn an_older_member_list_is_an_alarm_too() {
    let mut anna = Anna::new();
    anna.orders(group(LEADS), at(70));
    anna.laptop_makes_the_space(at(100));
    let old = anna.list();
    anna.laptop_grants(LEADS, at(200));
    let known = anna.list().place().unwrap();
    let last = old.place().unwrap();
    let shown = Some(last.seq);
    let refused = old.check_end(&last, Some(&known));
    assert_eq!(refused, Err(BadList::EndsBefore { known, shown }));
}

/// The server shows the phone one history and the laptop another one. The laptop has read the first a week ago.
#[test]
fn another_entry_at_a_place_that_was_read_is_an_alarm() {
    let mut first = Anna::new();
    let mut second = first.clone();
    first.orders(group(LEADS), at(70));
    second.orders(group(OTHERS), at(70));
    let known = first.log().place().unwrap();
    second.orders(group(LEADS), at(80));

    let log = second.log();
    let end = log.place().unwrap();
    assert_eq!(log.check_end(&end, None), Ok(()));
    let refused = log.check_end(&end, Some(&known)).unwrap_err();
    assert_eq!(refused, BadList::TwoHistories { at: known.seq });
    assert!(refused.is_alarm());

    // The same when the signed head names another entry than the one that came.
    let shown = first
        .log()
        .check_end(&second.log_up_to(4).place().unwrap(), None);
    assert_eq!(shown, Err(BadList::TwoHistories { at: known.seq }));
}

/// The signed head says that the laptop is out, and the server says "there are no more entries" before that one.
#[test]
fn entries_that_a_server_leaves_out_are_missed_by_the_signed_head() {
    let mut anna = Anna::new();
    let before = anna.team.len();
    anna.takes_out_the_laptop(at(120));
    let head = anna.log().place().unwrap();
    let refused = anna.log_up_to(before).check_end(&head, None).unwrap_err();
    assert_eq!(refused, BadList::LeavesOut { head: head.seq });
    assert!(refused.is_alarm());

    // Nor does an entry from the middle go missing.
    let mut rows = anna.team.clone();
    rows.remove(2);
    let mut log = TeamLog::new(anna.new.account(), TrustedKeys::none());
    assert!(log.take(&rows, at(120)).unwrap_err().is_alarm());
}

/// One byte of what the phone has signed is another one. Nothing of that answer is taken, and the device still knows what
/// it knew before.
#[test]
fn an_entry_with_a_changed_byte_counts_for_nothing() {
    let anna = Anna::new();
    let last = anna.team.last().unwrap();
    let mut other_signature = last.clone();
    let mut bytes = last.entry.signatures.as_bytes().to_vec();
    *bytes.last_mut().unwrap() ^= 1;
    other_signature.entry.signatures = Signatures::new(bytes).unwrap();
    let mut other_text = last.clone();
    let mut bytes = last.entry.entry.as_bytes().to_vec();
    *bytes.last_mut().unwrap() ^= 1;
    other_text.entry.entry = TeamEntryBytes::new(bytes).unwrap();
    let mut other_place = last.clone();
    other_place.seq = last.seq.next().unwrap();

    let mut log = anna.log_up_to(anna.team.len() - 1);
    let known = log.place();
    for changed in [other_signature, other_text, other_place] {
        let at_place = changed.seq;
        let refused = log.take(&[changed], at(60)).unwrap_err();
        assert!(refused.is_alarm(), "{refused}");
        assert!(matches!(refused, BadList::Entry { at, .. } if at == at_place));
        assert_eq!(log.place(), known);
    }
    log.take(&anna.team[anna.team.len() - 1..], at(60)).unwrap();
    assert_eq!(log.place(), anna.log().place());
}

/// A head is signed after the entries that it covers. An entry "from tomorrow" would end the waits of today.
#[test]
fn an_entry_that_came_after_the_signed_head_is_an_alarm() {
    let mut anna = Anna::new();
    let mut log = TeamLog::new(anna.new.account(), TrustedKeys::none());
    let refused = log.take(&anna.team, at(59)).unwrap_err();
    let (stamp, head) = (at(60), at(59));
    let why = WhyNot::Team(Refusal::StampedAhead { stamp, head });
    let last = anna.log().place().unwrap().seq;
    assert_eq!(refused, BadList::Entry { at: last, why });
    assert!(refused.is_alarm());

    anna.laptop_makes_the_space(at(100));
    let log = anna.log();
    let mut list = MemberList::new(SPACE, &log);
    let refused = list.take(&anna.space, &log, at(99)).unwrap_err();
    let (entry, head) = (at(100), at(99));
    let why = WhyNot::Space(SpaceRefusal::AfterHead { entry, head });
    assert_eq!(
        refused,
        BadList::Entry {
            at: ChainSeq::MIN,
            why
        }
    );
    assert!(refused.is_alarm());
}

/// The laptop made the space in March and was taken out in May. Whoever reads the list in June with the team of June would
/// refuse the entry of March, and with it the whole space.
#[test]
fn an_entry_of_a_space_is_judged_by_the_team_of_its_own_time() {
    let mut anna = Anna::new();
    anna.laptop_makes_the_space(at(100));
    anna.takes_out_the_laptop(at(200));
    assert!(anna.list().state().is_created());

    // The thief has the laptop and a server. He makes the same space after the laptop was out.
    let log = anna.log();
    let mut late = anna.space.clone();
    late[0].time = at(300);
    let mut list = MemberList::new(SPACE, &log);
    let refused = list.take(&late, &log, at(300)).unwrap_err();
    let why = WhyNot::Space(SpaceRefusal::SignerNotActive);
    assert_eq!(
        refused,
        BadList::Entry {
            at: ChainSeq::MIN,
            why
        }
    );
    assert!(list.place().is_none());
}

/// Eve has an account of her own, with good keys. That gives her nothing in a space of Anna.
#[test]
fn an_entry_by_a_device_of_another_account_does_not_count() {
    let anna = Anna::new();
    let eve =
        NewAccount::draw(AccountKind::Personal, &called("Eve"), at(0), &mut drawn(20)).unwrap();
    let change = eve.first_change(WayForm::ForTests, &mut drawn(21)).unwrap();
    let rows = change.entries.as_slice().iter().zip(0..);
    let rows: Vec<TeamRow> = rows
        .map(|(entry, number)| TeamRow {
            seq: ChainSeq::new(number),
            time: at(0),
            entry: entry.clone(),
        })
        .collect();
    let mut hers = TeamLog::new(eve.account(), TrustedKeys::none());
    hers.take(&rows, at(0)).unwrap();
    // Nor is her log taken for that of Anna.
    let mut log = TeamLog::new(anna.new.account(), TrustedKeys::none());
    assert!(log.take(&rows, at(0)).unwrap_err().is_alarm());

    let made = new_space(&hers, eve.first_device(), at(100));
    let row = SpaceRow {
        seq: ChainSeq::MIN,
        time: at(100),
        entry: made.change().entry.clone(),
    };
    let log = anna.log();
    let mut list = MemberList::new(SPACE, &log);
    let refused = list.take(&[row], &log, at(100)).unwrap_err();
    let why = WhyNot::Space(SpaceRefusal::SignerUnknown);
    assert_eq!(
        refused,
        BadList::Entry {
            at: ChainSeq::MIN,
            why
        }
    );
}

fn group(group: GroupId) -> Op {
    Op::GroupCreate {
        group,
        parent: None,
    }
}

/// A program on the laptop makes a group the manager of the space. No passkey has signed that, so it waits for a day.
#[test]
fn an_order_that_waits_counts_when_its_time_has_come_and_not_before() {
    let mut anna = Anna::new();
    anna.orders(group(LEADS), at(70));
    anna.laptop_makes_the_space(at(100));
    anna.laptop_grants(LEADS, at(200));
    assert!(!manages(&anna.who(at(201)), LEADS));
    assert!(!manages(&anna.who(at(199 + A_DAY)), LEADS));
    assert!(manages(&anna.who(at(200 + A_DAY)), LEADS));
}

/// In the evening Anna finds out, and her phone takes the laptop out. The next day the order counts for nothing, although
/// nobody has written another entry into the member list.
#[test]
fn an_order_that_waits_ends_with_the_device_that_signed_it() {
    let mut anna = Anna::new();
    anna.orders(group(LEADS), at(70));
    anna.laptop_makes_the_space(at(100));
    anna.laptop_grants(LEADS, at(200));
    anna.takes_out_the_laptop(at(300));
    assert!(!manages(&anna.who(at(200 + A_DAY)), LEADS));
    assert!(!manages(&anna.who(at(200 + 9 * A_DAY)), LEADS));
}

/// The lists were read a minute before the end of the wait. In that minute somebody may have stopped the order, so a minute
/// after it the order still waits. It counts when the servers have said again that nothing came.
#[test]
fn no_wait_ends_in_the_time_after_the_lists_were_read() {
    let mut anna = Anna::new();
    anna.orders(group(LEADS), at(70));
    anna.laptop_makes_the_space(at(100));
    anna.laptop_grants(LEADS, at(200));
    let (before, after) = (at(140 + A_DAY), at(260 + A_DAY));
    assert!(!manages(&anna.who_has_read(before, after), LEADS));
    assert!(manages(&anna.who_has_read(after, after), LEADS));
    // Of a server that is a second behind this device learns nothing that would take the time back.
    let mut log = anna.log();
    log.take(&[], after).unwrap();
    log.take(&[], before).unwrap();
    let list = &mut anna.list();
    list.take(&[], &log, after).unwrap();
    let who = Who::new(&log, list, Arc::new(Restores::new()), after).unwrap();
    assert!(manages(&who, LEADS));
}

/// A program on the laptop sets the history to two weeks. The servers refuse that without a passkey, so in a list it is
/// an alarm. It is not "something that this device has not read yet": then nobody would ever read this list to its end
/// again, also when the order had its passkey.
#[test]
fn the_first_number_of_days_is_judged_here_as_on_the_servers() {
    let mut anna = Anna::new();
    anna.laptop_makes_the_space(at(100));
    let days = HistoryDays::LEAST;
    let row = anna.laptop_writes(SpaceOp::Keep(Keep::History { days }), at(200));
    let (log, at_seq) = (anna.log(), row.seq);
    let refused = anna.list().take(&[row], &log, at(200)).unwrap_err();
    let BadList::Entry { at, why } = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(at, at_seq);
    assert!(
        matches!(why, WhyNot::Space(SpaceRefusal::NeedsAPasskey { .. })),
        "{why:?}"
    );
}

/// A server leaves out the last entry, and the head says that there was no restore since. So the entry has to be there. After
/// a restore it can be gone, and that is nobody's fault.
#[test]
fn a_restore_excuses_a_place_that_is_missing_and_only_a_later_one_does() {
    let mut anna = Anna::new();
    let old = anna.log();
    anna.takes_out_the_laptop(at(120));
    let after_restores = |number: u64, place: Place| Place {
        restores: RestoreEpoch::new(number),
        ..place
    };
    let (known, last) = (anna.log().place().unwrap(), old.place().unwrap());
    let known = after_restores(1, known);
    let judged = |restores| old.check_end(&after_restores(restores, last), Some(&known));
    let shown = Some(last.seq);
    for same_or_earlier in [0, 1] {
        assert_eq!(
            judged(same_or_earlier),
            Err(BadList::EndsBefore { known, shown })
        );
    }
    let restores = RestoreEpoch::new(2);
    assert_eq!(judged(2), Err(BadList::SetBack { restores }));
}

fn opens<'a>(
    anna: &Anna,
    wraps: &[WrappedKey],
    keys: impl IntoIterator<Item = &'a KeyBundle>,
) -> SpaceKeys {
    let who = anna.who(at(500));
    let person = OpensWith::new(anna.new.member(), keys).unwrap();
    SpaceKeys::open(who.list().state(), &person, wraps, who.now()).unwrap()
}

#[test]
fn a_person_opens_the_key_that_the_list_names_and_nobody_else_does() {
    let mut anna = Anna::new();
    anna.laptop_makes_the_space(at(100));
    let named = anna.list().state().commitment(Epoch::FIRST).unwrap().key_id;
    let keys = opens(&anna, &anna.wraps, [anna.new.person()]);
    assert_eq!(keys.newest().unwrap().key_id(), named);
    assert_eq!(keys.missing_from(), None);

    let not_given = NoSpaceKey::NotGiven {
        epoch: Epoch::FIRST,
    };
    let eve =
        NewAccount::draw(AccountKind::Personal, &called("Eve"), at(0), &mut drawn(20)).unwrap();
    let keys = opens(&anna, &anna.wraps, [eve.person()]);
    assert_eq!(keys.newest().err(), Some(not_given));
    // The server keeps the envelope back.
    let keys = opens(&anna, &[], [anna.new.person()]);
    assert_eq!(keys.newest().err(), Some(not_given));
    assert_eq!(keys.missing_from(), Some(Epoch::FIRST));
}

/// Anna has new keys since the laptop is out. Nobody has sealed the key of the space to them yet.
#[test]
fn an_earlier_key_of_a_person_still_opens_what_was_sealed_to_it() {
    let mut anna = Anna::new();
    anna.laptop_makes_the_space(at(100));
    let next = anna.takes_out_the_laptop(at(200));
    let alone = opens(&anna, &anna.wraps, [&next]);
    assert!(alone.newest().is_err());
    let both = opens(&anna, &anna.wraps, [&next, anna.new.person()]);
    assert!(both.newest().is_ok());
}

/// Somebody seals another key to Anna and says that it is the one of the space. With it he could read what she writes from
/// then on.
#[test]
fn another_key_than_the_one_in_the_list_is_never_used() {
    let mut anna = Anna::new();
    anna.laptop_makes_the_space(at(100));
    let named = anna.list().state().commitment(Epoch::FIRST).unwrap().key_id;
    let his = first_space_key(&SPACE, &mut drawn(30)).unwrap();
    assert_ne!(his.key_id(), named);
    let to_anna = StrongKeys::from_bundle(anna.new.person()).unwrap();
    let now = SpaceNow {
        newest: NamedSpaceKey::of(&his),
        receivers: vec![to_anna.public().unwrap().kem],
    };
    let keys = anna.laptop.strong().unwrap();
    let signer = Signer {
        device: &anna.laptop.id(),
        keys: &keys,
    };
    let policy = Policy::strongest().at(at(100).as_secs());
    let stored = BTreeSet::new();
    let ent = &mut drawn(31);
    let made = make_missing(&policy, &now, &his, OlderKey::First, &stored, &signer, ent).unwrap();
    let wrong: Vec<WrappedKey> = made
        .into_iter()
        .map(|wrap| WrappedKey {
            kind: WrapKind::SpaceKey,
            epoch: wrap.name.epoch(),
            recipient: wrap.name.to(),
            of: KeyOf::Space { space: SPACE },
            envelope: Envelope::new(wrap.envelope.to_bytes()).unwrap(),
        })
        .collect();
    assert_eq!(wrong.len(), 1);
    assert!(opens(&anna, &wrong, [anna.new.person()]).newest().is_err());

    // It does not stand in the way of the right one either.
    let both = [wrong, anna.wraps.clone()].concat();
    let keys = opens(&anna, &both, [anna.new.person()]);
    assert_eq!(keys.newest().unwrap().key_id(), named);
}

// ---- over a connection, with the memory on the disk ----

fn place(number: u64) -> Place {
    Place {
        seq: ChainSeq::new(number),
        hash: Hash48::from_bytes([number as u8; 48]),
        restores: RestoreEpoch::ZERO,
    }
}

async fn client(storage: &Storage, folder: &Room) -> Client {
    let client = Client::start(settings(storage, folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    client
}

/// The next `times` questions for the log of the team hear: "there are no entries", with a head that was signed then.
fn shows_an_empty_log(storage: &Storage, times: usize, signed: Stamp) {
    let mut state = storage.state();
    let head = state.group.sign(TeamHead {
        account: ACCOUNT,
        place: place(3),
        state: Hash48::from_bytes([1; 48]),
        times: Hash48::from_bytes([2; 48]),
        signed,
    });
    let answer = TeamLogGetAnswer {
        head,
        rows: Rows::new(0).unwrap(),
        rest: Rest::End,
    };
    for _ in 0..times {
        state.fate(Verb::TeamLogGet, Fate::says(answer.clone()));
    }
}

async fn reads(client: &Client) -> NotRead {
    let mut log = TeamLog::new(ACCOUNT, TrustedKeys::none());
    let read = read_team(client, &mut log, Reading::Member).await;
    assert!(log.place().is_none());
    read.unwrap_err()
}

/// A new device gets from the one that let it in how far the lists go. That is written down, so an older list is an alarm
/// after the program was closed and opened again, too.
#[tokio::test(flavor = "multi_thread")]
async fn the_place_that_was_seen_lies_on_the_disk_and_each_reading_asks_for_it() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let known = place(5);
    let of_the_space = place(7);
    let first = client(&storage, &folder).await;
    assert_eq!(Remembered::team(&first, ACCOUNT).await, Ok(None));
    let note = DeviceNote {
        team: known,
        spaces: vec![SpaceNote {
            space: SPACE,
            chain: of_the_space,
            files: None,
        }],
    };
    Remembered::take_over(&first, ACCOUNT, &note).await.unwrap();
    first.stop().await;

    let again = client(&storage, &folder).await;
    // When the servers signed that head the other device does not say. So no entry is said to be from before it. The times
    // of the entries it does not say either.
    let seen = SeenHead {
        place: of_the_space,
        times: None,
        signed: Stamp::from_secs(0),
    };
    assert_eq!(Remembered::members(&again, SPACE).await, Ok(Some(seen)));
    let other = SpaceId::from_bytes([9; 16]);
    assert_eq!(Remembered::members(&again, other).await, Ok(None));
    // One server can be a moment behind the others. After the third answer it is no moment any more.
    shows_an_empty_log(&storage, 3, NOW);
    let why = BadList::EndsBefore { known, shown: None };
    assert!(why.is_alarm());
    let list = List::Team;
    assert_eq!(reads(&again).await, NotRead::List { list, why });
    assert_eq!(storage.state().count(Verb::TeamLogGet), 3);
    again.stop().await;
}

/// A head of last night can hide that the laptop was taken out this morning, and one from next week would end every wait of
/// this week. The time that the servers have signed says which is which, and not the clock of the computer.
#[tokio::test(flavor = "multi_thread")]
async fn a_signed_head_counts_only_when_it_is_from_now() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let client = client(&storage, &folder).await;
    let why = |read: NotRead| match read {
        NotRead::List {
            list: List::Team,
            why,
        } => why,
        other => panic!("{other}"),
    };

    shows_an_empty_log(&storage, 3, earlier(Span::minutes(11)));
    let old = why(reads(&client).await);
    assert!(matches!(old, BadList::HeadOld { .. }), "{old}");
    // An answer can be held up on its way.
    assert!(!old.is_alarm());

    shows_an_empty_log(&storage, 1, later(Span::minutes(20)));
    let ahead = why(reads(&client).await);
    assert!(matches!(ahead, BadList::HeadAhead { .. }), "{ahead}");
    assert!(ahead.is_alarm());

    // With a head of now the question is another one: where is entry 3?
    shows_an_empty_log(&storage, 1, NOW);
    let head = place(3).seq;
    assert_eq!(why(reads(&client).await), BadList::LeavesOut { head });
    client.stop().await;
}

fn rest(shown: &Range<usize>, all: usize) -> Rest {
    if shown.end < all {
        Rest::More
    } else {
        Rest::End
    }
}

/// The next question for the log of the team hears these entries, and a head over the whole log that was signed then.
fn shows_the_log(storage: &Storage, anna: &Anna, shown: Range<usize>, signed: Stamp) {
    shows_the_log_under(storage, anna, shown, head_of_the_log(anna, signed));
}

/// What the metadata group signs about the whole log at this moment.
fn head_of_the_log(anna: &Anna, signed: Stamp) -> TeamHead {
    let mut log = anna.log();
    log.take(&[], signed).unwrap();
    let team = log.at(signed);
    TeamHead {
        account: anna.new.account(),
        place: log.place().unwrap(),
        state: team.rows().unwrap().root(),
        times: team.tip().times().unwrap(),
        signed,
    }
}

/// The same entries under this head.
fn shows_the_log_under(storage: &Storage, anna: &Anna, shown: Range<usize>, head: TeamHead) {
    let mut state = storage.state();
    let head = state.group.sign(head);
    let rest = rest(&shown, anna.team.len());
    let rows = &anna.team[shown];
    let answer = TeamLogGetAnswer {
        head,
        rows: Rows::new(rows.len() as u64).unwrap(),
        rest,
    };
    let body: Vec<u8> = rows.iter().flat_map(|row| frame(row).unwrap()).collect();
    state.fate(Verb::TeamLogGet, Fate::says_with(answer, &body));
}

/// The same for the member list of the space.
fn shows_the_list(storage: &Storage, anna: &Anna, shown: Range<usize>, signed: Stamp) {
    let rest = rest(&shown, anna.space.len());
    says_the_list(storage, anna, (shown, rest), head_of_the_list(anna, signed));
}

/// What the metadata group signs about the whole member list at this moment.
fn head_of_the_list(anna: &Anna, signed: Stamp) -> SpaceHead {
    let list = anna.list();
    SpaceHead {
        account: anna.new.account(),
        space: SPACE,
        place: list.place().unwrap(),
        times: list.state().chain().tip().times().unwrap(),
        log: SpaceLog::Never {
            restores: RestoreEpoch::ZERO,
        },
        signed,
    }
}

/// What the server says about the end of the list is its own word, and the head over the whole list is a signed one.
fn says_the_list(
    storage: &Storage,
    anna: &Anna,
    (shown, rest): (Range<usize>, Rest),
    head: SpaceHead,
) {
    let mut state = storage.state();
    let head = state.group.sign(head);
    let rows = &anna.space[shown];
    let answer = SpaceChainGetAnswer {
        head,
        rows: Rows::new(rows.len() as u64).unwrap(),
        rest,
    };
    let body: Vec<u8> = rows.iter().flat_map(|row| frame(row).unwrap()).collect();
    state.fate(Verb::SpaceChainGet, Fate::says_with(answer, &body));
}

/// A program that has just been started reads the whole log.
async fn reads_the_log(client: &Client, anna: &Anna) -> Result<TeamLog, NotRead> {
    let mut log = TeamLog::new(anna.new.account(), TrustedKeys::none());
    let read = read_team(client, &mut log, Reading::Member).await;
    read.map(|()| log)
}

/// Anna's phone has read the log at 300, and her laptop was in it. Then the phone was switched off. Later somebody who has
/// broken into the servers writes the time 100 beside the entry that takes the laptop out. All that the laptop has written
/// since then would count for nobody.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_from_before_the_head_on_the_disk_is_an_alarm() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let mut anna = Anna::new();
    let before = anna.team.len();
    let first = client(&storage, &folder).await;
    shows_the_log(&storage, &anna, 0..before, at(300));
    reads_the_log(&first, &anna).await.unwrap();
    let kept = SeenHead::from(&head_of_the_log(&anna, at(300)));
    first.stop().await;

    let mut honest = anna.clone();
    anna.takes_out_the_laptop(at(100));
    let again = client(&storage, &folder).await;
    shows_the_log(&storage, &anna, 0..anna.team.len(), at(400));
    let refused = reads_the_log(&again, &anna).await.unwrap_err();
    let (stamp, head) = (at(100), at(300));
    let why = BadList::Entry {
        at: anna.team[before].seq,
        why: WhyNot::Team(Refusal::StampedBeforeHead(StampedBeforeHead {
            stamp,
            head,
        })),
    };
    assert!(why.is_alarm());
    let list = List::Team;
    assert_eq!(refused, NotRead::List { list, why });
    // What the phone knew still holds.
    let account = anna.new.account();
    assert_eq!(Remembered::team(&again, account).await, Ok(Some(kept)));

    // An entry of a moment ago. The clock of the server that leads now is a few seconds behind that of the one before.
    honest.takes_out_the_laptop(at(290));
    shows_the_log(&storage, &honest, 0..honest.team.len(), at(400));
    let log = reads_the_log(&again, &honest).await.unwrap();
    assert_eq!(log.place(), honest.log().place());
    again.stop().await;
}

/// The guests of Anna's company read no entries of it and go by the team that the group signs. In this one the stolen laptop is still in. Anna's own phone has
/// the entries, and its head is the same one.
#[tokio::test(flavor = "multi_thread")]
async fn a_head_with_another_team_than_that_of_the_entries_is_an_alarm() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let mut anna = Anna::new();
    let with_the_laptop = head_of_the_log(&anna, at(400)).state;
    anna.takes_out_the_laptop(at(290));
    let head = TeamHead {
        state: with_the_laptop,
        ..head_of_the_log(&anna, at(400))
    };
    let phone = client(&storage, &folder).await;
    let all = 0..anna.team.len();
    shows_the_log_under(&storage, &anna, all.clone(), head);
    let refused = reads_the_log(&phone, &anna).await.unwrap_err();
    let at_entry = head.place.seq;
    let why = BadList::AnotherTeam { at: at_entry };
    assert!(why.is_alarm());
    let list = List::Team;
    assert_eq!(refused, NotRead::List { list, why });
    let account = anna.new.account();
    assert_eq!(Remembered::team(&phone, account).await, Ok(None));

    shows_the_log(&storage, &anna, all, at(400));
    let log = reads_the_log(&phone, &anna).await.unwrap();
    assert_eq!(log.place(), anna.log().place());
    phone.stop().await;
}

/// The phone took the laptop out at 290, and somebody writes 200 beside that entry. All that the laptop has written since 200 would count for nobody.
///
/// He has broken into one server first, and cannot sign for the group. The head that he has is the true one, so a phone that has never read the log finds
/// the false time. Then he holds the keys of the whole group, and signs a head that fits. That one is found by a phone that has read the entry before, also
/// when it was switched off in between.
#[tokio::test(flavor = "multi_thread")]
async fn one_server_changes_no_time_of_an_entry() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let mut honest = Anna::new();
    let laptop_out = honest.team.len();
    honest.takes_out_the_laptop(at(290));
    honest.orders(group(LEADS), at(350));
    let mut told = honest.clone();
    told.team[laptop_out].time = at(200);
    let all = 0..honest.team.len();
    let true_head = head_of_the_log(&honest, at(400));
    let why = BadList::OtherTimes {
        at: true_head.place.seq,
    };
    assert!(why.is_alarm());
    let list = List::Team;
    let refused = NotRead::List { list, why };
    let account = honest.new.account();

    let phone = client(&storage, &folder).await;
    shows_the_log_under(&storage, &told, all.clone(), true_head);
    let read = reads_the_log(&phone, &honest).await;
    assert_eq!(read.map(|_| ()), Err(refused.clone()));
    assert_eq!(Remembered::team(&phone, account).await, Ok(None));

    shows_the_log(&storage, &honest, all.clone(), at(400));
    reads_the_log(&phone, &honest).await.unwrap();
    phone.stop().await;
    let again = client(&storage, &folder).await;
    shows_the_log(&storage, &told, all.clone(), at(500));
    let read = reads_the_log(&again, &honest).await;
    assert_eq!(read.map(|_| ()), Err(refused));
    let kept = Remembered::team(&again, account).await;
    assert_eq!(kept, Ok(Some(SeenHead::from(&true_head))));

    // The true times count as before.
    shows_the_log(&storage, &honest, all, at(500));
    let log = reads_the_log(&again, &honest).await.unwrap();
    assert_eq!(log.place(), honest.log().place());
    again.stop().await;
}

/// The same in the member list of a space. A program makes a group the manager at 290, and that waits for a day. With 200 beside it the day would be over
/// sooner.
#[tokio::test(flavor = "multi_thread")]
async fn one_server_changes_no_time_in_a_member_list() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let mut honest = Anna::new();
    honest.orders(group(LEADS), at(70));
    honest.laptop_makes_the_space(at(100));
    honest.laptop_grants(LEADS, at(290));
    let mut told = honest.clone();
    told.space[1].time = at(200);
    let mut team = honest.log();
    let true_head = head_of_the_list(&honest, at(400));
    let why = BadList::OtherTimes {
        at: true_head.place.seq,
    };
    let list = List::Space(SPACE);
    let refused = NotRead::List { list, why };

    let phone = client(&storage, &folder).await;
    let mut list = MemberList::new(SPACE, &team);
    says_the_list(&storage, &told, (0..2, Rest::End), true_head);
    let read = read_space(&phone, &mut list, &mut team).await;
    assert_eq!(read, Err(refused.clone()));
    assert!(list.place().is_none());
    assert_eq!(Remembered::members(&phone, SPACE).await, Ok(None));

    shows_the_list(&storage, &honest, 0..2, at(400));
    read_space(&phone, &mut list, &mut team).await.unwrap();
    phone.stop().await;
    let again = client(&storage, &folder).await;
    let mut list = MemberList::new(SPACE, &team);
    shows_the_list(&storage, &told, 0..2, at(500));
    let read = read_space(&again, &mut list, &mut team).await;
    assert_eq!(read, Err(refused));
    let kept = Remembered::members(&again, SPACE).await;
    assert_eq!(kept, Ok(Some(SeenHead::from(&true_head))));

    // The true times count as before.
    shows_the_list(&storage, &honest, 0..2, at(500));
    read_space(&again, &mut list, &mut team).await.unwrap();
    assert_eq!(list.place(), honest.list().place());
    again.stop().await;
}

/// The phone that lets a new one in tells it how far the log goes, and not the times. Once the new one has read the log, it knows them too.
#[tokio::test(flavor = "multi_thread")]
async fn a_place_that_was_told_gets_the_times_with_the_first_reading() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let anna = Anna::new();
    let account = anna.new.account();
    let head = head_of_the_log(&anna, at(300));
    let note = DeviceNote {
        team: head.place,
        spaces: Vec::new(),
    };
    let phone = client(&storage, &folder).await;
    Remembered::take_over(&phone, account, &note).await.unwrap();
    shows_the_log_under(&storage, &anna, 0..anna.team.len(), head);
    reads_the_log(&phone, &anna).await.unwrap();
    let kept = Remembered::team(&phone, account).await;
    assert_eq!(kept, Ok(Some(SeenHead::from(&head))));
    phone.stop().await;
}

/// A program on the laptop makes a group the manager of the space, and that waits for a day. With an older time beside the
/// entry the day would be over sooner, before Anna has looked at her phone.
#[tokio::test(flavor = "multi_thread")]
async fn an_order_of_today_is_not_said_to_be_one_of_yesterday() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let mut anna = Anna::new();
    anna.orders(group(LEADS), at(70));
    anna.laptop_makes_the_space(at(100));
    let mut log = anna.log();
    let first = client(&storage, &folder).await;
    shows_the_list(&storage, &anna, 0..1, at(300));
    let mut list = MemberList::new(SPACE, &log);
    read_space(&first, &mut list, &mut log).await.unwrap();
    first.stop().await;

    let mut honest = anna.clone();
    anna.laptop_grants(LEADS, at(200));
    let again = client(&storage, &folder).await;
    shows_the_list(&storage, &anna, 0..2, at(400));
    let mut list = MemberList::new(SPACE, &log);
    let read = read_space(&again, &mut list, &mut log).await;
    let (stamp, head) = (at(200), at(300));
    let early = SpaceRefusal::StampedBeforeHead(StampedBeforeHead { stamp, head });
    let why = BadList::Entry {
        at: anna.space[1].seq,
        why: WhyNot::Space(early),
    };
    assert!(why.is_alarm());
    let which = List::Space(SPACE);
    assert_eq!(read, Err(NotRead::List { list: which, why }));
    assert!(list.place().is_none());

    honest.laptop_grants(LEADS, at(350));
    shows_the_list(&storage, &honest, 0..2, at(400));
    read_space(&again, &mut list, &mut log).await.unwrap();
    assert_eq!(list.place(), honest.list().place());
    again.stop().await;
}

/// The laptop has read the log of the team at 300, and the member list at 700. An order that it makes now comes after both.
/// It is no entry from before the head that the laptop has seen.
#[tokio::test(flavor = "multi_thread")]
async fn an_own_order_comes_after_both_heads() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let mut anna = Anna::new();
    anna.laptop_makes_the_space(at(100));
    let client = client(&storage, &folder).await;
    storage.state().clocks.insert(0, at(700));
    let mut log = anna.log();
    log.take(&[], at(300)).unwrap();
    let mut list = MemberList::new(SPACE, &log);
    shows_the_list(&storage, &anna, 0..1, at(700));
    read_space(&client, &mut list, &mut log).await.unwrap();

    let restores = Arc::new(Restores::new());
    let lists = JustRead::of(&log, &list, restores, &anna.laptop, at(700)).unwrap();
    let order = set_history(&lists, HistoryMode::Forward, &mut drawn(9)).unwrap();
    assert_eq!(order.counts(), Counts::AtOnce);
    client.stop().await;
}

/// A long log comes in parts, and the head of each goes over the whole log. So the entries of the second part are older
/// than the head of the first, and that is no alarm.
#[tokio::test(flavor = "multi_thread")]
async fn the_second_part_of_a_log_is_older_than_the_head_of_the_first() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let mut anna = Anna::new();
    anna.orders(group(LEADS), at(70));
    let all = anna.team.len();
    let client = client(&storage, &folder).await;
    shows_the_log(&storage, &anna, 0..2, at(300));
    shows_the_log(&storage, &anna, 2..all, at(301));
    let log = reads_the_log(&client, &anna).await.unwrap();
    assert_eq!(log.place(), anna.log().place());
    client.stop().await;
}

/// An app that is open reads its lists every few seconds. The file on the disk is written when the list has gone on, and
/// otherwise about once an hour.
#[tokio::test(flavor = "multi_thread")]
async fn the_disk_is_not_written_at_every_look() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let mut anna = Anna::new();
    let account = anna.new.account();
    let client = client(&storage, &folder).await;
    let lies = async |anna: &Anna, signed: Stamp| {
        shows_the_log(&storage, anna, 0..anna.team.len(), signed);
        reads_the_log(&client, anna).await.unwrap();
        let lies = Remembered::team(&client, account).await.unwrap().unwrap();
        assert_eq!(Some(lies.place), anna.log().place());
        lies.signed
    };
    assert_eq!(lies(&anna, at(300)).await, at(300));
    assert_eq!(lies(&anna, at(305)).await, at(300));
    // Somebody writes an entry.
    anna.orders(group(LEADS), at(308));
    assert_eq!(lies(&anna, at(310)).await, at(310));

    let after_an_hour = at(310 + 60 * 60);
    storage.state().clocks.insert(0, after_an_hour);
    assert_eq!(lies(&anna, after_an_hour).await, after_an_hour);
    client.stop().await;
}

/// Which server was asked each time.
fn asked(storage: &Storage, verb: Verb) -> Vec<usize> {
    let state = storage.state();
    let asked = state.asked.iter().filter(|(_, of)| *of == verb);
    asked.map(|(node, _)| *node).collect()
}

/// Three servers, and the disk of one came back from a copy of Friday. The phone has seen today's log. RED when it asks the same server again and
/// again, or takes the list of Friday, in which the stolen laptop still counts.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_with_the_list_of_friday_does_not_stop_the_reading() {
    let storage = Storage::start(3);
    let folder = Room::new("client");
    let mut anna = Anna::new();
    let friday = anna.clone();
    anna.takes_out_the_laptop(at(100));
    let phone = client(&storage, &folder).await;
    shows_the_log(&storage, &anna, 0..anna.team.len(), at(300));
    reads_the_log(&phone, &anna).await.unwrap();

    let before = asked(&storage, Verb::TeamLogGet).len();
    shows_the_log(&storage, &friday, 0..friday.team.len(), at(400));
    shows_the_log(&storage, &anna, 0..anna.team.len(), at(400));
    let log = reads_the_log(&phone, &anna).await.unwrap();
    assert_eq!(log.place(), anna.log().place());
    let asked = asked(&storage, Verb::TeamLogGet).split_off(before);
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_ne!(asked[0], asked[1]);
    phone.stop().await;
}

/// The member list of a space, shown by a server whose rows end before the entry that its own signed head names. The next server has them all. When every
/// one leaves the entry out, it is an alarm.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_leaves_out_an_entry_is_left_for_another_one() {
    let storage = Storage::start(3);
    let folder = Room::new("client");
    let mut anna = Anna::new();
    anna.orders(group(LEADS), at(70));
    anna.laptop_makes_the_space(at(100));
    anna.laptop_grants(LEADS, at(200));
    let phone = client(&storage, &folder).await;
    let signed = head_of_the_list(&anna, at(400));
    let leaves_out = || says_the_list(&storage, &anna, (0..1, Rest::End), signed);
    let mut team = anna.log();
    let mut list = MemberList::new(SPACE, &team);
    (0..3).for_each(|_| leaves_out());
    let read = read_space(&phone, &mut list, &mut team).await;
    let head = anna.space[1].seq;
    let why = BadList::LeavesOut { head };
    assert!(why.is_alarm());
    let which = List::Space(SPACE);
    assert_eq!(read, Err(NotRead::List { list: which, why }));
    assert!(list.place().is_none());
    let mut all = asked(&storage, Verb::SpaceChainGet);
    all.sort_unstable();
    assert_eq!(all, [0, 1, 2], "each server was asked once");

    leaves_out();
    shows_the_list(&storage, &anna, 0..2, at(400));
    read_space(&phone, &mut list, &mut team).await.unwrap();
    assert_eq!(list.place(), anna.list().place());
    let asked = asked(&storage, Verb::SpaceChainGet).split_off(3);
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_ne!(asked[0], asked[1]);
    phone.stop().await;
}

/// The number of the restore that brings the storage back from the copy of Thursday, after it has burned down on Friday.
const THURSDAY: RestoreEpoch = RestoreEpoch::new(1_767_052_800);

/// The two lists of Anna as they are after the restore. `in_the_copy` has both as the copy has them.
struct AfterFriday {
    in_the_copy: Anna,
    /// The entries that the laptop has written into the member list since then.
    written: Vec<SpaceRow>,
}

impl AfterFriday {
    /// On Thursday the log had the group of those who lead. On Friday came another group, and it became a manager of the
    /// space. Both entries burned. Gives also what Anna's devices have read on Friday.
    fn new() -> (AfterFriday, Anna) {
        let mut anna = Anna::new();
        anna.orders(group(LEADS), at(70));
        anna.laptop_makes_the_space(at(100));
        let in_the_copy = anna.clone();
        anna.orders(group(OTHERS), at(150));
        anna.laptop_grants(OTHERS, at(200));
        let after = AfterFriday {
            in_the_copy,
            written: Vec::new(),
        };
        (after, anna)
    }

    fn after(place: Place) -> Place {
        Place {
            restores: THURSDAY,
            ..place
        }
    }

    /// The laptop makes the group of those who lead the manager of the space. The entry names the restore.
    fn laptop_grants(&mut self, now: Stamp) {
        let place = self.in_the_copy.list().place().unwrap();
        let op = SpaceOp::Grant {
            to: GrantTo::Group(LEADS),
            role: GrantRole::Manager,
            cap_bytes: None,
            payer: Payer::Owner,
        };
        let text = EntryText {
            space: SPACE,
            seq: place.seq.next().unwrap(),
            prev: place.hash,
            epoch: THURSDAY,
            signer: self.in_the_copy.laptop.id(),
            team: AfterFriday::after(self.in_the_copy.log().place().unwrap()),
            op,
        };
        self.written.push(self.in_the_copy.laptop_signs(&text, now));
    }

    /// The operator says with the map key how far the two lists go in the copy.
    fn is_announced(&self, storage: &Storage) {
        let anna = &self.in_the_copy;
        let row = |chain, place: Place| RestoreRow::Chain {
            head: Head {
                chain,
                seq: place.seq,
                hash: place.hash,
            },
            before: RestoreEpoch::ZERO,
        };
        let rows = vec![
            row(
                ChainId::team_log(anna.new.account()),
                anna.log().place().unwrap(),
            ),
            row(ChainId::space(SPACE), anna.list().place().unwrap()),
        ];
        storage.announce_rows(&[map_key(0)], THURSDAY.get(), rows);
    }

    /// The next question for the log hears the entries of the copy, and a head that names the restore.
    fn shows_the_log(&self, storage: &Storage, signed: Stamp) {
        let anna = &self.in_the_copy;
        let head = head_of_the_log(anna, signed);
        let mut node = storage.state();
        let head = node.group.sign(TeamHead {
            place: AfterFriday::after(head.place),
            ..head
        });
        let answer = TeamLogGetAnswer {
            head,
            rows: Rows::new(anna.team.len() as u64).unwrap(),
            rest: Rest::End,
        };
        let rows = anna.team.iter();
        let body: Vec<u8> = rows.flat_map(|row| frame(row).unwrap()).collect();
        node.fate(Verb::TeamLogGet, Fate::says_with(answer, &body));
    }

    /// The same for the member list, with what came since then.
    fn shows_the_list(&self, storage: &Storage, signed: Stamp) {
        let anna = &self.in_the_copy;
        let rows: Vec<&SpaceRow> = anna.space.iter().chain(&self.written).collect();
        let last = rows.last().unwrap();
        let hash = |row: &SpaceRow| entry_hash(row.entry.entry.as_bytes());
        // A restore changes no time, so the times go on from the last entry that is still there.
        let times = rows.iter().fold(None, |before, row| {
            Some(list_times(before.as_ref(), row.seq, &hash(row), row.time))
        });
        let mut node = storage.state();
        let head = node.group.sign(SpaceHead {
            account: anna.new.account(),
            space: SPACE,
            place: Place {
                seq: last.seq,
                hash: hash(last),
                restores: THURSDAY,
            },
            times: times.unwrap(),
            log: SpaceLog::Never { restores: THURSDAY },
            signed,
        });
        let answer = SpaceChainGetAnswer {
            head,
            rows: Rows::new(rows.len() as u64).unwrap(),
            rest: Rest::End,
        };
        let rows = rows.into_iter();
        let body: Vec<u8> = rows.flat_map(|row| frame(row).unwrap()).collect();
        node.fate(Verb::SpaceChainGet, Fate::says_with(answer, &body));
    }
}

/// The storage burned down on Friday and came back from the copy of Thursday. Anna's phone has read both lists on Friday. It
/// goes back to what the operator has signed, and reads on from there. RED when the phone says for ever that the servers hide
/// something, or when what was given on Friday still counts.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_restore_every_device_reads_its_lists_again() {
    let folder = Room::new("client");
    let (mut after, friday) = AfterFriday::new();
    let storage = Storage::start_for(1, friday.new.account());
    let phone = client(&storage, &folder).await;
    shows_the_log(&storage, &friday, 0..friday.team.len(), at(300));
    let mut team = reads_the_log(&phone, &friday).await.unwrap();
    let mut list = MemberList::new(SPACE, &team);
    shows_the_list(&storage, &friday, 0..2, at(300));
    read_space(&phone, &mut list, &mut team).await.unwrap();
    let of_friday = list.place().unwrap();

    after.laptop_grants(at(400));
    after.is_announced(&storage);
    // Each head tells the phone of the restore. It reads the record then, and after that the list from its beginning.
    (0..2).for_each(|_| after.shows_the_log(&storage, at(500)));
    (0..2).for_each(|_| after.shows_the_list(&storage, at(500)));
    read_team(&phone, &mut team, Reading::Member).await.unwrap();
    let last = AfterFriday::after(after.in_the_copy.log().place().unwrap());
    assert_eq!(team.place(), Some(last));
    let now = team.at(at(500));
    assert!(now.groups().contains(&LEADS));
    assert!(!now.groups().contains(&OTHERS));

    read_space(&phone, &mut list, &mut team).await.unwrap();
    let last = list.place().unwrap();
    assert_eq!((last.seq, last.restores), (of_friday.seq, THURSDAY));
    assert_ne!(last.hash, of_friday.hash);
    // No passkey has signed the order, so it counts a day later.
    let read = at(400 + 2 * A_DAY);
    team.take(&[], read).unwrap();
    list.take(&[], &team, read).unwrap();
    let records = Arc::clone(list.restores());
    let who = Who::new(&team, &list, records, read).unwrap();
    assert!(manages(&who, LEADS));
    assert!(!manages(&who, OTHERS));
    phone.stop().await;
}

/// The hostile act. Somebody has broken into the servers. On Friday Anna has taken her stolen laptop out, and he shows the
/// lists of Thursday, in which it still gets every new key. He says that the storage was set back, and nobody but him says
/// so. RED when the phone believes him.
#[tokio::test(flavor = "multi_thread")]
async fn a_restore_that_the_operator_has_not_signed_takes_nothing_back() {
    let storage = Storage::start(3);
    let folder = Room::new("client");
    let (after, mut friday) = AfterFriday::new();
    friday.takes_out_the_laptop(at(250));
    let phone = client(&storage, &folder).await;
    shows_the_log(&storage, &friday, 0..friday.team.len(), at(300));
    let mut team = reads_the_log(&phone, &friday).await.unwrap();
    let known = team.place();

    after.shows_the_log(&storage, at(500));
    let read = read_team(&phone, &mut team, Reading::Member).await;
    let why = BadList::NotAnnounced { restores: THURSDAY };
    assert!(why.is_alarm());
    let list = List::Team;
    assert_eq!(read, Err(NotRead::List { list, why }));
    assert_eq!(team.place(), known);
    phone.stop().await;
}

/// The hostile act. The copy of Thursday has the order that makes those who lead managers of the space, and the operator has signed that the list
/// goes that far. Somebody has broken into the servers. He leaves this order out, and signs a head for what is before it. RED when the phone takes that
/// which has read the list on Friday, or a phone that has never read it.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_that_ends_before_the_cut_is_an_alarm_for_a_new_phone_too() {
    let mut in_the_copy = Anna::new();
    let storage = Storage::start_for(1, in_the_copy.new.account());
    in_the_copy.orders(group(LEADS), at(70));
    in_the_copy.laptop_makes_the_space(at(100));
    in_the_copy.laptop_grants(LEADS, at(120));
    let cut = AfterFriday::after(in_the_copy.list().place().unwrap());
    let mut friday = in_the_copy.clone();
    friday.orders(group(OTHERS), at(150));
    friday.laptop_grants(OTHERS, at(200));

    let seen_folder = Room::new("client");
    let seen = client(&storage, &seen_folder).await;
    shows_the_log(&storage, &friday, 0..friday.team.len(), at(300));
    let mut team = reads_the_log(&seen, &friday).await.unwrap();
    let mut list = MemberList::new(SPACE, &team);
    shows_the_list(&storage, &friday, 0..friday.space.len(), at(300));
    read_space(&seen, &mut list, &mut team).await.unwrap();
    let new_folder = Room::new("client");
    let new = client(&storage, &new_folder).await;
    let nothing = TeamLog::new(friday.new.account(), TrustedKeys::none());
    let empty = MemberList::new(SPACE, &nothing);

    let mut shows = AfterFriday {
        in_the_copy,
        written: Vec::new(),
    };
    shows.is_announced(&storage);
    shows.in_the_copy.space.pop();
    let why = BadList::EndsBefore {
        known: cut,
        shown: shows.in_the_copy.space.last().map(|row| row.seq),
    };
    assert!(why.is_alarm());
    for (phone, mut team, mut list) in [(seen, team, list), (new, nothing, empty)] {
        (0..2).for_each(|_| shows.shows_the_log(&storage, at(500)));
        read_team(&phone, &mut team, Reading::Member).await.unwrap();
        // The first answer names the restore. Then the list is asked for three times, because one server can be a moment behind the others.
        (0..4).for_each(|_| shows.shows_the_list(&storage, at(500)));
        let read = read_space(&phone, &mut list, &mut team).await;
        let of = List::Space(SPACE);
        let why = why.clone();
        assert_eq!(read, Err(NotRead::List { list: of, why }));
        phone.stop().await;
    }
}

/// Carol is a guest. She has seen entry 10 of the list, and the storage was set back to a copy that ends before it. Then she is invited again, and the
/// invitation names entry 7 of the list as it is now. RED when her phone goes on with entry 10: a server could show her the list without entry 7.
#[tokio::test(flavor = "multi_thread")]
async fn an_invitation_after_a_restore_names_a_later_place() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let phone = client(&storage, &folder).await;
    let named = |seq, restores| Place {
        restores: RestoreEpoch::new(restores),
        ..place(seq)
    };
    let steps = [
        (named(10, 0), named(10, 0)),
        (named(7, 0), named(10, 0)),
        (named(7, 1), named(7, 1)),
        (named(12, 0), named(7, 1)),
        (named(8, 1), named(8, 1)),
    ];
    for (invited, remembers) in steps {
        let done = Remembered::invited(&phone, SPACE, &invited).await;
        done.unwrap();
        let seen = Remembered::members(&phone, SPACE).await.unwrap();
        assert_eq!(seen.map(|head| head.place), Some(remembers), "{invited:?}");
    }
    phone.stop().await;
}

/// Bob opens an account on Saturday. His computer has read no log yet, so it asks for the newest restore and names it. Nothing of his log was in
/// the copy, and the record says that with no word about him. RED when his first entry names no restore, or when his computer then takes its own
/// log for one that somebody has cut.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_restore_of_the_storage_a_new_account_is_opened_by_a_device() {
    let storage = Storage::start(3);
    let folder = Room::new("client");
    AfterFriday::new().0.is_announced(&storage);
    let computer = client(&storage, &folder).await;
    let newest = match computer.newest_restore().await.unwrap() {
        Found::Here(record) => record.epoch(),
        Found::NotThere => panic!("it was announced"),
    };
    assert_eq!(newest, THURSDAY);

    let who = called("Bob");
    let bob = NewAccount::draw(AccountKind::Personal, &who, at(400), &mut drawn(30)).unwrap();
    let opens = |after| {
        let change = bob.first_change_at(at(400), after, WayForm::ForTests, &mut drawn(31));
        let entries = change.unwrap().entries.as_slice().to_vec();
        let rows = (0..).zip(entries).map(|(seq, entry)| TeamRow {
            seq: ChainSeq::new(seq),
            time: at(400),
            entry,
        });
        rows.collect::<Vec<_>>()
    };
    // The team is the same one as without a restore: no fact about it names one.
    let mut without = TeamLog::new(bob.account(), TrustedKeys::none());
    without.take(&opens(RestoreEpoch::ZERO), at(500)).unwrap();
    let state = without.at(at(500)).rows().unwrap().root();

    let rows = opens(newest);
    let hash = |row: &TeamRow| azlin_teamlog::entry_hash(row.entry.entry.as_bytes());
    let times = rows.iter().fold(None, |before, row| {
        Some(list_times(before.as_ref(), row.seq, &hash(row), row.time))
    });
    let last = rows.last().unwrap();
    let place = Place {
        seq: last.seq,
        hash: hash(last),
        restores: THURSDAY,
    };
    for _ in 0..2 {
        let mut node = storage.state();
        let head = node.group.sign(TeamHead {
            account: bob.account(),
            place,
            state,
            times: times.unwrap(),
            signed: at(500),
        });
        let answer = TeamLogGetAnswer {
            head,
            rows: Rows::new(rows.len() as u64).unwrap(),
            rest: Rest::End,
        };
        let body: Vec<u8> = rows.iter().flat_map(|row| frame(row).unwrap()).collect();
        node.fate(Verb::TeamLogGet, Fate::says_with(answer, &body));
    }
    let mut log = TeamLog::new(bob.account(), TrustedKeys::none());
    let read = read_team(&computer, &mut log, Reading::Member).await;
    read.unwrap();
    assert_eq!(log.place(), Some(place));
    let team = log.at(at(500));
    let device = bob.first_device().id();
    assert!(team.device_is_active_at(&device, at(500)));
    computer.stop().await;
}
