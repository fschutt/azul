//! A Wing-Gong style linearizability checker for one S3 key used as a register with compare-and-swap
//! (§16.4, I3). Operations carry real-time intervals; the model is a register whose value is its ETag.
//!
//! - `Cas { expect, value }`: a PUT with `If-Match: expect` (or `If-None-Match: *` when `expect` is
//!   `None`), answered `Ok(new_etag)`, `Failed` (412) or `Unknown` (a timeout: it may or may not have taken
//!   effect, at any point after its start).
//! - `Read`: a GET answered with the current ETag (`None` = NoSuchKey) or `Unknown`.
//!
//! The search linearizes operations one at a time, only ever picking an operation that no completed,
//! not-yet-linearized operation ended before (the real-time constraint), and memoizes `(linearized set,
//! state)` so a history of a few thousand operations checks in well under a second.

use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Cas {
        expect: Option<String>,
        value: String,
    },
    Read,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// CAS applied with the resulting ETag; Read saw this ETag (`None` = the key did not exist).
    Ok(Option<String>),
    /// CAS was refused (412) or the read failed with a definite error.
    Failed,
    /// No answer (timeout, connection reset): the effect is unknown.
    Unknown,
}

#[derive(Debug, Clone)]
pub struct Event {
    pub client: usize,
    pub op: Op,
    /// Monotonic nanoseconds.
    pub start: u128,
    pub end: u128,
    pub outcome: Outcome,
    /// The ETag the CAS produced, if known (`Outcome::Ok`).
    pub etag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct State {
    /// The register's current ETag (`None`: absent).
    etag: Option<String>,
}

/// Which outcomes an operation could have produced from `state`; returns the states after.
fn step(state: &State, ev: &Event) -> Vec<State> {
    match (&ev.op, &ev.outcome) {
        (Op::Read, Outcome::Ok(seen)) => {
            if *seen == state.etag {
                vec![state.clone()]
            } else {
                vec![]
            }
        }
        (Op::Read, Outcome::Failed) | (Op::Read, Outcome::Unknown) => vec![state.clone()],
        (Op::Cas { expect, .. }, Outcome::Ok(new)) => {
            let matches = match expect {
                None => state.etag.is_none(),
                Some(e) => state.etag.as_ref() == Some(e),
            };
            if matches {
                vec![State { etag: new.clone() }]
            } else {
                vec![]
            }
        }
        (Op::Cas { expect, .. }, Outcome::Failed) => {
            let matches = match expect {
                None => state.etag.is_none(),
                Some(e) => state.etag.as_ref() == Some(e),
            };
            if matches {
                vec![]
            } else {
                vec![state.clone()]
            }
        }
        (Op::Cas { expect, .. }, Outcome::Unknown) => {
            // Either it never happened, or it happened (if the precondition held) with an ETag we never
            // saw: model that as "some etag" = the recorded etag if any, else a synthetic one.
            let matches = match expect {
                None => state.etag.is_none(),
                Some(e) => state.etag.as_ref() == Some(e),
            };
            let mut out = vec![state.clone()];
            if matches {
                out.push(State {
                    etag: Some(
                        ev.etag
                            .clone()
                            .unwrap_or_else(|| format!("?{}-{}", ev.client, ev.start)),
                    ),
                });
            }
            out
        }
    }
}

/// `Ok(())` when the history is linearizable, else a description of the first contradiction found.
pub fn check(history: &[Event], initial: Option<String>) -> Result<(), String> {
    let n = history.len();
    if n == 0 {
        return Ok(());
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| history[i].start);
    let hist: Vec<&Event> = order.iter().map(|&i| &history[i]).collect();
    if search(&hist, State { etag: initial }) {
        Ok(())
    } else {
        Err(format!(
            "no linear order explains the history of {n} operations"
        ))
    }
}

/// Which operations are linearized, one bit each: the memo keeps one per visited state, so a
/// long history must not cost a byte per operation there.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Linearized(Vec<u64>);

impl Linearized {
    fn new(n: usize) -> Linearized {
        Linearized(vec![0; n.div_ceil(64)])
    }
    fn has(&self, i: usize) -> bool {
        self.0[i / 64] & (1 << (i % 64)) != 0
    }
    fn set(&mut self, i: usize, on: bool) {
        if on {
            self.0[i / 64] |= 1 << (i % 64);
        } else {
            self.0[i / 64] &= !(1 << (i % 64));
        }
    }
}

/// One state of the search: the register after the operations linearized so far.
struct Frame {
    state: State,
    /// The earliest end among the completed operations not linearized yet: no operation that
    /// starts after it may go next (the real-time order).
    min_end: u128,
    /// The next operation to try from this state.
    cursor: usize,
    /// The operation being tried (linearized while its successor states are explored) and the
    /// successor states still to explore.
    trying: Option<usize>,
    pending: Vec<State>,
}

/// Depth-first over the orders the real-time constraint allows, with an explicit stack: the
/// depth is the history's length, too deep for the call stack in a long run.
fn search(hist: &[&Event], initial: State) -> bool {
    let n = hist.len();
    let mut lin = Linearized::new(n);
    let mut seen: HashSet<(Linearized, Option<String>)> = HashSet::new();
    let min_end = |lin: &Linearized| {
        hist.iter()
            .enumerate()
            .filter(|(i, e)| !lin.has(*i) && e.outcome != Outcome::Unknown)
            .map(|(_, e)| e.end)
            .min()
            .unwrap_or(u128::MAX)
    };
    seen.insert((lin.clone(), initial.etag.clone()));
    let mut frames = vec![Frame {
        min_end: min_end(&lin),
        state: initial,
        cursor: 0,
        trying: None,
        pending: Vec::new(),
    }];
    while let Some(top) = frames.last_mut() {
        if let Some(next) = top.pending.pop() {
            // every operation of the frames below and this one's is linearized
            if frames.len() == n {
                return true;
            }
            if seen.insert((lin.clone(), next.etag.clone())) {
                frames.push(Frame {
                    min_end: min_end(&lin),
                    state: next,
                    cursor: 0,
                    trying: None,
                    pending: Vec::new(),
                });
            }
            continue;
        }
        if let Some(i) = top.trying.take() {
            lin.set(i, false);
        }
        while top.cursor < n {
            let i = top.cursor;
            top.cursor += 1;
            if lin.has(i) || hist[i].start > top.min_end {
                continue;
            }
            let mut after = step(&top.state, hist[i]);
            if after.is_empty() {
                continue;
            }
            // popped from the end: the successors in the order `step` gives them
            after.reverse();
            lin.set(i, true);
            top.trying = Some(i);
            top.pending = after;
            break;
        }
        if top.trying.is_none() {
            frames.pop();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(client: usize, op: Op, start: u128, end: u128, outcome: Outcome) -> Event {
        let etag = match &outcome {
            Outcome::Ok(e) => e.clone(),
            _ => None,
        };
        Event {
            client,
            op,
            start,
            end,
            outcome,
            etag,
        }
    }

    /// TESTREVIEW27 linearizability.rs:226: no test rejected a history whose only fault is a CAS
    /// refused although its precondition held, so a checker that accepted every refusal passed.
    #[test]
    fn a_refusal_whose_precondition_held_is_caught() {
        // a create on an empty register refused: nothing could have made the key exist
        let h = vec![ev(
            0,
            Op::Cas {
                expect: None,
                value: "a".into(),
            },
            0,
            10,
            Outcome::Failed,
        )];
        assert!(
            check(&h, None).is_err(),
            "a refused create on an empty key passed"
        );
        // the same refusal with a create before it is fine
        let ok = vec![
            ev(
                1,
                Op::Cas {
                    expect: None,
                    value: "b".into(),
                },
                0,
                5,
                Outcome::Ok(Some("e1".into())),
            ),
            ev(
                0,
                Op::Cas {
                    expect: None,
                    value: "a".into(),
                },
                6,
                10,
                Outcome::Failed,
            ),
        ];
        assert!(check(&ok, None).is_ok());
    }

    #[test]
    fn simple_cas_chain_is_linearizable() {
        let h = vec![
            ev(
                0,
                Op::Cas {
                    expect: None,
                    value: "a".into(),
                },
                0,
                10,
                Outcome::Ok(Some("e1".into())),
            ),
            ev(
                1,
                Op::Cas {
                    expect: None,
                    value: "b".into(),
                },
                5,
                12,
                Outcome::Failed,
            ),
            ev(0, Op::Read, 20, 25, Outcome::Ok(Some("e1".into()))),
            ev(
                1,
                Op::Cas {
                    expect: Some("e1".into()),
                    value: "c".into(),
                },
                30,
                40,
                Outcome::Ok(Some("e2".into())),
            ),
            ev(
                0,
                Op::Cas {
                    expect: Some("e1".into()),
                    value: "d".into(),
                },
                35,
                45,
                Outcome::Failed,
            ),
            ev(0, Op::Read, 50, 55, Outcome::Ok(Some("e2".into()))),
        ];
        assert!(check(&h, None).is_ok());
    }

    /// A long run writes the same hot key tens of thousands of times: the check walks the history
    /// as deep as it is long, so it may not use the call stack for that (the chaos run's azctl
    /// died of a stack overflow in I3 after a 14-minute scenario).
    #[test]
    fn a_history_of_twenty_thousand_operations_checks_without_running_out_of_stack() {
        let n = 20_000u128;
        let mut h = Vec::new();
        let mut prev: Option<String> = None;
        for i in 0..n {
            let etag = Some(format!("e{i}"));
            h.push(ev(
                (i % 4) as usize,
                Op::Cas {
                    expect: prev.clone(),
                    value: format!("v{i}"),
                },
                i * 10,
                i * 10 + 5,
                Outcome::Ok(etag.clone()),
            ));
            prev = etag;
        }
        assert!(check(&h, None).is_ok());
        // and the last write lost: no order explains a read of the first version at the end
        h.push(ev(
            0,
            Op::Read,
            n * 10 + 1,
            n * 10 + 2,
            Outcome::Ok(Some("e0".into())),
        ));
        assert!(check(&h, None).is_err());
    }

    #[test]
    fn lost_write_is_caught() {
        let h = vec![
            ev(
                0,
                Op::Cas {
                    expect: None,
                    value: "a".into(),
                },
                0,
                10,
                Outcome::Ok(Some("e1".into())),
            ),
            ev(0, Op::Read, 20, 25, Outcome::Ok(None)),
        ];
        assert!(check(&h, None).is_err());
    }

    #[test]
    fn two_winners_are_caught() {
        let h = vec![
            ev(
                0,
                Op::Cas {
                    expect: Some("e0".into()),
                    value: "a".into(),
                },
                0,
                10,
                Outcome::Ok(Some("e1".into())),
            ),
            ev(
                1,
                Op::Cas {
                    expect: Some("e0".into()),
                    value: "b".into(),
                },
                1,
                11,
                Outcome::Ok(Some("e2".into())),
            ),
        ];
        assert!(check(&h, Some("e0".into())).is_err());
    }

    #[test]
    fn unknown_outcome_may_or_may_not_apply() {
        let h = vec![
            ev(
                0,
                Op::Cas {
                    expect: None,
                    value: "a".into(),
                },
                0,
                10,
                Outcome::Unknown,
            ),
            ev(1, Op::Read, 20, 25, Outcome::Ok(None)),
            ev(
                1,
                Op::Cas {
                    expect: None,
                    value: "b".into(),
                },
                30,
                35,
                Outcome::Ok(Some("e1".into())),
            ),
        ];
        assert!(check(&h, None).is_ok());
        let h2 = vec![
            ev(
                0,
                Op::Cas {
                    expect: None,
                    value: "a".into(),
                },
                0,
                10,
                Outcome::Unknown,
            ),
            ev(
                1,
                Op::Cas {
                    expect: None,
                    value: "b".into(),
                },
                30,
                35,
                Outcome::Failed,
            ),
            ev(1, Op::Read, 40, 45, Outcome::Ok(Some("?0-0".into()))),
        ];
        assert!(check(&h2, None).is_ok(), "the unknown write took effect");
    }
}
