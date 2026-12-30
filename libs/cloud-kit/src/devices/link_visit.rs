//! Opening a link that somebody has sent, in an app.
//!
//! What is asked in which order, and what the person sees, is decided in [`azlin_linkkit::visit`], for the page in a browser too. This module
//! has the connections and the random bytes.
//!
//! ```text
//! let mut visit = LinkVisit::new(client, link, None, stop);
//! show(visit.go(Does::Look)?);                         // "Offer", and the button Open
//! show(visit.go(Does::Open)?);                         // the files
//! visit.read(0, &mut file, &Unpacker::default())?;     // the first one, each piece checked before it is written
//! ```
//!
//! The storage does not hear who the visitor is, also when he is signed in, until he says [`Does::SignIn`].
//!
//! Every function here but [`LinkVisit::files`] waits for the network, so none is called from the thread of a window.

use std::{
    fmt,
    io::{self, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};

use azlin_client::{Client, Lost, NoLink, NotDone, Visitor, VisitsAs};
use azlin_linkkit::{
    list::{Need, Reading, SharedList, Unpack, Unreadable},
    request::SendBack,
    visit::{
        Asks, Files, Heard, Next, Over, Part, Program, Question, Shown, Stop, Visit, GO_ON_AFTER,
    },
    LinkUrl,
};
use azlin_seams::{Entropy, OsEntropy};
use azlin_wire::{
    ids::DeviceToken,
    question::Answered,
    refuse::Refusal,
    verbs::{
        Dropped, LinkLogin, LinkLoginAnswer, LinkResolveAnswer, LoginStep, ObjectGetAnswer,
        RequestUpload,
    },
};
use azul_crypto::Policy;
use azul_storage::{crypto::Zeroizing, runtime::block_on_until};

use super::fault::Fault;

/// What the person does.
#[derive(Clone, PartialEq, Eq)]
pub enum Does {
    /// Looks at what stands in front of the link. It does not count as opened.
    Look,
    /// Presses Open.
    Open,
    /// Has read that whoever made the link sees him, and goes on.
    Agree,
    /// Types the password.
    Password(Zeroizing<String>),
    /// Tries it again after a [`Stop`].
    Again,
    /// Goes on as the person who is signed in to this storage, after [`Stop::SignIn`].
    SignIn,
}

/// The password is not shown.
impl fmt::Debug for Does {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Does::Look => "Look",
            Does::Open => "Open",
            Does::Agree => "Agree",
            Does::Password(_) => "Password",
            Does::Again => "Again",
            Does::SignIn => "SignIn",
        })
    }
}

/// Why a file was not read to its end. What was written of it is thrown away then.
#[derive(Debug)]
pub enum NoFile {
    /// No files are shown, or there is no file with this number.
    NotThere,
    /// The bytes are not those of the list, or this program is too old for the file.
    Unreadable(Unreadable),
    /// The storage gives no more of it.
    Stopped(Stop),
    /// The person has stopped it.
    Cancelled,
    /// The disk.
    Disk(io::Error),
    /// The computer gave no random bytes.
    Computer(Fault),
}

impl fmt::Display for NoFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoFile::NotThere => f.write_str("the link has no such file"),
            NoFile::Unreadable(why) => why.fmt(f),
            NoFile::Stopped(why) => write!(f, "the storage gives no more of the file: {why:?}"),
            NoFile::Cancelled => f.write_str("stopped"),
            NoFile::Disk(why) => why.fmt(f),
            NoFile::Computer(why) => why.fmt(f),
        }
    }
}

impl std::error::Error for NoFile {}

impl From<Unreadable> for NoFile {
    fn from(why: Unreadable) -> NoFile {
        NoFile::Unreadable(why)
    }
}

impl From<io::Error> for NoFile {
    fn from(why: io::Error) -> NoFile {
        NoFile::Disk(why)
    }
}

impl From<Fault> for NoFile {
    fn from(why: Fault) -> NoFile {
        NoFile::Computer(why)
    }
}

/// What carries the questions of a visit to the storage.
pub(super) trait Carries: Send {
    fn ask(&mut self, question: &Question, hear: &mut dyn FnMut(Heard<'_>));

    /// Puts a sealed piece into the file request of a link, as somebody without a name. A lost answer is asked for again in here, with the
    /// same bytes.
    fn send(&mut self, ask: RequestUpload, sealed: Vec<u8>) -> Result<Dropped, NotDone>;
}

/// A visit to a link.
pub struct LinkVisit {
    visit: Visit,
    ways: Box<dyn Carries>,
    /// The number of this device for this link.
    number: Option<DeviceToken>,
    /// When the credential came that is used now.
    since: Instant,
    stop: Arc<AtomicBool>,
}

impl fmt::Debug for LinkVisit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.visit.fmt(f)
    }
}

impl LinkVisit {
    /// Begins a visit. It asks the storage of `client`, so the caller has looked whether that is the one of the link ([`LinkUrl::storage`]).
    ///
    /// `number` is the one of [`LinkVisit::number`] from an earlier visit to the same link. Somebody sets `stop` when the person closes the
    /// window.
    #[must_use]
    pub fn new(
        client: Arc<Client>,
        link: LinkUrl,
        number: Option<DeviceToken>,
        stop: Arc<AtomicBool>,
    ) -> LinkVisit {
        let ways = Ways {
            client,
            asks: None,
            reads: None,
            stop: Arc::clone(&stop),
        };
        LinkVisit::over(Box::new(ways), link, number, stop)
    }

    pub(super) fn over(
        ways: Box<dyn Carries>,
        link: LinkUrl,
        number: Option<DeviceToken>,
        stop: Arc<AtomicBool>,
    ) -> LinkVisit {
        let mut visit = Visit::new(link, Program::App);
        if let Some(number) = number {
            visit.device(number);
        }
        LinkVisit {
            visit,
            ways,
            number,
            since: Instant::now(),
            stop,
        }
    }

    /// Does what the person wants, and asks the storage until there is something for him to see.
    ///
    /// # Errors
    ///
    /// The computer gave no random bytes. What the storage says is in [`Shown`].
    pub fn go(&mut self, does: Does) -> Result<&Shown, Fault> {
        match does {
            Does::Look => {}
            Does::Open => self.visit.open(),
            Does::Agree => self.visit.agree(),
            Does::Password(password) => self.visit.password(&password),
            Does::Again => self.visit.again(),
            Does::SignIn => self.visit.as_person(),
        }
        self.run()?;
        match self.visit.next() {
            Next::Show(shown) => Ok(shown),
            Next::Ask(_) | Next::Work | Next::Device | Next::Unwrap(_) => Err(Fault::Computer(
                String::from("the visit of a link has not come to its end"),
            )),
        }
    }

    /// The number that this device has drawn for this link, when the link counts devices. The app keeps it for this link alone, or two links
    /// could tell that one device opened both.
    #[must_use]
    pub const fn number(&self) -> Option<DeviceToken> {
        self.number
    }

    /// Where the person can ask to be let in, after [`Stop::AskFirst`].
    #[must_use]
    pub fn request(&self) -> &SendBack {
        self.visit.request()
    }

    /// The files, while they are shown.
    #[must_use]
    pub fn files(&self) -> Option<&Files> {
        match self.visit.next() {
            Next::Show(Shown::Files(files)) => Some(files),
            Next::Show(
                Shown::Front(_) | Shown::Password { .. } | Shown::BeNamed | Shown::Stopped(_),
            )
            | Next::Ask(_)
            | Next::Work
            | Next::Device
            | Next::Unwrap(_) => None,
        }
    }

    /// Writes a file of the list into `out`. Each piece is checked before it is written, and at the end the whole file. `at` is its place in
    /// [`Files::list`].
    ///
    /// # Errors
    ///
    /// See [`NoFile`]. Only without an error the file gets its name.
    pub fn read(
        &mut self,
        at: usize,
        out: &mut dyn Write,
        unpack: &dyn Unpack,
    ) -> Result<(), NoFile> {
        let list = self.files().map(|files| Arc::clone(&files.list));
        self.read_of(&list.ok_or(NoFile::NotThere)?, at, out, unpack)
    }

    // ---- inside ----

    /// [`LinkVisit::read`] with the list that the caller has.
    pub(super) fn read_of(
        &mut self,
        list: &Arc<SharedList>,
        at: usize,
        out: &mut dyn Write,
        unpack: &dyn Unpack,
    ) -> Result<(), NoFile> {
        let mut reading = Reading::new(Arc::clone(list), at).ok_or(NoFile::NotThere)?;
        while let Some(need) = reading.needs() {
            let sealed = self.part(&need)?;
            out.write_all(&reading.give(&sealed, unpack)?)?;
        }
        Ok(reading.end()?)
    }

    /// One piece of a file without a transform, for whoever reads it from the middle.
    pub(super) fn piece_of(
        &mut self,
        list: &SharedList,
        at: usize,
        piece: usize,
        unpack: &dyn Unpack,
    ) -> Result<Zeroizing<Vec<u8>>, NoFile> {
        let need = list.need(at, piece).ok_or(NoFile::NotThere)?;
        let sealed = self.part(&need)?;
        Ok(list.open_piece(at, piece, &sealed, unpack)?)
    }

    pub(super) fn ways(&mut self) -> &mut dyn Carries {
        self.ways.as_mut()
    }

    pub(super) fn stop_sign(&self) -> &AtomicBool {
        &self.stop
    }

    fn run(&mut self) -> Result<(), Fault> {
        loop {
            match self.visit.next() {
                Next::Ask(question) => {
                    let visit = &mut self.visit;
                    self.ways.ask(&question, &mut |heard| visit.heard(heard));
                    // The credential is in one of these answers. They come within some seconds.
                    self.since = Instant::now();
                }
                Next::Work => self.visit.work(&Policy::strongest()),
                Next::Device => {
                    let mut number = [0; 16];
                    let drawn = OsEntropy.fill(&mut number);
                    drawn.map_err(|why| Fault::Computer(why.to_string()))?;
                    let number = DeviceToken::from_bytes(number);
                    self.number = Some(number);
                    self.visit.device(number);
                }
                // Links for named people are made by nobody yet.
                Next::Unwrap(_) => self.visit.no_envelopes_here(),
                Next::Show(_) => return Ok(()),
            }
        }
    }

    /// A part of a pack, sealed. When the credential of the link is about to run out, or has, the link is opened once more: a film takes
    /// longer than the quarter of an hour for which it is good.
    fn part(&mut self, need: &Need) -> Result<Vec<u8>, NoFile> {
        if self.since.elapsed() >= GO_ON_AFTER {
            self.visit.go_on();
            self.run()?;
        }
        let mut old = false;
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return Err(NoFile::Cancelled);
            }
            let Some(question) = self.visit.part(need) else {
                return Err(self.stopped());
            };
            let visit = &mut self.visit;
            let mut came = Came::Stopped(Stop::NoConnection);
            self.ways.ask(&question, &mut |heard| {
                came = match visit.part_came(&question, heard) {
                    Part::Bytes(bytes) => Came::Bytes(bytes.to_vec()),
                    Part::OldCredential => Came::Old,
                    Part::Stopped(why) => Came::Stopped(why),
                };
            });
            match came {
                Came::Bytes(bytes) => return Ok(bytes),
                Came::Old if !old => {
                    old = true;
                    self.visit.credential_ended();
                    self.run()?;
                    if self.files().is_none() {
                        return Err(self.stopped());
                    }
                }
                Came::Old => return Err(NoFile::Stopped(Stop::Odd)),
                Came::Stopped(_) if self.stop.load(Ordering::SeqCst) => {
                    return Err(NoFile::Cancelled)
                }
                Came::Stopped(why) => return Err(NoFile::Stopped(why)),
            }
        }
    }

    /// Why no files are shown any more.
    fn stopped(&self) -> NoFile {
        match self.visit.next() {
            Next::Show(Shown::Stopped(why)) => NoFile::Stopped(*why),
            // For example the password, because the link has another one now.
            Next::Show(
                Shown::Front(_) | Shown::Password { .. } | Shown::BeNamed | Shown::Files(_),
            )
            | Next::Ask(_)
            | Next::Work
            | Next::Device
            | Next::Unwrap(_) => NoFile::NotThere,
        }
    }
}

/// What came for a part of a file.
enum Came {
    Bytes(Vec<u8>),
    Old,
    Stopped(Stop),
}

/// The connections of a visit.
struct Ways {
    client: Arc<Client>,
    /// For the questions about the link itself. A password that was right counts on this connection only.
    asks: Option<(Over, Visitor)>,
    /// For the files.
    reads: Option<(Over, Visitor)>,
    stop: Arc<AtomicBool>,
}

/// An answer of the storage.
enum Said {
    Resolved(Answered<LinkResolveAnswer>, Vec<u8>),
    LoggedIn(Answered<LinkLoginAnswer>, Vec<u8>),
    Read(Answered<ObjectGetAnswer>, Vec<u8>),
}

impl Carries for Ways {
    fn ask(&mut self, question: &Question, hear: &mut dyn FnMut(Heard<'_>)) {
        let stop = Arc::clone(&self.stop);
        match block_on_until(self.said(question), &stop) {
            Ok(Some(Ok(Said::Resolved(answer, body)))) => hear(Heard::Resolved(answer, &body)),
            Ok(Some(Ok(Said::LoggedIn(answer, body)))) => hear(Heard::LoggedIn(answer, &body)),
            Ok(Some(Ok(Said::Read(answer, body)))) => hear(Heard::Read(answer, &body)),
            Ok(Some(Err(why))) => hear(silence(&question.asks, why)),
            // The person has closed the window, or this computer cannot start the threads of the network.
            Ok(None) | Err(_) => hear(Heard::Lost),
        }
    }

    fn send(&mut self, ask: RequestUpload, sealed: Vec<u8>) -> Result<Dropped, NotDone> {
        let sent = self.client.upload_as_nobody(ask, sealed.into());
        match block_on_until(sent, &self.stop) {
            // The visitor gets no receipt from this server: that the file is there is its word.
            Ok(Some(said)) => said.map(|said| *said.to_show()),
            Ok(None) | Err(_) => Err(NotDone::Stopped),
        }
    }
}

impl Ways {
    async fn said(&mut self, question: &Question) -> Result<Said, NotDone> {
        let place = match &question.over {
            Over::Nobody | Over::Person => &mut self.asks,
            Over::Link(_) => &mut self.reads,
        };
        if let Some((_, visitor)) = place.as_ref().filter(|(over, _)| *over == question.over) {
            match send(visitor, question).await {
                // The person has read for ten minutes, and the server has ended the connection. The proof of a password belongs to the
                // connection on which its first half went.
                Err(NotDone::NoAnswer(_)) if !is_proof(&question.asks) => {}
                Err(why) => {
                    *place = None;
                    return Err(why);
                }
                Ok(said) => return Ok(said),
            }
        }
        *place = None;
        let visitor = self.client.visit(visits_as(&question.over)).await?;
        let said = send(&visitor, question).await?;
        *place = Some((question.over.clone(), visitor));
        Ok(said)
    }
}

fn visits_as(over: &Over) -> VisitsAs {
    match over {
        Over::Nobody => VisitsAs::Nobody,
        Over::Person => VisitsAs::Person,
        Over::Link(credential) => VisitsAs::Link(credential.clone()),
    }
}

const fn is_proof(asks: &Asks) -> bool {
    match asks {
        Asks::Login(LinkLogin { step, .. }) => match step {
            LoginStep::First => false,
            LoginStep::Second { .. } => true,
        },
        Asks::Resolve(_) | Asks::Read(_) => false,
    }
}

async fn send(visitor: &Visitor, question: &Question) -> Result<Said, NotDone> {
    let body = question.body.to_vec().into();
    Ok(match &question.asks {
        Asks::Resolve(asks) => {
            let (said, body) = visitor.ask(asks.clone(), body).await?;
            Said::Resolved(said.to_check(), body)
        }
        Asks::Login(asks) => {
            let (said, body) = visitor.ask(asks.clone(), body).await?;
            Said::LoggedIn(said.to_check(), body)
        }
        Asks::Read(asks) => {
            let (said, body) = visitor.ask(asks.clone(), body).await?;
            Said::Read(said.to_check(), body)
        }
    })
}

/// What the visit hears when there was no answer to its question.
fn silence(asks: &Asks, why: NotDone) -> Heard<'static> {
    match why {
        // The server did not even take the connection, for example because the credential of the link has run out.
        NotDone::Refused(why)
        | NotDone::Later { why, .. }
        | NotDone::NoNode(NoLink::Refused(why)) => refused(asks, why.to_check()),
        NotDone::NoAnswer(Lost::Odd | Lost::TooLong)
        | NotDone::Unknown(Lost::Odd | Lost::TooLong)
        | NotDone::NoNode(NoLink::OtherVersion)
        | NotDone::Map(_)
        | NotDone::NoWord(_) => Heard::Odd,
        NotDone::NoAnswer(Lost::Late | Lost::Ended | Lost::Cut | Lost::NotSaid | Lost::Earlier)
        | NotDone::Unknown(Lost::Late | Lost::Ended | Lost::Cut | Lost::NotSaid | Lost::Earlier)
        | NotDone::NoNode(
            NoLink::NoneKnown
            | NoLink::OtherNode
            | NoLink::NoProof(_)
            | NoLink::Silent
            | NoLink::Full
            | NoLink::Ended
            | NoLink::TurnedAway(_)
            | NoLink::NoCredential
            | NoLink::Network(_)
            | NoLink::BadAddress,
        )
        | NotDone::NoRightAnyMore
        | NotDone::NoMapYet
        | NotDone::Stopped
        | NotDone::Disk(_) => Heard::Lost,
    }
}

fn refused(asks: &Asks, why: Refusal) -> Heard<'static> {
    match asks {
        Asks::Resolve(_) => Heard::Resolved(Answered::Refused(why), &[]),
        Asks::Login(_) => Heard::LoggedIn(Answered::Refused(why), &[]),
        Asks::Read(_) => Heard::Read(Answered::Refused(why), &[]),
    }
}

#[cfg(test)]
#[path = "link_visit_test.rs"]
mod tests;
