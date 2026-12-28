//! The settings of the machines for a window: what each machine really follows, asked now, and the change that the owner of the network
//! signs and hands to every machine that answers. The others take it from the next machine that they talk to.

use std::time::Duration;

use serde_json::{json, Value};

use crate::{
    job::Store,
    refusal::Fault,
    rights::{Compute, HeavyRuns, Rule},
};

use super::{
    cli::runtime,
    client::{self, Caller, Target},
    endpoint::{self, Lan},
    keys,
    members::{self, Role},
    network, rights,
    util::Home,
};

/// The longest a machine is waited for.
const ANSWER_TIME: Duration = Duration::from_secs(12);

/// The settings that a machine works by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Follows {
    /// It said so itself. Version 0 are the defaults; `since` counts from 1970.
    Version { epoch: u64, since: u64 },
    /// It answers and takes no job, because its settings cannot be read.
    Stopped(Fault),
    /// It did not answer: what the connection said.
    Silent(String),
}

impl Follows {
    pub fn to_json(&self) -> Value {
        match self {
            Follows::Version { epoch, since } => json!({"tag": "version", "version": epoch, "since": since}),
            Follows::Stopped(fault) => json!({"tag": "stopped", "why": fault.to_json()}),
            Follows::Silent(why) => json!({"tag": "silent", "why": why}),
        }
    }
}

impl std::fmt::Display for Follows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Follows::Version { epoch, since } => write!(f, "follows version {epoch} since {}", crate::clock::iso_time(since.saturating_mul(1000))),
            Follows::Stopped(fault) => write!(f, "takes no job: {fault}"),
            Follows::Silent(why) => write!(f, "not reached: {why}"),
        }
    }
}

/// One machine of the network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub this: bool,
    /// It holds the owner key.
    pub keeper: bool,
    pub agent: bool,
    /// What the owner decided for it.
    pub rule: Rule,
    /// Whether native jobs of other machines run there.
    pub native: bool,
    pub follows: Follows,
    /// Whether it takes heavy runs of others as it is now; `None` when it did not say.
    pub heavy: Option<HeavyRuns>,
    /// Whether its hardware has confidential compute; `None` when it did not say.
    pub compute: Option<Compute>,
    pub jobs: Option<u64>,
}

/// The network with the settings of its machines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overview {
    /// The number of the settings that this machine holds.
    pub epoch: u64,
    /// The owner key is on this machine: it can change them.
    pub owner_here: bool,
    pub rows: Vec<Row>,
}

/// Asks every machine at once what it follows. The settings and the list go to the ones that have older ones, and come from the ones that
/// have newer ones. `None` for a machine in no network.
pub fn look(store: &Store, home: &Home) -> Result<Option<Overview>, String> {
    if members::load(home)?.is_none() {
        return Ok(None);
    }
    let identity = keys::load_or_create(home)?;
    let (own, me) = (identity.id(), identity.id_text());
    let targets = client::targets(home, &own)?;
    let relay = crate::mesh::settings::load(store).relay;
    let mut said: Vec<(String, Result<Value, String>)> = Vec::new();
    if !targets.is_empty() {
        said = runtime()?.block_on(async {
            let bound = endpoint::bind(&identity, relay.as_deref(), Lan::Look).await?;
            let caller = Caller::new(&bound.endpoint, home, &identity)?;
            let asking: Vec<_> = targets
                .into_iter()
                .map(|target| {
                    let (id, caller) = (target.id.clone(), caller.clone());
                    (id, tokio::spawn(async move { tokio::time::timeout(ANSWER_TIME, ask(&caller, &target)).await.unwrap_or_else(|_| Err("no answer".to_string())) }))
                })
                .collect();
            let mut said = Vec::new();
            for (id, asked) in asking {
                said.push((id, asked.await.unwrap_or_else(|_| Err("no answer".to_string()))));
            }
            bound.endpoint.close().await;
            Ok::<_, String>(said)
        })?;
    }
    said.push((me.clone(), Ok(json!({"rights": rights::pong_part(home, &me)}))));
    // both may have come with the answers
    let Some((_, view)) = members::load(home)? else { return Ok(None) };
    let held = rights::load(home).map_err(unread)?;
    let rows = view.members.iter().map(|member| {
        let id = member.id_text();
        let answer = said.iter().find(|(asked, _)| *asked == id).map_or_else(|| Err("no answer".to_string()), |(_, answer)| answer.clone());
        let part = answer.as_ref().ok().map(|pong| pong["rights"].clone());
        Row {
            name: member.name.clone(),
            this: member.id == own,
            keeper: member.role == Role::Founder,
            agent: member.role == Role::Agent,
            rule: held.as_ref().map(|held| held.record.rule_of(&id)).unwrap_or_default(),
            native: held.as_ref().is_some_and(|held| held.record.native_of(&id)),
            follows: follows_of(&answer),
            heavy: part.as_ref().and_then(|part| HeavyRuns::of_tag(part["heavy"].as_str()?)),
            compute: part.as_ref().and_then(|part| Compute::of_tag(part["compute"].as_str()?)),
            jobs: answer.as_ref().ok().and_then(|pong| pong["jobs"].as_u64()),
            id,
        }
    });
    Ok(Some(Overview { epoch: held.as_ref().map_or(0, |held| held.record.epoch), owner_here: home.owner_key_file().is_file(), rows: rows.collect() }))
}

fn unread(fault: Fault) -> String {
    format!("the settings of the machines cannot be read here: {fault}. On the machine that holds the owner key, azci network defaults sets every machine back to the defaults")
}

fn follows_of(answer: &Result<Value, String>) -> Follows {
    let part = match answer {
        Err(why) => return Follows::Silent(crate::textfmt::one_line(why, 200)),
        Ok(pong) => &pong["rights"],
    };
    match (part["epoch"].as_u64(), &part["fault"]) {
        (Some(epoch), Value::Null) => Follows::Version { epoch, since: part["since"].as_u64().unwrap_or(0) },
        (_, fault) => Follows::Stopped(Fault::from_json(fault)),
    }
}

/// How a machine is after it got what is newer.
async fn ask(caller: &Caller, target: &Target) -> Result<Value, String> {
    let link = caller.call(target).await?;
    let mut pong = caller.ping(&link).await?;
    if caller.sync(&link, &pong).await.is_some() {
        pong = caller.ping(&link).await?;
    }
    link.close();
    Ok(pong.about)
}

/// Signs `rule` for the machine `id` and hands the settings out. `was`: the rule that the change was made from; when another one holds by
/// now, nothing is signed. What each machine follows afterwards.
pub fn save(store: &Store, home: &Home, id: &str, was: &Rule, rule: Rule) -> Result<Overview, String> {
    let owner = keys::load_owner(home)?.ok_or("only the machine with the owner key changes the settings of the machines")?;
    // a record that this machine lost comes back from the others first: the settings of the other machines stay in it
    let known = look(store, home)?.ok_or_else(|| client::no_network(home))?;
    if !known.rows.iter().any(|row| row.id == id) {
        return Err("there is no such machine in the network any more".to_string());
    }
    rights::commit(home, &owner, rights::Part::Machines, |record| {
        if record.rule_of(id) != *was {
            return Err("somebody else changed the settings of this machine meanwhile".to_string());
        }
        record.set(id, rule);
        Ok(())
    })?;
    look(store, home)?.ok_or_else(|| client::no_network(home))
}

/// Switches the native jobs of other machines for the machine `id`, signs that and hands the settings out. What each machine follows afterwards.
pub fn set_native(store: &Store, home: &Home, id: &str, native: bool) -> Result<Overview, String> {
    let owner = keys::load_owner(home)?.ok_or("only the machine with the owner key changes the settings of the machines")?;
    let known = look(store, home)?.ok_or_else(|| client::no_network(home))?;
    match known.rows.iter().find(|row| row.id == id) {
        None => return Err("there is no such machine in the network any more".to_string()),
        Some(row) if row.agent => return Err("an agent of the network takes no jobs".to_string()),
        Some(_) => {}
    }
    rights::commit(home, &owner, rights::Part::Machines, |record| {
        record.set_native(id, native);
        Ok(())
    })?;
    look(store, home)?.ok_or_else(|| client::no_network(home))
}

/// Sets every machine back to the defaults and hands that out, also when the settings here cannot be read any more.
pub fn start_anew(store: &Store, home: &Home) -> Result<Overview, String> {
    let owner = keys::load_owner(home)?.ok_or("only the machine with the owner key changes the settings of the machines")?;
    rights::start_anew(home, &owner)?;
    look(store, home)?.ok_or_else(|| client::no_network(home))
}

/// Makes the machine `id` an agent of the network, or a member again.
pub fn set_agent(store: &Store, home: &Home, id: &str, on: bool) -> Result<Overview, String> {
    // drop: who has the new list; `look` asks every machine again, gives it the list, and each row says how that machine is
    drop(network::change_role(store, home, id, if on { Role::Agent } else { Role::Member })?);
    look(store, home)?.ok_or_else(|| client::no_network(home))
}

#[cfg(test)]
#[path = "rights_net_test.rs"]
mod tests;
