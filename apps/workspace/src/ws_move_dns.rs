//! "Let Cloudflare look after the DNS" for a domain that is bought somewhere else (design 9.6): the
//! card on the names page of the domain, and the flow it begins. This file is the state of the move
//! and what its buttons do. The pages are in `ws_move_dns_ui`. The steps themselves are
//! `azworkspace_core::move_dns`; the world they talk to is `ws_move_fakes`.
//!
//! **What the buttons never do.**
//!
//! - The domain stays at its seller. The app never changes the name servers there; the user does,
//!   by hand, and tells the app ("I changed them"). Nothing changes for the visitors of the domain
//!   before that.
//! - The first press ("Start") makes the zone at Cloudflare. That is the only call before the
//!   lines are copied, and the page before it says so. The press that adds the old lines to the zone
//!   is on its own page that says what is added, and where.
//! - "I changed them" stays off while DNSSEC is on at the registry or while a line is not copied.
//! - The app never deletes the zone at Cloudflare and never touches the old zone. "Undo move" shows
//!   the old name servers, and the user puts them back at the seller.
//! - A look at the wait is only a look. The app asks Cloudflare to check at most once an hour.
//!
//! **The key** of the Cloudflare account is typed once. It leaves the field when "Start" is pressed,
//! goes into the key store of the device, and every later job reads it from there. It is in no
//! file of the workspace, in no log, and in no saved state. The saved state of a move (names and
//! lines of DNS, no secret) is a file per domain in the folder of the workspace.

use std::{collections::BTreeMap, fmt, path::Path};

use azul_storage::transport::Transport;
use azworkspace_core::{
    cloudflare::{Cloudflare, Endpoints},
    limits::Limits,
    move_dns::{self, CopyReport, Dnssec, FileReport, MoveSession, Mover, Review, RowState, ScanReport, Step as CoreStep, Verification, Wait, PARENT_EVERY_SECS},
    registrar::{self, Account},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use crate::{
    ws::{Services, Ws},
    ws_actions::{work, Act, Effect},
    ws_flow::Flow,
    ws_jobs::{Next, WsJob},
    ws_sign_out::Kind,
};

/// The name of the entry of the key store that holds the Cloudflare key of the moves.
pub(crate) const KEY_ENTRY: &str = "azworkspace.cloudflare.token";

/// The longest a key may be: Cloudflare's are 40 characters.
const KEY_MAX: usize = 256;

/// The most rows of the table a page draws. The rest is counted, never silently dropped.
pub(crate) const ROWS_SHOWN: usize = 40;

/// The key being typed. It prints as `***`, never as its text.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct KeyDraft(pub(crate) String);

/// What was typed is wiped when the draft is replaced or goes with its sheet.
impl Drop for KeyDraft {
    fn drop(&mut self) {
        drop(Secret::from_string(std::mem::take(&mut self.0)));
    }
}

impl fmt::Debug for KeyDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_empty() { "KeyDraft(empty)" } else { "KeyDraft(***)" })
    }
}

/// The key typed, as a secret, or why it cannot be one.
fn secret_of(text: &str) -> Result<Secret, Words> {
    let text = text.trim();
    if text.is_empty() || text.len() > KEY_MAX || text.chars().any(char::is_whitespace) {
        return Err(Words::new("azworkspace-cf-token-shape"));
    }
    Ok(Secret::new(text))
}

/// The page of the flow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Phase {
    #[default]
    Idle,
    /// What was saved is read.
    Opening,
    /// What happens, the key, and the button that makes the zone.
    Intro,
    /// The key is checked, the zone is made, the old lines are read.
    Starting,
    /// The key sees more than one account: the user picks.
    Accounts,
    /// The table, the paste box, the button that adds the lines.
    Review,
    /// What is added, and where. One button adds it.
    ConfirmCopy,
    /// The lines are being added.
    Copying,
    /// DNSSEC, the two new name servers, "I changed them".
    Servers,
    /// The app looks until the zone is active.
    Waiting,
    /// The new name servers are asked for every line.
    Verify,
    /// Cloudflare looks after the DNS.
    Done,
    /// What "Undo move" does.
    ConfirmBack,
    /// The old name servers, to put back at the seller.
    Back,
}

impl Phase {
    /// What the state op calls the page.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Phase::Idle => "idle",
            Phase::Opening => "opening",
            Phase::Intro => "intro",
            Phase::Starting => "starting",
            Phase::Accounts => "accounts",
            Phase::Review => "review",
            Phase::ConfirmCopy => "confirm-copy",
            Phase::Copying => "copying",
            Phase::Servers => "servers",
            Phase::Waiting => "waiting",
            Phase::Verify => "verify",
            Phase::Done => "done",
            Phase::ConfirmBack => "confirm-back",
            Phase::Back => "back",
        }
    }

    /// The page for a saved state that stands at `step`.
    const fn of_step(step: CoreStep) -> Phase {
        match step {
            CoreStep::Copy | CoreStep::Review => Phase::Review,
            CoreStep::NameServers => Phase::Servers,
            CoreStep::Wait => Phase::Waiting,
            CoreStep::Verify => Phase::Verify,
            CoreStep::Done => Phase::Done,
            CoreStep::GoneBack => Phase::Back,
        }
    }
}

/// What the state op calls a step of the saved state.
pub(crate) const fn step_name(step: CoreStep) -> &'static str {
    match step {
        CoreStep::Copy => "copy",
        CoreStep::Review => "review",
        CoreStep::NameServers => "name-servers",
        CoreStep::Wait => "wait",
        CoreStep::Verify => "verify",
        CoreStep::Done => "done",
        CoreStep::GoneBack => "gone-back",
    }
}

/// What Cloudflare said about the token for this move. A refusal stays until Cloudflare takes a call that the move needs, or another token
/// is saved: the reason on the page may be another one by then, and the pages still ask for a token.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TokenSaid {
    #[default]
    NothingAgainst,
    Refused,
}

impl TokenSaid {
    /// What `answer` says about the token; `None`: nothing new.
    fn of(answer: &Answer) -> Option<TokenSaid> {
        let refused = |why: &Words| matches!(why.key.as_str(), "azworkspace-move-token-denied" | "azworkspace-cf-token-inactive").then_some(TokenSaid::Refused);
        match answer {
            Answer::Opened { .. } | Answer::Kept { .. } => None,
            Answer::Accounts { .. } => Some(TokenSaid::NothingAgainst),
            Answer::Started { review, .. } => review.as_ref().err().and_then(refused).or(Some(TokenSaid::NothingAgainst)),
            // a token that is refused here was not saved: the one in the key store is the same as before
            Answer::KeyKept { result, .. } => result.is_ok().then_some(TokenSaid::NothingAgainst),
            // a table that can be read does not say that records can be added
            Answer::Pasted { review, .. } | Answer::Refreshed { review, .. } => review.as_ref().err().and_then(refused),
            Answer::Copied { result, .. } => match result {
                Ok(_) => Some(TokenSaid::NothingAgainst),
                Err(why) => refused(why),
            },
            Answer::Looked { wait, .. } => match wait {
                Wait::Trouble(why) => refused(why),
                Wait::Active | Wait::New { asked: true } => Some(TokenSaid::NothingAgainst),
                // Cloudflare was not asked in this look
                Wait::New { asked: false } | Wait::Old { .. } | Wait::Mixed { .. } | Wait::Other { .. } | Wait::CouldNotAsk(_) => None,
            },
            Answer::Verified { result, .. } => match result {
                Ok(_) => Some(TokenSaid::NothingAgainst),
                Err(why) => refused(why),
            },
            // the token opens no account or another one than the domain's, or it left the key store: only another token helps
            Answer::Failed { why, .. } => match why.key.as_str() {
                "azworkspace-move-no-account" | "azworkspace-move-zone-elsewhere" | "azworkspace-move-key-needed" => Some(TokenSaid::Refused),
                _ => refused(why),
            },
        }
    }
}

/// What the window holds about the move of one domain. It holds no secret.
#[derive(Clone, Debug, Default)]
pub(crate) struct MoveUi {
    pub(crate) domain: String,
    pub(crate) phase: Phase,
    /// The saved state: the zone, the lines found and pasted, the step.
    pub(crate) session: Option<MoveSession>,
    /// A key is in the key store.
    pub(crate) key_kept: bool,
    /// What Cloudflare said last about that key.
    pub(crate) token: TokenSaid,
    /// The accounts of the key, when it sees more than one.
    pub(crate) accounts: Vec<Account>,
    /// What the questions to the old name servers found.
    pub(crate) scan: Option<Result<ScanReport, Words>>,
    /// The table: every old line against what Cloudflare holds.
    pub(crate) review: Option<Review>,
    pub(crate) dnssec: Option<Dnssec>,
    /// What the last pasted file held.
    pub(crate) file: Option<FileReport>,
    /// What the last "add the lines" did.
    pub(crate) copied: Option<Result<CopyReport, Words>>,
    /// What the last look at the registry found.
    pub(crate) wait: Option<Wait>,
    /// When the last look was made (seconds since 1970; 0: none yet).
    pub(crate) looked_at: u64,
    pub(crate) verification: Option<Verification>,
    /// Why the last call did not work, in words.
    pub(crate) problem: Option<Words>,
    /// The moves this run knows of, by domain: the card says where each one stands.
    pub(crate) known: BTreeMap<String, CoreStep>,
}

impl MoveUi {
    /// The old name servers, as the saved state holds them.
    pub(crate) fn old_servers(&self) -> Vec<String> {
        self.session.as_ref().map(|session| session.old_name_servers.clone()).unwrap_or_default()
    }

    /// The two name servers of the zone at Cloudflare.
    pub(crate) fn new_servers(&self) -> Vec<String> {
        self.session.as_ref().map(|session| session.new_name_servers.clone()).unwrap_or_default()
    }

    /// Whether "I changed them" may be pressed, or why not.
    pub(crate) fn ready(&self) -> Outcome<()> {
        match (&self.review, &self.dnssec) {
            (Some(review), Some(dnssec)) => move_dns::ready_to_switch(review, dnssec),
            _ => Err(Words::new("azworkspace-move-not-looked")),
        }
    }

    /// How many lines are still to copy.
    pub(crate) fn to_copy(&self) -> usize {
        self.review.as_ref().map_or(0, |review| review.count(RowState::ToCopy))
    }
}

/// The buttons of the card and the flow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MoveAct {
    /// The flow opens for this domain; what was saved is read.
    Open(String),
    Close,
    /// The key is checked, the zone is made, the old lines are read.
    Start,
    /// The account of the key, by its place in the list.
    Pick(usize),
    /// The pasted file is read.
    Paste,
    /// From the table to the page that says what is added.
    AskCopy,
    /// The lines are added to the zone at Cloudflare.
    Copy,
    /// From the page that says what is added, or the page of the name servers, to the table.
    BackToReview,
    /// From the table to the page of the name servers.
    ToServers,
    /// The table and DNSSEC are read again.
    CheckAgain,
    /// "I changed them": the app starts to look.
    Switched,
    /// One look at the registry, now.
    Look,
    /// The new name servers are asked for every line, again.
    Verify,
    /// What "Undo move" does.
    AskBack,
    /// From the page that says what "Undo move" does, to the page the user came from.
    CancelBack,
    /// The old name servers are shown, and the state says "gone back".
    Back,
    /// A new key replaces the one in the key store.
    SaveKey,
    /// After "Undo move": the move begins again from the first page. The zone at Cloudflare is reused.
    Again,
}

/// The `Act` of a button.
pub(crate) fn act(act: MoveAct) -> Act {
    Act::Move(act)
}

// ---- the card ----

/// Whether the names page of `domain` offers the move: its name servers are not Cloudflare's, or a
/// move of it is known.
pub(crate) fn offered(ws: &Ws, domain: &str) -> bool {
    if ws.mover.known.contains_key(domain) {
        return true;
    }
    let Some(found) = ws.domain_view_of(domain).and_then(|view| view.discovery.as_ref()) else { return false };
    !found.name_servers.is_empty() && !found.name_servers.iter().all(|host| host.trim_end_matches('.').to_ascii_lowercase().ends_with(move_dns::CLOUDFLARE_NS_SUFFIX))
}

// ---- the work ----

/// One piece of work. Every job that sends or reads something over the network is one call chain
/// of the core crate; none of them is repeated by the app.
#[derive(Clone)]
pub(crate) enum Job {
    /// Read the key store and the saved state of the domain.
    Open { domain: String, dir: std::path::PathBuf, services: Services },
    /// Check the key (`key`, or the one in the key store), keep it, make the zone, read the old lines.
    Start { domain: String, key: Option<Secret>, account: Option<String>, dir: std::path::PathBuf, services: Services },
    /// Check a new key and keep it.
    Key { domain: String, key: Secret, services: Services },
    /// Read a pasted zone file and look at the table again.
    Paste { session: Box<MoveSession>, text: String, dir: std::path::PathBuf, services: Services },
    /// Add the lines that are still to copy.
    Copy { session: Box<MoveSession>, dir: std::path::PathBuf, services: Services },
    /// Read the table and DNSSEC again.
    Refresh { session: Box<MoveSession>, services: Services },
    /// One look at the registry (`switched`: the user just said "I changed them").
    Look { session: Box<MoveSession>, switched: bool, dir: std::path::PathBuf, services: Services },
    /// Ask the new name servers for every line.
    Verify { session: Box<MoveSession>, dir: std::path::PathBuf, services: Services },
    /// Keep the saved state.
    Keep { session: Box<MoveSession>, dir: std::path::PathBuf, services: Services },
}

impl Job {
    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match self {
            Job::Keep { .. } => Kind::Writes,
            Job::Open { .. } | Job::Refresh { .. } | Job::Look { .. } | Job::Verify { .. } => Kind::Looks,
            Job::Start { .. } | Job::Key { .. } | Job::Paste { .. } | Job::Copy { .. } => Kind::Changes,
        }
    }
}

/// What a job found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Opened { domain: String, key: Result<bool, Words>, session: Result<Option<Box<MoveSession>>, Words> },
    Accounts { domain: String, list: Vec<Account> },
    Started { domain: String, session: Box<MoveSession>, scan: Result<ScanReport, Words>, review: Result<Review, Words>, dnssec: Dnssec, saved: Outcome<()> },
    KeyKept { domain: String, result: Outcome<()> },
    Pasted { session: Box<MoveSession>, file: FileReport, review: Result<Review, Words>, saved: Outcome<()> },
    Copied { session: Box<MoveSession>, result: Result<CopyReport, Words>, review: Result<Review, Words>, saved: Outcome<()> },
    Refreshed { domain: String, review: Result<Review, Words>, dnssec: Dnssec },
    Looked { session: Box<MoveSession>, wait: Wait, saved: Outcome<()> },
    Verified { session: Box<MoveSession>, result: Result<Verification, Words>, saved: Outcome<()> },
    Kept { domain: String, saved: Outcome<()> },
    /// The job could not begin: `why`, and the page to show again (`None`: the one that is shown).
    Failed { domain: String, why: Words, phase: Option<Phase> },
}

impl Answer {
    /// The domain that was asked about.
    fn domain(&self) -> &str {
        match self {
            Answer::Opened { domain, .. }
            | Answer::Accounts { domain, .. }
            | Answer::Started { domain, .. }
            | Answer::KeyKept { domain, .. }
            | Answer::Refreshed { domain, .. }
            | Answer::Kept { domain, .. }
            | Answer::Failed { domain, .. } => domain,
            Answer::Pasted { session, .. } | Answer::Copied { session, .. } | Answer::Looked { session, .. } | Answer::Verified { session, .. } => &session.domain,
        }
    }
}

fn key_words() -> Words {
    Words::new("azworkspace-move-key-keyring")
}

/// The key of the key store, when there is one.
fn load_key(services: &Services) -> Outcome<Option<Secret>> {
    services.keyring.get(KEY_ENTRY).map(|read| read.filter(|text| !text.is_empty()).map(Secret::from_string)).map_err(|_| key_words())
}

fn keep_key(services: &Services, key: &Secret) -> Outcome<()> {
    services.keyring.set(KEY_ENTRY, key.expose()).map_err(|_| key_words())
}

/// The client of Cloudflare over the web of the world (the account of the sample run, or the web of
/// the window).
fn client<'a>(services: &'a Services, key: Secret, limits: &Limits) -> Cloudflare<'a> {
    let http: &'a dyn Transport = services.mover.http.as_deref().unwrap_or(services.http.as_ref());
    Cloudflare::new(http, key, Endpoints::production(), limits.clone())
}

/// The key of the key store, or a key that opens nothing (the calls that read no more than a name
/// need a client, and the calls that go to Cloudflare then say that the key is wrong).
fn key_or_none(services: &Services) -> Secret {
    load_key(services).ok().flatten().unwrap_or_else(|| Secret::new(""))
}

/// A refused token says what the move needs: more than the DNS page of a domain does.
pub(crate) fn move_words(why: Words) -> Words {
    if why.key == "azworkspace-cf-token-denied" {
        Words::new("azworkspace-move-token-denied").arg("code", why.get("code").unwrap_or("0"))
    } else {
        why
    }
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: Job, limits: &Limits) -> Answer {
    match job {
        Job::Open { domain, dir, services } => {
            let key = load_key(&services).map(|key| key.is_some());
            let session = services.mover.sessions.load(&dir, &domain).map(|found| found.map(Box::new));
            Answer::Opened { domain, key, session }
        }
        Job::Start { domain, key, account, dir, services } => start_job(domain, key, account, &dir, &services, limits),
        Job::Key { domain, key, services } => {
            let cf = client(&services, key.clone(), limits);
            let result = cf.verify_token().map(|_| ()).and_then(|()| keep_key(&services, &key)).map_err(move_words);
            Answer::KeyKept { domain, result }
        }
        Job::Paste { session, text, dir, services } => {
            let mut session = *session;
            let cf = client(&services, key_or_none(&services), limits);
            let mover = Mover::new(&cf, services.mover.net.as_ref(), services.mover.pace.as_ref());
            let file = mover.add_file(&mut session, &text);
            let review = mover.review(&session).map_err(move_words);
            let saved = services.mover.sessions.save(&dir, &session);
            Answer::Pasted { session: Box::new(session), file, review, saved }
        }
        Job::Copy { session, dir, services } => {
            let mut session = *session;
            let cf = client(&services, key_or_none(&services), limits);
            let mover = Mover::new(&cf, services.mover.net.as_ref(), services.mover.pace.as_ref());
            let result = mover.copy(&mut session).map_err(move_words);
            let review = mover.review(&session).map_err(move_words);
            let saved = services.mover.sessions.save(&dir, &session);
            Answer::Copied { session: Box::new(session), result, review, saved }
        }
        Job::Refresh { session, services } => {
            let cf = client(&services, key_or_none(&services), limits);
            let mover = Mover::new(&cf, services.mover.net.as_ref(), services.mover.pace.as_ref());
            Answer::Refreshed { domain: session.domain.clone(), review: mover.review(&session).map_err(move_words), dnssec: mover.dnssec(&session) }
        }
        Job::Look { session, switched, dir, services } => {
            let mut session = *session;
            let cf = client(&services, key_or_none(&services), limits);
            let mover = Mover::new(&cf, services.mover.net.as_ref(), services.mover.pace.as_ref());
            if switched {
                mover.mark_switched(&mut session);
            }
            let wait = match mover.wait_once(&mut session) {
                Wait::Trouble(why) => Wait::Trouble(move_words(why)),
                other => other,
            };
            let saved = services.mover.sessions.save(&dir, &session);
            Answer::Looked { session: Box::new(session), wait, saved }
        }
        Job::Verify { session, dir, services } => {
            let mut session = *session;
            let cf = client(&services, key_or_none(&services), limits);
            let mover = Mover::new(&cf, services.mover.net.as_ref(), services.mover.pace.as_ref());
            let result = mover.verify(&mut session).map_err(move_words);
            let saved = services.mover.sessions.save(&dir, &session);
            Answer::Verified { session: Box::new(session), result, saved }
        }
        Job::Keep { session, dir, services } => Answer::Kept { domain: session.domain.clone(), saved: services.mover.sessions.save(&dir, &session) },
    }
}

/// "Start": the key is checked and kept, the account is found, the zone is made, the old lines are
/// read, and the state is saved.
fn start_job(domain: String, key: Option<Secret>, account: Option<String>, dir: &Path, services: &Services, limits: &Limits) -> Answer {
    let fail = |why: Words| Answer::Failed { domain: domain.clone(), why: move_words(why), phase: Some(Phase::Intro) };
    let typed = key.is_some();
    let key = match key {
        Some(key) => key,
        None => match load_key(services).and_then(|found| found.ok_or_else(|| Words::new("azworkspace-move-key-needed"))) {
            Ok(key) => key,
            Err(why) => return fail(why),
        },
    };
    let cf = client(services, key.clone(), limits);
    if let Err(why) = cf.verify_token() {
        return fail(why);
    }
    let accounts = match registrar::accounts(&cf) {
        Ok(list) => list,
        Err(why) => return fail(why),
    };
    if typed {
        if let Err(why) = keep_key(services, &key) {
            return fail(why);
        }
    }
    let account = match account {
        Some(id) => id,
        None => match accounts.as_slice() {
            [] => return fail(Words::new("azworkspace-move-no-account")),
            [one] => one.id.clone(),
            _ => return Answer::Accounts { domain, list: accounts },
        },
    };
    let mover = Mover::new(&cf, services.mover.net.as_ref(), services.mover.pace.as_ref());
    let mut session = match mover.start(&domain, &account) {
        Ok(session) => session,
        Err(why) => return fail(why),
    };
    let scan = mover.scan(&mut session);
    let review = mover.review(&session).map_err(move_words);
    let dnssec = mover.dnssec(&session);
    let saved = services.mover.sessions.save(dir, &session);
    Answer::Started { domain, session: Box::new(session), scan, review, dnssec, saved }
}

fn now() -> u64 {
    azul_appkit::update::unix_now()
}

/// The state holds `session` from now on, and the card knows where the move stands.
fn keep(ws: &mut Ws, session: MoveSession) {
    ws.mover.known.insert(session.domain.clone(), session.step);
    ws.mover.session = Some(session);
}

/// A word about the state that could not be saved, when that is so.
fn note_saved(ws: &mut Ws, saved: Outcome<()>) {
    if let Err(why) = saved {
        ws.mover.problem = Some(why);
    }
}

/// What did not go well while the person was elsewhere (the sheet is closed, or shows another domain).
fn note_apart(ws: &mut Ws, went: Outcome<()>) {
    if let Err(why) = went {
        ws.tell_apart(why);
    }
}

fn job_of(ws: &Ws, build: impl FnOnce(Box<MoveSession>, Services, std::path::PathBuf) -> Job) -> Option<WsJob> {
    let session = ws.mover.session.clone()?;
    Some(WsJob::Move(Box::new(build(Box::new(session), ws.services.clone(), ws.dir.clone()))))
}

/// The answers of the jobs, put into the state. What did not go well is told in the window while another page is shown.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let before = ws.mover.problem.clone();
    let next = put_in(ws, answer);
    let is_open = ws.flows.shown() == Some(Flow::MoveDns);
    if let Some(why) = ws.mover.problem.clone().filter(|why| !is_open && before.as_ref() != Some(why)) {
        note_apart(ws, Err(why));
    }
    next
}

fn put_in(ws: &mut Ws, answer: Answer) -> Next {
    let mut next = Next::default();
    if let Some(said) = TokenSaid::of(&answer).filter(|_| answer.domain() == ws.mover.domain) {
        ws.mover.token = said;
    }
    match answer {
        Answer::Opened { domain, key, session } => {
            if ws.mover.domain != domain || ws.mover.phase != Phase::Opening {
                return next;
            }
            match key {
                Ok(kept) => ws.mover.key_kept = kept,
                Err(why) => {
                    ws.mover.key_kept = false;
                    ws.mover.problem = Some(why);
                }
            }
            match session {
                Ok(Some(session)) => {
                    let phase = Phase::of_step(session.step);
                    keep(ws, *session);
                    ws.mover.phase = phase;
                    match phase {
                        // the table and DNSSEC are read from Cloudflare again: the saved state holds
                        // only what the app found, not what is at Cloudflare now
                        Phase::Review | Phase::Servers | Phase::Waiting | Phase::Verify => {
                            next.jobs.extend(job_of(ws, |session, services, _| Job::Refresh { session, services }));
                        }
                        _ => {}
                    }
                }
                Ok(None) => ws.mover.phase = Phase::Intro,
                Err(why) => {
                    ws.mover.problem = Some(why);
                    ws.mover.phase = Phase::Intro;
                }
            }
        }
        Answer::Accounts { domain, list } => {
            if ws.mover.domain != domain || ws.mover.phase != Phase::Starting {
                return next;
            }
            ws.mover.key_kept = true;
            ws.mover.accounts = list;
            ws.mover.phase = Phase::Accounts;
        }
        Answer::Started { domain, session, scan, review, dnssec, saved } => {
            if ws.mover.domain != domain || ws.mover.phase != Phase::Starting {
                note_apart(ws, review.map(|_| ()).and(saved));
                return next;
            }
            ws.mover.key_kept = true;
            keep(ws, *session);
            ws.mover.scan = Some(scan);
            match review {
                Ok(review) => ws.mover.review = Some(review),
                Err(why) => ws.mover.problem = Some(why),
            }
            ws.mover.dnssec = Some(dnssec);
            ws.mover.phase = Phase::Review;
            note_saved(ws, saved);
        }
        Answer::KeyKept { domain, result } => {
            if ws.mover.domain != domain {
                note_apart(ws, result);
                return next;
            }
            match result {
                Ok(()) => {
                    if matches!(ws.mover.wait, Some(Wait::Trouble(_))) {
                        // that was with the old token: the next look says how it goes
                        ws.mover.wait = None;
                    }
                    ws.mover.key_kept = true;
                    ws.mover.problem = None;
                }
                Err(why) => ws.mover.problem = Some(why),
            }
        }
        Answer::Pasted { session, file, review, saved } => {
            if ws.mover.domain != session.domain || ws.mover.phase != Phase::Review {
                note_apart(ws, review.map(|_| ()).and(saved));
                return next;
            }
            keep(ws, *session);
            ws.mover.file = Some(file);
            match review {
                Ok(review) => {
                    ws.mover.review = Some(review);
                    ws.mover.problem = None;
                }
                Err(why) => ws.mover.problem = Some(why),
            }
            note_saved(ws, saved);
        }
        Answer::Copied { session, result, review, saved } => {
            if ws.mover.domain != session.domain || ws.mover.phase != Phase::Copying {
                note_apart(ws, result.map(|_| ()).and(saved));
                return next;
            }
            keep(ws, *session);
            ws.mover.phase = Phase::Review;
            ws.mover.problem = result.as_ref().err().cloned();
            ws.mover.copied = Some(result);
            if let Ok(review) = review {
                ws.mover.review = Some(review);
            }
            note_saved(ws, saved);
        }
        Answer::Refreshed { domain, review, dnssec } => {
            if ws.mover.domain != domain {
                return next;
            }
            match review {
                Ok(review) => ws.mover.review = Some(review),
                Err(why) => ws.mover.problem = Some(why),
            }
            ws.mover.dnssec = Some(dnssec);
        }
        Answer::Looked { session, wait, saved } => {
            if ws.mover.domain != session.domain || !matches!(ws.mover.phase, Phase::Waiting) {
                note_apart(ws, saved);
                return next;
            }
            let verify = session.step == CoreStep::Verify;
            keep(ws, *session);
            ws.mover.wait = Some(wait);
            ws.mover.looked_at = now();
            note_saved(ws, saved);
            if verify {
                // the zone is active: asking the new servers changes nothing, so it follows by itself
                ws.mover.phase = Phase::Verify;
                next.jobs.extend(job_of(ws, |session, services, dir| Job::Verify { session, dir, services }));
            }
        }
        Answer::Verified { session, result, saved } => {
            if ws.mover.domain != session.domain || ws.mover.phase != Phase::Verify {
                note_apart(ws, result.map(|_| ()).and(saved));
                return next;
            }
            let done = session.step == CoreStep::Done;
            keep(ws, *session);
            match result {
                Ok(verification) => {
                    ws.mover.verification = Some(verification);
                    ws.mover.problem = None;
                    if done {
                        ws.mover.phase = Phase::Done;
                        let domain = ws.mover.domain.clone();
                        ws.log(now(), Words::new("azworkspace-move-log-done").arg("domain", &domain));
                    }
                }
                Err(why) => ws.mover.problem = Some(why),
            }
            note_saved(ws, saved);
        }
        Answer::Kept { domain, saved } => {
            if ws.mover.domain == domain {
                note_saved(ws, saved);
            } else {
                note_apart(ws, saved);
            }
        }
        Answer::Failed { domain, why, phase } => {
            if ws.mover.domain != domain {
                note_apart(ws, Err(why));
                return next;
            }
            ws.mover.problem = Some(why);
            if let Some(phase) = phase {
                ws.mover.phase = phase;
            }
        }
    }
    next
}

// ---- the buttons ----

/// `act` on the state.
pub(crate) fn reduce(ws: &mut Ws, act: MoveAct, out: &mut Vec<Effect>) {
    match act {
        MoveAct::Open(domain) => open(ws, &domain, out),
        MoveAct::Close => {
            leave(ws);
            ws.flows.end(Flow::MoveDns);
        }
        MoveAct::Start => start(ws, None, out),
        MoveAct::Pick(index) => {
            if ws.mover.phase == Phase::Accounts {
                let account = ws.mover.accounts.get(index).map(|account| account.id.clone());
                if account.is_some() {
                    ws.mover.phase = Phase::Intro;
                    start(ws, account, out);
                }
            }
        }
        MoveAct::Paste => paste(ws, out),
        MoveAct::AskCopy => {
            if ws.mover.phase == Phase::Review && ws.running == 0 && ws.mover.to_copy() > 0 {
                ws.mover.problem = None;
                ws.mover.phase = Phase::ConfirmCopy;
            }
        }
        MoveAct::Copy => copy(ws, out),
        MoveAct::BackToReview => {
            if matches!(ws.mover.phase, Phase::ConfirmCopy | Phase::Servers) && ws.mover.session.as_ref().is_some_and(|session| session.switched_at.is_none()) {
                ws.mover.problem = None;
                ws.mover.phase = Phase::Review;
                if let Some(session) = ws.mover.session.as_mut() {
                    session.step = CoreStep::Review;
                    let (domain, step) = (session.domain.clone(), session.step);
                    ws.mover.known.insert(domain, step);
                }
            }
        }
        MoveAct::ToServers => to_servers(ws, out),
        MoveAct::CheckAgain => {
            if matches!(ws.mover.phase, Phase::Review | Phase::Servers) && ws.running == 0 {
                if let Some(job) = job_of(ws, |session, services, _| Job::Refresh { session, services }) {
                    // what was said is of the look before
                    ws.mover.problem = None;
                    work(ws, "azworkspace-move-busy-check", job, out);
                }
            }
        }
        MoveAct::Switched => switched(ws, out),
        MoveAct::Look => look(ws, out),
        MoveAct::Verify => {
            if ws.mover.phase == Phase::Verify && ws.running == 0 {
                if let Some(job) = job_of(ws, |session, services, dir| Job::Verify { session, dir, services }) {
                    ws.mover.problem = None;
                    work(ws, "azworkspace-move-busy-verify", job, out);
                }
            }
        }
        MoveAct::AskBack => {
            let begun = ws.mover.session.as_ref().is_some_and(|session| session.switched_at.is_some() || session.step == CoreStep::NameServers);
            if begun && matches!(ws.mover.phase, Phase::Servers | Phase::Waiting | Phase::Verify | Phase::Done) {
                ws.mover.phase = Phase::ConfirmBack;
            }
        }
        MoveAct::CancelBack => {
            if ws.mover.phase == Phase::ConfirmBack {
                if let Some(session) = &ws.mover.session {
                    ws.mover.phase = Phase::of_step(session.step);
                }
            }
        }
        MoveAct::Back => go_back(ws, out),
        MoveAct::SaveKey => save_key(ws, out),
        MoveAct::Again => {
            if ws.mover.phase == Phase::Back && ws.running == 0 {
                if let Some(session) = ws.mover.session.take() {
                    ws.mover.known.remove(&session.domain);
                }
                ws.mover = MoveUi { domain: ws.mover.domain.clone(), phase: Phase::Intro, key_kept: ws.mover.key_kept, token: ws.mover.token, known: std::mem::take(&mut ws.mover.known), ..MoveUi::default() };
            }
        }
    }
}

/// What was typed goes with the flow. Where the move stands is saved, and the domain says so.
pub(crate) fn leave(ws: &mut Ws) {
    ws.drafts.move_key = KeyDraft::default();
    ws.drafts.move_file.clear();
}

/// The flow opens for `domain` and what was saved is read.
fn open(ws: &mut Ws, domain: &str, out: &mut Vec<Effect>) {
    if ws.mover.domain == domain && ws.mover.phase != Phase::Idle {
        // this move is open already (or its work runs): its page is shown, nothing is read again
        ws.flows.open(Flow::MoveDns);
        return;
    }
    if ws.workspace.domain(domain).is_none() {
        ws.notice = Some(Words::new("azworkspace-move-no-domain"));
        return;
    }
    let known = std::mem::take(&mut ws.mover.known);
    ws.mover = MoveUi { domain: domain.to_string(), phase: Phase::Opening, known, ..MoveUi::default() };
    ws.flows.open(Flow::MoveDns);
    let job = WsJob::Move(Box::new(Job::Open { domain: domain.to_string(), dir: ws.dir.clone(), services: ws.services.clone() }));
    work(ws, "azworkspace-move-busy-open", job, out);
}

/// "Start" (or the pick of an account): the key leaves the field, and the work begins.
fn start(ws: &mut Ws, account: Option<String>, out: &mut Vec<Effect>) {
    if ws.mover.phase != Phase::Intro || ws.running > 0 {
        return;
    }
    let typed = !ws.drafts.move_key.0.trim().is_empty();
    let key = if typed {
        match secret_of(&ws.drafts.move_key.0) {
            Ok(key) => Some(key),
            Err(why) => {
                ws.mover.problem = Some(why);
                return;
            }
        }
    } else if ws.mover.key_kept {
        None
    } else {
        ws.mover.problem = Some(Words::new("azworkspace-move-key-needed"));
        return;
    };
    ws.drafts.move_key.0.clear();
    ws.mover.problem = None;
    // the page changes before the job goes: a second press finds the work running and does nothing
    ws.mover.phase = Phase::Starting;
    let job = WsJob::Move(Box::new(Job::Start { domain: ws.mover.domain.clone(), key, account, dir: ws.dir.clone(), services: ws.services.clone() }));
    work(ws, "azworkspace-move-busy-start", job, out);
}

/// The pasted file is read and the table is made again.
fn paste(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.mover.phase != Phase::Review || ws.running > 0 {
        return;
    }
    let text = ws.drafts.move_file.clone();
    if text.trim().is_empty() {
        ws.mover.problem = Some(Words::new("azworkspace-move-paste-empty"));
        return;
    }
    ws.mover.problem = None;
    if let Some(job) = job_of(ws, |session, services, dir| Job::Paste { session, text, dir, services }) {
        work(ws, "azworkspace-move-busy-paste", job, out);
    }
}

/// The one press that adds the lines to the zone at Cloudflare.
fn copy(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.mover.phase != Phase::ConfirmCopy || ws.running > 0 {
        return;
    }
    // the page changes before the job goes: a second press finds the work running and does nothing
    ws.mover.phase = Phase::Copying;
    ws.mover.problem = None;
    if let Some(job) = job_of(ws, |session, services, dir| Job::Copy { session, dir, services }) {
        work(ws, "azworkspace-move-busy-copy", job, out);
    }
}

/// From the table to the name servers: only when DNSSEC is off and nothing is left to copy.
fn to_servers(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.mover.phase != Phase::Review || ws.running > 0 {
        return;
    }
    if let Err(why) = ws.mover.ready() {
        ws.mover.problem = Some(why);
        return;
    }
    ws.mover.problem = None;
    ws.mover.phase = Phase::Servers;
    if let Some(session) = ws.mover.session.as_mut() {
        session.step = CoreStep::NameServers;
    }
    if let Some(session) = ws.mover.session.clone() {
        ws.mover.known.insert(session.domain.clone(), session.step);
    }
    if let Some(job) = job_of(ws, |session, services, dir| Job::Keep { session, dir, services }) {
        work(ws, "azworkspace-move-busy-save", job, out);
    }
}

/// "I changed them": from now on the app looks at the registry.
fn switched(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.mover.phase != Phase::Servers || ws.running > 0 {
        return;
    }
    if let Err(why) = ws.mover.ready() {
        ws.mover.problem = Some(why);
        return;
    }
    ws.mover.problem = None;
    ws.mover.wait = None;
    // the page changes before the job goes: a second press finds the wait running and does nothing
    ws.mover.phase = Phase::Waiting;
    ws.mover.looked_at = now();
    if let Some(job) = job_of(ws, |session, services, dir| Job::Look { session, switched: true, dir, services }) {
        work(ws, "azworkspace-move-busy-look", job, out);
    }
}

/// One look at the registry (the button, or the timer).
fn look(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.mover.phase != Phase::Waiting || ws.running > 0 {
        return;
    }
    ws.mover.looked_at = now();
    if let Some(job) = job_of(ws, |session, services, dir| Job::Look { session, switched: false, dir, services }) {
        work(ws, "azworkspace-move-busy-look", job, out);
    }
}

/// "Undo move": the old name servers are shown. The domain stays at Cloudflare.
fn go_back(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.mover.phase != Phase::ConfirmBack || ws.running > 0 {
        return;
    }
    let Some(session) = ws.mover.session.as_mut() else { return };
    let _old = move_dns::go_back(session);
    let (domain, step) = (session.domain.clone(), session.step);
    ws.mover.known.insert(domain, step);
    ws.mover.phase = Phase::Back;
    if let Some(job) = job_of(ws, |session, services, dir| Job::Keep { session, dir, services }) {
        work(ws, "azworkspace-move-busy-save", job, out);
    }
}

/// A new key replaces the one in the key store.
fn save_key(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.running > 0 || matches!(ws.mover.phase, Phase::Idle | Phase::Opening | Phase::Intro | Phase::Starting) {
        return;
    }
    let key = match secret_of(&ws.drafts.move_key.0) {
        Ok(key) => key,
        Err(why) => {
            ws.mover.problem = Some(why);
            return;
        }
    };
    ws.drafts.move_key.0.clear();
    ws.mover.problem = None;
    let job = WsJob::Move(Box::new(Job::Key { domain: ws.mover.domain.clone(), key, services: ws.services.clone() }));
    work(ws, "azworkspace-move-busy-key", job, out);
}

// ---- the timer ----

/// The wait asks for a look every half minute while the app is open. A sample run never does it by
/// itself.
pub(crate) fn due(ws: &Ws, now: u64) -> Option<MoveAct> {
    if ws.services.sample_dns.is_some() || ws.running > 0 || ws.mover.phase != Phase::Waiting {
        return None;
    }
    (now.saturating_sub(ws.mover.looked_at) >= PARENT_EVERY_SECS).then_some(MoveAct::Look)
}

#[cfg(test)]
#[path = "ws_move_dns_test.rs"]
mod ws_move_dns_test;
