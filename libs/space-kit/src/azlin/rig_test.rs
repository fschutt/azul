//! A storage in memory, with the lists of a space, for the tests of this module. The keys, the seals and the signatures are real ones. What is made up is what
//! a server says, and what the signed lists say.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
};

use azlin_chain::{Position, Signed, SignedEnds};
use azlin_content::{pack::SealKey, PackId};
use azlin_known::{Read, Why};
use azlin_regbase::{DocumentKey, Fits, LogName, Place, RecordNumber, RecordPlace};
use azlin_seams::{Epoch, Hash48, RestoreEpoch, Secret, SpaceId, Stamp};
use azlin_space_log::{
    testkit::{at, People, Person},
    KeyChange, Members, UpTo,
};
use azlin_sync_node::{write_pack, BeforeRecord, DeviceAuthor, LoggedRecord, RecordText, SignedRecord, TidyUp, What, LOG_RECORD_V2};
use azlin_wire::verbs::Rest;
use azul_storage::DriveError;

use super::{
    known::{Home, HowNew, Knows},
    lines::Lines,
    log::AzlinLog,
    own::Own,
    way::{NoAnswer, Part, Shown, Way},
};
use crate::util::Result;

pub(super) const LOG: LogName = LogName::from_bytes([7; 16]);
const SPACE: SpaceId = SpaceId::from_bytes([3; 16]);
/// So many records are in one answer.
const PAGE: usize = 3;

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

#[derive(Default)]
struct Server {
    rows: Vec<Shown>,
    /// The records up to this one are in packs.
    in_packs: Option<RecordNumber>,
    packs: BTreeMap<PackId, Vec<u8>>,
    next: VecDeque<Next>,
    /// The records that nobody is shown.
    hidden: Vec<u64>,
    /// So often somebody has read the log from its beginning.
    read_from_the_beginning: usize,
    /// So many records were sent.
    sent: usize,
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
    restores: RestoreEpoch,
}

impl Lists {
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
            server: Mutex::new(Server::default()),
            lists: Mutex::new(Lists {
                persons: people.iter().map(|number| (*number, None)).collect(),
                changes: Vec::new(),
                end: 1,
                keys: BTreeMap::from([(Epoch::FIRST, [1; 32])]),
                newest: Epoch::FIRST,
                ends: BTreeMap::new(),
                restores: RestoreEpoch::ZERO,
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

    /// The storage has only the first `many` records, as a copy from before.
    pub(super) fn set_back_to(&self, many: usize) {
        self.server().rows.truncate(many);
    }

    /// The operator signs that the storage was set back.
    pub(super) fn announce_a_restore(&self) {
        let mut lists = self.lists();
        lists.restores = RestoreEpoch::new(lists.restores.get() + 1);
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
        let mut lines = Lines::new(SPACE, LOG, BeforeRecord::First);
        for shown in &self.server().rows {
            lines.take(shown.number, shown.time, shown.record.clone(), None).expect("the server has a log");
        }
        lines.end()
    }

    /// The device of this person puts the records behind the last pack up to `through` into a new one, and the server drops them.
    pub(super) fn tidy_up(self: &Arc<Room>, by: u8, through: u64) {
        let through = RecordNumber::new(through).expect("a record");
        let device = self.device(by);
        let mut lines = Lines::new(SPACE, LOG, BeforeRecord::First);
        let (mut rows, mut from) = (Vec::new(), BeforeRecord::First);
        let last_pack = self.server().in_packs;
        for shown in self.rows() {
            lines.take(shown.number, shown.time, shown.record.clone(), None).expect("the server has a log");
            let place = lines.end().expect("a record was taken");
            if last_pack.is_some_and(|last| shown.number <= last) {
                from = BeforeRecord::At { place };
            } else if shown.number <= through {
                rows.push(LoggedRecord { seq: shown.number, at: shown.time, running: place.running, record: shown.record });
            }
        }
        let bytes = write_pack(from, &rows).expect("the records make a pack");
        let pack = PackId::from_bytes([u8::try_from(through.get()).expect("a small number"); 16]);
        let last = rows.last().expect("there are records");
        let tidy = TidyUp {
            pack,
            from,
            through: RecordPlace { number: last.seq, running: last.running },
            count: u64::try_from(rows.len()).expect("a small number"),
            instead_of: None,
        };
        let me = device.knows(HowNew::Now).and_then(|knows| knows.me()).expect("the device is in the lists");
        let before = lines.end().map_or(BeforeRecord::First, |place| BeforeRecord::At { place });
        let text = RecordText {
            space: SPACE,
            log: azlin_sync_node::WhichLog::Named { log: LOG },
            author: azlin_sync_node::RecordAuthor::Device(me),
            key_epoch: Epoch::FIRST,
            before,
            what: What::TidyUp(tidy),
        };
        let bytes_of_text = text.to_bytes().expect("the text has its form");
        let signed = device.signer().sign(&LOG_RECORD_V2, &bytes_of_text, &mut azlin_seams::OsEntropy).expect("the device signs");
        let record = SignedRecord::new(text, signed.as_bytes().to_vec(), Vec::new()).expect("a record");
        let mut server = self.server();
        server.put(record);
        server.packs.insert(pack, bytes);
        server.in_packs = Some(through);
    }

    /// The storage loses the pack that ends with this record.
    pub(super) fn lose_pack(&self, through: u64) {
        let pack = PackId::from_bytes([u8::try_from(through).expect("a small number"); 16]);
        self.server().packs.remove(&pack);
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
        let number = self.rows.last().map_or(RecordNumber::FIRST, |last| last.number.next().expect("a small number"));
        self.rows.push(Shown { number, time: Stamp::from_secs(1_800_000_000 + number.get()), record });
        number
    }

    fn records(&mut self, from: RecordNumber) -> Part {
        if from == RecordNumber::FIRST {
            self.read_from_the_beginning += 1;
        }
        if let Some(through) = self.in_packs.filter(|through| from <= *through) {
            return Part::InPacks { through };
        }
        let shown = self.rows.iter().filter(|row| row.number >= from && !self.hidden.contains(&row.number.get()));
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

    fn records(&self, _space: SpaceId, _log: LogName, from: RecordNumber) -> std::result::Result<Part, NoAnswer> {
        Ok(self.0.server().records(from))
    }

    fn ends(&self, _space: SpaceId, _epoch: Epoch) -> std::result::Result<Option<Signed<SignedEnds>>, NoAnswer> {
        Ok(None)
    }

    fn pack(&self, _space: SpaceId, pack: PackId) -> std::result::Result<Option<Vec<u8>>, NoAnswer> {
        Ok(self.0.server().packs.get(&pack).cloned())
    }
}

impl NoRoom<'_> {
    /// The storage refuses a record under an old key, and one of somebody who may not write.
    fn append_now(&self, record: &SignedRecord) -> std::result::Result<RecordNumber, NoAnswer> {
        if record.text().key_epoch != self.0.lists().newest {
            return Err(NoAnswer::Asked(refused()));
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

    fn records(&self, space: SpaceId, log: LogName, from: RecordNumber) -> std::result::Result<Part, NoAnswer> {
        NoRoom(&self.0).records(space, log, from)
    }

    fn ends(&self, space: SpaceId, epoch: Epoch) -> std::result::Result<Option<Signed<SignedEnds>>, NoAnswer> {
        NoRoom(&self.0).ends(space, epoch)
    }

    fn pack(&self, space: SpaceId, pack: PackId) -> std::result::Result<Option<Vec<u8>>, NoAnswer> {
        NoRoom(&self.0).pack(space, pack)
    }
}

pub(super) fn person(number: u8) -> Person {
    Person::new(number).expect("a key from a seed")
}

/// The entry of a made-up list with this number.
fn place(number: u64) -> Place {
    let [low, ..] = number.to_le_bytes();
    Place {
        seq: at(number, 0).space_chain,
        hash: Hash48::from_bytes([low | 0x80; 48]),
        restores: RestoreEpoch::ZERO,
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
                position: Position { space_chain: place(lists.end), team_log: place(1) },
            },
            end: lists.end,
            keys: lists.keys.clone(),
            newest: lists.newest,
            ends: lists.ends.clone(),
            restores: lists.restores,
        }))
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
    restores: RestoreEpoch,
}

impl Knows for Told {
    fn members(&self) -> &dyn Members {
        &self.people
    }

    fn fits(&self, at: &Position) -> Fits {
        let number = at.space_chain.seq.get();
        if number > self.end {
            Fits::NotReadYet
        } else if at.space_chain == place(number) {
            Fits::Same
        } else {
            Fits::OtherHash
        }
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
        Stamp::from_secs(1_800_000_000)
    }

    fn restores(&self) -> RestoreEpoch {
        self.restores
    }
}

/// The texts of messages that are not in the log yet.
pub(super) fn texts_of(own: &[Own]) -> Vec<&str> {
    own.iter().map(|own| own.text.as_str()).collect()
}
