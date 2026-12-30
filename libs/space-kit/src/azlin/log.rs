//! A log of a space on an Azlin storage: the messages of a conversation, the changes of a project.
//!
//! A server numbers the records and gives them out. What they say, who wrote them and whether they count is found out here, from the signed bytes and the
//! signed lists. The rules:
//!
//! 1. No record is passed over without a word ([`Seen::lines`], [`Trouble`]). When the author of a record had read others before it than this device, the
//!    device reads the whole log once more, and says so when that does not settle it.
//! 2. A message of this device is not lost ([`AzlinLog::post`]). It waits here until this device has read it in the log. When the storage was set back to an
//!    older copy, the device writes its own messages again at the end.
//! 3. A message whose key is missing says that, and never "no text" ([`Says::KeyIsMissing`]).
//! 4. A newer state never gives way to an older one. When a server shows other records than before, another server is asked, up to three of them. When all
//!    say the same, the records that were read stay, and a person hears of it. The only way back is a restore that the operator has signed.
//!
//! Example: Anna's laptop has read up to 57. All servers show it 40 records, with another one at 41. The laptop shows its 57 records, says that the storage shows
//! other ones, and writes nothing. It is another matter when the number of the new record 41 names a restore, and the laptop has read the signed record of
//! this restore. Then it takes the 40, writes the three messages of Anna behind 40 once more, and names the others that are gone, so their authors can be asked.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use azlin_chain::{Restores, VerifiedRestore};
use azlin_known::{Read, Why as NotRead};
use azlin_regbase::{LogName, RecordNumber, RecordPlace};
use azlin_seams::{hash48, DeviceId, Epoch, Hash48, OsEntropy, RestoreEpoch, SpaceId, Stamp};
use azlin_space_log::Writer;
use azlin_sync_node::{
    BeforeFits, BeforeRecord, DeviceAuthor, NotInThisLog, NotSetBack, ReadUpTo, RecordAuthor, RecordText, SignedRecord, Stands as Stood, What, WhichLog, LOG_RECORD_V2,
};
use azul_storage::DriveError;

use super::{
    became::{became, Became},
    fetch::{Followed, Of, Reached},
    judge::{author_of, Wait},
    known::{Home, HowNew, Knows},
    lines::{heard, By, Line, Lines, NoKey, Says},
    note::{Folder, OwnNote, Restored},
    own::{Changed, Entry, Own, OwnState, Queue, Step, TakenBack},
    text::{MessageId, SealedFor, Stands, Words},
    way::{Asked, NoAnswer, Next},
};
use crate::{
    log::Written,
    util::{corrupt, crypto, denied, now, Result},
};

/// So often a device reads the whole log once more in one run of the program because of the records of one other device. Whoever writes invented places keeps
/// nobody busy with that.
const READ_ANEW_MOST: usize = 3;
/// What the marks of the lines are hashed for ([`Said::mark`]).
const COUNTED: &str = "azlin 2026-12 the lines of a log that count v1";

/// What a person has to hear about a log, besides its lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// From this number on the storage shows other records than the ones that this device has read, and nobody has signed a reason. The lines are the ones
    /// from before. Nothing is written into the log until the storage shows the same ones again, or its operator announces that it was set back.
    OtherRecords { from: RecordNumber },
    /// The storage shows this record and not the one before it. The places of a log have no gap, so it hides one. The lines end before the gap.
    LeftOut { at: RecordNumber },
    /// The storage says that it was set back by this restore, and this device has not got the signed record of it. Without that nobody knows whether it is true.
    /// The lines are the ones from before.
    RestoreNotRead { restore: RestoreEpoch },
    /// A server shows the old record `first` a second time, under a new number. It counts once. Example: "yes, please pay" of last week again today.
    ShownAgain { at: RecordNumber, first: RecordNumber },
    /// Whoever wrote this record had read other ones before it, also after this device has read the whole log once more. Somebody was shown another
    /// conversation, or he has invented it.
    ReadOtherwise { at: RecordNumber, by: By },
    /// The storage has lost the older records up to this one: they are in a pack that it does not have.
    OlderAreGone { through: RecordNumber },
    /// The storage was set back to a copy. These lines had been there after it.
    SetBack { gone: Vec<Line> },
    /// The own messages that had not been sent could not be read from the disk. The file is kept here.
    OwnNotRead { kept: PathBuf },
    /// The disk of this device does not take what was read. The next start of the program reads it again.
    NotKept(DriveError),
}

/// A line for a program that works the log off in its order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    /// Its place in the log, from 1 on. The numbers go up and leave some out. After a restore of the storage another line can have the same one, and then
    /// `mark` is another one too.
    pub number: u64,
    /// The mark of all lines that count on this device, up to and with this one. A program that keeps the number and the mark of its last line, and reads from
    /// that number on, sees whether what it has worked off is still the log. Example: Bob is taken out, and his line 6 counts no more. Then line 7 has another
    /// mark, and the program works the log off from its beginning.
    pub mark: String,
    /// When the storage took it, as a server says, in seconds since 1970.
    pub taken: u64,
    /// When it was written, in seconds since 1970, by the clock of the device that wrote it.
    pub at: u64,
    pub by: By,
    pub text: String,
}

/// A part of a log for such a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub lines: Vec<Said>,
    pub then: Then,
}

/// What comes behind a part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Then {
    /// Nothing yet.
    End,
    /// The next question begins with this number.
    From(u64),
    /// Nobody can say yet what this line says or whether it counts. What is behind it may depend on it, so the part ends here. The next question begins with this
    /// number. Example: the line takes the task 7 out of a project, and the key to read it is on its way. Nobody works on with the task 7 as if it were there.
    HeldUp { number: u64, why: HeldUp },
}

/// Why a program cannot go on behind a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldUp {
    /// The key of the line is on its way: another device of the space hands it on as soon as it is awake.
    KeyOnItsWay { epoch: Epoch },
    /// This device never gets the key. The space shows nobody what was written before they came in. A program for which older lines change nothing in the newer
    /// ones goes on behind this one.
    KeyNeverHere { epoch: Epoch },
    /// Nobody can say yet whether the line counts.
    NotYet(Wait),
}

impl fmt::Display for HeldUp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HeldUp::KeyOnItsWay { epoch } => write!(f, "key {epoch} is on its way to this device"),
            HeldUp::KeyNeverHere { epoch } => write!(f, "it was written before this account came into the space, and key {epoch} is not shown to it"),
            HeldUp::NotYet(wait) => wait.fmt(f),
        }
    }
}

/// Whether the own messages went out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sending {
    /// Whatever was there to send went out.
    Done,
    /// They wait, for this reason. The next look sends them.
    Waits(DriveError),
}

/// A log as one look at the storage has found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// Every place of the log.
    pub lines: Vec<Line>,
    /// The messages of this device that are not in the log yet. They stand behind the lines.
    pub own: Vec<Own>,
    pub sending: Sending,
    /// The number up to which another device has read the log, by its own signature. The own messages up to there have arrived. `None`: nobody has written
    /// since.
    pub heard: Option<RecordNumber>,
    pub troubles: Vec<Trouble>,
}

/// A log of a space on an Azlin storage. See the top of this file.
pub struct AzlinLog {
    home: Arc<dyn Home>,
    space: SpaceId,
    log: LogName,
    folder: Folder,
    /// Held while somebody looks, so two looks do not ask for the same.
    reading: Mutex<Reading>,
    /// Held only for a moment: a person writes the next message while a look waits for the network.
    own: Mutex<OwnNote>,
}

struct Reading {
    lines: Lines,
    on_disk: OnDisk,
    /// How often the whole log was read once more because of the records of a device.
    read_anew: BTreeMap<DeviceId, usize>,
    /// The records for which the lists were read at once, because a key or an entry was missing. Afterwards they are asked again with everything else.
    asked_for: BTreeSet<RecordNumber>,
    gone: Vec<Line>,
    /// Troubles that stay for this run of the program.
    kept: Vec<Trouble>,
    /// The servers that were doubted in this look.
    asked: Asked,
}

/// What the disk has of the lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OnDisk {
    /// The first ones, so many, and nothing else.
    First(usize),
    /// So many of these, and behind them records of the log as it was before a restore.
    ThenOthers(usize),
}

/// A record that this device wants to write, or the reason why it may not.
enum Made {
    Record(Box<SignedRecord>),
    NoRight,
}

impl AzlinLog {
    /// `of_the_space`: the folder of this device for the space alone. Nothing is asked over the network.
    ///
    /// # Errors
    ///
    /// The disk cannot be read.
    pub(crate) fn open(home: Arc<dyn Home>, log: LogName, of_the_space: Option<&Path>) -> Result<AzlinLog> {
        let space = home.space();
        let folder = Folder::new(of_the_space, space, log);
        let mut kept = Vec::new();
        let nothing = || OwnNote { queue: Queue::default(), restored: ReadUpTo::BEGIN.into() };
        let own = match folder.own() {
            Read::Known(own) => own,
            Read::NotThere => nothing(),
            Read::NotKnown(NotRead::Unreadable | NotRead::TooLong { .. }) => {
                kept.push(Trouble::OwnNotRead { kept: folder.put_aside(now())? });
                nothing()
            }
            Read::NotKnown(why @ (NotRead::Refused | NotRead::Failed(_) | NotRead::Ended { .. } | NotRead::NoAnswer)) => return Err(DriveError::Io(why.to_string())),
        };
        let mut lines = folder.rows(&home.restores());
        lines.comes_after(own.restored.restore, own.restored.since);
        let reading = Reading {
            on_disk: OnDisk::First(lines.rows().len()),
            lines,
            read_anew: BTreeMap::new(),
            asked_for: BTreeSet::new(),
            gone: Vec::new(),
            kept,
            asked: Asked::default(),
        };
        Ok(AzlinLog {
            home,
            space,
            log,
            folder,
            reading: Mutex::new(reading),
            own: Mutex::new(own),
        })
    }

    /// Takes a message of a person. It goes out with the next look, and it stays here until this device has read it in the log. It is on the disk when this
    /// comes back, also without a network.
    ///
    /// # Errors
    ///
    /// The text is too long, or the disk did not take it. Then it is not here, and the person has to hear that.
    pub fn post(&self, text: &str) -> Result<MessageId> {
        Words::check(text)?;
        let id = MessageId::draw()?;
        let mut own = self.own();
        let mut queue = own.queue.clone();
        queue.push(id, now(), text.to_string());
        self.folder.write_own(&queue, own.restored)?;
        own.queue = queue;
        Ok(id)
    }

    /// The own messages that are not in the log yet, without a question over the network. Also for somebody who was taken out of the space.
    #[must_use]
    pub fn waiting(&self) -> Vec<Own> {
        self.own().queue.shown()
    }

    /// Takes a message out that was not sent.
    ///
    /// # Errors
    ///
    /// The disk did not take it. Then the message is still here.
    pub fn take_back(&self, id: MessageId) -> Result<TakenBack> {
        let mut own = self.own();
        let mut queue = own.queue.clone();
        let taken = queue.take_back(id);
        match &taken {
            TakenBack::Text(_) => {
                self.folder.write_own(&queue, own.restored)?;
                own.queue = queue;
            }
            TakenBack::MayBeThere | TakenBack::NotHere => {}
        }
        Ok(taken)
    }

    /// Reads what is new, and sends what waits.
    ///
    /// # Errors
    ///
    /// The storage or the signed lists could not be read. What an earlier look has found still holds, and [`AzlinLog::waiting`] says which messages were not sent.
    pub fn look(&self) -> Result<Seen> {
        let mut reading = self.reading();
        let reading = &mut *reading;
        reading.asked = Asked::default();
        let mut reached = self.read_on(reading)?;
        let (mut knows, mut lines) = self.judged(reading)?;
        self.settle(reading, &lines, knows.as_ref())?;
        let is_another_log = match reached {
            Reached::Others { .. } | Reached::LeftOut { .. } | Reached::NoRecord { .. } => is_whole(reached),
            // The next line of this device names the last record that it has read. That is right too when older ones are missing.
            Reached::ToTheEnd | Reached::Behind | Reached::NoPack { .. } => Ok(()),
        };
        let sending = match is_another_log {
            Err(why) => Sending::Waits(why),
            Ok(()) => {
                let to_send = self.own().queue.to_send(reading.lines.rows());
                let is_nothing = to_send.is_empty();
                let sending = self.send(to_send, reading.lines.before(), &knows)?;
                if !is_nothing {
                    // They were sent. When the log cannot be read now, the lines are the ones from before, and the next look reads it.
                    if let Ok(now) = self.read_on(reading) {
                        reached = now;
                    }
                    (knows, lines) = self.judged(reading)?;
                    self.settle(reading, &lines, knows.as_ref())?;
                }
                sending
            }
        };
        let mut troubles = reading.kept.clone();
        troubles.extend(self.keep(reading).err().map(Trouble::NotKept));
        troubles.extend(reading.troubles(reached, &lines));
        let own = self.own().queue.shown();
        let is_all_sent = own.iter().all(|own| own.state == OwnState::NotSent);
        let sending = if is_all_sent { Sending::Done } else { sending };
        let heard = heard(&lines, reading.lines.rows(), &knows.me()?.device);
        Ok(Seen { lines, own, sending, heard, troubles })
    }

    /// A person has read [`Trouble::OlderAreGone`] and says that this device begins behind what is gone. The own messages that were not sent stay here.
    ///
    /// # Errors
    ///
    /// The disk did not take it.
    pub fn begin_anew(&self) -> Result<()> {
        let mut reading = self.reading();
        let nothing = reading.lines.anew();
        self.folder.write_rows(&nothing, 0)?;
        reading.lines = nothing;
        reading.on_disk = OnDisk::First(0);
        Ok(())
    }

    /// Adds a text of a program, on the condition that the last record of the log is the one with the number `after` (0: that there is none). So a program that
    /// has decided something by the log writes only when nobody was faster. The text is not kept here: after [`Written::Unsure`] the program looks again.
    pub fn add(&self, text: &str, after: u64) -> Written {
        self.write(text, Stands::RightBehind, Some(after))
    }

    /// Adds a text of a program, wherever it comes to stand. For one of a person take [`AzlinLog::post`].
    pub fn append(&self, text: &str) -> Written {
        self.write(text, Stands::Anywhere, None)
    }

    fn write(&self, text: &str, stands: Stands, after: Option<u64>) -> Written {
        let mut reading = self.reading();
        reading.asked = Asked::default();
        match self.write_now(&mut reading, text, stands, after) {
            Ok(written) => written,
            Err(why) => Written::unsent(why),
        }
    }

    /// An error is one from before the text was sent.
    fn write_now(&self, reading: &mut Reading, text: &str, stands: Stands, after: Option<u64>) -> Result<Written> {
        Words::check(text)?;
        is_whole(self.read_on(reading)?)?;
        let end = reading.lines.end().map_or(0, |end| place_in(end.number));
        if after.is_some_and(|after| after != end) {
            return Ok(Written::Theirs);
        }
        let mut knows = self.home.knows(HowNew::Minutes)?;
        let words = Words { id: MessageId::draw()?, stands, at: now(), text: text.to_string() };
        let mut is_again = false;
        let (record, number) = loop {
            let Made::Record(record) = self.make(&words, reading.lines.before(), knows.as_ref())? else {
                return Ok(Written::Refused(no_right()));
            };
            match became(self.home.way().append(&record)) {
                Became::There { number } => break (record, number),
                // Whatever the program has decided by the lists may be wrong now.
                Became::ListsWentOn(_) if stands == Stands::RightBehind => {
                    self.home.knows(HowNew::Now)?;
                    return Ok(Written::Theirs);
                }
                Became::ListsWentOn(why) if is_again => return Ok(Written::NotReached(why)),
                Became::ListsWentOn(_) => (is_again, knows) = (true, self.home.knows(HowNew::Now)?),
                Became::NoRight => return Ok(Written::Refused(no_right())),
                Became::NobodyKnows(why) => return Ok(Written::Unsure { number: end.saturating_add(1), why }),
                Became::NotDone(why) => return Ok(Written::NotReached(why)),
            }
        };
        Ok(self.found(reading, &record, number))
    }

    /// Reads a record in the log that a server says is there.
    fn found(&self, reading: &mut Reading, record: &SignedRecord, number: RecordNumber) -> Written {
        let unsure = |why| Written::Unsure { number: place_in(number), why };
        let lines = match self.read_on(reading).and_then(|_| self.judged(reading)) {
            Ok((_, lines)) => lines,
            Err(why) => return unsure(why),
        };
        let mut both = reading.lines.rows().iter().zip(&lines);
        let Some((_, line)) = both.find(|(row, _)| row.record.text_bytes() == record.text_bytes()) else {
            return unsure(DriveError::Transport(String::from("the storage says that the line is there, and does not show it yet")));
        };
        let number = place_in(line.place.number);
        match &line.says {
            Says::Text { .. } | Says::KeyIsMissing { .. } => match self.keep(reading) {
                Ok(()) => Written::Done(number),
                Err(why) => Written::Unnoted { number, why },
            },
            Says::Twice { first } => Written::Done(place_in(*first)),
            Says::TooLate => Written::Theirs,
            Says::DoesNotCount(_) => Written::Refused(no_right()),
            Says::NotYet(wait) => unsure(DriveError::Transport(wait.to_string())),
            Says::CannotBeRead(_) | Says::TidyUp => Written::Refused(corrupt("a log of the space", "a line that was just written cannot be read")),
        }
    }

    /// Reads the log on to its end, and follows each restore whose signed record this device has.
    fn read_on(&self, reading: &mut Reading) -> Result<Reached> {
        let mut how = HowNew::Minutes;
        loop {
            let knows = self.home.knows(how)?;
            let restores = self.home.restores();
            let mut followed = self.to_the_end(&mut reading.lines, &mut reading.asked, &restores, knows.as_ref())?;
            if followed == Followed::Reached(Reached::Behind) {
                followed = self.where_it_ends(&reading.lines, &restores)?;
            }
            reading.lines.have_come(self.home.time());
            match followed {
                // The record of the restore can have come since the lists were read. All servers were asked, so each of them is asked again.
                Followed::Reached(Reached::NoRecord { .. }) if how == HowNew::Minutes => {
                    how = HowNew::Now;
                    reading.asked = Asked::default();
                }
                Followed::Reached(reached) => return Ok(reached),
                Followed::SetBack(back) => {
                    let mut fresh = reading.lines.clone();
                    fresh.set_back(back).map_err(|why| corrupt("a log of the space", why.to_string()))?;
                    self.go_over(reading, fresh, knows.as_ref())?;
                }
                Followed::ReadAnew => {
                    let fresh = self.whole(&reading.lines, &mut reading.asked, &restores, knows.as_ref())?;
                    self.go_over(reading, fresh, knows.as_ref())?;
                }
            }
        }
    }

    /// Reads on. When a server shows something that cannot be right, what it has shown is forgotten, and another one is asked.
    fn to_the_end(&self, lines: &mut Lines, asked: &mut Asked, restores: &Restores, knows: &dyn Knows) -> Result<Followed> {
        let of = Of { way: self.home.way(), space: self.space, log: self.log, restores, knows };
        loop {
            let had = lines.had();
            let followed = match of.follow(lines, asked) {
                Ok(followed) => followed,
                Err(why @ NoAnswer::Odd(_)) => {
                    lines.go_back_to(had, restores);
                    match asked.doubt() {
                        Next::AnotherServer => continue,
                        Next::Nobody => return Err(why.into()),
                    }
                }
                // What came before the network went away was no lie.
                Err(why @ (NoAnswer::Asked(_) | NoAnswer::Here(_))) => return Err(why.into()),
            };
            match followed {
                Followed::SetBack(_) | Followed::ReadAnew | Followed::Reached(Reached::ToTheEnd | Reached::Behind) => return Ok(followed),
                Followed::Reached(Reached::Others { .. } | Reached::LeftOut { .. } | Reached::NoRecord { .. }) => {
                    lines.go_back_to(had, restores);
                    match asked.doubt() {
                        Next::AnotherServer => {}
                        Next::Nobody => return Ok(followed),
                    }
                }
                Followed::Reached(Reached::NoPack { through }) => match asked.doubt() {
                    Next::AnotherServer => {}
                    // A device that has nothing yet begins behind what is gone, and says so.
                    Next::Nobody if lines.rows().is_empty() && lines.begin() == BeforeRecord::First => *lines = Lines::new(self.space, self.log, ReadUpTo::at(through)),
                    Next::Nobody => return Ok(followed),
                },
            }
        }
    }

    /// A server has not got the last record that is here. Either it is behind the others, or the storage was set back and nobody has written into this log
    /// since. The signed table with the ends of the logs says which of the two it is.
    fn where_it_ends(&self, lines: &Lines, restores: &Restores) -> Result<Followed> {
        let behind = Ok(Followed::Reached(Reached::Behind));
        let newest = restores.of_the_storage().next_back().filter(|newest| newest.epoch() > lines.up_to().restore);
        let Some(restored) = newest.map(VerifiedRestore::at) else {
            return behind;
        };
        // A table from before the restore names records that are gone. So a server could keep them alive here with an old one.
        let Some(ends) = self.home.way().ends_now(self.space)?.filter(|ends| ends.at > restored) else {
            return behind;
        };
        let end = ends.end(&self.log).map_or(BeforeRecord::First, |place| BeforeRecord::At { place });
        let from = match end {
            BeforeRecord::At { place } => place.number,
            BeforeRecord::First => RecordNumber::FIRST,
        };
        match lines.ends_at(end, restores) {
            Ok(back) => Ok(Followed::SetBack(back)),
            Err(NotSetBack::NotRead) => Ok(Followed::Reached(Reached::Others { from })),
            Err(NotSetBack::Record(NotInThisLog::ReadAnew)) => Ok(Followed::ReadAnew),
            Err(NotSetBack::Record(NotInThisLog::RestoreNotRead { restore })) => Ok(Followed::Reached(Reached::NoRecord { restore })),
            // Somebody has written since the restore, and this server does not show it. Another one does.
            Err(NotSetBack::NoRestore | NotSetBack::ReadOn | NotSetBack::Record(_)) => behind,
        }
    }

    /// Goes over to the log as a signed restore has left it.
    fn go_over(&self, reading: &mut Reading, fresh: Lines, knows: &dyn Knows) -> Result<()> {
        let gone = self.change_to(reading, fresh, knows)?;
        reading.gone.extend(gone);
        // First the lines and then the number of the restore. The other way round, a power cut in between would leave the former lines on the disk with
        // the word that they are the ones after the restore.
        self.keep(reading)?;
        let restored = Restored::from(reading.lines.up_to());
        // The own messages behind the restore are in the queue now, and both are written together.
        let mut own = self.own();
        self.folder.write_own(&own.queue, restored)?;
        own.restored = restored;
        Ok(())
    }

    /// The log as the storage has it, from its first record on.
    fn whole(&self, lines: &Lines, asked: &mut Asked, restores: &Restores, knows: &dyn Knows) -> Result<Lines> {
        let mut fresh = lines.anew();
        match self.to_the_end(&mut fresh, asked, restores, knows)? {
            Followed::Reached(Reached::ToTheEnd) => {
                fresh.have_come(self.home.time());
                Ok(fresh)
            }
            Followed::Reached(reached) => is_whole(reached).and(Err(contradicts())),
            Followed::SetBack(_) | Followed::ReadAnew => Err(contradicts()),
        }
    }

    /// Goes over to another state of the log. The own messages that it does not have go into the queue, and are on the disk before the former state is left. The
    /// answer is the lines of the others that it does not have.
    fn change_to(&self, reading: &mut Reading, fresh: Lines, knows: &dyn Knows) -> Result<Vec<Line>> {
        let me = knows.me()?.device;
        let same = fresh.same_as(&reading.lines);
        let said = reading.lines.say(knows);
        let (mut mine, mut gone) = (Vec::new(), Vec::new());
        for (row, line) in reading.lines.rows().iter().zip(said).skip(same) {
            let is_mine = matches!(line.by, By::Device { device, .. } if device == me);
            match (&line.says, row.words_for_anywhere()) {
                (Says::Text { .. }, Some(words)) if is_mine => mine.push((words.id, words.at, words.text.clone())),
                (Says::Text { .. } | Says::KeyIsMissing { .. } | Says::NotYet(_), _) => gone.push(line),
                (Says::Twice { .. } | Says::TooLate | Says::TidyUp | Says::CannotBeRead(_) | Says::DoesNotCount(_), _) => {}
            }
        }
        let mut own = self.own();
        let mut queue = own.queue.clone();
        queue.put_before(mine);
        self.folder.write_own(&queue, own.restored)?;
        own.queue = queue;
        reading.on_disk = match reading.on_disk {
            OnDisk::First(there) | OnDisk::ThenOthers(there) => OnDisk::ThenOthers(there.min(same)),
        };
        reading.lines = fresh;
        Ok(gone)
    }

    /// What each line says, after everything was asked for that is missing.
    fn judged(&self, reading: &mut Reading) -> Result<(Arc<dyn Knows>, Vec<Line>)> {
        let mut knows = self.home.knows(HowNew::Minutes)?;
        let mut lines = reading.lines.say(knows.as_ref());
        let behind: BTreeSet<RecordNumber> = lines.iter().filter(|line| needs_new_lists(line)).map(|line| line.place.number).collect();
        if !behind.is_subset(&reading.asked_for) {
            reading.asked_for.extend(behind);
            knows = self.home.knows(HowNew::Now)?;
            lines = reading.lines.say(knows.as_ref());
        }
        let mut asked: BTreeSet<Epoch> = BTreeSet::new();
        // With each table that comes a line can need the one of another key.
        while let Some(epoch) = lines.iter().filter_map(missing_ends).find(|epoch| !asked.contains(epoch)) {
            asked.insert(epoch);
            // drop: without the table these lines say that nobody knows yet whether they count, and the next look asks again
            drop(self.home.bring_ends(epoch));
            knows = self.home.knows(HowNew::Minutes)?;
            lines = reading.lines.say(knows.as_ref());
        }
        if self.read_anew(reading, &lines, knows.as_ref()) == Changed::Yes {
            lines = reading.lines.say(knows.as_ref());
        }
        Ok((knows, lines))
    }

    /// Whoever wrote a line that counts had read other records before it. Either a server has shown this device something false, or him. The log is read once
    /// more, and the one that fits what more authors have signed is kept.
    fn read_anew(&self, reading: &mut Reading, lines: &[Line], knows: &dyn Knows) -> Changed {
        let odd = |lines: &[Line]| -> BTreeSet<(DeviceId, RecordNumber)> { lines.iter().filter_map(read_otherwise).collect() };
        let there = odd(lines);
        let may_ask = |device: &DeviceId| reading.read_anew.get(device).is_none_or(|times| *times < READ_ANEW_MOST);
        let devices: BTreeSet<DeviceId> = there.iter().map(|(device, _)| *device).filter(may_ask).collect();
        if devices.is_empty() {
            return Changed::No;
        }
        // Not the server that has shown what is here. Without an answer the next look tries it once more.
        if reading.asked.doubt() == Next::Nobody {
            return Changed::No;
        }
        let Ok(mut fresh) = self.whole(&reading.lines, &mut reading.asked, &self.home.restores(), knows) else {
            return Changed::No;
        };
        for device in devices {
            *reading.read_anew.entry(device).or_default() += 1;
        }
        let is_as_long = fresh.begin() == reading.lines.begin() && fresh.end().map(|end| end.number) >= reading.lines.end().map(|end| end.number);
        if !is_as_long || odd(&fresh.say(knows)).len() >= there.len() {
            return Changed::No;
        }
        match self.change_to(reading, fresh, knows) {
            Ok(gone) => {
                reading.gone.extend(gone);
                Changed::Yes
            }
            Err(_) => Changed::No,
        }
    }

    /// Sends these messages in their order. An error is one of the disk: a message goes out only after this device has noted what it sends.
    fn send(&self, entries: Vec<Entry>, before: BeforeRecord, knows: &Arc<dyn Knows>) -> Result<Sending> {
        let mut knows = Arc::clone(knows);
        for Entry { id, at, text, step } in entries {
            let words = Words { id, stands: Stands::Anywhere, at, text };
            let mut made = match &step {
                Step::Sent(record) => Ok(Made::Record(record.clone())),
                Step::Waits | Step::NotSent => self.make(&words, before, knows.as_ref()),
            };
            let mut is_again = false;
            loop {
                let record = match made {
                    Ok(Made::Record(record)) => record,
                    Ok(Made::NoRight) => {
                        self.step(id, Step::NotSent)?;
                        break;
                    }
                    Err(why) => return Ok(Sending::Waits(why)),
                };
                self.step(id, Step::Sent(record.clone()))?;
                match became(self.home.way().append(&record)) {
                    Became::There { .. } => break,
                    Became::ListsWentOn(why) if is_again => {
                        self.step(id, Step::Waits)?;
                        return Ok(Sending::Waits(why));
                    }
                    Became::ListsWentOn(_) => {
                        is_again = true;
                        knows = match self.home.knows(HowNew::Now) {
                            Ok(knows) => knows,
                            Err(why) => return Ok(Sending::Waits(why)),
                        };
                        made = self.make(&words, before, knows.as_ref());
                    }
                    Became::NoRight => {
                        self.step(id, Step::NotSent)?;
                        break;
                    }
                    Became::NobodyKnows(why) => return Ok(Sending::Waits(why)),
                    Became::NotDone(why) => {
                        self.step(id, step)?;
                        return Ok(Sending::Waits(why));
                    }
                }
            }
        }
        Ok(Sending::Done)
    }

    /// The signed record with these words, sealed with the newest key.
    fn make(&self, words: &Words, before: BeforeRecord, knows: &dyn Knows) -> Result<Made> {
        let me: DeviceAuthor = knows.me()?;
        let (author, at) = author_of(&me);
        match knows.members().writer(&author, &at) {
            Read::Known(Writer::May(_)) => {}
            Read::Known(Writer::MayNot) => return Ok(Made::NoRight),
            Read::Known(Writer::NotYet { until }) => return Err(DriveError::Transport(Wait::Until(until).to_string())),
            Read::NotThere | Read::NotKnown(_) => return Err(DriveError::Transport(Wait::Lists.to_string())),
        }
        let key = knows.newest_key()?;
        let place = SealedFor { space: self.space, log: self.log, member: me.member, device: me.device };
        let text = RecordText {
            space: self.space,
            log: WhichLog::Named { log: self.log },
            author: RecordAuthor::Device(DeviceAuthor { key_epoch: key.epoch, ..me }),
            before,
            what: What::Message { sealed: words.seal(&key, &place)? },
        };
        let wrong = |why: &dyn std::fmt::Display| corrupt("a message", why.to_string());
        let bytes = text.to_bytes().map_err(|why| wrong(&why))?;
        let signed = self.home.signer().sign(&LOG_RECORD_V2, &bytes, &mut OsEntropy).map_err(|why| wrong(&why))?;
        let record = SignedRecord::new(text, signed.as_bytes().to_vec(), Vec::new()).map_err(|why| wrong(&why))?;
        Ok(Made::Record(Box::new(record)))
    }

    /// Notes how far a message has come.
    fn step(&self, id: MessageId, step: Step) -> Result<()> {
        let mut own = self.own();
        let mut queue = own.queue.clone();
        queue.step(id, step);
        self.folder.write_own(&queue, own.restored)?;
        own.queue = queue;
        Ok(())
    }

    /// Takes the messages out of the queue that are in the log.
    fn settle(&self, reading: &Reading, lines: &[Line], knows: &dyn Knows) -> Result<()> {
        let DeviceAuthor { member, device, .. } = knows.me()?;
        let mut own = self.own();
        let mut queue = own.queue.clone();
        match queue.settle(&By::Device { member, device }, lines, reading.lines.rows()) {
            Changed::Yes => {
                self.folder.write_own(&queue, own.restored)?;
                own.queue = queue;
            }
            Changed::No => {}
        }
        Ok(())
    }

    /// Writes the new lines to the disk.
    fn keep(&self, reading: &mut Reading) -> Result<()> {
        let rows = reading.lines.rows().len();
        match reading.on_disk {
            OnDisk::First(there) if there == rows => Ok(()),
            OnDisk::First(there) | OnDisk::ThenOthers(there) => {
                self.folder.write_rows(&reading.lines, there)?;
                reading.on_disk = OnDisk::First(rows);
                Ok(())
            }
        }
    }

    fn reading(&self) -> MutexGuard<'_, Reading> {
        // Each record is taken whole, so what is here is right after a panic too.
        self.reading.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn own(&self) -> MutexGuard<'_, OwnNote> {
        self.own.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads on, and gives the lines that count from the number `from` on, `most` at a time. Lines that count for nobody are left out here;
    /// [`AzlinLog::look`] shows them with the reason.
    ///
    /// # Errors
    ///
    /// The storage or the signed lists could not be read, or the storage shows another log than before.
    pub fn read(&self, from: u64, most: usize) -> Result<Part> {
        let mut reading = self.reading();
        let reading = &mut *reading;
        reading.asked = Asked::default();
        is_whole(self.read_on(reading)?)?;
        let (_, lines) = self.judged(reading)?;
        // drop: the next start of the program reads again what the disk did not take
        drop(self.keep(reading));
        Ok(part(lines, from, most))
    }

    /// The place of the last record that this device has read. 0: none.
    #[must_use]
    pub fn end(&self) -> u64 {
        self.reading().lines.end().map_or(0, |end| place_in(end.number))
    }

    /// The place with this number, with the running hash over everything up to it. A program that keeps the one of its last line sees when what it had read is
    /// not the log any more.
    #[must_use]
    pub fn place(&self, number: RecordNumber) -> Option<RecordPlace> {
        self.reading().lines.place(number)
    }
}

fn part(lines: Vec<Line>, from: u64, most: usize) -> Part {
    let mut part = Part { lines: Vec::new(), then: Then::End };
    let mut mark = Hash48::ZERO;
    for Line { place, taken, by, says, .. } in lines {
        let number = place_in(place.number);
        let why = match says {
            Says::Text { at, text, .. } => {
                mark = hash48(COUNTED, &[mark.as_bytes(), &place.number.get().to_be_bytes(), place.running.as_bytes()]);
                if number < from {
                    continue;
                }
                if part.lines.len() >= most {
                    part.then = Then::From(number);
                    break;
                }
                part.lines.push(Said { number, mark: mark.to_string(), taken: taken.as_secs(), at, by, text });
                continue;
            }
            Says::Twice { .. } | Says::TooLate | Says::TidyUp | Says::CannotBeRead(_) | Says::DoesNotCount(_) => continue,
            Says::KeyIsMissing { epoch, why: NoKey::OnItsWay } => HeldUp::KeyOnItsWay { epoch },
            Says::KeyIsMissing { epoch, why: NoKey::NeverHere } => HeldUp::KeyNeverHere { epoch },
            Says::NotYet(wait) => HeldUp::NotYet(wait),
        };
        // The program has gone on behind an older one by itself.
        if number >= from {
            part.then = Then::HeldUp { number, why };
            break;
        }
    }
    part
}

/// The place of a record, for a program that counts them. The whole number names the restore too, and is no count.
fn place_in(number: RecordNumber) -> u64 {
    u64::from(number.place())
}

fn contradicts() -> DriveError {
    corrupt("a log of the space", "the storage contradicts itself")
}

/// Whether this device has the log as the storage has it, or the reason why it does not. Without that no program writes into it or works it off.
fn is_whole(reached: Reached) -> Result<()> {
    let why = match reached {
        Reached::ToTheEnd | Reached::Behind => return Ok(()),
        Reached::Others { from } => format!("the storage shows other records than before, from {from} on"),
        Reached::LeftOut { at } => format!("the storage shows record {at}, and not the one before it"),
        Reached::NoPack { through } => format!("the storage has lost the records up to {}", through.number),
        Reached::NoRecord { restore } => format!("the storage says that restore {restore} has set it back, and this device has not got the signed record of that"),
    };
    Err(corrupt("a log of the space", why))
}

impl Reading {
    fn troubles(&mut self, reached: Reached, lines: &[Line]) -> Vec<Trouble> {
        let mut troubles = Vec::new();
        match reached {
            Reached::Others { from } => troubles.push(Trouble::OtherRecords { from }),
            Reached::LeftOut { at } => troubles.push(Trouble::LeftOut { at }),
            Reached::NoPack { through } => troubles.push(Trouble::OlderAreGone { through: through.number }),
            Reached::NoRecord { restore } => troubles.push(Trouble::RestoreNotRead { restore }),
            Reached::ToTheEnd | Reached::Behind => {}
        }
        match self.lines.begin() {
            BeforeRecord::At { place } => troubles.push(Trouble::OlderAreGone { through: place.number }),
            BeforeRecord::First => {}
        }
        for row in self.lines.rows() {
            match row.stood {
                Stood::Again { first } => troubles.push(Trouble::ShownAgain { at: row.place.number, first }),
                Stood::First | Stood::NotCheckedYet => {}
            }
        }
        for line in lines {
            if let Some((_, at)) = read_otherwise(line) {
                troubles.push(Trouble::ReadOtherwise { at, by: line.by });
            }
        }
        // Whoever wrote a line that is gone writes it again when his device looks.
        self.gone.retain(|gone| !lines.iter().any(|line| line.by == gone.by && is_the_same_message(&line.says, &gone.says)));
        if !self.gone.is_empty() {
            troubles.push(Trouble::SetBack { gone: self.gone.clone() });
        }
        troubles
    }
}

fn is_the_same_message(one: &Says, other: &Says) -> bool {
    matches!((one, other), (Says::Text { id: one, .. }, Says::Text { id: other, .. }) if one == other)
}

fn needs_new_lists(line: &Line) -> bool {
    match line.says {
        Says::KeyIsMissing { .. } | Says::NotYet(Wait::Lists) => true,
        Says::NotYet(Wait::Until(_) | Wait::Ends { .. })
        | Says::Text { .. }
        | Says::Twice { .. }
        | Says::TooLate
        | Says::TidyUp
        | Says::CannotBeRead(_)
        | Says::DoesNotCount(_) => false,
    }
}

fn missing_ends(line: &Line) -> Option<Epoch> {
    match line.says {
        Says::NotYet(Wait::Ends { epoch }) => Some(epoch),
        Says::NotYet(Wait::Lists | Wait::Until(_))
        | Says::Text { .. }
        | Says::Twice { .. }
        | Says::TooLate
        | Says::TidyUp
        | Says::KeyIsMissing { .. }
        | Says::CannotBeRead(_)
        | Says::DoesNotCount(_) => None,
    }
}

/// The device whose record counts and names other ones before it than this device has read.
fn read_otherwise(line: &Line) -> Option<(DeviceId, RecordNumber)> {
    let By::Device { device, .. } = line.by else {
        return None;
    };
    match (&line.says, line.before) {
        // Whoever had read records that went with a restore was shown nothing false.
        (Says::DoesNotCount(_) | Says::NotYet(_), _) | (_, BeforeFits::Same | BeforeFits::HeSawNothing | BeforeFits::NotReadYet | BeforeFits::LostWithRestore) => None,
        (_, BeforeFits::OtherRecords | BeforeFits::NotShownHere) => Some((device, line.place.number)),
    }
}

fn no_right() -> DriveError {
    denied("this device may not write here any more")
}

#[cfg(test)]
#[path = "log_test.rs"]
mod tests;
