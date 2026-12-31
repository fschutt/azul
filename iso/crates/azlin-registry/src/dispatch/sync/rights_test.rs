//! Who reads the older states and the logs of a space, who writes there, and who does not.
//!
//! Everybody here stands in the two signed lists, and every question goes the way that it goes on a server: first [`may`] says whether he may, then
//! the group looks at the signature and at the lists again. The lists are those of the tests of the member lists. In the place of the real keys of a
//! laptop they have a number, and a record is signed with the real key that belongs to this number ([`KeysOfRecords`]).

use azlin_chain::{Home, Position, Restores};
use azlin_content::pack::{pack_id, pack_name};
use azlin_contract::native::Right;
use azlin_contract::ReadOnlyWhy;
use azlin_regbase::{
    document_verifier, AccountRole, Again, CredentialNonce, LogName, Named, ObjectClass,
    ObjectName, Place, PolicyEpoch, RecordNumber, RecordPlace,
};
use azlin_seams::{ByteCount, Hash48, RestoreEpoch, SigAlg, SignatureVerifier, VerifyError};
use azlin_space_log::Author as EntryAuthor;
use azlin_spaces::{GrantRole, HistoryMode, SpaceRow};
use azlin_sync_node::{
    BeforeFits, BeforeRecord, DeviceAuthor, HoldOn, LogId, Order, ReadLog, RecordAuthor,
    RecordText, SignedRecord, What, WhichLog, LOG_RECORD_V2,
};
use azlin_teamlog::{Op, Which, Wipe};
use azlin_wire::head::Header;
use azlin_wire::ids::HeadNumber;
use azlin_wire::question::Ask;
use azlin_wire::refuse::WhatRevoked;
use azlin_wire::values::{Count, HeadBytes, HeadCount, ReadBytes, RecordCount};
use azlin_wire::verbs as wire;
use azlin_wire::verbs::{LogEntryKind, LogWanted, RecordsOf};

use super::author::{Author, Lists, There, Writers};
use super::bed::{an_entry, in_order, read_again, rising, sent, With};
use super::records::page;
use super::refused::{BadRecord, NoSync, NotHis};
use super::step::Stop;
use super::{
    sweep_sync, GivenOrder, HeadBy, HeadSet, LogAppend, OrderWay, SyncCmd, SyncReply, SyncSwept,
};
use crate::check::{may, About, AccountSays, Asker, Known, May, Reach, Whether, Who};
use crate::dispatch::spaces::bed::{
    account, at, create, device, keys, member, person, revoke, team_of, Bed, Sets, ALICE, BOB,
    CAROL, DAVE, SALES, SPACE,
};
use crate::dispatch::spaces::NoMemory;
use crate::dispatch::team_log::RecentTeams;
use crate::dispatch::tests::support::CHECKS;
use crate::dispatch::{apply, Answer, Checks, Command, Entry, Stopped};
use crate::restore::bed::{after_a_restore, record_for};
use crate::rows::{AccountRow, AccountState, DeviceState, Holds, MemberState};
use crate::store::{Change, PageLimit, RegistryRead};
use crate::sync_rows::{ObjectAt, ObjectFact, ObjectSeen, SyncFact, SyncPart, SyncRowKey};
use crate::testkit::{signing_key, Fixture, SeededEntropy, FIRST_KEY};

/// The conversation in the space.
const CHAT: LogName = LogName::from_bytes([0x61; 16]);

/// A day, in seconds.
const A_DAY: u64 = 24 * 3_600;

/// Checks the entries of the two lists as the tests of the member lists do, and the records with real keys: the laptop that stands in the list with
/// the key `[2; ..]` signs with `signing_key(2)`.
struct KeysOfRecords;

impl SignatureVerifier for KeysOfRecords {
    fn verify(
        &self,
        alg: SigAlg,
        public_key: &[u8],
        preimage: &[u8],
        sig: &[u8],
    ) -> Result<(), VerifyError> {
        if Sets.verify(alg, public_key, preimage, sig).is_ok() {
            return Ok(());
        }
        let number = *public_key.first().ok_or(VerifyError::BadKey)?;
        let key = signing_key(number);
        document_verifier().verify(alg, key.public().keys(), preimage, sig)
    }
}

/// The questions that show an older state of the space, its logs, or what became of a file, each with the right that its message names.
fn questions() -> Vec<(&'static str, Right, About)> {
    let space = SPACE;
    let records = |of| {
        let most = RecordCount::new(10).expect("a small number");
        let from = RecordNumber::FIRST;
        let what = LogWanted::Records { of, from, most };
        wire::LogGet { space, what }.right()
    };
    let ends = wire::LogGet {
        space,
        what: LogWanted::Ends,
    };
    let heads = wire::HeadList {
        space,
        from: HeadNumber::FIRST,
        most: HeadCount::new(10).expect("a small number"),
    };
    let head = wire::HeadGet {
        space,
        newest: wire::Newest::Never,
    };
    let hidden = wire::ObjectList {
        space,
        class: ObjectClass::Pack,
        which: wire::WhichObjects::Hidden,
        after: wire::After::Start,
        most: Count::new(10).expect("a small number"),
    };
    let bytes = wire::ObjectGet {
        space,
        object: wire::Wanted::Pack {
            id: pack_id(&letters().hash),
        },
        from: ReadBytes::new(0).expect("the beginning"),
        much: wire::HowMuch::ToTheEnd,
    };
    let lock = wire::LockGet {
        space,
        of: wire::HeldThing::Space,
    };
    let of = About::Space(space);
    let log = About::Log(space, CHAT);
    vec![
        ("the newest state", head.right(), of.clone()),
        ("the older states", heads.right(), of.clone()),
        ("what was deleted", hidden.right(), of.clone()),
        ("the bytes of a pack", bytes.right(), of.clone()),
        ("what is locked", lock.right(), of.clone()),
        (
            "a log",
            records(RecordsOf::Named { log: CHAT }),
            log.clone(),
        ),
        (
            "the comments",
            records(RecordsOf::Comments { log: CHAT }),
            log,
        ),
        (
            "the orders",
            records(RecordsOf::Orders),
            About::Orders(space),
        ),
        ("how far the logs go", ends.right(), of),
    ]
}

/// The storage comes back out of a copy on this day.
const FRIDAY: u64 = 1_900_000_000;

/// The memory of the servers that begin with the copy.
static FRIDAYS: RecentTeams = RecentTeams::new(100);
static SATURDAYS: RecentTeams = RecentTeams::new(100);
static FRIDAYS_TOO: RecentTeams = RecentTeams::new(100);
static MONDAYS: RecentTeams = RecentTeams::new(100);

/// A company with one space, and its people.
struct House {
    bed: Bed,
    index: u64,
}

impl House {
    /// Alice manages the space, Bob writes there, Carol reads it as one of the group, and Dave is in the team and not in the space.
    fn new() -> House {
        let mut house = House::without_a_space();
        house.makes_the_space();
        house
    }

    fn makes_the_space(&mut self) {
        let first = self.bed.key_for(&person(ALICE), 1);
        self.bed.does(ALICE, create(HistoryMode::Full), vec![first]);
        self.bed.lets_in(person(BOB), GrantRole::Editor);
        self.bed.lets_in(team_of(SALES), GrantRole::Viewer);
    }

    fn without_a_space() -> House {
        let mut bed = Bed::before();
        bed.puts(BOB, SALES, false);
        bed.gives_a_group_its_key(SALES, 2);
        let fx = Fixture::new();
        let mut rows = Vec::new();
        for n in [ALICE, BOB, CAROL, DAVE] {
            let role = if n == ALICE {
                AccountRole::Owner
            } else {
                AccountRole::Member
            };
            let active = MemberState::Active;
            rows.push(Change::PutMember(fx.member_row(
                account(),
                member(n),
                role,
                active,
            )));
            let active = DeviceState::Active;
            rows.push(Change::PutDevice(fx.device_row(
                account(),
                member(n),
                device(n),
                active,
            )));
        }
        bed.reg.seed(&rows);
        House { bed, index: 1_000 }
    }

    /// The storage burnt down, and comes back out of what this one has now.
    fn comes_back(&self, now: u64, teams: &'static RecentTeams) -> (House, RestoreEpoch) {
        let (bed, restore) = after_a_restore(&self.bed, now, teams);
        (House { bed, index: 2_000 }, restore)
    }

    /// Bob's laptop writes "hello".
    fn writes(&mut self) -> RecordPlace {
        let message = self.message(BOB);
        match self.gives(message) {
            Ok(SyncReply::Appended(appended)) => appended.place,
            other => panic!("no place for a message: {other:?}"),
        }
    }

    /// Alice sets a hold on the space, and it stands in the log of orders.
    fn holds(&mut self) {
        let order = Order::Hold {
            on: HoldOn::Space,
            why: b"the lawsuit of Mueller".to_vec(),
        };
        let held = self.gives(self.order(ALICE, OrderWay::Hold, order));
        assert!(matches!(held, Ok(SyncReply::Ordered(_))), "{held:?}");
    }

    /// A phone reads on in this log, with the signed records of these restores. It works out every place itself.
    fn reads(&self, log: WhichLog, phone: &mut ReadLog, restores: &[RestoreEpoch]) {
        let mut known = Restores::new();
        for number in restores {
            let record = record_for(&self.bed.reg, SPACE, *number);
            known.add(record).expect("a restore after the last one");
        }
        let from = phone.ask_from().expect("a log that goes on");
        let rows = page(&self.bed.reg, &account(), SPACE, log, from, PageLimit::MAX);
        for row in rows.expect("a registry that answers") {
            let record = wire::Record::decode(&row.record).expect("a record");
            let read = phone.take(row.place.number, &read_again(&record), &known);
            let read = read.expect("the next record");
            assert_eq!((read.place, read.before), (row.place, BeforeFits::Same));
        }
    }

    /// The credential that the laptop of `n` gets now.
    fn credential(&self, n: u8) -> Known {
        Known {
            who: Who {
                account: account(),
                member: member(n),
                device: Some(device(n)),
            },
            nonce: CredentialNonce::from_bytes([n; 16]),
            signed_with: FIRST_KEY,
            rules: PolicyEpoch::new(1),
            place: self.bed.team_place(),
            reach: Reach::AllOfThePerson,
            since: at(self.bed.now),
            until: at(self.bed.now + 3_600),
            signed_in: None,
        }
    }

    fn hears(&self, asker: Asker, right: Right, about: &About) -> May {
        let whether = Whether {
            asker,
            right,
            about: about.clone(),
        };
        let may = may(&self.bed.reg, self.bed.teams, &whether, at(self.bed.now));
        may.expect("a registry that answers")
    }

    /// What the holder of this credential hears to each of the [`questions`].
    fn answers(&self, known: &Known) -> Vec<(&'static str, May)> {
        let one = |(what, right, about): (_, _, About)| {
            let asker = Asker::Known(Box::new(known.clone()));
            (what, self.hears(asker, right, &about))
        };
        questions().into_iter().map(one).collect()
    }

    // ---- what a laptop signs ----

    fn end_of(&self, log: WhichLog) -> BeforeRecord {
        let key = SyncRowKey::Of(SPACE, SyncPart::LogEnd(log));
        let row = self.bed.reg.sync_row(&account(), &key);
        match row.expect("a registry that answers").map(|row| row.fact) {
            Some(SyncFact::LogEnd(_, row)) => BeforeRecord::At { place: row.end },
            Some(other) => panic!("another row: {other:?}"),
            None => BeforeRecord::First,
        }
    }

    /// What the laptop of `n` writes now. It has read both lists to their ends.
    fn text(&self, n: u8, log: WhichLog, what: What) -> RecordText {
        let places = self.bed.places();
        RecordText {
            space: SPACE,
            log,
            author: RecordAuthor::Device(DeviceAuthor {
                home: Home::Here,
                member: member(n),
                device: device(n),
                signer: keys(n).signer_id(),
                position: Position {
                    space_chain: places.space.expect("a space"),
                    team_log: places.team.expect("a team"),
                },
                key_epoch: self.bed.list().key_epoch().expect("a first key"),
            }),
            before: self.end_of(log),
            what,
        }
    }

    fn append(&self, record: wire::Record) -> SyncCmd {
        SyncCmd::LogAppend(LogAppend {
            account: account(),
            ask: wire::LogAppend {
                space: SPACE,
                log: CHAT,
                kind: LogEntryKind::Message,
            },
            record,
            pack: None,
        })
    }

    fn message(&self, n: u8) -> SyncCmd {
        self.append(signed(n, self.text(n, NAMED, hello())))
    }

    fn order(&self, n: u8, way: OrderWay, order: Order) -> SyncCmd {
        SyncCmd::Order(GivenOrder {
            account: account(),
            space: SPACE,
            way,
            record: signed(n, self.text(n, WhichLog::Orders, What::Order(order))),
        })
    }

    fn deletes(&self, n: u8) -> SyncCmd {
        let names = in_order(&[letters()]);
        self.order(n, OrderWay::Delete, Order::Delete { names })
    }

    fn brings_back(&self, n: u8) -> SyncCmd {
        let names = in_order(&[letters()]);
        self.order(n, OrderWay::Back, Order::Back { names })
    }

    /// The object is there from now on.
    fn has(&mut self, named: &Named) {
        let at_it = ObjectAt {
            account: account(),
            space: SPACE,
            name: named.name.clone(),
        };
        let fact = ObjectFact {
            hash: named.hash,
            length: ByteCount::new(11),
            created: at(self.bed.now),
            seen: ObjectSeen::There,
        };
        self.bed.reg.put_object(at_it, fact);
    }

    /// Bob's laptop has written the entry with this number, and puts the head there.
    fn a_head(&mut self, number: u64, needs: &[Named], freed: &[Named]) -> SyncCmd {
        let key = SyncRowKey::Of(SPACE, SyncPart::Now);
        let row = self.bed.reg.sync_row(&account(), &key);
        let newest = match row.expect("a registry that answers").map(|row| row.fact) {
            Some(SyncFact::Now(_, sync)) => sync.heads.map(|kept| kept.newest),
            Some(other) => panic!("another row: {other:?}"),
            None => None,
        };
        let (entry, object) = an_entry(number, number, newest);
        self.has(&object);
        let mut all = needs.to_vec();
        all.push(object);
        SyncCmd::HeadSet(HeadSet {
            account: account(),
            by: HeadBy {
                account: account(),
                member: member(BOB),
                device: device(BOB),
            },
            ask: wire::HeadSet {
                space: SPACE,
                expected: newest.map_or(wire::Expected::Never, |at| wire::Expected::Head {
                    number: at.number,
                    hash: at.hash,
                }),
                key_epoch: self.bed.list().key_epoch().expect("a first key"),
            },
            new: wire::NewHead {
                entry: HeadBytes::new(entry.to_head_value()).expect("a short value"),
                needs: rising(&all),
                freed: rising(freed),
            },
        })
    }

    /// The row of the account is like this from now on.
    fn account_is(&mut self, change: impl FnOnce(AccountRow) -> AccountRow) {
        let row = self.bed.reg.account(&account());
        let row = row.expect("a registry that answers").expect("an account");
        self.bed.reg.seed(&[Change::PutAccount(change(row))]);
    }

    /// The order goes through the whole dispatcher, and its rows are written.
    fn answer(&mut self, cmd: SyncCmd) -> Answer {
        self.index += 1;
        let checks = Checks {
            signatures: &KeysOfRecords,
            teams: self.bed.teams,
            spaces: &NoMemory,
            ..CHECKS
        };
        let entry = Entry {
            ctx: Fixture::new().ctx(self.index, self.bed.now),
            checks: &checks,
        };
        let applied = apply(&self.bed.reg, &entry, &Command::Sync(cmd));
        let applied = applied.expect("a registry that answers");
        if applied.reply.refusal().is_some() {
            assert!(
                applied.changes.is_empty(),
                "refused, and it wrote something"
            );
        }
        self.bed.commits(&applied.changes);
        applied.reply
    }

    fn gives(&mut self, cmd: SyncCmd) -> Result<SyncReply, NoSync> {
        match self.answer(cmd) {
            Answer::Sync(SyncReply::No(why)) => Err(why),
            Answer::Sync(done) => Ok(done),
            other => panic!("no answer about files: {other:?}"),
        }
    }
}

const NAMED: WhichLog = WhichLog::Named { log: CHAT };

/// A pack with the letters. In most of these tests nobody has sent it yet: a right is looked up before the pack is.
fn letters() -> Named {
    let hash = pack_name(b"the letters");
    let name = ObjectName::Pack { id: pack_id(&hash) };
    Named { name, hash }
}

fn hello() -> What {
    What::Message {
        sealed: b"hello".to_vec(),
    }
}

/// The record with the signature of the laptop of `by`, whoever the text says that it is.
fn signed(by: u8, text: RecordText) -> wire::Record {
    let bytes = text.to_bytes().expect("a short text");
    let mut random = SeededEntropy::new(7);
    let set = signing_key(by).sign(&LOG_RECORD_V2, &bytes, &mut random);
    let set = set.expect("a signature").as_bytes().to_vec();
    sent(&SignedRecord::read(&bytes, set, Vec::new()).expect("a record"))
}

fn author(text: &mut RecordText) -> &mut DeviceAuthor {
    match &mut text.author {
        RecordAuthor::Device(author) => author,
        RecordAuthor::Group | RecordAuthor::Visitor { .. } => panic!("no laptop"),
    }
}

const fn not_his<T>(why: NotHis) -> Result<T, NoSync> {
    Err(NoSync::NotHis(why))
}

#[test]
fn whoever_is_not_in_the_space_reads_no_older_state_and_no_log() {
    let house = House::new();
    for (what, may) in house.answers(&house.credential(ALICE)) {
        assert!(matches!(may, May::Yes(_)), "{what}: a manager reads all");
    }
    for (what, may) in house.answers(&house.credential(DAVE)) {
        assert_eq!(may, May::Never, "{what}: he learns that there is a space");
    }
    for (what, right, about) in questions() {
        let may = house.hears(Asker::Stranger, right, &about);
        assert_eq!(
            may,
            May::Smaller,
            "{what}: for somebody without a credential"
        );
    }
}

/// Bob writes into the space, Carol reads it. The orders say who deleted what, so they are for the managers.
#[test]
fn a_role_reads_no_more_than_it_is_for() {
    let house = House::new();
    let refused = |n| {
        let mut refused = Vec::new();
        for (what, may) in house.answers(&house.credential(n)) {
            match may {
                May::Yes(_) => {}
                May::Smaller => refused.push(what),
                other => panic!("{what}: {other}"),
            }
        }
        refused
    };
    assert_eq!(refused(BOB), ["the orders"]);
    // whoever cannot write asks for a log by its name, and not as a visitor of a link
    assert_eq!(refused(CAROL), ["the comments", "the orders"]);
}

/// Each of the three got a credential before, and it is good for another hour. It opens the space no more from the first second on.
#[test]
fn whoever_was_taken_out_reads_no_older_state_and_no_log() {
    let mut house = House::new();
    let (bob, carol) = (house.credential(BOB), house.credential(CAROL));
    let reads = |house: &House, known: &Known| {
        let answers = house.answers(known);
        let yes = answers.iter().filter(|(_, may)| matches!(may, May::Yes(_)));
        yes.count()
    };
    assert_eq!((reads(&house, &bob), reads(&house, &carol)), (8, 7));

    // out of the space
    house.bed.does(ALICE, revoke(person(BOB)), Vec::new());
    for (what, may) in house.answers(&bob) {
        assert_eq!(may, May::Ended, "{what}");
    }
    // out of the group that is in the space
    house.bed.puts(CAROL, SALES, false);
    for (what, may) in house.answers(&carol) {
        assert_eq!(may, May::Ended, "{what}");
    }
    // out of the company
    house.bed.leaves(CAROL);
    for (what, may) in house.answers(&carol) {
        assert_eq!(may, May::Revoked(WhatRevoked::Member), "{what}");
    }
}

/// He signed all of it while he could still write, and sends it later. What he may do now counts.
#[test]
fn whoever_was_taken_out_writes_no_more() {
    let mut house = House::new();
    house.gives(house.message(BOB)).expect("he writes here");
    let kept = [
        house.message(BOB),
        house.deletes(BOB),
        house.brings_back(BOB),
    ];

    house.bed.does(ALICE, revoke(person(BOB)), Vec::new());
    for cmd in kept.clone() {
        assert_eq!(house.gives(cmd), not_his(NotHis::Role));
    }
    // with a signature of today it is the same
    assert_eq!(house.gives(house.message(BOB)), not_his(NotHis::Role));

    house.bed.leaves(BOB);
    for cmd in kept {
        assert_eq!(house.gives(cmd), not_his(NotHis::Stranger));
    }
}

#[test]
fn whoever_reads_writes_no_message_and_deletes_no_file() {
    let mut house = House::new();
    for n in [CAROL, DAVE] {
        let all = [
            house.message(n),
            house.deletes(n),
            house.brings_back(n),
            house.order(n, OrderWay::Lock, Order::Stop { order: NOWHERE }),
        ];
        for cmd in all {
            assert_eq!(house.gives(cmd), not_his(NotHis::Role), "{n}");
        }
    }
}

/// A place in a log that has no record.
const NOWHERE: RecordPlace = RecordPlace {
    number: RecordNumber::FIRST,
    running: Hash48::from_bytes([5; 48]),
};

/// Dave writes a message and an order, and says that Alice wrote them.
#[test]
fn a_record_counts_only_with_the_signature_of_the_device_that_it_names() {
    let mut house = House::new();
    let forged = house.append(signed(DAVE, house.text(ALICE, NAMED, hello())));
    assert_eq!(house.gives(forged), not_his(NotHis::Signature));

    // The signature is right, and the text says the name of Alice beside his own laptop.
    let mut text = house.text(DAVE, NAMED, hello());
    author(&mut text).member = member(ALICE);
    let forged = house.append(signed(DAVE, text));
    assert_eq!(house.gives(forged), not_his(NotHis::Stranger));

    // The laptop of Alice, with the name of his own key.
    let mut text = house.text(ALICE, NAMED, hello());
    author(&mut text).signer = keys(DAVE).signer_id();
    let forged = house.append(signed(DAVE, text));
    assert_eq!(house.gives(forged), not_his(NotHis::Signature));

    // One changed bit in a record of Alice.
    let mut text = house.text(ALICE, NAMED, hello());
    let good = signed(ALICE, text.clone());
    text.what = What::Message {
        sealed: b"jello".to_vec(),
    };
    let other = wire::Record {
        signatures: good.signatures.clone(),
        ..signed(ALICE, text)
    };
    assert_eq!(house.gives(house.append(other)), not_his(NotHis::Signature));
    let done = house.gives(house.append(good));
    let Ok(SyncReply::Appended(appended)) = done else {
        panic!("her own record: {done:?}");
    };
    assert_eq!(appended.again, Again::Now);
}

/// Alice signed a message for one log, and Bob sends it to another one.
#[test]
fn a_record_belongs_into_the_log_that_it_names() {
    let mut house = House::new();
    let other = WhichLog::Named {
        log: LogName::from_bytes([0x62; 16]),
    };
    let moved = house.append(signed(ALICE, house.text(ALICE, other, hello())));
    let refused = Err(NoSync::Record(BadRecord::OtherLog));
    assert_eq!(house.gives(moved), refused);
}

/// Somebody could name an entry that nobody has written, and later one could not say what the author had read.
#[test]
fn a_record_names_entries_that_are_in_the_two_lists() {
    let mut house = House::new();
    let now = house.bed.places();
    let wrong = |place: Place| Place {
        hash: Hash48::from_bytes([9; 48]),
        ..place
    };
    let mut in_the_team = house.text(BOB, NAMED, hello());
    let place = &mut author(&mut in_the_team).position.team_log;
    *place = wrong(*place);
    let mut in_the_space = house.text(BOB, NAMED, hello());
    let place = &mut author(&mut in_the_space).position.space_chain;
    *place = wrong(*place);
    for text in [in_the_team, in_the_space] {
        let cmd = house.append(signed(BOB, text));
        assert_eq!(house.gives(cmd), Err(NoSync::OldPlaces(now)));
    }

    // An older place of the lists is no fault: his laptop was away for a day.
    let message = house.message(BOB);
    house.bed.puts(CAROL, SALES, false);
    house.bed.now += A_DAY;
    assert!(house.gives(message).is_ok());
}

// ---- an order whose author is out when its time comes ----

/// The two lists, and somebody's finger on a key that no list of these tests has.
struct WithAFinger<'a>(&'a dyn Writers);

impl Writers for WithAFinger<'_> {
    fn author(&self, space: &SpaceRow, record: &SignedRecord) -> Result<Author, Stop> {
        let signatures = record.signatures().to_vec();
        let plain = SignedRecord::read(record.text_bytes(), signatures, Vec::new());
        match self.0.author(space, &plain.expect("the same record"))? {
            Author::Person { may, office, .. } => Ok(Author::Person {
                may,
                office,
                there: There::Yes,
            }),
            other @ (Author::App { .. } | Author::Visitor) => Ok(other),
        }
    }

    fn still(&self, _: &SpaceRow, _: &SignedRecord) -> Result<Option<Author>, Stop> {
        panic!("only the regular work asks this, and it goes through the lists")
    }

    fn mover(&self, space: &SpaceRow, by: &HeadBy) -> Result<EntryAuthor, Stop> {
        self.0.mover(space, by)
    }
}

impl House {
    fn entry<'a>(&self, checks: &'a Checks<'a>) -> Entry<'a> {
        Entry {
            ctx: Fixture::new().ctx(self.index, self.bed.now),
            checks,
        }
    }

    /// Dave orders to erase the letters, with his finger on a key.
    fn dave_erases_the_letters(&mut self) {
        let names = vec![letters()];
        let text = self.text(DAVE, WhichLog::Orders, What::Order(Order::Erase { names }));
        let finger = super::bed::signed(text.clone(), &[DAVE; 64], With::Finger);
        let order = SyncCmd::Order(GivenOrder {
            account: account(),
            space: SPACE,
            way: OrderWay::Lock,
            record: wire::Record {
                passkeys: finger.passkeys,
                ..signed(DAVE, text)
            },
        });
        self.index += 1;
        let checks = Checks {
            signatures: &KeysOfRecords,
            teams: self.bed.teams,
            spaces: &NoMemory,
            ..CHECKS
        };
        let entry = self.entry(&checks);
        let lists = Lists::new(&self.bed.reg, &entry);
        let done = order.apply_with(&self.bed.reg, &entry, &WithAFinger(&lists));
        let done = done.expect("a registry that answers");
        let ordered = matches!(done.reply, SyncReply::Ordered(_));
        assert!(ordered, "{:?}", done.reply);
        self.bed.commits(&done.changes);
    }

    /// The regular work about files, as every server of the group does it.
    fn works(&mut self) -> SyncSwept {
        self.index += 1;
        let checks = Checks {
            signatures: &KeysOfRecords,
            teams: self.bed.teams,
            spaces: &NoMemory,
            ..CHECKS
        };
        let entry = self.entry(&checks);
        let done = sweep_sync(&self.bed.reg, &entry, PageLimit::MAX);
        let done = done.expect("a registry that answers");
        self.bed.commits(&done.changes);
        done.reply
    }

    fn letters(&self) -> Option<ObjectSeen> {
        let at = ObjectAt {
            account: account(),
            space: SPACE,
            name: letters().name,
        };
        let there = self.bed.reg.object(&at).expect("a registry that answers");
        there.map(|fact| fact.seen)
    }
}

/// Dave manages the space, and orders on Friday that the letters are erased. On Sunday, one second before the order counts, Alice does something about him.
/// The regular work asks the signed lists of that moment. RED when the letters go although he could not give this order any more, or when they stay
/// although he still can.
#[test]
fn an_order_to_erase_needs_its_author_until_the_end() {
    let out = Op::DeviceRemove {
        which: Which::One {
            device: device(DAVE),
        },
        wipe: Wipe::Keep,
    };
    type Does = Box<dyn Fn(&mut House)>;
    let all: Vec<(&str, Does, bool)> = vec![
        ("he is a manager as before", Box::new(|_| {}), true),
        (
            "out of the space",
            Box::new(|house| house.bed.does(ALICE, revoke(person(DAVE)), Vec::new())),
            false,
        ),
        (
            "he only reads",
            Box::new(|house| house.bed.lets_in(person(DAVE), GrantRole::Viewer)),
            false,
        ),
        (
            "out of the company",
            Box::new(|house| house.bed.leaves(DAVE)),
            false,
        ),
        (
            "his laptop is out",
            Box::new(move |house| house.bed.team_adds(ALICE, &[], out.clone())),
            false,
        ),
    ];
    for (what, happens, goes) in all {
        let mut house = House::new();
        house.bed.makes_a_manager(DAVE);
        house.has(&letters());
        house.dave_erases_the_letters();
        let hidden = house.letters();
        assert!(matches!(hidden, Some(ObjectSeen::Hidden { .. })), "{what}");

        let ends = house.bed.now + 2 * A_DAY;
        house.bed.now = ends - 1;
        assert_eq!(house.works(), SyncSwept::default(), "{what}: too early");
        happens(&mut house);
        house.bed.now = ends;
        let swept = house.works();
        let right = SyncSwept {
            orders: u32::from(goes),
            without_effect: u32::from(!goes),
            ..SyncSwept::default()
        };
        assert_eq!(swept, right, "{what}");
        let left = if goes { None } else { Some(ObjectSeen::There) };
        assert_eq!(house.letters(), left, "{what}");
    }
}

// ---- after a restore ----

/// The copy is of Thursday. It comes back on Friday, the new server breaks too, and the same copy comes back on Saturday. The copy knows of neither
/// day, so without the number of the restore all three histories would have a message 3 of their own.
#[test]
fn the_same_copy_brought_back_twice_gives_no_number_twice() {
    let mut thursday = House::new();
    thursday.writes();
    thursday.writes();
    let (mut friday, first) = thursday.comes_back(FRIDAY, &FRIDAYS);
    let (mut saturday, second) = thursday.comes_back(FRIDAY + A_DAY, &SATURDAYS);
    let lost = thursday.writes();
    let numbers = [lost, friday.writes(), saturday.writes()].map(|place| place.number);
    assert_eq!(numbers.map(RecordNumber::place), [3, 3, 3]);
    let restores = numbers.map(RecordNumber::restore);
    assert_eq!(restores, [RestoreEpoch::ZERO, first, second]);
    assert!(numbers.is_sorted_by(|one, next| one < next), "{numbers:?}");
    assert_eq!(friday.writes().number.get(), numbers[1].get() + 1);

    // Carol's laptop had read the lost message. What it writes behind that one does not fit into this log.
    let mut text = saturday.text(BOB, NAMED, hello());
    text.before = BeforeRecord::At { place: lost };
    let behind_the_lost = saturday.append(signed(BOB, text));
    let refused = Err(NoSync::Record(BadRecord::NoSuchPlace));
    assert_eq!(saturday.gives(behind_the_lost), refused);
}

/// The space is made after the first restore, so the copy of that one does not have it. Its logs still begin with the number of this restore.
/// Without that the first messages would look as if they were from the time before, and after the next restore a phone would ask in vain for a
/// record that says what became of the space then.
#[test]
fn a_space_made_after_a_restore_goes_on_after_the_next_one() {
    let (mut friday, first) = House::without_a_space().comes_back(FRIDAY, &FRIDAYS_TOO);
    friday.makes_the_space();
    let logs = [NAMED, WhichLog::Orders];
    let new_phones = || logs.map(|log| ReadLog::new(LogId { space: SPACE, log }));
    let mut old_phones = new_phones();
    let one = friday.writes().number;
    friday.holds();
    let two = friday.writes().number;
    friday.holds();
    for (log, phone) in logs.into_iter().zip(&mut old_phones) {
        friday.reads(log, phone, &[first]);
    }

    let (mut monday, second) = friday.comes_back(FRIDAY + 3 * A_DAY, &MONDAYS);
    let three = monday.writes().number;
    monday.holds();
    let right = [(first, 1), (first, 2), (second, 3)];
    let numbers = [one, two, three].map(|number| (number.restore(), number.place()));
    assert_eq!(numbers, right);
    let both = [first, second];
    for (log, phone) in logs.into_iter().zip(&mut old_phones) {
        monday.reads(log, phone, &both);
        let end = phone.end().expect("three records").number;
        assert_eq!(end, three, "a phone that was there before, {log:?}");
    }
    for (log, phone) in logs.into_iter().zip(&mut new_phones()) {
        monday.reads(log, phone, &both);
        let end = phone.end().expect("three records").number;
        assert_eq!(end, three, "a new phone, {log:?}");
    }
}

/// Nobody has paid for weeks. The files can be read and brought back, and Bob can delete some to make room: his laptop writes an entry without the
/// letters, sets the head to it, and orders to delete the pack. RED when the head is refused, because then nobody can ever make room. A message is
/// refused, and once the account is being deleted, a head is too.
#[test]
fn whoever_has_not_paid_still_gets_his_files_back() {
    let mut house = House::new();
    house.has(&letters());
    let head = house.a_head(1, &[letters()], &[]);
    let head = house.gives(head);
    assert!(matches!(head, Ok(SyncReply::Head(_))), "{head:?}");
    let unpaid = Holds::empty().with(ReadOnlyWhy::Unpaid);
    let unpaid = unpaid.expect("a reason that a row can have");
    house.account_is(|row| AccountRow {
        holds: unpaid,
        ..row
    });

    for (what, may) in house.answers(&house.credential(ALICE)) {
        assert!(matches!(may, May::Yes(_)), "{what}");
    }
    let back = house.gives(house.brings_back(BOB));
    assert!(matches!(back, Ok(SyncReply::Ordered(_))), "{back:?}");

    let head = house.a_head(2, &[], &[letters()]);
    let head = house.gives(head);
    assert!(matches!(head, Ok(SyncReply::Head(_))), "{head:?}");
    let deleted = house.gives(house.deletes(BOB));
    assert!(matches!(deleted, Ok(SyncReply::Ordered(_))), "{deleted:?}");
    let letters_now = house.letters();
    let hidden = matches!(letters_now, Some(ObjectSeen::Hidden { .. }));
    assert!(hidden, "{letters_now:?}");

    let says = |why| Answer::Stopped(Stopped::Account(AccountSays::ReadOnly(why)));
    let message = house.message(BOB);
    assert_eq!(house.answer(message.clone()), says(ReadOnlyWhy::Unpaid));
    // The account lets the word through that a pack has the records now, and only its own checks look at it: this one is a message.
    let SyncCmd::LogAppend(mut tidy) = message else {
        panic!("a message is a record for a log");
    };
    tidy.ask.kind = LogEntryKind::TidyUp;
    let tidy = house.answer(SyncCmd::LogAppend(tidy));
    assert!(matches!(tidy, Answer::Sync(SyncReply::No(_))), "{tidy:?}");

    house.account_is(|row| AccountRow {
        state: AccountState::Deleting,
        ..row
    });
    let head = house.a_head(3, &[], &[]);
    assert_eq!(house.answer(head), says(ReadOnlyWhy::Closing));
}
