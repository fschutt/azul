//! Access: what the window holds of it while it runs, and what its buttons do.
//!
//! The engine is the core crate's (`access`): this file runs its looks and its steps on workers, keeps
//! the answers, and writes the workspace before a step starts. The people screens open it
//! (`ws_groups`), `ws_access_ui` draws it, `ws_access_real` reaches the systems.

use std::{
    path::PathBuf,
    sync::{mpsc, Arc, Mutex, PoisonError},
};

use azworkspace_core::{
    access::{
        audit::{self, Event},
        fake::FakeSystems,
        model::{Ends, Place, Ref, Seen},
        plan::{is_nobodys, places, plan_change, plan_hours, plan_lost, plan_removal, strangers, wanted_who, Choice, Looks, Plan, Sites},
        seam::{AccessSystems, Off},
        work::{Came, DayStep, Removal, Start, StartWhat},
    },
    admin_model::Workspace,
    checks::Level,
    groups::GroupCtx,
    networks::NetworkKind,
    server_orders::mail::{EndedSignIns, Others},
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_access_real::{drives_here, Drives, Reach, RealSystems},
    ws_actions::{work, Act, Effect},
    ws_connect_real::AzproxyConnect,
    ws_groups::{person_name, GroupSheet},
    ws_jobs::{self, Next, WsJob},
    ws_lines::{self, Line},
    ws_orders::{keep_all, Heard, RealDoor, Served, Told},
    ws_password::Asked,
};

/// How many places are looked at at the same time.
const LOOKERS: usize = 8;
/// How long a look counts, in seconds, before the places are asked again by themselves.
const LOOK_EVERY_SECS: u64 = 24 * 3_600;
/// How long a write of the workspace that failed waits, in seconds.
const WRITE_AGAIN_SECS: u64 = 60;
/// How long a write of the log that failed waits, in seconds.
const LOG_AGAIN_SECS: u64 = 3_600;
/// How long a look is fresh enough for a sheet.
const FRESH_SECS: u64 = 60;

/// What the buttons do.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AccessAct {
    /// Asks every place again.
    Look,
    /// Who takes over from the person of the open sheet.
    Successor(String),
    /// These keys on other people's mailboxes stay, or go.
    Choose { items: Vec<Ref>, stay: bool },
    /// For a shared account such as `deploy`: end only the sessions of the removed key, or all programs of the account.
    EndsAt { place: Place, account: Ref, ends: Ends },
    /// Takes a person away from a place of a group they are not in.
    TakeStranger { person: String, place: Place },
    /// What came back and went again is allowed from now on.
    Allow(String),
    /// Takes away what a place that answered later showed.
    TakeForeign { job: String, step: u32 },
    /// Removes the person of the open sheet.
    Remove(String),
    /// Does the change that waits on the sheet.
    GoOn,
    /// Tries the open steps of a job again, and then reads every place.
    Again(String),
    /// The answer to a question ("Keep"), or that a task outside the workspace is done.
    Confirm { job: String, step: u32 },
    /// Opens the sheet that says whose a thing is.
    AskOwner { place: Place, item: Ref },
    /// The person picked in it.
    PickOwner(String),
    /// The device picked in it.
    PickDevice(String),
    SaveOwner,
    /// One device of a person is lost (after the question).
    Lost { person: String, device: String },
    /// The successor gets a new password for a kept mailbox.
    NewPassword(String),
    /// "Release" was pressed: what it means is said first.
    AskRelease(Option<String>),
    /// Lets a kept mailbox go.
    Release(String),
    /// Starts the programs again that a server stopped when it ended the account.
    StartAgain { server: String, account: String },
    /// Reads the log and shows it.
    ShowLog,
    /// "The date is right": the memberships that ended by it end.
    DayIsRight,
    /// The day changed, a step is due, or the places were not looked at for long.
    Tick,
}

/// How the last save of the workspace ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum LastSave {
    /// It is on the disk, or nothing had to be saved yet.
    #[default]
    Kept,
    /// It is not. Until it is, nothing is taken away from anybody, and the window says it.
    Failed { at: u64, why: Words },
}

/// The day is so much later than the last one that the clock may be ahead, and people would lose access by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Jump {
    pub(crate) before: u32,
    pub(crate) today: u32,
    pub(crate) people: usize,
}

/// What the window keeps while it runs.
#[derive(Default)]
pub(crate) struct AccessUi {
    /// What the places said last.
    pub(crate) looks: Looks,
    /// The places that are being asked now.
    pub(crate) looking: usize,
    pub(crate) looked_at: u64,
    pub(crate) successor: Option<String>,
    pub(crate) choice: Choice,
    /// What may have been made for others and was decided on: it stays or it goes.
    pub(crate) decided: Vec<Ref>,
    /// Something was decided: the steps start when the workspace is on the disk.
    ready: bool,
    /// The kept mailbox whose release waits for the second press.
    pub(crate) release: Option<String>,
    pub(crate) last_save: LastSave,
    /// When the log could not be written.
    unlogged: Option<u64>,
    pub(crate) owner: Option<String>,
    pub(crate) device: String,
    /// A change of a group or a role that takes access away and waits for its button.
    pub(crate) pending: Option<Box<Act>>,
    /// The workspace as it would be after it: what the sheet compares with.
    pub(crate) after: Option<Box<Workspace>>,
    /// The change was confirmed: it is done without the question.
    pub(crate) confirmed: bool,
    /// The entries on their way into the file of the log.
    logging: bool,
    /// The day that waits for "The date is right".
    jump: Option<Jump>,
    /// The drives of this computer. `None`: not read yet.
    pub(crate) drives: Option<Vec<(String, String)>>,
    /// The log as it was read last: its newest entries, and the first line that does not fit.
    pub(crate) log: Option<Result<LogPage, Words>>,
    /// The stand-in of a sample run or a scene.
    pub(crate) stand_in: Option<Arc<FakeSystems>>,
    /// The time of a scene. `None` reads the clock.
    pub(crate) now: Option<u64>,
}

/// The end of the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LogPage {
    /// The newest first.
    pub(crate) events: Vec<Event>,
    pub(crate) count: usize,
    pub(crate) broken_at: Option<usize>,
}

/// How many entries the sheet of the log shows.
const LOG_SHOWN: usize = 100;

impl Ws {
    /// Seconds since 1970, or the fixed time of a scene.
    pub(crate) fn clock(&self) -> u64 {
        self.access_ui.now.unwrap_or_else(azul_appkit::update::unix_now)
    }
}

impl std::fmt::Debug for AccessUi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AccessUi({} looks, {} running)", self.looks.len(), self.looking)
    }
}

// ---- the workers ----

/// Where the work asks, and what the servers said of themselves while it ran.
#[derive(Clone)]
pub(crate) struct Systems {
    ask: Arc<dyn AccessSystems>,
    heard: Arc<Heard>,
}

impl Systems {
    /// Hands on what was heard since the last call.
    fn tell(&self, emit: &mut dyn FnMut(Answer)) {
        let heard = self.heard.take();
        if !heard.is_empty() {
            emit(Answer::Heard(heard));
        }
    }
}

/// Work of a worker.
#[derive(Clone)]
pub(crate) enum Job {
    /// Looks at the places, each answer as it comes.
    Look { systems: Systems, places: Vec<Place> },
    Step { systems: Systems, start: Box<Start> },
    StartAgain { systems: Systems, server: String, account: String },
    Log { dir: PathBuf, events: Vec<Event> },
    ReadLog { dir: PathBuf },
}

impl Job {
    /// Whether it takes access away: a window that closes now would leave it in place.
    pub(crate) fn takes(&self) -> bool {
        matches!(self, Job::Step { .. })
    }
}

/// What came of it.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Looked { place: Place, seen: Result<Seen, Off> },
    LooksDone,
    /// The number of the last order of a server, and whether it is locked down.
    Heard(Vec<Told>),
    Stepped { job: String, step: u32, came: Came },
    /// The names of what did not start.
    StartedAgain { server: String, account: String, came: Result<Vec<String>, Off> },
    Logged(Result<u64, Words>),
    LogRead(Result<LogPage, Words>),
}

/// Looks at the places, a few at the same time. `each` gets the answers as they come.
fn look_at(systems: &Systems, places: Vec<Place>, each: &mut dyn FnMut(Place, Result<Seen, Off>)) {
    let queue = Mutex::new(places);
    std::thread::scope(|scope| {
        let (tell, hear) = mpsc::channel();
        for _ in 0..LOOKERS {
            let (tell, queue, systems) = (tell.clone(), &queue, &systems.ask);
            scope.spawn(move || loop {
                let next = queue.lock().unwrap_or_else(PoisonError::into_inner).pop();
                let Some(place) = next else { break };
                let seen = systems.look(&place);
                if tell.send((place, seen)).is_err() {
                    break;
                }
            });
        }
        drop(tell);
        for (place, seen) in hear {
            each(place, seen);
        }
    });
}

pub(crate) fn run(job: Job, emit: &mut dyn FnMut(Answer)) -> Answer {
    match job {
        Job::Look { systems, places } => {
            look_at(&systems, places, &mut |place, seen| {
                systems.tell(emit);
                emit(Answer::Looked { place, seen });
            });
            Answer::LooksDone
        }
        Job::Step { systems, start } => {
            let came = match &start.what {
                StartWhat::Read { number, places } => {
                    let mut seen = Vec::with_capacity(places.len());
                    look_at(&systems, places.clone(), &mut |place, found| seen.push((place, found)));
                    Came::Read { number: *number, seen }
                }
                StartWhat::Take(take) => Came::Take(systems.ask.take(take)),
                StartWhat::Look { place } => Came::Look(systems.ask.look(place)),
                StartWhat::Hours { place, hours } => Came::Hours(systems.ask.limit_hours(place, *hours)),
            };
            systems.tell(emit);
            Answer::Stepped { job: start.job, step: start.step, came }
        }
        Job::StartAgain { systems, server, account } => {
            let came = systems.ask.start_again(&server, &account);
            systems.tell(emit);
            Answer::StartedAgain { server, account, came }
        }
        Job::Log { dir, events } => Answer::Logged(audit::append(&dir, &events)),
        Job::ReadLog { dir } => Answer::LogRead(audit::check(&dir).map(|log| {
            let count = log.events.len();
            LogPage { events: log.events.into_iter().rev().take(LOG_SHOWN).collect(), count, broken_at: log.broken_at }
        })),
    }
}

fn job(job: Job) -> WsJob {
    WsJob::Access(Box::new(job))
}

/// The systems of the open workspace. A sample run has its stand-in and reaches nothing.
fn systems(ws: &Ws) -> Systems {
    let heard = Arc::new(Heard::default());
    if let Some(fake) = &ws.access_ui.stand_in {
        return Systems { ask: fake.clone(), heard };
    }
    if ws.services.sample_dns.is_some() {
        return Systems { ask: Arc::new(crate::ws_e2e_groups::sample_systems(ws)), heard };
    }
    let servers = ws
        .workspace
        .servers
        .iter()
        .filter(|s| s.host_key.is_some())
        .filter_map(|s| {
            let keep = s.key.as_ref()?.public_line.clone()?;
            Some((s.id.clone(), Reach { server: Served::new(ws, &s.id, &heard)?, keep }))
        })
        .collect();
    let ask = Arc::new(RealSystems {
        servers,
        door: RealDoor { keyring: ws.services.keyring.clone(), home: ws.services.proxy_home.clone() },
        mesh: ws.services.backends.mesh.clone(),
        pages: ws.services.backends.pages.clone(),
        azproxy: Arc::new(AzproxyConnect::of_this_computer().with_keyring(Some(ws.services.owner_keyring.clone()))),
        // the token server is reached through the transport that trusts the authorities pinned for it, no other
        drives: Drives { keyring: ws.services.keyring.clone(), http: Arc::new(azul_storage_azul::azul_transport::AzulTransport::azlin("AzWorkspace")), list: ws.access_ui.drives.clone().unwrap_or_default() },
        page_networks: ws.workspace.networks_of_kind(NetworkKind::Pages).into_iter().filter(|network| !network.members.is_empty()).map(|network| network.name.clone()).collect(),
        dir: ws.dir.clone(),
        keys: crate::ws_access_keys::KeyWorld {
            site: ws.services.backends.site.clone(),
            stores: ws.services.secrets.stores.clone(),
            accounts: accounts(&ws.workspace),
            stored: ws.workspace.access.stored_keys.clone(),
            needed: ws.workspace.access.needed_keys.clone(),
            by: ws.workspace.person(&ws.actor()).map_or_else(|| ws.workspace.maker.clone(), |person| person.account.clone()).unwrap_or_default(),
        },
    });
    Systems { ask, heard }
}

/// The ids of the people by the ids of their accounts, of those who left too: a place that answers later still says what is theirs.
fn accounts(lists: &Workspace) -> std::collections::BTreeMap<String, String> {
    let left = lists.access.left_accounts.iter().map(|one| (one.account.clone(), one.person.clone()));
    // whoever made the workspace may stand in no list
    let maker = lists.maker.iter().map(|account| (account.clone(), lists.known_as(account)));
    left.chain(maker).chain(lists.people.iter().filter_map(|person| Some((person.account.clone()?, person.id.clone())))).collect()
}

/// Every place of the workspace.
pub(crate) fn all_places(ws: &Ws) -> Vec<Place> {
    let drives: Vec<String> = ws.access_ui.drives.iter().flatten().map(|(id, _)| id.clone()).collect();
    places(&ws.workspace, &ws.workspace.access, &drives)
}

/// Reads the list of the drives of this computer, once. Without it [`all_places`] misses them.
fn know_drives(ws: &mut Ws) {
    if ws.access_ui.drives.is_none() && ws.services.sample_dns.is_none() {
        ws.access_ui.drives = Some(drives_here());
    }
}

/// Asks the places, unless they are being asked or were a moment ago.
pub(crate) fn look(ws: &mut Ws, again: bool, out: &mut Vec<Effect>) {
    let now = ws.clock();
    if ws.access_ui.looking > 0 || (!again && now.saturating_sub(ws.access_ui.looked_at) < FRESH_SECS) {
        return;
    }
    know_drives(ws);
    let places = all_places(ws);
    if places.is_empty() {
        return;
    }
    ws.access_ui.looking = places.len();
    ws.access_ui.looked_at = now;
    let job = job(Job::Look { systems: systems(ws), places });
    work(ws, "azworkspace-busy-access", job, out);
}

/// Writes the workspace; the steps start when it is on the disk.
fn write(ws: &mut Ws, out: &mut Vec<Effect>) {
    // the file on the disk is not ours to replace: then nothing starts either
    if let Some(words) = &ws.unreadable {
        ws.notice = Some(words.clone());
        return;
    }
    ws.access_ui.ready = true;
    out.push(Effect::Save);
}

/// The day on which the open steps, the looks and the strangers are judged: the one that was followed last. A clock that jumped ahead ends
/// nobody's membership here before a person was asked, and one that was set back counts at once.
fn sure_day(ws: &Ws) -> u32 {
    match ws.workspace.access.day {
        0 => ws.today(),
        day => day.min(ws.today()),
    }
}

/// Starts what may start now, and sends new entries to the log.
fn start(ws: &mut Ws, out: &mut Vec<Effect>) {
    let now = ws.clock();
    // nothing starts that is not on the disk, and nothing after somebody signed out
    if ws.access_ui.last_save != LastSave::Kept || ws.saving || ws.unreadable.is_some() || ws.login.shown() {
        return;
    }
    if ws.workspace.access.is_due(now) {
        know_drives(ws);
    }
    let (places, day) = (all_places(ws), sure_day(ws));
    let started = ws.workspace.next_access(&places, day, now);
    if !started.is_empty() {
        let systems = systems(ws);
        for start in started {
            let job = job(Job::Step { systems: systems.clone(), start: Box::new(start) });
            work(ws, "azworkspace-busy-access", job, out);
        }
    }
    let rested = ws.access_ui.unlogged.is_none_or(|at| now.abs_diff(at) >= LOG_AGAIN_SECS);
    if rested && !ws.access_ui.logging && !ws.workspace.access.log.is_empty() && ws.services.sample_dns.is_none() {
        ws.access_ui.logging = true;
        let job = job(Job::Log { dir: ws.dir.clone(), events: ws.workspace.access.log.clone() });
        work(ws, "azworkspace-busy-access", job, out);
    }
}

/// The work that follows an answer.
fn next_of(effects: Vec<Effect>, save: bool) -> Next {
    let mut next = Next { save: save || effects.contains(&Effect::Save), ..Next::default() };
    next.jobs.extend(effects.into_iter().filter_map(|e| if let Effect::Job(job) = e { Some(*job) } else { None }));
    next
}

/// The workspace was written, or could not be. `again`: it changed since, and the newer state is written next. The
/// steps start with the newest state on the disk: what is taken away is never something a restart forgets.
pub(crate) fn saved(ws: &mut Ws, result: Result<(), Words>, again: bool) -> Next {
    if let Err(why) = result {
        // the window says it in a line of its own until a save succeeds (`ws_frame`)
        ws.access_ui.last_save = LastSave::Failed { at: ws.clock(), why };
        return Next::nothing();
    }
    if again {
        return Next::nothing();
    }
    // a save that is tried again by itself opens no keyring: the steps then wait for the person, the file does not
    let may_start = match std::mem::take(&mut ws.access_ui.last_save) {
        LastSave::Kept => true,
        LastSave::Failed { .. } => ws.services.keys_ready(),
    };
    let mut out = Vec::new();
    if std::mem::take(&mut ws.access_ui.ready) && may_start {
        start(ws, &mut out);
        // somebody signed out in between: the timer goes on with the next sign-in
    }
    next_of(out, false)
}

/// Puts an answer into the window.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let now = ws.clock();
    let mut out = Vec::new();
    match answer {
        Answer::Looked { place, seen } => {
            ws.access_ui.looking = ws.access_ui.looking.saturating_sub(1);
            let mut back = false;
            let book = &ws.workspace.access;
            if let (Ok(found), false) = (&seen, book.gone.is_empty() && book.kept.is_empty()) {
                let (today, lists) = (sure_day(ws), ws.workspace.clone());
                back = ws.workspace.access.recheck(&|who, at| wanted_who(&lists, &lists.access, who, at, today), &|who| lists.person_who(who).is_some(), &place, found, now);
            }
            ws.access_ui.looks.insert(place, seen);
            if back {
                write(ws, &mut out);
            }
        }
        Answer::LooksDone => {
            ws.access_ui.looking = 0;
            // the length of a sign-in is compared with the rules after every look, not only when a rule changes
            let today = sure_day(ws);
            match ws.workspace.enforce(&ws.access_ui.looks, today, now) {
                Ok(true) => write(ws, &mut out),
                Ok(false) => {}
                Err(words) => ws.notice = Some(words),
            }
        }
        Answer::Stepped { job, step, mut came } => {
            let place = ws.workspace.access.job(&job).and_then(|j| j.steps.iter().find(|s| s.id == step)).and_then(|s| s.work.place().cloned());
            if let (Some(Place::DeployKeys { .. }), Came::Take(Ok(taken))) = (&place, &mut came) {
                for (old, mark) in std::mem::take(&mut taken.marks) {
                    crate::ws_access_keys::note(&mut ws.workspace.access, &old, &mark);
                }
            }
            // what is gone is taken out of what the place said before
            if let (Some(Ok(seen)), Came::Take(Ok(taken))) = (place.as_ref().and_then(|p| ws.access_ui.looks.get_mut(p)), &came) {
                seen.entries.retain(|e| !taken.gone.iter().any(|g| g.same(&e.item)));
            }
            if let (Some(place), Came::Look(Ok(seen))) = (&place, &came) {
                ws.access_ui.looks.insert(place.clone(), Ok(seen.clone()));
            }
            if let Came::Read { seen, .. } = &came {
                ws.access_ui.looks.extend(seen.iter().cloned());
            }
            ws.workspace.finish_access(&job, step, came, now);
            write(ws, &mut out);
        }
        Answer::StartedAgain { server, account, came } => {
            match &came {
                Ok(left) if left.is_empty() => {}
                Ok(left) => ws.notice = Some(Words::new("azworkspace-access-start-left").arg("names", left.join(", "))),
                Err(off) => ws.notice = Some(off.why.clone()),
            }
            let actor = ws.actor();
            ws.workspace.access.started_again(&server, &account, came, &actor, now);
            // one of the programs can write a key back that was taken away: the next tick looks at the servers, whenever the last look was
            ws.access_ui.looked_at = 0;
            write(ws, &mut out);
        }
        Answer::Heard(heard) => {
            keep_all(ws, heard);
            return next_of(out, true);
        }
        Answer::LogRead(page) => ws.access_ui.log = Some(page),
        Answer::Logged(result) => {
            ws.access_ui.logging = false;
            match result {
                Ok(seq) => {
                    ws.access_ui.unlogged = None;
                    ws.workspace.access.logged(seq);
                    return next_of(out, true);
                }
                Err(words) => {
                    ws.access_ui.unlogged = Some(now);
                    ws.notice = Some(words);
                }
            }
        }
    }
    next_of(out, false)
}

/// Whether a save that failed is to be tried again now. It needs no key and nobody signed in, and it disturbs no other work.
pub(crate) fn save_due(ws: &Ws, now: u64) -> bool {
    match &ws.access_ui.last_save {
        LastSave::Kept => false,
        LastSave::Failed { at, .. } => ws.services.sample_dns.is_none() && !ws.saving && now.abs_diff(*at) >= WRITE_AGAIN_SECS,
    }
}

/// Whether something is due by itself. The keyring is never opened for it: a server whose key is there
/// waits until the person did something that opens it.
pub(crate) fn due(ws: &Ws, now: u64) -> bool {
    if ws.services.sample_dns.is_some() || ws.onboarding_open || ws.login.shown() {
        return false;
    }
    // what is not on the disk comes first ([`save_due`])
    if ws.access_ui.last_save != LastSave::Kept || !ws.services.gate.is_open() {
        return false;
    }
    // an upgrade is only watched, for hours when there is much mail. Whoever has to go does not stay for it
    let watched = usize::from(ws.upgrade.step == crate::ws_upgrade::Step::Running);
    if ws.running > watched {
        return false;
    }
    let book = &ws.workspace.access;
    let looked = !ws.workspace.servers.is_empty() && now.saturating_sub(ws.access_ui.looked_at) >= LOOK_EVERY_SECS;
    let log = !book.log.is_empty() && ws.access_ui.unlogged.is_none_or(|at| now.abs_diff(at) >= LOG_AGAIN_SECS);
    // a day that waits for a person does not ask again and again
    let new_day = book.day != ws.today() && asked_day(ws).is_none();
    book.is_due(now) || log || new_day || looked
}

/// The question about the day, when there is one: a clock that was set right takes it away.
pub(crate) fn asked_day(ws: &Ws) -> Option<Jump> {
    ws.access_ui.jump.filter(|jump| jump.today == ws.today() && jump.today != ws.workspace.access.day)
}

/// The memberships that ended by today end, and what is due starts.
fn follow_the_day(ws: &mut Ws, places: &[Place], today: u32, now: u64, out: &mut Vec<Effect>) {
    ws.access_ui.jump = None;
    match ws.workspace.follow_days(&ws.access_ui.looks, places, today, now) {
        Ok(true) => write(ws, out),
        Ok(false) => start(ws, out),
        Err(words) => {
            ws.notice = Some(words);
            // the days wait, the open steps do not
            start(ws, out);
        }
    }
}

/// Whether the change from `before` to the workspace as it is now takes access away from somebody.
fn takes_away(ws: &Ws, before: &Workspace) -> bool {
    let (today, places) = (ws.today(), all_places(ws));
    let hours = |lists: &Workspace| plan_hours(lists, &lists.access, &ws.access_ui.looks, today);
    !plan_change((before, today), (&ws.workspace, today), &ws.access_ui.looks, &places).is_empty() || hours(&ws.workspace) != hours(before)
}

/// Does `change`. When it takes access away somewhere it is taken back first: the sheet says what goes
/// where, and `act` waits for its button.
pub(crate) fn guarded(ws: &mut Ws, act: Act, change: impl FnOnce(&mut Ws, &mut Vec<Effect>), out: &mut Vec<Effect>) {
    let before = (ws.workspace.clone(), ws.groups_ui.clone(), ws.sheet.clone(), ws.drafts.clone());
    let mut effects = Vec::new();
    change(ws, &mut effects);
    if ws.workspace == before.0 || !takes_away(ws, &before.0) {
        out.append(&mut effects);
    } else if ws.access_ui.confirmed {
        out.append(&mut effects);
        follow(ws, before.0, out);
    } else {
        ws.access_ui.after = Some(Box::new(std::mem::replace(&mut ws.workspace, before.0)));
        (ws.groups_ui, ws.drafts) = (before.1, before.3);
        ws.notice = None;
        ws.access_ui.pending = Some(Box::new(act));
        ws.sheet = Sheet::Groups(GroupSheet::Change);
    }
}

/// Makes the jobs of a change that was confirmed. A refusal goes back to `before`.
fn follow(ws: &mut Ws, before: Workspace, out: &mut Vec<Effect>) {
    let (actor, today, now, places) = (ws.actor(), ws.today(), ws.clock(), all_places(ws));
    match ws.workspace.follow_change(&before, &actor, &ws.access_ui.looks, &places, today, now) {
        Ok(0) => {}
        Ok(_) => write(ws, out),
        Err(words) => {
            ws.workspace = before;
            ws.notice = Some(words);
        }
    }
}

/// What the buttons do.
pub(crate) fn reduce(ws: &mut Ws, act: AccessAct, out: &mut Vec<Effect>) {
    let (actor, today, day, now) = (ws.actor(), ws.today(), sure_day(ws), ws.clock());
    match act {
        AccessAct::Look => look(ws, true, out),
        AccessAct::Successor(person) => ws.access_ui.successor = Some(person),
        AccessAct::Choose { items, stay } => {
            for item in items {
                ws.access_ui.choice.spare.retain(|s| !s.same(&item));
                ws.access_ui.decided.retain(|s| !s.same(&item));
                if stay {
                    ws.access_ui.choice.spare.push(item.clone());
                }
                ws.access_ui.decided.push(item);
            }
        }
        AccessAct::EndsAt { place, account, ends } => {
            let chosen = &mut ws.access_ui.choice.everything;
            chosen.retain(|(at, one)| !(*at == place && one.same(&account)));
            match ends {
                Ends::SessionsOfKey => {}
                Ends::EverythingOf(_) => chosen.push((place, account)),
            }
        }
        AccessAct::TakeStranger { person, place } => match ws.workspace.take_stranger(&person, &place, &ws.access_ui.looks, &actor, day, now) {
            Ok(_) => write(ws, out),
            Err(words) => ws.notice = Some(words),
        },
        AccessAct::Allow(job) => {
            ws.workspace.access.allow(&job, &actor, now);
            write(ws, out);
        }
        AccessAct::TakeForeign { job, step } => {
            ws.workspace.take_foreign(&job, step);
            write(ws, out);
        }
        AccessAct::AskRelease(address) => ws.access_ui.release = address,
        AccessAct::Remove(_) if ws.access_ui.looking > 0 => ws.notice = Some(Words::new("azworkspace-access-wait")),
        AccessAct::Remove(person) => {
            let name = person_name(ws, &person);
            let removal = Removal { person, successor: ws.access_ui.successor.clone(), choice: ws.access_ui.choice.clone() };
            let places = all_places(ws);
            let plan = plan_removal(&ws.workspace, &ws.workspace.access, &ws.access_ui.looks, &places, &removal.person, &removal.choice, now);
            if plan.is_ok_and(|p| undecided(ws, &p)) {
                ws.notice = Some(Words::new("azworkspace-access-foreign-decide"));
                return;
            }
            let c = GroupCtx { actor: &actor, today, limits: &ws.limits };
            match ws.workspace.remove_with_access(&c, &removal, &ws.access_ui.looks, &places, now) {
                Ok(job) => {
                    ws.notice = Some(Words::new("azworkspace-people-removed").arg("name", name));
                    ws.groups_ui.person = None;
                    ws.sheet = job.map_or(Sheet::None, |job| Sheet::Groups(GroupSheet::Access { job }));
                    write(ws, out);
                }
                Err(words) => ws.notice = Some(words),
            }
        }
        AccessAct::GoOn => {
            if let Some(act) = ws.access_ui.pending.take() {
                ws.access_ui.confirmed = true;
                ws.access_ui.after = None;
                ws.sheet = Sheet::None;
                out.extend(crate::ws_actions::reduce(ws, *act));
                ws.access_ui.confirmed = false;
            }
        }
        AccessAct::Again(job) => {
            ws.workspace.access.again(&job);
            write(ws, out);
        }
        AccessAct::Confirm { job, step } => match ws.workspace.access.confirm(&job, step, &actor, now) {
            Ok(()) => write(ws, out),
            Err(words) => ws.notice = Some(words),
        },
        AccessAct::AskOwner { place, item } => {
            let held = ws.workspace.access.holdings.iter().find(|h| h.place == place && h.item.same(&item)).cloned();
            ws.access_ui.owner = held.as_ref().map(|h| h.person.clone());
            ws.access_ui.device = held.map(|h| h.device).unwrap_or_default();
            ws.drafts.group_query.clear();
            ws.notice = None;
            ws.sheet = Sheet::Groups(GroupSheet::Owner { place, item });
        }
        AccessAct::PickOwner(person) => ws.access_ui.owner = Some(person),
        AccessAct::PickDevice(device) => ws.access_ui.device = device,
        AccessAct::SaveOwner => {
            let Sheet::Groups(GroupSheet::Owner { place, item }) = ws.sheet.clone() else { return };
            let (person, device) = (ws.access_ui.owner.clone().unwrap_or_default(), ws.access_ui.device.clone());
            match ws.workspace.access.assign(&place, item, &person, &device, &actor, now) {
                Ok(()) => {
                    ws.sheet = Sheet::None;
                    write(ws, out);
                }
                Err(words) => ws.notice = Some(words),
            }
        }
        AccessAct::Lost { person, device } => {
            if ws.access_ui.looking > 0 {
                ws.notice = Some(Words::new("azworkspace-access-wait"));
                return;
            }
            let places = all_places(ws);
            let sites = Sites { looks: &ws.access_ui.looks, places: &places, choice: &ws.access_ui.choice };
            if undecided(ws, &plan_lost(&ws.workspace, &person, &device, sites)) {
                ws.notice = Some(Words::new("azworkspace-access-keys-decide"));
                return;
            }
            let c = GroupCtx { actor: &actor, today, limits: &ws.limits };
            match ws.workspace.lose_device_at(&c, &person, &device, sites, now) {
                Ok(job) => {
                    ws.sheet = job.map_or(Sheet::None, |job| Sheet::Groups(GroupSheet::Access { job }));
                    write(ws, out);
                }
                Err(words) => ws.notice = Some(words),
            }
        }
        AccessAct::NewPassword(address) => {
            let Some(kept) = ws.workspace.access.kept(&address).cloned() else { return };
            let Some((local, domain)) = address.split_once('@') else { return };
            // a password given while a job still locks the mailbox would be gone at the next try
            if ws.workspace.access.is_locking(&address) {
                ws.notice = Some(Words::new("azworkspace-access-mailbox-open"));
                return;
            }
            // the job reads the server of the mailbox, not the person: the person is gone
            match ws_jobs::mailbox_job(ws, &kept.server, domain, local, Asked::NewPassword(Others::End)) {
                Some(_) if ws.password_runs => ws.notice = Some(Words::new("azworkspace-password-wait")),
                Some(job) => {
                    ws.password_runs = true;
                    work(ws, "azworkspace-busy-password", job, out);
                }
                None => ws.notice = Some(Words::new("azworkspace-access-server-unknown")),
            }
        }
        AccessAct::Release(address) => {
            ws.access_ui.release = None;
            ws.workspace.access.release(&address, &actor, now);
            out.push(Effect::Save);
        }
        AccessAct::StartAgain { server, account } => match ws.workspace.access.start_again(&server, &account) {
            Ok(()) => {
                let job = job(Job::StartAgain { systems: systems(ws), server, account });
                work(ws, "azworkspace-busy-access-start", job, out);
            }
            Err(words) => ws.notice = Some(words),
        },
        AccessAct::ShowLog => {
            ws.access_ui.log = None;
            ws.notice = None;
            ws.sheet = Sheet::Groups(GroupSheet::Log);
            let job = job(Job::ReadLog { dir: ws.dir.clone() });
            work(ws, "azworkspace-busy-access", job, out);
        }
        AccessAct::DayIsRight => {
            if asked_day(ws).is_some() {
                let places = all_places(ws);
                follow_the_day(ws, &places, today, now, out);
            }
        }
        AccessAct::Tick => {
            // what was decided is not on the disk yet: that comes before everything else
            if ws.access_ui.last_save != LastSave::Kept {
                write(ws, out);
                return;
            }
            let places = all_places(ws);
            match ws.workspace.day_step(&ws.access_ui.looks, &places, today) {
                DayStep::Follow => follow_the_day(ws, &places, today, now, out),
                DayStep::Ask { before, people } => {
                    // the open steps were decided before: they go on
                    ws.access_ui.jump = Some(Jump { before, today, people });
                    start(ws, out);
                }
            }
            if now.saturating_sub(ws.access_ui.looked_at) >= LOOK_EVERY_SECS {
                look(ws, true, out);
            }
        }
    }
}

/// A mailbox got a new password: when it is a kept one, the successor has it now. `ended`: what ended with the old password, for a mailbox that was there
/// before.
pub(crate) fn mailbox_made(ws: &mut Ws, address: &str, ended: Option<&EndedSignIns>) {
    let (actor, now) = (ws.actor(), ws.clock());
    ws.workspace.access.handed_over(address, &actor, now);
    // a lost device can have one of the sign-ins that stayed
    if ended.is_some_and(|ended| ended.kept == 0 && !ended.unsure && ended.open.is_empty()) {
        ws.workspace.access.sign_ins_ended(address, &actor, now);
    }
}

/// Whether something of the plan that may have been made for others was not decided on yet.
pub(crate) fn undecided(ws: &Ws, plan: &Plan) -> bool {
    plan.foreign.iter().any(|(_, e)| !ws.access_ui.decided.iter().any(|d| d.same(&e.item)))
}

/// Who is at a place of a group without being in it: the person and the place.
pub(crate) fn strangers_here(ws: &Ws) -> Vec<(String, Place)> {
    let open = |person: &str, place: &Place| ws.workspace.access.jobs.iter().filter(|j| j.person.eq_ignore_ascii_case(person)).flat_map(|j| &j.steps).any(|s| !s.is_done() && s.work.place() == Some(place));
    strangers(&ws.workspace, &ws.workspace.access, &ws.access_ui.looks, sure_day(ws))
        .into_iter()
        .filter_map(|(person, works)| Some((person, works.first()?.place()?.clone())))
        .filter(|(person, place)| !open(person, place))
        .collect()
}

/// Where the person of a job may still get in: the steps that are open, and the places that nobody could read at the end. A job whose places are not read
/// yet has one more, however many of its steps are done. The tasks outside the workspace are not among them ([`open_tasks`]).
pub(crate) fn open_ways(job: &azworkspace_core::access::Job) -> usize {
    let steps = job.open().iter().filter(|step| !step.is_task()).count() + job.unread().len();
    if steps == 0 && !job.is_read() {
        1
    } else {
        steps
    }
}

/// The tasks of a job that a person has to do at systems outside the workspace, without what ends by itself.
pub(crate) fn open_tasks(job: &azworkspace_core::access::Job) -> usize {
    use azworkspace_core::access::{Hand, Work};
    job.open().iter().filter(|step| step.is_task() && !matches!(step.work, Work::Hand(Hand::FileLinks { .. }))).count()
}

/// How much of a job is open: [`open_ways`] and [`open_tasks`].
pub(crate) fn open_steps(job: &azworkspace_core::access::Job) -> usize {
    open_ways(job) + open_tasks(job)
}

/// The lines for the overview: the question about the day, and one per person whose access is still open somewhere.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    let day = asked_day(ws).map(|jump| Line {
        id: "access:day".to_string(),
        level: Level::Warn,
        source: crate::ws_groups::date_year_words(jump.today),
        words: Words::new("azworkspace-access-day-line").arg("count", jump.people),
        fix: None,
        place: ws_lines::Place::People,
    });
    let open = ws
        .workspace
        .access
        .open_jobs()
        .into_iter()
        .filter(|job| open_steps(job) > 0)
        .map(|job| Line {
            id: format!("access:{}", job.id),
            level: Level::Warn,
            source: job.name.clone(),
            words: Words::new("azworkspace-access-line").arg("count", open_steps(job)),
            fix: None,
            place: ws_lines::Place::People,
        });
    day.into_iter().chain(open).collect()
}

/// The things at the places that belong to nobody the workspace knows.
pub(crate) fn unassigned(ws: &Ws) -> Vec<(Place, Ref)> {
    let book = &ws.workspace.access;
    ws.access_ui
        .looks
        .iter()
        .filter_map(|(place, seen)| seen.as_ref().ok().map(|seen| (place, seen)))
        .flat_map(|(place, seen)| seen.entries.iter().filter(|e| is_nobodys(&ws.workspace, book, place, e)).map(|e| (place.clone(), e.item.clone())))
        .collect()
}

#[cfg(test)]
#[path = "ws_access_test.rs"]
mod ws_access_test;
