//! One order, from the first byte to the answer.
//!
//! The steps, and what stops an order at each of them:
//!
//! 1. The program runs as root, and the machine was claimed.
//! 2. The envelope is read, with fixed limits, and a key in the list of the machine signed its bytes. Nothing in it is parsed before.
//! 3. It is for this machine and for this list of orders.
//! 4. No other order is being carried out. The list of keys is read once more: the order before this one could have changed it.
//! 5. Changes whose time is over go back.
//! 6. Its number is above the highest one, and not far above. From here on the number is used, whatever comes of the order: one that is refused now does
//!    not work later.
//! 7. The role of the key may give this order.
//! 8. While a change waits for a yes, only a look, the yes and another list of keys are taken.
//! 9. The attached file is received, and it is the one that the order names.
//! 10. The process gives up all rights that the order does not need.
//!
//! Then the order is carried out, and its end is written down before the answer goes out.

use std::{io::Read as Input, marker::PhantomData, path::Path, time::Duration};

use azlin_known::Read;
use azul_crypto::rng::Rng;

use super::{
    home::{Access, Attachment, Home, Record},
    kernel::{Limit, Right},
    machine::{Boot, Fails, Machine},
    place::{Content, Place},
    session::CameBy,
    undo::{settle, Again, NoUndo, Phase, Undoable, Undone},
};
use crate::{
    answer_line,
    claim::{Claim, ClaimEnded, ClaimNo, Claimed},
    frame::{self, BuiltFor, CameTo, Facts, Last, LastOrder, Looked, Undo, PROGRAM_MOST},
    Act, Attached, Digest, Does, Ended, Keys, Left, Line, NotRead, Number, OrderSet, PublicKey, Refusal, Role, Sealed, ServerId, Signer, StatePart,
};

/// How long the other side may take to send an order, and an attached file.
const FOR_THE_ORDER: Duration = Duration::from_secs(60);
const FOR_THE_FILE: Duration = Duration::from_secs(60 * 60);

/// What the program does. The frame of this crate does the rest.
pub trait Work: Again + Sized {
    type Orders: OrderSet;
    /// The largest file that an order may bring.
    const FILE_MOST: u64;

    /// What the order needs beyond the files of root. An order that forgets one of them fails; it does not get it later.
    fn rights(order: &Self::Orders) -> &'static [Right];

    /// Carries the order out and looks whether it worked.
    fn carry_out(&mut self, order: Self::Orders, desk: &mut Desk<'_, Self>) -> CarriedBy<Self>;
}

pub type CarriedBy<W> = Carried<<<W as Work>::Orders as OrderSet>::Done, <<W as Work>::Orders as OrderSet>::No>;

/// What came of an order that was begun.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Carried<D, N> {
    Done(D),
    /// Nothing was changed.
    No(N),
    Stopped { why: N, left: Left },
    /// It was done, and it could not be read afterwards whether it holds.
    NotSeen,
}

/// What an order works with.
pub struct Desk<'a, W> {
    home: &'a Home,
    machine: &'a dyn Machine,
    number: Number,
    /// The key that gave the order.
    by: Digest,
    file: FileOf,
    work: PhantomData<W>,
}

/// The attached file of an order.
#[derive(Debug)]
pub enum FileOf {
    Nothing,
    Here(Attachment),
}

impl<'a, W: Work> Desk<'a, W> {
    /// The files of the machine that only root can change.
    #[must_use]
    pub fn place(&self) -> &'a Place {
        self.home.place()
    }

    /// At which port of this machine the connection came in over which the order came.
    pub fn way_in(&self) -> Read<std::collections::BTreeSet<u16>> {
        self.machine.way_in()
    }

    /// Which start of the machine it is.
    pub fn boot(&self) -> Read<Boot> {
        self.machine.boot()
    }

    /// The SSH connection over which the order came.
    pub fn came_by(&self) -> Read<CameBy> {
        self.machine.came_by()
    }

    /// The folder in which the program keeps what it has to remember.
    #[must_use]
    pub fn folder(&self) -> std::path::PathBuf {
        self.home.folder()
    }

    #[must_use]
    pub fn file(&self) -> &FileOf {
        &self.file
    }

    /// Begins a change of `files` that goes back by itself. `limit` is the time for the yes, and `again` is done after the files are back.
    ///
    /// # Errors
    ///
    /// [`NoUndo`]. Nothing was changed.
    pub fn with_undo(&self, files: &[&Path], again: Vec<W::Again>, limit: Duration) -> Result<Undoable<'a, W::Again>, NoUndo> {
        Undoable::begin(self.home, self.machine, (self.number, self.by), files, again, limit)
    }
}

/// The answer to an order.
pub enum Answer<W: Work> {
    Refused(Refusal),
    Frame(Ended<frame::Done, frame::No>),
    Own(Ended<<W::Orders as OrderSet>::Done, <W::Orders as OrderSet>::No>),
}

impl<W: Work> Answer<W> {
    /// The line that the program prints.
    #[must_use]
    pub fn line(&self) -> Option<String> {
        match self {
            Answer::Refused(refusal) => answer_line(&Ended::<(), ()>::Refused(refusal.clone())),
            Answer::Frame(ended) => answer_line(ended),
            Answer::Own(ended) => answer_line(ended),
        }
    }
}

fn root(home: &Home, machine: &dyn Machine) -> Result<(), Refusal> {
    if machine.user() == home.place().user() { Ok(()) } else { Err(Refusal::NotRoot) }
}

fn facts<W: Work>(machine: &dyn Machine) -> Result<Facts, frame::No> {
    match machine.own_file() {
        Read::Known(file) => {
            let (name, sha384) = (W::Orders::NAME.to_string(), Digest::of(&file));
            Ok(Facts { name, orders: W::Orders::VERSION, version: W::Orders::RELEASE, sha384, built_for: BuiltFor::THIS })
        }
        Read::NotThere | Read::NotKnown(_) => Err(frame::No::OwnFile),
    }
}

/// Takes one order from `input` and carries it out.
pub fn order<W: Work>(work: &mut W, home: &Home, machine: &dyn Machine, input: &mut dyn Input) -> Answer<W> {
    take(work, home, machine, input).unwrap_or_else(Answer::Refused)
}

fn take<W: Work>(work: &mut W, home: &Home, machine: &dyn Machine, input: &mut dyn Input) -> Result<Answer<W>, Refusal> {
    root(home, machine)?;
    let before = home.access()?;
    machine.limit(Limit::After(FOR_THE_ORDER));
    let sealed = Sealed::read(input)?;
    let (checked, signed) = sealed.check_with(&before.keys).map_err(|_| Refusal::NotSigned)?;
    let head = checked.head()?;
    if head.server != before.server {
        return Err(Refusal::OtherServer);
    }
    let act = checked.act::<W::Orders>(&head)?;

    machine.limit(Limit::Off);
    // two files at once could fill the disk together
    let _only_file = match act.attached() {
        Attached::Nothing => None,
        Attached::File { .. } => Some(home.lock_for_a_file()?),
    };
    let mut held = home.lock()?;
    let (mut access, by, role) = who(home, before.server, &signed.key)?;
    let mut waits = settle(work, home, machine)?;
    let mut record = home.record()?;
    if head.number <= record.number {
        return Err(Refusal::Used { last: record.number });
    }
    if !head.number.is_near(record.number) {
        return Err(Refusal::TooFar { last: record.number });
    }
    let last_before = record.last.clone();
    let does = act.does();
    let mut last = Last { number: head.number, order: act.word().to_string(), by: by.clone(), came_to: CameTo::Begun };
    record.number = head.number;
    if does == Does::Changes {
        record.last = LastOrder::Was(last.clone());
    }
    home.set_record(&record)?;

    let file = match may_begin::<W>(&act, role, waits) {
        Err(refusal) => Err(refusal),
        Ok(Attached::Nothing) => Ok(FileOf::Nothing),
        Ok(Attached::File { sha384, bytes }) => {
            // a file may take an hour. An admin who sends one byte by byte must not hold up the order that takes their key out
            drop(held);
            machine.limit(Limit::After(FOR_THE_FILE));
            let file = home.receive(input, sha384, bytes);
            machine.limit(Limit::Off);
            held = home.lock()?;
            // what was looked at before the file may be another thing now
            let (now, _, role) = who(home, before.server, &signed.key)?;
            access = now;
            waits = settle(work, home, machine)?;
            // orders that only look came in between, and their numbers stay. After another change this one is not begun any more: the record is its record
            let begun = record.last;
            record = home.record()?;
            if record.last != begun {
                return Err(Refusal::Busy);
            }
            file.and_then(|file| may_begin::<W>(&act, role, waits).map(|_| FileOf::Here(file)))
        }
    };
    let ready = file.and_then(|file| machine.keep_only(rights::<W>(&act)).map(|()| file).map_err(|_| Refusal::RightsStay));
    let (answer, came_to) = match ready {
        Err(refusal) => (Answer::Refused(refusal), CameTo::Nothing),
        Ok(file) => match act {
            Act::Frame(order) => {
                let ended = frame_order::<W>(order, home, machine, Asked { access: &access, by: &by, last: last_before, undo: waits }, file);
                let came_to = came_to(&ended);
                (Answer::Frame(ended), came_to)
            }
            Act::Own(order) => {
                let mut desk = Desk { home, machine, number: head.number, by: by.key, file, work: PhantomData };
                let carried = work.carry_out(order, &mut desk);
                let ended = ended(carried, not_made(work, home, head.number));
                let came_to = came_to(&ended);
                (Answer::Own(ended), came_to)
            }
        },
    };
    if does == Does::Changes {
        last.came_to = came_to;
        record.last = LastOrder::Was(last);
        // drop: the order has ended and its answer goes out. The record then says "begun", which the app shows as not known
        let _ = home.set_record(&record);
    }
    drop(held);
    Ok(answer)
}

/// The list of keys as it is now, and what the key of the order is in it. The order in front of this one may have taken it out.
fn who(home: &Home, server: ServerId, key: &PublicKey) -> Result<(Access, Signer, Role), Refusal> {
    let access = home.access()?;
    if access.server != server {
        return Err(Refusal::OtherServer);
    }
    let entry = access.keys.entry(key).ok_or(Refusal::NotSigned)?;
    let (by, role) = (entry.signer(), entry.role);
    Ok((access, by, role))
}

fn rights<W: Work>(act: &Act<W::Orders>) -> &'static [Right] {
    match act {
        Act::Frame(_) => &[],
        Act::Own(order) => W::rights(order),
    }
}

/// Whether an order may begin, and which file it brings.
fn may_begin<W: Work>(act: &Act<W::Orders>, role: Role, waits: Undo) -> Result<Attached, Refusal> {
    let needs = act.least();
    if role < needs {
        return Err(Refusal::NotAllowed { needs });
    }
    match (waits, act) {
        (Undo::Waits { of }, Act::Own(_) | Act::Frame(frame::Order::NewProgram { .. })) | (Undo::Fails { of }, Act::Own(_)) => return Err(Refusal::Waiting { of }),
        // the list of keys has nothing to do with the settings that wait. An admin who makes one change after the other cannot hold up the order that
        // takes their key out
        (Undo::Waits { .. }, Act::Frame(frame::Order::Look | frame::Order::Keep { .. } | frame::Order::SetKeys { .. }))
        | (Undo::Fails { .. }, Act::Frame(frame::Order::Look | frame::Order::Keep { .. } | frame::Order::NewProgram { .. } | frame::Order::SetKeys { .. }))
        | (Undo::Quiet | Undo::CameBack { .. }, Act::Own(_) | Act::Frame(_)) => {}
    }
    let most = match act {
        Act::Frame(_) => PROGRAM_MOST,
        Act::Own(_) => W::FILE_MOST,
    };
    match act.attached() {
        Attached::File { bytes, .. } if bytes > most => Err(Refusal::NoRoom),
        attached @ (Attached::Nothing | Attached::File { .. }) => Ok(attached),
    }
}

/// What became of a change of this order that was begun with [`Desk::with_undo`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NotMade {
    /// There was none, or it waits for its yes.
    Nothing,
    /// It was not finished, and the old settings are back.
    CameBack,
    /// It was not finished, and the old settings could not be put back. The timer goes on trying.
    Stays,
}

/// Puts a change back that the order began and did not finish.
fn not_made<W: Work>(work: &mut W, home: &Home, number: Number) -> NotMade {
    match home.load_undo::<Undone<W::Again>>() {
        Ok(Read::Known(Undone::Waits(plan))) if plan.of == number && plan.phase == Phase::Open => match super::undo::put_back(work, home, &plan) {
            Ok(()) => NotMade::CameBack,
            Err(_) => NotMade::Stays,
        },
        Ok(Read::Known(_) | Read::NotThere) => NotMade::Nothing,
        Ok(Read::NotKnown(_)) | Err(_) => NotMade::Stays,
    }
}

fn ended<D, N>(carried: Carried<D, N>, not_made: NotMade) -> Ended<D, N> {
    match (carried, not_made) {
        (Carried::Done(done), NotMade::Nothing) => Ended::Done(done),
        // the work says that it is done and never finished its change: whatever it was, it is not what the order asked for
        (Carried::Done(_) | Carried::NotSeen, NotMade::CameBack | NotMade::Stays) | (Carried::NotSeen, NotMade::Nothing) => {
            Ended::NotKnown(crate::Unsure::NotSeen)
        }
        (Carried::No(why), NotMade::Nothing) => Ended::No(why),
        (Carried::No(why), NotMade::CameBack) => Ended::Stopped { why, left: Left::AsBefore },
        (Carried::No(why), NotMade::Stays) => Ended::Stopped { why, left: Left::NotKnown },
        (Carried::Stopped { why, left }, NotMade::Nothing) => Ended::Stopped { why, left },
        // the files are back. What the order did beside them is what the work says
        (Carried::Stopped { why, left }, NotMade::CameBack) => Ended::Stopped { why, left },
        (Carried::Stopped { why, .. }, NotMade::Stays) => Ended::Stopped { why, left: Left::NotKnown },
    }
}

fn came_to<D, N>(ended: &Ended<D, N>) -> CameTo {
    match ended {
        Ended::Done(_) => CameTo::Done,
        Ended::Refused(_) | Ended::No(_) => CameTo::Nothing,
        Ended::Stopped { .. } => CameTo::Stopped,
        Ended::NotKnown(_) => CameTo::NotKnown,
    }
}

/// Who asks, and how the machine was before the order.
struct Asked<'a> {
    access: &'a Access,
    by: &'a Signer,
    last: LastOrder,
    undo: Undo,
}

/// The orders that every program understands.
fn frame_order<W: Work>(order: frame::Order, home: &Home, machine: &dyn Machine, asked: Asked<'_>, file: FileOf) -> Ended<frame::Done, frame::No> {
    let Asked { access, by, last, undo } = asked;
    let done = match order {
        frame::Order::Look => {
            facts::<W>(machine).map(|program| frame::Done::Looked(Looked { program, keys: access.keys.clone(), last, undo }))
        }
        frame::Order::Keep { of } => keep::<W>(home, machine, undo, of, by.key),
        frame::Order::NewProgram { sha384, .. } => new_program::<W>(home, machine, sha384, file),
        frame::Order::SetKeys { was, keys } => set_keys(home, access, was, &keys),
    };
    done.map_or_else(Ended::No, Ended::Done)
}

/// Another list of keys.
fn set_keys(home: &Home, access: &Access, was: Digest, lines: &[Line]) -> Result<frame::Done, frame::No> {
    if was != access.keys.digest() {
        return Err(frame::No::ListChanged);
    }
    let keys = access.keys.changed(access.server, lines)?;
    home.set_access(&Access { server: access.server, keys }).map(|()| frame::Done::KeysSet).map_err(|_| frame::No::NotRecorded)
}

/// The yes to a change.
fn keep<W: Work>(home: &Home, machine: &dyn Machine, undo: Undo, of: Number, by: Digest) -> Result<frame::Done, frame::No> {
    match undo {
        Undo::Waits { of: waits } if waits == of => {}
        Undo::Waits { of } => return Err(frame::No::OtherWaits { of }),
        Undo::Fails { .. } => return Err(frame::No::GoesBack),
        Undo::Quiet | Undo::CameBack { .. } => return Err(frame::No::NothingWaits),
    }
    let phase = match home.load_undo::<Undone<W::Again>>() {
        Ok(Read::Known(Undone::Waits(plan))) if plan.by == by => plan.phase,
        Ok(Read::Known(Undone::Waits(_))) => return Err(frame::No::OtherKey),
        Ok(Read::Known(Undone::CameBack { .. }) | Read::NotThere) => return Err(frame::No::NothingWaits),
        Ok(Read::NotKnown(_)) | Err(_) => return Err(frame::No::NotRecorded),
    };
    match (phase, machine.connected()) {
        (Phase::Made { at }, Read::Known(began)) if began > at => {}
        (Phase::Made { .. }, Read::Known(_)) => return Err(frame::No::OldConnection),
        (Phase::Made { .. }, Read::NotThere | Read::NotKnown(_)) => return Err(frame::No::ConnectionNotKnown),
        // `settle` puts such a change back before an order begins
        (Phase::Open, _) => return Err(frame::No::GoesBack),
    }
    home.forget_undo().map_err(|_| frame::No::NotRecorded)?;
    // drop: the timer finds nothing to do, and ends itself then
    let _ = machine.rest(home.name());
    Ok(frame::Done::Kept)
}

/// Another file becomes the program. It has to start here and say of itself that it is this program before the old one goes.
fn new_program<W: Work>(home: &Home, machine: &dyn Machine, sha384: Digest, file: FileOf) -> Result<frame::Done, frame::No> {
    let FileOf::Here(file) = file else { return Err(frame::No::NotPlaced) };
    let new = home.new_program();
    let bytes = file.whole().map_err(|_| frame::No::NotPlaced)?;
    home.place().put(&new, &Content { bytes, mode: 0o755 }).map_err(|_| frame::No::NotPlaced)?;
    let placed = match machine.ask(&home.place().at(&new)) {
        Ok(program) if program.name != W::Orders::NAME || program.sha384 != sha384 => Err(frame::No::ProgramFails),
        // whoever sends an old release again would bring its faults back
        Ok(program) if program.version < W::Orders::RELEASE => Err(frame::No::OlderProgram),
        Ok(program) => match home.place().rename(&new, &home.program()) {
            Ok(()) => return Ok(frame::Done::Replaced { program }),
            Err(_) => Err(frame::No::NotPlaced),
        },
        Err(Fails::NotStarted | Fails::Ended | Fails::NoAnswer) => Err(frame::No::ProgramFails),
    };
    // drop: the next new program replaces what is left of this one
    let _ = home.place().remove(&new);
    placed
}

/// Takes the first owner of a new machine. The program was just copied, and nobody can give it orders yet.
pub fn claim(home: &Home, machine: &dyn Machine, rng: &mut dyn Rng, input: &mut dyn Input) -> ClaimEnded {
    match take_claim(home, machine, rng, input) {
        Ok(claimed) => Ended::Done(claimed),
        Err(NoClaim::Refused(refusal)) => Ended::Refused(refusal),
        Err(NoClaim::No(why)) => Ended::No(why),
    }
}

enum NoClaim {
    Refused(Refusal),
    No(ClaimNo),
}

impl From<Refusal> for NoClaim {
    fn from(refusal: Refusal) -> NoClaim {
        NoClaim::Refused(refusal)
    }
}

impl From<NotRead> for NoClaim {
    fn from(not: NotRead) -> NoClaim {
        NoClaim::Refused(not.into())
    }
}

impl From<ClaimNo> for NoClaim {
    fn from(why: ClaimNo) -> NoClaim {
        NoClaim::No(why)
    }
}

fn take_claim(home: &Home, machine: &dyn Machine, rng: &mut dyn Rng, input: &mut dyn Input) -> Result<Claimed, NoClaim> {
    root(home, machine)?;
    machine.limit(Limit::After(FOR_THE_ORDER));
    let claim = Claim::read(input)?;
    machine.limit(Limit::Off);
    let file = match machine.own_file() {
        Read::Known(file) => file,
        Read::NotThere | Read::NotKnown(_) => return Err(ClaimNo::OwnFile.into()),
    };
    let found = Digest::of(&file);
    if found != claim.program {
        return Err(ClaimNo::OtherProgram { found }.into());
    }
    let keys = Keys::first(claim.name, claim.key.clone()).map_err(ClaimNo::Key)?;
    home.make()?;
    let _held = home.lock()?;
    match home.access() {
        Ok(access) if access.keys.entry(&claim.key).is_some() => {
            let program = match home.place().read(&home.program(), PROGRAM_MOST) {
                Read::Known(content) => Digest::of(&content.bytes),
                Read::NotThere | Read::NotKnown(_) => return Err(ClaimNo::NotPlaced.into()),
            };
            forget_copy(home);
            return Ok(Claimed::Already { server: access.server, program });
        }
        Ok(_) => return Err(ClaimNo::OtherOwner.into()),
        Err(Refusal::NotClaimed) => {}
        Err(refusal) => return Err(refusal.into()),
    }
    let server = crate::ServerId::draw(rng).map_err(|_| ClaimNo::NoRandom)?;
    // the bytes whose digest was checked, and not the file that has the name now
    home.place().put(&home.program(), &Content { bytes: file, mode: 0o755 }).map_err(|_| ClaimNo::NotPlaced)?;
    home.set_record(&Record { number: Number::NONE, last: LastOrder::None })?;
    // the list comes last: without it the machine counts as new, and the claim can be sent again
    home.set_access(&Access { server, keys })?;
    forget_copy(home);
    Ok(Claimed::New { server })
}

/// Takes the file away that the app copied. The program has a place of its own now.
fn forget_copy(home: &Home) {
    // drop: a second copy of the program does no harm, and the next one replaces it
    let _ = home.place().remove(&home.copied());
}

/// What the timer starts: puts old settings back when their time has come.
pub fn undo<W: Work>(work: &mut W, home: &Home, machine: &dyn Machine) -> Result<Undo, Refusal> {
    root(home, machine)?;
    let _held = home.lock()?;
    let undo = settle(work, home, machine)?;
    match undo {
        Undo::Waits { .. } | Undo::Fails { .. } => {}
        Undo::Quiet | Undo::CameBack { .. } => {
            // drop: the timer comes again after a minute, and this is tried again then
            let _ = machine.rest(home.name());
        }
    }
    Ok(undo)
}

/// What another version of this program asks before it lets this one take its place: whether it starts here, and whether it can read the record.
pub fn check<W: Work>(home: &Home, machine: &dyn Machine) -> Result<Facts, Refusal> {
    root(home, machine)?;
    home.access()?;
    home.record()?;
    match home.load_undo::<Undone<W::Again>>()? {
        Read::Known(_) | Read::NotThere => {}
        Read::NotKnown(_) => return Err(Refusal::State(StatePart::Undo)),
    }
    facts::<W>(machine).map_err(|_| Refusal::Unreadable(crate::Part::File))
}

#[cfg(test)]
#[path = "serve_test.rs"]
mod serve_test;
