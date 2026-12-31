//! A storage in memory, with the lists of a space, for the tests of this module. The keys, the seals and the signatures are real ones. What is made up is what
//! a server says, and what the signed lists say.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
};

use azlin_chain::{
    verify_record, ChainId, Head, LogRecordEnd, Position, RestoreNotice, RestoreRecord, RestoreRefusal, RestoreRow, RestoreRows, RestoreTrust, Restores, SignedEnds,
};
use azlin_content::{
    pack::{pack_name, SealKey},
    PackName,
};
use azlin_known::{Read, Why};
use azlin_regbase::{DocumentKey, EndOfList, EntryRead, FirstHad, Fits, Kept, LogName, Place, ReadList, RecordNumber, RecordPlace};
use azlin_seams::{AccountId, ChainSeq, Epoch, Hash48, OsEntropy, RestoreEpoch, Secret, SpaceId, Stamp};
use azlin_space_log::{
    testkit::{at, People, Person},
    KeyChange, Members, UpTo,
};
use azlin_spaces::TableName;
use azlin_sync_node::{write_pack, BeforeRecord, DeviceAuthor, LoggedRecord, ReadUpTo, RecordAuthor, RecordText, SignedRecord, TidyUp, What, WhichLog, LOG_RECORD_V2};
use azlin_wire::verbs::Rest;
use azul_storage::DriveError;

use super::{
    known::{fits_in_time, worse, Home, HowNew, Knows},
    lines::Lines,
    log::AzlinLog,
    own::Own,
    text::{MessageId, SealedFor, Stands, Words},
    way::{Asked, NoAnswer, Part, Shown, Way},
};
use crate::util::Result;

pub(super) const LOG: LogName = LogName::from_bytes([7; 16]);
const SPACE: SpaceId = SpaceId::from_bytes([3; 16]);
/// So many records are in one answer.
const PAGE: usize = 3;
/// Nobody comes into the team or leaves it here.
const TEAM_LOG_ENDS: u64 = 1;

/// How the next question to add a record goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Next {
    /// The storage takes the record, and its answer gets lost.
    TakenAndLost,
    /// The question does not arrive.
    Lost,
    /// Somebody else changes the lists at this moment: the storage has another key now.
    NewKey,
}

/// What the servers have. They have the same, besides those that lie.
struct Server {
    rows: Vec<Shown>,
    /// What the server with this number shows instead. A device asks server 0 first, and the next one when it doubts that.
    lies: BTreeMap<usize, Vec<Shown>>,
    /// The newest restore of the storage. The numbers of the records that come after it name it.
    restore: RestoreEpoch,
    /// The records up to this one are in packs.
    in_packs: Option<RecordNumber>,
    /// Each pack with the number of its last record.
    packs: BTreeMap<PackName, (RecordNumber, Vec<u8>)>,
    next: VecDeque<Next>,
    /// The records that nobody is shown.
    hidden: Vec<u64>,
    /// So often somebody has read the log from its beginning.
    read_from_the_beginning: usize,
    /// So many records were sent.
    sent: usize,
}

impl Server {
    /// A new storage: no record, no pack, and nobody has put a copy back.
    const fn new() -> Server {
        Server {
            rows: Vec::new(),
            lies: BTreeMap::new(),
            restore: RestoreEpoch::ZERO,
            in_packs: None,
            packs: BTreeMap::new(),
            next: VecDeque::new(),
            hidden: Vec::new(),
            read_from_the_beginning: 0,
            sent: 0,
        }
    }
}

struct Lists {
    /// The numbers of the persons, and the place of the member list at which somebody was taken out.
    persons: Vec<(u8, Option<u64>)>,
    changes: Vec<KeyChange>,
    /// How far the two lists go.
    end: u64,
    /// The keys that a device has. A key that is missing here is on its way.
    keys: BTreeMap<Epoch, [u8; 32]>,
    newest: Epoch,
    /// Where the log ended at each new key.
    ends: BTreeMap<Epoch, Option<RecordPlace>>,
    restored: Vec<Restore>,
    /// The devices have not got the signed records of the restores.
    is_restore_hidden: bool,
    /// The time of the servers, in seconds since 1970.
    time: u64,
    /// When the ends of the two lists were signed.
    signed_at: u64,
}

/// A restore of the storage.
#[derive(Clone, Copy)]
struct Restore {
    number: RestoreEpoch,
    /// The restore in whose history the copy was made.
    before: RestoreEpoch,
    at: u64,
}

/// In these tests the operator signs everything.
struct EveryRecord;

impl RestoreTrust for EveryRecord {
    fn check(&self, _record: &RestoreRecord) -> std::result::Result<(), RestoreRefusal> {
        Ok(())
    }
}

impl Lists {
    fn restores(&self) -> Restores {
        let mut restores = Restores::new();
        for Restore { number, before, at } in &self.restored {
            let head = Head { chain: ChainId::space(SPACE), seq: ChainSeq::MIN, hash: Hash48::from_bytes([5; 48]) };
            let rows = RestoreRows::new([RestoreRow::Chain { head, before: *before }]).expect("one row");
            let notice = RestoreNotice {
                record: rows.record(*number, Stamp::from_secs(*at)).expect("a later restore"),
                rows: rows.show(|_| true).expect("one row"),
            };
            let restore = verify_record(&notice, &EveryRecord).expect("the row stands in the tree");
            restores.add(restore).expect("each number once");
        }
        restores
    }

    fn people(&self) -> People {
        let mut people = People::default();
        for (number, taken_out) in &self.persons {
            let person = person(*number);
            people.let_in(&person, 0);
            if let Some(end) = taken_out {
                people.take_out(&person, *end);
            }
        }
        self.changes.iter().for_each(|change| people.new_key(*change));
        people
    }
}

/// A space with one log.
pub(super) struct Room {
    server: Mutex<Server>,
    lists: Mutex<Lists>,
}

/// The device of one person. Each has the key that its number stands for.
pub(super) struct Device {
    room: Arc<Room>,
    person: Person,
    here: Here,
}

/// The way of a device to the storage.
struct Here(Arc<Room>);

impl Room {
    /// The persons with these numbers may write from the beginning on.
    pub(super) fn with(people: &[u8]) -> Arc<Room> {
        Arc::new(Room {
            server: Mutex::new(Server::new()),
            lists: Mutex::new(Lists {
                persons: people.iter().map(|number| (*number, None)).collect(),
                changes: Vec::new(),
                end: 1,
                keys: BTreeMap::from([(Epoch::FIRST, [1; 32])]),
                newest: Epoch::FIRST,
                ends: BTreeMap::new(),
                restored: Vec::new(),
                is_restore_hidden: false,
                time: 1_800_000_000,
                signed_at: 1_800_000_000,
            }),
        })
    }

    fn server(&self) -> MutexGuard<'_, Server> {
        self.server.lock().expect("no test has panicked with the server")
    }

    fn lists(&self) -> MutexGuard<'_, Lists> {
        self.lists.lock().expect("no test has panicked with the lists")
    }

    pub(super) fn device(self: &Arc<Room>, number: u8) -> Arc<Device> {
        Arc::new(Device { room: Arc::clone(self), person: person(number), here: Here(Arc::clone(self)) })
    }

    /// The log on a new device of this person, which keeps nothing on a disk.
    pub(super) fn log_of(self: &Arc<Room>, number: u8) -> AzlinLog {
        AzlinLog::open(self.device(number), LOG, None).expect("a log in memory opens")
    }

    /// The next questions to add a record go like this.
    pub(super) fn goes(&self, next: impl IntoIterator<Item = Next>) {
        self.server().next.extend(next);
    }

    pub(super) fn hide(&self, number: u64) {
        self.server().hidden.push(number);
    }

    pub(super) fn show_all(&self) {
        self.server().hidden.clear();
    }

    pub(super) const fn space(&self) -> SpaceId {
        SPACE
    }

    /// Everything that the storage has.
    pub(super) fn rows(&self) -> Vec<Shown> {
        self.server().rows.clone()
    }

    /// What this person's device knows now.
    pub(super) fn knows(self: &Arc<Room>, number: u8) -> Arc<dyn Knows> {
        self.device(number).knows(HowNew::Now).expect("the lists are there")
    }

    pub(super) fn sent(&self) -> usize {
        self.server().sent
    }

    pub(super) fn read_from_the_beginning(&self) -> usize {
        self.server().read_from_the_beginning
    }

    /// A hacked server puts a record into the log without a question.
    pub(super) fn put(&self, record: SignedRecord) {
        self.server().put(record);
    }

    /// The server with this number shows something else than the others.
    pub(super) fn lies(&self, server: usize, change: impl FnOnce(&mut Vec<Shown>)) {
        let mut rows = self.rows();
        change(&mut rows);
        self.server().lies.insert(server, rows);
    }

    /// The storage has only the first `many` records, and nobody has signed why.
    pub(super) fn set_back_to(&self, many: usize) {
        self.server().rows.truncate(many);
    }

    /// The storage has exactly these records.
    pub(super) fn has(&self, rows: Vec<Shown>) {
        self.server().rows = rows;
    }

    /// The servers show the record with this number a second time, as the newest one.
    pub(super) fn repeat(&self, number: u64) {
        let mut server = self.server();
        let record = server.rows.iter().find(|row| row.number.get() == number).map(|row| row.record.clone());
        server.push(record.expect("the storage has it"));
    }

    /// The operator brings back a copy with the first `many` records, and signs that.
    pub(super) fn restore_to(&self, many: usize) {
        let copy = self.rows().into_iter().take(many).collect();
        let before = self.server().restore;
        self.restore(copy, before);
    }

    /// The operator brings back this copy, which was made in the history after the restore `before`.
    pub(super) fn restore(&self, copy: Vec<Shown>, before: RestoreEpoch) {
        let mut lists = self.lists();
        let number = RestoreEpoch::new(u64::try_from(lists.restored.len()).expect("a small number") + 1);
        let at = lists.time;
        lists.restored.push(Restore { number, before, at });
        lists.time += 10;
        let mut server = self.server();
        server.rows = copy;
        server.restore = number;
    }

    /// The signed records of the restores do not reach the devices, or they do again.
    pub(super) fn hide_the_restores(&self, is_hidden: bool) {
        self.lists().is_restore_hidden = is_hidden;
    }

    /// Ten minutes later. The ends of the lists are signed anew.
    pub(super) fn time_passes(&self) {
        let mut lists = self.lists();
        lists.time += 600;
        lists.signed_at = lists.time;
    }

    /// A record that this person's device signs, with something in it that no program of ours would write.
    pub(super) fn signs(self: &Arc<Room>, by: u8, text: &str, change: impl FnOnce(&mut RecordText)) -> SignedRecord {
        let device = self.device(by);
        let knows = self.knows(by);
        let (me, key) = (knows.me().expect("the device is in the lists"), knows.newest_key().expect("the key is there"));
        let words = Words { id: MessageId([by; 16]), stands: Stands::Anywhere, at: 1, text: text.to_string() };
        let place = SealedFor { space: SPACE, log: LOG, member: me.member, device: me.device };
        let mut text = RecordText {
            space: SPACE,
            log: WhichLog::Named { log: LOG },
            author: RecordAuthor::Device(me),
            before: self.end().map_or(BeforeRecord::First, |place| BeforeRecord::At { place }),
            what: What::Message { sealed: words.seal(&key, &place).expect("a short text") },
        };
        change(&mut text);
        device.signed(text)
    }

    /// The person is taken out, and the space gets a new key that names the end of the log.
    pub(super) fn take_out(&self, number: u8) {
        self.take_out_after(number, self.end());
    }

    /// The same by a manager who had read the log only up to this place.
    pub(super) fn take_out_after(&self, number: u8, read: Option<RecordPlace>) {
        {
            let mut lists = self.lists();
            lists.end += 1;
            let end = lists.end;
            lists.persons.iter_mut().filter(|(there, _)| *there == number).for_each(|(_, taken_out)| *taken_out = Some(end));
        }
        self.new_key_after(read);
    }

    pub(super) fn new_key(&self) {
        self.new_key_after(self.end());
    }

    fn new_key_after(&self, end: Option<RecordPlace>) {
        let mut lists = self.lists();
        lists.end += 1;
        let (place, epoch) = (lists.end, Epoch::new(lists.newest.get() + 1).expect("a small number"));
        let change = KeyChange { epoch, at: at(place, 1), after: UpTo::Nothing };
        lists.changes.push(change);
        lists.keys.insert(epoch, [u8::try_from(epoch.get()).expect("a small number"); 32]);
        lists.newest = epoch;
        lists.ends.insert(epoch, end);
    }

    /// The key with this number has not come to the devices yet.
    pub(super) fn key_is_on_its_way(&self, number: u8) {
        self.lists().keys.remove(&Epoch::new(u32::from(number)).expect("a key number"));
    }

    pub(super) fn key_comes(&self, number: u8) {
        self.lists().keys.insert(Epoch::new(u32::from(number)).expect("a key number"), [number; 32]);
    }

    /// The place of the last record, as whoever reads everything computes it.
    pub(super) fn end(&self) -> Option<RecordPlace> {
        let restores = self.lists().restores();
        let mut lines = Lines::new(SPACE, LOG, ReadUpTo::BEGIN);
        for shown in self.rows() {
            lines.take(shown.into(), &restores).expect("the storage has a log");
        }
        lines.end()
    }

    /// The device of this person puts the records behind the last pack up to `through` into a new one, and the server drops them.
    pub(super) fn tidy_up(self: &Arc<Room>, by: u8, through: u64) {
        self.tidy_up_with(by, through, |_| {});
    }

    /// The same, and `change` does something to the records before they go into the pack.
    pub(super) fn tidy_up_with(self: &Arc<Room>, by: u8, through: u64, change: impl FnOnce(&mut Vec<LoggedRecord>)) {
        let through = RecordNumber::new(through).expect("a record");
        let restores = self.lists().restores();
        let mut lines = Lines::new(SPACE, LOG, ReadUpTo::BEGIN);
        let (mut rows, mut from) = (Vec::new(), BeforeRecord::First);
        let last_pack = self.server().in_packs;
        for shown in self.rows() {
            lines.take(shown.clone().into(), &restores).expect("the storage has a log");
            let place = lines.end().expect("a record was taken");
            if last_pack.is_some_and(|last| shown.number <= last) {
                from = BeforeRecord::At { place };
            } else if shown.number <= through {
                rows.push(LoggedRecord { seq: shown.number, at: shown.time, running: place.running, record: shown.record });
            }
        }
        change(&mut rows);
        let bytes = write_pack(from, &rows).expect("the records make a pack");
        let pack = pack_name(&bytes);
        let last = rows.last().expect("there are records");
        let tidy = TidyUp {
            pack,
            from,
            through: RecordPlace { number: last.seq, running: last.running },
            count: u64::try_from(rows.len()).expect("a small number"),
            instead_of: None,
        };
        let me = self.knows(by).me().expect("the device is in the lists");
        let record = self.device(by).signed(RecordText {
            space: SPACE,
            log: WhichLog::Named { log: LOG },
            author: RecordAuthor::Device(me),
            before: lines.before(),
            what: What::TidyUp(tidy),
        });
        let mut server = self.server();
        server.put(record);
        server.packs.insert(pack, (through, bytes));
        server.in_packs = Some(through);
    }

    /// The storage loses the pack that ends with this record.
    pub(super) fn lose_pack(&self, through: u64) {
        self.server().packs.retain(|_, (last, _)| last.get() != through);
    }
}

impl Device {
    fn signed(&self, text: RecordText) -> SignedRecord {
        let bytes = text.to_bytes().expect("the text has its form");
        let signed = self.signer().sign(&LOG_RECORD_V2, &bytes, &mut OsEntropy).expect("the device signs");
        SignedRecord::new(text, signed.as_bytes().to_vec(), Vec::new()).expect("a record")
    }
}

/// The server without an `Arc` around the room.
struct NoRoom<'a>(&'a Room);

impl Server {
    /// Takes a record. The same bytes are taken once.
    fn put(&mut self, record: SignedRecord) -> RecordNumber {
        if let Some(there) = self.rows.iter().find(|row| row.record.text_bytes() == record.text_bytes()) {
            return there.number;
        }
        self.push(record)
    }

    fn push(&mut self, record: SignedRecord) -> RecordNumber {
        let place = self.rows.last().map_or(0, |last| last.number.place()) + 1;
        let number = RecordNumber::at(self.restore, place).expect("a small number");
        self.rows.push(Shown { number, time: Stamp::from_secs(1_800_000_000 + u64::from(place)), record });
        number
    }

    fn records(&mut self, from: RecordNumber, server: usize) -> Part {
        if from == RecordNumber::FIRST {
            self.read_from_the_beginning += 1;
        }
        if let Some(through) = self.in_packs.filter(|through| from <= *through) {
            return Part::InPacks { through };
        }
        let rows = self.lies.get(&server).unwrap_or(&self.rows);
        let shown = rows.iter().filter(|row| row.number >= from && !self.hidden.contains(&row.number.get()));
        let mut records: Vec<Shown> = shown.cloned().collect();
        let rest = if records.len() > PAGE { Rest::More } else { Rest::End };
        records.truncate(PAGE);
        Part::Records { records, rest }
    }
}

fn nobody_answers() -> NoAnswer {
    NoAnswer::Here(DriveError::Transport(String::from("nobody answers")))
}

impl Way for NoRoom<'_> {
    fn append(&self, record: &SignedRecord) -> std::result::Result<RecordNumber, NoAnswer> {
        let next = self.0.server().next.pop_front();
        self.0.server().sent += 1;
        match next {
            Some(Next::TakenAndLost) => {
                self.0.server().put(record.clone());
                // What a client hears whose question left and whose answer did not come.
                Err(NoAnswer::Asked(azlin_client::NotDone::Unknown(azlin_client::Lost::Late)))
            }
            Some(Next::Lost) => Err(nobody_answers()),
            Some(Next::NewKey) => {
                self.0.new_key();
                self.append_now(record)
            }
            None => self.append_now(record),
        }
    }

    fn records(&self, _space: SpaceId, _log: LogName, from: RecordNumber, asked: &mut Asked) -> std::result::Result<Part, NoAnswer> {
        Ok(self.0.server().records(from, asked.doubted()))
    }

    fn ends_now(&self, space: SpaceId) -> std::result::Result<Option<SignedEnds>, NoAnswer> {
        let end = self.0.end();
        let at = Stamp::from_secs(self.0.lists().time);
        Ok(end.map(|end| SignedEnds { account: AccountId::from_bytes([9; 16]), space, at, ends: vec![LogRecordEnd { log: LOG, end }] }))
    }

    fn ends(&self, _space: SpaceId, _epoch: Epoch, _named: &TableName) -> std::result::Result<Option<SignedEnds>, NoAnswer> {
        Ok(None)
    }

    fn pack(&self, _space: SpaceId, pack: PackName) -> std::result::Result<Option<Vec<u8>>, NoAnswer> {
        Ok(self.0.server().packs.get(&pack).map(|(_, bytes)| bytes.clone()))
    }
}

impl NoRoom<'_> {
    /// The storage refuses a record under an old key, and one of somebody who may not write.
    fn append_now(&self, record: &SignedRecord) -> std::result::Result<RecordNumber, NoAnswer> {
        let newest = self.0.lists().newest;
        match &record.text().author {
            RecordAuthor::Device(author) if author.key_epoch == newest => {}
            RecordAuthor::Device(_) | RecordAuthor::Group | RecordAuthor::Visitor { .. } => return Err(NoAnswer::Asked(refused())),
        }
        Ok(self.0.server().put(record.clone()))
    }
}

/// "The space has another key by now."
fn refused() -> azlin_client::NotDone {
    use azlin_wire::{claimed::Claimed, refuse::Refusal};
    let lost = azlin_wire::refuse::Lost::NoObject;
    azlin_client::NotDone::Refused(Claimed::of(Refusal::Conflict(azlin_wire::refuse::Conflict { with: lost })))
}

impl Way for Here {
    fn append(&self, record: &SignedRecord) -> std::result::Result<RecordNumber, NoAnswer> {
        NoRoom(&self.0).append(record)
    }

    fn records(&self, space: SpaceId, log: LogName, from: RecordNumber, asked: &mut Asked) -> std::result::Result<Part, NoAnswer> {
        NoRoom(&self.0).records(space, log, from, asked)
    }

    fn ends_now(&self, space: SpaceId) -> std::result::Result<Option<SignedEnds>, NoAnswer> {
        NoRoom(&self.0).ends_now(space)
    }

    fn ends(&self, space: SpaceId, epoch: Epoch, named: &TableName) -> std::result::Result<Option<SignedEnds>, NoAnswer> {
        NoRoom(&self.0).ends(space, epoch, named)
    }

    fn pack(&self, space: SpaceId, pack: PackName) -> std::result::Result<Option<Vec<u8>>, NoAnswer> {
        NoRoom(&self.0).pack(space, pack)
    }
}

pub(super) fn person(number: u8) -> Person {
    Person::new(number).expect("a key from a seed")
}

/// The entry of a made-up list with this number.
pub(super) fn place(number: u64) -> Place {
    let [low, ..] = number.to_le_bytes();
    Place {
        seq: at(number, 0).space_chain,
        hash: Hash48::from_bytes([low | 0x80; 48]),
        restores: RestoreEpoch::ZERO,
    }
}

/// A made-up list with so many entries.
struct MadeUp {
    end: u64,
}

impl ReadList for MadeUp {
    fn restores(&self) -> RestoreEpoch {
        RestoreEpoch::ZERO
    }

    fn entry(&self, seq: ChainSeq) -> EntryRead {
        if seq.get() <= self.end {
            EntryRead::Hash(place(seq.get()).hash)
        } else {
            EntryRead::NotReadYet
        }
    }

    fn kept_since(&self, _restores: RestoreEpoch) -> Kept {
        Kept::NotKnown
    }
}

impl Home for Device {
    fn space(&self) -> SpaceId {
        SPACE
    }

    fn knows(&self, _how: HowNew) -> Result<Arc<dyn Knows>> {
        let lists = self.room.lists();
        let author = self.person.author();
        Ok(Arc::new(Told {
            people: lists.people(),
            me: DeviceAuthor {
                home: azlin_chain::Home::Here,
                member: author.member,
                device: author.device,
                signer: author.signer,
                position: Position { space_chain: place(lists.end), team_log: place(TEAM_LOG_ENDS) },
                key_epoch: lists.newest,
            },
            end: lists.end,
            keys: lists.keys.clone(),
            newest: lists.newest,
            ends: lists.ends.clone(),
            signed_at: Stamp::from_secs(lists.signed_at),
        }))
    }

    fn restores(&self) -> Arc<Restores> {
        let lists = self.room.lists();
        Arc::new(if lists.is_restore_hidden { Restores::new() } else { lists.restores() })
    }

    fn time(&self) -> FirstHad {
        FirstHad::At(Stamp::from_secs(self.room.lists().time))
    }

    fn bring_ends(&self, _epoch: Epoch) -> Result<()> {
        Ok(())
    }

    fn way(&self) -> &dyn Way {
        &self.here
    }

    fn signer(&self) -> &DocumentKey {
        self.person.key()
    }
}

/// The lists at one moment.
struct Told {
    people: People,
    me: DeviceAuthor,
    end: u64,
    keys: BTreeMap<Epoch, [u8; 32]>,
    newest: Epoch,
    ends: BTreeMap<Epoch, Option<RecordPlace>>,
    signed_at: Stamp,
}

impl Knows for Told {
    fn members(&self) -> &dyn Members {
        &self.people
    }

    fn fits(&self, at: &Position, first_had: FirstHad) -> Fits {
        let fits = |named: &Place, end: u64| {
            let newest = EndOfList { last: place(end), signed_at: self.signed_at };
            fits_in_time(named, &MadeUp { end }, Some(&newest), first_had)
        };
        worse(fits(&at.space_chain, self.end), fits(&at.team_log, TEAM_LOG_ENDS))
    }

    fn end(&self, epoch: Epoch, _log: &LogName) -> Read<RecordPlace> {
        match self.ends.get(&epoch) {
            Some(Some(end)) => Read::Known(*end),
            Some(None) => Read::NotThere,
            None => Read::NotKnown(Why::NoAnswer),
        }
    }

    fn key(&self, epoch: Epoch) -> Read<SealKey> {
        match self.keys.get(&epoch) {
            Some(key) => Read::Known(SealKey { epoch, key: Secret::from_bytes(*key) }),
            None => Read::NotKnown(Why::NoAnswer),
        }
    }

    fn newest_key(&self) -> Result<SealKey> {
        match self.key(self.newest) {
            Read::Known(key) => Ok(key),
            Read::NotThere | Read::NotKnown(_) => Err(DriveError::Transport(String::from("the key is on its way"))),
        }
    }

    fn me(&self) -> Result<DeviceAuthor> {
        Ok(self.me)
    }

    fn list_ends(&self) -> Option<Place> {
        Some(place(self.end))
    }

    fn now(&self) -> Stamp {
        self.signed_at
    }
}

/// The texts of messages that are not in the log yet.
pub(super) fn texts_of(own: &[Own]) -> Vec<&str> {
    own.iter().map(|own| own.text.as_str()).collect()
}
