//! One round of questions, in the order that RFC 10049 section 8.2 asks for.
//!
//! The servers are asked one after the other, and then all of them once more. Every question after the first holds the hash of the answer
//! before it. So each answer proves that it was made after the one before, and if a later answer names an earlier time than the exactness
//! of both allows, one of the two servers signed a wrong time, and everybody can see it.
//!
//! The network code of the server does this:
//!
//! ```text
//! loop
//!     Measurement::next(32 random bytes)   -> a question, or the round is over
//!     send it, wait up to MAX_DELAY
//!     each packet that arrives             -> Measurement::answered: on Refused wait on, on Taken go on
//!     none in time                         -> Measurement::unanswered
//! Measurement::readings                    -> crate::sources::assess_sources
//! Measurement::contradiction               -> the status page
//! ```
//!
//! A packet that does not verify does not end the wait: somebody else can send one faster than the real server.

use azlin_proto::units::Millis;

use super::request::{Nonce, Request};
use super::response::{verify, ResponseFault, Verified};
use super::servers::{ServerEntry, ServerList};
use crate::clock::{Elapsed, SteadyTime, WallTime};
use crate::sources::{SourceId, SourceKind, SourceReading};

/// Each server is asked so many times in a round.
pub const TIMES_ASKED: usize = 2;

/// An answer that takes longer says too little about the time (est.).
pub const MAX_DELAY: Millis = Millis::new(5_000);

/// A question of a round.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    turn: usize,
    server: ServerEntry,
    random: [u8; 32],
    request: Request,
}

impl Question {
    /// Whom to ask.
    #[must_use]
    pub const fn server(&self) -> &ServerEntry {
        &self.server
    }

    /// What to send.
    #[must_use]
    pub fn packet(&self) -> &[u8] {
        self.request.packet()
    }
}

/// What a round does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// Ask this.
    Ask(Box<Question>),
    /// All questions were asked.
    Done,
}

/// What became of a packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answered {
    /// It is the answer.
    Taken,
    /// It is not. Wait on.
    Refused(ResponseFault),
    /// It is the answer, and it came too late to be of use.
    TooSlow,
    /// The question was answered or given up before.
    OutOfTurn,
}

/// An answer that was taken, with its question.
#[derive(Clone, Debug)]
struct Exchange {
    question: Question,
    answer: Vec<u8>,
    verified: Verified,
    delay: Millis,
    received: SteadyTime,
}

/// Two signed answers that cannot both be right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contradiction {
    /// The server whose answer came first.
    pub earlier: SourceId,
    /// The server whose answer came later and names an earlier time.
    pub later: SourceId,
}

/// One link of the proof, as section 8.4.1 lists it. Together the links show to everybody in which order the answers were made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link<'a> {
    /// The key of the server.
    pub key: &'a [u8; 32],
    /// The random bytes that were hashed with the answer before. For the first question they are the random number itself.
    pub random: &'a [u8; 32],
    /// The question that was sent.
    pub request: &'a [u8],
    /// The answer that arrived.
    pub answer: &'a [u8],
}

/// A round of questions.
#[derive(Clone, Debug)]
pub struct Measurement {
    servers: Vec<ServerEntry>,
    turn: usize,
    taken: Vec<Exchange>,
}

impl Measurement {
    /// A round with `servers` servers of the list, at least three. `random` was just drawn; it decides which.
    #[must_use]
    pub fn new(list: &ServerList, random: u64, servers: usize) -> Measurement {
        Measurement {
            servers: list.pick(random, servers),
            turn: 0,
            taken: Vec::new(),
        }
    }

    /// The next question. `random` is 32 bytes that were just drawn, new ones for each question.
    #[must_use]
    pub fn next(&self, random: [u8; 32]) -> Next {
        if self.turn >= self.servers.len().saturating_mul(TIMES_ASKED) {
            return Next::Done;
        }
        let Some(server) = self.servers.iter().cycle().nth(self.turn) else {
            return Next::Done;
        };
        let nonce = match self.taken.last() {
            None => Nonce::drawn(random),
            Some(before) => Nonce::after(&before.answer, &random),
        };
        let request = Request::new(nonce, server.key);
        Next::Ask(Box::new(Question {
            turn: self.turn,
            server: server.clone(),
            random,
            request,
        }))
    }

    /// Takes a packet that arrived for a question. `sent` and `received` are readings of the steady clock.
    pub fn answered(
        &mut self,
        question: &Question,
        packet: &[u8],
        sent: SteadyTime,
        received: SteadyTime,
    ) -> Answered {
        if question.turn != self.turn {
            return Answered::OutOfTurn;
        }
        let verified = match verify(packet, &question.request) {
            Ok(verified) => verified,
            Err(fault) => return Answered::Refused(fault),
        };
        self.turn += 1;
        let delay = match received.since(sent) {
            Elapsed::Passed(delay) if delay <= MAX_DELAY => delay,
            Elapsed::Passed(_) | Elapsed::NotTheSameClock => return Answered::TooSlow,
        };
        self.taken.push(Exchange {
            question: question.clone(),
            answer: packet.to_vec(),
            verified,
            delay,
            received,
        });
        Answered::Taken
    }

    /// No answer came in time. The round goes on with the next server.
    pub fn unanswered(&mut self, question: &Question) {
        if question.turn == self.turn {
            self.turn += 1;
        }
    }

    /// The answers for [`crate::sources::assess_sources`]. The server saw the question somewhere between sending and receiving. The
    /// middle of the two is taken, and half of the way is added to what the server says about its exactness.
    #[must_use]
    pub fn readings(&self) -> Vec<SourceReading> {
        self.taken
            .iter()
            .map(|exchange| {
                let half = Millis::new(exchange.delay.get().div_ceil(2));
                SourceReading {
                    source: exchange.question.server.source,
                    kind: SourceKind::Roughtime,
                    operator: exchange.question.server.operator,
                    time: WallTime::from_leader(exchange.verified.midpoint()).later(half),
                    radius: exchange.verified.radius().to_millis().saturating_add(half),
                    read_at: exchange.received,
                }
            })
            .collect()
    }

    /// The first two answers that cannot both be right. The time is still the one in the middle; the operator is told which server to
    /// look at.
    #[must_use]
    pub fn contradiction(&self) -> Option<Contradiction> {
        let answers: Vec<Verified> = self
            .taken
            .iter()
            .map(|exchange| exchange.verified)
            .collect();
        let (earlier, later) = first_contradiction(&answers)?;
        let source = |at: usize| {
            self.taken
                .get(at)
                .map(|exchange| exchange.question.server.source)
        };
        Some(Contradiction {
            earlier: source(earlier)?,
            later: source(later)?,
        })
    }

    /// The proof of the order of all answers.
    pub fn proof(&self) -> impl Iterator<Item = Link<'_>> {
        self.taken.iter().map(|exchange| Link {
            key: exchange.question.server.key.as_bytes(),
            random: &exchange.question.random,
            request: exchange.question.request.packet(),
            answer: &exchange.answer,
        })
    }
}

/// The places of two answers of a round that cannot both be right: the first was there before the second was asked for, and even so its
/// earliest time is later than the latest time of the second (section 8.2).
#[must_use]
pub fn first_contradiction(answers: &[Verified]) -> Option<(usize, usize)> {
    let earliest = |answer: &Verified| {
        answer
            .midpoint()
            .as_secs()
            .saturating_sub(answer.radius().get())
    };
    let latest = |answer: &Verified| {
        answer
            .midpoint()
            .as_secs()
            .saturating_add(answer.radius().get())
    };
    answers.iter().enumerate().find_map(|(at, first)| {
        let later = answers
            .iter()
            .skip(at + 1)
            .position(|second| earliest(first) > latest(second))?;
        Some((at, at + 1 + later))
    })
}

#[cfg(test)]
#[path = "measure_test.rs"]
mod measure_test;
