//! What sends the mail of a mailbox elsewhere without anybody signing in: its rules, its script and its vacation answer.
//!
//! They are switched off and not deleted, so the owner of the server can still read what they did.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{json, Value};

use super::Administered;
use crate::mail::No;

/// How many rules one request changes. The mail server takes no more than 500.
const AT_ONCE: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(from = "bool")]
enum Switch {
    On,
    Off,
}

impl From<bool> for Switch {
    fn from(on: bool) -> Switch {
        if on { Switch::On } else { Switch::Off }
    }
}

/// A rule is on when it does not say otherwise.
fn on() -> Switch {
    Switch::On
}

#[derive(Deserialize)]
struct Rule {
    id: String,
    #[serde(rename = "isEnabled", default = "on")]
    is: Switch,
}

#[derive(Deserialize)]
struct Script {
    #[serde(rename = "isActive")]
    is: Switch,
}

#[derive(Deserialize)]
struct Vacation {
    #[serde(rename = "isEnabled")]
    is: Switch,
}

/// What is on.
pub(super) struct Sending {
    /// The ids of the rules.
    rules: Vec<String>,
    scripts: usize,
    vacations: usize,
}

impl Sending {
    /// Rules and scripts. Either can send the mail to another address.
    pub(super) fn rules(&self) -> usize {
        self.rules.len() + self.scripts
    }

    fn all(&self) -> usize {
        self.rules() + self.vacations
    }
}

impl Administered<'_> {
    pub(super) fn sending(&self, account: &str) -> Result<Sending, No> {
        let asked = json!({ "accountId": account, "ids": null });
        let mut answers = self.ask(&json!([["x:MailRule/get", asked, "r"], ["SieveScript/get", asked, "s"], ["VacationResponse/get", asked, "v"]]))?;
        let rules: Vec<Rule> = answers.list("x:MailRule/get", "r")?;
        let scripts: Vec<Script> = answers.list("SieveScript/get", "s")?;
        let vacations: Vec<Vacation> = answers.list("VacationResponse/get", "v")?;
        Ok(Sending {
            rules: rules.into_iter().filter(|rule| rule.is == Switch::On).map(|rule| rule.id).collect(),
            scripts: scripts.iter().filter(|script| script.is == Switch::On).count(),
            vacations: vacations.iter().filter(|vacation| vacation.is == Switch::On).count(),
        })
    }

    /// Switches all of it off, and looks whether any is still on. The answer is how many were on.
    pub(super) fn stop_sending(&self, account: &str) -> Result<usize, No> {
        let on = self.sending(account)?;
        let mut calls: Vec<Value> = on
            .rules
            .chunks(AT_ONCE)
            .map(|some| {
                let off: BTreeMap<&str, Value> = some.iter().map(|rule| (rule.as_str(), json!({ "isEnabled": false }))).collect();
                json!(["x:MailRule/set", { "accountId": account, "update": off }, "o"])
            })
            .collect();
        if on.scripts > 0 {
            calls.push(json!(["SieveScript/set", { "accountId": account, "onSuccessDeactivateScript": true }, "o"]));
        }
        if on.vacations > 0 {
            calls.push(json!(["VacationResponse/set", { "accountId": account, "update": { "singleton": { "isEnabled": false } } }, "o"]));
        }
        for call in &calls {
            // the next look says what came of it
            self.ask(&json!([call]))?;
        }
        if on.all() == 0 || self.sending(account)?.all() == 0 { Ok(on.all()) } else { Err(No::Refused) }
    }
}
