//! The caps of the relay of a site: the advanced part of the Databases page. It is closed until a person opens it.

use azproxy::outcome::{may_have, Answer, Cause};
use azworkspace_core::words::Words;
use serde_json::Value;

use crate::{
    ws_answer,
    ws_site_backend::{Said, SiteBackend},
};

/// The setting of a relay that is shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Setting {
    pub(crate) name: String,
    pub(crate) value: u64,
    pub(crate) least: u64,
    pub(crate) most: u64,
}

/// What the servers hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Held {
    /// The address of the database, without its password. Empty for a site that has none.
    pub(crate) address: String,
    pub(crate) settings: Vec<Setting>,
    pub(crate) secret_columns: String,
    /// Nobody writes to the database but the servers of the network.
    pub(crate) only_ours: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdvField {
    Columns,
    /// The number of a setting, by its place in the list.
    Setting(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdvAct {
    /// Opens or closes the part.
    Toggle,
    Look,
    /// Whether only the servers of the network write.
    OnlyOurs,
    SaveSettings,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct AdvUi {
    pub(crate) open: bool,
    /// The site that everything below belongs to.
    pub(crate) host: Option<String>,
    pub(crate) held: Option<Held>,
    pub(crate) columns: String,
    pub(crate) numbers: Vec<String>,
    pub(crate) only_ours: bool,
}

impl AdvUi {
    pub(crate) fn text(&self, field: AdvField) -> &str {
        match field {
            AdvField::Columns => &self.columns,
            AdvField::Setting(at) => self.numbers.get(at).map_or("", String::as_str),
        }
    }

    pub(crate) fn set(&mut self, field: AdvField, text: &str) {
        match field {
            AdvField::Columns => self.columns = text.to_string(),
            AdvField::Setting(at) => {
                if let Some(number) = self.numbers.get_mut(at) {
                    *number = text.to_string();
                }
            }
        }
    }

    /// Whether numbers or columns were typed that are not on the servers.
    fn has_new_settings(&self) -> bool {
        self.held.as_ref().is_some_and(|held| self.columns != held.secret_columns || self.only_ours != held.only_ours || held.settings.iter().zip(&self.numbers).any(|(setting, text)| setting.value.to_string() != *text))
    }

    /// Takes what the servers hold. What a person typed stays when `keep` says so.
    fn take(&mut self, held: Held, keep: bool) {
        if !keep {
            self.numbers = held.settings.iter().map(|setting| setting.value.to_string()).collect();
            self.columns.clone_from(&held.secret_columns);
            self.only_ours = held.only_ours;
        }
        self.held = Some(held);
    }
}

/// A call to the servers.
#[derive(Clone, Debug)]
pub(crate) enum AdvCall {
    Look,
    Settings(Vec<String>),
}

/// What a call came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// Nothing was asked of the servers but how they are.
    Looked,
    /// No server took the change.
    Refused,
    /// At least one server has other caps now, or may have them.
    Settings,
}

#[derive(Clone, Debug)]
pub(crate) struct AdvAnswer {
    pub(crate) end: End,
    pub(crate) held: Result<Held, Words>,
    /// What to tell: that it is saved, or the servers that missed the call.
    pub(crate) tell: Option<Words>,
}

/// What a button does: a call for the servers, or nothing.
pub(crate) fn update(st: &mut AdvUi, act: AdvAct, may: bool) -> Result<Option<AdvCall>, Words> {
    match act {
        AdvAct::Toggle => {
            st.open = !st.open;
            Ok((st.open && st.held.is_none()).then_some(AdvCall::Look))
        }
        AdvAct::Look => Ok(Some(AdvCall::Look)),
        AdvAct::OnlyOurs | AdvAct::SaveSettings if !may => Err(Words::new("azworkspace-databases-not-allowed")),
        AdvAct::OnlyOurs => {
            st.only_ours = !st.only_ours;
            Ok(None)
        }
        AdvAct::SaveSettings => {
            let held = st.held.clone().unwrap_or_default();
            let mut words = Vec::new();
            for (setting, text) in held.settings.iter().zip(&st.numbers) {
                let value: u64 = text.trim().parse().ok().filter(|value| (setting.least..=setting.most).contains(value)).ok_or_else(|| {
                    Words::new("azworkspace-advdb-range").arg("name", setting.name.as_str()).arg("least", setting.least).arg("most", setting.most)
                })?;
                if value != setting.value {
                    words.push(format!("{}={value}", setting.name));
                }
            }
            let columns: String = st.columns.split(',').map(str::trim).filter(|column| !column.is_empty()).collect::<Vec<_>>().join(",");
            if columns != held.secret_columns {
                words.push(format!("secret_columns={columns}"));
            }
            if st.only_ours != held.only_ours {
                words.push(format!("only_our_writes={}", if st.only_ours { "on" } else { "off" }));
            }
            Ok((!words.is_empty()).then_some(AdvCall::Settings(words)))
        }
    }
}

/// The answer of the first server that gave one; its reason when none did.
fn first(said: &[Said]) -> Result<&Value, Words> {
    let mut why = None;
    for one in said {
        match &one.answer {
            Answer::Done(value) | Answer::Partly { did: value, .. } => return Ok(value),
            Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => why = why.or_else(|| ws_answer::why(&one.answer)),
        }
    }
    Err(why.map_or_else(|| Words::new("azworkspace-pages-backend-unreachable"), |why| Words::new("azworkspace-site-failed").arg("why", why)))
}

/// The servers that did not do all of a call, or of which nobody knows it, and why the first of them.
pub(crate) fn missed(said: &[Said]) -> Option<Words> {
    // Whoever may have it did not miss it: nobody knows it.
    let open: Vec<&str> = said.iter().filter(|one| may_have(&one.answer) && one.answer.end() == azproxy::outcome::End::NotKnown).map(|one| one.server.as_str()).collect();
    if !open.is_empty() {
        return Some(Words::new("azworkspace-databases-unsure").arg("servers", open.join(", ")));
    }
    let troubles: Vec<(&str, String)> = said.iter().filter_map(|one| Some((one.server.as_str(), ws_answer::why(&one.answer)?))).collect();
    let (_, why) = troubles.first()?;
    let names: Vec<&str> = troubles.iter().map(|(server, _)| *server).collect();
    Some(Words::new("azworkspace-advdb-missed").arg("servers", names.join(", ")).arg("why", why.as_str()))
}

fn look(backend: &dyn SiteBackend, network: &str, host: &str) -> Result<Held, Words> {
    let said = backend.relay(network, host, &["settings"])?;
    // A site without a database is an answer too.
    if !said.is_empty() && said.iter().all(|one| matches!(&one.answer, Answer::Refused(reason) if reason.why == Cause::NoDatabase)) {
        return Ok(Held::default());
    }
    let answer = first(&said)?;
    let number = |row: &Value, key: &str| row[key].as_u64().unwrap_or(0);
    Ok(Held {
        address: answer["address"].as_str().unwrap_or("").to_string(),
        settings: answer["settings"].as_array().into_iter().flatten().take(64).map(|row| Setting { name: row["name"].as_str().unwrap_or("").to_string(), value: number(row, "value"), least: number(row, "least"), most: number(row, "most") }).collect(),
        secret_columns: answer["secret_columns"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(","),
        only_ours: answer["only_our_writes"].as_bool().unwrap_or(false),
    })
}

/// Runs a call and looks again. Blocking: on a worker.
pub(crate) fn run(backend: &dyn SiteBackend, network: &str, host: &str, call: AdvCall) -> AdvAnswer {
    let (end, tell) = match call {
        AdvCall::Look => (End::Looked, None),
        AdvCall::Settings(words) => {
            let line: Vec<&str> = std::iter::once("settings").chain(words.iter().map(String::as_str)).collect();
            match backend.relay(network, host, &line) {
                Err(words) => (End::Refused, Some(words)),
                Ok(said) if said.iter().any(|one| may_have(&one.answer)) => (End::Settings, Some(missed(&said).unwrap_or_else(|| Words::new("azworkspace-advdb-saved")))),
                Ok(said) => (End::Refused, Some(missed(&said).unwrap_or_else(|| Words::new("azworkspace-pages-backend-unreachable")))),
            }
        }
    };
    AdvAnswer { end, held: look(backend, network, host), tell }
}

/// Takes the answer. How a change ended is told by the page itself (`SiteUi::told`); this gives the reason when the servers could not be
/// asked how they are now. What is typed stays, unless it is on the servers.
pub(crate) fn apply(st: &mut AdvUi, answer: AdvAnswer) -> Option<Words> {
    match answer.held {
        Ok(held) => {
            let keep = answer.end != End::Settings && st.has_new_settings();
            st.take(held, keep);
            None
        }
        Err(words) => Some(words),
    }
}

#[cfg(test)]
#[path = "ws_advdb_test.rs"]
mod ws_advdb_test;
