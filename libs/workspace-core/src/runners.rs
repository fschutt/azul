//! Runners: the company's runner machines, what each may do, which secrets it may see, which
//! agents may send it runs, and the opt-in for confidential compute.
//!
//! A runner is a server with the role [`ServerRole::Runner`]: its address, its key and its health
//! are the server's. This module holds what the company decides about it. The decisions are
//! switches: a runner starts with every one off.
//!
//! No secret VALUE is ever here. A secret is a name; a runner may see a name or not. The value
//! stays where the secret is kept, and goes to a runner for one job and only when the runner may
//! see it. A name that looks like a value (a token, a key) is refused, so that a pasted secret
//! never reaches the saved workspace. The decisions leave the app as signed settings
//! ([`crate::runner_settings`]), which a runner reads and holds a job against.
//!
//! The confidential compute switch only records the choice. It is off for every runner until
//! somebody turns it on and says that they understand what it does. The planner that uses the
//! choice is another work. Agents are modelled the same way: which agents may send runs to which
//! runner is a setting, and no scheduler is here.
//!
//! Every command checks who acts first, then the shape of the request, then the caps. It changes
//! nothing when it refuses, and raises `rev` by one when it changes something.

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Action, Added, Id, ServerRole, Workspace},
    checks::Level,
    limits::{cap_text, Limits},
    words::{Outcome, Words},
};

/// What a runner may be asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Duty {
    /// Build the company's programs.
    Build,
    /// Run the company's tests.
    Test,
}

impl Duty {
    /// Every duty, in the order the screens show them.
    pub const ALL: [Duty; 2] = [Duty::Build, Duty::Test];

    /// The name of the duty, as a localization key.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            Duty::Build => "azworkspace-runners-duty-build",
            Duty::Test => "azworkspace-runners-duty-test",
        })
    }
}

/// The name of a secret a runner may see. Never its value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretRef {
    /// `sec-<n>`.
    pub id: Id,
    /// "Pages deploy key".
    pub name: String,
}

/// An agent that may send runs to the runners. A new agent is not confirmed: it may be given no
/// runner until somebody has looked at it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRef {
    /// `agt-<n>`.
    pub id: Id,
    /// "Docs agent".
    pub name: String,
    /// Whether an admin confirmed it.
    pub confirmed: bool,
}

/// The confidential compute choice of one runner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compute {
    /// Takes part: the runner takes sealed jobs from other teams. Off by default.
    pub on: bool,
    /// Only while the runner is idle. On by default.
    pub idle_only: bool,
    /// The day it was turned on.
    pub since: Option<u32>,
}

impl Default for Compute {
    fn default() -> Compute {
        Compute { on: false, idle_only: true, since: None }
    }
}

/// What the company decided about one runner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerSetting {
    /// The id of the server that is the runner.
    pub runner: Id,
    /// What it may do.
    pub duties: Vec<Duty>,
    /// The secrets it may see, by id. Saved as `sees`: the saved file has no word that stands for a
    /// secret, and a test of the file keeps it so.
    #[serde(rename = "sees")]
    pub secrets: Vec<Id>,
    /// The agents that may send runs here, by id.
    pub agents: Vec<Id>,
    /// Whether the team's computers may send heavy runs here.
    pub team_offload: bool,
    /// The confidential compute choice.
    pub compute: Compute,
}

impl RunnerSetting {
    /// What a runner starts with: it builds and tests, sees no secret, takes runs from no agent,
    /// and does not take part in compute.
    #[must_use]
    pub fn new(runner: &str) -> RunnerSetting {
        RunnerSetting { runner: runner.to_string(), duties: Duty::ALL.to_vec(), secrets: Vec::new(), agents: Vec::new(), team_offload: false, compute: Compute::default() }
    }
}

/// The runners' side of the workspace: the lists and one setting per runner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Runners {
    /// The secrets that may be given to a runner, by name. Saved as `kept_names`, for the same reason.
    #[serde(rename = "kept_names")]
    pub secrets: Vec<SecretRef>,
    /// The agents that may be given a runner.
    pub agents: Vec<AgentRef>,
    /// One setting per runner that has one. A runner without one has the defaults.
    pub settings: Vec<RunnerSetting>,
    /// The next number for an id.
    pub counter: u64,
    /// Raised by every change. The signed settings carry it, so a runner takes the newest.
    pub rev: u64,
    /// The settings that were last written to the folder of the drive, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<PublishedMark>,
}

/// What the last publish of the signed settings looked like: the revision and a short digest of
/// the document, so that a change the revision does not count (an address) is seen too.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishedMark {
    /// The revision the document carried.
    pub rev: u64,
    /// The first 16 bytes of the SHA-384 of the document, in hexadecimal.
    pub digest: String,
}

impl Default for Runners {
    fn default() -> Runners {
        Runners { secrets: Vec::new(), agents: Vec::new(), settings: Vec::new(), counter: 1, rev: 0, published: None }
    }
}

impl Runners {
    /// The setting of a runner: its own, or the defaults.
    #[must_use]
    pub fn setting(&self, runner: &str) -> RunnerSetting {
        self.settings.iter().find(|s| s.runner == runner).cloned().unwrap_or_else(|| RunnerSetting::new(runner))
    }

    /// The secret with this id.
    #[must_use]
    pub fn secret(&self, id: &str) -> Option<&SecretRef> {
        self.secrets.iter().find(|s| s.id == id)
    }

    /// The agent with this id.
    #[must_use]
    pub fn agent(&self, id: &str) -> Option<&AgentRef> {
        self.agents.iter().find(|a| a.id == id)
    }

    fn next_id(&mut self, prefix: &str) -> Id {
        let id = format!("{prefix}-{}", self.counter);
        self.counter += 1;
        id
    }

    fn setting_mut(&mut self, runner: &str) -> &mut RunnerSetting {
        let at = match self.settings.iter().position(|s| s.runner == runner) {
            Some(at) => at,
            None => {
                self.settings.push(RunnerSetting::new(runner));
                self.settings.len() - 1
            }
        };
        &mut self.settings[at]
    }
}

/// Who acts, and the caps that hold.
#[derive(Clone, Copy, Debug)]
pub struct RunnersCtx<'a> {
    /// The address of the person who acts.
    pub actor: &'a str,
    /// Today as a day number.
    pub today: u32,
    /// The caps.
    pub limits: &'a Limits,
}

/// One line of the list of runners, with what the screens show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunnerRow {
    /// The id of the server.
    pub id: Id,
    /// Its name.
    pub name: String,
    /// Its address.
    pub host: String,
    /// How it is: the worst thing the last look found.
    pub level: Level,
    /// The state in words.
    pub state: Words,
    /// What it may do.
    pub duties: Vec<Duty>,
    /// Whether it takes part in confidential compute.
    pub compute: bool,
    /// How many secrets it may see.
    pub secrets: usize,
    /// How many agents may send it runs.
    pub agents: usize,
}

/// Whether a text looks like a secret itself (a token, a key) and not like the name of one.
#[must_use]
pub fn looks_like_value(text: &str) -> bool {
    let text = text.trim();
    let marker = text.contains("-----BEGIN") || text.contains("PRIVATE KEY");
    let prefix = ["ghp_", "gho_", "github_pat_", "glpat-", "sk-", "xoxb-", "xoxp-", "AKIA", "eyJ"].iter().any(|p| text.starts_with(p)) && !text.contains(' ');
    let blob = text.chars().count() >= 24
        && !text.contains(' ')
        && text.chars().any(|c| c.is_ascii_uppercase())
        && text.chars().any(|c| c.is_ascii_lowercase())
        && text.chars().any(|c| c.is_ascii_digit());
    marker || prefix || blob
}

fn lower(text: &str) -> String {
    text.trim().to_lowercase()
}

fn limit(key: &str, max: usize) -> Words {
    Words::new(key).arg("max", max)
}

impl Workspace {
    /// The runners: the servers with the role of one.
    #[must_use]
    pub fn runner_servers(&self) -> Vec<&crate::admin_model::Server> {
        self.servers.iter().filter(|s| s.roles.contains(&ServerRole::Runner)).collect()
    }

    /// The lines of the list of runners.
    #[must_use]
    pub fn runner_rows(&self) -> Vec<RunnerRow> {
        self.runner_servers()
            .into_iter()
            .map(|server| {
                let setting = self.runners.setting(&server.id);
                let worst = server.checks.iter().max_by_key(|c| c.level);
                let (level, state) = match worst {
                    None => (Level::Warn, Words::new("azworkspace-runners-state-unknown")),
                    Some(check) if check.level == Level::Ok => (Level::Ok, Words::new("azworkspace-runners-state-ok")),
                    Some(check) => (check.level, check.words.clone()),
                };
                RunnerRow {
                    id: server.id.clone(),
                    name: server.name.clone(),
                    host: server.host.clone(),
                    level,
                    state,
                    duties: setting.duties.clone(),
                    compute: setting.compute.on,
                    secrets: setting.secrets.len(),
                    agents: setting.agents.len(),
                }
            })
            .collect()
    }

    /// Whether one more runner may be added.
    ///
    /// # Errors
    ///
    /// The list is full (`azworkspace-limit-runners`).
    pub fn can_add_runner(&self, limits: &Limits) -> Outcome<()> {
        if self.runner_servers().len() >= limits.runners {
            return Err(limit("azworkspace-limit-runners", limits.runners));
        }
        Ok(())
    }

    fn may_change_runners(&self, c: &RunnersCtx<'_>) -> Outcome<()> {
        let person = self.person(c.actor).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", c.actor))?;
        if person.role.allows(Action::ManageServers) {
            Ok(())
        } else {
            Err(Words::new("azworkspace-runners-not-allowed"))
        }
    }

    fn the_runner(&self, id: &str) -> Outcome<()> {
        if self.runner_servers().iter().any(|s| s.id == id) {
            Ok(())
        } else {
            Err(Words::new("azworkspace-runners-not-a-runner"))
        }
    }

    fn clean_runner_name(text: &str, c: &RunnersCtx<'_>, empty: &str) -> Outcome<(String, Option<Words>)> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(Words::new(empty));
        }
        if looks_like_value(trimmed) {
            return Err(Words::new("azworkspace-runners-looks-like-value"));
        }
        Ok(cap_text(trimmed, c.limits.name_chars, "azworkspace-limit-name"))
    }

    // ---- secrets ----

    /// Puts the name of a secret into the list.
    ///
    /// # Errors
    ///
    /// The actor may not (`azworkspace-runners-not-allowed`); the name is empty
    /// (`-secret-name-empty`) or looks like a value (`-looks-like-value`); it is in the list
    /// (`-secret-exists`); the list is full (`-limit-secrets`).
    pub fn add_secret(&mut self, c: &RunnersCtx<'_>, name: &str) -> Outcome<Added> {
        self.may_change_runners(c)?;
        let (name, cut) = Workspace::clean_runner_name(name, c, "azworkspace-runners-secret-name-empty")?;
        if self.runners.secrets.iter().any(|s| lower(&s.name) == lower(&name)) {
            return Err(Words::new("azworkspace-runners-secret-exists").arg("name", &name));
        }
        if self.runners.secrets.len() >= c.limits.secrets {
            return Err(limit("azworkspace-runners-limit-secrets", c.limits.secrets));
        }
        let id = self.runners.next_id("sec");
        self.runners.secrets.push(SecretRef { id: id.clone(), name });
        self.runners.rev += 1;
        Ok(Added { id, notes: cut.into_iter().collect() })
    }

    /// Changes the name of a secret.
    ///
    /// # Errors
    ///
    /// As [`Workspace::add_secret`], and no such secret (`-unknown-secret`).
    pub fn rename_secret(&mut self, c: &RunnersCtx<'_>, id: &str, name: &str) -> Outcome<Vec<Words>> {
        self.may_change_runners(c)?;
        if self.runners.secret(id).is_none() {
            return Err(Words::new("azworkspace-runners-unknown-secret"));
        }
        let (name, cut) = Workspace::clean_runner_name(name, c, "azworkspace-runners-secret-name-empty")?;
        if self.runners.secrets.iter().any(|s| s.id != id && lower(&s.name) == lower(&name)) {
            return Err(Words::new("azworkspace-runners-secret-exists").arg("name", &name));
        }
        if let Some(secret) = self.runners.secrets.iter_mut().find(|s| s.id == id) {
            secret.name = name;
        }
        self.runners.rev += 1;
        Ok(cut.into_iter().collect())
    }

    /// Takes a secret out of the list and away from every runner. The note says from how many.
    ///
    /// # Errors
    ///
    /// The actor may not; no such secret.
    pub fn remove_secret(&mut self, c: &RunnersCtx<'_>, id: &str) -> Outcome<Vec<Words>> {
        self.may_change_runners(c)?;
        if self.runners.secret(id).is_none() {
            return Err(Words::new("azworkspace-runners-unknown-secret"));
        }
        let mut from = 0usize;
        for setting in &mut self.runners.settings {
            let before = setting.secrets.len();
            setting.secrets.retain(|s| s != id);
            from += usize::from(setting.secrets.len() != before);
        }
        self.runners.secrets.retain(|s| s.id != id);
        self.runners.rev += 1;
        Ok(if from > 0 { vec![Words::new("azworkspace-runners-secret-removed").arg("count", from)] } else { Vec::new() })
    }

    /// Lets a runner see a secret, or not any more.
    ///
    /// # Errors
    ///
    /// The actor may not; the server is no runner (`-not-a-runner`); no such secret; a runner sees
    /// at most `limits.secrets_per_runner` (`-limit-secrets-runner`).
    pub fn set_secret_access(&mut self, c: &RunnersCtx<'_>, runner: &str, secret: &str, on: bool) -> Outcome<()> {
        self.may_change_runners(c)?;
        self.the_runner(runner)?;
        if self.runners.secret(secret).is_none() {
            return Err(Words::new("azworkspace-runners-unknown-secret"));
        }
        let have = self.runners.setting(runner).secrets.contains(&secret.to_string());
        if on && !have && self.runners.setting(runner).secrets.len() >= c.limits.secrets_per_runner {
            return Err(limit("azworkspace-runners-limit-secrets-runner", c.limits.secrets_per_runner));
        }
        if on == have {
            return Ok(());
        }
        let setting = self.runners.setting_mut(runner);
        if on {
            setting.secrets.push(secret.to_string());
        } else {
            setting.secrets.retain(|s| s != secret);
        }
        self.runners.rev += 1;
        Ok(())
    }

    // ---- agents ----

    /// Puts an agent into the list. It starts unconfirmed.
    ///
    /// # Errors
    ///
    /// The actor may not; the name is empty (`-agent-name-empty`) or looks like a value; it is in
    /// the list (`-agent-exists`); the list is full (`-limit-agents`).
    pub fn add_agent(&mut self, c: &RunnersCtx<'_>, name: &str) -> Outcome<Added> {
        self.may_change_runners(c)?;
        let (name, cut) = Workspace::clean_runner_name(name, c, "azworkspace-runners-agent-name-empty")?;
        if self.runners.agents.iter().any(|a| lower(&a.name) == lower(&name)) {
            return Err(Words::new("azworkspace-runners-agent-exists").arg("name", &name));
        }
        if self.runners.agents.len() >= c.limits.agents {
            return Err(limit("azworkspace-runners-limit-agents", c.limits.agents));
        }
        let id = self.runners.next_id("agt");
        self.runners.agents.push(AgentRef { id: id.clone(), name, confirmed: false });
        self.runners.rev += 1;
        Ok(Added { id, notes: cut.into_iter().collect() })
    }

    /// Says that an admin looked at the agent: it may be given a runner now.
    ///
    /// # Errors
    ///
    /// The actor may not; no such agent (`-unknown-agent`).
    pub fn confirm_agent(&mut self, c: &RunnersCtx<'_>, id: &str) -> Outcome<()> {
        self.may_change_runners(c)?;
        let agent = self.runners.agents.iter_mut().find(|a| a.id == id).ok_or_else(|| Words::new("azworkspace-runners-unknown-agent"))?;
        if !agent.confirmed {
            agent.confirmed = true;
            self.runners.rev += 1;
        }
        Ok(())
    }

    /// Takes an agent out of the list and away from every runner.
    ///
    /// # Errors
    ///
    /// The actor may not; no such agent.
    pub fn remove_agent(&mut self, c: &RunnersCtx<'_>, id: &str) -> Outcome<()> {
        self.may_change_runners(c)?;
        if self.runners.agent(id).is_none() {
            return Err(Words::new("azworkspace-runners-unknown-agent"));
        }
        for setting in &mut self.runners.settings {
            setting.agents.retain(|a| a != id);
        }
        self.runners.agents.retain(|a| a.id != id);
        self.runners.rev += 1;
        Ok(())
    }

    /// Lets an agent send runs to a runner, or not any more.
    ///
    /// # Errors
    ///
    /// The actor may not; the server is no runner; no such agent; the agent is not confirmed yet
    /// (`-agent-unconfirmed`, only when it is switched on).
    pub fn set_agent_access(&mut self, c: &RunnersCtx<'_>, runner: &str, agent: &str, on: bool) -> Outcome<()> {
        self.may_change_runners(c)?;
        self.the_runner(runner)?;
        let found = self.runners.agent(agent).ok_or_else(|| Words::new("azworkspace-runners-unknown-agent"))?;
        if on && !found.confirmed {
            return Err(Words::new("azworkspace-runners-agent-unconfirmed"));
        }
        let have = self.runners.setting(runner).agents.contains(&agent.to_string());
        if on == have {
            return Ok(());
        }
        let setting = self.runners.setting_mut(runner);
        if on {
            setting.agents.push(agent.to_string());
        } else {
            setting.agents.retain(|a| a != agent);
        }
        self.runners.rev += 1;
        Ok(())
    }

    // ---- the rest of a runner's switches ----

    /// Lets the team's computers send heavy runs to a runner, or not.
    ///
    /// # Errors
    ///
    /// The actor may not; the server is no runner.
    pub fn set_team_offload(&mut self, c: &RunnersCtx<'_>, runner: &str, on: bool) -> Outcome<()> {
        self.may_change_runners(c)?;
        self.the_runner(runner)?;
        if self.runners.setting(runner).team_offload != on {
            self.runners.setting_mut(runner).team_offload = on;
            self.runners.rev += 1;
        }
        Ok(())
    }

    /// Lets a runner build or test, or not.
    ///
    /// # Errors
    ///
    /// The actor may not; the server is no runner.
    pub fn set_duty(&mut self, c: &RunnersCtx<'_>, runner: &str, duty: Duty, on: bool) -> Outcome<()> {
        self.may_change_runners(c)?;
        self.the_runner(runner)?;
        let have = self.runners.setting(runner).duties.contains(&duty);
        if on == have {
            return Ok(());
        }
        let setting = self.runners.setting_mut(runner);
        if on {
            setting.duties.push(duty);
            setting.duties.sort();
        } else {
            setting.duties.retain(|d| *d != duty);
        }
        self.runners.rev += 1;
        Ok(())
    }

    /// Turns the confidential compute opt-in of a runner on or off. Turning it on needs the
    /// statement that the person understands what it does, and a runner whose last look found
    /// nothing failing. Turning it off needs nothing.
    ///
    /// # Errors
    ///
    /// The actor may not; the server is no runner; not confirmed (`-compute-confirm`); the last
    /// look found a failing thing (`-compute-check-failed`).
    pub fn set_compute(&mut self, c: &RunnersCtx<'_>, runner: &str, on: bool, understood: bool) -> Outcome<()> {
        self.may_change_runners(c)?;
        self.the_runner(runner)?;
        if on {
            if !understood {
                return Err(Words::new("azworkspace-runners-compute-confirm"));
            }
            let failing = self.server(runner).is_some_and(|s| s.checks.iter().any(|check| check.level == Level::Fail));
            if failing {
                return Err(Words::new("azworkspace-runners-compute-check-failed"));
            }
        }
        if self.runners.setting(runner).compute.on == on {
            return Ok(());
        }
        let setting = self.runners.setting_mut(runner);
        setting.compute.on = on;
        setting.compute.since = on.then_some(c.today);
        self.runners.rev += 1;
        Ok(())
    }

    /// Whether confidential compute runs only while the runner is idle.
    ///
    /// # Errors
    ///
    /// The actor may not; the server is no runner.
    pub fn set_compute_idle_only(&mut self, c: &RunnersCtx<'_>, runner: &str, idle_only: bool) -> Outcome<()> {
        self.may_change_runners(c)?;
        self.the_runner(runner)?;
        if self.runners.setting(runner).compute.idle_only != idle_only {
            self.runners.setting_mut(runner).compute.idle_only = idle_only;
            self.runners.rev += 1;
        }
        Ok(())
    }

    /// A server is gone: its setting goes with it, and the signed settings are new.
    pub(crate) fn forget_server_in_runners(&mut self, server: &str) {
        let before = self.runners.settings.len();
        self.runners.settings.retain(|s| s.runner != server);
        if self.runners.settings.len() != before {
            self.runners.rev += 1;
        }
    }

    /// Repairs the runners after a load, and says what was repaired: a setting of a server that is
    /// no runner any more, a secret or an agent that is not in the lists, a repeat, what is over
    /// a cap. Nothing here fails.
    pub fn heal_runners(&mut self, limits: &Limits) -> Vec<Words> {
        let mut notes = Vec::new();
        let runner_ids: Vec<Id> = self.runner_servers().iter().map(|s| s.id.clone()).collect();
        let before = self.runners.settings.len();
        self.runners.settings.retain(|s| runner_ids.contains(&s.runner));
        let mut seen: Vec<Id> = Vec::new();
        self.runners.settings.retain(|s| {
            if seen.contains(&s.runner) {
                false
            } else {
                seen.push(s.runner.clone());
                true
            }
        });
        let mut dropped = before - self.runners.settings.len();
        let secret_ids: Vec<Id> = self.runners.secrets.iter().map(|s| s.id.clone()).collect();
        let agent_ids: Vec<Id> = self.runners.agents.iter().map(|a| a.id.clone()).collect();
        for setting in &mut self.runners.settings {
            let (secrets, agents) = (setting.secrets.len(), setting.agents.len());
            let mut once: Vec<Id> = Vec::new();
            setting.secrets.retain(|s| secret_ids.contains(s) && !once.contains(s) && {
                once.push(s.clone());
                true
            });
            setting.secrets.truncate(limits.secrets_per_runner);
            let mut once: Vec<Id> = Vec::new();
            setting.agents.retain(|a| agent_ids.contains(a) && !once.contains(a) && {
                once.push(a.clone());
                true
            });
            setting.duties.sort();
            setting.duties.dedup();
            dropped += (secrets - setting.secrets.len()) + (agents - setting.agents.len());
        }
        let (secrets, agents) = (self.runners.secrets.len(), self.runners.agents.len());
        self.runners.secrets.truncate(limits.secrets);
        self.runners.agents.truncate(limits.agents);
        dropped += (secrets - self.runners.secrets.len()) + (agents - self.runners.agents.len());
        if dropped > 0 {
            notes.push(Words::new("azworkspace-runners-heal").arg("count", dropped));
        }
        notes
    }
}

#[cfg(test)]
#[path = "runners_test.rs"]
mod runners_test;
