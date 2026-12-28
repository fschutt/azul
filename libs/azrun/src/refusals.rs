//! What the engines of a site asked of the kernel and were refused. A guest inside the engine cannot make such a call, so one of them says that somebody
//! got out of it, or that the list of the engine lacks a call (`libs/syscalls/src/engine.txt`).

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use azlin_syscalls::{name_of, Machine, Refused};
use serde_json::{json, Value};

/// The most kinds that are counted one by one. What comes after them is in the sum.
const MOST_KINDS: usize = 64;

/// Whether a refusal is the first of its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Heard {
    First,
    Again,
}

#[derive(Debug, Default)]
struct Counts {
    all: u64,
    kinds: BTreeMap<Refused, u64>,
}

/// The counts, since the runner started.
#[derive(Debug, Default)]
pub struct Refusals(Mutex<Counts>);

impl Refusals {
    pub fn heard(&self, refused: Refused) -> Heard {
        let mut counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        counts.all += 1;
        let full = counts.kinds.len() >= MOST_KINDS;
        match counts.kinds.get_mut(&refused) {
            Some(count) => {
                *count += 1;
                Heard::Again
            }
            None if full => Heard::Again,
            None => {
                counts.kinds.insert(refused, 1);
                Heard::First
            }
        }
    }

    /// `{ "all": 3, "kinds": [{ "kind": "call", "number": 101, "name": "ptrace", "times": 3 }] }`.
    #[must_use]
    pub fn view(&self) -> Value {
        let counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let name = |refused: &Refused| match refused {
            Refused::Call(number) => Machine::here().and_then(|machine| name_of(*number, machine)),
            Refused::Socket(_) | Refused::Namespace | Refused::LimitsOfAnother | Refused::Request(_) | Refused::Setting(_) | Refused::Option(_) | Refused::Command(_) | Refused::Address | Refused::Sending | Refused::Opening => None,
        };
        let kinds: Vec<Value> = counts.kinds.iter().map(|(refused, times)| json!({ "kind": refused.word(), "number": refused.number(), "name": name(refused), "times": times })).collect();
        json!({ "all": counts.all, "kinds": kinds })
    }
}

#[cfg(test)]
#[path = "refusals_test.rs"]
mod tests;
