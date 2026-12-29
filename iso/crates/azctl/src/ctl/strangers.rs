//! `azctl node strangers`: the rows of servers and clusters that azctl leaves out, and what the
//! operator does about them.
//!
//! Example: somebody wrote a row with his own server into the control database. Every command leaves
//! the row out and says so, until the operator deletes it here with `--remove`. The other way round,
//! `--take-back` is for a database that the owner himself set back to an older state: then this
//! computer remembers newer rows than there are, and would leave its own servers out. A server that was
//! removed since then stays removed, whatever row the older database has of it.

use azlin_proto::args;
use azlin_proto::hrana::Stmt;
use serde::Serialize;

use super::config;
use super::control::Ctl;
use super::out;
use super::signed::{NotOurs, Odd, Of, Stranger};

/// What to do with the rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Show them.
    List,
    /// Delete the rows that somebody else wrote.
    Remove,
    /// Take the older rows of our servers, and forget the servers and clusters whose rows are gone. A
    /// server that was removed gets no key again: its machine joins as a new server.
    TakeBack,
}

/// One row in the answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shown {
    what: Of,
    /// The number of the server or the cluster.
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
    rows: Vec<Shown>,
}

impl Shown {
    fn of(odd: &Odd, done: bool) -> Shown {
        match odd {
            Odd::Stranger(what, s) => Shown {
                what: *what,
                id: s.id,
                name: Some(s.name.clone()),
                why: s.why.to_string(),
                done,
            },
            Odd::Gone(what, id) => Shown {
                what: *what,
                id: *id,
                name: None,
                why: format!(
                    "this computer saw the {}, and its row was deleted without azctl",
                    word(*what)
                ),
                done,
            },
        }
    }

    /// How the question calls it.
    fn named(&self) -> String {
        let what = word(self.what);
        match &self.name {
            Some(name) => format!("{what} {name:?} (number {})", self.id),
            None => format!("{what} number {}", self.id),
        }
    }
}

fn word(of: Of) -> &'static str {
    match of {
        Of::Server => "server",
        Of::Cluster => "cluster",
    }
}

impl Answer {
    /// The answer as text.
    #[must_use]
    pub fn text(&self) -> String {
        if self.rows.is_empty() {
            return "every row of a server or a cluster is ours\n".to_string();
        }
        self.rows
            .iter()
            .map(|s| {
                format!(
                    "{}{} {} {}: {}\n",
                    if s.done { "done: " } else { "" },
                    word(s.what),
                    s.id,
                    s.name.as_deref().unwrap_or("(no row)"),
                    s.why
                )
            })
            .collect()
    }
}

/// Whether `step` is for the row `s`, of a server or cluster this computer `knows` or does not.
fn takes(step: Step, s: &Stranger, knows: bool) -> bool {
    match (step, s.why) {
        (Step::List, _) => false,
        // a row with a known number is the row of a server of ours that somebody changed: it is put
        // back from a backup, not deleted
        (Step::Remove, NotOurs::Signature | NotOurs::Name | NotOurs::Address) => !knows,
        (Step::Remove, NotOurs::Removed) => true,
        (Step::Remove, NotOurs::Older) => false,
        (Step::TakeBack, NotOurs::Older) => true,
        (
            Step::TakeBack,
            NotOurs::Removed | NotOurs::Signature | NotOurs::Name | NotOurs::Address,
        ) => false,
    }
}

/// The question before `step`, naming every row.
fn question(step: Step, env: &str, rows: &[Shown]) -> String {
    let named = rows.iter().map(Shown::named).collect::<Vec<_>>().join(", ");
    match step {
        Step::List | Step::Remove => format!(
            "Delete these rows from the control database of {env}: {named}? No server is cancelled or erased"
        ),
        Step::TakeBack => format!(
            "Did you set the control database of {env} back yourself? If so, azctl takes these as the database now has them: {named}. A server without a row counts as removed from then on, for good. If you did not, somebody put old rows back or deleted rows"
        ),
    }
}

/// Shows the rows that are none of ours and the servers and clusters whose rows are gone, and does
/// `step` with them after a question.
///
/// # Errors
/// The database, the keychain or this computer's memory could not be read or written; under
/// `--json` the question, unless `yes` answers it.
pub async fn run(ctl: &Ctl, step: Step, dry_run: bool, yes: bool) -> anyhow::Result<Answer> {
    let odd = ctl.odd_rows().await?;
    let picked: Vec<bool> = ctl.seen.read(|seen| {
        odd.iter()
            .map(|row| match row {
                Odd::Stranger(Of::Server, s) => takes(step, s, seen.knows(s.id)),
                Odd::Stranger(Of::Cluster, s) => takes(step, s, seen.knows_cluster(s.id)),
                Odd::Gone(..) => step == Step::TakeBack,
            })
            .collect()
    })?;
    let to_do: Vec<&Odd> = odd
        .iter()
        .zip(&picked)
        .filter_map(|(row, picked)| picked.then_some(row))
        .collect();
    let plan: Vec<Shown> = to_do.iter().map(|row| Shown::of(row, false)).collect();
    if plan.is_empty() || dry_run {
        return Ok(Answer {
            dry_run,
            rows: odd.iter().map(|row| Shown::of(row, false)).collect(),
        });
    }
    if !config::confirm(&question(step, &ctl.env, &plan), yes)? {
        return Err(out::err(out::REFUSED, "nothing is changed".to_string()));
    }
    match step {
        Step::List => {}
        Step::Remove => {
            let stmts: Vec<Stmt> = to_do
                .iter()
                .flat_map(|row| match row {
                    Odd::Stranger(Of::Server, s) => super::fleet::remove_node_stmts(s.id),
                    Odd::Stranger(Of::Cluster, s) => {
                        vec![Stmt::new("delete from blocks where id = ?", args![s.id])]
                    }
                    Odd::Gone(..) => Vec::new(),
                })
                .collect();
            ctl.client.transaction(&stmts).await?;
        }
        Step::TakeBack => {
            ctl.seen
                .change(|seen| {
                    for row in &to_do {
                        match row {
                            Odd::Stranger(Of::Server, s) => seen.take_back(s.id, s.version),
                            // the memory holds no version of a cluster's row
                            Odd::Stranger(Of::Cluster, _) => {}
                            Odd::Gone(Of::Server, id) => seen.remove(*id),
                            Odd::Gone(Of::Cluster, id) => seen.forget_cluster(*id),
                        }
                    }
                })
                .await?;
        }
    }
    Ok(Answer {
        dry_run,
        rows: odd
            .iter()
            .zip(&picked)
            .map(|(row, picked)| Shown::of(row, *picked))
            .collect(),
    })
}

#[cfg(test)]
#[path = "strangers_tests.rs"]
mod tests;
