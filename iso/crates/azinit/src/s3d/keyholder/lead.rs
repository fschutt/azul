//! What the leader does for the keys of the metadata group: it makes them, tries them, lets them take over, gives every voter its copy, and
//! ends the old ones.
//!
//! An example of one look, a minute before the credential key is to change:
//!
//! ```text
//!  who has shown no box key yet?  server 3  ──► ask it, compare the answer with the signed map
//!  plan: make key 8               ──► sealed to 1, 2 and 3 ──► log
//!  plan: try key 8                ──► a signature that everybody can check ──► log
//!  plan: key 8 takes over         ──► log
//! ```
//!
//! Each step is one entry of the log, and after it the plan is asked for again. A leader that stops between two steps leaves a state from
//! which the next leader goes on.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::placement::ServerId;
use azlin_regbase::LeaderTime;
use azlin_registry::dispatch::{Answer, Command};
use azlin_registry::keys::{KeyCmd, KeyOutcome, OperatorNeed, RotationPlan, RotationRules};
use futures::future::join_all;

use super::here::{Keys, NoStep, Step};
use crate::s3d::meta::registry::issue::Leads;
use crate::s3d::Node;

/// So often the leader looks. After a key was revoked nobody gets a credential until the next one has taken over, so it is not long.
pub const EVERY: Duration = Duration::from_secs(10);

/// More steps than any state needs until the plan is empty: a new identity key, a key made, tried and taking over, copies, old ones ended.
const ROUNDS: usize = 8;

/// What this work needs from the node. The tests have a smaller one.
pub trait Group: Sync {
    fn now(&self) -> LeaderTime;

    /// The public half of the box key of another server, as that server says it. Nobody believes it before it fits to the signed map.
    fn box_key(&self, server: ServerId) -> impl Future<Output = Result<String, String>> + Send;

    /// Writes the command into the log and waits until it is applied.
    fn log(&self, cmd: KeyCmd) -> impl Future<Output = Result<KeyOutcome, String>> + Send;
}

impl Group for Node {
    fn now(&self) -> LeaderTime {
        Leads::now(self)
    }

    async fn box_key(&self, server: ServerId) -> Result<String, String> {
        let said = self.cluster.box_key(u64::from(server)).await;
        said.map_err(|why| why.to_string())
    }

    async fn log(&self, cmd: KeyCmd) -> Result<KeyOutcome, String> {
        match Leads::log(self, &Command::GroupKey(cmd)).await {
            Ok(Answer::GroupKey(outcome)) => Ok(outcome),
            Ok(other) => Err(format!("the log gave another answer: {other:?}")),
            Err(why) => Err(why.to_string()),
        }
    }
}

/// The work of the leader, for as long as the server runs. The other servers look only whether they are the leader now.
pub async fn run(node: Arc<Node>) {
    let mut told = Told::default();
    let mut every = tokio::time::interval(EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        if !node.raft.is_leader().await {
            continue;
        }
        let looked = look(&*node, &node.keys).await;
        if let Some((level, line)) = told.next(&looked) {
            crate::event!(level, "group_keys", "{line}");
        }
    }
}

/// What came of one look.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Looked {
    /// So many commands were logged and changed something.
    pub done: usize,
    /// What only the operator can do.
    pub needs: Vec<OperatorNeed>,
    /// Steps that did not go, each with its reason. The next look tries them again.
    pub failed: Vec<String>,
}

/// One thing that a plan asks for.
enum Do {
    /// A step that needs a key.
    Step(Step),
    /// A command that needs none.
    Log(KeyCmd),
}

/// What `plan` asks for, in the order in which it is done.
fn all_of(plan: &RotationPlan) -> Vec<Do> {
    let mut all = Vec::new();
    // the newest map may name the identity key that this server has made
    if !plan.needs.is_empty() {
        all.push(Do::Step(Step::Identity));
    }
    all.extend(plan.stage.map(|next| Do::Step(Step::NextKey(next))));
    all.extend(plan.probe.map(|_| Do::Step(Step::Try)));
    let takes_over = plan.activate.map(|epoch| KeyCmd::Activate { epoch });
    all.extend(takes_over.map(Do::Log));
    let copies = plan.reseal.iter();
    all.extend(copies.map(|(kind, epoch, to)| Do::Step(Step::CopyFor(*kind, *epoch, *to))));
    let ended = plan.retire.iter();
    all.extend(ended.map(|epoch| Do::Log(KeyCmd::Retire { epoch: *epoch })));
    all
}

/// Asks the other voters for the box keys that this server does not have yet. A server that is away is asked again at the next look.
async fn ask_the_others(
    group: &impl Group,
    keys: &Keys,
    failed: &mut Vec<String>,
) -> Result<(), NoStep> {
    let asked = keys.to_ask().await?.into_iter().map(|server| async move {
        let key = group.box_key(server).await;
        (server, key)
    });
    for (server, key) in join_all(asked).await {
        let why = match key {
            Ok(key) => match keys.showed(server, key).await {
                Ok(()) => continue,
                Err(why) => why.to_string(),
            },
            Err(why) => why,
        };
        failed.push(format!("the box key of server {server}: {why}"));
    }
    Ok(())
}

/// Does everything that is due for the keys of the group.
///
/// # Errors
/// There is no plan, or the log took no entry: then another server may be the leader by now.
pub async fn look(group: &impl Group, keys: &Keys) -> Result<Looked, NoStep> {
    let mut looked = Looked::default();
    ask_the_others(group, keys, &mut looked.failed).await?;
    let said = looked.failed.len();
    for _ in 0..ROUNDS {
        // a step that failed in the round before is tried again, and is told once
        looked.failed.truncate(said);
        let now = group.now();
        let plan = keys.plan(now, RotationRules::DEFAULT).await?;
        let mut changed = 0;
        for one in all_of(&plan) {
            let cmd = match one {
                Do::Log(cmd) => cmd,
                Do::Step(step) => match keys.step(step, now).await {
                    Ok(cmd) => cmd,
                    // the operator has not signed it yet; `needs` says so
                    Err(NoStep::NotNamed) => continue,
                    Err(why) => {
                        looked.failed.push(why.to_string());
                        continue;
                    }
                },
            };
            match group.log(cmd).await.map_err(NoStep::Fault)? {
                KeyOutcome::Done => changed += 1,
                KeyOutcome::Stale => {}
                KeyOutcome::Refused(why) => looked.failed.push(format!("refused: {why:?}")),
            }
        }
        looked.done += changed;
        looked.needs = plan.needs;
        if changed == 0 {
            break;
        }
    }
    Ok(looked)
}

/// The sentence for the operator.
fn sentence(need: OperatorNeed) -> &'static str {
    match need {
        OperatorNeed::Voters => "the metadata has no list of the servers that vote",
        OperatorNeed::FirstIdentity => {
            "the metadata group has no identity key yet: sign a map with the one that the status shows"
        }
        OperatorNeed::IdentityInMap => {
            "the signed map does not name the identity key of the metadata group: sign a map with the one that the status shows"
        }
        OperatorNeed::IdentityRevoked => {
            "the identity key of the metadata group was revoked: sign a map with the one that the status shows"
        }
        OperatorNeed::IdentityOlderThanSeen => {
            "the metadata was set back to before the newest identity key: sign a map with the one that the status shows"
        }
        OperatorNeed::IdentityHeldByAStranger => {
            "a server that does not vote any more has a copy of the identity key: sign a map with the one that the status shows"
        }
        OperatorNeed::NumbersTooFarApart => {
            "this server remembers a number of a key that is far above all in the metadata"
        }
    }
}

/// Everything that a person has to know about a look, in one line. Empty: all is well.
fn line_of(looked: &Result<Looked, NoStep>) -> String {
    match looked {
        Ok(looked) => {
            let needs = looked.needs.iter().map(|need| sentence(*need).to_string());
            let lines: Vec<String> = needs.chain(looked.failed.iter().cloned()).collect();
            lines.join("; ")
        }
        Err(why) => why.to_string(),
    }
}

/// Writes what is wrong into the log of the server when it changes, and not at every look.
#[derive(Default)]
pub struct Told {
    last: String,
}

impl Told {
    /// The line to write, if there is a new one.
    pub fn next(&mut self, looked: &Result<Looked, NoStep>) -> Option<(log::Level, String)> {
        let line = line_of(looked);
        if line == self.last {
            return None;
        }
        self.last.clone_from(&line);
        Some(if line.is_empty() {
            (
                log::Level::Info,
                "the keys of the metadata group are in order".to_string(),
            )
        } else {
            (log::Level::Warn, line)
        })
    }
}

#[cfg(test)]
#[path = "lead_test.rs"]
mod tests;
