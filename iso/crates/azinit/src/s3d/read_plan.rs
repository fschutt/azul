//! Whom a read asks for the shards of one chunk, and in which order: a [`ReadPlan`] says what to ask next and is told
//! what came. It has no network and no clock, so the read ([`super::read_chunk`]) and the simulation of a cluster make
//! the same choices.
//!
//! A read asks for one position more than it needs, and for another one after each that failed. A position is asked of
//! the servers of its first candidates, one after the other. When these positions cannot give enough any more, all
//! other members of the map are asked for the ones that failed. When nothing comes for a while, the next server and the
//! next position are asked without waiting for an answer, and in the end all others. Each server is asked once for a
//! position.
//!
//! One example with three datacenters: one was dark, and a chunk was written with its two shards in the other two. It
//! serves again, and before the repair has brought them home a disk elsewhere fails. Then three shards are at home. The
//! other two can be read, but the first candidates of their positions are all in the datacenter that was dark.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use azlin_proto::placement::map::ServerId;
use azlin_proto::placement::{Placement, SHARDS};

use super::Placed;

/// Questions to the other servers that run at once when the first ones do not have enough shards. After each silence as
/// many again: a few servers that hang must not hold up the ones that answer.
const ELSEWHERE_AT_ONCE: usize = 12;

/// Why a server is asked for a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Seat {
    /// One of the first candidate disks of the position is there.
    First,
    /// It is any other member of the map.
    Elsewhere,
}

/// "Do you have the shard of this position, on any of your disks?"
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Question {
    pub pos: u8,
    pub server: ServerId,
    pub seat: Seat,
}

/// What came of a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard {
    /// The whole shard.
    Found,
    /// No shard: the server does not have it, or it is broken, or the server is busy, or its time ran out.
    NotThere,
}

/// How long to wait for the next answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Patience {
    /// After a silence ([`ReadPlan::silent`]) there are more to ask.
    Silence,
    /// Everybody was asked. Only an answer helps.
    Answer,
}

/// What a read does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Send these, and ask for the next step.
    Ask(Vec<Question>),
    /// Wait for an answer to any question that was sent.
    Wait(Patience),
    /// There are enough shards.
    Enough,
    /// Everybody has answered, and there are not enough.
    GivenUp,
}

/// See the top of this file.
#[derive(Debug, Clone)]
pub struct ReadPlan {
    enough: usize,
    /// The positions that nobody was asked for yet, the best ones first.
    next: VecDeque<u8>,
    /// For each position the servers of its first candidates that were not asked yet.
    first: BTreeMap<u8, VecDeque<ServerId>>,
    /// For each position all other members, each with whether it is down. A position leaves this when its questions go to
    /// `others`.
    elsewhere: BTreeMap<u8, Vec<(bool, ServerId)>>,
    /// The questions to other members that wait. Those to servers that are down come last.
    others: BTreeSet<(bool, u8, ServerId)>,
    /// How many of these may run at once: none as long as the first servers can give enough.
    most: usize,
    /// To be sent with the next step.
    send: Vec<Question>,
    /// Sent, and nothing came yet.
    running: BTreeSet<Question>,
    found: BTreeSet<u8>,
    asked_elsewhere: usize,
}

impl ReadPlan {
    /// A read that needs `enough` of the six shards of a chunk in group `pg`.
    pub fn new(view: &Placed, pg: u32, placement: &Placement, enough: usize) -> ReadPlan {
        let next: VecDeque<u8> = view.read_order(pg).into();
        let first = |pos: &u8| {
            let servers = view.first_servers(pg, placement, *pos);
            (*pos, VecDeque::from(servers))
        };
        let elsewhere = |pos: &u8| (*pos, view.other_servers(pg, placement, *pos));
        let mut plan = ReadPlan {
            enough,
            first: next.iter().map(first).collect(),
            elsewhere: next.iter().map(elsewhere).collect(),
            next,
            others: BTreeSet::new(),
            most: 0,
            send: Vec::new(),
            running: BTreeSet::new(),
            found: BTreeSet::new(),
            asked_elsewhere: 0,
        };
        for _ in 0..=enough {
            plan.open_next();
        }
        plan
    }

    /// What to do now.
    pub fn step(&mut self) -> Step {
        if self.found.len() >= self.enough {
            return Step::Enough;
        }
        let can_come = self.found.len().saturating_add(self.open().len());
        if self.next.is_empty() && can_come < self.enough {
            self.most = self.most.max(ELSEWHERE_AT_ONCE);
        }
        self.ask_others();
        if !self.send.is_empty() {
            let send = std::mem::take(&mut self.send);
            self.running.extend(send.iter().copied());
            return Step::Ask(send);
        }
        if self.running.is_empty() {
            return Step::GivenUp;
        }
        let more = !self.next.is_empty()
            || !self.others.is_empty()
            || self.elsewhere.keys().any(|pos| !self.found.contains(pos))
            || self.open().iter().any(|pos| self.has_first(*pos));
        Step::Wait(if more {
            Patience::Silence
        } else {
            Patience::Answer
        })
    }

    /// Something came for `question`.
    pub fn answered(&mut self, question: Question, heard: Heard) {
        if !self.running.remove(&question) {
            return;
        }
        let pos = question.pos;
        match (heard, question.seat) {
            (Heard::Found, _) => {
                self.found.insert(pos);
            }
            (Heard::NotThere, Seat::Elsewhere) => {}
            (Heard::NotThere, Seat::First) => {
                self.ask_first(pos);
                if !self.found.contains(&pos) && !self.open().contains(&pos) {
                    self.widen(pos);
                    self.open_next();
                }
            }
        }
    }

    /// Nothing came for a while. The ones that were asked may answer later, and more are asked beside them.
    pub fn silent(&mut self) {
        for pos in self.open() {
            self.ask_first(pos);
        }
        if self.next.is_empty() {
            self.most = self.most.saturating_add(ELSEWHERE_AT_ONCE);
            let all: Vec<u8> = self.elsewhere.keys().copied().collect();
            for pos in all {
                self.widen(pos);
            }
        } else {
            self.open_next();
        }
    }

    /// How many questions went to servers that are not among the first of their position.
    pub fn asked_elsewhere(&self) -> usize {
        self.asked_elsewhere
    }

    /// The positions without a shard whose first servers may still give one.
    fn open(&self) -> BTreeSet<u8> {
        let asked = self.running.iter().chain(&self.send);
        asked
            .filter(|q| q.seat == Seat::First && !self.found.contains(&q.pos))
            .map(|q| q.pos)
            .collect()
    }

    /// Whether some of the first servers of `pos` were not asked yet.
    fn has_first(&self, pos: u8) -> bool {
        self.first.get(&pos).is_some_and(|left| !left.is_empty())
    }

    /// Begins with the next position.
    fn open_next(&mut self) {
        if let Some(pos) = self.next.pop_front() {
            self.ask_first(pos);
        }
    }

    /// Asks the next one of the first servers of `pos`, if there is one.
    fn ask_first(&mut self, pos: u8) {
        if self.found.contains(&pos) {
            return;
        }
        let server = self.first.get_mut(&pos).and_then(VecDeque::pop_front);
        self.send.extend(server.map(|server| Question {
            pos,
            server,
            seat: Seat::First,
        }));
    }

    /// From now on the other members may be asked for `pos` too.
    fn widen(&mut self, pos: u8) {
        let servers = self.elsewhere.remove(&pos).unwrap_or_default();
        let servers = servers.into_iter();
        self.others
            .extend(servers.map(|(down, server)| (down, pos, server)));
    }

    fn ask_others(&mut self) {
        let asked = self.running.iter();
        let mut running = asked.filter(|q| q.seat == Seat::Elsewhere).count();
        while running < self.most {
            let Some((_, pos, server)) = self.others.pop_first() else {
                break;
            };
            if !self.found.contains(&pos) {
                self.send.push(Question {
                    pos,
                    server,
                    seat: Seat::Elsewhere,
                });
                running = running.saturating_add(1);
                self.asked_elsewhere = self.asked_elsewhere.saturating_add(1);
            }
        }
    }
}

#[cfg(test)]
#[path = "read_plan_test.rs"]
mod tests;
