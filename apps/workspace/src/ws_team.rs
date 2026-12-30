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
    team_file::{Place, Standing, TeamFile},
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::Effect,
    ws_jobs::{Next, WsJob},
    ws_login::Step,
    ws_look::say,
    ws_flow::Flow,
    ws_team_work::{Answer, Arrival, Call, Computer, Door, First, ForWhom, History, Job, Leaves, Made, Newcomer, OpenCode, Tried, Undone, Vouched},
};

/// How long the timer waits before it looks at the list again, and after a change of the person here.
const LOOK_EVERY_SECS: u64 = 60;
/// The same while somebody waits at this window: for a person who was invited, or to be let in.
const LOOK_SOON_SECS: u64 = 5;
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
    /// The code for one more computer of the person here, shown once.
    Code,
    /// Before a computer goes out: which links end with it ([`TeamUi::leaving`]).
    Computer,
}

pub(crate) fn name(sheet: &TeamSheet) -> &'static str {
    match sheet {
        TeamSheet::Share => "team-share",
        TeamSheet::Code => "team-code",
        TeamSheet::Computer => "team-computer",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TeamAct {
    OpenShare,
    /// "Join team", and its main button and the way back.
    OpenJoin,
    /// The same for somebody who was taken out: a new invitation lets them in again.
    JoinAgain,
    JoinNext,
    JoinBack,
    /// "Add person".
    AddPerson,
    /// The invitation of this person, whom the list has and who has not come.
    Invite(Id),
    /// The main button of "Add person", and the way back.
    InviteNext,
    InviteBack,
    /// The person stands in the list, and is invited another day.
    InviteLater,
    /// A drive of AzDrive's list, or with `None` the folder that is typed.
    PickDrive(Option<String>),
    Share,
    Look,
    /// Copies the invitation that is shown, or hands it to the share sheet of the system.
    CopyCode,
    ShareCode,
    /// Somebody has read that an invitation was used twice; the id of the code.
    ForgetTried(String),
    /// Takes the code with this id back.
    Withdraw(String),
    /// Whoever used the code is the person: the id of the person, and the one of the member.
    LetIn { person: Id, member: String },
    /// Takes the member with this id out of the space: the list does not have him.
    TakeOut(String),
    AddComputer,
    /// Opens the sheet that says which links end when the computer with this id goes out.
    AskRemoveComputer(String),
    RemoveComputer { device: String, leaves: Leaves },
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
    pub(crate) arrivals: Vec<Newcomer>,
    /// Members of the space whom the list does not have. The person here says whether they go.
    pub(crate) strangers: Vec<Arrival>,
    pub(crate) codes: Vec<OpenCode>,
    /// The invitations that somebody came with a second time.
    pub(crate) tried: Vec<Tried>,
    /// Whose last invitation ended by itself.
    pub(crate) ran_out: Vec<Id>,
    pub(crate) computers: Vec<Computer>,
    /// The id of the computer that the sheet asks about ([`TeamSheet::Computer`]).
    pub(crate) leaving: Option<String>,
    /// The code that is shown now.
    pub(crate) code: Option<Made>,
    pub(crate) problem: Option<Words>,
    /// What the shared log of rights says and the file of this computer does not, as of the last look at it.
    pub(crate) log: Vec<azworkspace_core::access::shared::Entry>,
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
        Err(Words::new("azworkspace-folder-missing").arg("folder", folder))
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
        shows_log: ws.sheet == Sheet::Groups(crate::ws_groups::GroupSheet::Log),
    };
    (ws.team.busy, ws.team.changed, ws.team.asked_at) = (true, false, job.now);
    out.push(Effect::Job(Box::new(WsJob::Team(Box::new(job)))));
}

/// A look at the list of this workspace, with something to do in it.
fn look(ws: &mut Ws, call: Call, out: &mut Vec<Effect>) {
    if !ws.is_of_the_team() || is_out(ws) {
        return;
    }
    if let Some(place) = ws.team.file.as_ref().map(|file| file.place.clone()) {
        let send = changes(ws);
        start(ws, call, place, send, out);
    }
}

/// What was typed and picked for a place, the code that was shown and what was wrong with it: a form begins without them.
pub(crate) fn forget_form(ws: &mut Ws) {
    closed(ws);
    ws.team.drive = None;
    ws.team.drives = crate::ws_team_work::drives(drives_file().as_deref());
    ws.drafts.team_folder.clear();
}

fn open_sheet(ws: &mut Ws, sheet: TeamSheet) {
    forget_form(ws);
    ws.sheet = Sheet::Team(sheet);
}

/// The text of the code that is shown, to copy and to hand on.
fn code_text(ws: &Ws) -> Option<Zeroizing<String>> {
    let made = ws.team.code.as_ref()?;
    crate::ws_invite::invitation(ws, made).map(|invitation| crate::ws_invite::text(&invitation, &made.for_whom))
}

/// Asks for an invitation of `person`.
pub(crate) fn invite(ws: &mut Ws, person: Id, out: &mut Vec<Effect>) {
    look(ws, Call::Invite { person }, out);
}

/// What the buttons do.
pub(crate) fn reduce(ws: &mut Ws, act: TeamAct, out: &mut Vec<Effect>) {
    match act {
        TeamAct::OpenShare if ws.team.file.is_none() => open_sheet(ws, TeamSheet::Share),
        TeamAct::OpenShare => {}
        TeamAct::OpenJoin => crate::ws_invite::open_join(ws),
        TeamAct::JoinAgain => join_again(ws, out),
        TeamAct::JoinNext => crate::ws_invite::join_next(ws, out),
        TeamAct::JoinBack => crate::ws_invite::join_back(ws),
        TeamAct::AddPerson => crate::ws_invite::open(ws, None, out),
        TeamAct::Invite(person) => crate::ws_invite::open(ws, Some(person), out),
        TeamAct::InviteNext => crate::ws_invite::next(ws, out),
        TeamAct::InviteBack => crate::ws_invite::back(ws),
        TeamAct::InviteLater => crate::ws_invite::later(ws, out),
        TeamAct::PickDrive(drive) => ws.team.drive = drive,
        TeamAct::Share => share(ws, out),
        TeamAct::Look => look(ws, Call::Look, out),
        TeamAct::CopyCode => out.extend(code_text(ws).map(Effect::CopySecret)),
        TeamAct::ShareCode => out.extend(code_text(ws).map(Effect::HandOn)),
        TeamAct::ForgetTried(id) => look(ws, Call::ForgetTried { id }, out),
        TeamAct::Withdraw(id) => look(ws, Call::Withdraw { id }, out),
        TeamAct::LetIn { person, member } => {
            let is_there = ws.team.arrivals.iter().any(|one| one.person == person && one.member == member);
            if is_there && comes_in(ws, &person, &member, &[Role::Owner, Role::Admin, Role::Member, Role::Guest]) {
                out.push(Effect::Save);
                look(ws, Call::Look, out);
            }
        }
        TeamAct::TakeOut(member) => look(ws, Call::TakeOut { member }, out),
        TeamAct::AddComputer => look(ws, Call::AddComputer, out),
        TeamAct::AskRemoveComputer(device) => {
            if whose(ws, &device).is_some() {
                open_sheet(ws, TeamSheet::Computer);
                ws.team.leaving = Some(device);
            }
        }
        TeamAct::RemoveComputer { device, leaves } => remove_computer(ws, device, leaves, out),
        TeamAct::StartAnew if ws.team.door.may_stay_shut() => start_anew(ws, out),
        TeamAct::StartAnew => {}
    }
}

/// Whose a computer of the shared workspace is, seen from the one that somebody sits at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Whose {
    /// It is this one.
    This,
    /// The person here has it too. Only for this one the links can go on: this computer signs them in its place.
    OwnOther,
    /// It is another person's. Nobody signs for him.
    SomebodyElses,
}

/// The computer `device`, and whose it is. `None`: the last look did not find it.
pub(crate) fn whose<'a>(ws: &'a Ws, device: &str) -> Option<(&'a Computer, Whose)> {
    let computer = ws.team.computers.iter().find(|computer| computer.id == device)?;
    let me = ws.team.file.as_ref().map(|file| file.member.as_str());
    let member = ws.workspace.people.iter().find(|person| person.id == computer.person).and_then(|person| person.member.as_deref());
    let whose = if computer.own {
        Whose::This
    } else if member.is_some() && member == me {
        Whose::OwnOther
    } else {
        Whose::SomebodyElses
    };
    Some((computer, whose))
}

/// Takes the computer out. A press that promises that links go on which nobody here can sign does nothing.
fn remove_computer(ws: &mut Ws, device: String, leaves: Leaves, out: &mut Vec<Effect>) {
    let may = match (whose(ws, &device).map(|(_, whose)| whose), leaves) {
        (Some(Whose::OwnOther), Leaves::Replaced) | (Some(Whose::This | Whose::OwnOther | Whose::SomebodyElses), Leaves::Lost) => true,
        (Some(Whose::This | Whose::SomebodyElses), Leaves::Replaced) | (None, Leaves::Replaced | Leaves::Lost) => false,
    };
    if !may || ws.team.busy {
        return;
    }
    if ws.sheet == Sheet::Team(TeamSheet::Computer) {
        closed(ws);
        ws.sheet = Sheet::None;
    }
    look(ws, Call::RemoveComputer { device, leaves }, out);
}

/// `person` is `member` from now on, when nobody is yet and the role is one of `roles`. The next look signs it.
#[must_use]
fn comes_in(ws: &mut Ws, person: &str, member: &str, roles: &[Role]) -> bool {
    let Some(one) = ws.workspace.people.iter_mut().find(|one| one.id == person && one.member.is_none() && roles.contains(&one.role)) else { return false };
    one.member = Some(member.to_string());
    ws.team.arrivals.retain(|one| one.person != person);
    ws.team.changed = true;
    true
}

/// Whoever came with a code that is the answer already comes in without a press, as a member or a guest: an administrator of now made the code for this
/// person, and nobody else came with one. The role is the one of this window. When somebody else gives a higher one before this is signed, it does not
/// hold (`azworkspace_core::team`, `is_let_in_for_less`), and the next look asks for a press.
fn let_in_vouched(ws: &mut Ws) {
    for one in ws.team.arrivals.clone() {
        match one.vouched {
            // whether they came in now shows in the list that is signed next
            Vouched::Yes => drop(comes_in(ws, &one.person, &one.member, &[Role::Member, Role::Guest])),
            Vouched::No => {}
        }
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

/// Whoever was taken out has an empty workspace of their own again, and the page for the new invitation opens. Example: Anna removed Ben by mistake and
/// invites him once more. Ben presses "Join team" and pastes the link. This press deletes only the note that he was taken out: his copy of the shared
/// workspace went with the removal ([`forget_all`]).
fn join_again(ws: &mut Ws, out: &mut Vec<Effect>) {
    if !is_out(ws) || !ws.is_of_the_team() || !team::has_nothing(&ws.workspace) {
        return;
    }
    ws.team = TeamUi { on_disk: OnDisk::GivenUp, ..TeamUi::default() };
    ws.workspace.list_read = 0;
    ws.claim();
    out.push(Effect::Save);
    crate::ws_invite::open_join(ws);
}

/// The workspace of one person becomes one that others can be let into.
pub(crate) fn share(ws: &mut Ws, out: &mut Vec<Effect>) {
    // He is in the list first: it says who may say the rest.
    if let Err(why) = crate::ws_invite::add_myself(ws, out) {
        ws.team.problem = Some(why);
        return;
    }
    let account = ws.login.signed_in_id().unwrap_or_default().to_string();
    let me = ws.workspace.people.iter().find(|person| person.account.as_deref() == Some(account.as_str()) && person.role == Role::Owner).map(|person| person.id.clone());
    let Some(person) = me else {
        ws.team.problem = Some(Words::new("azworkspace-team-yourself-first"));
        return;
    };
    match place_of(ws) {
        Ok(place) => {
            ws.team.problem = None;
            own_numbers(ws);
            let send = Team::default().changes(&ws.workspace);
            start(ws, Call::Share { person, account }, place, send, out);
        }
        Err(words) => ws.team.problem = Some(words),
    }
}

/// Somebody else's workspace becomes the one of this computer. Only one with nothing in it is given up for it.
pub(crate) fn join(ws: &mut Ws, code: Zeroizing<String>, out: &mut Vec<Effect>) {
    if !team::has_nothing(&ws.workspace) {
        ws.team.problem = Some(Words::new("azworkspace-team-not-empty"));
        return;
    }
    match place_of(ws) {
        Ok(place) => {
            ws.team.problem = None;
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
    let asked_about = who_is_asked_about(ws);
    let is_signed_out = ws.has_sign_in() && ws.login.shown();
    let mut found = match answer.result {
        Ok(found) => *found,
        Err(why) => {
            let words = why.words(&|person| crate::ws_groups::person_name(ws, person));
            ws.team.problem = Some(words).filter(|_| !is_signed_out);
            // The next look opens the space anew.
            ws.team.service = None;
            return Next { act: crate::ws_invite::still_to_ask(ws).filter(|_| !is_signed_out), ..Next::nothing() };
        }
    };
    let before = ws.team.file.as_ref().filter(|_| !answer.first.begins()).map(|file| file.state.clone()).unwrap_or_default();
    // The look began with an older file: what is still to be told is in this one.
    let mut news = ws.team.file.as_mut().filter(|_| !answer.first.begins()).map(|file| std::mem::take(&mut file.news)).unwrap_or_default();
    ws.team.file = Some(TeamFile { news: Vec::new(), ..found.file });
    // Whoever signed out meanwhile left nothing open, and somebody else can have signed in: the list is taken, and no key, no code and no sheet comes back.
    let is_locked = is_signed_out || !ws.is_of_the_team();
    if is_out(ws) {
        forget_all(ws);
        let words = found.problem.map(|why| why.words(&|person| person.to_string()));
        ws.team.problem = words.filter(|_| !is_signed_out);
        return Next::save();
    }
    if is_locked {
        found.code = None;
    } else {
        ws.team.service = Some(found.service);
        ws.team.door = found.door;
        (ws.team.waits, ws.team.arrivals, ws.team.strangers) = (found.waits, found.arrivals, found.strangers);
        (ws.team.codes, ws.team.computers) = (found.codes, found.computers);
        (ws.team.tried, ws.team.ran_out) = (found.tried, found.ran_out);
        if let Some(log) = found.log {
            ws.team.log = log;
        }
        // a look that did not see everything ends nothing
        if found.problem.is_none() {
            forget_ended_code(ws);
        }
    }
    let Some(file) = ws.team.file.clone() else { return Next::nothing() };
    match answer.first {
        // What he had set in the empty workspace is not what he says about the one of the others.
        First::Joins => Team::default().undo(&[(team::Kind::About, String::new()), (team::Kind::GroupRules, String::new())], &mut ws.workspace),
        First::Shares | First::No => {}
    }
    match answer.first {
        First::Joins => news.push(Words::new(if found.waits { JOINED } else { "azworkspace-team-shared" })),
        // the page of the invitation goes on by itself
        First::Shares if ws.flows.is_begun(Flow::Invite) => {}
        First::Shares => news.push(Words::new("azworkspace-team-shared")),
        First::No => {}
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
        add_new(&mut news, who_shall_go(ws, &before, &file));
        add_new(&mut news, who_came(ws, &before, &file));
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
    // The people have their names now.
    ws.team.problem = found.problem.map(|why| why.words(&|person| crate::ws_groups::person_name(ws, person)));
    let_in_vouched(ws);
    // the yes to the question was not meant for whoever came in meanwhile
    if who_is_asked_about(ws) != asked_about {
        ws.groups_ui.role_ask = None;
    }
    tell(ws, news);
    match answer.first {
        First::Shares => {
            ws.close_sheet();
            crate::ws_invite::is_shared_now(ws);
        }
        First::Joins => {
            ws.close_sheet();
            ws.flows.end(Flow::Join);
            crate::ws_invite::closed(ws, Flow::Join);
        }
        First::No => {}
    }
    if let Some(made) = found.code {
        match made.for_whom {
            ForWhom::OwnComputer => ws.sheet = Sheet::Team(TeamSheet::Code),
            // the page of the flow shows it
            ForWhom::Person(_) => {}
        }
        ws.team.code = Some(made);
    }
    Next { act: crate::ws_invite::still_to_ask(ws), ..Next::save() }
}

/// Deletes the shared workspace from this computer after it was removed from the team: people, servers, invitations and the connection. `team.json` keeps the
/// place and the account, so that the window can explain why the workspace is empty. Example: Anna removes Ben. At the next look, Ben's window shows
/// an empty workspace and "This computer was taken out of the workspace".
fn forget_all(ws: &mut Ws) {
    // `take_list` returns notices about own changes that were replaced by the list. They only matter to members, so drop them.
    drop(take_list(ws, &Team::default()));
    let file = ws.team.file.take().map(|file| TeamFile { state: Team::default(), news: Vec::new(), ..file });
    ws.team = TeamUi { file, asked_at: ws.team.asked_at, ..TeamUi::default() };
    ws.groups_ui.role_ask = None;
}

/// The member of the person whom the open question about a role is about.
fn who_is_asked_about(ws: &Ws) -> Option<String> {
    let (person, _) = ws.groups_ui.role_ask.as_ref()?;
    ws.workspace.person(person)?.member.clone()
}

/// An invitation that was used, taken back or replaced is not shown any more. One that was made with this look comes after it.
fn forget_ended_code(ws: &mut Ws) {
    let is_open = |made: &Made| match &made.for_whom {
        ForWhom::OwnComputer => true,
        ForWhom::Person(_) => ws.team.codes.iter().any(|code| code.id == made.id),
    };
    if !ws.team.code.as_ref().is_some_and(is_open) {
        ws.team.code = None;
    }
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
    crate::ws_invite::locked(ws);
    ws.groups_ui.role_ask = None;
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

/// The owners whom another owner wants out since `before`. The one whom it is about hears of it first, and has the time of the wait to say no.
fn who_shall_go(ws: &Ws, before: &Team, file: &TeamFile) -> Vec<Words> {
    let known = before.asked_to_leave();
    let is_new = |asked: &(String, String, u64)| asked.1 != file.member && !known.contains(asked);
    let me = file.me().map(|(person, _)| person);
    let mut asked: Vec<_> = file.state.asked_to_leave().into_iter().filter(is_new).collect();
    asked.sort_by_key(|(person, _, _)| Some(person) != me.as_ref());
    let say_it = |(person, by, at): (String, String, u64)| {
        let by = file.state.person_of(&by).map(|(by, _)| crate::ws_groups::person_name(ws, &by)).unwrap_or_default();
        let hours = crate::ws_groups::hours_until(at, ws.clock());
        if Some(&person) == me.as_ref() {
            Words::new("azworkspace-owner-asked-you").arg("by", by).arg("hours", hours)
        } else {
            Words::new("azworkspace-owner-asked").arg("by", by).arg("name", crate::ws_groups::person_name(ws, &person)).arg("hours", hours)
        }
    };
    asked.into_iter().map(say_it).collect()
}

/// The people who came in since `before`, for those who can take them out again. The first list that a computer reads tells nothing new.
fn who_came(ws: &Ws, before: &Team, file: &TeamFile) -> Vec<Words> {
    let may_take_out = file.me().is_some_and(|(_, role)| role >= Role::Admin);
    if before.read == 0 || !may_take_out {
        return Vec::new();
    }
    let is_new = |member: &str| member != file.member && before.person_of(member).is_none();
    let came = file.state.members().into_iter().filter(|(_, _, member)| is_new(member));
    came.map(|(person, _, _)| Words::new("azworkspace-invite-came").arg("name", crate::ws_groups::person_name(ws, &person))).collect()
}

/// The person here says which account he has: nobody else may. Of several computers the first one says it, or they would take turns for ever.
fn say_my_account(ws: &mut Ws, file: &TeamFile) {
    if !ws.is_of_the_team() || ws.workspace.people.iter().any(|person| person.member.as_deref() != Some(file.member.as_str()) && person.account.as_deref() == Some(file.account.as_str())) {
        return;
    }
    let is_only_one = |person: &str| ws.team.computers.iter().filter(|computer| computer.person == person).map(|computer| computer.own).eq([true]);
    let Some(at) = ws.workspace.people.iter().position(|person| person.member.as_deref() == Some(file.member.as_str())) else { return };
    let is_said = ws.workspace.people.get(at).is_some_and(|person| person.account.as_deref() == Some(file.account.as_str()) || (person.account.is_some() && !is_only_one(&person.id)));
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

/// Whether this computer was removed from the team. Its keys are deleted, so it can no longer read the shared list.
pub(crate) fn is_out(ws: &Ws) -> bool {
    ws.team.file.as_ref().is_some_and(|file| file.standing == Standing::Out)
}

/// Whether the timer looks now: the key of the account was proven in this run, and the list is a minute old, or the person here changed something.
pub(crate) fn due(ws: &Ws, now: u64) -> bool {
    if ws.unreadable.is_some() || ws.team.file.is_none() || !ws.is_of_the_team() || is_out(ws) || ws.team.busy || !matches!(ws.login.step, Step::SignedIn(_)) || !ws.services.gate.is_open() {
        return false;
    }
    let rested = now.saturating_sub(ws.team.asked_at);
    let every = if ws.team.waits || crate::ws_invite::is_waiting(ws) { LOOK_SOON_SECS } else { LOOK_EVERY_SECS };
    rested >= every || (ws.team.changed && rested >= AFTER_CHANGE_SECS)
}

/// The sheet closes.
pub(crate) fn closed(ws: &mut Ws) {
    ws.team.code = None;
    ws.team.leaving = None;
    ws.team.problem = None;
    ws.drafts.team_code.clear();
}

#[cfg(test)]
#[path = "ws_team_test.rs"]
pub(crate) mod ws_team_test;
