//! What the tests about files and logs stand on: a registry with one space, and people whose rights a test can name.
//!
//! There are no signed lists here. Who somebody is says [`People`], so a test about a lock does not need a team first. The tests in `rights_test`
//! go through the real lists.

use azlin_chain::{ChainId, Head, Home, Position};
use azlin_content::pack::{pack_id, pack_name};
use azlin_regbase::{
    AccountKind, Again, DeviceId, LeaderTime, LogName, MemberId, Named, ObjectName,
    PasskeyDocument, PasskeyId, PasskeyProof, PasskeySignature, Place, RecordNumber, RecordPlace,
    RepositoryName, SignerId, SpaceId,
};
use azlin_seams::{ByteCount, ChainSeq, Epoch, Hash48, RestoreEpoch, Span};
use azlin_space_log::{
    Author as EntryAuthor, EntryName, EntryNumber, EntryRef, Home as EntryHome, LogPoint, Replaced,
};
use azlin_spaces::{
    role_caps, Caps, HistoryDays, HistoryMode, LockRule, SpaceKind, SpaceRole, SpaceRow,
};
use azlin_sync_node::{
    BeforeRecord, DeviceAuthor, LoggedRecord, Order, RecordAuthor, RecordText, SignedRecord,
    TidyUp, What, WhichLog,
};
use azlin_wire::values::{HeadBytes, List, RecordBytes, Signatures};
use azlin_wire::verbs as wire;
use azlin_wire::verbs::{Deleted, LogEntryKind, Ordered, Returned};

use super::author::{Author, Office, There, Writers};
use super::due::sweep_with;
use super::read;
use super::records::bytes_of;
use super::refused::{NoSync, NotHis};
use super::step::Stop;
use super::{
    Appended, GivenOrder, HeadBy, HeadDone, HeadSet, LogAppend, OrderDone, OrderSays, OrderWay,
    PackRead, RestoreAsOf, SyncCmd, SyncReply, SyncSwept,
};
use crate::apply::{Applied, ApplyCtx, Sure};
use crate::canon::{from_slice, to_vec};
use crate::dispatch::tests::support::{CHECKS, TODAY};
use crate::dispatch::Entry;
use crate::rows::AccountRow;
use crate::space_rows::{SpaceFact, SpaceRowOf};
use crate::store::{Change, MemRegistry, PageLimit, RegistryRead, RegistryStore};
use crate::sync_rows::{
    HeadPlace, NewestRestores, ObjectAt, ObjectFact, ObjectRow, ObjectSeen, SyncFact, SyncPart,
    SyncRow, SyncRowKey, CLUSTER,
};
use crate::testkit::Fixture;

pub const SPACE: SpaceId = SpaceId::from_bytes([0x51; 16]);

/// The conversation of the space.
pub const TALK: LogName = LogName::from_bytes([0x71; 16]);
/// Another one.
pub const OTHER_TALK: LogName = LogName::from_bytes([0x72; 16]);

pub const HOURS: Span = Span::hours(1);

/// The people of the tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    /// Manages the space, and is an admin of the account.
    Anna,
    /// Writes files.
    Bob,
    /// Reads.
    Carol,
    /// An admin of the account who is not in the space.
    Erik,
    /// A program with the grant of a manager.
    Robot,
    /// Nobody here knows her.
    Mallory,
}

use Who::{Anna, Bob, Carol, Erik, Mallory, Robot};

impl Who {
    const ALL: [Who; 6] = [Anna, Bob, Carol, Erik, Robot, Mallory];

    fn byte(self) -> u8 {
        match self {
            Anna => 1,
            Bob => 2,
            Carol => 3,
            Erik => 4,
            Robot => 5,
            Mallory => 6,
        }
    }

    pub fn device(self) -> DeviceId {
        DeviceId::from_bytes([self.byte(); 16])
    }

    fn member(self) -> MemberId {
        MemberId::from_bytes([self.byte(); 16])
    }
}

/// Who sits at the device: a person who puts his finger on a passkey, or only a program that uses the key of the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum With {
    Finger,
    Device,
}

/// What happened to somebody after he had signed something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Became {
    /// He was taken out, or the device from which it came.
    Out,
    /// He only reads from now on.
    AReader,
}

/// Says who somebody is, in the place of the signed lists.
#[derive(Default)]
pub struct People {
    /// The last word about somebody counts. The others are what they are in [`Who`].
    pub became: Vec<(Who, Became)>,
}

impl People {
    fn now(&self, who: Who) -> Option<Became> {
        let mut last = self.became.iter().rev();
        last.find(|(of, _)| *of == who).map(|(_, became)| *became)
    }

    fn person(who: Who, may: Caps, there: There) -> Author {
        let office = match who {
            Anna | Erik => Office::Admin,
            Bob | Carol | Robot | Mallory => Office::None,
        };
        Author::Person { may, office, there }
    }
}

impl Writers for People {
    fn author(&self, _space: &SpaceRow, record: &SignedRecord) -> Result<Author, Stop> {
        let by = match &record.text().author {
            RecordAuthor::Device(by) => by,
            RecordAuthor::Visitor { .. } => return Ok(Author::Visitor),
            RecordAuthor::Group => panic!("no message has a record of the group"),
        };
        let there = if record.passkeys().is_empty() {
            There::NotShown
        } else {
            There::Yes
        };
        let who = Who::ALL.into_iter().find(|who| who.member() == by.member);
        let who = who.expect("somebody of the tests");
        match self.now(who) {
            None => {}
            Some(Became::Out) => return Err(NoSync::NotHis(NotHis::Stranger).into()),
            Some(Became::AReader) => {
                return Ok(People::person(who, role_caps(SpaceRole::Viewer), there))
            }
        }
        Ok(match who {
            Anna => People::person(who, role_caps(SpaceRole::Manager), there),
            Bob => People::person(who, role_caps(SpaceRole::Editor), there),
            Carol => People::person(who, role_caps(SpaceRole::Viewer), there),
            Erik => People::person(who, Caps::NONE, there),
            Robot => Author::App {
                may: role_caps(SpaceRole::Manager),
            },
            Mallory => return Err(NoSync::NotHis(NotHis::Stranger).into()),
        })
    }

    fn still(&self, space: &SpaceRow, record: &SignedRecord) -> Result<Option<Author>, Stop> {
        match self.author(space, record) {
            Ok(author) => Ok(Some(author)),
            Err(Stop::No(_)) => Ok(None),
            Err(Stop::Failed(why)) => Err(why.into()),
        }
    }

    fn mover(&self, _space: &SpaceRow, by: &HeadBy) -> Result<EntryAuthor, Stop> {
        Ok(EntryAuthor {
            home: EntryHome::Here,
            member: by.member,
            device: by.device,
            signer: SignerId::from_bytes([7; 48]),
        })
    }
}

/// The registry, and the time in it.
pub struct Bed {
    pub reg: MemRegistry,
    pub now: LeaderTime,
    pub account: AccountRow,
    pub space: SpaceRow,
    pub people: People,
    /// Whether the servers agree on the time.
    pub sure: Sure,
    index: u64,
    drawn: u64,
}

impl Bed {
    /// An account whose plan keeps deleted files for 30 days, with a space that says nothing of its own.
    pub fn new() -> Bed {
        let fx = Fixture::new();
        let account = fx.account_row(fx.account, AccountKind::Team);
        let space = SpaceRow {
            space: SPACE,
            account: fx.account,
            kind: SpaceKind::Shared,
            key_epoch: Epoch::FIRST,
            history: HistoryMode::Full,
            chain_head: Head {
                chain: ChainId::space(SPACE),
                seq: ChainSeq::MIN,
                hash: Hash48::from_bytes([9; 48]),
            },
            created_by: Anna.member(),
            archived_at: None,
            history_days: None,
            new_objects: LockRule::None,
        };
        let mut bed = Bed {
            reg: MemRegistry::new(),
            now: LeaderTime::from_secs(TODAY),
            account: account.clone(),
            space: space.clone(),
            people: People::default(),
            sure: Sure::Agreed,
            index: 1,
            drawn: 0,
        };
        bed.commits(&[Change::PutAccount(account)]);
        bed.has_space(space);
        bed
    }

    /// The space is like this from now on.
    pub fn has_space(&mut self, space: SpaceRow) {
        self.space = space.clone();
        let account = space.account;
        let fact = SpaceFact::Now(space);
        self.commits(&[Change::PutSpaceRow(SpaceRowOf { account, fact })]);
    }

    /// The account is like this from now on.
    pub fn has_account(&mut self, account: AccountRow) {
        self.account = account.clone();
        self.commits(&[Change::PutAccount(account)]);
    }

    pub fn keeps_for(&mut self, days: u16) {
        let history_days = HistoryDays::new(days);
        assert!(
            history_days.is_some(),
            "no space keeps things for {days} days"
        );
        let space = self.space.clone();
        self.has_space(SpaceRow {
            history_days,
            ..space
        });
    }

    pub fn locks_what_is_new(&mut self, new_objects: LockRule) {
        let space = self.space.clone();
        self.has_space(SpaceRow {
            new_objects,
            ..space
        });
    }

    pub fn commits(&mut self, changes: &[Change]) {
        self.reg.commit(changes).expect("rows that fit");
        self.index += 1;
    }

    pub fn later(&mut self, by: Span) {
        self.now = self.now.checked_add(by).expect("a time not far away");
    }

    /// From now on the servers do not agree on the time any more, and one of them says that it is so much later.
    pub fn clocks_part(&mut self, by: Span) {
        self.reg.agree_until(self.now);
        self.sure = Sure::NotAgreed;
        self.later(by);
    }

    fn entry(&self) -> Entry<'static> {
        let ctx = Fixture::new().ctx(self.index, self.now.as_secs());
        Entry {
            ctx: ApplyCtx::new(ctx.group, ctx.index, ctx.now, self.sure),
            checks: &CHECKS,
        }
    }

    // ---- objects ----

    pub fn at(&self, name: &ObjectName) -> ObjectAt {
        ObjectAt {
            account: self.account.account,
            space: SPACE,
            name: name.clone(),
        }
    }

    /// A pack with these bytes comes, as `pack_commit` writes it.
    pub fn sends_pack(&mut self, bytes: &[u8]) -> Named {
        let hash = pack_name(bytes);
        let name = ObjectName::Pack { id: pack_id(&hash) };
        self.sends(Named { name, hash }, bytes.len())
    }

    /// An object comes, whatever kind it is.
    pub fn sends(&mut self, named: Named, length: usize) -> Named {
        let fact = ObjectFact {
            hash: named.hash,
            length: ByteCount::new(length as u64),
            created: self.now,
            seen: ObjectSeen::There,
        };
        self.reg.put_object(self.at(&named.name), fact);
        named
    }

    pub fn object(&self, named: &Named) -> Option<ObjectFact> {
        let fact = self.reg.object(&self.at(&named.name));
        fact.expect("a registry that answers")
    }

    /// Whether somebody who may read gets the bytes of this object, as `object_get` asks.
    pub fn is_served(&self, named: &Named) -> bool {
        let there = self
            .object(named)
            .is_some_and(|fact| fact.seen == ObjectSeen::There);
        there && !read::is_erased(&self.reg, &self.at(&named.name)).expect("a row that can be read")
    }

    /// Whether the bytes still lie on the disks.
    pub fn has_bytes(&self, named: &Named) -> bool {
        self.object(named).is_some()
    }

    pub fn row_of(&self, named: &Named) -> ObjectRow {
        match self.row(SyncPart::Object(named.name.clone())) {
            Some(SyncFact::Object(_, row)) => row,
            other => panic!("no row about {named:?}, but {other:?}"),
        }
    }

    pub fn row(&self, part: SyncPart) -> Option<SyncFact> {
        let row = self
            .reg
            .sync_row(&self.account.account, &SyncRowKey::Of(SPACE, part));
        row.expect("a registry that answers").map(|row| row.fact)
    }

    // ---- heads ----

    /// An entry with this number that is made for the place behind the newest head, and its object among the packs of the space.
    pub fn writes_entry(&mut self, number: u64) -> (EntryRef, Named) {
        self.drawn += 1;
        let (entry, object) = an_entry(self.drawn, number, self.newest());
        let object = self.sends(object, 300);
        (entry, object)
    }

    pub fn newest(&self) -> Option<HeadPlace> {
        match self.row(SyncPart::Now) {
            Some(SyncFact::Now(_, sync)) => sync.heads.map(|kept| kept.newest),
            Some(other) => panic!("another row: {other:?}"),
            None => None,
        }
    }

    pub fn expected(&self) -> wire::Expected {
        match self.newest() {
            None => wire::Expected::Never,
            Some(at) => wire::Expected::Head {
                number: at.number,
                hash: at.hash,
            },
        }
    }

    pub fn head_set(
        &self,
        who: Who,
        expected: wire::Expected,
        entry: &EntryRef,
        needs: &[Named],
        freed: &[Named],
    ) -> HeadSet {
        HeadSet {
            account: self.account.account,
            by: HeadBy {
                account: self.account.account,
                member: who.member(),
                device: who.device(),
            },
            ask: wire::HeadSet {
                space: SPACE,
                expected,
                key_epoch: self.space.key_epoch,
            },
            new: wire::NewHead {
                entry: HeadBytes::new(entry.to_head_value()).expect("a short value"),
                needs: rising(needs),
                freed: rising(freed),
            },
        }
    }

    /// Somebody's device changes the files: it writes the next entry and puts the head there.
    pub fn changes(&mut self, who: Who, needs: &[Named], freed: &[Named]) -> HeadPlace {
        let number = self.newest().map_or(1, |at| at.number.get() + 1);
        let (entry, object) = self.writes_entry(number);
        let mut all = needs.to_vec();
        all.push(object);
        let set = self.head_set(who, self.expected(), &entry, &all, freed);
        let done = self.sets_head(set).expect("a head that fits");
        assert_eq!(done.again, Again::Now);
        done.at
    }

    pub fn sets_head(&mut self, set: HeadSet) -> Result<HeadDone, NoSync> {
        match self.gives(SyncCmd::HeadSet(set))? {
            SyncReply::Head(done) => Ok(done),
            other => panic!("no answer to a head: {other:?}"),
        }
    }

    // ---- records ----

    /// The newest place of a log.
    pub fn end_of(&self, log: WhichLog) -> BeforeRecord {
        match self.row(SyncPart::LogEnd(log)) {
            Some(SyncFact::LogEnd(_, row)) => BeforeRecord::At { place: row.end },
            Some(other) => panic!("another row: {other:?}"),
            None => BeforeRecord::First,
        }
    }

    /// What somebody's device writes now. It has read the log to its end.
    pub fn text(&self, who: Who, log: WhichLog, what: What) -> RecordText {
        let place = Place {
            seq: ChainSeq::MIN,
            hash: Hash48::from_bytes([9; 48]),
            restores: RestoreEpoch::ZERO,
        };
        RecordText {
            space: SPACE,
            log,
            author: RecordAuthor::Device(DeviceAuthor {
                home: Home::Here,
                member: who.member(),
                device: who.device(),
                signer: SignerId::from_bytes([who.byte(); 48]),
                position: Position {
                    space_chain: place,
                    team_log: place,
                },
                key_epoch: self.space.key_epoch,
            }),
            before: self.end_of(log),
            what,
        }
    }

    /// A record as somebody's device signs it now.
    pub fn signs(&self, who: Who, with: With, log: WhichLog, what: What) -> wire::Record {
        signed(self.text(who, log, what), &[who.byte(); 64], with)
    }

    pub fn order(&self, who: Who, with: With, way: OrderWay, order: Order) -> GivenOrder {
        GivenOrder {
            account: self.account.account,
            space: SPACE,
            way,
            record: self.signs(who, with, WhichLog::Orders, What::Order(order)),
        }
    }

    pub fn orders(&mut self, given: GivenOrder) -> Result<OrderDone, NoSync> {
        match self.gives(SyncCmd::Order(given))? {
            SyncReply::Ordered(done) => Ok(done),
            other => panic!("no answer to an order: {other:?}"),
        }
    }

    pub fn deletes(&mut self, who: Who, names: &[Named]) -> Result<Vec<Deleted>, NoSync> {
        let names = in_order(names);
        let given = self.order(who, With::Device, OrderWay::Delete, Order::Delete { names });
        Ok(deleted(&self.orders(given)?))
    }

    pub fn brings_back(&mut self, who: Who, names: &[Named]) -> Result<Vec<Returned>, NoSync> {
        let names = in_order(names);
        let given = self.order(who, With::Device, OrderWay::Back, Order::Back { names });
        Ok(returned(&self.orders(given)?))
    }

    /// An order with its own way: a lock, erasing, a hold, stopping.
    pub fn tells(
        &mut self,
        who: Who,
        with: With,
        way: OrderWay,
        order: Order,
    ) -> Result<Vec<Ordered>, NoSync> {
        let given = self.order(who, with, way, order);
        Ok(ordered(&self.orders(given)?))
    }

    pub fn message(&self, who: Who, log: LogName, sealed: &[u8]) -> LogAppend {
        let what = What::Message {
            sealed: sealed.to_vec(),
        };
        LogAppend {
            account: self.account.account,
            ask: wire::LogAppend {
                space: SPACE,
                log,
                kind: LogEntryKind::Message,
            },
            record: self.signs(who, With::Device, WhichLog::Named { log }, what),
            pack: None,
        }
    }

    pub fn appends(&mut self, append: LogAppend) -> Result<Appended, NoSync> {
        match self.gives(SyncCmd::LogAppend(append))? {
            SyncReply::Appended(appended) => Ok(appended),
            other => panic!("no answer to a record: {other:?}"),
        }
    }

    /// The whole storage came back out of a copy, by this restore. How the rest of the registry comes back is tested in `restore`.
    pub fn comes_back_by(&mut self, restore: u64) {
        let number = RestoreEpoch::new(restore);
        self.commits(&[Change::PutSyncRow(SyncRow {
            account: CLUSTER,
            fact: SyncFact::Restores(NewestRestores {
                any: number,
                of_storage: number,
            }),
        })]);
    }

    /// Whether the registry finds a contradiction in its own rows when this message comes. That is no answer to the device.
    pub fn breaks_off(&self, append: LogAppend) -> bool {
        let cmd = SyncCmd::LogAppend(append);
        cmd.apply_with(&self.reg, &self.entry(), &self.people)
            .is_err()
    }

    pub fn says(&mut self, who: Who, log: LogName, sealed: &[u8]) -> RecordPlace {
        let append = self.message(who, log, sealed);
        let appended = self.appends(append).expect("a message that fits");
        assert_eq!(appended.again, Again::Now);
        appended.place
    }

    /// Everything that `log_get` gives of a log from its first record on, or up to where it lies in a pack.
    pub fn reads(&self, log: WhichLog, from: u64) -> read::LogRead {
        let from = RecordNumber::new(from).expect("a number from 1 on");
        let account = &self.account.account;
        read::log_page(&self.reg, account, &SPACE, log, from, 1_000).expect("rows that fit")
    }

    /// The records of a log as a device has them that has read all of it.
    pub fn logged(&self, log: LogName) -> Vec<LoggedRecord> {
        let read::LogRead::Records { records, .. } = self.reads(WhichLog::Named { log }, 1) else {
            panic!("the records are in a pack");
        };
        let mut running = Hash48::ZERO;
        let one = |logged: wire::LoggedRecord| {
            let record = read_again(&logged.record);
            running = record.running(&running);
            LoggedRecord {
                seq: logged.number,
                at: logged.time,
                running,
                record,
            }
        };
        records.records.into_vec().into_iter().map(one).collect()
    }

    /// Somebody's device says that this pack has the records up to a place. `pack` is what the server found in it.
    pub fn tidies(
        &mut self,
        who: Who,
        log: LogName,
        tidy: TidyUp,
        pack: Option<PackRead>,
    ) -> Result<Appended, NoSync> {
        let record = self.signs(
            who,
            With::Device,
            WhichLog::Named { log },
            What::TidyUp(tidy),
        );
        self.appends(LogAppend {
            account: self.account.account,
            ask: wire::LogAppend {
                space: SPACE,
                log,
                kind: LogEntryKind::TidyUp,
            },
            record,
            pack,
        })
    }

    // ---- all orders ----

    /// The server sends the order until the last step is done.
    pub fn restores(&mut self, asked: RestoreAsOf) -> Result<wire::Restored, NoSync> {
        for _ in 0..100 {
            if let Some(outcome) = self.goes_a_step(asked.clone())? {
                return Ok(outcome);
            }
        }
        panic!("the restore has no end");
    }

    /// One step of a restore. `None`: there are more.
    pub fn goes_a_step(&mut self, asked: RestoreAsOf) -> Result<Option<wire::Restored>, NoSync> {
        match self.gives(SyncCmd::RestoreAsOf(asked))? {
            SyncReply::Restored(answer) => Ok(Some(answer.outcome)),
            SyncReply::GoesOn => Ok(None),
            other => panic!("no answer to a restore: {other:?}"),
        }
    }

    /// The order comes, and its rows are written. A refused one changes no row.
    pub fn gives(&mut self, cmd: SyncCmd) -> Result<SyncReply, NoSync> {
        let sent: SyncCmd = again(&cmd);
        assert_eq!(sent, cmd, "the log of the group has another order");
        let applied = sent.apply_with(&self.reg, &self.entry(), &self.people);
        let Applied {
            changes,
            events,
            reply,
            ..
        } = applied.expect("a registry that answers");
        assert_eq!(again(&reply), reply, "another answer");
        if let SyncReply::No(why) = reply {
            assert!(changes.is_empty(), "{why:?}, and it wrote something");
            assert!(events.is_empty(), "{why:?}, and somebody hears of it");
            return Err(why);
        }
        self.commits(&changes);
        Ok(reply)
    }

    /// The regular work, until nothing more is due.
    pub fn works(&mut self) -> SyncSwept {
        self.works_in_steps_of(100)
    }

    pub fn works_in_steps_of(&mut self, rows: usize) -> SyncSwept {
        let limit = PageLimit::new(rows).expect("a small number");
        let mut all = SyncSwept::default();
        for _ in 0..1_000 {
            let applied = sweep_with(&self.reg, &self.entry().ctx, &self.people, limit);
            let applied = applied.expect("a registry that answers");
            if applied.changes.is_empty() {
                assert_eq!(all.lost, 0, "a row without its space");
                return all;
            }
            let SyncSwept {
                heads,
                objects,
                orders,
                without_effect,
                records,
                later,
                lost,
            } = again(&applied.reply);
            all.heads += heads;
            all.objects += objects;
            all.orders += orders;
            all.without_effect += without_effect;
            all.records += records;
            all.later += later;
            all.lost += lost;
            self.commits(&applied.changes);
        }
        panic!("the regular work has no end: {all:?}");
    }
}

/// The value after a way through its bytes.
fn again<T: crate::canon::Canon>(value: &T) -> T {
    from_slice(&to_vec(value)).expect("the bytes of a value")
}

/// Whether nobody put a finger on a passkey is seen by whether the record has a proof. Its inside is checked elsewhere.
pub fn signed(text: RecordText, signature: &[u8], with: With) -> wire::Record {
    let document = || PasskeyDocument::new(vec![1; 40]).expect("a short document");
    let proofs = match with {
        With::Device => Vec::new(),
        With::Finger => vec![PasskeyProof {
            passkey: PasskeyId::new(vec![1; 16]).expect("a short name"),
            client_data: document(),
            authenticator_data: document(),
            signature: PasskeySignature::new(vec![1; 70]).expect("a short signature"),
        }],
    };
    let record = SignedRecord::new(text, signature.to_vec(), proofs).expect("a short record");
    sent(&record)
}

/// The record in a message.
pub fn sent(record: &SignedRecord) -> wire::Record {
    wire::Record {
        text: RecordBytes::new(record.text_bytes().to_vec()).expect("a short text"),
        signatures: Signatures::new(record.signatures().to_vec()).expect("a short signature"),
        passkeys: List::new(record.passkeys().to_vec()).expect("one passkey"),
    }
}

pub fn read_again(record: &wire::Record) -> SignedRecord {
    let read = SignedRecord::read(
        record.text.as_bytes(),
        record.signatures.as_bytes().to_vec(),
        record.passkeys.as_slice().to_vec(),
    );
    let read = read.expect("a record that was written here");
    assert!(bytes_of(&read).is_some(), "a record that no row can keep");
    read
}

/// The same record, signed once more. Both signatures are right.
pub fn signed_again(record: &wire::Record) -> wire::Record {
    let mut signatures = record.signatures.as_bytes().to_vec();
    signatures[0] ^= 1;
    wire::Record {
        signatures: Signatures::new(signatures).expect("a short signature"),
        ..record.clone()
    }
}

/// The names as an order has them: each once, and in order.
pub fn in_order(names: &[Named]) -> Vec<Named> {
    let mut names = names.to_vec();
    names.sort_by(|one, other| one.name.cmp(&other.name));
    names
}

/// The entry with this number that is made for the place behind `newest`, and the name of its object. `drawn` is what the device draws for it: with
/// another one it is another entry.
pub fn an_entry(drawn: u64, number: u64, newest: Option<HeadPlace>) -> (EntryRef, Named) {
    let mut name = [0; EntryName::LEN];
    name[..8].copy_from_slice(&drawn.to_be_bytes());
    let mut hash = [0x33; 48];
    hash[..8].copy_from_slice(&drawn.to_be_bytes());
    let entry = EntryRef {
        point: LogPoint {
            number: EntryNumber::new(number).expect("a number from 1 on"),
            hash: Hash48::from_bytes(hash),
        },
        name: EntryName::from_bytes(name),
        replaced: match newest {
            None => Replaced::Nothing,
            Some(at) => Replaced::Head(at.hash),
        },
    };
    let object = Named {
        name: ObjectName::Repository {
            name: RepositoryName::parse(&entry.object()).expect("the name of an entry"),
        },
        hash: pack_name(&name),
    };
    (entry, object)
}

pub fn rising<const LEAST: u32, const MOST: u32>(names: &[Named]) -> List<Named, LEAST, MOST> {
    List::new(in_order(names)).expect("a few names")
}

fn deleted(done: &OrderDone) -> Vec<Deleted> {
    match &done.says {
        OrderSays::Deleted(says) => says.outcomes.as_slice().to_vec(),
        OrderSays::Returned(_) | OrderSays::Ordered(_) => panic!("another answer: {done:?}"),
    }
}

fn returned(done: &OrderDone) -> Vec<Returned> {
    match &done.says {
        OrderSays::Returned(says) => says.outcomes.as_slice().to_vec(),
        OrderSays::Deleted(_) | OrderSays::Ordered(_) => panic!("another answer: {done:?}"),
    }
}

fn ordered(done: &OrderDone) -> Vec<Ordered> {
    match &done.says {
        OrderSays::Ordered(says) => says.outcomes.as_slice().to_vec(),
        OrderSays::Deleted(_) | OrderSays::Returned(_) => panic!("another answer: {done:?}"),
    }
}
