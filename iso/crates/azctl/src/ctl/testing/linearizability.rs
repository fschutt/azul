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
    let mut linearized = vec![false; n];
    let mut seen: HashSet<(Vec<bool>, Option<String>)> = HashSet::new();
    let mut stack: Vec<usize> = Vec::new();
    let found = search(
        &hist,
        &mut linearized,
        State { etag: initial },
        &mut seen,
        &mut stack,
        0,
    );
    if found {
        Ok(())
    } else {
        Err(format!(
            "no linear order explains the history of {n} operations"
        ))
    }
}

fn search(
    hist: &[&Event],
    lin: &mut Vec<bool>,
    state: State,
    seen: &mut HashSet<(Vec<bool>, Option<String>)>,
    stack: &mut Vec<usize>,
    done: usize,
) -> bool {
    if done == hist.len() {
        return true;
    }
    if !seen.insert((lin.clone(), state.etag.clone())) {
        return false;
    }
    // The earliest end among not-yet-linearized completed operations bounds what may go next.
    let min_end = hist
        .iter()
        .enumerate()
        .filter(|(i, e)| !lin[*i] && e.outcome != Outcome::Unknown)
        .map(|(_, e)| e.end)
        .min()
        .unwrap_or(u128::MAX);
    for i in 0..hist.len() {
        if lin[i] || hist[i].start > min_end {
            continue;
        }
        for next in step(&state, hist[i]) {
            lin[i] = true;
            stack.push(i);
            if search(hist, lin, next, seen, stack, done + 1) {
                return true;
            }
            stack.pop();
            lin[i] = false;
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
