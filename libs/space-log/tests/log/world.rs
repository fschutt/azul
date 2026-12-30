//! One space, three people and the restores that were announced.

use azlin_chain::{
    verify_record, LogEnd, RestoreNotice, RestoreRecord, RestoreRefusal, RestoreRow, RestoreRows,
    RestoreTrust, VerifiedRestore,
};
use azlin_known::Read;
use azlin_seams::{RestoreEpoch, SpaceId, Stamp};
use azlin_space_log::testkit::{at, Log, People, Person};
use azlin_space_log::{
    check, Body, Checked, Entries as _, EntryNumber, EntryRef, KeyChange, NotTaken, Place, Refusal,
    ShownHead, Space, Taken, UpTo, Waits,
};

/// The space of every test.
pub const SPACE: u8 = 7;

/// Anna and Bob may write from the beginning. Carl is known in the team and may not write here.
pub struct World {
    pub anna: Person,
    pub bob: Person,
    pub carl: Person,
    pub people: People,
    pub log: Log,
    pub place: Place,
    pub restores: Vec<VerifiedRestore>,
    pub waits: Waits,
}

/// The signature of an announcement is a matter of libs/chain. Here it is always good.
struct Announced;

impl RestoreTrust for Announced {
    fn check(&self, _: &RestoreRecord) -> Result<(), RestoreRefusal> {
        Ok(())
    }
}

/// An announced restore that set the space with this number back to an entry.
pub fn restored_to(space: u8, epoch: u64, entry: &EntryRef) -> VerifiedRestore {
    let end = LogEnd::Entry {
        number: entry.number().get().try_into().unwrap(),
        hash: entry.hash(),
    };
    restore(space, epoch, end)
}

/// An announced restore that set the space with this number back to the time before its first entry.
pub fn restored_to_the_beginning(space: u8, epoch: u64) -> VerifiedRestore {
    restore(space, epoch, LogEnd::Empty)
}

fn restore(space: u8, epoch: u64, end: LogEnd) -> VerifiedRestore {
    let space = SpaceId::from_bytes([space; 16]);
    let rows = RestoreRows::new([RestoreRow::Log {
        space,
        end,
        before: RestoreEpoch::ZERO,
    }])
    .unwrap();
    let at = Stamp::from_secs(1_800_000_000);
    let notice = RestoreNotice {
        record: rows.record(RestoreEpoch::new(epoch), at).unwrap(),
        rows: rows.show(|_| true).unwrap(),
    };
    verify_record(&notice, &Announced).unwrap()
}

pub fn number(number: u64) -> EntryNumber {
    EntryNumber::new(number).unwrap()
}

impl World {
    pub fn new() -> World {
        let (anna, bob, carl) = (
            Person::new(1).unwrap(),
            Person::new(2).unwrap(),
            Person::new(3).unwrap(),
        );
        let mut people = People::default();
        people.let_in(&anna, 0);
        people.let_in(&bob, 0);
        people.let_in(&carl, u64::MAX);
        World {
            anna,
            bob,
            carl,
            people,
            log: Log::new(SPACE),
            place: Place::OneAfterTheOther,
            restores: Vec::new(),
            waits: Waits::new(),
        }
    }

    /// Anna writes so many entries on top of the newest one.
    pub fn anna_writes(&mut self, entries: usize) -> EntryRef {
        for _ in 0..entries {
            let body = self.log.change(&self.anna);
            self.log.add(&self.anna, &body).unwrap();
        }
        *self.log.newest().unwrap()
    }

    /// Anna writes a change after a hand was put to it.
    pub fn anna_writes_with(&mut self, change: impl FnOnce(&mut Body)) -> EntryRef {
        let mut body = self.log.change(&self.anna);
        change(&mut body);
        self.log.add(&self.anna, &body).unwrap()
    }

    /// Bob writes a change after a hand was put to it.
    pub fn bob_writes_with(&mut self, change: impl FnOnce(&mut Body)) -> EntryRef {
        let mut body = self.log.change(&self.bob);
        change(&mut body);
        self.log.add(&self.bob, &body).unwrap()
    }

    /// Bob is taken out at place 7 of the member list, and the new key at place 8 names this entry.
    pub fn bob_is_out_and_the_new_key_names(&mut self, named: &EntryRef) {
        self.people.take_out(&self.bob, 7);
        self.people.new_key(second_key(UpTo::Entry(named.point)));
    }

    /// The head that a server shows for an entry when all is as it should be.
    pub fn head_of(&self, entry: &EntryRef) -> ShownHead {
        self.head(entry.number().get(), 0, entry)
    }

    pub fn head(&self, number: u64, restores: u64, entry: &EntryRef) -> ShownHead {
        ShownHead::from_server(
            self::number(number),
            RestoreEpoch::new(restores),
            &entry.to_head_value(),
        )
        .unwrap()
    }

    /// Calls `with` with the space as the device knows it.
    pub fn in_space<T>(&self, with: impl FnOnce(Space<'_>) -> T) -> T {
        let restores: Vec<&VerifiedRestore> = self.restores.iter().collect();
        with(Space {
            id: self.log.space(),
            place: self.place,
            members: &self.people,
            lists: &self.people,
            restores: &restores,
            waits: &self.waits,
        })
    }

    /// What a device makes of a head.
    pub fn look_at(&self, head: &ShownHead) -> Result<Taken, NotTaken> {
        let opened = self.log.opened(head.entry());
        let opened = opened.as_ref().map(Vec::as_slice);
        self.in_space(|space| check(opened, &space, head))
    }

    /// What a device makes of an entry under its own number.
    pub fn look(&self, entry: &EntryRef) -> Result<Taken, NotTaken> {
        self.look_at(&self.head_of(entry))
    }

    /// An entry that every device takes.
    pub fn taken(&self, entry: &EntryRef) -> Checked {
        match self.look(entry) {
            Ok(Taken::Newest(entry)) => entry,
            other => panic!("entry {} was not taken: {other:?}", entry.number()),
        }
    }
}

/// The second key of the space: at place 8 of the member list, after the log had come so far.
pub fn second_key(after: UpTo) -> KeyChange {
    KeyChange {
        epoch: azlin_seams::Epoch::new(2).unwrap(),
        at: at(8, 0),
        after,
    }
}

/// The refusal of a head or an entry that has to be refused.
pub fn refused(answer: Result<Taken, NotTaken>) -> Refusal {
    match answer {
        Err(NotTaken::Refused(why)) => why,
        other => panic!("it was not refused: {other:?}"),
    }
}

/// The answer to bytes that nobody could fetch.
pub const NOTHING: Read<&[u8]> = Read::NotThere;
