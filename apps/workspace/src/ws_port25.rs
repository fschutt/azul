//! Port 25 on the Sending tab of Mail: "Can this server send mail?". A look from the server at port
//! 25 of a few public mail hosts says whether outgoing mail can leave. Most providers close it on a
//! new server. The page says so calmly, lets the user pick the provider, shows the ticket text that
//! opens the port (with a button to copy it and one to open the provider's support page), and after
//! "I filed it" looks again every four hours.
//!
//! For Linode, Vultr and OVHcloud the app can also send the ticket through the provider's API. That
//! is a separate step with a preview of exactly what is sent, the key of the user from the key store
//! and one explicit press. The call is made once and never repeated. A ticket that may have arrived
//! is told as such.
//!
//! The state of the page is saved in `port25.json` in the workspace folder: the last verdict, when
//! the user filed the ticket, the provider the user picked and the ticket that was sent. It holds no
//! key and no text of a ticket.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use azul::prelude::*;
use azul_appkit::{
    commands::{Choice, Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    dns_records::State,
    limits::Limits,
    port25_probe::{self, Port25, Port25State, Port25Verdict},
    port25_ticket::{self, KeyKind, Sent, Source, TicketKey, Way},
    ssh::Target,
    vm::unblock::{self, Ticket, TicketFields, Unblock},
    words::Words,
};
use serde::{Deserialize, Serialize};

use crate::{
    ws::{Field, Services, Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_commands::{card_bar, choice, copy},
    ws_jobs::{self, Next, WsJob},
    ws_lines::{self, Line, Place},
    ws_look::{self, button, card, code, code_block, controls, dot, field, grey_dot, heading, idle_button, muted, plain, primary, secret_field},
    ws_mail_work::{MailAct, MailField, MailSheet},
    Manager,
};

/// The file of the saved state, in the workspace folder.
pub(crate) const FILE: &str = "port25.json";

/// The longest the file is read, in bytes.
const FILE_MAX: u64 = 64 * 1024;

/// The layout of the file.
const FMT: u32 = 1;

/// What the ticket says the server is for, when the user wrote nothing. The ticket is English on
/// purpose: the support of the provider reads it.
pub(crate) const DEFAULT_PURPOSE: &str = "Small business mail server";

/// The most messages a day the page accepts.
const VOLUME_DIGITS: usize = 6;

/// How long a probe may take, in seconds (four hosts of ten seconds each, and the connection).
const PROBE_SECONDS: u64 = 90;

/// What is saved between runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Saved {
    pub(crate) fmt_ver: u32,
    /// The id of the server this state is about.
    pub(crate) server: String,
    pub(crate) port25: Port25State,
    /// The provider the user picked, by its id in `vm::unblock`.
    pub(crate) provider: Option<String>,
    /// The ticket the app sent for the user.
    pub(crate) sent: Option<SentTicket>,
}

impl Default for Saved {
    fn default() -> Saved {
        Saved { fmt_ver: FMT, server: String::new(), port25: Port25State::new(), provider: None, sent: None }
    }
}

/// A ticket the app sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SentTicket {
    /// Seconds since 1970.
    pub(crate) at: i64,
    pub(crate) provider: String,
    /// The number the provider gave it; empty when the answer had none.
    pub(crate) id: String,
}

/// The last look of this run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Look {
    pub(crate) server: String,
    pub(crate) at: u64,
    pub(crate) result: Result<Port25, Words>,
}

/// What the key store said about the key for tickets of the provider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeyView {
    #[default]
    Unknown,
    Missing,
    Found(Source),
}

/// Where the sheet "Send the ticket" is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Step {
    /// The key store is asked.
    #[default]
    Looking,
    /// The preview (or the form of the key) is shown.
    Ready,
    /// The call is made.
    Sending,
    /// The provider took the ticket; its number (empty: it gave none).
    Sent(String),
    /// Nothing was sent, or it may or may not have arrived (the words say which).
    Failed(Words),
}

/// What the page knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Port25Ui {
    pub(crate) saved: Saved,
    pub(crate) look: Option<Look>,
    /// When the last probe started in this run (0: none).
    pub(crate) at: u64,
    pub(crate) key: KeyView,
    pub(crate) step: Step,
    /// What the preview shows and what is sent: the provider and the ticket, as they were when the
    /// sheet opened.
    pub(crate) snapshot: Option<(String, Ticket)>,
}

impl Port25Ui {
    /// The state of a window that opens on `dir`: what an earlier run saved.
    pub(crate) fn open(dir: &Path) -> Port25Ui {
        Port25Ui { saved: load(dir), ..Port25Ui::default() }
    }
}

/// The saved state of an earlier run. A file that is missing, too big, not readable or of another
/// layout is no state.
pub(crate) fn load(dir: &Path) -> Saved {
    let path = dir.join(FILE);
    let Ok(meta) = std::fs::metadata(&path) else { return Saved::default() };
    if meta.len() > FILE_MAX {
        return Saved::default();
    }
    let Ok(bytes) = std::fs::read(path) else { return Saved::default() };
    let Ok(mut saved) = serde_json::from_slice::<Saved>(&bytes) else { return Saved::default() };
    if saved.fmt_ver != FMT || saved.port25.fmt_ver != port25_probe::STATE_VERSION {
        return Saved::default();
    }
    saved.provider = saved.provider.filter(|id| unblock::of(id).is_some());
    saved.sent = saved.sent.filter(|s| s.provider.len() <= 32 && s.id.len() <= port25_ticket::ID_CHARS);
    saved
}

/// The state as the file holds it.
fn text_of(saved: &Saved) -> String {
    serde_json::to_string_pretty(saved).unwrap_or_default()
}

// ---- what the window knows about the server ----

/// The mail server and its way in.
fn server_target(ws: &Ws) -> Option<(String, Target)> {
    let server = ws_lines::mail_server(&ws.workspace)?;
    server.host_key.as_ref()?;
    let id = server.id.clone();
    let target = ws_jobs::target_of(ws, &id)?;
    Some((id, target))
}

/// The saved state when it is about the mail server, else a new one.
fn saved_for(ws: &Ws) -> Saved {
    let server = ws_lines::mail_server(&ws.workspace).map(|s| s.id.as_str()).unwrap_or_default();
    let saved = &ws.mail_ui.port25.saved;
    if saved.server == server {
        saved.clone()
    } else {
        Saved { server: server.to_string(), ..Saved::default() }
    }
}

/// The company the person picked for the mail server `server`.
pub(crate) fn picked_for(ws: &Ws, server: &str) -> Option<&'static Unblock> {
    let saved = &ws.mail_ui.port25.saved;
    (saved.server == server).then(|| saved.provider.as_deref().and_then(unblock::of)).flatten()
}

/// The last look at outgoing port 25 of the mail server `server`, and when it was.
pub(crate) fn looked_for(ws: &Ws, server: &str) -> Option<(i64, Port25Verdict)> {
    let saved = &ws.mail_ui.port25.saved;
    (saved.server == server).then_some(saved.port25.last).flatten()
}

/// What the page says about outgoing port 25.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    NotLooked,
    Open,
    Shut,
    Unclear,
    /// The look itself failed (the server could not be reached).
    Failed(Words),
}

pub(crate) fn shown(ws: &Ws) -> Shown {
    if let Some(Look { result: Err(words), .. }) = &ws.mail_ui.port25.look {
        return Shown::Failed(words.clone());
    }
    match saved_for(ws).port25.last {
        Some((_, Port25Verdict::Open)) => Shown::Open,
        Some((_, Port25Verdict::Shut)) => Shown::Shut,
        Some((_, Port25Verdict::Unclear)) => Shown::Unclear,
        None => Shown::NotLooked,
    }
}

/// The row of the provider the user picked.
pub(crate) fn provider(ws: &Ws) -> Option<&'static Unblock> {
    saved_for(ws).provider.as_deref().and_then(unblock::of)
}

/// The numbers of a ticket: the typed values or their defaults.
fn volume_of(text: &str) -> Option<u32> {
    let digits: String = text.chars().filter(char::is_ascii_digit).take(VOLUME_DIGITS).collect();
    digits.parse::<u32>().ok().filter(|v| *v > 0)
}

/// Whether the lines of the mail domain are all found: SPF, DKIM and DMARC are then in place.
fn auth_ready(ws: &Ws, domain: &str) -> bool {
    ws.workspace.domain(domain).is_some_and(|d| !d.records.is_empty() && d.records.iter().all(|r| r.state == State::Found))
}

/// The ticket for `entry` from what the app knows and what the user typed.
///
/// # Errors
///
/// The words of `vm::unblock::ticket`: a provider that asks for a name, an address that cannot be a
/// server on the internet, a text that is empty.
pub(crate) fn compose(ws: &Ws, entry: &Unblock) -> Result<Ticket, Words> {
    let server = ws_lines::mail_server(&ws.workspace).ok_or_else(|| Words::new("azworkspace-port25-needs-server"))?;
    let domain = ws_jobs::mail_domain_of(ws, &server.id).ok_or_else(|| Words::new("azworkspace-port25-needs-domain"))?;
    let address = server.ipv4.clone().unwrap_or_else(|| server.host.clone());
    let drafts = &ws.drafts.mail;
    let purpose = if drafts.purpose.trim().is_empty() { DEFAULT_PURPOSE } else { drafts.purpose.trim() };
    let contact = drafts.contact.trim();
    let fields = TicketFields {
        domain: &domain,
        server_address: &address,
        purpose,
        contact_name: (!contact.is_empty()).then_some(contact),
        volume_per_day: volume_of(&drafts.volume),
        auth_ready: auth_ready(ws, &domain),
    };
    unblock::ticket(entry, &fields)
}

// ---- the work ----

/// One piece of work.
#[derive(Clone)]
pub(crate) enum Job {
    /// Look from the server at port 25 of a few public mail hosts.
    Probe { server: String, target: Target, services: Services },
    /// Ask the key store which key there is for tickets of this provider.
    KeyLook { provider: String, services: Services },
    /// Keep a key in the key store.
    KeySave { provider: String, key: Box<TicketKey>, services: Services },
    /// Take the key made for tickets out of the key store.
    KeyForget { provider: String, services: Services },
    /// Send the ticket. ONE call, never repeated.
    Send { provider: String, ticket: Box<Ticket>, services: Services },
    /// Write the state file.
    Keep { path: PathBuf, text: String },
}

/// What a job found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Probed { server: String, result: Result<Port25, Words>, at: u64 },
    KeyLooked { provider: String, result: Result<Option<Source>, Words> },
    KeySaved { provider: String, result: Result<(), Words> },
    KeyForgotten { provider: String, result: Result<(), Words> },
    Sent { provider: String, result: Result<Sent, Words>, at: i64 },
    Kept(Result<(), Words>),
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: Job, limits: &Limits) -> Answer {
    match job {
        Job::Probe { server, target, services } => {
            let result = probe(&services, &target, limits);
            Answer::Probed { server, result, at: azul_appkit::update::unix_now() }
        }
        Job::KeyLook { provider, services } => {
            let result = match unblock::of(&provider) {
                Some(entry) => port25_ticket::load_key(entry, services.keyring.as_ref()).map(|found| found.map(|(_, source)| source)),
                None => Err(Words::new("azworkspace-port25-send-none").arg("provider", &provider)),
            };
            Answer::KeyLooked { provider, result }
        }
        Job::KeySave { provider, key, services } => {
            let result = match unblock::of(&provider) {
                Some(entry) => port25_ticket::save_key(entry, &key, services.keyring.as_ref()),
                None => Err(Words::new("azworkspace-port25-send-none").arg("provider", &provider)),
            };
            Answer::KeySaved { provider, result }
        }
        Job::KeyForget { provider, services } => {
            let result = match unblock::of(&provider) {
                Some(entry) => port25_ticket::forget_key(entry, services.keyring.as_ref()),
                None => Err(Words::new("azworkspace-port25-send-none").arg("provider", &provider)),
            };
            Answer::KeyForgotten { provider, result }
        }
        Job::Send { provider, ticket, services } => {
            let result = send(&services, &provider, &ticket, limits);
            Answer::Sent { provider, result, at: i64::try_from(azul_appkit::update::unix_now()).unwrap_or(i64::MAX) }
        }
        Job::Keep { path, text } => {
            let result = azul_appkit::update::write_bytes(&path, text.as_bytes())
                .map_err(|_| Words::new("azworkspace-port25-not-saved"));
            Answer::Kept(result)
        }
    }
}

/// The look from the server.
fn probe(services: &Services, target: &Target, limits: &Limits) -> Result<Port25, Words> {
    let script = port25_probe::port25_script(&port25_probe::HOSTS, port25_probe::SMTP_PORT).ok_or_else(|| Words::new("azworkspace-port25-failed"))?;
    let output = services.ssh.run(target, &script, Duration::from_secs(PROBE_SECONDS))?;
    if output.code != 0 {
        return Err(Words::new("azworkspace-port25-failed"));
    }
    Ok(port25_probe::parse_port25(&output.stdout, limits))
}

/// The call of the ticket: the key is read from the key store here, on the worker, and goes into the
/// call and nowhere else.
fn send(services: &Services, provider: &str, ticket: &Ticket, limits: &Limits) -> Result<Sent, Words> {
    let entry = unblock::of(provider).ok_or_else(|| Words::new("azworkspace-port25-send-none").arg("provider", provider))?;
    let (key, _) = port25_ticket::load_key(entry, services.keyring.as_ref())?.ok_or_else(|| Words::new("azworkspace-port25-key-missing").arg("provider", entry.name))?;
    port25_ticket::send(entry, ticket, &key, services.http.as_ref(), limits)
}

/// The job that writes the state, unless this is a sample run.
fn keep_job(ws: &Ws) -> Option<WsJob> {
    if ws.services.sample_dns.is_some() {
        return None;
    }
    let text = text_of(&saved_for(ws));
    Some(WsJob::Mail(Box::new(crate::ws_mail_work::Job::Port25(Job::Keep { path: ws.dir.join(FILE), text }))))
}

/// Writes the state (no busy line: a save is quiet).
fn keep(ws: &mut Ws, out: &mut Vec<Effect>) {
    if let Some(job) = keep_job(ws) {
        crate::ws_actions::work_quietly(ws, job, out);
    }
}

fn job(job: Job) -> WsJob {
    WsJob::Mail(Box::new(crate::ws_mail_work::Job::Port25(job)))
}

/// Puts an answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let mut next = Next::default();
    match answer {
        Answer::Probed { server, result, at } => {
            let mut saved = saved_for(ws);
            saved.server = server.clone();
            if let Ok(found) = &result {
                saved.port25.recorded(i64::try_from(at).unwrap_or(i64::MAX), found.verdict());
            }
            ws.mail_ui.port25.saved = saved;
            ws.mail_ui.port25.look = Some(Look { server, at, result });
            next.jobs.extend(keep_job(ws));
        }
        Answer::KeyLooked { provider, result } => {
            if ws.mail_ui.port25.snapshot.as_ref().is_some_and(|(id, _)| *id == provider) {
                match result {
                    Ok(found) => {
                        ws.mail_ui.port25.key = found.map_or(KeyView::Missing, KeyView::Found);
                        ws.mail_ui.port25.step = Step::Ready;
                    }
                    Err(words) => ws.mail_ui.port25.step = Step::Failed(words),
                }
            }
        }
        Answer::KeySaved { provider, result } => match result {
            Ok(()) => {
                ws.notice = Some(Words::new("azworkspace-port25-key-saved"));
                next.jobs.push(job(Job::KeyLook { provider, services: ws.services.clone() }));
            }
            Err(words) => ws.notice = Some(words),
        },
        Answer::KeyForgotten { provider, result } => match result {
            Ok(()) => {
                ws.notice = Some(Words::new("azworkspace-port25-key-forgotten"));
                next.jobs.push(job(Job::KeyLook { provider, services: ws.services.clone() }));
            }
            Err(words) => ws.notice = Some(words),
        },
        Answer::Sent { provider, result, at } => match result {
            Ok(sent) => {
                let mut saved = saved_for(ws);
                saved.provider = Some(provider.clone());
                saved.sent = Some(SentTicket { at, provider, id: sent.id.clone() });
                // a ticket the app sent is a ticket filed: the page waits and looks again
                saved.port25.filed(at);
                ws.mail_ui.port25.saved = saved;
                ws.mail_ui.port25.at = u64::try_from(at).unwrap_or(0);
                ws.mail_ui.port25.step = Step::Sent(sent.id);
                next.jobs.extend(keep_job(ws));
            }
            Err(words) => ws.mail_ui.port25.step = Step::Failed(words),
        },
        Answer::Kept(Err(words)) => ws.notice = Some(words),
        Answer::Kept(Ok(())) => {}
    }
    next
}

// ---- what a button does ----

/// What a button of the port 25 card does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Port25Act {
    /// Looks from the server at port 25.
    Probe,
    /// The provider the server runs at (`None`: choose again).
    Provider(Option<String>),
    /// Copies the subject and the text of the ticket.
    CopyTicket,
    /// Opens the support page of the provider.
    OpenSupport,
    /// "I filed it".
    Filed,
    /// "Mark as not sent".
    NotFiled,
    /// Opens the sheet that sends the ticket for the user.
    OpenTicket,
    /// Keeps the key typed in the sheet.
    SaveKey,
    /// Takes the saved key out of the key store.
    ForgetKey,
    /// Shows the form of the key again.
    OtherKey,
    /// Sends the ticket. Only from the preview, and only once.
    Send,
    /// Closes the sheet and forgets what was typed in it.
    CloseTicket,
}

/// The act of a button of this card.
pub(crate) fn act(act: Port25Act) -> Act {
    Act::Mail(MailAct::Port25(act))
}

/// The mail server's id and way in, or the words that say there is none.
fn need_server(ws: &mut Ws) -> Option<(String, Target)> {
    let found = server_target(ws);
    if found.is_none() {
        ws.notice = Some(Words::new("azworkspace-port25-needs-server"));
    }
    found
}

/// Clears what was typed for a key.
fn clear_key_drafts(ws: &mut Ws) {
    let drafts = &mut ws.drafts.mail;
    drafts.token.clear();
    drafts.ovh_app.clear();
    drafts.ovh_secret.clear();
    drafts.ovh_consumer.clear();
}

/// `act` on the state.
pub(crate) fn reduce(ws: &mut Ws, what: Port25Act, out: &mut Vec<Effect>) {
    match what {
        Port25Act::Probe => {
            let Some((server, target)) = need_server(ws) else { return };
            ws.mail_ui.port25.at = azul_appkit::update::unix_now();
            let services = ws.services.clone();
            work(ws, "azworkspace-busy-port25", job(Job::Probe { server, target, services }), out);
        }
        Port25Act::Provider(id) => {
            let id = id.filter(|id| unblock::of(id).is_some());
            let mut saved = saved_for(ws);
            saved.provider = id;
            ws.mail_ui.port25.saved = saved;
            keep(ws, out);
        }
        Port25Act::CopyTicket => {
            let text = provider(ws).and_then(|entry| compose(ws, entry).ok()).map(|ticket| format!("{}\n\n{}", ticket.subject, ticket.body));
            match text {
                Some(text) => {
                    out.push(Effect::Copy(text));
                    ws.notice = Some(Words::new("azworkspace-port25-copied"));
                }
                None => ws.notice = Some(Words::new("azworkspace-port25-no-ticket")),
            }
        }
        Port25Act::OpenSupport => match provider(ws).map(|entry| entry.support_url.value).filter(|url| url.starts_with("https://")) {
            Some(url) => out.push(Effect::OpenUrl(url.to_string())),
            None => ws.notice = Some(Words::new("azworkspace-port25-no-ticket")),
        },
        Port25Act::Filed => {
            let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(i64::MAX);
            let mut saved = saved_for(ws);
            saved.port25.filed(now);
            ws.mail_ui.port25.saved = saved;
            // the provider has not acted yet: the first look is in four hours
            ws.mail_ui.port25.at = azul_appkit::update::unix_now();
            keep(ws, out);
            ws.notice = Some(Words::new("azworkspace-port25-filed-now"));
        }
        Port25Act::NotFiled => {
            let mut saved = saved_for(ws);
            saved.port25.filed_at = None;
            ws.mail_ui.port25.saved = saved;
            keep(ws, out);
        }
        Port25Act::OpenTicket => open_ticket(ws, out),
        Port25Act::SaveKey => save_key(ws, out),
        Port25Act::ForgetKey => {
            let Some((id, _)) = ws.mail_ui.port25.snapshot.clone() else { return };
            let services = ws.services.clone();
            ws.mail_ui.port25.step = Step::Looking;
            work(ws, "azworkspace-busy-port25-key", job(Job::KeyForget { provider: id, services }), out);
        }
        Port25Act::OtherKey => {
            clear_key_drafts(ws);
            ws.mail_ui.port25.key = KeyView::Missing;
        }
        Port25Act::Send => send_now(ws, out),
        Port25Act::CloseTicket => ws.close_sheet(),
    }
}

/// The ticket sheet was closed, by its button or by the dialog: the typed key and the kept ticket
/// are forgotten.
pub(crate) fn closed(ws: &mut Ws) {
    clear_key_drafts(ws);
    ws.mail_ui.port25.snapshot = None;
    ws.mail_ui.port25.step = Step::Looking;
}

/// Opens the sheet. The ticket is composed now and kept: what the preview shows is what is sent.
fn open_ticket(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Some(entry) = provider(ws) else { return };
    if Way::of(entry).is_none() {
        ws.notice = Some(Words::new("azworkspace-port25-send-none").arg("provider", entry.name));
        return;
    }
    let ticket = match compose(ws, entry) {
        Ok(ticket) => ticket,
        Err(words) => {
            ws.notice = Some(words);
            return;
        }
    };
    clear_key_drafts(ws);
    let services = ws.services.clone();
    let ui = &mut ws.mail_ui.port25;
    ui.snapshot = Some((entry.id.to_string(), ticket));
    ui.step = Step::Looking;
    ui.key = KeyView::Unknown;
    ws.sheet = Sheet::Mail(MailSheet::Ticket);
    work(ws, "azworkspace-busy-port25-key", job(Job::KeyLook { provider: entry.id.to_string(), services }), out);
}

/// Keeps the key typed in the sheet and clears the fields at once.
fn save_key(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Some((id, _)) = ws.mail_ui.port25.snapshot.clone() else { return };
    let Some(entry) = unblock::of(&id) else { return };
    let Some(way) = Way::of(entry) else { return };
    let drafts = &ws.drafts.mail;
    let made = match way.key_kind() {
        KeyKind::Token => port25_ticket::token_key(&drafts.token),
        KeyKind::OvhKey => port25_ticket::ovh_key(&drafts.ovh_app, &drafts.ovh_secret, &drafts.ovh_consumer, &drafts.ovh_region),
    };
    match made {
        Ok(key) => {
            clear_key_drafts(ws);
            let services = ws.services.clone();
            ws.mail_ui.port25.step = Step::Looking;
            work(ws, "azworkspace-busy-port25-key", job(Job::KeySave { provider: id, key: Box::new(key), services }), out);
        }
        Err(words) => ws.notice = Some(words),
    }
}

/// The press on "Send now". It works from the preview with a key found, once.
fn send_now(ws: &mut Ws, out: &mut Vec<Effect>) {
    let ui = &ws.mail_ui.port25;
    if ui.step != Step::Ready || !matches!(ui.key, KeyView::Found(_)) {
        return;
    }
    let Some((id, ticket)) = ui.snapshot.clone() else { return };
    let services = ws.services.clone();
    ws.mail_ui.port25.step = Step::Sending;
    work(ws, "azworkspace-busy-port25-send", job(Job::Send { provider: id, ticket: Box::new(ticket), services }), out);
}

// ---- the timer and the lines ----

/// Whether the probe runs now by itself: a ticket was filed, the way is not open, the last look is
/// four hours old, and nothing else runs.
pub(crate) fn due(ws: &Ws, now: u64) -> bool {
    if ws.services.sample_dns.is_some() || ws.running > 0 || ws.onboarding_open || server_target(ws).is_none() {
        return false;
    }
    let ui = &ws.mail_ui.port25;
    let waited = ui.at == 0 || now.saturating_sub(ui.at) >= u64::try_from(port25_probe::REPROBE_SECONDS).unwrap_or(u64::MAX);
    waited && saved_for(ws).port25.due(i64::try_from(now).unwrap_or(i64::MAX))
}

/// Checks port 25 once by itself after a mail server was set up, so the page shows right away whether the server can send mail.
pub(crate) fn first_look(ws: &mut Ws) -> Option<WsJob> {
    if saved_for(ws).port25.last.is_some() {
        return None;
    }
    let (server, target) = server_target(ws)?;
    ws.mail_ui.port25.at = azul_appkit::update::unix_now();
    Some(job(Job::Probe { server, target, services: ws.services.clone() }))
}

/// The line of the Overview and of Mail: the server cannot send yet.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    let Some(server) = ws_lines::mail_server(&ws.workspace) else { return Vec::new() };
    let saved = saved_for(ws);
    if !matches!(saved.port25.last, Some((_, Port25Verdict::Shut))) || saved.port25.is_open() {
        return Vec::new();
    }
    let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(i64::MAX);
    let key = if saved.port25.gave_up(now) {
        "azworkspace-port25-line-gave-up"
    } else if saved.port25.filed_at.is_some() {
        "azworkspace-port25-line-waiting"
    } else {
        "azworkspace-port25-line-shut"
    };
    vec![Line { id: format!("port25:{}", server.id), level: Level::Warn, source: server.name.clone(), words: Words::new(key), fix: None, place: Place::Mail }]
}

/// The state as the state op shows it.
pub(crate) fn state_json(ws: &Ws) -> serde_json::Value {
    let ui = &ws.mail_ui.port25;
    let saved = saved_for(ws);
    serde_json::json!({
        "shown": match shown(ws) {
            Shown::NotLooked => "not-looked",
            Shown::Open => "open",
            Shown::Shut => "shut",
            Shown::Unclear => "unclear",
            Shown::Failed(_) => "failed",
        },
        "provider": saved.provider,
        "filed": saved.port25.filed_at.is_some(),
        "sent": saved.sent.as_ref().map(|s| s.id.clone()),
        "key": match ui.key {
            KeyView::Unknown => "unknown",
            KeyView::Missing => "missing",
            KeyView::Found(Source::Ticket) => "ticket",
            KeyView::Found(Source::Servers) => "servers",
        },
        "step": match &ui.step {
            Step::Looking => "looking",
            Step::Ready => "ready",
            Step::Sending => "sending",
            Step::Sent(_) => "sent",
            Step::Failed(_) => "failed",
        },
    })
}

// ---- the page ----

/// The mark and the words of what the page says.
fn status(shown: &Shown) -> (Dom, String) {
    match shown {
        Shown::Open => (dot(Level::Ok), t("azworkspace-port25-open")),
        Shown::Shut => (dot(Level::Warn), t("azworkspace-port25-shut")),
        Shown::Unclear => (grey_dot(), t("azworkspace-port25-unclear")),
        Shown::NotLooked => (grey_dot(), t("azworkspace-port25-not-looked")),
        Shown::Failed(words) => (dot(Level::Warn), ws_look::say(words)),
    }
}

/// The card: can this server send mail, and what to do when it cannot.
pub(crate) fn card_of(m: &Manager, app: &RefAny) -> Vec<Dom> {
    let ws = &m.ws;
    let busy = ws.running > 0;
    let mut out = Vec::new();
    let shown = shown(ws);
    let (mark, words) = status(&shown);
    let saved = saved_for(ws);
    let look = if busy {
        idle_button(app, "azworkspace-check-now", "workspace-port25-look", act(Port25Act::Probe), "azworkspace-busy")
    } else {
        button(app, "azworkspace-check-now", "workspace-port25-look", act(Port25Act::Probe))
    };
    let mut children = vec![
        heading(&t("azworkspace-port25-title")),
        pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap;", vec![mark, pieces::block("flex-grow: 1; font-size: 14px; min-width: 200px;", pieces::text(words)).with_id("workspace-port25-status"), look]),
    ];
    if server_target(ws).is_none() {
        children.push(muted(&t("azworkspace-port25-needs-server")));
        out.push(card("workspace-port25", children));
        return out;
    }
    if let Some((at, _)) = saved.port25.last {
        children.push(muted(&t_args("azworkspace-health-looked", &[("ago", Arg::from(ago_of(at)))])));
    }
    if matches!(shown, Shown::Shut) {
        children.extend(help(ws, app, &saved));
    }
    out.push(card("workspace-port25", children));
    out
}

/// How long ago `at` (seconds since 1970) was.
fn ago_of(at: i64) -> String {
    ws_look::ago_seconds(azul_appkit::update::unix_now().saturating_sub(u64::try_from(at).unwrap_or(0)))
}

/// What to do when the port is shut: the provider, what it asks, the text, the buttons.
fn help(ws: &Ws, app: &RefAny, saved: &Saved) -> Vec<Dom> {
    let mut out = Vec::new();
    let entry = provider(ws);
    let providers: Vec<Choice<Act>> = unblock::TABLE.iter().map(|row| Choice::new(format!("workspace-port25-pick-{}", row.id), row.name, act(Port25Act::Provider(Some(row.id.to_string()))))).collect();
    let chosen = entry.and_then(|entry| unblock::TABLE.iter().position(|row| row.id == entry.id));
    out.push(controls(vec![choice(app, "workspace-port25-provider", "azworkspace-port25-which", &providers, chosen)]));
    let Some(entry) = entry else {
        out.push(card_bar(app, &Commands::of("workspace-port25", "").with_some(crate::ws_mail_relay::instead(ws))));
        return out;
    };
    let card = entry.card();
    out.push(plain(&ws_look::say(&card.way)));
    out.push(muted(&ws_look::say(&card.wait)));
    if !card.asks.is_empty() {
        out.push(muted(&t("azworkspace-port25-asks")));
        for ask in &card.asks {
            out.push(pieces::flex_row("gap: 8px; align-items: flex-start;", vec![grey_dot(), plain(&ws_look::say(ask))]));
        }
    }
    if !(card.way_verified && card.wait_verified && card.asks_verified && card.url_verified) {
        out.push(muted(&t("azworkspace-port25-unconfirmed")));
    }
    let support = card.url.starts_with("https://").then(|| {
        let words = t_args("azworkspace-port25-open-support", &[("provider", Arg::from(entry.name))]);
        Command::new("workspace-port25-support", words, "open_in_new", act(Port25Act::OpenSupport))
    });
    let mut send = None;
    if card.ticket_text {
        out.extend(ticket_fields(ws, app));
        match compose(ws, entry) {
            Ok(ticket) => {
                out.push(heading(&t("azworkspace-port25-ticket-title")));
                out.push(muted(&t("azworkspace-port25-ticket-english")));
                out.push(pieces::block("font-weight: bold; font-size: 13px;", pieces::text(ticket.subject.as_str())).with_id("workspace-port25-subject"));
                let text = pieces::block("flex-grow: 1; min-width: 0px;", code_block("workspace-port25-ticket", &ticket.body));
                out.push(pieces::flex_row("gap: 6px; align-items: flex-start; min-width: 0px;", vec![text, copy(app, "workspace-port25-copy", act(Port25Act::CopyTicket))]));
                send = Way::of(entry).map(|_| Command::new("workspace-port25-send", "azworkspace-port25-send-for-me", "send", act(Port25Act::OpenTicket)));
            }
            Err(words) => out.push(pieces::flex_row("gap: 8px; align-items: flex-start;", vec![dot(Level::Warn), plain(&ws_look::say(&words))]).with_id("workspace-port25-ticket-missing")),
        }
    }
    // what gets the ticket to the provider is the button: the app sends it, or the page of the provider takes it
    let list = Commands::of("workspace-port25", entry.name);
    let list = match (send, support) {
        (Some(send), support) => list.main(send).with_some(support),
        (None, Some(support)) => list.main(support),
        (None, None) => list,
    };
    out.push(card_bar(app, &list.with_some(crate::ws_mail_relay::instead(ws))));
    // at some providers the customer opens the port in the control panel; the next check then shows it as open. Elsewhere the customer writes to
    // the provider, and the row below keeps the date of that request
    if entry.way.value.by_customer() && saved.port25.filed_at.is_none() {
        out.push(muted(&t_args("azworkspace-port25-then-look", &[("provider", Arg::from(entry.name))])));
    } else {
        out.extend(filed_row(ws, app, saved));
    }
    out
}

/// The fields the ticket is made from.
fn ticket_fields(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let drafts = &ws.drafts.mail;
    vec![controls(vec![
        field(app, Field::Mail(MailField::Purpose), &drafts.purpose, "azworkspace-port25-purpose", "azworkspace-port25-purpose-placeholder", "workspace-port25-purpose", "gap: 3px; flex-grow: 1; min-width: 200px;"),
        field(app, Field::Mail(MailField::ContactName), &drafts.contact, "azworkspace-port25-contact", "azworkspace-port25-contact-placeholder", "workspace-port25-contact", "gap: 3px; flex-grow: 1; min-width: 160px;"),
        field(app, Field::Mail(MailField::Volume), &drafts.volume, "azworkspace-port25-volume", "azworkspace-port25-volume-placeholder", "workspace-port25-volume", "gap: 3px; width: 140px;"),
    ])]
}

/// "I filed it", and what the page says after it.
fn filed_row(ws: &Ws, app: &RefAny, saved: &Saved) -> Vec<Dom> {
    let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(i64::MAX);
    let mut out = Vec::new();
    match saved.port25.filed_at {
        None => out.push(controls(vec![primary(app, "azworkspace-port25-filed", "workspace-port25-filed", act(Port25Act::Filed))])),
        Some(at) => {
            let key = if saved.port25.gave_up(now) { "azworkspace-port25-gave-up" } else { "azworkspace-port25-waiting" };
            out.push(pieces::flex_row("gap: 8px; align-items: flex-start;", vec![grey_dot(), plain(&t_args(key, &[("ago", Arg::from(ago_of(at)))]))]).with_id("workspace-port25-waiting"));
            out.push(controls(vec![button(app, "azworkspace-port25-not-filed", "workspace-port25-not-filed", act(Port25Act::NotFiled))]));
        }
    }
    if let Some(sent) = saved.sent.as_ref().filter(|s| Some(s.provider.as_str()) == provider(ws).map(|e| e.id)) {
        let words = if sent.id.is_empty() {
            t_args("azworkspace-port25-sent-no-number", &[("ago", Arg::from(ago_of(sent.at)))])
        } else {
            t_args("azworkspace-port25-sent-number", &[("ago", Arg::from(ago_of(sent.at))), ("id", Arg::from(sent.id.as_str()))])
        };
        out.push(muted(&words).with_id("workspace-port25-sent"));
    }
    out
}

// ---- the sheet ----

/// The sheet that sends the ticket: the key, the preview, the press, the answer.
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> Dom {
    let ui = &ws.mail_ui.port25;
    let entry = ui.snapshot.as_ref().and_then(|(id, _)| unblock::of(id));
    let (Some(entry), Some((_, ticket))) = (entry, ui.snapshot.as_ref()) else {
        return pieces::column("gap: 10px; padding: 4px 4px 12px 4px;", vec![muted(&t("azworkspace-port25-no-ticket")), controls(vec![button(app, "azworkspace-close", "workspace-ticket-close", act(Port25Act::CloseTicket))])]);
    };
    let mut children = vec![heading(&t_args("azworkspace-port25-send-heading", &[("provider", Arg::from(entry.name))]))];
    match &ui.step {
        Step::Looking => children.push(muted(&t("azworkspace-busy-port25-key")).with_id("workspace-ticket-looking")),
        Step::Ready => match ui.key {
            KeyView::Found(source) => children.extend(preview(ws, app, entry, ticket, source)),
            KeyView::Missing | KeyView::Unknown => children.extend(key_form(ws, app, entry)),
        },
        Step::Sending => children.push(muted(&t("azworkspace-busy-port25-send")).with_id("workspace-ticket-sending")),
        Step::Sent(id) => {
            let words = if id.is_empty() { t("azworkspace-port25-send-done-no-number") } else { t_args("azworkspace-port25-send-done", &[("id", Arg::from(id.as_str()))]) };
            children.push(pieces::flex_row("gap: 8px; align-items: flex-start;", vec![dot(Level::Ok), plain(&words)]).with_id("workspace-ticket-done"));
            children.push(muted(&t("azworkspace-port25-send-done-note")));
            children.push(controls(vec![primary(app, "azworkspace-close", "workspace-ticket-close", act(Port25Act::CloseTicket))]));
        }
        Step::Failed(words) => {
            children.push(pieces::flex_row("gap: 8px; align-items: flex-start;", vec![dot(Level::Warn), plain(&ws_look::say(words))]).with_id("workspace-ticket-failed"));
            children.push(controls(vec![primary(app, "azworkspace-close", "workspace-ticket-close", act(Port25Act::CloseTicket))]));
        }
    }
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", children)
}

/// The form of the key, with where to make it and what it needs. The key stays in the key store.
fn key_form(ws: &Ws, app: &RefAny, entry: &'static Unblock) -> Vec<Dom> {
    let drafts = &ws.drafts.mail;
    let Some(way) = Way::of(entry) else { return Vec::new() };
    let mut out = vec![
        plain(&t_args("azworkspace-port25-key-intro", &[("provider", Arg::from(entry.name))])),
        muted(&t(way.key_words())),
    ];
    if let Some(api) = entry.ticket_api.value {
        out.push(muted(&t_args("azworkspace-port25-key-scope", &[("scope", Arg::from(api.scope))])).with_id("workspace-ticket-scope"));
        if api.own_key {
            out.push(muted(&t("azworkspace-port25-key-wider")));
        }
    }
    match way.key_kind() {
        KeyKind::Token => out.push(secret_field(app, Field::Mail(MailField::Token), &drafts.token, "azworkspace-port25-key-token", "azworkspace-port25-key-token-placeholder", "workspace-ticket-token", "gap: 3px; max-width: 420px;")),
        KeyKind::OvhKey => {
            out.push(field(app, Field::Mail(MailField::OvhApp), &drafts.ovh_app, "azworkspace-port25-key-ovh-app", "azworkspace-port25-key-ovh-app-placeholder", "workspace-ticket-ovh-app", "gap: 3px; max-width: 420px;"));
            out.push(secret_field(app, Field::Mail(MailField::OvhSecret), &drafts.ovh_secret, "azworkspace-port25-key-ovh-secret", "azworkspace-port25-key-ovh-secret-placeholder", "workspace-ticket-ovh-secret", "gap: 3px; max-width: 420px;"));
            out.push(secret_field(app, Field::Mail(MailField::OvhConsumer), &drafts.ovh_consumer, "azworkspace-port25-key-ovh-consumer", "azworkspace-port25-key-ovh-consumer-placeholder", "workspace-ticket-ovh-consumer", "gap: 3px; max-width: 420px;"));
            out.push(field(app, Field::Mail(MailField::OvhRegion), &drafts.ovh_region, "azworkspace-port25-key-ovh-region", "azworkspace-port25-key-ovh-region-placeholder", "workspace-ticket-ovh-region", "gap: 3px; width: 140px;"));
        }
    }
    out.push(controls(vec![
        button(app, "azworkspace-cancel", "workspace-ticket-close", act(Port25Act::CloseTicket)),
        primary(app, "azworkspace-port25-key-save", "workspace-ticket-key-save", act(Port25Act::SaveKey)),
    ]));
    out
}

/// What will be sent, and the one button that sends it.
fn preview(ws: &Ws, app: &RefAny, entry: &'static Unblock, ticket: &Ticket, source: Source) -> Vec<Dom> {
    let mut out = Vec::new();
    let Ok(shown) = port25_ticket::preview(entry, ticket) else { return out };
    out.push(plain(&t_args("azworkspace-port25-preview-intro", &[("provider", Arg::from(entry.name))])));
    out.push(code(&format!("{} {}", shown.method, shown.url)).with_id("workspace-ticket-url"));
    out.push(pieces::block("font-weight: bold; font-size: 13px;", pieces::text(shown.subject.as_str())).with_id("workspace-ticket-subject"));
    out.push(code_block("workspace-ticket-text", &shown.body));
    for note in &shown.notes {
        out.push(muted(&ws_look::say(note)));
    }
    out.push(muted(&t(match source {
        Source::Ticket => "azworkspace-port25-key-from-ticket",
        Source::Servers => "azworkspace-port25-key-from-servers",
    })).with_id("workspace-ticket-key-source"));
    out.push(muted(&t_args("azworkspace-port25-key-scope", &[("scope", Arg::from(shown.scope))])));
    if shown.own_key {
        out.push(muted(&t("azworkspace-port25-key-wider")));
    }
    let again = saved_for(ws).sent.as_ref().is_some_and(|s| s.provider == entry.id);
    if again {
        out.push(pieces::flex_row("gap: 8px; align-items: flex-start;", vec![dot(Level::Warn), plain(&t("azworkspace-port25-send-again-warning"))]).with_id("workspace-ticket-again"));
    }
    let mut row = vec![button(app, "azworkspace-cancel", "workspace-ticket-close", act(Port25Act::CloseTicket))];
    row.push(primary(app, if again { "azworkspace-port25-send-another" } else { "azworkspace-port25-send-now" }, "workspace-ticket-send", act(Port25Act::Send)));
    row.push(button(app, "azworkspace-port25-other-key", "workspace-ticket-other-key", act(Port25Act::OtherKey)));
    if source == Source::Ticket {
        row.push(button(app, "azworkspace-port25-forget-key", "workspace-ticket-forget-key", act(Port25Act::ForgetKey)));
    }
    out.push(controls(row));
    out
}

/// The name of the sheet for the state op.
pub(crate) fn sheet_name() -> &'static str {
    "port25-ticket"
}

#[cfg(test)]
#[path = "ws_port25_test.rs"]
mod ws_port25_test;
