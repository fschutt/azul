//! When a storage server counts as silent, in one place for everybody who watches it.
//!
//! Two kinds of programs watch:
//!
//! - The watcher of the operator reads when each server last reported. It asks [`voice`] with the age of that report.
//! - AzDrive, AzWorkspace and `azdrive storage check` ask the servers themselves, over and over. They keep a [`Watch`],
//!   give it each [`Round`] of questions, and it says what a person should hear.
//!
//! Both go by the same sentence: **a server is silent when its last sign of life is older than the limit.**
//!
//! # What a program on a person's computer cannot know
//!
//! No answer has two causes, and only one of them is the server: the other is the computer itself, or its network. So a
//! server is called silent only while **another one answers over the same network**. Example: a laptop leaves the Wi-Fi, and
//! none of three servers answers. That is [`Verdict::NoNetwork`] or [`Verdict::NobodyAnswers`], and no server is named.
//!
//! It also cannot know how a server is. An answer shows that the server is there. Its disks can still be full or broken,
//! and only the operator hears about them. So there is no word for "healthy" in here.

use std::{collections::BTreeMap, time::Duration};

/// How long a server may give no sign of life until it counts as silent. The nodes report every 30 seconds, so four reports
/// in a row are missing then.
pub const SILENT_AFTER: Duration = Duration::from_secs(120);

/// How old the last sign of life of a server is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastSign {
    /// It has never given one.
    Never,
    Ago(Duration),
    /// Its time lies in the future, by this much: the clock of the server runs ahead of the one that is read here.
    Ahead(Duration),
}

impl LastSign {
    /// Out of the seconds between two clocks, which are negative when the clock of the server runs ahead. `None`: there was
    /// never a sign.
    #[must_use]
    pub const fn from_age(seconds: Option<i64>) -> LastSign {
        match seconds {
            None => LastSign::Never,
            Some(age) if age < 0 => LastSign::Ahead(Duration::from_secs(age.unsigned_abs())),
            Some(age) => LastSign::Ago(Duration::from_secs(age.unsigned_abs())),
        }
    }
}

/// Whether a server gives signs of life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voice {
    Heard,
    Silent,
}

/// The rule. A sign that is exactly as old as the limit still counts.
///
/// A sign from the future counts as long as it is no further away than the limit. Example: the clock of a server ran an hour
/// ahead and the server then stopped. Without this it would count as alive for that hour.
#[must_use]
pub fn voice(last: LastSign, limit: Duration) -> Voice {
    match last {
        LastSign::Ago(time) | LastSign::Ahead(time) if time <= limit => Voice::Heard,
        LastSign::Ago(_) | LastSign::Ahead(_) | LastSign::Never => Voice::Silent,
    }
}

/// What came of one question to one server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    /// It proved its key on this connection and said something. "I do not let you in" is an answer too.
    Answer,
    /// Nobody answered in time.
    Nothing,
    /// Somebody answered at the address and did not prove the key of the server. It can be another computer, or a server
    /// that speaks another version. It is no sign of life of the server that was meant.
    NoProof,
    /// The question never left this computer.
    NotAsked,
}

/// What this computer says about its own network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    There,
    Gone,
    /// The program has no way to ask. It is taken as [`Network::There`]: an answer decides, as always.
    NotKnown,
}

impl Network {
    /// Out of what the system says about "connected". `None`: the program has not asked, or cannot.
    #[must_use]
    pub const fn from_connected(connected: Option<bool>) -> Network {
        match connected {
            Some(true) => Network::There,
            Some(false) => Network::Gone,
            None => Network::NotKnown,
        }
    }
}

/// One round of questions: each server once.
#[derive(Clone, Debug)]
pub struct Round<Id> {
    /// When it began, on a clock of the caller that only goes forward (the time since the program began, for example).
    pub at: Duration,
    pub network: Network,
    /// The servers that were asked. One that is not in here is not a server of the storage any more and is forgotten.
    pub servers: BTreeMap<Id, Heard>,
}

/// How a program asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pace {
    /// From the beginning of one round to the next.
    pub every: Duration,
    /// The longest that a round may take. A server that has not answered by then counts as [`Heard::Nothing`].
    ///
    /// It is shorter than `pause`. Otherwise a server that takes the connection and then says nothing would make a pause out
    /// of each round, and nobody would ever name it.
    pub round: Duration,
    /// More than this between two rounds was a pause: the computer slept, for example. It counts for no server.
    pub pause: Duration,
    pub limit: Duration,
}

impl Pace {
    /// For a program that runs all day. A connection to a server closes after a minute without a question, so this also
    /// keeps the one that is there. A server is named after four rounds without an answer, that is after two and a quarter
    /// minutes.
    pub const APP: Pace = Pace {
        every: Duration::from_secs(45),
        round: Duration::from_secs(45),
        pause: Duration::from_secs(90),
        limit: SILENT_AFTER,
    };

    /// For a person who waits for the answer. A round takes longer than `every` when a server does not answer, so a silent
    /// server is named after two to four of them. One lost packet names none.
    pub const BY_HAND: Pace = Pace {
        every: Duration::from_secs(5),
        round: Duration::from_secs(30),
        pause: Duration::from_secs(60),
        limit: Duration::from_secs(12),
    };
}

/// A server that did not answer, while another one did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Quiet {
    /// How long it was asked in vain. Only the time in which another server answered is counted.
    time: Duration,
    /// What came of the last question.
    last: Miss,
}

/// Why the last question to a silent server brought no sign of life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Miss {
    NoAnswer,
    /// Whoever answers at its address does not prove to be this server.
    NoProof,
}

/// What a person can be told after a round.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict<Id> {
    /// Nobody was asked yet, or some servers did not answer and the limit is not over. The program shows nothing.
    NotYet,
    /// This computer has no network. It says nothing about the servers.
    NoNetwork,
    /// No server answers, and the network of this computer seems to be there. Either all of them are off, or the network
    /// lets the questions through to none.
    ///
    /// With [`Miss::NoProof`] somebody does answer at one of the addresses at least, and is no server of the storage as this
    /// program knows them. It can be the login page of the network, or all servers speak a newer version than this program.
    NobodyAnswers(Miss),
    /// These do not answer, and others do.
    Silent(Vec<(Id, Miss)>),
    /// Each server that was asked has answered, and the questions to these did not leave this computer. Example: a server has
    /// only an IPv6 address, and the network has only IPv4.
    NotAllAsked(Vec<Id>),
    /// Each server has answered the last question.
    AllAnswer,
}

/// What has changed with a round, for a notification. Each is said once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News<Id> {
    Silent(Id, Miss),
    /// A server that was called silent answers again.
    Back(Id),
    NobodyAnswers(Miss),
    /// After [`News::NobodyAnswers`]: at least one server answers.
    SomebodyAnswers,
}

/// The memory of a program that asks the servers of one storage again and again.
#[derive(Clone, Debug)]
pub struct Watch<Id> {
    pace: Pace,
    last: Option<Seen<Id>>,
    quiet: BTreeMap<Id, Quiet>,
    /// How long nobody has answered, without a break.
    nobody: Option<Duration>,
}

/// The last round that said something, or that it could say nothing.
#[derive(Clone, Debug)]
struct Seen<Id> {
    at: Duration,
    what: What<Id>,
}

#[derive(Clone, Debug)]
enum What<Id> {
    NoNetwork,
    Nobody(Miss),
    /// At least one answered.
    Some {
        servers: BTreeMap<Id, Heard>,
    },
}

impl<Id: Ord + Clone> Watch<Id> {
    #[must_use]
    pub const fn new(pace: Pace) -> Watch<Id> {
        Watch {
            pace,
            last: None,
            quiet: BTreeMap::new(),
            nobody: None,
        }
    }

    #[must_use]
    pub const fn pace(&self) -> Pace {
        self.pace
    }

    /// Takes in a round, and says what is new for the person. A round without a server says nothing.
    pub fn take(&mut self, round: Round<Id>) -> Vec<News<Id>> {
        let Round {
            at,
            network,
            servers,
        } = round;
        if servers.is_empty() {
            return Vec::new();
        }
        let has = |what: Heard| servers.values().any(|heard| *heard == what);
        let answers = has(Heard::Answer);
        let was_asked = has(Heard::Nothing) || has(Heard::NoProof);
        let miss = if has(Heard::NoProof) {
            Miss::NoProof
        } else {
            Miss::NoAnswer
        };
        let was_nobody = self.nobody_answers();
        let was_silent = self.silent();
        self.quiet.retain(|id, _| servers.contains_key(id));

        let what = if answers {
            let time = self
                .time_since(at, |what| matches!(what, What::Some { .. }))
                .unwrap_or(Duration::ZERO);
            for (id, heard) in &servers {
                self.hear(id, *heard, time);
            }
            self.nobody = None;
            What::Some { servers }
        } else if network == Network::Gone || !was_asked {
            // What was counted stays as it is: this round says nothing about any server.
            What::NoNetwork
        } else {
            let time = self.time_since(at, |what| matches!(what, What::Nobody(_)));
            let before = self.nobody.unwrap_or(Duration::ZERO);
            self.nobody = Some(match time {
                Some(time) => before.saturating_add(time),
                // The person has heard it already, so it is not said again after the break.
                None if was_nobody => before,
                // The count begins anew. Example: a laptop wakes up, and its Wi-Fi is not back yet. What was before the
                // sleep would make "no server answers" out of that.
                None => Duration::ZERO,
            });
            What::Nobody(miss)
        };
        self.last = Some(Seen { at, what });

        let silent = self.silent();
        let mut news = Vec::new();
        for (id, miss) in &silent {
            if !was_silent.iter().any(|(was, _)| was == id) {
                news.push(News::Silent(id.clone(), *miss));
            }
        }
        for (id, _) in was_silent {
            // One that left the storage is not back.
            let answers = matches!(&self.last, Some(Seen { what: What::Some { servers }, .. })
                if servers.get(&id) == Some(&Heard::Answer));
            if answers {
                news.push(News::Back(id));
            }
        }
        match (was_nobody, self.nobody_answers()) {
            (false, true) => news.push(News::NobodyAnswers(miss)),
            (true, false) if answers => news.push(News::SomebodyAnswers),
            (true, _) | (false, false) => {}
        }
        news
    }

    /// The time since the round before this one, when that was of the same kind.
    ///
    /// `None` after a pause too ([`Pace::pause`]). Example: a laptop slept for eight hours. It asked nobody in that
    /// time, so no server was silent for eight hours.
    fn time_since(&self, at: Duration, is_same: impl Fn(&What<Id>) -> bool) -> Option<Duration> {
        let last = self.last.as_ref().filter(|last| is_same(&last.what))?;
        let time = at.saturating_sub(last.at);
        (time <= self.pace.pause).then_some(time)
    }

    fn hear(&mut self, id: &Id, heard: Heard, time: Duration) {
        let miss = match heard {
            Heard::Answer => {
                self.quiet.remove(id);
                return;
            }
            // It says nothing about the server.
            Heard::NotAsked => return,
            Heard::Nothing => Miss::NoAnswer,
            Heard::NoProof => Miss::NoProof,
        };
        match self.quiet.get_mut(id) {
            Some(quiet) => {
                quiet.time = quiet.time.saturating_add(time);
                quiet.last = miss;
            }
            None => {
                // The time counts from the first question without an answer.
                let time = Duration::ZERO;
                self.quiet.insert(id.clone(), Quiet { time, last: miss });
            }
        }
    }

    fn silent(&self) -> Vec<(Id, Miss)> {
        let is_silent = |quiet: &Quiet| match voice(LastSign::Ago(quiet.time), self.pace.limit) {
            Voice::Heard => false,
            Voice::Silent => true,
        };
        let silent = self.quiet.iter().filter(|(_, quiet)| is_silent(quiet));
        silent.map(|(id, quiet)| (id.clone(), quiet.last)).collect()
    }

    fn nobody_answers(&self) -> bool {
        self.nobody
            .is_some_and(|time| match voice(LastSign::Ago(time), self.pace.limit) {
                Voice::Heard => false,
                Voice::Silent => true,
            })
    }

    /// What holds now.
    #[must_use]
    pub fn verdict(&self) -> Verdict<Id> {
        let Some(last) = &self.last else {
            return Verdict::NotYet;
        };
        match &last.what {
            What::NoNetwork => Verdict::NoNetwork,
            What::Nobody(miss) if self.nobody_answers() => Verdict::NobodyAnswers(*miss),
            What::Nobody(_) => Verdict::NotYet,
            What::Some { servers } => {
                let silent = self.silent();
                let of = |what: Heard| servers.iter().filter(move |(_, heard)| **heard == what);
                if !silent.is_empty() {
                    Verdict::Silent(silent)
                } else if of(Heard::Nothing)
                    .chain(of(Heard::NoProof))
                    .next()
                    .is_some()
                {
                    Verdict::NotYet
                } else {
                    let not_asked: Vec<Id> =
                        of(Heard::NotAsked).map(|(id, _)| id.clone()).collect();
                    if not_asked.is_empty() {
                        Verdict::AllAnswer
                    } else {
                        Verdict::NotAllAsked(not_asked)
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "silent_test.rs"]
mod tests;
