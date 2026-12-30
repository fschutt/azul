//! The upgrade of the mail server, done from the Versions tab of the servers (design 9.10). The
//! card of the tab (`ws_versions`) says that a newer version is out. This file is the state of the
//! upgrade and what its buttons do; the sheet is `ws_upgrade_sheets`; the upgrade itself is one order
//! to the server, which works on by itself, and the app watches it (`azworkspace_core::mail_upgrade`).
//!
//! **What the buttons never do.**
//!
//! - Nothing is changed by looking.
//! - The press that starts an upgrade is on its own step: the list says what was found, the next
//!   step says what changes (the version, that incoming mail waits, where the copy is made, that
//!   the server goes back by itself when a step fails), and only its one button starts the work. A
//!   release whose notes ask to be read first needs a tick first.
//! - An upgrade that ended badly is never started again by the app.
//!
//! An upgrade that the app does not watch any more goes on. The next look finds it, and the sheet
//! shows its steps again.
//!
//! The progress of the steps is sent while the job runs. The answer at the end carries the steps
//! as well, so that a missed message changes nothing.

use azworkspace_core::{
    admin_model::Went,
    checks::Level,
    limits::Limits,
    mail_setup::{version_of, MailServer},
    mail_upgrade::{trouble_words, Finish, Last, Mark, Not, UpStep},
    server_orders::{
        program::{Answers, Program, Runs, Stand, Upgrade, Version},
        Seen,
    },
    timing::{CountingPace, Pace, SystemPace},
    upgrade::{self, UpgradeCard},
    words::{Outcome, Words},
};

use crate::{
    ws::{Services, Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_jobs::{self, Next, WsJob, WsResult},
    ws_orders::Way,
    ws_sign_out::Kind,
    ws_upgrade_sheets::UpSheet,
};

/// The folder on the server where the copies of the mail go.
pub(crate) static COPIES: &str = "/var/lib/azlin-root/mail";

/// Where the sheet is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Step {
    /// Nothing is open.
    #[default]
    Idle,
    /// The server is looked at.
    Looking,
    /// The list of what was found is shown.
    Listed,
    /// What changes is shown; one button starts the work.
    Confirm,
    /// Whether the data of earlier upgrades may be deleted.
    MayDelete,
    /// The server is at it.
    Running,
    /// The work ended (the way it ended is in [`UpUi::finish`]).
    Ended,
    /// The look said no, or the upgrade did not begin. The mail server is as it was.
    Failed(Words),
    /// The server is no longer watched, and goes on by itself.
    Lost(Words),
}

impl Step {
    /// What the state op calls the step.
    pub(crate) const fn name(&self) -> &'static str {
        match self {
            Step::Idle => "idle",
            Step::Looking => "looking",
            Step::Listed => "listed",
            Step::Confirm => "confirm",
            Step::MayDelete => "may-delete",
            Step::Running => "running",
            Step::Ended => "ended",
            Step::Failed(_) => "failed",
            Step::Lost(_) => "lost",
        }
    }
}

/// What the upgrade sheet knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UpUi {
    /// The id of the server the sheet is about.
    pub(crate) server: String,
    pub(crate) step: Step,
    /// What the look found.
    pub(crate) stand: Option<Stand>,
    /// The version the upgrade goes to: the approved one.
    pub(crate) target: Option<Version>,
    /// The notes of the new release ask to be read first (it needs a tick).
    pub(crate) notes_first: bool,
    /// "I read the notes" is ticked.
    pub(crate) ticked: bool,
    /// The steps of the work and how each one went.
    pub(crate) steps: Vec<(UpStep, Mark)>,
    pub(crate) finish: Option<Finish>,
    /// The servers where an upgrade was begun and nobody saw its end.
    pub(crate) pending: Vec<String>,
}

impl UpUi {
    /// The upgrade of `server` is running.
    pub(crate) fn runs_on(&self, server: &str) -> bool {
        self.server == server && self.step == Step::Running
    }
}

/// A button of the upgrade.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum UpAct {
    /// "Upgrade" or "Look at the server" on the card of a server: the sheet opens and looks.
    Open(String),
    /// The sheet of an upgrade that runs opens again.
    Show,
    /// "Look again".
    Look,
    /// From the list to the step that says what changes.
    Ask,
    /// "I read the notes".
    Tick,
    /// The one button that starts the work.
    Go,
    /// "Delete" beside the data of earlier upgrades: the sheet asks first.
    AskDelete,
    /// The yes to it.
    Delete,
    /// From a step that asks back to the list.
    BackToList,
    /// The sheet shuts.
    Close,
}

/// The act of a button.
pub(crate) fn act(act: UpAct) -> Act {
    Act::Upgrade(act)
}

// ---- what the window knows ----

/// The card of the server as the Versions tab computes it; `None` before a look at the versions.
pub(crate) fn card_of(ws: &Ws, server: &str) -> Option<UpgradeCard> {
    let look = ws.versions.iter().find(|look| look.server == server)?;
    let facts = look.facts.as_ref().ok()?;
    let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(i64::MAX);
    Some(upgrade::card(&crate::ws_versions::refresh_of(&ws.releases), &ws.services.approved, Some(facts), now, false))
}

/// The version that `stand` goes to: the approved one, unless the server has a newer one (the app never goes to an older
/// version: the data may not fit it).
fn target_of(ws: &Ws, stand: &Stand) -> Option<Version> {
    let Program::Is(current) = stand.program else { return None };
    version_of(&ws.services.approved.release.stalwart).ok().filter(|approved| *approved >= current)
}

/// One line of the list of what was looked at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) id: &'static str,
    pub(crate) level: Level,
    pub(crate) words: Words,
}

/// What the look found, as lines. A line that is red keeps the upgrade from starting.
pub(crate) fn rows(up: &UpUi) -> Vec<Row> {
    let Some(stand) = &up.stand else { return Vec::new() };
    let row = |id: &'static str, level: Level, words: Words| Row { id, level, words };
    let mut out = vec![row("answers", Level::Ok, Words::new("azworkspace-upgrade-row-answers"))];
    let from = match stand.program {
        Program::Is(version) => {
            out.push(row("from", Level::Ok, Words::new("azworkspace-upgrade-row-from").arg("release", version)));
            Some(version)
        }
        Program::None | Program::Other | Program::NotKnown => {
            out.push(row("from", Level::Fail, Words::new("azworkspace-upgrade-no-install")));
            None
        }
    };
    out.push(match up.target {
        Some(target) if Some(target) == from => row("to", Level::Fail, Words::new("azworkspace-upgrade-same").arg("version", target)),
        Some(target) => row("to", Level::Ok, Words::new("azworkspace-upgrade-row-to").arg("release", target)),
        None => row("to", Level::Fail, Words::new("azworkspace-upgrade-row-no-newest")),
    });
    // the server compares the new version with the old one, so the old one has to work
    if stand.runs != Seen::Known(Runs::Yes) || stand.answers == Answers::No {
        out.push(row("runs", Level::Fail, Words::new("azworkspace-upgrade-unhealthy")));
    }
    match &stand.upgrade {
        Upgrade::None | Upgrade::Done { .. } => {}
        Upgrade::Works { .. } => out.push(row("last", Level::Fail, Words::new("azworkspace-upgrade-card-running"))),
        Upgrade::WentBack { to, why, .. } => {
            out.push(row("last", Level::Warn, Words::new("azworkspace-upgrade-row-went-back").arg("release", to)));
            out.extend(why.first().map(|trouble| row("last-why", Level::Warn, trouble_words(trouble))));
        }
        Upgrade::NotKnown => out.push(row("last", Level::Fail, Words::new("azworkspace-upgrade-marker-unreadable"))),
    }
    out.extend(old_data(stand).map(|bytes| row("old-data", Level::Ok, Words::new("azworkspace-upgrade-row-old-data").arg("size", azlin_sdt::limits::bytes_text(bytes)))));
    out.push(row("backup", Level::Ok, Words::new("azworkspace-upgrade-row-backup").arg("path", COPIES)));
    out
}

/// How much earlier upgrades left on the server. `None`: nothing, or the server does not say.
fn old_data(stand: &Stand) -> Option<u64> {
    match stand.old_data {
        Seen::Known(bytes) if bytes > 0 => Some(bytes),
        Seen::Known(_) | Seen::NotKnown => None,
    }
}

/// The upgrade can start: nothing on the list is red.
pub(crate) fn can_start(up: &UpUi) -> bool {
    up.stand.is_some() && rows(up).iter().all(|row| row.level != Level::Fail)
}

// ---- the work ----

/// The mail server that a piece of work is about.
#[derive(Clone)]
pub(crate) struct Of {
    server: String,
    way: Way,
    domain: String,
    services: Services,
}

impl Of {
    /// `None`: the app has no key for the server, or nobody confirmed its code.
    fn new(ws: &Ws, server: &str) -> Option<Of> {
        ws.workspace.server(server)?.host_key.as_ref()?;
        Some(Of { server: server.to_string(), way: Way::to(ws, server)?, domain: ws_jobs::mail_domain_of(ws, server)?, services: ws.services_for(server) })
    }
}

/// One piece of work.
#[derive(Clone)]
pub(crate) enum Job {
    /// How the server stands. Changes nothing.
    Look(Of),
    /// Begins the upgrade to this version and watches it. The app never repeats it.
    Run(Of, Version),
    /// Watches an upgrade that the server is at.
    Watch(Of),
    /// Deletes the data of earlier upgrades and looks again.
    Delete(Of),
}

impl Job {
    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match self {
            Job::Look(_) | Job::Watch(_) => Kind::Looks,
            Job::Run(..) | Job::Delete(_) => Kind::Changes,
        }
    }
}

/// What a job found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Looked { server: String, result: Outcome<Box<Stand>> },
    /// The data of earlier upgrades are deleted, and how the server stands now.
    Deleted { server: String, result: Outcome<Outcome<Box<Stand>>> },
    /// A step began, ended or failed (sent while the job still runs).
    Step { server: String, step: UpStep, mark: Mark },
    /// The work ended, with the steps as they went.
    Ended { server: String, steps: Vec<(UpStep, Mark)>, result: Result<Finish, Not> },
}

/// Keeps how `step` went: the mark of a step that is in the list is replaced.
fn put(steps: &mut Vec<(UpStep, Mark)>, step: UpStep, mark: Mark) {
    match steps.iter_mut().find(|(known, _)| *known == step) {
        Some(entry) => entry.1 = mark,
        None => steps.push((step, mark)),
    }
}

/// Runs `job`. Blocking. `emit` is handed each step as it begins and ends, and what the server said of itself.
pub(crate) fn run(job: Job, limits: &Limits, emit: &mut dyn FnMut(WsResult)) -> Answer {
    let (of, to) = match job {
        Job::Look(of) => {
            let result = ws_jobs::with_mail(&of.services, &of.way, &of.domain, limits, |mail| mail.look()).map(Box::new);
            of.way.tell(emit);
            return Answer::Looked { server: of.server, result };
        }
        Job::Delete(of) => {
            let result = ws_jobs::with_mail(&of.services, &of.way, &of.domain, limits, |mail| mail.delete_old_data().map(|()| mail.look().map(Box::new)));
            of.way.tell(emit);
            return Answer::Deleted { server: of.server, result };
        }
        Job::Run(of, to) => (of, Some(to)),
        Job::Watch(of) => (of, None),
    };
    let mut steps: Vec<(UpStep, Mark)> = Vec::new();
    let mut on_step = |step: UpStep, mark: Mark| {
        put(&mut steps, step, mark.clone());
        // the upgrade may take an hour, and the numbers of the orders rise with every look
        of.way.tell(emit);
        emit(WsResult::Upgrade(Box::new(Answer::Step { server: of.server.clone(), step, mark })));
    };
    // a sample run waits for nothing
    let pace: &dyn Pace = if of.services.is_real() { &SystemPace } else { &CountingPace::default() };
    let result = ws_jobs::with_mail(&of.services, &of.way, &of.domain, limits, |mail: &MailServer<'_>| {
        Ok(match to {
            Some(to) => mail.upgrade(to, pace, &mut on_step),
            None => mail.watch_upgrade(pace, &mut on_step).map_err(Not::Watched),
        })
    });
    of.way.tell(emit);
    let result = result.unwrap_or_else(|words| Err(if to.is_some() { Not::Begun(words) } else { Not::Watched(words) }));
    Answer::Ended { server: of.server, steps, result }
}

/// Puts an answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    match answer {
        Answer::Looked { server, result } => {
            if ws.upgrade.server != server || ws.upgrade.step != Step::Looking {
                return Next::default();
            }
            match result {
                Ok(stand) => {
                    let last = Last::of(&stand);
                    ws.upgrade.target = target_of(ws, &stand);
                    ws.upgrade.stand = Some(*stand);
                    if last == Last::Works {
                        // begun from here or by somebody else: its steps are shown from where it is now
                        return match Of::new(ws, &server) {
                            Some(of) => {
                                ws.upgrade.step = Step::Running;
                                ws.upgrade.steps = vec![(UpStep::Fetch, Mark::Done)];
                                Next { jobs: vec![WsJob::Upgrade(Box::new(Job::Watch(of)))], ..Next::default() }
                            }
                            None => {
                                ws.upgrade.step = Step::Failed(Words::new("azworkspace-upgrade-no-key"));
                                Next::default()
                            }
                        };
                    }
                    ws.upgrade.pending.retain(|id| *id != server);
                    ws.upgrade.step = Step::Listed;
                }
                Err(words) => ws.upgrade.step = Step::Failed(words),
            }
            Next::default()
        }
        Answer::Deleted { server, result } => {
            // it is a line of the server also when the sheet is gone
            let now = azul_appkit::update::unix_now();
            let (went, words) = match &result {
                Ok(_) => (Went::Well, Words::new("azworkspace-upgrade-old-data-gone")),
                Err(words) => (Went::Wrong, words.clone()),
            };
            ws.workspace.note_done(&server, now, went, words);
            let next = apply(ws, Answer::Looked { server, result: result.and_then(|stand| stand) });
            Next { save: true, ..next }
        }
        Answer::Step { server, step, mark } => {
            if ws.upgrade.server == server && ws.upgrade.step == Step::Running {
                put(&mut ws.upgrade.steps, step, mark);
            }
            Next::default()
        }
        Answer::Ended { server, steps, result } => {
            if ws.upgrade.server != server || ws.upgrade.step != Step::Running {
                return Next::default();
            }
            for (step, mark) in steps {
                put(&mut ws.upgrade.steps, step, mark);
            }
            let mut next = Next::default();
            match result {
                Ok(finish) => {
                    ws.upgrade.pending.retain(|id| *id != server);
                    if let Some(first) = finish.lines().into_iter().next() {
                        let went = match finish {
                            Finish::Upgraded { .. } => Went::Well,
                            Finish::WentBack { .. } => Went::Wrong,
                        };
                        ws.workspace.note_done(&server, azul_appkit::update::unix_now(), went, first);
                        next.save = true;
                    }
                    ws.upgrade.finish = Some(finish);
                    ws.upgrade.step = Step::Ended;
                    // the card reads the version that runs now
                    next.jobs.extend(ws_jobs::facts_job(ws, &server));
                }
                Err(Not::Watched(words)) => {
                    if !ws.upgrade.pending.contains(&server) {
                        ws.upgrade.pending.push(server);
                    }
                    ws.upgrade.step = Step::Lost(words);
                }
                Err(Not::Begun(words)) => ws.upgrade.step = Step::Failed(words),
            }
            next
        }
    }
}

// ---- the buttons ----

/// `act` on the state.
pub(crate) fn reduce(ws: &mut Ws, act: UpAct, out: &mut Vec<Effect>) {
    match act {
        UpAct::Open(server) => open(ws, &server, out),
        UpAct::Show => {
            if ws.upgrade.step != Step::Idle {
                ws.sheet = Sheet::Upgrade(UpSheet::Run);
            }
        }
        UpAct::Look => {
            let server = ws.upgrade.server.clone();
            if matches!(ws.upgrade.step, Step::Listed | Step::Failed(_) | Step::Lost(_) | Step::Ended) {
                open(ws, &server, out);
            }
        }
        UpAct::Ask => {
            if ws.upgrade.step == Step::Listed && can_start(&ws.upgrade) {
                ws.upgrade.ticked = false;
                ws.upgrade.step = Step::Confirm;
            }
        }
        UpAct::Tick => {
            if ws.upgrade.step == Step::Confirm {
                ws.upgrade.ticked = !ws.upgrade.ticked;
            }
        }
        UpAct::Go => go(ws, out),
        UpAct::AskDelete => {
            if ws.upgrade.step == Step::Listed && ws.upgrade.stand.as_ref().and_then(old_data).is_some() {
                ws.upgrade.step = Step::MayDelete;
            }
        }
        UpAct::Delete => {
            if ws.upgrade.step != Step::MayDelete {
                return;
            }
            let Some(of) = Of::new(ws, &ws.upgrade.server) else {
                ws.notice = Some(Words::new("azworkspace-upgrade-no-key"));
                return;
            };
            ws.upgrade.step = Step::Looking;
            work(ws, "azworkspace-upgrade-busy-delete", WsJob::Upgrade(Box::new(Job::Delete(of))), out);
        }
        UpAct::BackToList => {
            if matches!(ws.upgrade.step, Step::Confirm | Step::MayDelete) {
                ws.upgrade.step = Step::Listed;
            }
        }
        UpAct::Close => {
            ws.sheet = Sheet::None;
            if ws.upgrade.step != Step::Running {
                ws.upgrade.step = Step::Idle;
            }
        }
    }
}

/// The sheet opens and the server is looked at.
fn open(ws: &mut Ws, server: &str, out: &mut Vec<Effect>) {
    if ws.upgrade.step == Step::Running {
        // one upgrade at a time: the one that runs is shown
        ws.sheet = Sheet::Upgrade(UpSheet::Run);
        return;
    }
    let Some(of) = Of::new(ws, server) else {
        ws.notice = Some(Words::new("azworkspace-upgrade-no-key"));
        return;
    };
    let notes_first = card_of(ws, server).is_some_and(|card| card.needs_tick);
    let pending = std::mem::take(&mut ws.upgrade.pending);
    ws.upgrade = UpUi { server: server.to_string(), step: Step::Looking, notes_first, pending, ..UpUi::default() };
    ws.sheet = Sheet::Upgrade(UpSheet::Run);
    let job = WsJob::Upgrade(Box::new(Job::Look(of)));
    work(ws, "azworkspace-upgrade-busy-look", job, out);
}

/// The button of the step that says what changes: the work starts, once.
fn go(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.upgrade.step != Step::Confirm {
        return;
    }
    if ws.upgrade.notes_first && !ws.upgrade.ticked {
        ws.notice = Some(Words::new("azworkspace-upgrade-tick-first"));
        return;
    }
    let (Some(of), Some(to)) = (Of::new(ws, &ws.upgrade.server), ws.upgrade.target) else {
        ws.notice = Some(Words::new("azworkspace-upgrade-no-key"));
        return;
    };
    // the step changes before the job goes: a second press finds the work running and does nothing
    ws.upgrade.step = Step::Running;
    ws.upgrade.steps.clear();
    ws.upgrade.finish = None;
    work(ws, "azworkspace-upgrade-busy-run", WsJob::Upgrade(Box::new(Job::Run(of, to))), out);
}

#[cfg(test)]
#[path = "ws_upgrade_test.rs"]
mod ws_upgrade_test;
