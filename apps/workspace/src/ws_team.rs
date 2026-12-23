//! A workspace that several people have, in the window: what the pages know of it, what the buttons do, and how the answers of the work
//! ([`crate::ws_team_work`]) come into the workspace of this computer.
//!
//! The person at this computer changes the workspace as before. What is shared of it goes into the signed list with the next look, and what the others
//! changed comes out of it. A change that he may not make is taken back here, too. The keys of the space are in the keyring, so nothing is looked at
//! before the person proved the key of the account in this run.

use std::path::PathBuf;

use azlin_space_kit::Service;
use azul_crypto::rng::{OsRng, Rng as _};
use azworkspace_core::{
    admin_model::{Id, Role},
    secret_stores::Zeroizing,
    team::{self, Change, Team},
    team_file::{Place, TeamFile},
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::Effect,
    ws_jobs::{Next, WsJob},
    ws_login::Step,
    ws_team_work::{Answer, Arrival, Call, Computer, Job, OpenCode},
};

/// How long the timer waits before it looks at the list again, and after a change of the person here.
const LOOK_EVERY_SECS: u64 = 60;
const AFTER_CHANGE_SECS: u64 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TeamSheet {
    /// Where the workspace is shared.
    Share,
    /// The code of somebody else's workspace, and where it is.
    Join,
    /// A code that was made, shown once.
    Code,
}

pub(crate) fn name(sheet: &TeamSheet) -> &'static str {
    match sheet {
        TeamSheet::Share => "team-share",
        TeamSheet::Join => "team-join",
        TeamSheet::Code => "team-code",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TeamAct {
    OpenShare,
    OpenJoin,
    /// A drive of AzDrive's list, or with `None` the folder that is typed.
    PickDrive(Option<String>),
    Share,
    Join,
    Look,
    /// Makes a code for the person with this address.
    Invite(String),
    CopyCode,
    /// Takes the code with this id back.
    Withdraw(String),
    /// Whoever used the code is the person: the address and the id of the member.
    LetIn { address: String, member: String },
    AddComputer,
    RemoveComputer(String),
}

/// What the window knows of the shared workspace.
#[derive(Default)]
pub(crate) struct TeamUi {
    /// `None` for a workspace of one person.
    pub(crate) file: Option<TeamFile>,
    /// The connection of the last look.
    service: Option<Service>,
    pub(crate) busy: bool,
    asked_at: u64,
    /// The person here changed something since the last look began.
    pub(crate) changed: bool,
    pub(crate) waits: bool,
    pub(crate) arrivals: Vec<Arrival>,
    pub(crate) codes: Vec<OpenCode>,
    pub(crate) computers: Vec<Computer>,
    /// The code of the open sheet, and the address it is for (empty: another computer of the person here).
    pub(crate) code: Option<(String, Zeroizing<String>)>,
    pub(crate) problem: Option<Words>,
    /// AzDrive's drives that can hold a workspace, and the one that is picked.
    pub(crate) drives: Vec<(String, String)>,
    pub(crate) drive: Option<String>,
}

impl Ws {
    /// Whether the person here joined and nobody let him in yet.
    pub(crate) fn waits_for_the_team(&self) -> bool {
        self.team.file.as_ref().is_some_and(|file| file.state.read == 0)
    }
}

/// AzDrive's list of drives on this computer.
pub(crate) fn drives_file() -> Option<PathBuf> {
    let config = azul::file::FilePath::get_config_dir().into_option().map(|path| PathBuf::from(path.inner.as_str()));
    azul_storage::config::drives_file(std::env::var(azul_storage::config::DRIVES_VAR).ok().as_deref(), config)
}

/// The place that the open sheet says.
fn place_of(ws: &Ws) -> Result<Place, Words> {
    if let Some(drive) = &ws.team.drive {
        return Ok(Place::Drive(drive.clone()));
    }
    let folder = ws.drafts.team_folder.trim();
    if std::path::Path::new(folder).is_dir() {
        Ok(Place::Folder(folder.to_string()))
    } else {
        Err(Words::new("azworkspace-team-no-folder").arg("path", folder))
    }
}

/// Everything that this computer says otherwise than the list, as far as it was read.
fn changes(ws: &Ws) -> Vec<Change> {
    match &ws.team.file {
        Some(file) if file.me().is_some() => file.state.changes(&ws.workspace),
        _ => Vec::new(),
    }
}

fn start(ws: &mut Ws, call: Call, place: Place, send: Vec<Change>, out: &mut Vec<Effect>) {
    if ws.team.busy {
        return;
    }
    let begins = matches!(call, Call::Share { .. } | Call::Join { .. });
    let job = Job {
        call,
        place,
        file: ws.team.file.clone().filter(|_| !begins),
        send,
        service: ws.team.service.clone().filter(|_| !begins),
        keyring: ws.services.keyring.clone(),
        dir: ws.dir.clone(),
        drives: drives_file(),
        now: azul_appkit::update::unix_now(),
    };
    (ws.team.busy, ws.team.changed, ws.team.asked_at) = (true, false, job.now);
    out.push(Effect::Job(Box::new(WsJob::Team(Box::new(job)))));
}

/// A look at the list of this workspace, with something to do in it.
fn look(ws: &mut Ws, call: Call, out: &mut Vec<Effect>) {
    if let Some(place) = ws.team.file.as_ref().map(|file| file.place.clone()) {
        let send = changes(ws);
        start(ws, call, place, send, out);
    }
}

fn open_sheet(ws: &mut Ws, sheet: TeamSheet) {
    ws.team.problem = None;
    ws.team.drive = None;
    ws.team.drives = crate::ws_team_work::drives(drives_file().as_deref());
    ws.drafts.team_code.clear();
    ws.sheet = Sheet::Team(sheet);
}

/// What the buttons do.
pub(crate) fn reduce(ws: &mut Ws, act: TeamAct, out: &mut Vec<Effect>) {
    match act {
        TeamAct::OpenShare if ws.team.file.is_none() => open_sheet(ws, TeamSheet::Share),
        TeamAct::OpenJoin if ws.team.file.is_none() => open_sheet(ws, TeamSheet::Join),
        TeamAct::OpenShare | TeamAct::OpenJoin => {}
        TeamAct::PickDrive(drive) => ws.team.drive = drive,
        TeamAct::Share => share(ws, out),
        TeamAct::Join => join(ws, out),
        TeamAct::Look => look(ws, Call::Look, out),
        TeamAct::Invite(address) => look(ws, Call::Invite { address }, out),
        TeamAct::CopyCode => out.extend(ws.team.code.as_ref().map(|(_, code)| Effect::Copy(code.to_string()))),
        TeamAct::Withdraw(id) => look(ws, Call::Withdraw { id }, out),
        TeamAct::LetIn { address, member } => {
            let is_there = ws.team.arrivals.iter().any(|one| one.address == address && one.member == member);
            if let Some(person) = ws.workspace.people.iter_mut().find(|person| is_there && person.member.is_none() && person.address() == address) {
                person.member = Some(member);
                ws.team.arrivals.retain(|one| one.address != address);
                out.push(Effect::Save);
                look(ws, Call::Look, out);
            }
        }
        TeamAct::AddComputer => look(ws, Call::AddComputer, out),
        TeamAct::RemoveComputer(device) => look(ws, Call::RemoveComputer { device }, out),
    }
}

/// The workspace of one person becomes one that others can be let into.
fn share(ws: &mut Ws, out: &mut Vec<Effect>) {
    let account = ws.login.signed_in_id().unwrap_or_default().to_string();
    // He is in the list first: it says who may say the rest.
    let me = ws.workspace.people.iter().find(|person| person.account.as_deref() == Some(account.as_str()) && person.role == Role::Owner).map(azworkspace_core::admin_model::Person::address);
    let Some(name) = me else {
        ws.team.problem = Some(Words::new("azworkspace-team-yourself-first"));
        return;
    };
    match place_of(ws) {
        Ok(place) => {
            ws.team.problem = None;
            own_numbers(ws);
            let send = Team::default().changes(&ws.workspace);
            start(ws, Call::Share { name, account }, place, send, out);
        }
        Err(words) => ws.team.problem = Some(words),
    }
}

/// Somebody else's workspace becomes the one of this computer. Only one with nothing in it is given up for it.
fn join(ws: &mut Ws, out: &mut Vec<Effect>) {
    if !ws.workspace.is_empty() {
        ws.team.problem = Some(Words::new("azworkspace-team-not-empty"));
        return;
    }
    match place_of(ws) {
        Ok(place) => {
            ws.team.problem = None;
            let code = Zeroizing::new(ws.drafts.team_code.trim().to_string());
            start(ws, Call::Join { code }, place, Vec::new(), out);
        }
        Err(words) => ws.team.problem = Some(words),
    }
}

/// The things that are made on this computer get numbers of their own.
fn own_numbers(ws: &mut Ws) {
    let mut bytes = [0u8; 4];
    if OsRng.fill(&mut bytes).is_ok() {
        team::own_numbers(&mut ws.workspace, u32::from_le_bytes(bytes));
    }
}

/// Puts the answer into the window and the workspace.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    ws.team.busy = false;
    let found = match answer.result {
        Ok(found) => *found,
        Err(words) => {
            ws.team.problem = Some(words);
            // The next look opens the space anew.
            ws.team.service = None;
            return Next::nothing();
        }
    };
    let before = ws.team.file.as_ref().filter(|_| !answer.begins).map(|file| file.state.clone()).unwrap_or_default();
    let had = ws.team.file.replace(found.file);
    ws.team.service = Some(found.service);
    (ws.team.waits, ws.team.arrivals, ws.team.codes, ws.team.computers, ws.team.problem) = (found.waits, found.arrivals, found.codes, found.computers, found.problem);
    let Some(file) = ws.team.file.clone() else { return Next::nothing() };
    let mut asks: Vec<Id> = Vec::new();
    if file.me().is_some() {
        if had.is_none() && !file.state.members().is_empty() && ws.workspace.is_empty() {
            own_numbers(ws);
        }
        let merged = before.merge(&file.state, &mut ws.workspace);
        asks = merged.asks;
        if !found.undone.is_empty() {
            let keys: Vec<team::Key> = found.undone.iter().map(|(key, _)| key.clone()).collect();
            file.state.undo(&keys, &mut ws.workspace);
            ws.notice = found.undone.first().map(|(_, why)| why.clone());
        }
        // The signed list says who the owner is. The mark of a workspace that somebody made for himself goes.
        if file.state.members().iter().any(|(_, role, _)| *role == Role::Owner) {
            ws.workspace.maker = None;
        }
        say_my_account(ws, &file);
        let names: Vec<String> = ws.workspace.domains.iter().map(|domain| domain.name.clone()).collect();
        for name in names {
            ws.domain_view(&name);
        }
    }
    if let Some(server) = asks.first().and_then(|id| ws.workspace.server(id)) {
        // The first contact with an address asks for its key: nothing of this computer goes there before.
        ws.notice = Some(Words::new("azworkspace-team-moved").arg("name", &server.name));
    }
    if answer.begins {
        ws.close_sheet();
        ws.notice = Some(Words::new(if ws.team.waits { "azworkspace-team-joined" } else { "azworkspace-team-shared" }));
    }
    if let Some(code) = found.code {
        ws.team.code = Some((found.code_for, code));
        ws.sheet = Sheet::Team(TeamSheet::Code);
    }
    Next::save()
}

/// The person here says which account he has: nobody else may.
fn say_my_account(ws: &mut Ws, file: &TeamFile) {
    let Some(account) = ws.login.signed_in_id().map(str::to_string) else { return };
    let mine = ws.workspace.people.iter_mut().find(|person| person.member.as_deref() == Some(file.member.as_str()));
    if let Some(person) = mine.filter(|person| person.account.as_deref() != Some(account.as_str())) {
        person.account = Some(account);
        ws.team.changed = true;
    }
}

/// Whether the timer looks now: the key of the account was proven in this run, and the list is a minute old, or the person here changed something.
pub(crate) fn due(ws: &Ws, now: u64) -> bool {
    if ws.team.file.is_none() || ws.team.busy || !matches!(ws.login.step, Step::SignedIn(_)) || !ws.services.gate.is_open() {
        return false;
    }
    let rested = now.saturating_sub(ws.team.asked_at);
    rested >= LOOK_EVERY_SECS || (ws.team.changed && rested >= AFTER_CHANGE_SECS)
}

/// The sheet closes.
pub(crate) fn closed(ws: &mut Ws) {
    ws.team.code = None;
    ws.team.problem = None;
    ws.drafts.team_code.clear();
}

#[cfg(test)]
#[path = "ws_team_test.rs"]
mod ws_team_test;
