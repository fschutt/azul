//! How somebody is taken out of a workspace: a list of the ways in that they have, and a loop over it.
//!
//! ```text
//! read   Each place says what lets people in there now, and [`super::judge`] says whose each thing is.
//! take   Each thing of the person goes by an order that names it, for example the key SHA256:... . Doing it twice changes nothing the second time.
//! ask    A thing that may be theirs is asked about by its name, for example the app password "Backup" on somebody else's mailbox.
//! read   Again, until a reading that began after the last change shows nothing more.
//! ```
//!
//! What was done is not written down as "done". The page, the log and the mail address of the person all take their words from the last reading
//! ([`Job::access`]). A key that a program puts back a minute later is in the next reading, and is taken away again.
//!
//! A place can leave the workspace while somebody is taken out, for example a server that is given back. Nobody can ask it any more, so the removal ends and
//! says so ([`Access::OutExcept`]). It does not say that no access is left.

use serde::{Deserialize, Serialize};

use crate::{
    access::model::{Account, Cause, Place, Ref, RefKind, Step, StepState},
    admin_model::{Id, Who},
    words::Words,
};

/// One thing at one place that lets somebody in, for example the key `SHA256:...` at the server `web1`.
///
/// Its id does not come again. The number of an app password does, because the mail server gives the number of one that ended to a new one. So the id has the
/// time when it was made too.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct WayIn {
    pub place: Place,
    pub item: Ref,
}

impl WayIn {
    #[must_use]
    pub fn new(place: &Place, item: Ref) -> WayIn {
        WayIn { place: place.clone(), item }
    }

    #[must_use]
    pub fn is(&self, place: &Place, item: &Ref) -> bool {
        self.place == *place && self.item.same(item)
    }

    #[must_use]
    pub fn same(&self, other: &WayIn) -> bool {
        self.is(&other.place, &other.item)
    }
}

/// Whose a thing is, for the removal of one person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    /// It goes.
    Theirs,
    /// It may be theirs, and no list says it. A person says by its name whether it goes.
    Nobodys,
    /// A mailbox of theirs with the mark that the last lock wrote into it. It stays, and nobody knows its password.
    Locked,
    /// The key that this computer signs in with, and it is theirs. Taking it away would shut this computer out.
    OfThisComputer,
    /// It goes together with another one of the list: an app password on a mailbox that is locked as a whole, or a session of an account where their key
    /// still is.
    WithAnother,
    SomebodyElses,
}

/// Who can close a way in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClosedBy {
    /// The app gives an order for it.
    #[default]
    Order,
    /// A person does it at the system. The next reading says whether it is closed.
    APerson,
}

/// When something is tried again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Next {
    /// Seconds since 1970. 0: at once.
    At(u64),
    /// When a person asks for it, or when something changes.
    Rests,
}

/// How a way in stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    /// It is taken away as soon as it is its turn.
    There,
    /// A worker takes it away now. After a restart it is [`State::There`] again.
    Taking,
    /// The system says that it is gone. The next reading shows whether it is.
    Taken,
    /// It was tried, or only a person can close it.
    Held {
        why: Words,
        /// The other reasons.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        also: Vec<Words>,
        next: Next,
        /// The accounts of a server where the key was back in its file a few seconds after it was taken out, because a program of the account writes it
        /// again. A person may end all programs of such an account.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        back: Vec<Account>,
    },
    /// Nobody said yet whether it goes.
    Asked,
    /// A person said that it stays. This counts for exactly this thing.
    Stays { by: String, at: u64 },
    /// A mailbox with the mark of the last lock.
    Locked,
}

/// A way in of a job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Way {
    pub way: WayIn,
    pub state: State,
    #[serde(default)]
    pub tries: u32,
    /// How often it was there again after it was taken away.
    #[serde(default)]
    pub back: u32,
    /// The accounts of a server that end with this key, because nobody else signs in there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ends: Vec<String>,
    #[serde(default)]
    pub closes: ClosedBy,
}

impl Way {
    /// Whether it still lets the person in, or may.
    #[must_use]
    pub fn is_open(&self) -> bool {
        match self.state {
            State::There | State::Taking | State::Taken | State::Held { .. } | State::Asked => true,
            State::Stays { .. } | State::Locked => false,
        }
    }

    /// Whether it is being taken away, and nobody is asked about it.
    #[must_use]
    pub fn goes(&self) -> bool {
        match self.state {
            State::There | State::Taking | State::Taken | State::Held { .. } => true,
            State::Asked | State::Stays { .. } | State::Locked => false,
        }
    }
}

/// How well a place was read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Standing {
    /// Not yet.
    NotRead,
    /// It showed its whole list. `turn` is [`Job::turn`] when the reading began.
    Whole { turn: u32, at: u64 },
    /// It gave no answer, or did not show everything: a server of a site that is off, a key file that nobody can read.
    Part { why: Vec<Words> },
    /// It is not in the workspace any more, so nobody can ask it.
    Gone { at: u64 },
}

/// Which of the things count that have no owner and that whoever ran the servers may know: the administrator's password of a mail server and the preview
/// links of a site.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Known {
    /// The ones that the first reading shows.
    First,
    /// The person lost a key or a session just now and could read the new ones with it. The ones count that are there when nothing more is being taken
    /// away from them.
    Again,
    /// These, by their ids. One that was made later is not theirs.
    These(Vec<String>),
}

/// A place that a job reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtPlace {
    pub place: Place,
    pub stands: Standing,
    /// The readings since the last whole one.
    #[serde(default)]
    pub tries: u32,
    pub known: Known,
    /// When it is read again. It is also read after something was taken away there, and before the job ends.
    pub next: Next,
    /// Something was taken away there since the last reading.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_stale: bool,
    /// [`Job::turn`] when the reading began that a worker does now.
    #[serde(skip)]
    pub reads: Option<u32>,
}

impl AtPlace {
    #[must_use]
    pub fn new(place: Place) -> AtPlace {
        AtPlace { place, stands: Standing::NotRead, tries: 0, known: Known::First, next: Next::At(0), is_stale: false, reads: None }
    }

    #[must_use]
    pub fn is_gone(&self) -> bool {
        matches!(self.stands, Standing::Gone { .. })
    }
}

/// What a person said about a thing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Word {
    Goes,
    Stays,
}

/// An answer that was given on the sheet, before the job read the place for the first time. It is used when a reading shows the thing.
///
/// An account of a server ([`RefKind::ServerAccount`]) with [`Word::Goes`] means that all its programs end with the key. That counts for one time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decided {
    pub way: WayIn,
    pub word: Word,
    pub by: String,
    pub at: u64,
}

/// How a job ended.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum End {
    #[default]
    NotYet,
    /// The last reading of every place showed no way in.
    Out { at: u64 },
    /// The same, and these places left the workspace before anybody could look.
    OutExcept { at: u64, places: Vec<Place> },
}

/// What the readings say about the access of a person. The words on the page, in the log and about the mail address come from here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    /// Something lets the person in, or may: a thing that is still there, an open question, or a place that did not show everything.
    Open,
    /// Each place was read and showed nothing more, and one of them before the last change. It is read once more.
    LastReading,
    Out,
    OutExcept(Vec<Place>),
    /// The job reads no place: it only has tasks.
    NoPlace,
}

/// Access that is being taken away from one person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Saved")]
pub struct Job {
    pub id: Id,
    pub cause: Cause,
    /// The id. The person may be out of the lists already.
    pub person: String,
    /// The mail address they had: a mail server and a site name them by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// Their id among the members of the shared workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    /// The name, kept for the screen.
    pub name: String,
    /// Who gets what the person owned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub successor: Option<String>,
    /// The person ran the servers and does not any more: what an administrator can leave behind is asked about.
    #[serde(default)]
    pub admin: bool,
    /// Who pressed.
    pub by: String,
    pub made_at: u64,
    /// What is known to be theirs and stands in no list under their name: the things on a lost device, a mailbox that they took care of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub about: Vec<WayIn>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decided>,
    /// What the last readings showed. A thing that is gone is in the log and not here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ways: Vec<Way>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<AtPlace>,
    /// Goes up with each change: something was taken away, a question was answered, a thing went without us. A reading that began before the last change says
    /// nothing about the end.
    #[serde(default)]
    pub turn: u32,
    /// What is no way in: the hours of a sign-in, and what a person does at a system that the workspace cannot read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
    #[serde(default)]
    pub end: End,
    /// A person gave the mail address free, although nobody could look whether the old mailbox is still there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_address_free: bool,
}

impl Job {
    /// The person it is about, as the systems name them.
    #[must_use]
    pub fn who(&self) -> Who {
        Who { id: self.person.clone(), address: self.address.clone() }
    }

    /// Whether it takes something away at a place. The removal of a person always does, also before its places are known.
    #[must_use]
    pub fn reads(&self) -> bool {
        self.cause == Cause::Removed || !self.places.is_empty()
    }

    #[must_use]
    pub fn at(&self, place: &Place) -> Option<&AtPlace> {
        self.places.iter().find(|at| at.place == *place)
    }

    /// The way in that is this thing.
    #[must_use]
    pub fn way(&self, place: &Place, item: &Ref) -> Option<&Way> {
        self.ways.iter().find(|way| way.way.is(place, item))
    }

    /// The things that still let the person in, or may.
    pub fn open_ways(&self) -> impl Iterator<Item = &Way> {
        self.ways.iter().filter(|way| way.is_open())
    }

    /// The questions.
    pub fn questions(&self) -> impl Iterator<Item = &Way> {
        self.ways.iter().filter(|way| way.state == State::Asked)
    }

    /// The places that did not show everything, with the reasons. One that was not read yet has none.
    pub fn unread(&self) -> impl Iterator<Item = (&Place, &[Words])> {
        let no_reason: &[Words] = &[];
        self.places.iter().filter_map(move |at| match &at.stands {
            Standing::NotRead => Some((&at.place, no_reason)),
            Standing::Part { why } => Some((&at.place, why.as_slice())),
            Standing::Whole { .. } | Standing::Gone { .. } => None,
        })
    }

    /// The steps that are open.
    pub fn open_steps(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|step| !step.is_done())
    }

    /// The tasks for a person at systems that the workspace does not read. They say nothing about the ways in.
    pub fn open_tasks(&self) -> impl Iterator<Item = &Step> {
        self.open_steps().filter(|step| step.is_task())
    }

    /// What the last readings say.
    #[must_use]
    pub fn access(&self) -> Access {
        match &self.end {
            End::Out { .. } => return Access::Out,
            End::OutExcept { places, .. } => return Access::OutExcept(places.clone()),
            // the mailbox on a lost device
            End::NotYet if self.open_steps().any(Step::is_way_in) => return Access::Open,
            End::NotYet if !self.reads() => return Access::NoPlace,
            End::NotYet => {}
        }
        // a job whose places are not known yet read none of them
        if self.places.is_empty() || self.open_ways().next().is_some() || self.unread().next().is_some() {
            return Access::Open;
        }
        let is_old = |at: &AtPlace| matches!(at.stands, Standing::Whole { turn, .. } if turn < self.turn);
        if self.places.iter().any(is_old) {
            return Access::LastReading;
        }
        let gone: Vec<Place> = self.places.iter().filter(|at| at.is_gone()).map(|at| at.place.clone()).collect();
        if gone.is_empty() { Access::Out } else { Access::OutExcept(gone) }
    }

    /// Whether the readings are over: nothing is taken away or read any more.
    #[must_use]
    pub fn is_ended(&self) -> bool {
        self.end != End::NotYet
    }

    #[must_use]
    pub fn is_done(&self) -> bool {
        (self.is_ended() || !self.reads()) && self.steps.iter().all(Step::is_done)
    }

    /// Whether a worker has something of it.
    pub(crate) fn runs(&self) -> usize {
        // one order at a place at a time
        let takes: std::collections::BTreeSet<&Place> = self.ways.iter().filter(|way| way.state == State::Taking).map(|way| &way.way.place).collect();
        takes.len() + self.places.iter().filter(|at| at.reads.is_some()).count() + self.steps.iter().filter(|step| step.state == StepState::Running).count()
    }
}

/// A job as the file has it. An earlier version wrote its steps in another way: `Take` and `Look` with a place and its things. They are read as the places
/// and the things that the job is about, so that an open one begins again with the first reading.
#[derive(Deserialize)]
struct Saved {
    id: Id,
    cause: Cause,
    person: String,
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    member: Option<String>,
    name: String,
    #[serde(default)]
    successor: Option<String>,
    #[serde(default)]
    admin: bool,
    by: String,
    made_at: u64,
    #[serde(default)]
    about: Vec<WayIn>,
    #[serde(default)]
    decided: Vec<Decided>,
    #[serde(default)]
    ways: Vec<Way>,
    #[serde(default)]
    places: Vec<AtPlace>,
    #[serde(default)]
    turn: u32,
    #[serde(default)]
    steps: Vec<serde_json::Value>,
    #[serde(default)]
    end: End,
    #[serde(default)]
    is_address_free: bool,
    /// How an earlier version wrote the end.
    #[serde(default)]
    reading: Option<serde_json::Value>,
}

/// The place and the things of a step of an earlier version.
#[derive(Deserialize)]
struct OldStep {
    place: Place,
    #[serde(default)]
    items: Vec<Ref>,
}

impl From<Saved> for Job {
    fn from(saved: Saved) -> Job {
        let Saved { id, cause, person, address, member, name, successor, admin, by, made_at, mut about, decided, ways, mut places, turn, steps, mut end, is_address_free, reading } = saved;
        if let Some(at) = reading.as_ref().and_then(|reading| reading.pointer("/Clean/at")).and_then(serde_json::Value::as_u64) {
            end = End::Out { at };
        }
        let mut kept: Vec<Step> = Vec::new();
        for step in steps {
            let is_open = end == End::NotYet && step.pointer("/state/Done").is_none();
            let old = ["/work/Take", "/work/Look"].iter().find_map(|name| step.pointer(name)).and_then(|work| OldStep::deserialize(work).ok());
            match old {
                Some(OldStep { place, items }) if is_open => {
                    about.extend(items.into_iter().map(|item| WayIn::new(&place, item)));
                    if !places.iter().any(|at| at.place == place) {
                        places.push(AtPlace::new(place));
                    }
                }
                Some(_) => {}
                // a question of an earlier version is not known here. The first reading asks it again
                None => kept.extend(Step::deserialize(step).ok()),
            }
        }
        Job { id, cause, person, address, member, name, successor, admin, by, made_at, about, decided, ways, places, turn, steps: kept, end, is_address_free }
    }
}

/// The words of a way in that only a person can close: what there is to do.
#[must_use]
pub fn by_hand(item: &Ref) -> Words {
    let key = match item.kind {
        RefKind::PasswordSignIn => "azworkspace-access-hand-server-password",
        RefKind::KeySource => "azworkspace-access-hand-ways",
        RefKind::MailSends => "azworkspace-access-hand-forwarding",
        RefKind::MailRights => "azworkspace-access-hand-mail-rights",
        RefKind::Starts => "azworkspace-access-hand-starts",
        RefKind::SshKey => "azworkspace-access-hand-line",
        RefKind::Mailbox
        | RefKind::AppPassword
        | RefKind::ApiKey
        | RefKind::Passkey
        | RefKind::MailApp
        | RefKind::MailGrant
        | RefKind::AdminPassword
        | RefKind::SiteMember
        | RefKind::Preview
        | RefKind::Session
        | RefKind::Machine
        | RefKind::DriveMember
        | RefKind::PageSender
        | RefKind::DeployKey
        | RefKind::ServerAccount
        | RefKind::OrderKey
        | RefKind::Member
        | RefKind::Computer
        | RefKind::Invitation => "azworkspace-access-hand-there",
    };
    Words::new(key).arg("name", if item.label.is_empty() { item.id.as_str() } else { item.label.as_str() })
}

#[cfg(test)]
#[path = "way_test.rs"]
mod way_test;
