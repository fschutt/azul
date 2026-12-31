//! Somebody who opens a link of a storage in the browser: what the page sends, and what it shows.
//!
//! The page makes no question and reads no answer. It opens connections to its own host, carries bytes to and fro, and
//! shows the JSON of [`Turn::Show`]. The host passes the bytes on to a server of the storage and hears no key of a link: the
//! list and the files open here, with the key behind the `#`. (The host sends the code of the page too, so whoever runs it
//! could send another one. The apps are for links where that matters.)
//!
//! ```text
//! the page           the module                      the host, and behind it a server
//!    |-- next ------------>|
//!    |<- ask over 0 -------|
//!    |-- hello(0), question --------------------------------->|
//!    |<------------------------------------------- answer ----|
//!    |-- heard(answer) --->|
//!    |-- next ------------>|
//!    |<- show front -------|
//! ```

use std::sync::Arc;

use azlin_contract::native::ResponseFrame;
use azlin_linkkit::{
    list::{Need, SharedList},
    request::SendBack,
    visit::{Heard, Next, Over, Part, Program, Question, Shown, Stop, Visit},
    LinkUrl,
};
use azlin_regbase::{ClientVersion, Features};
use azlin_wire::{
    head::Header as _,
    ids::DeviceToken,
    question::{Answered, Ask as _},
    values::{CredentialBytes, Switch},
    verbs::{Caller, HasMap, Hello, HelloAnswer, HelloBody, LinkKind, Platform, Proof, Rights},
};
use azul_crypto::Policy;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::files::{rows, File};

/// The connection of somebody without a name. The ones with a credential of the link have the numbers after it.
pub const NOBODY: u32 = 0;

/// What the person or the page does.
pub enum Act<'a> {
    /// He pressed "Open".
    Open,
    /// He read that he will be seen, and goes on.
    Agree,
    /// He typed this password.
    Password(&'a str),
    /// "Try again".
    Again,
    /// The page works out the password, after [`Turn::Work`].
    Work,
    /// The number of this browser for this link, after [`Turn::Device`].
    Device(DeviceToken),
    /// Ten minutes are over ([`azlin_linkkit::visit::GO_ON_AFTER`]).
    GoOn,
    /// The page shows the files of the last [`Turn::Show`]. Until then it reads from the list that it had before: the numbers of the files
    /// belong to one list, and a live folder can get another one while a file is being saved.
    Take,
}

/// What the page does next.
#[derive(Debug, PartialEq, Eq)]
pub enum Turn {
    /// Send `frame` over the connection with this number, and hand the answer to [`Visitor::heard`].
    Ask { connection: u32, frame: Zeroizing<Vec<u8>> },
    /// [`Act::Work`]: about a second, and 128 MiB of memory.
    Work,
    /// [`Act::Device`] with 16 random bytes that the page keeps for this link.
    Device,
    /// Show this.
    Show(String),
}

/// What came of the question for a part of a file.
#[derive(Debug, PartialEq, Eq)]
pub enum Came {
    /// The file has its part.
    Fed,
    /// The credential has run out. The visitor opens the link anew by himself: go on with [`Visitor::next`], and ask for the part
    /// again when the files are shown.
    OldCredential,
    /// Not now. The JSON is that of [`Turn::Show`].
    Stopped(String),
}

/// A visit to a link of a storage.
pub struct Visitor {
    visit: Visit,
    /// The newest credential, and the number of the connections that begin with it.
    newest: Option<(u32, CredentialBytes)>,
    /// The list that the page has.
    list: Option<Arc<SharedList>>,
}

impl Visitor {
    /// Begins with the link.
    #[must_use]
    pub fn new(link: LinkUrl) -> Visitor {
        Visitor { visit: Visit::new(link, Program::Browser), newest: None, list: None }
    }

    /// What to do now. It says the same until something has happened.
    pub fn next(&mut self) -> Turn {
        if let Next::Unwrap(_) = self.visit.next() {
            // It was sealed to devices of a person, and a page has none of their keys.
            self.visit.not_for_this_person();
        }
        let question = match self.visit.next() {
            Next::Ask(question) => question,
            Next::Work => return Turn::Work,
            Next::Device => return Turn::Device,
            Next::Unwrap(_) => return Turn::Show(stopped(Stop::NotForYou).to_string()),
            // The host of the page asks one storage, and the link says that it is in another one. The apps can go there.
            Next::Show(Shown::Stopped(Stop::NotThere)) if self.visit.link().storage().is_some() => {
                return Turn::Show(stopped(Stop::AppOnly).to_string())
            }
            Next::Show(shown) => return Turn::Show(json_of(shown).to_string()),
        };
        match self.sent(&question) {
            Some((connection, frame)) => Turn::Ask { connection, frame },
            None => Turn::Show(stopped(Stop::Odd).to_string()),
        }
    }

    /// The first bytes on the connection with this number. `None` for one that is over: its credential has run out, and a
    /// question for it counts as lost.
    #[must_use]
    pub fn hello(&self, connection: u32) -> Option<Zeroizing<Vec<u8>>> {
        let credential = match &self.newest {
            _ if connection == NOBODY => None,
            Some((number, credential)) if *number == connection => Some(credential),
            Some(_) | None => return None,
        };
        let hello = Hello {
            client: version(),
            platform: Platform::Web,
            features: Features::empty(),
            map: HasMap::Never,
            caller: if credential.is_some() { Caller::Known } else { Caller::Stranger },
        };
        let mut frame = Zeroizing::new(hello.start().ok()?);
        if let Some(credential) = credential {
            // Whoever has the link has its credential, so there is no key to prove.
            let body = HelloBody { credential: credential.clone(), proof: Proof::None };
            frame.extend_from_slice(&Zeroizing::new(body.encode().ok()?));
        }
        Some(frame)
    }

    /// The answer to the question of [`Visitor::next`], or `None` when the connection broke.
    pub fn heard(&mut self, answer: Option<&[u8]>) {
        let Next::Ask(question) = self.visit.next() else { return };
        self.visit.heard(answer.map_or(Heard::Lost, |bytes| Heard::read(&question.asks, bytes)));
    }

    /// Something was done.
    pub fn act(&mut self, act: Act<'_>) {
        match act {
            Act::Open => self.visit.open(),
            Act::Agree => self.visit.agree(),
            Act::Password(password) => self.visit.password(password),
            Act::Again => self.visit.again(),
            Act::Work => self.visit.work(&Policy::strongest()),
            Act::Device(token) => self.visit.device(token),
            Act::GoOn => self.visit.go_on(),
            Act::Take => {
                if let Next::Show(Shown::Files(files)) = self.visit.next() {
                    self.list = Some(Arc::clone(&files.list));
                }
            }
        }
    }

    /// Begins to read the file with the number `index` of the list that the page has.
    #[must_use]
    pub fn read(&self, index: usize) -> Option<File> {
        File::of_packs(self.list.as_ref()?, index)
    }

    /// The question for a part of a file, with the number of its connection.
    pub fn part(&mut self, need: &Need) -> Option<(Question, u32, Zeroizing<Vec<u8>>)> {
        let question = self.visit.part(need)?;
        let (connection, frame) = self.sent(&question)?;
        Some((question, connection, frame))
    }

    /// The answer to a question of [`Visitor::part`], or `None` when the connection broke.
    pub fn part_came(&mut self, file: &mut File, need: &Need, question: &Question, answer: Option<&[u8]>) -> Came {
        let heard = answer.map_or(Heard::Lost, |bytes| Heard::read(&question.asks, bytes));
        match self.visit.part_came(question, heard) {
            Part::Bytes(bytes) => {
                file.feed(need.from.into(), bytes.to_vec());
                Came::Fed
            }
            Part::OldCredential => {
                self.visit.credential_ended();
                Came::OldCredential
            }
            Part::Stopped(stop) => Came::Stopped(stopped(stop).to_string()),
        }
    }

    fn sent(&mut self, question: &Question) -> Option<(u32, Zeroizing<Vec<u8>>)> {
        let frame = question.to_bytes().ok()?;
        Some((self.number(&question.over), frame))
    }

    fn number(&mut self, over: &Over) -> u32 {
        let credential = match over {
            // A page never says who sits in front of it.
            Over::Nobody | Over::Person => return NOBODY,
            Over::Link(credential) => credential,
        };
        let number = match &self.newest {
            Some((number, newest)) if newest == credential => return *number,
            Some((number, _)) => number.wrapping_add(1).max(1),
            None => 1,
        };
        self.newest = Some((number, credential.clone()));
        number
    }
}

fn json_of(shown: &Shown) -> Value {
    match shown {
        Shown::Front(front) => json!({
            "show": "front",
            "file": is_one_file(front.kind),
            "title": front.title,
            "message": front.message,
            "password": front.password == Switch::On,
            "named": front.names_who_opens == Switch::On,
            "app": front.app_only == Switch::On,
        }),
        Shown::Password { wrong } => json!({ "show": "password", "left": wrong.map(|left| left.get()) }),
        Shown::BeNamed => json!({ "show": "named" }),
        Shown::Files(files) => json!({
            "show": "files",
            "id": files.link.to_string(),
            "title": files.title,
            "message": files.message,
            "download": files.rights == Rights::Download,
            "watermark": files.watermark == Switch::On,
            // To put files there, or to write a comment, he needs the app.
            "app": matches!(files.request, SendBack::To(_)) || files.comments.is_some(),
            "takes": matches!(files.request, SendBack::To(_)),
            // The link takes files, and the key to which they are sealed does not come from whoever made the link.
            "broken": files.request == SendBack::Broken,
            "files": rows(&files.list),
        }),
        Shown::Stopped(stop) => stopped(*stop),
    }
}

/// Whether the storage behind a connection has let us in. When it has not, its answer to the `hello` stands for the answer to the
/// question that waits: a refusal looks the same for every question.
#[must_use]
pub fn is_welcome(answer: &[u8]) -> bool {
    ResponseFrame::split(answer)
        .ok()
        .and_then(|frame| Answered::<HelloAnswer>::decode(frame.prefix.status, frame.header).ok())
        .is_some_and(|told| matches!(told.to_check(), Answered::Done(_)))
}

fn version() -> ClientVersion {
    // Cargo writes these three, and each is a number.
    let number = |text: &str| text.parse().unwrap_or(0);
    ClientVersion::new(
        number(env!("CARGO_PKG_VERSION_MAJOR")),
        number(env!("CARGO_PKG_VERSION_MINOR")),
        number(env!("CARGO_PKG_VERSION_PATCH")),
    )
}

const fn is_one_file(kind: LinkKind) -> bool {
    match kind {
        LinkKind::File | LinkKind::Version => true,
        LinkKind::Selection | LinkKind::FolderSnapshot | LinkKind::FolderLive => false,
    }
}

/// `{"show": "stopped", "why": <word>, "again": <bool>, "time": <secs since 1970> | null, "wait": <secs> | null}`. The page has a sentence
/// for each word.
fn stopped(stop: Stop) -> Value {
    let (why, time, wait) = match stop {
        Stop::NotThere => ("gone", None, None),
        Stop::Ended => ("ended", None, None),
        Stop::Used => ("used", None, None),
        Stop::Blocked => ("blocked", None, None),
        Stop::Paused => ("paused", None, None),
        Stop::NotYet { opens } => ("early", Some(opens), None),
        Stop::Expired { by: _ } => ("expired", None, None),
        Stop::UsedUp => ("used_up", None, None),
        Stop::TooManyDevices => ("devices", None, None),
        Stop::EnoughForToday { wait } => ("today", None, Some(wait.get())),
        // Whoever has an account opens it with the app, where he is signed in.
        Stop::SignIn | Stop::AskFirst | Stop::AppOnly => ("app", None, None),
        Stop::NotForYou => ("others", None, None),
        Stop::TooManyTries { until } => ("tries", Some(until), None),
        Stop::TooManyTriesOfAll { until } => ("tries_of_all", Some(until), None),
        Stop::Closed => ("incomplete", None, None),
        Stop::Newer => ("newer", None, None),
        Stop::NoMemory => ("memory", None, None),
        Stop::NoConnection => ("offline", None, None),
        Stop::Busy { wait } => ("busy", None, Some(wait.as_secs())),
        Stop::Odd => ("odd", None, None),
    };
    json!({ "show": "stopped", "why": why, "again": stop.again(), "time": time.map(|time| time.as_secs()), "wait": wait })
}

#[cfg(test)]
#[path = "visitor_test.rs"]
mod visitor_test;
