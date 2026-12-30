//! The storage, as this program sees it. The real one is [`super::native`]; the tests have one in memory.

use std::path::Path;

use azlin_wire::verbs::RequestUpload;

use super::link::MailLink;

/// What became of a sealed file at the storage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handed {
    /// Enough servers have signed that they hold it. `paper` proves that to a program without a network.
    Stored { paper: Vec<u8> },
    /// It is there, and fewer servers have signed so far than the map of the storage asks for. The same question brings more later.
    TooFew,
    /// It came before, and a device of the space has taken it out since. Nobody can prove any more that it was stored.
    TakenOut,
    /// Another file has this name.
    IdTaken,
    /// The request is over: a manager of the space has ended it.
    Over,
    TooManyFiles,
    TooManyBytes,
    /// The request takes files of one sender only, and this server is not that one.
    OtherSender,
    /// The first piece of this mail is not there.
    NoFirst,
}

/// How far a failure reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// The storage does not answer: the pass ends, and the next one comes later.
    Down,
    /// The storage refuses this server, or this program cannot work with it. A person has to do something.
    Refused,
    /// The storage takes no more.
    Full,
    /// This file is the problem. The next one can go.
    File,
}

/// A failure with the code that the status and the output show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub reach: Reach,
    pub code: &'static str,
}

impl Failure {
    #[must_use]
    pub const fn new(reach: Reach, code: &'static str) -> Failure {
        Failure { reach, code }
    }
}

/// An open way to the storage, signed in as this server.
pub trait Storage {
    /// Asks the storage whether it knows this server. It changes nothing there.
    ///
    /// # Errors
    ///
    /// It does not answer, or it refuses this server.
    fn greet(&self) -> Result<(), Failure>;

    /// Puts a sealed file into its request. The question goes out as the sealing side has written it.
    ///
    /// # Errors
    ///
    /// Nobody knows what became of it, or the storage refuses this server. The same call later is right in every case.
    fn hand_over(&self, ask: &RequestUpload, sealed: Vec<u8>) -> Result<Handed, Failure>;
}

/// Opens the storage that a link names.
pub trait Opener {
    /// `state` is the folder of this program. What the client of the storage has to remember lies in it.
    ///
    /// # Errors
    ///
    /// The storage cannot be used, with a code.
    fn open(&self, link: &MailLink, state: &Path) -> Result<Box<dyn Storage>, Failure>;
}
