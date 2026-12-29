//! What the app of a site reaches outside of its servers: the advanced part of the Health page, closed until a person opens it. It shows the
//! hosts that the app reaches (they stand in its azproxy.json, so there is nothing to change here), and holds the mail server that the app
//! sends through. The servers keep it (`azproxy mail set, test, status, off`), each of them on its own: a server
//! that missed a change is named, and servers with different settings are shown one by one.
//!
//! The password is in the field until the servers have it, and in the call. No answer holds it.

use std::collections::{BTreeMap, BTreeSet};

use azproxy::{
    outcome::{may_have, Answer, Sent},
    outside::{
        hosts_command,
        outcome::Kind,
        settings::{Is, Previews, MOST_PER_HOUR},
    },
};
use azworkspace_core::{stalwart_plan::Secret, words::Words};
use serde_json::Value;

use crate::{
    ws_advdb::missed,
    ws_answer,
    ws_site_backend::{Said, SiteBackend},
};

/// The most characters of a typed text.
const MOST_TYPED: usize = 320;
/// The most characters of a password; azproxy says no to one that is longer than it takes.
const MOST_PASSWORD: usize = 4096;
/// The mails that are shown of the logs, and the refused hosts.
pub(crate) const LAST: usize = 5;
/// The hosts that are shown: a version has at most 32.
const MOST_NAMES: usize = 256;

/// The mail server of a site as one server keeps it. Whether it has a password is all that is said of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MailServer {
    pub(crate) host: String,
    pub(crate) port: u64,
    /// Empty for a mail server without a login.
    pub(crate) user: String,
    pub(crate) from: String,
    pub(crate) per_hour: u64,
    /// What becomes of the mails of the previews of the site.
    pub(crate) previews: Previews,
}

/// How the mail of the site stands on one server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stand {
    NotSetUp,
    Set(MailServer),
    Unreadable,
    /// Its azproxy says it with a word that this program does not know.
    NotKnown,
    /// The server, or the network with this name, did not say.
    Silent { why: Trouble },
}

/// What became of a mail, as the word of a server says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Became {
    Known(Kind),
    /// A word that this program does not know. It is never shown as a mail that was sent.
    NotKnown,
}

impl Became {
    fn of(word: &Value) -> Became {
        word.as_str().and_then(Kind::of_word).map_or(Became::NotKnown, Became::Known)
    }
}

/// A line of the log of a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) at: u64,
    pub(crate) became: Became,
    /// The domains of the recipients.
    pub(crate) to: String,
    /// The recipients that were not taken.
    pub(crate) refused: u64,
}

/// The mails of previews that went to nobody, of all servers together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeptBack {
    #[default]
    None,
    /// So many. The newest of them: when it came, and the address of its last recipient.
    Mails { mails: u64, at: u64, to: String },
    /// A server cannot read its list.
    NotKnown,
}

/// Why the app did not get to a host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    Known(hosts_command::Kind),
    NotKnown,
}

/// A host that the app asked for and did not get to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NotReached {
    pub(crate) at: u64,
    pub(crate) host: String,
    pub(crate) why: Why,
}

/// The hosts that the app reaches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Nobody was asked.
    #[default]
    NotKnown,
    /// No server gave a list, each with the reason.
    Silent(Vec<(String, Trouble)>),
    /// The hosts of the versions on the servers that answered, each once, the newest ones that were refused, and the servers that said nothing.
    Known { names: BTreeSet<String>, refused: Vec<NotReached>, silent: Vec<(String, Trouble)> },
}

/// What the servers hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) stands: Vec<(String, Stand)>,
    /// The newest mails of all servers.
    pub(crate) last: Vec<Line>,
    pub(crate) kept_back: KeptBack,
    pub(crate) reach: Reach,
}

impl Held {
    /// What all servers have; `None` when they differ.
    pub(crate) fn one(&self) -> Option<&Stand> {
        let (_, first) = self.stands.first()?;
        self.stands.iter().all(|(_, stand)| stand == first).then_some(first)
    }

    /// The mail server that the form starts with: the first one that a server has.
    pub(crate) fn server(&self) -> Option<&MailServer> {
        self.stands.iter().find_map(|(_, stand)| match stand {
            Stand::Set(server) => Some(server),
            Stand::NotSetUp | Stand::Unreadable | Stand::NotKnown | Stand::Silent { .. } => None,
        })
    }

    /// Whether there is something to take away.
    pub(crate) fn has_any(&self) -> bool {
        self.stands.iter().any(|(_, stand)| match stand {
            Stand::Set(_) | Stand::Unreadable | Stand::NotKnown | Stand::Silent { .. } => true,
            Stand::NotSetUp => false,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutField {
    Host,
    Port,
    User,
    Password,
    From,
    PerHour,
    /// Who gets the test mail.
    To,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutAct {
    /// Opens or closes the part.
    Toggle,
    Look,
    /// The mails of the previews go out, or they do not: a switch of the form.
    Previews,
    Save,
    /// Takes the mail server away.
    Off,
    Test,
}

/// What is typed. The password prints as `***`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Form {
    host: String,
    port: String,
    user: String,
    password: Secret,
    from: String,
    per_hour: String,
    previews: Previews,
    to: String,
}

impl Form {
    fn of(server: Option<&MailServer>, to: String) -> Form {
        let (port, per_hour) = server.map_or((587, azproxy::outside::settings::PER_HOUR), |server| (server.port, server.per_hour));
        let server = server.cloned().unwrap_or_default();
        Form { host: server.host, port: port.to_string(), user: server.user, password: Secret::new(""), from: server.from, per_hour: per_hour.to_string(), previews: server.previews, to }
    }
}

impl Default for Form {
    fn default() -> Form {
        Form::of(None, String::new())
    }
}

/// What the last change or the last test of a site came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Told {
    /// That it is saved, or the servers that missed it.
    Say(Words),
    /// The test mail of each server.
    Tried(Vec<(String, Tried)>),
}

/// Why nothing is known of a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// It did not do it, or its whole network could not be asked.
    Known(Words),
    /// Its answer is not the one of this question.
    Unread,
}

/// The test mail of one server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Tried {
    /// What became of it, with the words of the mail server.
    Became(Became, String),
    /// The server was asked for it and its answer was lost: it may be sent.
    Lost(Words),
    /// The server, or the network with this name, did not take the call.
    NotAsked(Trouble),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct OutUi {
    pub(crate) open: bool,
    /// The site that the form and what is held belong to.
    pub(crate) host: Option<String>,
    pub(crate) held: Option<Held>,
    form: Form,
    /// The sites with a change or a test that runs: one at a time.
    pub(crate) running: BTreeSet<String>,
    /// How the last one of each site ended. It stays until the next one, also when another site is open by then.
    pub(crate) told: BTreeMap<String, Told>,
}

impl OutUi {
    pub(crate) fn text(&self, field: OutField) -> &str {
        match field {
            OutField::Host => &self.form.host,
            OutField::Port => &self.form.port,
            OutField::User => &self.form.user,
            OutField::Password => self.form.password.expose(),
            OutField::From => &self.form.from,
            OutField::PerHour => &self.form.per_hour,
            OutField::To => &self.form.to,
        }
    }

    /// Whether the mails of the previews go out, as the form has it.
    pub(crate) fn previews(&self) -> Previews {
        self.form.previews
    }

    pub(crate) fn set(&mut self, field: OutField, text: &str) {
        let short = || text.chars().take(MOST_TYPED).collect::<String>();
        match field {
            OutField::Host => self.form.host = short(),
            OutField::Port => self.form.port = short(),
            OutField::User => self.form.user = short(),
            OutField::Password => self.form.password = Secret::from_string(text.chars().take(MOST_PASSWORD).collect()),
            OutField::From => self.form.from = short(),
            OutField::PerHour => self.form.per_hour = short(),
            OutField::To => self.form.to = short(),
        }
    }

    /// Makes the part the one of `host`. What was typed for another site is gone: it must not reach this one. Says whether it was another one.
    pub(crate) fn turn_to(&mut self, host: &str) -> bool {
        let other = self.host.as_deref() != Some(host);
        if other {
            (self.host, self.held, self.form) = (Some(host.to_string()), None, Form::default());
        }
        other
    }

    /// Nobody is signed in any more: the password that was typed is gone.
    pub(crate) fn forget(&mut self) {
        self.form.password = Secret::new("");
    }

    /// Whether something is typed that is not on the servers.
    fn has_new(&self) -> bool {
        self.held.as_ref().is_some_and(|held| self.form != Form::of(held.server(), self.form.to.clone()))
    }
}

/// A call to the servers.
#[derive(Clone, Debug)]
pub(crate) enum OutCall {
    Look,
    /// The words of `azproxy mail`, and the password when one was typed.
    Set(Vec<String>, Option<Secret>),
    Off,
    Test(String),
}

impl OutCall {
    /// Whether a closed window would leave the servers with different settings.
    pub(crate) fn is_change(&self) -> bool {
        match self {
            OutCall::Set(..) | OutCall::Off => true,
            OutCall::Look | OutCall::Test(_) => false,
        }
    }

    pub(crate) fn busy(&self) -> &'static str {
        match self {
            OutCall::Look => "azworkspace-busy-site",
            OutCall::Set(..) | OutCall::Off => "azworkspace-busy-outside",
            OutCall::Test(_) => "azworkspace-busy-outside-test",
        }
    }
}

/// What a call came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// Nothing was asked of the servers but how they are.
    Looked,
    /// No server took the change.
    Refused(Words),
    /// At least one server has other settings now; the words name the ones that missed it.
    Changed(Words),
    Tried(Vec<(String, Tried)>),
}

#[derive(Clone, Debug)]
pub(crate) struct OutAnswer {
    pub(crate) end: End,
    pub(crate) held: Result<Held, Words>,
}

/// A number of the form; `why` is the key of what is said about another one.
fn number(text: &str, most: u64, why: &str) -> Result<u64, Words> {
    text.trim().parse().ok().filter(|value| (1..=most).contains(value)).ok_or_else(|| Words::new(why).arg("most", most))
}

/// The words for the servers: what the form has and they do not. What was not changed here is not said, and stays as it is there: another person may have changed
/// it since this form was read. The login goes whole, because a password is good for one mail server and one user only. Servers that differ, or that have
/// none yet, get everything.
fn words_for(form: &Form, held: Option<&Held>) -> Result<(Vec<String>, Option<Secret>), Words> {
    let (host, from, user) = (form.host.trim(), form.from.trim(), form.user.trim());
    if host.is_empty() || from.is_empty() {
        return Err(Words::new("azworkspace-outside-missing"));
    }
    let port = number(&form.port, u64::from(u16::MAX), "azworkspace-outside-port-range")?;
    let per_hour = number(&form.per_hour, MOST_PER_HOUR, "azworkspace-outside-per-hour-range")?;
    let before = match held.and_then(Held::one) {
        Some(Stand::Set(server)) => Some(server),
        Some(Stand::NotSetUp | Stand::Unreadable | Stand::NotKnown | Stand::Silent { .. }) | None => None,
    };
    let is_new = |same: &dyn Fn(&MailServer) -> bool| !before.is_some_and(same);
    let password = (!user.is_empty() && !form.password.expose().is_empty()).then(|| form.password.clone());
    let mut words = vec!["set".to_string()];
    if is_new(&|server| server.from == from) {
        words.push(format!("--from={from}"));
    }
    if is_new(&|server| server.per_hour == per_hour) {
        words.push(format!("--per-hour={per_hour}"));
    }
    if is_new(&|server| server.previews == form.previews) {
        words.push(format!("--previews={}", form.previews.word()));
    }
    if password.is_some() || is_new(&|server| server.host == host && server.port == port && server.user == user) {
        words.extend([format!("--host={host}"), format!("--port={port}")]);
        match (user, &password) {
            ("", _) => words.push("--no-login".to_string()),
            (user, Some(_)) => words.push(format!("--user={user}")),
            (user, None) => words.extend([format!("--user={user}"), "--keep-password".to_string()]),
        }
    }
    Ok((words, password))
}

/// What a button does: a call for the servers, or nothing.
pub(crate) fn update(st: &mut OutUi, act: OutAct, may: bool) -> Result<Option<OutCall>, Words> {
    let running = st.host.as_ref().is_some_and(|host| st.running.contains(host));
    match act {
        OutAct::Toggle => {
            st.open = !st.open;
            Ok((st.open && st.held.is_none()).then_some(OutCall::Look))
        }
        OutAct::Look => Ok(Some(OutCall::Look)),
        OutAct::Previews | OutAct::Save | OutAct::Off | OutAct::Test if !may => Err(Words::new("azworkspace-pages-not-allowed")),
        OutAct::Previews | OutAct::Save | OutAct::Off | OutAct::Test if running => Err(Words::new("azworkspace-outside-running")),
        OutAct::Previews => {
            st.form.previews = match st.form.previews {
                Previews::Hold => Previews::Send,
                Previews::Send => Previews::Hold,
            };
            Ok(None)
        }
        OutAct::Save => {
            let (words, password) = words_for(&st.form, st.held.as_ref())?;
            Ok(Some(OutCall::Set(words, password)))
        }
        OutAct::Off => Ok(Some(OutCall::Off)),
        // The servers test what they have, and not what is typed.
        OutAct::Test if st.has_new() => Err(Words::new("azworkspace-outside-save-first")),
        OutAct::Test if !st.form.to.contains('@') => Err(Words::new("azworkspace-outside-no-address")),
        OutAct::Test => Ok(Some(OutCall::Test(st.form.to.trim().to_string()))),
    }
}

/// What was heard of the servers of all networks.
#[derive(Default)]
struct Heard {
    said: Vec<Said>,
    /// The networks of which nothing was heard, with the reason.
    silent: Vec<(String, Words)>,
}

impl Heard {
    /// Why not every server did it; `None` when all did.
    fn why(&self) -> Option<Words> {
        self.silent.first().map(|(_, words)| words.clone()).or_else(|| missed(&self.said))
    }
}

/// Asks the servers of all networks about the mail.
fn ask(backend: &dyn SiteBackend, networks: &[String], host: &str, words: &[&str], password: Option<&Secret>) -> Heard {
    ask_each(networks, &|network| backend.mail(network, host, words, password))
}

fn ask_each(networks: &[String], call: &dyn Fn(&str) -> Result<Vec<Said>, Words>) -> Heard {
    let mut heard = Heard::default();
    for network in networks {
        match call(network) {
            Ok(said) => heard.said.extend(said),
            Err(words) => heard.silent.push((network.clone(), words)),
        }
    }
    heard
}

fn stand_of(answer: &Value) -> Stand {
    let server = &answer["settings"]["server"];
    let text = |value: &Value| value.as_str().unwrap_or("").to_string();
    match (answer["is"].as_str().and_then(Is::of_word), answer["settings"]["previews"].as_str().and_then(Previews::of_word)) {
        (Some(Is::NotSetUp), _) => Stand::NotSetUp,
        (Some(Is::Set), Some(previews)) if server.is_object() => Stand::Set(MailServer { host: text(&server["host"]), port: server["port"].as_u64().unwrap_or(0), user: text(&server["user"]), from: text(&server["from"]), per_hour: answer["settings"]["per_hour"].as_u64().unwrap_or(0), previews }),
        (Some(Is::Unreadable), _) => Stand::Unreadable,
        // Settings of which it is not known what becomes of the mails of a preview are not shown as if it were.
        (Some(Is::Set) | None, _) => Stand::NotKnown,
    }
}

/// The mails of previews that went to nobody, from the answers of the servers.
fn kept_back(answers: &[&Value]) -> KeptBack {
    if answers.iter().any(|answer| !answer["held"].is_array()) {
        return KeptBack::NotKnown;
    }
    let all: Vec<(u64, u64, String)> = answers
        .iter()
        .flat_map(|answer| answer["held"].as_array().into_iter().flatten().take(64))
        .filter_map(|one| Some((one["mails"].as_u64()?, one["at"].as_u64()?, one["to"].as_str()?.chars().take(MOST_TYPED).collect())))
        .collect();
    let mails = all.iter().fold(0, |sum: u64, (mails, _, _)| sum.saturating_add(*mails));
    all.into_iter().max_by_key(|(_, at, _)| *at).map_or(KeptBack::None, |(_, at, to)| KeptBack::Mails { mails, at, to })
}

/// The hosts of the app, from the answers of the servers.
fn reach_of(heard: &Heard) -> Reach {
    let (mut answers, mut silent) = (Vec::new(), Vec::new());
    for one in &heard.said {
        match said(&one.answer) {
            Ok(answer) if answer["versions"].is_array() => answers.push(answer),
            Ok(_) => silent.push((one.server.clone(), Trouble::Unread)),
            Err(why) => silent.push((one.server.clone(), why)),
        }
    }
    silent.extend(heard.silent.iter().map(|(network, words)| (network.clone(), Trouble::Known(words.clone()))));
    if answers.is_empty() {
        return if silent.is_empty() { Reach::NotKnown } else { Reach::Silent(silent) };
    }
    let short = |value: &Value| value.as_str().unwrap_or("").chars().take(253).collect::<String>();
    let list = |answer: &Value, name: &str| answer[name].as_array().cloned().unwrap_or_default();
    let names: BTreeSet<String> = answers.iter().flat_map(|answer| list(answer, "versions")).flat_map(|version| list(&version, "hosts")).map(|name| short(&name)).collect();
    let names = names.into_iter().take(MOST_NAMES).collect();
    let mut refused: Vec<NotReached> = answers
        .iter()
        .flat_map(|answer| list(answer, "refused"))
        .map(|one| NotReached { at: one["at"].as_u64().unwrap_or(0), host: short(&one["host"]), why: one["is"].as_str().and_then(hosts_command::Kind::of_word).map_or(Why::NotKnown, Why::Known) })
        .collect();
    refused.sort_by(|a, b| b.at.cmp(&a.at));
    refused.truncate(LAST);
    Reach::Known { names, refused, silent }
}

/// What a server said, or why there is nothing.
fn said(answer: &Answer<Value>) -> Result<&Value, Trouble> {
    match answer {
        Answer::Done(value) | Answer::Partly { did: value, .. } => Ok(value),
        Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => Err(trouble_of(answer)),
    }
}

fn trouble_of(answer: &Answer<Value>) -> Trouble {
    ws_answer::trouble(answer).map_or(Trouble::Unread, Trouble::Known)
}

fn look(backend: &dyn SiteBackend, networks: &[String], host: &str) -> Result<Held, Words> {
    let heard = ask(backend, networks, host, &["status"], None);
    if heard.said.iter().all(|one| said(&one.answer).is_err()) {
        return Err(heard.why().unwrap_or_else(|| Words::new("azworkspace-pages-backend-unreachable")));
    }
    let answers: Vec<&Value> = heard.said.iter().filter_map(|one| said(&one.answer).ok()).collect();
    let mut held = Held { kept_back: kept_back(&answers), ..Held::default() };
    for one in &heard.said {
        let answer = match said(&one.answer) {
            Ok(answer) => answer,
            Err(why) => {
                held.stands.push((one.server.clone(), Stand::Silent { why }));
                continue;
            }
        };
        held.stands.push((one.server.clone(), stand_of(answer)));
        held.last.extend(answer["last"].as_array().into_iter().flatten().take(64).map(|line| Line { at: line["at"].as_u64().unwrap_or(0), became: Became::of(&line["is"]), to: line["to"].as_str().unwrap_or("").chars().take(200).collect(), refused: line["refused"].as_u64().unwrap_or(0) }));
    }
    held.stands.extend(heard.silent.into_iter().map(|(network, words)| (network, Stand::Silent { why: Trouble::Known(words) })));
    held.last.sort_by(|a, b| b.at.cmp(&a.at));
    held.last.truncate(LAST);
    held.reach = reach_of(&ask_each(networks, &|network| backend.hosts(network, host)));
    Ok(held)
}

fn changed(heard: &Heard, done: &str) -> End {
    // A server that did not answer may have it.
    let some = heard.said.iter().any(|one| may_have(&one.answer));
    match (some, heard.why()) {
        (true, words) => End::Changed(words.unwrap_or_else(|| Words::new(done))),
        (false, words) => End::Refused(words.unwrap_or_else(|| Words::new("azworkspace-pages-backend-unreachable"))),
    }
}

fn tried(one: Said) -> (String, Tried) {
    let short = |words: &str| words.chars().take(300).collect();
    let tried = match &one.answer {
        Answer::Done(did) | Answer::Partly { did, .. } => Tried::Became(Became::of(&did["outcome"]["is"]), short(did["outcome"]["words"].as_str().unwrap_or(""))),
        Answer::NoAnswer { sent: Sent::Maybe, .. } | Answer::NotKnown(_) => ws_answer::trouble(&one.answer).map_or(Tried::Became(Became::NotKnown, String::new()), Tried::Lost),
        Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { sent: Sent::No, .. } | Answer::NotAsked(_) => Tried::NotAsked(trouble_of(&one.answer)),
    };
    (one.server, tried)
}

/// Runs a call and looks again. Blocking: on a worker.
pub(crate) fn run(backend: &dyn SiteBackend, networks: &[String], host: &str, call: OutCall) -> OutAnswer {
    let end = match call {
        OutCall::Look => End::Looked,
        OutCall::Set(words, password) => {
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            changed(&ask(backend, networks, host, &words, password.as_ref()), "azworkspace-outside-saved")
        }
        OutCall::Off => changed(&ask(backend, networks, host, &["off"], None), "azworkspace-outside-off-done"),
        OutCall::Test(to) => {
            let heard = ask(backend, networks, host, &["test", &format!("--to={to}")], None);
            match (heard.said.is_empty(), heard.why()) {
                (true, Some(why)) => End::Refused(why),
                (true, None) | (false, _) => {
                    let silent = heard.silent.into_iter().map(|(network, words)| (network, Tried::NotAsked(Trouble::Known(words))));
                    End::Tried(heard.said.into_iter().map(tried).chain(silent).collect())
                }
            }
        }
    };
    OutAnswer { end, held: look(backend, networks, host) }
}

/// Takes the answer for `host`, and gives what the window says when the servers could not be asked how they are now. What is typed stays,
/// unless it is on the servers.
pub(crate) fn apply(st: &mut OutUi, host: &str, answer: OutAnswer) -> Option<Words> {
    let is_open = st.host.as_deref() == Some(host);
    let told = match &answer.end {
        End::Looked => None,
        End::Refused(words) | End::Changed(words) => Some(Told::Say(words.clone())),
        End::Tried(tried) => Some(Told::Tried(tried.clone())),
    };
    if let Some(told) = told {
        st.running.remove(host);
        st.told.insert(host.to_string(), told);
        if !is_open {
            return Some(Words::new("azworkspace-outside-elsewhere").arg("site", host));
        }
    }
    if !is_open {
        return None;
    }
    match answer.held {
        Ok(held) => {
            let keep = st.has_new() && !matches!(answer.end, End::Changed(_));
            if !keep {
                st.form = Form::of(held.server(), std::mem::take(&mut st.form.to));
            }
            st.held = Some(held);
            None
        }
        Err(words) => {
            // The servers have the password: it is not kept here because a look after it failed.
            if matches!(answer.end, End::Changed(_)) {
                st.forget();
            }
            Some(words)
        }
    }
}

#[cfg(test)]
#[path = "ws_outside_test.rs"]
mod ws_outside_test;
