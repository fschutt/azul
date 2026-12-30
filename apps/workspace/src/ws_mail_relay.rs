//! The relay of a domain, on the Sending tab of Mail: "Outgoing mail". By default the server sends
//! the mail of a domain directly. A domain can send through a relay instead, one of eight services or
//! the user's own. The card says what that means in plain words: the relay sees every message while
//! it passes through, it costs money, and it has its own signup and its own rules for new senders.
//! The signup and the key are the user's own steps. The app shows where, and never signs up for
//! anybody.
//!
//! - The card of a domain: sends directly, or goes through a relay (with "Test the relay", "Change
//!   the relay" and "Send directly again", the SPF include to copy and the rows of the check list).
//! - The sheet "Send through a relay": which relay, its host, port and user name, the key. "Test the
//!   relay" looks at the relay from the SERVER (no mail is sent). "Switch on" tests first and gives
//!   the relay to the server only when it is ready.
//!
//! The key is typed into a field that is kept in memory only. The worker gives it to the server
//! and to the key store of this computer. It is in no file, no log and no argument.
//! The settings (which relay a domain uses, no secret) are saved in `relay.json` in the workspace
//! folder. A sample run writes nothing.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use azul::prelude::*;
use azul_appkit::{
    commands::{self, Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    dns_records::{Role, State},
    limits::Limits,
    mail_relay::{self, RelayEntry, RelayPreset, RelaySecret, RelaySettings, OWN_PORTS, PLAIN_TRUTH},
    mail_relay_probe::{look_at_relay, RelayVerdict},
    mail_settings::Security,
    server_orders::relays::{Active, OldRelays},
    ssh::Target,
    stalwart_plan::Secret,
    words::Words,
};

use crate::{
    ws::{Field, Services, Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_commands::{card_bar, choice, BUSY},
    ws_jobs::{self, Next, WsJob},
    ws_look::{self, button, button_text, card, code, controls, dot, field, heading, idle_button, line_row, muted, plain, primary, secret_field},
    ws_mail_work::{MailAct, MailField, MailSheet},
    ws_orders::{self, Door, Place, Told, Whose},
    Manager,
};

/// The file of the saved settings, in the workspace folder.
pub(crate) const FILE: &str = "relay.json";

/// The longest the file is read, in bytes.
const FILE_MAX: u64 = 128 * 1024;

/// What is saved, and what the window knows about the relays.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RelayUi {
    /// The relay of each domain that has one.
    pub(crate) settings: RelaySettings,
    /// The settings file was there and could not be read: the page says so and changes nothing.
    pub(crate) unreadable: Option<Words>,
    /// The open sheet.
    pub(crate) form: Option<Form>,
    /// The last test of the relay of a domain, in this run.
    pub(crate) looks: Vec<(String, Look)>,
    /// The domain whose test or switch-off is running.
    pub(crate) pending: Option<String>,
}

impl RelayUi {
    /// The state of a window that opens on `dir`: what an earlier run saved.
    pub(crate) fn open(dir: &Path) -> RelayUi {
        let path = dir.join(FILE);
        let Ok(meta) = std::fs::metadata(&path) else { return RelayUi::default() };
        if meta.len() > FILE_MAX {
            return RelayUi { unreadable: Some(Words::new("azworkspace-relay-settings-unreadable")), ..RelayUi::default() };
        }
        let settings = std::fs::read_to_string(path).ok().and_then(|text| RelaySettings::from_json(&text, &Limits::default()).ok());
        match settings {
            Some(settings) => RelayUi { settings, ..RelayUi::default() },
            None => RelayUi { unreadable: Some(Words::new("azworkspace-relay-settings-unreadable")), ..RelayUi::default() },
        }
    }

    fn look_of(&self, domain: &str) -> Option<&Look> {
        self.looks.iter().find(|(d, _)| d == domain).map(|(_, l)| l)
    }

    fn set_look(&mut self, domain: &str, look: Look) {
        self.looks.retain(|(d, _)| d != domain);
        self.looks.push((domain.to_string(), look));
    }
}

/// What a test of the relay said, and when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Look {
    pub(crate) at: u64,
    pub(crate) result: Result<RelayVerdict, Words>,
    /// The host and the port the test was about.
    pub(crate) host: String,
    pub(crate) port: u16,
}

/// What the form has chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// Nothing yet: the list of the services is shown.
    Unchosen,
    /// One of the eight services.
    Preset(String),
    /// "My own relay".
    Own,
}

/// What the form says about its last press.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Said {
    Nothing,
    /// A test or a switch is running on the server.
    Working,
    /// The test said this (the relay was not switched on).
    Verdict(RelayVerdict, Words),
    /// The work could not be done (the words say why).
    Failed(Words),
}

/// The open sheet. The typed texts are in the drafts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Form {
    pub(crate) domain: String,
    pub(crate) choice: Choice,
    /// The host of the service (one of its regions); empty for "My own relay", whose host is typed.
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) said: Said,
}

/// The saved settings as the file holds them.
fn text_of(settings: &RelaySettings) -> String {
    settings.to_json()
}

// ---- the work ----

/// One piece of work.
#[derive(Clone)]
pub(crate) enum Job {
    /// Look at the relay from the server. `secret` is the one typed; `None` takes the one in the key
    /// store.
    Test { entry: Box<RelayEntry>, secret: Option<Secret>, from_form: bool, target: Target, services: Services },
    /// Test the relay and, when it is ready, give it to the server together with those of the other domains.
    SwitchOn { entry: Box<RelayEntry>, secret: Secret, others: Vec<RelayEntry>, to: Mail, services: Services },
    /// Give the server the relays that remain: `domain` sends directly again.
    SwitchOff { domain: String, remaining: Vec<RelayEntry>, to: Mail, services: Services },
    /// Write the settings file.
    Keep { path: PathBuf, text: String },
}

/// The mail server that takes the relays.
#[derive(Clone)]
pub(crate) struct Mail {
    of: Whose,
    at: Place,
    door: Arc<dyn Door>,
}

impl Mail {
    /// Gives the server the whole list. What the server said of itself goes into `heard`.
    fn set(&self, relays: &[Active<'_>], heard: &mut Vec<Told>) -> Result<OldRelays, Words> {
        let came = self.door.relays(&self.at, relays);
        heard.push(Told { of: self.of.clone(), orders: came.orders, met: came.met });
        came.result
    }
}

/// What a switch-on did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Switched {
    /// The relay is not ready: nothing was changed.
    NotReady(RelayVerdict),
    /// The domain sends through the relay. `kept` says whether its key is in the key store.
    On { kept: Result<(), Words>, old: OldRelays },
}

/// What a job found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Tested { entry: Box<RelayEntry>, from_form: bool, result: Result<RelayVerdict, Words>, at: u64 },
    Switched { entry: Box<RelayEntry>, result: Result<Switched, Words>, heard: Vec<Told> },
    /// `forgot` is the words that say the key could not be taken out of the key store.
    SwitchedOff { domain: String, result: Result<OldRelays, Words>, forgot: Option<Words>, heard: Vec<Told> },
    Kept(Result<(), Words>),
}

fn missing_secret(domain: &str) -> Words {
    Words::new("azworkspace-relay-secret-missing").arg("domain", domain)
}

/// The keys of the other relays, from the key store.
fn load_secrets(services: &Services, entries: &[RelayEntry]) -> Result<Vec<Secret>, Words> {
    entries.iter().map(|e| RelaySecret::load(services.keyring.as_ref(), &e.domain)?.ok_or_else(|| missing_secret(&e.domain))).collect()
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: Job, limits: &Limits) -> Answer {
    match job {
        Job::Test { entry, secret, from_form, target, services } => {
            let result = test(&services, &target, &entry, secret, limits);
            Answer::Tested { entry, from_form, result, at: azul_appkit::update::unix_now() }
        }
        Job::SwitchOn { entry, secret, others, to, services } => {
            let mut heard = Vec::new();
            let result = switch_on(&services, &to, &entry, &secret, &others, limits, &mut heard);
            Answer::Switched { entry, result, heard }
        }
        Job::SwitchOff { domain, remaining, to, services } => {
            let mut heard = Vec::new();
            let result = load_secrets(&services, &remaining).and_then(|secrets| {
                let relays: Vec<Active<'_>> = remaining.iter().zip(secrets.iter()).map(|(entry, secret)| Active { entry, secret }).collect();
                to.set(&relays, &mut heard)
            });
            // the key of the relay is taken out only after the server sends directly again
            let forgot = if result.is_ok() { RelaySecret::forget(services.keyring.as_ref(), &domain).err() } else { None };
            Answer::SwitchedOff { domain, result, forgot, heard }
        }
        Job::Keep { path, text } => {
            let result = azul_appkit::update::write_bytes(&path, text.as_bytes())
                .map_err(|_| Words::new("azworkspace-relay-not-saved"));
            Answer::Kept(result)
        }
    }
}

fn test(services: &Services, target: &Target, entry: &RelayEntry, typed: Option<Secret>, limits: &Limits) -> Result<RelayVerdict, Words> {
    let secret = match typed {
        Some(secret) => secret,
        None => RelaySecret::load(services.keyring.as_ref(), &entry.domain)?.ok_or_else(|| missing_secret(&entry.domain))?,
    };
    look_at_relay(services.ssh.as_ref(), target, entry, &secret, limits)
}

/// The look comes first: a relay that is not ready would hold back all the mail of the domain, so the server does not get it.
fn switch_on(services: &Services, to: &Mail, entry: &RelayEntry, secret: &Secret, others: &[RelayEntry], limits: &Limits, heard: &mut Vec<Told>) -> Result<Switched, Words> {
    let secrets = load_secrets(services, others)?;
    let verdict = look_at_relay(services.ssh.as_ref(), &to.at.target, entry, secret, limits)?;
    if verdict != RelayVerdict::Ready {
        return Ok(Switched::NotReady(verdict));
    }
    let mut relays: Vec<Active<'_>> = others.iter().zip(secrets.iter()).map(|(entry, secret)| Active { entry, secret }).collect();
    relays.push(Active { entry, secret });
    let old = to.set(&relays, heard)?;
    Ok(Switched::On { kept: RelaySecret::save(services.keyring.as_ref(), &entry.domain, secret), old })
}

fn job(job: Job) -> WsJob {
    WsJob::Mail(Box::new(crate::ws_mail_work::Job::Relay(job)))
}

/// The job that writes the settings, unless this is a sample run.
fn keep_job(ws: &Ws) -> Option<WsJob> {
    if ws.services.sample_dns.is_some() {
        return None;
    }
    Some(job(Job::Keep { path: ws.dir.join(FILE), text: text_of(&ws.mail_ui.relay.settings) }))
}

/// Plans the SPF line of each domain for the relay it has, at the start. In a workspace of several people the list says which one that is: the settings of
/// this computer can be older than what somebody else chose. A domain without a relay here can have one that another computer knows.
pub(crate) fn plan_all_spf(ws: &mut Ws) {
    if ws.team.file.is_none() {
        let settings = &ws.mail_ui.relay.settings;
        let names: Vec<String> = ws.workspace.domains.iter().map(|domain| domain.name.clone()).filter(|name| settings.for_domain(name).is_some()).collect();
        for name in names {
            let _changed = plan_spf(ws, &name);
        }
    }
}

/// Plans the SPF line of one domain. Answers whether it changed. Settings that could not be read say nothing about a relay, so the line stays.
fn plan_spf(ws: &mut Ws, domain: &str) -> bool {
    if ws.mail_ui.relay.unreadable.is_some() {
        return false;
    }
    let include = ws.mail_ui.relay.settings.for_domain(domain).and_then(RelayEntry::preset).and_then(|preset| preset.spf_include);
    ws.workspace.set_spf_include(domain, include)
}

/// Puts an answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let mut next = Next::default();
    match answer {
        Answer::Tested { entry, from_form, result, at } => {
            let ui = &mut ws.mail_ui.relay;
            if ui.pending.as_deref() == Some(entry.domain.as_str()) {
                ui.pending = None;
            }
            if from_form {
                // what a candidate was tested with is told in the sheet; a closed sheet forgets it
                if let Some(form) = ui.form.as_mut().filter(|f| f.domain == entry.domain) {
                    form.said = match result {
                        Ok(verdict) => Said::Verdict(verdict, verdict.words(&entry.host, entry.port)),
                        Err(words) => Said::Failed(words),
                    };
                }
            } else {
                ui.set_look(&entry.domain, Look { at, result, host: entry.host.clone(), port: entry.port });
            }
        }
        Answer::Switched { entry, result, heard } => {
            next.save |= !heard.is_empty();
            ws_orders::keep_all(ws, heard);
            match result {
                Ok(Switched::On { kept, old }) => {
                    let at = azul_appkit::update::unix_now();
                    let ui = &mut ws.mail_ui.relay;
                    let set = ui.settings.set(*entry.clone());
                    ui.form = None;
                    ui.set_look(&entry.domain, Look { at, result: Ok(RelayVerdict::Ready), host: entry.host.clone(), port: entry.port });
                    ws.drafts.mail.clear_relay();
                    ws.sheet = Sheet::None;
                    ws.notice = Some(match (set, kept) {
                        (Err(words), _) | (Ok(()), Err(words)) => words,
                        (Ok(()), Ok(())) => match old {
                            OldRelays::Gone => Words::new("azworkspace-relay-on").arg("domain", &entry.domain),
                            OldRelays::Stay => Words::new("azworkspace-relay-old-stays"),
                        },
                    });
                    next.jobs.extend(keep_job(ws));
                    next.save |= plan_spf(ws, &entry.domain);
                }
                Ok(Switched::NotReady(verdict)) => {
                    if let Some(form) = ws.mail_ui.relay.form.as_mut().filter(|f| f.domain == entry.domain) {
                        form.said = Said::Verdict(verdict, verdict.words(&entry.host, entry.port));
                    }
                }
                Err(words) => match ws.mail_ui.relay.form.as_mut().filter(|f| f.domain == entry.domain) {
                    Some(form) => form.said = Said::Failed(words),
                    None => ws.tell_apart(words),
                },
            }
        }
        Answer::SwitchedOff { domain, result, forgot, heard } => {
            next.save |= !heard.is_empty();
            ws_orders::keep_all(ws, heard);
            let ui = &mut ws.mail_ui.relay;
            if ui.pending.as_deref() == Some(domain.as_str()) {
                ui.pending = None;
            }
            match result {
                Ok(old) => {
                    ui.settings.remove(&domain);
                    ui.looks.retain(|(d, _)| *d != domain);
                    let key = match (forgot, old) {
                        (Some(_), _) => "azworkspace-relay-direct-again-keyring",
                        (None, OldRelays::Stay) => "azworkspace-relay-old-stays",
                        (None, OldRelays::Gone) => "azworkspace-relay-direct-again",
                    };
                    ws.notice = Some(Words::new(key).arg("domain", &domain));
                    next.jobs.extend(keep_job(ws));
                    next.save |= ws.workspace.set_spf_include(&domain, None);
                }
                Err(words) => ws.notice = Some(words),
            }
        }
        Answer::Kept(Err(words)) => ws.notice = Some(words),
        Answer::Kept(Ok(())) => {}
    }
    next
}

// ---- what a button does ----

/// What a button of the relay card or sheet does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RelayAct {
    /// Opens the sheet for a domain (with its relay, when it has one).
    Open(String),
    /// Chooses a service, or "My own relay" (`None`).
    Pick(Option<String>),
    /// Chooses the host (the region) of the service.
    Host(String),
    /// Chooses the port.
    Port(u16),
    /// Opens the page of the service for a new account.
    OpenSignup,
    /// Opens the SMTP page of the service.
    OpenDocs,
    /// Copies the SPF include of the relay of a domain.
    CopyInclude(String),
    /// Looks at the relay from the sheet, with the typed key.
    Test,
    /// Looks at the relay of a domain with its saved key.
    TestSaved(String),
    /// Tests the relay and switches it on.
    SwitchOn,
    /// The domain sends directly again.
    SwitchOff(String),
    /// Closes the sheet and forgets the typed key.
    Close,
}

/// The act of a button of this card or sheet.
pub(crate) fn act(act: RelayAct) -> Act {
    Act::Mail(MailAct::Relay(act))
}

/// The way in to the mail server of `domain`, or the words that say there is none.
fn server_of(ws: &Ws, domain: &str) -> Result<Target, Words> {
    ws_jobs::mail_server_of(ws, domain)
        .filter(|id| ws.workspace.server(id).is_some_and(|s| s.host_key.is_some()))
        .and_then(|id| ws_jobs::target_of(ws, &id))
        .ok_or_else(|| Words::new("azworkspace-relay-need-server"))
}

/// The mail server of `domain`, for an order.
fn mail_of(ws: &Ws, domain: &str) -> Result<Mail, Words> {
    server_of(ws, domain)?;
    let (of, at) = ws_jobs::mail_server_of(ws, domain).and_then(|id| ws_orders::place_of(ws, &id)).ok_or_else(|| Words::new("azworkspace-relay-need-server"))?;
    Ok(Mail { of, at, door: ws.services.door.clone() })
}

/// The relays of the other domains that the same server sends for.
fn others_of(ws: &Ws, domain: &str) -> Vec<RelayEntry> {
    let server = ws_jobs::mail_server_of(ws, domain);
    ws.mail_ui.relay.settings.entries.iter().filter(|e| e.domain != domain && ws_jobs::mail_server_of(ws, &e.domain) == server).cloned().collect()
}

/// `act` on the state.
pub(crate) fn reduce(ws: &mut Ws, what: RelayAct, out: &mut Vec<Effect>) {
    match what {
        RelayAct::Open(domain) => open(ws, &domain),
        RelayAct::Pick(choice) => pick(ws, choice),
        RelayAct::Host(host) => {
            let Some(form) = ws.mail_ui.relay.form.as_mut() else { return };
            if let Choice::Preset(id) = &form.choice {
                if mail_relay::preset(id).is_some_and(|p| p.hosts.iter().any(|h| h.host == host)) {
                    form.host = host;
                    form.said = Said::Nothing;
                }
            }
        }
        RelayAct::Port(port) => {
            let Some(form) = ws.mail_ui.relay.form.as_mut() else { return };
            let allowed = match &form.choice {
                Choice::Preset(id) => mail_relay::preset(id).is_some_and(|p| p.ports.iter().any(|o| o.port == port)),
                Choice::Own => OWN_PORTS.contains(&port),
                Choice::Unchosen => false,
            };
            if allowed {
                form.port = port;
                form.said = Said::Nothing;
            }
        }
        RelayAct::OpenSignup => open_page(ws, true, out),
        RelayAct::OpenDocs => open_page(ws, false, out),
        RelayAct::CopyInclude(domain) => {
            match ws.mail_ui.relay.settings.for_domain(&domain).and_then(mail_relay::include_to_copy) {
                Some(include) => {
                    out.push(Effect::Copy(include));
                    ws.notice = Some(Words::new("azworkspace-relay-include-copied"));
                }
                None => ws.notice = Some(Words::new("azworkspace-relay-no-include")),
            }
        }
        RelayAct::Test => test_form(ws, out),
        RelayAct::TestSaved(domain) => test_saved(ws, &domain, out),
        RelayAct::SwitchOn => switch_form(ws, out),
        RelayAct::SwitchOff(domain) => switch_off(ws, &domain, out),
        RelayAct::Close => ws.close_sheet(),
    }
}

/// Opens the page of the chosen service for a new account (`signup`) or about its SMTP settings.
/// Only an https address is opened. The signup is the user's own step.
fn open_page(ws: &Ws, signup: bool, out: &mut Vec<Effect>) {
    let preset = ws.mail_ui.relay.form.as_ref().and_then(|f| match &f.choice {
        Choice::Preset(id) => mail_relay::preset(id),
        Choice::Own | Choice::Unchosen => None,
    });
    let url = preset.map(|p| if signup { p.signup_url } else { p.docs_url }).filter(|u| u.starts_with("https://"));
    if let Some(url) = url {
        out.push(Effect::OpenUrl(url.to_string()));
    }
}

/// The sheet was closed, by a button or by the dialog: the typed texts and the form are forgotten.
pub(crate) fn closed(ws: &mut Ws) {
    ws.drafts.mail.clear_relay();
    ws.mail_ui.relay.form = None;
}

/// Opens the sheet. A domain that has a relay starts with it; the key is typed again.
fn open(ws: &mut Ws, domain: &str) {
    if ws.mail_ui.relay.unreadable.is_some() || ws.workspace.domain(domain).is_none() {
        return;
    }
    ws.drafts.mail.clear_relay();
    let form = match ws.mail_ui.relay.settings.for_domain(domain).cloned() {
        Some(entry) => {
            ws.drafts.mail.set(MailField::RelayUser, &entry.username);
            let choice = match &entry.preset {
                Some(id) if mail_relay::preset(id).is_some() => Choice::Preset(id.clone()),
                _ => {
                    ws.drafts.mail.set(MailField::RelayHost, &entry.host);
                    Choice::Own
                }
            };
            Form { domain: domain.to_string(), choice, host: entry.host.clone(), port: entry.port, said: Said::Nothing }
        }
        None => Form { domain: domain.to_string(), choice: Choice::Unchosen, host: String::new(), port: 0, said: Said::Nothing },
    };
    ws.mail_ui.relay.form = Some(form);
    ws.sheet = Sheet::Mail(MailSheet::Relay);
}

/// Chooses a service or "My own relay". What was typed for the other one is cleared.
fn pick(ws: &mut Ws, choice: Option<String>) {
    let Some(form) = ws.mail_ui.relay.form.as_mut() else { return };
    let (choice, host, port) = match choice {
        Some(id) => match mail_relay::preset(&id) {
            Some(preset) => (Choice::Preset(id), preset.hosts.first().map(|h| h.host.to_string()).unwrap_or_default(), preset.ports.first().map_or(0, |p| p.port)),
            None => return,
        },
        None => (Choice::Own, String::new(), OWN_PORTS[0]),
    };
    if form.choice == choice {
        return;
    }
    form.choice = choice;
    form.host = host;
    form.port = port;
    form.said = Said::Nothing;
    ws.drafts.mail.clear_relay();
}

/// The entry the form describes, from the choices and the typed texts.
fn entry_of(ws: &Ws, form: &Form) -> Result<RelayEntry, Words> {
    let drafts = &ws.drafts.mail;
    match &form.choice {
        Choice::Unchosen => Err(Words::new("azworkspace-relay-pick-first")),
        Choice::Preset(id) => RelayEntry::new(&form.domain, Some(id), &form.host, form.port, &drafts.relay_user, &ws.limits),
        Choice::Own => RelayEntry::new(&form.domain, None, &drafts.relay_host, form.port, &drafts.relay_user, &ws.limits),
    }
}

/// Tells the sheet why nothing was started.
fn fail(ws: &mut Ws, words: Words) {
    if let Some(form) = ws.mail_ui.relay.form.as_mut() {
        form.said = Said::Failed(words);
    }
}

/// The entry, the typed key and the way in of the form, or why there is none. The sheet says why.
fn from_form(ws: &mut Ws) -> Option<(RelayEntry, Secret, Target)> {
    let form = ws.mail_ui.relay.form.clone()?;
    if form.said == Said::Working || ws.running > 0 {
        return None;
    }
    let entry = match entry_of(ws, &form) {
        Ok(entry) => entry,
        Err(words) => {
            fail(ws, words);
            return None;
        }
    };
    let typed = ws.drafts.mail.relay_secret.trim();
    if typed.is_empty() || typed.chars().any(char::is_control) {
        fail(ws, Words::new("azworkspace-relay-secret-invalid"));
        return None;
    }
    let secret = Secret::new(typed);
    match server_of(ws, &form.domain) {
        Ok(target) => Some((entry, secret, target)),
        Err(words) => {
            fail(ws, words);
            None
        }
    }
}

fn test_form(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Some((entry, secret, target)) = from_form(ws) else { return };
    if let Some(form) = ws.mail_ui.relay.form.as_mut() {
        form.said = Said::Working;
    }
    let services = ws.services.clone();
    work(ws, "azworkspace-relay-busy-test", job(Job::Test { entry: Box::new(entry), secret: Some(secret), from_form: true, target, services }), out);
}

fn switch_form(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Some((entry, secret, _)) = from_form(ws) else { return };
    let settings = &ws.mail_ui.relay.settings;
    if settings.for_domain(&entry.domain).is_none() && settings.entries.len() >= mail_relay::MAX_RELAYS {
        fail(ws, Words::new("azworkspace-relay-too-many").arg("max", mail_relay::MAX_RELAYS));
        return;
    }
    let to = match mail_of(ws, &entry.domain) {
        Ok(to) => to,
        Err(words) => {
            fail(ws, words);
            return;
        }
    };
    if let Some(form) = ws.mail_ui.relay.form.as_mut() {
        form.said = Said::Working;
    }
    let others = others_of(ws, &entry.domain);
    let services = ws.services.clone();
    work(ws, "azworkspace-relay-busy-on", job(Job::SwitchOn { entry: Box::new(entry), secret, others, to, services }), out);
}

fn test_saved(ws: &mut Ws, domain: &str, out: &mut Vec<Effect>) {
    if ws.mail_ui.relay.pending.is_some() || ws.running > 0 {
        return;
    }
    let Some(entry) = ws.mail_ui.relay.settings.for_domain(domain).cloned() else { return };
    match server_of(ws, domain) {
        Ok(target) => {
            ws.mail_ui.relay.pending = Some(domain.to_string());
            let services = ws.services.clone();
            work(ws, "azworkspace-relay-busy-test", job(Job::Test { entry: Box::new(entry), secret: None, from_form: false, target, services }), out);
        }
        Err(words) => ws.notice = Some(words),
    }
}

fn switch_off(ws: &mut Ws, domain: &str, out: &mut Vec<Effect>) {
    if ws.mail_ui.relay.pending.is_some() || ws.running > 0 || ws.mail_ui.relay.settings.for_domain(domain).is_none() {
        return;
    }
    match mail_of(ws, domain) {
        Ok(to) => {
            ws.mail_ui.relay.pending = Some(domain.to_string());
            let remaining = others_of(ws, domain);
            let services = ws.services.clone();
            work(ws, "azworkspace-relay-busy-off", job(Job::SwitchOff { domain: domain.to_string(), remaining, to, services }), out);
        }
        Err(words) => ws.notice = Some(words),
    }
}

// ---- what the state op shows ----

fn verdict_name(verdict: RelayVerdict) -> &'static str {
    match verdict {
        RelayVerdict::Ready => "ready",
        RelayVerdict::PortBlocked => "port-blocked",
        RelayVerdict::NotSmtp => "not-smtp",
        RelayVerdict::NoTls => "no-tls",
        RelayVerdict::TlsFailed => "tls-failed",
        RelayVerdict::WrongPassword => "wrong-password",
        RelayVerdict::TryLater => "try-later",
        RelayVerdict::NoLogin => "no-login",
        RelayVerdict::Unclear => "unclear",
    }
}

/// The state as the state op shows it. It holds no key. `count`, `first`, `verdict`, `choice` and
/// `said` are the flat forms of the lists below, for the scenes of the end-to-end tests.
pub(crate) fn state_json(ws: &Ws) -> serde_json::Value {
    let ui = &ws.mail_ui.relay;
    let choice = |f: &Form| match &f.choice {
        Choice::Unchosen => "unchosen".to_string(),
        Choice::Own => "own".to_string(),
        Choice::Preset(id) => id.clone(),
    };
    let said = |f: &Form| match &f.said {
        Said::Nothing => "nothing",
        Said::Working => "working",
        Said::Verdict(v, _) => verdict_name(*v),
        Said::Failed(_) => "failed",
    };
    let verdict = |l: &Look| l.result.as_ref().map_or("failed", |v| verdict_name(*v));
    let form = ui.form.as_ref().map(|f| serde_json::json!({ "domain": f.domain, "choice": choice(f), "host": f.host, "port": f.port, "said": said(f) }));
    serde_json::json!({
        "count": ui.settings.entries.len(),
        "first": ui.settings.entries.first().map(|e| e.preset.clone().unwrap_or_else(|| "own".to_string())),
        "verdict": ui.looks.first().map(|(_, l)| verdict(l)),
        "choice": ui.form.as_ref().map(choice),
        "said": ui.form.as_ref().map(said),
        "relays": ui.settings.entries.iter().map(|e| serde_json::json!({ "domain": e.domain, "preset": e.preset, "host": e.host, "port": e.port, "user": e.username })).collect::<Vec<_>>(),
        "looks": ui.looks.iter().map(|(d, l)| serde_json::json!({ "domain": d, "verdict": verdict(l) })).collect::<Vec<_>>(),
        "form": form,
        "unreadable": ui.unreadable.is_some(),
    })
}

// ---- the cards ----

/// The SPF record found at the domain, if one was read.
fn spf_found(ws: &Ws, domain: &str) -> Option<String> {
    let record = ws.workspace.domain(domain)?.records.iter().find(|r| r.role == Role::Spf)?;
    match &record.state {
        State::Found => Some(record.value.clone()),
        State::Wrong(found) => Some(found.clone()),
        _ => None,
    }
}

/// How long ago `at` (seconds since 1970) was.
fn ago_of(at: u64) -> String {
    ws_look::ago_seconds(azul_appkit::update::unix_now().saturating_sub(at))
}

/// The mark and the words of a test.
fn look_row(look: &Look, id: &str) -> Dom {
    let (level, words) = match &look.result {
        Ok(verdict) => (verdict.level(), ws_look::say(&verdict.words(&look.host, look.port))),
        Err(words) => (Level::Warn, ws_look::say(words)),
    };
    let mut children = vec![dot(level), plain(&words)];
    children.push(muted(&t_args("azworkspace-health-looked", &[("ago", Arg::from(ago_of(look.at)))])));
    pieces::flex_row("gap: 8px; align-items: flex-start; flex-wrap: wrap;", children).with_id(id)
}

/// The cards of the tab: one per domain, "Outgoing mail".
pub(crate) fn cards(m: &Manager, app: &RefAny) -> Vec<Dom> {
    let ws = &m.ws;
    ws.workspace.domains.iter().enumerate().map(|(i, d)| domain_card(ws, app, i, &d.name)).collect()
}

/// What can be done with the way the mail of `domain` goes out. All of it but the text to copy needs the server.
fn domain_commands(ws: &Ws, i: usize, domain: &str) -> Commands<Act> {
    let ui = &ws.mail_ui.relay;
    let busy = ws.running > 0 || ui.pending.is_some();
    let no_server = server_of(ws, domain).is_err();
    let of = |name: &str, label: &str, icon: &'static str, go: fn(String) -> RelayAct| Command::new(format!("workspace-relay-{name}-{i}"), label, icon, act(go(domain.to_string())));
    let on_server = |command: Command<Act>| command.held_while(no_server, "azworkspace-relay-need-server");
    let list = Commands::of(format!("workspace-relay-{i}"), domain);
    let Some(entry) = ui.settings.for_domain(domain) else {
        return list.main(on_server(of("setup", "azworkspace-relay-setup", "alt_route", RelayAct::Open)));
    };
    let copy = mail_relay::include_to_copy(entry)
        .map(|include| of("copy", &t_args("azworkspace-relay-copy-include", &[("include", Arg::from(include.as_str()))]), "content_copy", RelayAct::CopyInclude));
    let off = Command::new(format!("workspace-relay-off-{i}"), "azworkspace-relay-off", "undo", Act::Ask(Box::new(act(RelayAct::SwitchOff(domain.to_string())))));
    list.main(on_server(of("test", "azworkspace-relay-test", "send", RelayAct::TestSaved)).held_while(busy, BUSY))
        .with(on_server(of("change", "azworkspace-relay-change", "edit", RelayAct::Open)))
        .with_some(copy)
        .danger(on_server(off).held_while(busy, BUSY))
}

fn domain_card(ws: &Ws, app: &RefAny, i: usize, domain: &str) -> Dom {
    let ui = &ws.mail_ui.relay;
    let server = server_of(ws, domain).is_ok();
    let mut children = vec![heading(&t_args("azworkspace-relay-title", &[("domain", Arg::from(domain))])), muted(&t(PLAIN_TRUTH))];
    if let Some(words) = &ui.unreadable {
        children.push(pieces::flex_row("gap: 8px;", vec![dot(Level::Warn), plain(&ws_look::say(words))]).with_id(format!("workspace-relay-unreadable-{i}").as_str()));
        return card(&format!("workspace-relay-{i}"), children);
    }
    match ui.settings.for_domain(domain) {
        None => {
            children.push(plain(&t("azworkspace-relay-direct")).with_id(format!("workspace-relay-direct-{i}").as_str()));
        }
        Some(entry) => {
            let name = entry.preset().map_or_else(|| entry.host.clone(), |p| p.name.to_string());
            children.push(
                plain(&t_args("azworkspace-relay-through", &[("name", Arg::from(name.as_str())), ("host", Arg::from(entry.host.as_str())), ("port", Arg::from(entry.port.to_string()))]))
                    .with_id(format!("workspace-relay-through-{i}").as_str()),
            );
            if let Some(look) = ui.look_of(domain) {
                children.push(look_row(look, &format!("workspace-relay-look-{i}")));
            }
            let spf = spf_found(ws, domain);
            for (n, check) in mail_relay::relay_checks(entry, spf.as_deref()).iter().enumerate() {
                children.push(line_row(&format!("workspace-relay-check-{i}-{n}"), check.level, "", &ws_look::say(&check.words), Vec::new()));
            }
        }
    }
    children.push(card_bar(app, &domain_commands(ws, i, domain)));
    if !server {
        children.push(muted(&t("azworkspace-relay-need-server")).with_id(format!("workspace-relay-need-server-{i}").as_str()));
    }
    card(&format!("workspace-relay-{i}"), children)
}

// ---- the sheet ----

/// The words of a fact nobody read on the page of the service.
fn fact_words(what: &str) -> &'static str {
    match what {
        "host" | "eu-host" => "azworkspace-relay-fact-host",
        "ports" | "port-587" | "ports-465-2525" => "azworkspace-relay-fact-ports",
        "login" => "azworkspace-relay-fact-login",
        "regions" => "azworkspace-relay-fact-regions",
        "spf" => "azworkspace-relay-fact-spf",
        _ => "azworkspace-relay-fact-other",
    }
}

/// The unconfirmed facts of a service, as one list of words (each said once).
fn unverified_words(preset: &RelayPreset) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for what in preset.unverified() {
        let key = fact_words(what);
        if !seen.contains(&key) {
            seen.push(key);
        }
    }
    seen.iter().map(|key| t(key)).collect::<Vec<_>>().join(", ")
}

fn port_label(port: u16, security: Security) -> String {
    let key = match security {
        Security::Tls => "azworkspace-relay-port-tls",
        Security::Starttls => "azworkspace-relay-port-starttls",
    };
    t_args(key, &[("port", Arg::from(port.to_string()))])
}

/// The sheet "Send through a relay".
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> Dom {
    let Some(form) = ws.mail_ui.relay.form.as_ref() else {
        return pieces::column("gap: 10px; padding: 4px 4px 12px 4px;", vec![controls(vec![button(app, "azworkspace-close", "workspace-relay-close", act(RelayAct::Close))])]);
    };
    let mut children = vec![heading(&t_args("azworkspace-relay-form-heading", &[("domain", Arg::from(form.domain.as_str()))])), muted(&t(PLAIN_TRUTH)), plain(&t("azworkspace-relay-steps"))];
    let mut services: Vec<commands::Choice<Act>> =
        mail_relay::RELAY_PRESETS.iter().map(|preset| commands::Choice::new(format!("workspace-relay-pick-{}", preset.id), preset.name, act(RelayAct::Pick(Some(preset.id.to_string()))))).collect();
    services.push(commands::Choice::new("workspace-relay-pick-own", "azworkspace-relay-own", act(RelayAct::Pick(None))));
    let chosen = match &form.choice {
        Choice::Unchosen => None,
        Choice::Preset(id) => mail_relay::RELAY_PRESETS.iter().position(|preset| preset.id == id),
        Choice::Own => Some(mail_relay::RELAY_PRESETS.len()),
    };
    // while nothing is chosen the list says the question itself
    if chosen.is_some() {
        children.push(plain(&t("azworkspace-relay-which")));
    }
    children.push(controls(vec![choice(app, "workspace-relay-pick", "azworkspace-relay-which", &services, chosen)]));
    match &form.choice {
        Choice::Unchosen => {}
        Choice::Preset(id) => {
            if let Some(preset) = mail_relay::preset(id) {
                children.extend(preset_form(ws, app, form, preset));
            }
        }
        Choice::Own => children.extend(own_form(ws, app, form)),
    }
    if form.choice != Choice::Unchosen {
        children.extend(result_and_buttons(ws, app, form));
    } else {
        children.push(controls(vec![button(app, "azworkspace-cancel", "workspace-relay-close", act(RelayAct::Close))]));
    }
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", children)
}

fn secret_rows(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let drafts = &ws.drafts.mail;
    vec![
        secret_field(app, Field::Mail(MailField::RelaySecret), &drafts.relay_secret, "azworkspace-relay-secret", "azworkspace-relay-secret-placeholder", "workspace-relay-secret", "gap: 3px; max-width: 420px;"),
    ]
}

fn user_row(ws: &Ws, app: &RefAny) -> Dom {
    field(app, Field::Mail(MailField::RelayUser), &ws.drafts.mail.relay_user, "azworkspace-relay-user", "azworkspace-relay-user-placeholder", "workspace-relay-user", "gap: 3px; max-width: 420px;")
}

/// The port, one of a few.
fn port_choice(app: &RefAny, form: &Form, ports: &[(u16, Security)]) -> [Dom; 2] {
    let options: Vec<commands::Choice<Act>> = ports.iter().map(|(port, security)| commands::Choice::new(format!("workspace-relay-port-{port}"), port_label(*port, *security), act(RelayAct::Port(*port)))).collect();
    let at = ports.iter().position(|(port, _)| form.port == *port);
    [plain(&t("azworkspace-relay-port")), controls(vec![choice(app, "workspace-relay-ports", "azworkspace-relay-port", &options, at)])]
}

fn preset_form(ws: &Ws, app: &RefAny, form: &Form, preset: &'static RelayPreset) -> Vec<Dom> {
    let mut out = vec![muted(&t(preset.get_key)).with_id("workspace-relay-get-key")];
    let unverified = unverified_words(preset);
    if !unverified.is_empty() {
        out.push(muted(&t_args("azworkspace-relay-unverified", &[("name", Arg::from(preset.name)), ("what", Arg::from(unverified.as_str()))])).with_id("workspace-relay-unverified"));
    }
    let mut links = Vec::new();
    if preset.signup_url.starts_with("https://") {
        links.push(button_text(app, &t_args("azworkspace-relay-signup", &[("name", Arg::from(preset.name))]), "workspace-relay-signup", act(RelayAct::OpenSignup)));
    }
    if preset.docs_url.starts_with("https://") {
        links.push(button_text(app, &t_args("azworkspace-relay-docs", &[("name", Arg::from(preset.name))]), "workspace-relay-docs", act(RelayAct::OpenDocs)));
    }
    out.push(controls(links));
    if preset.hosts.len() > 1 {
        out.push(plain(&t("azworkspace-relay-region")));
        let hosts: Vec<commands::Choice<Act>> = preset.hosts.iter().map(|h| commands::Choice::new(format!("workspace-relay-host-{}", h.id), h.label, act(RelayAct::Host(h.host.to_string())))).collect();
        let at = preset.hosts.iter().position(|h| form.host == h.host);
        out.push(controls(vec![choice(app, "workspace-relay-hosts", "azworkspace-relay-region", &hosts, at)]));
    } else if let Some(only) = preset.hosts.first() {
        out.push(code(only.host).with_id("workspace-relay-host-fixed"));
    }
    out.extend(port_choice(app, form, &preset.ports.iter().map(|o| (o.port, o.security)).collect::<Vec<_>>()));
    match preset.user {
        mail_relay::UserIs::Fixed(user) => out.push(muted(&t_args("azworkspace-relay-user-fixed", &[("user", Arg::from(user))])).with_id("workspace-relay-user-fixed")),
        mail_relay::UserIs::Typed => out.push(user_row(ws, app)),
    }
    out.extend(secret_rows(ws, app));
    out
}

fn own_form(ws: &Ws, app: &RefAny, form: &Form) -> Vec<Dom> {
    let mut out = vec![muted(&t("azworkspace-relay-get-own")).with_id("workspace-relay-get-key")];
    out.push(field(app, Field::Mail(MailField::RelayHost), &ws.drafts.mail.relay_host, "azworkspace-relay-host", "azworkspace-relay-host-placeholder", "workspace-relay-host", "gap: 3px; max-width: 420px;"));
    out.extend(port_choice(app, form, &OWN_PORTS.map(|port| (port, mail_relay::security_of(port)))));
    out.push(user_row(ws, app));
    out.extend(secret_rows(ws, app));
    out
}

/// What the last press said, and the buttons.
fn result_and_buttons(ws: &Ws, app: &RefAny, form: &Form) -> Vec<Dom> {
    let mut out = Vec::new();
    match &form.said {
        Said::Nothing => {}
        Said::Working => out.push(muted(&t("azworkspace-relay-busy-on")).with_id("workspace-relay-working")),
        Said::Verdict(verdict, words) => out.push(pieces::flex_row("gap: 8px; align-items: flex-start;", vec![dot(verdict.level()), plain(&ws_look::say(words))]).with_id("workspace-relay-said")),
        Said::Failed(words) => out.push(pieces::flex_row("gap: 8px; align-items: flex-start;", vec![dot(Level::Warn), plain(&ws_look::say(words))]).with_id("workspace-relay-failed")),
    }
    let working = form.said == Said::Working || ws.running > 0;
    let test = act(RelayAct::Test);
    let on = act(RelayAct::SwitchOn);
    out.push(controls(vec![
        button(app, "azworkspace-cancel", "workspace-relay-close", act(RelayAct::Close)),
        if working { idle_button(app, "azworkspace-relay-test", "workspace-relay-test", test, "azworkspace-busy") } else { button(app, "azworkspace-relay-test", "workspace-relay-test", test) },
        if working { idle_button(app, "azworkspace-relay-switch-on", "workspace-relay-switch-on", on, "azworkspace-busy") } else { primary(app, "azworkspace-relay-switch-on", "workspace-relay-switch-on", on) },
    ]));
    out
}

/// "Use a relay instead", for the port 25 card: opens the sheet for the domain of the mail server.
/// Nothing when that domain has a relay already or the server is not ready.
pub(crate) fn instead(ws: &Ws) -> Option<Command<Act>> {
    let server = crate::ws_lines::mail_server(&ws.workspace)?.id.clone();
    let domain = ws_jobs::mail_domain_of(ws, &server)?;
    if ws.mail_ui.relay.unreadable.is_some() || ws.mail_ui.relay.settings.for_domain(&domain).is_some() || server_of(ws, &domain).is_err() {
        return None;
    }
    Some(Command::new("workspace-port25-use-relay", "azworkspace-port25-use-relay", "alt_route", act(RelayAct::Open(domain))))
}

/// The name of the sheet for the state op.
pub(crate) fn sheet_name() -> &'static str {
    "mail-relay"
}

#[cfg(test)]
#[path = "ws_mail_relay_test.rs"]
mod ws_mail_relay_test;
