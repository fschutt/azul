//! What the leader of the metadata group does without anybody asking for it.
//!
//! - **The signed map.** The registry gets the newest one, with the keys it checks with and the servers that vote ([`super::map`]).
//! - **The keys of the group.** The key that signs the credentials lives for thirty days. Seven days before its end the leader makes the
//!   next one, tries it, and lets it take over on the day. A server that has a vote since a minute ago gets its sealed copies.
//! - **What is due.** The rows of a device that nobody let in end after a week, and a step that waited for its day counts.
//! - **What the operator says.** His orders about accounts, and the keys that he has ended, come from the control
//!   database ([`Operator`]).
//! - **The accounts that go.** What their owners have deleted fourteen days ago goes, some hundred rows with each entry ([`deletions`]).
//!
//! Every look begins with the rows, so there is no place where the work could be stopped half way: a leader that dies between two steps
//! leaves rows in which the next leader finds the step that is missing.
//!
//! The first identity key of a new group goes this way:
//!
//! ```text
//!  server 2 makes a key ─► the operator signs a map that names it ─► server 2 seals a copy for each voter ─► the leader logs it
//! ```
//!
//! Only server 2 has that key, and by then another server may lead. So each server looks whether the map names a key that it has made.
//!
//! Each server asks the others for their box keys, not only the leader. An example: server 1 leads and burns while server 3 is switched off.
//! Now server 2 leads. The operator revokes a key, and the next one is sealed to server 3 as well, which cannot be asked.

use std::sync::Arc;
use std::time::Duration;

use azlin_regbase::{LeaderTime, LogIndex, MetaGroupId};
use azlin_registry::canon::{from_slice, to_vec};
use azlin_registry::dispatch::tick::{tick, TickCmd, Ticked};
use azlin_registry::dispatch::{Answer, Broken, Command, Entry, Stopped};
use azlin_registry::entries::LogOf;
use azlin_registry::keys::{KeyCmd, KeyOutcome, KeyStatus, KeyTrouble, OperatorNeed, RotationPlan};
use azlin_registry::rows::{KeyFailure, KeyKind};
use azlin_registry::store::PageLimit;
use azlin_registry::{ApplyCtx, ApplyError, RegistryRead, StoreError, Sure};
use tokio::time::MissedTickBehavior;

use super::checks::Follows;
use super::deletions;
use super::issue::Leads;
use super::look::follows;
use super::map::Bringer;
use super::operator::Operator;
use crate::s3d::keyholder::ask::{the_others, Voters};
use crate::s3d::keyholder::{Keys, NoStep, Step};
use crate::s3d::meta::StateMachine;
use crate::s3d::{Node, NodeError};

/// How often a server looks at the keys. A new leader begins within this time.
const LOOK: Duration = Duration::from_secs(5);

/// In every one of so many looks the leader does what is due: once a minute.
const LOOKS_TO_WHAT_IS_DUE: u32 = 12;

/// The most steps for the keys in one look. A group of seven servers that gets both kinds of keys needs about twenty.
const STEPS_MOST: usize = 64;

/// The most entries in one look for what is due. What is left over waits a minute.
const PAGES_MOST: usize = 16;

/// What a look found that a person has to know. The same again is not said again.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    /// What only the operator can do, with a signed map.
    pub needs: Vec<OperatorNeed>,
    /// What did not work, one line each.
    pub faults: Vec<String>,
}

impl Report {
    /// Writes down what is new in it since `before`.
    fn say(&self, before: &Report) {
        for need in self
            .needs
            .iter()
            .filter(|need| !before.needs.contains(need))
        {
            crate::event!(
                log::Level::Warn,
                "group_keys",
                "the operator has to sign a map: {}",
                in_words(*need)
            );
        }
        for fault in self
            .faults
            .iter()
            .filter(|fault| !before.faults.contains(fault))
        {
            crate::event!(log::Level::Error, "group_keys", "{fault}");
        }
    }
}

/// What the operator has to do, for a person.
const fn in_words(need: OperatorNeed) -> &'static str {
    match need {
        OperatorNeed::Voters => "the metadata group knows no server that votes yet",
        OperatorNeed::FirstIdentity => {
            "the metadata group has no identity key yet, so nobody gets a credential"
        }
        OperatorNeed::IdentityInMap => {
            "it does not name the identity key that the metadata group has"
        }
        OperatorNeed::IdentityRevoked => {
            "the identity key of the metadata group was revoked, and it has to name a new one"
        }
        OperatorNeed::IdentityOlderThanSeen => {
            "the database was set back to an older identity key, and it has to name a new one"
        }
        OperatorNeed::IdentityHeldByAStranger => {
            "a server that has no vote any more had the identity key, and it has to name a new one"
        }
        OperatorNeed::NumbersTooFarApart => {
            "this server remembers much higher key numbers than the database has"
        }
    }
}

/// Whether this server leads the metadata group in a look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Leads,
    Follows,
}

/// Runs for as long as the node does.
pub async fn run(node: Arc<Node>) {
    let mut looks = tokio::time::interval(LOOK);
    looks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // what the last looks found: the same fault is not told every five seconds
    let mut keys = Report::default();
    let mut due: Vec<String> = Vec::new();
    let mut bringer = Bringer::default();
    let mut operator = Operator::default();
    let mut stranger = None;
    let mut number: u32 = 0;
    loop {
        looks.tick().await;
        if !is_ours(&node.sm, &mut stranger).await {
            continue;
        }
        let role = if node.raft.is_leader().await {
            Role::Leads
        } else {
            Role::Follows
        };
        // first: the keys of the group are sealed to the servers that vote by the newest map
        if let (Role::Leads, Some(maps)) = (role, node.control.map()) {
            if let Err(why) = bringer.look(&*node, maps).await {
                log::warn!(target: "azlin::registry", "the signed map did not come into the registry: {why}");
            }
        }
        let report = look_at_keys(&*node, &*node, &node.keys, role).await;
        report.say(&keys);
        keys = report;
        match role {
            Role::Leads => {}
            Role::Follows => {
                hand_over_identity(&node).await;
                due.clear();
                bringer = Bringer::default();
                operator = Operator::default();
                number = 0;
                continue;
            }
        }
        if number % LOOKS_TO_WHAT_IS_DUE == 0 {
            for notice in operator.look(&*node, &*node).await {
                notice.write();
            }
            let mut faults = do_what_is_due(&*node).await;
            faults.extend(deletions::go_on(&*node, &*node).await);
            for fault in faults.iter().filter(|fault| !due.contains(fault)) {
                crate::event!(log::Level::Error, "meta_corrupt", "{fault}");
            }
            due = faults;
        }
        number = number.wrapping_add(1);
    }
}

/// Whether the registry follows the root key of this server. When it does not, this server gives nothing out: no credential, and no copy of a
/// key of the group to a server that another root key lets vote. The operator hears of it once.
async fn is_ours(sm: &StateMachine, said: &mut Option<Follows>) -> bool {
    let follows = match follows(sm).await {
        Ok(follows) => follows,
        Err(why) => {
            log::warn!(target: "azlin::registry", "the registry cannot be read now: {why}");
            return false;
        }
    };
    match &follows {
        Follows::Ours | Follows::NobodyYet => {
            *said = None;
            true
        }
        Follows::Another { theirs, ours } => {
            if said.as_ref() != Some(&follows) {
                crate::event!(
                    log::Level::Error,
                    "map_refused",
                    "the metadata group follows the root key {}, and this server was set up with {}: it answers no question about accounts",
                    theirs.root,
                    ours.root
                );
                *said = Some(follows);
            }
            false
        }
    }
}

/// The part of a look that is about the keys of the group. A server that does not lead logs nothing, and has nothing to report: the leader
/// says it.
async fn look_at_keys(
    leader: &impl Leads,
    voters: &impl Voters,
    keys: &Keys,
    role: Role,
) -> Report {
    keys.catch_up().await;
    // each voter shows its box key once, before something is sealed to it
    let not_shown = the_others(voters, keys).await;
    match role {
        Role::Leads => {
            let mut report = look_after_keys(leader, keys).await;
            report.faults.extend(not_shown);
            report
        }
        Role::Follows => {
            for why in not_shown {
                log::debug!(target: "azlin::group_keys", "{why}");
            }
            Report::default()
        }
    }
}

/// One step for the keys.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Do {
    /// It needs a key that this server has.
    Make(Step),
    /// The rows say everything that it needs.
    Log(KeyCmd),
}

/// Whether a new identity key would help. The map may name one already.
const fn wants_an_identity(need: OperatorNeed) -> bool {
    match need {
        OperatorNeed::FirstIdentity
        | OperatorNeed::IdentityInMap
        | OperatorNeed::IdentityRevoked
        | OperatorNeed::IdentityOlderThanSeen
        | OperatorNeed::IdentityHeldByAStranger => true,
        OperatorNeed::Voters | OperatorNeed::NumbersTooFarApart => false,
    }
}

/// The steps of a plan, the ones first that others wait for: nobody certifies a credential key without the identity key, and a voter
/// without a copy cannot lead the group with it.
fn steps(plan: &RotationPlan) -> Vec<Do> {
    let mut steps = Vec::new();
    if plan.needs.iter().any(|need| wants_an_identity(*need)) {
        steps.push(Do::Make(Step::Identity));
    }
    let copies = plan.reseal.iter();
    steps.extend(copies.map(|(kind, epoch, to)| Do::Make(Step::CopyFor(*kind, *epoch, *to))));
    steps.extend(plan.stage.map(|_| Do::Make(Step::NextKey)));
    steps.extend(plan.probe.map(|_| Do::Make(Step::Try)));
    steps.extend(
        plan.activate
            .map(|epoch| Do::Log(KeyCmd::Activate { epoch })),
    );
    let over = plan.retire.iter();
    steps.extend(over.map(|epoch| Do::Log(KeyCmd::Retire { epoch: *epoch })));
    steps
}

/// Does everything that is to do for the keys of the group now. After each step it asks for a new plan, because the step has changed the
/// rows.
///
/// A server that does not know what time it is makes no key and certifies none. It has nothing to report then: that its clock is wrong is told
/// by whoever looks after the clock, and another server leads soon.
pub async fn look_after_keys(leader: &impl Leads, keys: &Keys) -> Report {
    let mut faults = Vec::new();
    for _ in 0..STEPS_MOST {
        let now = match leader.now() {
            Ok(now) => now,
            Err(why) => {
                log::warn!(target: "azlin::group_keys", "the work for the keys of the metadata group waits: {why}");
                return Report::default();
            }
        };
        let plan = match keys.plan(now).await {
            Ok(plan) => plan,
            Err(why) => {
                faults.push(format!(
                    "there is no plan for the keys of the metadata group: {why}"
                ));
                return Report {
                    needs: Vec::new(),
                    faults,
                };
            }
        };
        // a step that cannot be done now does not hold the others up: the one server that has a key may be switched off
        faults.clear();
        let mut went_on = false;
        for step in steps(&plan) {
            match carry_out(leader, keys, step, now).await {
                Ok(Went::On) => {
                    went_on = true;
                    break;
                }
                Ok(Went::Nowhere) => {}
                Err(why) => faults.push(why),
            }
        }
        if !went_on {
            match keys.status(now).await {
                Ok(status) => faults.extend(troubles(&status)),
                Err(why) => faults.push(format!(
                    "the state of the keys of the metadata group is not known: {why}"
                )),
            }
            return Report {
                needs: plan.needs,
                faults,
            };
        }
    }
    faults.push("the steps for the keys of the metadata group have no end".into());
    Report {
        needs: Vec::new(),
        faults,
    }
}

/// What is wrong with the keys when no step is left, one line each. A key that failed its trial is the first example: that it failed is
/// logged as a step that went well, and the next key is made ten minutes later.
fn troubles(status: &KeyStatus) -> Vec<String> {
    let trial = status.failing.iter().map(|why| {
        let number = status.waiting.map_or(0, |epoch| epoch.get());
        let why = why_not(*why);
        format!("the next credential key (number {number}) does not work: {why}. The one before it goes on signing")
    });
    // the operator hears from `needs` why there is no key
    let waits_for_him = status.needs.iter().any(|need| need.stops_rotation());
    let faults = status.faults.iter();
    let faults = faults.filter(|fault| !(waits_for_him && **fault == KeyTrouble::NoActiveKey));
    trial
        .chain(faults.map(|fault| fault_in_words(*fault)))
        .collect()
}

const fn why_not(failure: KeyFailure) -> &'static str {
    match failure {
        KeyFailure::CertificateRefused => "the certificate from the identity key is refused",
        KeyFailure::SignFailed => "it makes no signature",
        KeyFailure::VerifyFailed => "its signature does not count",
        KeyFailure::SealOpenFailed => "the copy of this server does not open",
        KeyFailure::ProbeTimedOut => "the trial took too long",
        KeyFailure::Other => "a credential that it signed is refused",
    }
}

const fn name_of(kind: KeyKind) -> &'static str {
    match kind {
        KeyKind::Identity => "identity key",
        KeyKind::Credential => "credential key",
    }
}

fn fault_in_words(fault: KeyTrouble) -> String {
    match fault {
        KeyTrouble::Pins(why) => why.to_string(),
        KeyTrouble::Anchors(why) => why.to_string(),
        KeyTrouble::NoActiveKey => {
            "the metadata group has no key that signs credentials, so nobody gets one".into()
        }
        KeyTrouble::ActiveOlderThanSeen => {
            "the database names a credential key that ended long ago: it was set back".into()
        }
        KeyTrouble::RowsBehind(kind) => format!(
            "this server remembers a higher number of the {} than the database has: it was set back",
            name_of(kind)
        ),
        KeyTrouble::Overdue => {
            "the credential key should have been replaced by now, and its certificate ends soon".into()
        }
        KeyTrouble::ChainBroken => "the certificate of the credential key does not count any more".into(),
        KeyTrouble::HeldByAStranger => {
            "a server that has no vote any more has a copy of the credential key".into()
        }
        KeyTrouble::NoCopyHere(kind) => {
            format!("this server has no copy of the {} yet", name_of(kind))
        }
    }
}

/// What came of one step.
enum Went {
    /// The rows are other ones now.
    On,
    /// There was nothing to change.
    Nowhere,
}

/// Does one step. An error is one line for the operator.
async fn carry_out(
    leader: &impl Leads,
    keys: &Keys,
    step: Do,
    now: LeaderTime,
) -> Result<Went, String> {
    let cmd = match step {
        Do::Log(cmd) => cmd,
        Do::Make(step) => match keys.step(step, now).await {
            Ok(cmd) => cmd,
            // it waits for the operator, or for the server that has made the key
            Err(NoStep::NotNamed) => return Ok(Went::Nowhere),
            // another leader was faster
            Err(NoStep::NotDue) => return Ok(Went::Nowhere),
            Err(why) => return Err(format!("a step for the keys of the metadata group: {why}")),
        },
    };
    log_key(leader, cmd).await
}

/// Logs one step for the keys.
async fn log_key(leader: &impl Leads, cmd: KeyCmd) -> Result<Went, String> {
    match leader.log(&Command::GroupKey(cmd)).await {
        Ok(Answer::GroupKey(KeyOutcome::Done)) => Ok(Went::On),
        // another leader was faster
        Ok(Answer::GroupKey(KeyOutcome::Stale)) => Ok(Went::Nowhere),
        Ok(Answer::GroupKey(KeyOutcome::Refused(why))) => Err(format!(
            "the metadata group refused a step for its keys: {why:?}"
        )),
        Ok(other) => Err(format!(
            "the metadata group gave the answer to another order: {other:?}"
        )),
        Err(why) => Err(format!("a step for the keys was not logged: {why}")),
    }
}

/// Gives the leader the identity key that this server has made, when the newest map names it.
async fn hand_over_identity(node: &Node) {
    let now = match node.now() {
        Ok(now) => now,
        Err(why) => {
            log::debug!(target: "azlin::group_keys", "the identity key of this server is not handed over now: {why}");
            return;
        }
    };
    let plan = match node.keys.plan(now).await {
        Ok(plan) => plan,
        // the leader says it if it is so there too
        Err(why) => {
            log::debug!(target: "azlin::group_keys", "no plan for the keys here: {why}");
            return;
        }
    };
    if !plan.needs.iter().any(|need| wants_an_identity(*need)) {
        return;
    }
    let cmd = match node.keys.step(Step::Identity, now).await {
        Ok(cmd) => cmd,
        Err(NoStep::NotNamed) => return,
        Err(why) => {
            log::warn!(target: "azlin::group_keys", "the map names the identity key that this server has made, and it cannot be handed over: {why}");
            return;
        }
    };
    let order = to_vec(&Command::GroupKey(cmd));
    let handed = node.at_leader("/rpc/registry/identity", &order, || async {
        identity_of_a_server(node, &order).await
    });
    if let Err(why) = handed.await {
        log::warn!(target: "azlin::group_keys", "the leader has not taken the identity key of this server: {why}");
    }
}

/// The leader logs the identity key that another server has made.
///
/// That server cannot bring a key of its own choice in: at the apply every voter checks that the signed map in the registry names the key,
/// and that whoever sends it has it.
///
/// # Errors
/// It is another order, the group refused it, or it was not logged.
pub async fn identity_of_a_server(leader: &impl Leads, order: &[u8]) -> Result<(), NodeError> {
    let order: Command = from_slice(order).map_err(|why| NodeError::Internal(why.to_string()))?;
    match order {
        Command::GroupKey(cmd @ KeyCmd::InstallIdentity { .. }) => log_key(leader, cmd)
            .await
            .map(drop)
            .map_err(NodeError::Internal),
        _ => Err(NodeError::Internal(
            "another server may send an identity key here and no other order".into(),
        )),
    }
}

/// What the regular work would do now.
struct Due {
    /// It would change a row.
    changes: bool,
    contradictions: Vec<String>,
}

/// Does what is due because time went by, and gives a line for each part that did not go, for example because two rows contradict each
/// other.
///
/// The leader first asks his own rows whether there is something to do. A cluster in which nobody does anything writes no entry a minute.
pub async fn do_what_is_due(leader: &impl Leads) -> Vec<String> {
    let order = TickCmd {
        limit: PageLimit::MAX,
    };
    let mut faults = Vec::new();
    for _ in 0..PAGES_MOST {
        let now = match leader.now() {
            Ok(now) => now,
            // The next look tries again, and by then another server may lead.
            Err(why) => {
                log::warn!(target: "azlin::registry", "what is due in the registry waits: {why}");
                break;
            }
        };
        // What would be due if the servers agree on the time. Without that the entry is not logged (`raft::clock::gate`).
        let ctx = ApplyCtx::new(MetaGroupId::FIRST, LogIndex::new(0), now, Sure::Agreed);
        let due = leader
            .look_with(move |view, checks| would_do(view, &Entry { ctx, checks }, &order))
            .await;
        let due = match due {
            Ok(due) => due,
            Err(why) => {
                faults.push(format!("what is due in the registry was not read: {why}"));
                break;
            }
        };
        // A list that contradicts its tables rests for an hour, so the next page does not name it again. Another part does, each time.
        add_new(&mut faults, due.contradictions);
        if !due.changes {
            break;
        }
        match leader.log(&Command::Tick(order)).await {
            Ok(Answer::Tick(ticked)) => add_new(&mut faults, contradictions_of(&ticked)),
            // The servers do not agree on the time now. The next look tries again.
            Ok(Answer::Stopped(Stopped::TimeNotAgreed)) => break,
            Ok(other) => {
                faults.push(format!(
                    "the registry gave the answer to another order: {other:?}"
                ));
                break;
            }
            // another server leads now, or most of them are away: the next look tries again
            Err(why @ (NodeError::Unavailable(_) | NodeError::MaybeApplied(_))) => {
                log::warn!(target: "azlin::registry", "what is due in the registry was not logged: {why}");
                break;
            }
            // The next look would come to the same end. Example: a row is damaged, so no server can apply this entry.
            Err(why) => {
                faults.push(format!("what is due in the registry is not done: {why}"));
                break;
            }
        }
    }
    faults
}

/// Adds the lines that are not there yet.
fn add_new(faults: &mut Vec<String>, more: Vec<String>) {
    for line in more {
        if !faults.contains(&line) {
            faults.push(line);
        }
    }
}

fn would_do(
    view: &dyn RegistryRead,
    entry: &Entry<'_>,
    order: &TickCmd,
) -> Result<Due, StoreError> {
    match tick(&view, entry, order) {
        Ok(applied) => Ok(Due {
            changes: !applied.changes.is_empty(),
            contradictions: contradictions_of(&applied.reply),
        }),
        Err(ApplyError::Store(why)) => Err(why),
        Err(ApplyError::Invariant(broken)) => Ok(Due {
            changes: false,
            contradictions: vec![contradiction("the regular work", &broken.into())],
        }),
    }
}

fn contradictions_of(ticked: &Ticked) -> Vec<String> {
    // each part by its name: a new one does not compile until it stands here
    let Ticked {
        teams,
        begins,
        revocations,
        invitations,
        accounts,
        keys,
        sync,
    } = ticked;
    let parts = [
        ("the team logs", teams.as_ref().err()),
        ("the new devices", begins.as_ref().err()),
        ("the revocations", revocations.as_ref().err()),
        ("the invitations", invitations.as_ref().err()),
        ("the accounts", accounts.as_ref().err()),
        ("the keys of the group", keys.as_ref().err()),
        ("the files and the logs", sync.as_ref().err()),
    ];
    let broken = parts
        .iter()
        .filter_map(|(part, broken)| Some((part, (*broken)?)));
    let mut lines: Vec<String> = broken
        .map(|(part, broken)| contradiction(part, broken))
        .collect();
    // The run went on without these: nobody can change such a list until somebody has looked at it.
    let lists = teams.iter().flat_map(|settled| &settled.contradictions);
    lines.extend(lists.map(|one| {
        let account = &one.account;
        let list = match &one.log {
            LogOf::Team => format!("the team log of {account:?}"),
            LogOf::Space(space) => format!("the member list of {space:?}, {account:?}"),
        };
        contradiction(&list, &one.broken)
    }));
    lines
}

fn contradiction(part: &str, broken: &Broken) -> String {
    format!(
        "two rows of the registry contradict each other ({part}): {}",
        broken.name()
    )
}

#[cfg(test)]
#[path = "upkeep_test.rs"]
mod tests;
