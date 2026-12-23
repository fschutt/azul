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
    ws_look::say,
    ws_team_work::{Answer, Arrival, Call, Computer, Door, First, History, Job, OpenCode, Undone},
};

/// How long the timer waits before it looks at the list again, and after a change of the person here.
const LOOK_EVERY_SECS: u64 = 60;
const AFTER_CHANGE_SECS: u64 = 2;
/// The most sentences that wait for the person here. The oldest go first.
const MOST_NEWS: usize = 20;
/// He joined, and somebody has to let him in.
const JOINED: &str = "azworkspace-team-joined";
/// What this computer had was not the state of the list, and gave way to it.
const OTHER_STATE: &str = "azworkspace-team-other-state";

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
    /// Takes the member with this id out of the space: the list does not have him.
    TakeOut(String),
    AddComputer,
    RemoveComputer(String),
    /// Gives up the list that this computer cannot open any more: the workspace is this computer's alone again, to be shared in another place.
    StartAnew,
}

/// What the file of the shared workspace on this computer is, when the window has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OnDisk {
    /// Not there, or nothing that this window decides about.
    #[default]
    AsItIs,
    /// The owner gave the list up: it goes with the next save.
    GivenUp,
}

/// What the window knows of the shared workspace.
#[derive(Default)]
pub(crate) struct TeamUi {
    /// `None` for a workspace of one person.
    pub(crate) file: Option<TeamFile>,
    pub(crate) on_disk: OnDisk,
    /// Whether the list can be read, as of the last look.
    pub(crate) door: Door,
    /// The connection of the last look.
    service: Option<Service>,
    pub(crate) busy: bool,
    asked_at: u64,
    /// The person here changed something since the last look began.
    pub(crate) changed: bool,
    pub(crate) waits: bool,
    pub(crate) arrivals: Vec<Arrival>,
    /// Members of the space whom the list does not have. The person here says whether they go.
    pub(crate) strangers: Vec<Arrival>,
    pub(crate) codes: Vec<OpenCode>,
    pub(crate) computers: Vec<Computer>,
    /// The code of the open sheet, and the address it is for (empty: another computer of the person here).
    pub(crate) code: Option<(String, Zeroizing<String>)>,
    pub(crate) problem: Option<Words>,
    /// What the notice says of the changes of the others.
    pub(crate) told: Vec<Words>,
    /// AzDrive's drives that can hold a workspace, and the one that is picked.
    pub(crate) drives: Vec<(String, String)>,
    pub(crate) drive: Option<String>,
}

impl Ws {
    /// Whether the account that is signed in is the one that shared the workspace on this computer, or joined it. Another account of this computer is a
    /// stranger here. The samples and the pictures have no account.
    pub(crate) fn is_of_the_team(&self) -> bool {
        !self.has_sign_in() || self.team.file.as_ref().is_some_and(|file| self.login.signed_in_id() == Some(file.account.as_str()))
    }

    /// The person who is signed in, or whose work an answer is ([`Ws::who_works`]), as the signed list says.
    pub(crate) fn team_me(&self) -> Option<(String, Role)> {
        self.team.file.as_ref().filter(|file| !self.has_sign_in() || self.who_works() == Some(file.account.as_str()))?.me()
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
    // The workspace of this computer could not be read, and the window has an empty one: all that the list has would be signed as taken away.
    if let Some(words) = &ws.unreadable {
        ws.team.problem = Some(words.clone());
        return;
    }
    let begins = call.first().begins();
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
        TeamAct::TakeOut(member) => look(ws, Call::TakeOut { member }, out),
        TeamAct::AddComputer => look(ws, Call::AddComputer, out),
        TeamAct::RemoveComputer(device) => look(ws, Call::RemoveComputer { device }, out),
        TeamAct::StartAnew if ws.team.door.may_stay_shut() => start_anew(ws, out),
        TeamAct::StartAnew => {}
    }
}

/// This computer has everything of the workspace but the keys, and nobody in it can open the list: it is the workspace of one person again. The others
/// are invited once more when it is shared.
fn start_anew(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Some(file) = ws.team.file.take() else { return };
    if let Some(me) = ws.workspace.people.iter_mut().find(|person| person.member.as_deref() == Some(file.member.as_str())) {
        // The list said who he is. From now on his account says it.
        me.account = Some(file.account).filter(|account| !account.is_empty()).or(me.account.take());
    }
    team::nobody_is_in(&mut ws.workspace);
    ws.workspace.list_read = 0;
    ws.team = TeamUi { on_disk: OnDisk::GivenUp, ..TeamUi::default() };
    out.push(Effect::Save);
    open_sheet(ws, TeamSheet::Share);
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
    if !team::has_nothing(&ws.workspace) {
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
    // A look at a list that was given up while it ran: there is none now, or another one.
    if !answer.first.begins() && answer.of != ws.team.file.as_ref().map(|file| file.member.clone()) {
        return Next::nothing();
    }
    ws.team.busy = false;
    let is_signed_out = ws.has_sign_in() && ws.login.shown();
    let mut found = match answer.result {
        Ok(found) => *found,
        Err(why) => {
            ws.team.problem = Some(why.words()).filter(|_| !is_signed_out);
            // The next look opens the space anew.
            ws.team.service = None;
            return Next::nothing();
        }
    };
    let before = ws.team.file.as_ref().filter(|_| !answer.first.begins()).map(|file| file.state.clone()).unwrap_or_default();
    // The look began with an older file: what is still to be told is in this one.
    let mut news = ws.team.file.as_mut().filter(|_| !answer.first.begins()).map(|file| std::mem::take(&mut file.news)).unwrap_or_default();
    ws.team.file = Some(TeamFile { news: Vec::new(), ..found.file });
    // Whoever signed out meanwhile left nothing open, and somebody else can have signed in: the list is taken, and no key, no code and no sheet comes back.
    let is_locked = is_signed_out || !ws.is_of_the_team();
    if is_locked {
        found.code = None;
    } else {
        ws.team.service = Some(found.service);
        ws.team.door = found.door;
        (ws.team.waits, ws.team.arrivals, ws.team.strangers) = (found.waits, found.arrivals, found.strangers);
        (ws.team.codes, ws.team.computers, ws.team.problem) = (found.codes, found.computers, found.problem);
    }
    let Some(file) = ws.team.file.clone() else { return Next::nothing() };
    match answer.first {
        // What he had set in the empty workspace is not what he says about the one of the others.
        First::Joins => Team::default().undo(&[(team::Kind::About, String::new()), (team::Kind::GroupRules, String::new())], &mut ws.workspace),
        First::Shares | First::No => {}
    }
    if answer.first.begins() {
        news.push(Words::new(if found.waits { JOINED } else { "azworkspace-team-shared" }));
    }
    if file.me().is_some() {
        // This computer sees the workspace for the first time.
        if before.read == 0 {
            own_numbers(ws);
        }
        nobody_has_to_let_him_in(ws, &mut news);
        // The list of the look before did not name him: he was not let in yet, or it had got another history. Nothing of it was put into the
        // workspace, so he took nothing of it away. The numbers of the lines alone do not tell this: another history can be as long. They tell it of
        // somebody who had been taken out, whom the list still named, and whose workspace came out of a backup meanwhile: as long as somebody is in,
        // both numbers are the same.
        if before.read > 0 && (before.person_of(&file.member).is_none() || ws.workspace.list_read != before.read) {
            add_new(&mut news, take_list(ws, &before));
        }
        let mut merged = before.merge(&file.state, &found.sent, &mut ws.workspace);
        merged.overtaken.extend(found.overtaken);
        ws.workspace.list_read = file.state.read;
        let keys: Vec<team::Key> = found.undone.iter().map(|one| one.key.clone()).collect();
        if !keys.is_empty() {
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
        // What the person here did and what does not hold comes first: nobody else tells it.
        add_new(&mut news, taken_back(&found.undone));
        add_new(&mut news, what_to_say(ws, &file.state, &merged));
        match found.history {
            History::GoesOn => {}
            History::Another => add_new(&mut news, vec![Words::new("azworkspace-team-put-back")]),
        }
    }
    if is_locked {
        // Told when he is back.
        if let Some(file) = ws.team.file.as_mut() {
            add_new(&mut file.news, news);
        }
        return Next::save();
    }
    tell(ws, news);
    if answer.first.begins() {
        ws.close_sheet();
    }
    if let Some(code) = found.code {
        ws.team.code = Some((found.code_for, code));
        ws.sheet = Sheet::Team(TeamSheet::Code);
    }
    Next::save()
}

/// Nobody has to let him in any more: it is not told, and not shown.
fn nobody_has_to_let_him_in(ws: &mut Ws, news: &mut Vec<Words>) {
    let is_over = |words: &Words| words.key == JOINED;
    news.retain(|words| !is_over(words));
    let is_shown = ws.notice == one_of(&ws.team.told);
    if ws.team.told.iter().any(is_over) {
        ws.team.told.retain(|words| !is_over(words));
        if is_shown {
            ws.notice = one_of(&ws.team.told);
        }
    }
}

fn add_new(all: &mut Vec<Words>, more: Vec<Words>) {
    for words in more {
        if !all.contains(&words) {
            all.push(words);
        }
    }
    let over = all.len().saturating_sub(MOST_NEWS);
    all.drain(..over);
}

/// The notice says `news`, and with it what it said before of the changes of the others: nobody has closed that yet.
fn tell(ws: &mut Ws, news: Vec<Words>) {
    if news.is_empty() {
        return;
    }
    let shown = std::mem::take(&mut ws.team.told);
    let mut all = if ws.notice == one_of(&shown) { shown } else { Vec::new() };
    add_new(&mut all, news);
    ws.notice = one_of(&all);
    ws.team.told = all;
}

fn one_of(all: &[Words]) -> Option<Words> {
    match all {
        [] => None,
        [one] => Some(one.clone()),
        several => Some(Words::new("azworkspace-team-news").arg("all", several.iter().map(say).collect::<Vec<String>>().join(" "))),
    }
}

/// The window is locked: the list stays, and no connection, no code and nothing that was asked for. A look that runs is still waited for:
/// a second one beside it would put an older list over a newer one.
pub(crate) fn locked(ws: &mut Ws) {
    keep_untold(ws);
    ws.team = TeamUi { file: ws.team.file.take(), on_disk: ws.team.on_disk, busy: ws.team.busy, ..TeamUi::default() };
}

/// What the notice still says of the changes of the others is told again to whoever comes back to them.
fn keep_untold(ws: &mut Ws) {
    let told = std::mem::take(&mut ws.team.told);
    if ws.notice == one_of(&told) {
        if let Some(file) = ws.team.file.as_mut() {
            add_new(&mut file.news, told);
            ws.notice = None;
        }
    }
}

/// Whether something waits to be told to whoever signs in again.
pub(crate) fn waits_untold(ws: &Ws) -> bool {
    ws.team.file.as_ref().is_some_and(|file| !file.news.is_empty())
}

/// The save after the window was locked, when something waits to be told: a phone can end the program behind the lock.
pub(crate) fn save_untold(ws: &mut Ws) -> Option<WsJob> {
    if waits_untold(ws) { ws.take_save() } else { None }
}

/// What the person here changed and what does not hold: a sentence for each reason.
fn taken_back(undone: &[Undone]) -> Vec<Words> {
    let mut reasons: Vec<(&Words, Vec<&str>)> = Vec::new();
    for one in undone {
        // The name of the workspace and the group rules have no name.
        match reasons.iter_mut().find(|(why, names)| *why == &one.why && names.is_empty() == one.name.is_empty()) {
            Some((_, names)) if names.is_empty() || names.contains(&one.name.as_str()) => {}
            Some((_, names)) => names.push(&one.name),
            None => reasons.push((&one.why, Some(one.name.as_str()).filter(|name| !name.is_empty()).into_iter().collect())),
        }
    }
    let sentence = |(why, names): (&Words, Vec<&str>)| if names.is_empty() { why.clone() } else { Words::new("azworkspace-team-undone").arg("name", names.join(", ")).arg("why", say(why)) };
    reasons.into_iter().map(sentence).collect()
}

/// What the person here has to know of what the others changed, the most important first.
fn what_to_say(ws: &Ws, state: &Team, merged: &Merged) -> Vec<Words> {
    let named = |key: &str, names: Vec<String>| (!names.is_empty()).then(|| Words::new(key).arg("name", names.join(", ")));
    let servers = |ids: &[Id]| ids.iter().filter_map(|id| ws.workspace.server(id)).map(|server| server.name.clone()).collect::<Vec<String>>();
    let (rules, mut names): (Vec<String>, Vec<String>) = merged.overtaken.iter().map(|key| state.name_of(key)).partition(String::is_empty);
    names.sort();
    names.dedup();
    // The first contact with an address asks for its key: nothing of this computer goes there before.
    let mut all = vec![named("azworkspace-team-moved", servers(&merged.asks)), named("azworkspace-team-other-key", servers(&merged.other_keys)), named("azworkspace-team-overtaken", names)];
    all.push((!rules.is_empty()).then(|| Words::new("azworkspace-team-overtaken-rules")));
    all.into_iter().flatten().collect()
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

/// The file of the workspace is gone, was put aside, or has not the state of the signed list beside it: the workspace is what the list says. Else the
/// next look would sign that the person here took away whatever is missing. That is so of an older file, and of a newer one, too: the list could not
/// be saved after it, and what somebody had taken away then can be there again.
pub(crate) fn restore(ws: &mut Ws) {
    if ws.unreadable.is_some() {
        return;
    }
    let Some(file) = ws.team.file.as_ref().filter(|file| file.state.read > 0) else { return };
    let is_another = ws.workspace.list_read != file.state.read && file.me().is_some();
    if !is_another && !ws.workspace.is_empty() {
        return;
    }
    let state = file.state.clone();
    let news = take_list(ws, &state);
    if let Some(file) = ws.team.file.as_mut() {
        add_new(&mut file.news, news);
    }
}

/// Everything that is shared is what the list says. Answers what to tell: that something gave way to it.
#[must_use]
fn take_list(ws: &mut Ws, state: &Team) -> Vec<Words> {
    let gives_way = !team::has_nothing(&ws.workspace) && !state.changes(&ws.workspace).is_empty();
    own_numbers(ws);
    state.put_all(&mut ws.workspace);
    ws.workspace.list_read = state.read;
    gives_way.then(|| Words::new(OTHER_STATE)).into_iter().collect()
}

/// Whether the timer looks now: the key of the account was proven in this run, and the list is a minute old, or the person here changed something.
pub(crate) fn due(ws: &Ws, now: u64) -> bool {
    if ws.unreadable.is_some() || ws.team.file.is_none() || !ws.is_of_the_team() || ws.team.busy || !matches!(ws.login.step, Step::SignedIn(_)) || !ws.services.gate.is_open() {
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
