//! `azctl node strangers`: the rows of `nodes` that azctl leaves out, and what the operator does
//! about them.
//!
//! Example: somebody wrote a row with his own server into the control database. Every command leaves
//! the row out and says so, until the operator deletes it here with `--remove`. The other way round,
//! `--take-back` is for a database that the owner himself set back to an older state: then this
//! computer remembers newer rows than there are, and would leave its own servers out.

use serde::Serialize;

use super::config;
use super::control::Ctl;
use super::out;
use super::signed::{NotOurs, Stranger};

/// What to do with the rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Show them.
    List,
    /// Delete the rows that somebody else wrote.
    Remove,
    /// Take the older rows of our servers, and forget the servers whose rows are gone.
    TakeBack,
}

/// One row in the answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shown {
    /// The server's number.
    id: i64,
    /// The name in the row; none where the row is gone.
    name: Option<String>,
    why: String,
    /// Whether this run did the step with it.
    done: bool,
}

/// What the command found and did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Answer {
    dry_run: bool,
    servers: Vec<Shown>,
}

impl Answer {
    /// The answer as text.
    #[must_use]
    pub fn text(&self) -> String {
        if self.servers.is_empty() {
            return "every server's row is ours\n".to_string();
        }
        self.servers
            .iter()
            .map(|s| {
                format!(
                    "{}{} {}: {}\n",
                    if s.done { "done: " } else { "" },
                    s.id,
                    s.name.as_deref().unwrap_or("(no row)"),
                    s.why
                )
            })
            .collect()
    }
}

/// Whether `step` is for the row `s`, of a server this computer `knows` or does not.
fn takes(step: Step, s: &Stranger, knows: bool) -> bool {
    match (step, s.why) {
        (Step::List, _) => false,
        // a row with a known number is the row of a server of ours that somebody changed: it is put
        // back from a backup, not deleted
        (Step::Remove, NotOurs::Signature | NotOurs::Name | NotOurs::Address) => !knows,
        (Step::Remove, NotOurs::Removed) => true,
        (Step::Remove, NotOurs::Older) => false,
        (Step::TakeBack, NotOurs::Removed | NotOurs::Older) => true,
        (Step::TakeBack, NotOurs::Signature | NotOurs::Name | NotOurs::Address) => false,
    }
}

/// The question before `step`, naming every row.
fn question(step: Step, env: &str, rows: &[Shown]) -> String {
    let named = rows
        .iter()
        .map(|s| match &s.name {
            Some(name) => format!("{name:?} (number {})", s.id),
            None => format!("number {}", s.id),
        })
        .collect::<Vec<_>>()
        .join(", ");
    match step {
        Step::List | Step::Remove => format!(
            "Delete these rows of servers from the control database of {env}: {named}? No server is cancelled or erased"
        ),
        Step::TakeBack => format!(
            "Did you set the control database of {env} back yourself? If so, azctl takes these servers as the database now has them: {named}. If not, somebody put old rows back or deleted rows, and a server that you removed would get keys again"
        ),
    }
}

/// Shows the rows that are none of ours and the servers whose rows are gone, and does `step` with
/// them after a question.
///
/// # Errors
/// The database, the keychain or this computer's memory could not be read or written; under
/// `--json` the question, unless `yes` answers it.
pub async fn run(ctl: &Ctl, step: Step, dry_run: bool, yes: bool) -> anyhow::Result<Answer> {
    let (strangers, gone) = ctl.strange_servers().await?;
    let known: Vec<bool> = ctl
        .seen
        .read(|seen| strangers.iter().map(|s| seen.knows(s.id)).collect())?;
    let picked: Vec<bool> = strangers
        .iter()
        .zip(known)
        .map(|(s, knows)| takes(step, s, knows))
        .collect();
    let shown = |done: bool| -> Vec<Shown> {
        let rows = strangers.iter().zip(&picked).map(|(s, picked)| Shown {
            id: s.id,
            name: Some(s.name.clone()),
            why: s.why.to_string(),
            done: done && *picked,
        });
        let missing = gone.iter().map(|id| Shown {
            id: *id,
            name: None,
            why: "this computer saw the server, and its row was deleted without azctl".to_string(),
            done: done && step == Step::TakeBack,
        });
        rows.chain(missing).collect()
    };
    let to_do: Vec<Shown> = shown(true).into_iter().filter(|s| s.done).collect();
    if to_do.is_empty() || dry_run {
        return Ok(Answer {
            dry_run,
            servers: shown(false),
        });
    }
    if !config::confirm(&question(step, &ctl.env, &to_do), yes)? {
        return Err(out::err(out::REFUSED, "nothing is changed".to_string()));
    }
    let rows = strangers.iter().zip(&picked).filter(|(_, p)| **p);
    match step {
        Step::List => {}
        Step::Remove => {
            let stmts: Vec<_> = rows
                .flat_map(|(s, _)| super::fleet::remove_node_stmts(s.id))
                .collect();
            ctl.client.transaction(&stmts).await?;
        }
        Step::TakeBack => {
            let rows: Vec<(i64, i64)> = rows.map(|(s, _)| (s.id, s.version)).collect();
            ctl.seen
                .change(|seen| {
                    rows.iter().for_each(|(id, v)| seen.take_back(*id, *v));
                    gone.iter().for_each(|id| seen.remove(*id));
                })
                .await?;
        }
    }
    Ok(Answer {
        dry_run,
        servers: shown(true),
    })
}

#[cfg(test)]
#[path = "strangers_tests.rs"]
mod tests;
