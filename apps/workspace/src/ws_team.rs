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
    team::{self, Change, Merged, Team},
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

    /// Whether the account that is signed in is the one that shared the workspace on this computer, or joined it. Another account of this computer is a
    /// stranger here. The samples and the pictures have no account.
    pub(crate) fn is_of_the_team(&self) -> bool {
        !self.has_sign_in() || self.team.file.as_ref().is_some_and(|file| self.login.signed_in_id() == Some(file.account.as_str()))
    }

    /// The person who is signed in, as the signed list says.
    pub(crate) fn team_me(&self) -> Option<(String, Role)> {
        self.team.file.as_ref().filter(|_| self.is_of_the_team())?.me()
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
    if !ws.is_of_the_team() {
        return;
    }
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
            let account = ws.login.signed_in_id().unwrap_or_default().to_string();
            start(ws, Call::Join { code, account }, place, Vec::new(), out);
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
    // Whoever signed out meanwhile left nothing open: the list is taken, and no key, no code and no sheet comes back.
    let is_locked = ws.has_sign_in() && ws.login.shown();
    let mut found = match answer.result {
        Ok(found) => *found,
        Err(words) => {
            ws.team.problem = Some(words).filter(|_| !is_locked);
            // The next look opens the space anew.
            ws.team.service = None;
            return Next::nothing();
        }
    };
    let before = ws.team.file.as_ref().filter(|_| !answer.begins).map(|file| file.state.clone()).unwrap_or_default();
    ws.team.file = Some(found.file);
    if is_locked {
        found.code = None;
    } else {
        ws.team.service = Some(found.service);
        (ws.team.waits, ws.team.arrivals, ws.team.codes, ws.team.computers, ws.team.problem) = (found.waits, found.arrivals, found.codes, found.computers, found.problem);
    }
    let Some(file) = ws.team.file.clone() else { return Next::nothing() };
    let mut notice = None;
    if file.me().is_some() {
        // This computer sees the workspace for the first time.
        if before.read == 0 {
            own_numbers(ws);
        }
        let mut merged = before.merge(&file.state, &found.sent, &mut ws.workspace);
        merged.overtaken.extend(found.overtaken);
        if !found.undone.is_empty() {
            let keys: Vec<team::Key> = found.undone.iter().map(|(key, _)| key.clone()).collect();
            file.state.undo(&keys, &mut ws.workspace);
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
        let is_another = found.is_another.then(|| Words::new("azworkspace-team-put-back"));
        notice = what_to_say(ws, &file.state, &merged).or(is_another).or_else(|| found.undone.first().map(|(_, why)| why.clone()));
    }
    if is_locked {
        return Next::save();
    }
    ws.notice = notice.or(ws.notice.take());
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

/// What the person here has to know of what the others changed, the most important first.
fn what_to_say(ws: &Ws, state: &Team, merged: &Merged) -> Option<Words> {
    let named = |key: &str, names: Vec<String>| (!names.is_empty()).then(|| Words::new(key).arg("name", names.join(", ")));
    let servers = |ids: &[Id]| ids.iter().filter_map(|id| ws.workspace.server(id)).map(|server| server.name.clone()).collect::<Vec<String>>();
    // The first contact with an address asks for its key: nothing of this computer goes there before.
    if let Some(words) = named("azworkspace-team-moved", servers(&merged.asks)).or_else(|| named("azworkspace-team-other-key", servers(&merged.other_keys))) {
        return Some(words);
    }
    let mut names: Vec<String> = merged.overtaken.iter().map(|key| state.name_of(key)).filter(|name| !name.is_empty()).collect();
    names.sort();
    names.dedup();
    named("azworkspace-team-overtaken", names).or_else(|| (!merged.overtaken.is_empty()).then(|| Words::new("azworkspace-team-overtaken-rules")))
}

/// The person here says which account he has: nobody else may. Of several computers the first one says it, or they would take turns for ever.
fn say_my_account(ws: &mut Ws, file: &TeamFile) {
    if !ws.is_of_the_team() || ws.workspace.people.iter().any(|person| person.member.as_deref() != Some(file.member.as_str()) && person.account.as_deref() == Some(file.account.as_str())) {
        return;
    }
    let is_only_one = |address: &str| ws.team.computers.iter().filter(|computer| computer.address == address).map(|computer| computer.own).eq([true]);
    let Some(at) = ws.workspace.people.iter().position(|person| person.member.as_deref() == Some(file.member.as_str())) else { return };
    let is_said = ws.workspace.people.get(at).is_some_and(|person| person.account.as_deref() == Some(file.account.as_str()) || (person.account.is_some() && !is_only_one(&person.address())));
    if let Some(person) = ws.workspace.people.get_mut(at).filter(|_| !is_said && !file.account.is_empty()) {
        person.account = Some(file.account.clone());
        ws.team.changed = true;
    }
}

/// The file of the workspace is gone or was put aside, and the signed list is there: the workspace is what the list says.
pub(crate) fn restore(ws: &mut Ws) {
    let Some(state) = ws.team.file.as_ref().filter(|file| file.state.read > 0).map(|file| file.state.clone()) else { return };
    if ws.unreadable.is_none() && ws.workspace.is_empty() {
        own_numbers(ws);
        state.put_all(&mut ws.workspace);
    }
}

/// Whether the timer looks now: the key of the account was proven in this run, and the list is a minute old, or the person here changed something.
pub(crate) fn due(ws: &Ws, now: u64) -> bool {
    if ws.team.file.is_none() || !ws.is_of_the_team() || ws.team.busy || !matches!(ws.login.step, Step::SignedIn(_)) || !ws.services.gate.is_open() {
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
