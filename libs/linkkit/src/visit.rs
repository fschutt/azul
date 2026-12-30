//! A visit to a link: what is asked of the storage, in which order, and what the visitor sees.
//!
//! Example: Ben clicks on a link with a password. The program asks what stands in front of the link, and shows
//! "Offer" with a button. Ben presses it and types the password. The program proves to the storage that it is the
//! right one, without telling it, gets a credential for a quarter of an hour, reads the sealed list with it, and
//! shows the files.
//!
//! The page in a browser and the apps go this way with one [`Visit`]. It has no network, no clock and no random
//! source: [`Visit::next`] says what to do, and [`Visit::heard`] takes the answer.
//!
//! ```text
//! let mut visit = Visit::new(link, Program::App);
//! loop {
//!     match visit.next() {
//!         Next::Ask(question) => { let answer = ask(question); visit.heard(answer); }
//!         Next::Work => visit.work(&policy),              // about a second, and 128 MiB of memory
//!         Next::Device => visit.device(token),            // 16 random bytes, kept for this link
//!         Next::Unwrap(envelope) => visit.unwrapped(key), // with the keys of the person
//!         Next::Show(shown) => ...,                       // until the person does something
//!     }
//! }
//! ```
//!
//! # What a visitor never asks
//!
//! [`Asks`] has three questions, and none of them is about servers. A visitor hears from the storage which few
//! servers take his questions, and nothing about the others: where a file lies is not his business, and whoever
//! has a link shall not get a list of all machines of the storage with it.

use std::{fmt, mem, sync::Arc, time::Duration};

use azlin_contract::native::ResponseFrame;
use azlin_linkpass::{answer, Answer as PassAnswer, Challenge, PassError};
use azlin_links::PublicLinkId;
use azlin_regbase::LeaderTime;
use azlin_wire::{
    bad::NotWritten,
    head::Header as _,
    ids::{DeviceToken, LogName, LoginId},
    question::{Answer, Answered, Ask as _},
    refuse::{Forbidden, Missing, NotFound, NotReady, Refusal, RetryAfter, WhyForbidden},
    values::{
        CredentialBytes, Envelope, GuessesLeft, ReadBytes, ReadLength, Seconds, Setting, Switch,
    },
    verbs::{
        Guesses, HowMuch, LinkExpiry, LinkFace, LinkKind, LinkLogin, LinkLoginAnswer, LinkOpened,
        LinkResolve, LinkResolveAnswer, LinkStep, LoginOutcome, LoginStep, ObjectGet,
        ObjectGetAnswer, OpenLink, Rights, Wanted,
    },
};
use azul_crypto::Policy;
use zeroize::Zeroizing;

use crate::{
    list::{Need, NotRead, SharedList},
    open_key,
    request::SendBack,
    text::{open_message, open_title},
    LinkUrl,
};

/// How long after an [`Next::Show`] of files the program calls [`Visit::go_on`]. The credential is good for a quarter
/// of an hour. Measured with a clock that only counts, so a wrong time on the device does no harm.
pub const GO_ON_AFTER: Duration = Duration::from_secs(10 * 60);
/// How often a visit begins again by itself before it says that the storage does not answer as it should.
const FRESH_STARTS: u8 = 2;

/// Which program visits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    /// One of our apps.
    App,
    /// A page in a browser. A link can be for the apps only.
    Browser,
}

/// On which connection a question goes. The first question on each of them is a `hello`, which is for the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Over {
    /// On one of somebody without a name. All such questions of a visit go over one connection, because a password
    /// that was right counts for the connection on which it was checked.
    Nobody,
    /// On the connection of the person who is signed in, see [`Visit::as_person`].
    Person,
    /// On one that begins with this credential of the link. When the credential changes, a new connection begins.
    Link(CredentialBytes),
}

/// What is asked. There is no other question in a visit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asks {
    /// What the link is, and for a credential.
    Resolve(LinkResolve),
    /// Whether the password is right.
    Login(LinkLogin),
    /// For a part of a sealed object.
    Read(ObjectGet),
}

/// A question with everything that belongs to it.
#[derive(Clone, PartialEq, Eq)]
pub struct Question {
    /// The connection.
    pub over: Over,
    /// The question.
    pub asks: Asks,
    /// Its body: the proof of a password, or empty.
    pub body: Zeroizing<Vec<u8>>,
}

/// The proof of a password is not shown.
impl fmt::Debug for Question {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Question({:?}, body of {} bytes)",
            self.asks,
            self.body.len()
        )
    }
}

impl Question {
    /// The whole question as it goes over the network, with its body.
    ///
    /// # Errors
    ///
    /// Never for a question of a [`Visit`].
    pub fn to_bytes(&self) -> Result<Zeroizing<Vec<u8>>, NotWritten> {
        let mut bytes = match &self.asks {
            Asks::Resolve(question) => question.start(),
            Asks::Login(question) => question.start(),
            Asks::Read(question) => question.start(),
        }
        .map(Zeroizing::new)?;
        bytes.extend_from_slice(&self.body);
        Ok(bytes)
    }
}

/// What came back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard<'a> {
    /// An answer to [`Asks::Resolve`], and its body.
    Resolved(Answered<LinkResolveAnswer>, &'a [u8]),
    /// An answer to [`Asks::Login`], and its body.
    LoggedIn(Answered<LinkLoginAnswer>, &'a [u8]),
    /// An answer to [`Asks::Read`], and its body.
    Read(Answered<ObjectGetAnswer>, &'a [u8]),
    /// The connection broke before there was an answer.
    Lost,
    /// Bytes that are no answer to this question.
    Odd,
}

impl<'a> Heard<'a> {
    /// Reads the whole answer to `asks` as it came over the network.
    #[must_use]
    pub fn read(asks: &Asks, bytes: &'a [u8]) -> Heard<'a> {
        fn of<A: Answer>(bytes: &[u8]) -> Option<(Answered<A>, &[u8])> {
            let frame = ResponseFrame::split(bytes).ok()?;
            let told = Answered::<A>::decode(frame.prefix.status, frame.header).ok()?;
            told.body()
                .fits(u64::try_from(frame.body.len()).ok()?)
                .ok()?;
            Some((told.to_check(), frame.body))
        }
        match asks {
            Asks::Resolve(_) => of(bytes).map(|(answer, body)| Heard::Resolved(answer, body)),
            Asks::Login(_) => of(bytes).map(|(answer, body)| Heard::LoggedIn(answer, body)),
            Asks::Read(_) => of(bytes).map(|(answer, body)| Heard::Read(answer, body)),
        }
        .unwrap_or(Heard::Odd)
    }
}

/// What the program does next.
#[derive(Debug)]
pub enum Next<'a> {
    /// Ask this and give the answer to [`Visit::heard`]. What was shown stays until the next [`Next::Show`].
    Ask(Question),
    /// Call [`Visit::work`], and not on the thread that draws the window.
    Work,
    /// The link counts devices: draw 16 random bytes, keep them for this link, and call [`Visit::device`]. The next
    /// visit gives the same ones. No other link gets them, or two links could tell that one device opened both.
    Device,
    /// Open this envelope with the keys of the person, and call [`Visit::unwrapped`] or [`Visit::not_for_this_person`].
    Unwrap(&'a Envelope),
    /// Show this and wait for the person.
    Show(&'a Shown),
}

/// What the visitor sees.
#[derive(Debug)]
pub enum Shown {
    /// What stands in front of the link, with the button that opens it ([`Visit::open`]). A program that looks at
    /// every address in a mail comes this far, and it does not count as opened.
    Front(Front),
    /// The field for the password ([`Visit::password`]).
    Password {
        /// The one before was wrong, and so many tries are left.
        wrong: Option<GuessesLeft>,
    },
    /// "Whoever sent this link sees that you open it." [`Visit::agree`] goes on.
    BeNamed,
    /// The files.
    Files(Files),
    /// It does not go on here. [`Stop::again`] says whether it makes sense to try once more.
    Stopped(Stop),
}

/// What stands in front of a link.
#[derive(Clone, PartialEq, Eq)]
pub struct Front {
    /// What it shows.
    pub kind: LinkKind,
    /// The title, when the link alone opens it. That of a link with a password comes with the files.
    pub title: Option<String>,
    /// The message, likewise.
    pub message: Option<String>,
    /// Whether a password is needed.
    pub password: Switch,
    /// Whether the one who made the link sees who opens it. The person has to read that before he presses the button.
    pub names_who_opens: Switch,
    /// Whether it opens in the apps only.
    pub app_only: Switch,
}

/// What is shared.
#[derive(Clone, PartialEq, Eq)]
pub struct Files {
    /// The id of the link, also of one with a readable name: it stands in the writing over a preview.
    pub link: PublicLinkId,
    /// The title.
    pub title: Option<String>,
    /// The message.
    pub message: Option<String>,
    /// What it is.
    pub kind: LinkKind,
    /// The files. [`Visit::part`] asks for the bytes of one, and [`crate::list::Reading`] opens them.
    pub list: Arc<SharedList>,
    /// Whether the program offers to save them.
    pub rights: Rights,
    /// Whether the program writes over a preview who looks at it.
    pub watermark: Switch,
    /// Where he can put files.
    pub request: SendBack,
    /// Where he can write comments.
    pub comments: Option<LogName>,
}

/// Without the texts: they are for the visitor and not for a log.
impl fmt::Debug for Front {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Front({:?}, password {:?})", self.kind, self.password)
    }
}

impl fmt::Debug for Files {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Files({:?}, {} files)", self.kind, self.list.files.len())
    }
}

/// Why a visit does not go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// There is no such link. One that got a new key looks the same.
    NotThere,
    /// Whoever made it has ended it.
    Ended,
    /// It was for one time, and somebody has downloaded it.
    Used,
    /// The operator of the storage has blocked it.
    Blocked,
    /// It is paused, or the account has no public links at the moment.
    Paused,
    /// It opens at this time.
    NotYet { opens: LeaderTime },
    /// Its time is over.
    Expired { by: LinkExpiry },
    /// It was downloaded as often, or as much, as it may be.
    UsedUp,
    /// As many devices have opened it as may.
    TooManyDevices,
    /// It has given out what it gives in a day.
    EnoughForToday { wait: Seconds },
    /// It is for people with an account. An app goes on with [`Visit::as_person`].
    SignIn,
    /// It is for other people.
    NotForYou,
    /// The one who made it has to let the person in. [`Visit::request`] says where he can be asked.
    AskFirst,
    /// It opens in our apps only.
    AppOnly,
    /// This visitor has typed too many wrong passwords.
    TooManyTries { until: LeaderTime },
    /// Many people have typed wrong passwords, so it opens for nobody until then.
    TooManyTriesOfAll { until: LeaderTime },
    /// The key behind the `#` does not open the list, or the password belongs to another link.
    Closed,
    /// This program is too old: a newer one made the link, or the storage talks to newer ones only.
    Newer,
    /// The device has not enough memory to work out the password.
    NoMemory,
    /// The storage does not answer.
    NoConnection,
    /// The storage has too much to do. [`Duration::ZERO`] when it did not say how long.
    Busy { wait: Duration },
    /// The storage said something that is no answer.
    Odd,
}

impl Stop {
    /// Whether the same link can open later without anybody changing it.
    #[must_use]
    pub const fn again(self) -> bool {
        match self {
            Stop::Paused
            | Stop::NotYet { .. }
            | Stop::EnoughForToday { .. }
            | Stop::TooManyTries { .. }
            | Stop::TooManyTriesOfAll { .. }
            | Stop::NoMemory
            | Stop::NoConnection
            | Stop::Busy { .. }
            | Stop::Odd => true,
            Stop::NotThere
            | Stop::Ended
            | Stop::Used
            | Stop::Blocked
            | Stop::Expired { .. }
            | Stop::UsedUp
            | Stop::TooManyDevices
            | Stop::SignIn
            | Stop::NotForYou
            | Stop::AskFirst
            | Stop::AppOnly
            | Stop::Closed
            | Stop::Newer => false,
        }
    }

    fn of_refusal(refusal: &Refusal) -> Stop {
        match refusal {
            Refusal::NotFound(NotFound {
                what: Missing::Link,
            }) => Stop::NotThere,
            Refusal::RetryAfter(RetryAfter { wait, .. }) | Refusal::NotReady(NotReady { wait }) => {
                Stop::Busy {
                    wait: Duration::from_millis(wait.get()),
                }
            }
            Refusal::Overloaded(_) | Refusal::Lagging(_) => Stop::Busy {
                wait: Duration::ZERO,
            },
            Refusal::ClientTooOld(_) => Stop::Newer,
            Refusal::NotFound(_)
            | Refusal::Conflict(_)
            | Refusal::MapStale(_)
            | Refusal::Forbidden(_)
            | Refusal::UnsupportedVerb(_)
            | Refusal::BadRequest(_)
            | Refusal::NotSealed(_)
            | Refusal::Revoked(_)
            | Refusal::QuotaExceeded(_)
            | Refusal::Locked(_) => Stop::Odd,
        }
    }
}

/// Whether the storage refused because the credential of the link is not good any more.
fn is_old_credential(refusal: &Refusal) -> bool {
    matches!(
        refusal,
        Refusal::Forbidden(Forbidden {
            why: WhyForbidden::Expired | WhyForbidden::NotProven
        })
    )
}

/// The part of an object that was asked for with [`Visit::part`].
#[derive(Debug, PartialEq, Eq)]
pub enum Part<'a> {
    /// The bytes. [`crate::list::Reading::give`] checks them.
    Bytes(&'a [u8]),
    /// The credential has run out: call [`Visit::credential_ended`], and ask again when the files are shown.
    OldCredential,
    /// Not now.
    Stopped(Stop),
}

/// The question that is out.
enum Asked {
    Look,
    /// The first message of the check of a password. Without one, the password that was right before is proven again.
    First(Option<Zeroizing<String>>),
    Second(LoginId),
    Open,
    GoOn,
    List,
}

enum State {
    Asking(Asked),
    Working {
        login: LoginId,
        challenge: Challenge,
        password: Zeroizing<String>,
    },
    Drawing,
    Unwrapping(Envelope),
    Showing(Shown),
}

/// A password that was typed, with what was worked out from it.
struct Typed {
    challenge: Challenge,
    answer: PassAnswer,
}

/// A visit to one link.
pub struct Visit {
    link: LinkUrl,
    program: Program,
    /// How the questions about the link itself go out.
    who: Over,
    /// Whether the person has pressed the button.
    pressed: bool,
    /// Whether he was told that the one who made the link sees him.
    told: bool,
    front: Option<Front>,
    device: Option<DeviceToken>,
    typed: Option<Typed>,
    /// The key that was wrapped to the person.
    person: Option<Zeroizing<[u8; 32]>>,
    opened: Option<OpenLink>,
    /// The list that is shown.
    list: Option<Arc<SharedList>>,
    fresh_starts: u8,
    /// Where he can ask to be let in.
    asks_at: SendBack,
    state: State,
}

impl fmt::Debug for Visit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = match &self.state {
            State::Asking(_) => "asking",
            State::Working { .. } => "working",
            State::Drawing => "drawing",
            State::Unwrapping(_) => "unwrapping",
            State::Showing(_) => "showing",
        };
        write!(f, "Visit({:?}, {state})", self.link)
    }
}

static ODD: Shown = Shown::Stopped(Stop::Odd);

const fn stopped(stop: Stop) -> State {
    State::Showing(Shown::Stopped(stop))
}

fn set<T>(setting: Setting<T>) -> Option<T> {
    match setting {
        Setting::Unset => None,
        Setting::Is(value) => Some(value),
    }
}

impl Visit {
    /// Begins a visit. The first thing that is asked is what stands in front of the link.
    #[must_use]
    pub fn new(link: LinkUrl, program: Program) -> Visit {
        Visit {
            link,
            program,
            who: Over::Nobody,
            pressed: false,
            told: false,
            front: None,
            device: None,
            typed: None,
            person: None,
            opened: None,
            list: None,
            fresh_starts: 0,
            asks_at: SendBack::No,
            state: State::Asking(Asked::Look),
        }
    }

    /// The link.
    #[must_use]
    pub fn link(&self) -> &LinkUrl {
        &self.link
    }

    /// Where the person can ask to be let in, after [`Stop::AskFirst`].
    #[must_use]
    pub fn request(&self) -> &SendBack {
        &self.asks_at
    }

    /// What to do now. It says the same until something has happened.
    #[must_use]
    pub fn next(&self) -> Next<'_> {
        match &self.state {
            State::Asking(asked) => match self.question(asked) {
                Some(question) => Next::Ask(question),
                None => Next::Show(&ODD),
            },
            State::Working { .. } => Next::Work,
            State::Drawing => Next::Device,
            State::Unwrapping(envelope) => Next::Unwrap(envelope),
            State::Showing(shown) => Next::Show(shown),
        }
    }

    // ---- what the person does ----

    /// The button in front of the link was pressed.
    pub fn open(&mut self) {
        self.pressed = true;
        self.fresh_starts = 0;
        if let Some(front) = &self.front {
            // It stands beside the button.
            self.told |= front.names_who_opens == Switch::On;
        }
        self.state = self.opening();
    }

    /// Whoever made the link may see who opened it.
    pub fn agree(&mut self) {
        self.told = true;
        self.state = self.opening();
    }

    /// This password was typed.
    pub fn password(&mut self, password: &str) {
        self.typed = None;
        self.state = State::Asking(Asked::First(Some(Zeroizing::new(password.to_string()))));
    }

    /// Once more, after a [`Stop`]. It begins where the person was: he presses no button twice, and types no password
    /// twice.
    pub fn again(&mut self) {
        self.fresh_starts = 0;
        self.state = if self.pressed {
            self.opening()
        } else {
            State::Asking(Asked::Look)
        };
    }

    /// Goes on as the person who is signed in, after [`Stop::SignIn`]. Before that the storage does not hear who the
    /// visitor is, also when the app knows it: a link for everybody is opened by nobody in particular.
    pub fn as_person(&mut self) {
        self.who = Over::Person;
        self.again();
    }

    // ---- what the program does ----

    /// Works out what the typed password gives. Nothing happens when [`Visit::next`] did not say so.
    pub fn work(&mut self, policy: &Policy) {
        let State::Working {
            login,
            challenge,
            password,
        } = &self.state
        else {
            return;
        };
        let (login, challenge) = (*login, *challenge);
        self.state = match answer(policy, password, self.link.key(), &challenge) {
            Ok(answer) => {
                self.typed = Some(Typed { challenge, answer });
                State::Asking(Asked::Second(login))
            }
            // No link has such a password.
            Err(PassError::Length) => State::Showing(Shown::Password { wrong: None }),
            Err(PassError::Crypto(_)) => stopped(Stop::NoMemory),
            Err(PassError::Record) => stopped(Stop::Odd),
        };
    }

    /// The number of this device for this link. One that was kept from an earlier visit can be given at the beginning.
    pub fn device(&mut self, token: DeviceToken) {
        self.device = Some(token);
        if matches!(self.state, State::Drawing) {
            self.state = self.opening();
        }
    }

    /// The key that was in the envelope.
    pub fn unwrapped(&mut self, key: Zeroizing<[u8; 32]>) {
        self.person = Some(key);
        if matches!(self.state, State::Unwrapping(_)) {
            self.state = State::Asking(Asked::List);
        }
    }

    /// No key of the person opens the envelope.
    pub fn not_for_this_person(&mut self) {
        self.state = stopped(Stop::NotForYou);
    }

    /// This program opens no envelopes at all. The link was made by a newer one.
    pub fn no_envelopes_here(&mut self) {
        self.state = stopped(Stop::Newer);
    }

    /// Asks for a new credential while the old one is good, see [`GO_ON_AFTER`]. The files stay as they are. Of a live
    /// folder a newer list may come.
    pub fn go_on(&mut self) {
        if self.list.is_some() && matches!(self.state, State::Showing(_)) {
            self.state = State::Asking(Asked::GoOn);
        }
    }

    /// The credential has run out, for example because the device was asleep. The link is opened once more.
    pub fn credential_ended(&mut self) {
        if matches!(self.state, State::Showing(Shown::Files(_))) {
            self.state = self.fresh_start();
        }
    }

    /// Asks for a part of a file. Several of these may be out at the same time. `None` before the files are shown.
    #[must_use]
    pub fn part(&self, need: &Need) -> Option<Question> {
        let opened = self.opened.as_ref()?;
        let much = HowMuch::Bytes {
            count: ReadLength::new(u64::from(need.length))?,
        };
        let from = ReadBytes::new(u64::from(need.from))?;
        Some(read(opened, Wanted::Pack { id: need.pack }, from, much))
    }

    /// Reads the answer to a question of [`Visit::part`].
    #[must_use]
    pub fn part_came<'a>(&mut self, question: &Question, heard: Heard<'a>) -> Part<'a> {
        let Asks::Read(asked) = &question.asks else {
            return Part::Stopped(Stop::Odd);
        };
        match heard {
            Heard::Read(Answered::Done(answer), body) if is_the_part(asked, &answer, body) => {
                // This credential works. The next one that runs out is no fault of the storage.
                self.fresh_starts = 0;
                Part::Bytes(body)
            }
            Heard::Read(Answered::Refused(why), _) if is_old_credential(&why) => {
                Part::OldCredential
            }
            Heard::Read(Answered::Refused(why), _) => Part::Stopped(Stop::of_refusal(&why)),
            Heard::Lost => Part::Stopped(Stop::NoConnection),
            Heard::Read(Answered::Done(_), _)
            | Heard::Resolved(..)
            | Heard::LoggedIn(..)
            | Heard::Odd => Part::Stopped(Stop::Odd),
        }
    }

    /// The answer to the question of [`Visit::next`]. One that comes when no question is out is ignored.
    pub fn heard(&mut self, heard: Heard<'_>) {
        // The state in between is never seen: it is what a fault in this function would show.
        match mem::replace(&mut self.state, stopped(Stop::Odd)) {
            State::Asking(asked) => self.state = self.after(asked, heard),
            other @ (State::Working { .. }
            | State::Drawing
            | State::Unwrapping(_)
            | State::Showing(_)) => self.state = other,
        }
    }

    // ---- inside ----

    fn question(&self, asked: &Asked) -> Option<Question> {
        let resolve = |over: Over, step: LinkStep| Question {
            over,
            asks: Asks::Resolve(LinkResolve {
                asked: self.link.asked().clone(),
                step,
                device: self.device.map_or(Setting::Unset, Setting::Is),
            }),
            body: Zeroizing::default(),
        };
        let login = |step: LoginStep, body: &[u8]| Question {
            over: self.who.clone(),
            asks: Asks::Login(LinkLogin {
                asked: self.link.asked().clone(),
                step,
            }),
            body: Zeroizing::new(body.to_vec()),
        };
        Some(match asked {
            Asked::Look => resolve(self.who.clone(), LinkStep::Look),
            Asked::Open => resolve(
                self.who.clone(),
                if self.told {
                    LinkStep::OpenAndBeNamed
                } else {
                    LinkStep::Open
                },
            ),
            Asked::GoOn => resolve(
                Over::Link(self.opened.as_ref()?.credential.clone()),
                LinkStep::GoOn,
            ),
            Asked::First(_) => login(LoginStep::First, &[]),
            Asked::Second(number) => login(
                LoginStep::Second { login: *number },
                self.typed.as_ref()?.answer.proof.as_slice(),
            ),
            Asked::List => {
                let opened = self.opened.as_ref()?;
                read(
                    opened,
                    opened.manifest.clone().into(),
                    ReadBytes::new(0)?,
                    HowMuch::ToTheEnd,
                )
            }
        })
    }

    /// The person has pressed the button: what comes first.
    fn opening(&self) -> State {
        let front = self.front.as_ref();
        if self.program == Program::Browser
            && front.is_some_and(|front| front.app_only == Switch::On)
        {
            return stopped(Stop::AppOnly);
        }
        match &self.typed {
            // It counts for one connection only, and this may be a new one.
            Some(_) => State::Asking(Asked::First(None)),
            None if front.is_some_and(|front| front.password == Switch::On) => {
                State::Showing(Shown::Password { wrong: None })
            }
            None => State::Asking(Asked::Open),
        }
    }

    /// Opens the link once more without the person, but not for ever.
    fn fresh_start(&mut self) -> State {
        if self.fresh_starts >= FRESH_STARTS {
            return stopped(Stop::Odd);
        }
        self.fresh_starts += 1;
        self.opening()
    }

    fn after(&mut self, asked: Asked, heard: Heard<'_>) -> State {
        match (asked, heard) {
            // The files are still there, and the old credential is good for some minutes more.
            (
                Asked::GoOn,
                Heard::Lost
                | Heard::Resolved(
                    Answered::Refused(
                        Refusal::RetryAfter(_) | Refusal::Overloaded(_) | Refusal::Lagging(_),
                    ),
                    _,
                ),
            ) => self
                .list
                .clone()
                .map_or_else(|| stopped(Stop::NoConnection), |list| self.files(list)),
            (_, Heard::Lost) => stopped(Stop::NoConnection),
            (Asked::GoOn, Heard::Resolved(Answered::Refused(why), _))
            | (Asked::List, Heard::Read(Answered::Refused(why), _))
                if is_old_credential(&why) =>
            {
                self.fresh_start()
            }
            (
                _,
                Heard::Resolved(Answered::Refused(why), _)
                | Heard::LoggedIn(Answered::Refused(why), _)
                | Heard::Read(Answered::Refused(why), _),
            ) => stopped(Stop::of_refusal(&why)),
            (
                asked @ (Asked::Look | Asked::Open | Asked::GoOn),
                Heard::Resolved(Answered::Done(answer), body),
            ) => self.resolved(&asked, answer.outcome, body),
            (
                asked @ (Asked::First(_) | Asked::Second(_)),
                Heard::LoggedIn(Answered::Done(answer), body),
            ) => self.logged_in(asked, answer.outcome, body),
            (Asked::List, Heard::Read(Answered::Done(answer), body)) => {
                self.list_came(&answer, body)
            }
            (_, Heard::Odd | Heard::Resolved(..) | Heard::LoggedIn(..) | Heard::Read(..)) => {
                stopped(Stop::Odd)
            }
        }
    }

    fn resolved(&mut self, asked: &Asked, outcome: LinkOpened, body: &[u8]) -> State {
        match outcome {
            LinkOpened::Face => match (asked, LinkFace::decode(body)) {
                (Asked::Look, Ok(face)) => {
                    let front = self.front_of(&face);
                    self.front = Some(front.clone());
                    State::Showing(Shown::Front(front))
                }
                (
                    Asked::Look
                    | Asked::Open
                    | Asked::GoOn
                    | Asked::First(_)
                    | Asked::Second(_)
                    | Asked::List,
                    _,
                ) => stopped(Stop::Odd),
            },
            LinkOpened::Open => match (asked, OpenLink::decode(body)) {
                (Asked::Open | Asked::GoOn, Ok(opened)) => self.opened(opened),
                (
                    Asked::Look
                    | Asked::Open
                    | Asked::GoOn
                    | Asked::First(_)
                    | Asked::Second(_)
                    | Asked::List,
                    _,
                ) => stopped(Stop::Odd),
            },
            LinkOpened::Password if self.typed.is_some() => self.fresh_start(),
            LinkOpened::Password => State::Showing(Shown::Password { wrong: None }),
            LinkOpened::WillBeNamed => State::Showing(Shown::BeNamed),
            LinkOpened::WhichDevice if self.device.is_some() => stopped(Stop::Odd),
            LinkOpened::WhichDevice => State::Drawing,
            LinkOpened::OldCredential => self.fresh_start(),
            LinkOpened::SignIn => stopped(Stop::SignIn),
            LinkOpened::NotForYou => stopped(Stop::NotForYou),
            LinkOpened::AskFirst { request } => {
                self.asks_at = SendBack::open(self.link.key(), &request);
                stopped(Stop::AskFirst)
            }
            LinkOpened::Ended => stopped(Stop::Ended),
            LinkOpened::Used => stopped(Stop::Used),
            LinkOpened::Blocked => stopped(Stop::Blocked),
            LinkOpened::Paused | LinkOpened::NoPublicLinks => stopped(Stop::Paused),
            LinkOpened::NotYet { opens } => stopped(Stop::NotYet { opens }),
            LinkOpened::Expired { by } => stopped(Stop::Expired { by }),
            LinkOpened::NoDownloadsLeft | LinkOpened::NoBytesLeft => stopped(Stop::UsedUp),
            LinkOpened::TooManyDevices => stopped(Stop::TooManyDevices),
            LinkOpened::EnoughForToday { wait } => stopped(Stop::EnoughForToday { wait }),
        }
    }

    fn front_of(&self, face: &LinkFace) -> Front {
        // With a password, or for named people, this is not the whole key, and then it opens neither.
        let key = open_key(self.link.key(), None, None).ok();
        Front {
            kind: face.kind,
            title: key
                .as_deref()
                .zip(is(&face.title))
                .and_then(|(key, title)| open_title(key, title)),
            message: key
                .as_deref()
                .zip(is(&face.message))
                .and_then(|(key, message)| open_message(key, message)),
            password: face.password,
            names_who_opens: face.open_log,
            app_only: face.app_only,
        }
    }

    fn logged_in(&mut self, asked: Asked, outcome: LoginOutcome, body: &[u8]) -> State {
        match (outcome, asked) {
            (LoginOutcome::GoOn { login }, Asked::First(password)) => {
                let Ok(challenge) = Challenge::from_bytes(body) else {
                    return stopped(Stop::Odd);
                };
                match (password, &self.typed) {
                    (Some(password), _) => State::Working {
                        login,
                        challenge,
                        password,
                    },
                    (None, Some(typed)) if typed.challenge == challenge => {
                        State::Asking(Asked::Second(login))
                    }
                    // The link has another password by now.
                    (None, Some(_) | None) => self.ask_for_password(None),
                }
            }
            (LoginOutcome::Right, Asked::Second(_)) => State::Asking(Asked::Open),
            (LoginOutcome::NoPassword, _) => {
                self.typed = None;
                State::Asking(Asked::Open)
            }
            (LoginOutcome::Wrong { left }, Asked::Second(_)) => self.ask_for_password(Some(left)),
            (LoginOutcome::TooMany { whose, until }, _) => stopped(match whose {
                Guesses::Yours => Stop::TooManyTries { until },
                Guesses::Everybodys => Stop::TooManyTriesOfAll { until },
            }),
            (LoginOutcome::GoOn { .. } | LoginOutcome::Right | LoginOutcome::Wrong { .. }, _) => {
                stopped(Stop::Odd)
            }
        }
    }

    fn ask_for_password(&mut self, wrong: Option<GuessesLeft>) -> State {
        self.typed = None;
        State::Showing(Shown::Password { wrong })
    }

    fn opened(&mut self, opened: OpenLink) -> State {
        if self.link.id().is_some_and(|id| id != opened.link) {
            return stopped(Stop::Odd);
        }
        let same = self.opened.as_ref().is_some_and(|before| {
            before.manifest == opened.manifest && before.space == opened.space
        });
        let envelope = is(&opened.key).cloned();
        self.opened = Some(opened);
        if let Some(list) = self.list.clone().filter(|_| same) {
            return self.files(list);
        }
        match envelope {
            Some(envelope) if self.person.is_none() => State::Unwrapping(envelope),
            Some(_) | None => State::Asking(Asked::List),
        }
    }

    fn key(&self) -> Option<Zeroizing<[u8; 32]>> {
        let password = self.typed.as_ref().map(|typed| &*typed.answer.open_key);
        open_key(self.link.key(), password, self.person.as_deref()).ok()
    }

    fn list_came(&mut self, answer: &ObjectGetAnswer, body: &[u8]) -> State {
        let Some((Asks::Read(asked), space)) = self
            .question(&Asked::List)
            .map(|q| q.asks)
            .zip(self.opened.as_ref().map(|o| o.space))
        else {
            return stopped(Stop::Odd);
        };
        if !is_the_part(&asked, answer, body) {
            return stopped(Stop::Odd);
        }
        let Some(key) = self.key() else {
            return stopped(Stop::NoMemory);
        };
        match SharedList::open(body, &space, &key) {
            Ok(list) => self.files(Arc::new(list)),
            Err(NotRead::Closed) => stopped(Stop::Closed),
            Err(NotRead::Newer) => stopped(Stop::Newer),
        }
    }

    fn files(&mut self, list: Arc<SharedList>) -> State {
        let (Some(opened), key) = (&self.opened, self.key()) else {
            return stopped(Stop::Odd);
        };
        self.list = Some(Arc::clone(&list));
        State::Showing(Shown::Files(Files {
            link: opened.link,
            title: key
                .as_deref()
                .zip(is(&opened.title))
                .and_then(|(key, title)| open_title(key, title)),
            message: key
                .as_deref()
                .zip(is(&opened.message))
                .and_then(|(key, message)| open_message(key, message)),
            kind: opened.kind,
            list,
            rights: opened.rights,
            watermark: opened.watermark,
            request: SendBack::open(self.link.key(), &opened.request),
            comments: set(opened.comments.clone()),
        }))
    }
}

fn is<T>(setting: &Setting<T>) -> Option<&T> {
    match setting {
        Setting::Unset => None,
        Setting::Is(value) => Some(value),
    }
}

fn read(opened: &OpenLink, object: Wanted, from: ReadBytes, much: HowMuch) -> Question {
    Question {
        over: Over::Link(opened.credential.clone()),
        asks: Asks::Read(ObjectGet {
            space: opened.space,
            object,
            from,
            much,
        }),
        body: Zeroizing::default(),
    }
}

/// Whether this is as much of the object as was asked for. Whether it is the right one, its keys say.
fn is_the_part(asked: &ObjectGet, answer: &ObjectGetAnswer, body: &[u8]) -> bool {
    answer.answers(asked).is_ok() && u64::try_from(body.len()) == Ok(answer.length.get())
}

#[cfg(test)]
#[path = "visit_test.rs"]
mod visit_test;
