//! How fast each customer may ask, and how many bytes he may move in a second.
//!
//! Each has an amount that fills up again with time, up to what comes in [`AT_ONCE`]. A question takes one from the
//! first amount. Bytes are taken from the second one while they move, and it may go below zero: so a transfer that runs
//! is never cut, and the next one waits until the amount is above zero again.
//!
//! Example with 1,000 questions a second: whoever was quiet asks 4,000 at once and hears for the next one to come back
//! in a millisecond.
//!
//! The time comes in as a parameter. It has to be a clock that nobody sets, or a jump of a day would fill all amounts.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use azlin_proto::units::{ByteSize, Millis};

use super::places::Customer;

/// Whoever was quiet has as much as comes in so many milliseconds.
const AT_ONCE: i64 = 4_000;
/// More than this in a second is a slip of the operator and no speed of a server. The amounts fit into their numbers
/// with it.
const MOST: i64 = 1 << 40;
/// Customers whose amounts are full are forgotten when there are more than this. A new one begins with full amounts, so
/// it makes no difference to them.
const KEPT: usize = 4_096;
/// A row of the settings that is no rate is shown in the log up to here.
const SHOWN: usize = 40;

/// The amounts are counted in thousandths: at a rate of one a second a millisecond brings one thousandth.
const WHOLE: i64 = 1_000;

/// So much of something in a second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    /// The operator switched the limit off, with a 0.
    NoLimit,
    /// Not zero, and at most [`MOST`].
    InASecond(i64),
}

/// The two rates of every customer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rates {
    pub questions: Rate,
    pub bytes: Rate,
}

/// A row in the settings of the cluster that is no rate.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the setting `{row}` is {text:?}, and that is no number between 0 and {most}", most = MOST)]
pub struct NoRate {
    row: &'static str,
    text: String,
}

/// What came of new rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    /// They say what counted before.
    Same,
    New(Rates),
    /// The rates from before still count.
    NotRead(NoRate),
}

/// Somebody asks faster than he may.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooFast {
    /// After this he may ask again.
    pub wait: Millis,
}

/// Which amounts a question needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    /// One question.
    Question,
    /// One question, and the bytes of an object that come or go with it.
    QuestionAndBytes,
}

impl Rate {
    fn read(row: &'static str, text: Option<&str>, without: Rate) -> Result<Rate, NoRate> {
        let Some(text) = text else {
            return Ok(without);
        };
        match text.trim().parse::<i64>() {
            Ok(0) => Ok(Rate::NoLimit),
            Ok(number) if (1..=MOST).contains(&number) => Ok(Rate::InASecond(number)),
            Ok(_) | Err(_) => Err(NoRate {
                row,
                text: text.chars().take(SHOWN).collect(),
            }),
        }
    }

    /// The amount of somebody who was quiet.
    fn full(self) -> i64 {
        match self {
            Rate::NoLimit => i64::MAX,
            Rate::InASecond(number) => number.saturating_mul(AT_ONCE),
        }
    }

    /// `left`, and what came in `since`.
    fn later(self, left: i64, since: Millis) -> i64 {
        match self {
            Rate::NoLimit => i64::MAX,
            Rate::InASecond(number) => {
                let since = i64::try_from(since.get()).unwrap_or(i64::MAX);
                left.saturating_add(number.saturating_mul(since))
                    .min(self.full())
            }
        }
    }

    /// How long until `missing` came, a millisecond at least.
    fn time_for(self, missing: i64) -> Millis {
        let millis = match self {
            Rate::NoLimit => 1,
            Rate::InASecond(number) => {
                missing.saturating_add(number).saturating_sub(1) / number.max(1)
            }
        };
        Millis::new(u64::try_from(millis).unwrap_or(1).max(1))
    }
}

impl Rates {
    /// What counts when the cluster has no rows for it.
    pub const STANDARD: Rates = Rates {
        questions: Rate::InASecond(1_000),
        // 128 MiB, about 1 Gbit/s
        bytes: Rate::InASecond(128 << 20),
    };

    /// The rates out of the rows `bucket_requests_per_sec` and `bucket_bytes_per_sec`. `None`: there is no such row.
    ///
    /// # Errors
    /// A row is there and is no rate.
    pub fn read(questions: Option<&str>, bytes: Option<&str>) -> Result<Rates, NoRate> {
        let without = Rates::STANDARD;
        Ok(Rates {
            questions: Rate::read("bucket_requests_per_sec", questions, without.questions)?,
            bytes: Rate::read("bucket_bytes_per_sec", bytes, without.bytes)?,
        })
    }
}

/// What one customer has left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Left {
    questions: i64,
    bytes: i64,
    at: Millis,
}

impl Left {
    fn full(rates: Rates, now: Millis) -> Left {
        Left {
            questions: rates.questions.full(),
            bytes: rates.bytes.full(),
            at: now,
        }
    }

    fn at(self, rates: Rates, now: Millis) -> Left {
        // two questions can come in here in another order than they read the clock
        let since = now.saturating_sub(self.at);
        Left {
            questions: rates.questions.later(self.questions, since),
            bytes: rates.bytes.later(self.bytes, since),
            at: Millis::new(self.at.get().max(now.get())),
        }
    }

    fn is_full(self, rates: Rates) -> bool {
        self.questions >= rates.questions.full() && self.bytes >= rates.bytes.full()
    }
}

/// The amounts of all customers.
#[derive(Debug)]
pub struct Pace<K: Customer> {
    now: Mutex<All<K>>,
}

#[derive(Debug)]
struct All<K> {
    rates: Rates,
    /// The rows that could not be read, as long as they stand there. It goes into the log once.
    wrong: Option<NoRate>,
    left: HashMap<K, Left>,
    /// With so many the full ones are forgotten.
    tidy_at: usize,
}

impl<K: Customer> All<K> {
    /// What `who` has left at `now`.
    fn left(&mut self, who: &K, now: Millis) -> &mut Left {
        let rates = self.rates;
        if self.left.len() >= self.tidy_at && !self.left.contains_key(who) {
            self.left
                .retain(|_, left| !left.at(rates, now).is_full(rates));
            // it runs again when twice as many are there, so each new one costs the same on average
            self.tidy_at = self.left.len().saturating_mul(2).max(KEPT);
        }
        let left = self
            .left
            .entry(who.clone())
            .or_insert_with(|| Left::full(rates, now));
        *left = left.at(rates, now);
        left
    }
}

impl<K: Customer> Pace<K> {
    #[must_use]
    pub fn new(rates: Rates) -> Pace<K> {
        Pace {
            now: Mutex::new(All {
                rates,
                wrong: None,
                left: HashMap::new(),
                tidy_at: KEPT,
            }),
        }
    }

    /// The amounts are whole after every step, so they still hold when somebody panicked beside them.
    fn all(&self) -> MutexGuard<'_, All<K>> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the rates that the settings of the cluster say now. Rows that nobody can read change no rate, and stand in
    /// the log once.
    ///
    /// Whoever moved too much before the change waits for what comes in [`AT_ONCE`] at the longest. Example: 1 GiB too much
    /// is a wait of 8 seconds at 128 MiB/s. When the rate goes down to 1 MiB/s it would be 17 minutes, for bytes that he
    /// moved when he was allowed to.
    pub fn set(&self, read: Result<Rates, NoRate>) -> Heard {
        let mut all = self.all();
        match read {
            Ok(rates) => {
                all.wrong = None;
                if all.rates == rates {
                    return Heard::Same;
                }
                all.rates = rates;
                let most = rates.bytes.full().saturating_neg();
                for left in all.left.values_mut() {
                    left.bytes = left.bytes.max(most);
                }
                Heard::New(rates)
            }
            Err(why) => {
                if all.wrong.as_ref() != Some(&why) {
                    let rates = all.rates;
                    log::error!(target: "azlin::native", "azlin/1: {why}; until it is corrected these rates count: {rates:?}");
                    all.wrong = Some(why.clone());
                }
                Heard::NotRead(why)
            }
        }
    }

    /// Counts one more question.
    ///
    /// # Errors
    /// He has none left, or moved more bytes than he may. Then it is not counted.
    pub fn ask(&self, who: &K, needs: Needs, now: Millis) -> Result<(), TooFast> {
        let mut all = self.all();
        let rates = all.rates;
        let left = all.left(who, now);
        if left.questions < WHOLE {
            let missing = WHOLE.saturating_sub(left.questions);
            return Err(TooFast {
                wait: rates.questions.time_for(missing),
            });
        }
        match needs {
            Needs::QuestionAndBytes if left.bytes < 0 => {
                return Err(TooFast {
                    wait: rates.bytes.time_for(left.bytes.saturating_neg()),
                });
            }
            Needs::Question | Needs::QuestionAndBytes => {}
        }
        left.questions = left.questions.saturating_sub(WHOLE);
        Ok(())
    }

    /// Takes the bytes that moved for `who`.
    pub fn moved(&self, who: &K, bytes: ByteSize, now: Millis) {
        let mut all = self.all();
        let left = all.left(who, now);
        left.bytes = left
            .bytes
            .saturating_sub(bytes.to_i64().saturating_mul(WHOLE));
    }

    /// Of how many customers something is remembered.
    #[cfg(test)]
    fn kept(&self) -> usize {
        self.all().left.len()
    }
}

#[cfg(test)]
#[path = "pace_test.rs"]
mod tests;
