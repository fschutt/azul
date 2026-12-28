//! The upgrade of the mail server, done from the Versions tab of the servers (design 9.10). The
//! card of the tab (`ws_versions`) says that a newer version is out. This file is the state of the
//! upgrade and what its buttons do; the sheet is `ws_upgrade_sheets`; the steps themselves, each one
//! a script on the server, are `azworkspace_core::upgrade_run`.
//!
//! **What the buttons never do.**
//!
//! - Nothing is changed by looking. The look at the server (the list of what is checked before)
//!   runs scripts that only read.
//! - The press that starts an upgrade is on its own step: the list says what was found, the next
//!   step says what changes (the version, that incoming mail waits, where the copy is made, that
//!   the app goes back by itself when a step fails, that it does not try again), and only its one
//!   button starts the work. A release whose notes ask to be read first needs a tick first.
//! - A step that was started is never started again by the app. After a failure the user looks at
//!   the server again and decides.
//! - "Roll back" and "Continue" of an upgrade that was begun and not ended are each on a step of
//!   their own with their explanation.
//!
//! The progress of the steps is sent while the job runs. The answer at the end carries the steps
//! as well, so that a missed message changes nothing.

use azworkspace_core::{
    admin_model::Went,
    checks::Level,
    limits::Limits,
    mail_check::{Account, Checked, MailCheck, Names},
    mail_check_fake::GoodNames,
    mail_names::SystemNames,
    ssh::Target,
    stalwart_plan::{Release, Secret, Spec},
    stalwart_ssh::Event,
    upgrade::{self, UpgradeCard},
    upgrade_run::{dir_of, release_of_dir, Finish, Marker, Preflight, UpStep, Upgrade, BACKUP_ROOT},
    words::Words,
};

use crate::{
    ws::{Services, Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_jobs::{self, Next, WsJob},
    ws_sign_out::Kind,
    ws_upgrade_sheets::UpSheet,
};

/// What an upgrade does: the upgrade itself, the rest of one that was begun, or the way back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    Upgrade,
    Resume,
    Back,
}

impl Plan {
    /// What the state op calls the plan.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Plan::Upgrade => "upgrade",
            Plan::Resume => "resume",
            Plan::Back => "back",
        }
    }
}

/// How a step of the work is going.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    Running,
    Done,
    Failed(Words),
}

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
    Confirm(Plan),
    /// The work runs.
    Running(Plan),
    /// The work ended (the way it ended is in [`UpUi::finish`]).
    Ended(Plan),
    /// The look, or the first step, said no. Nothing was changed.
    Failed(Words),
    /// The connection broke after the first change. The marker may be on the server.
    Lost(Words),
}

impl Step {
    /// What the state op calls the step.
    pub(crate) fn name(&self) -> String {
        match self {
            Step::Idle => "idle".to_string(),
            Step::Looking => "looking".to_string(),
            Step::Listed => "listed".to_string(),
            Step::Confirm(plan) => format!("confirm-{}", plan.name()),
            Step::Running(plan) => format!("running-{}", plan.name()),
            Step::Ended(plan) => format!("ended-{}", plan.name()),
            Step::Failed(_) => "failed".to_string(),
            Step::Lost(_) => "lost".to_string(),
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
    pub(crate) pre: Option<Preflight>,
    /// The release the upgrade goes to: the approved one.
    pub(crate) target: Option<Release>,
    /// The notes of the new release ask to be read first (it needs a tick).
    pub(crate) notes_first: bool,
    /// "I read the notes" is ticked.
    pub(crate) ticked: bool,
    /// The steps of the work and how each one went.
    pub(crate) steps: Vec<(UpStep, Mark)>,
    pub(crate) finish: Option<Finish>,
    /// The servers where an upgrade was begun and may not be ended.
    pub(crate) pending: Vec<String>,
    /// "Test mail": the last one of each server.
    pub(crate) checks: Vec<(String, Tested)>,
}

/// How the test of the mail of a server is going.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Tested {
    Running,
    Done { at: u64, result: Result<Checked, Words> },
}

impl UpUi {
    /// The upgrade of `server` is running.
    pub(crate) fn runs_on(&self, server: &str) -> bool {
        self.server == server && matches!(self.step, Step::Running(_))
    }

    /// The test of the mail of `server`.
    pub(crate) fn check_of(&self, server: &str) -> Option<&Tested> {
        self.checks.iter().find(|(id, _)| id == server).map(|(_, tested)| tested)
    }

    fn put_check(&mut self, server: &str, tested: Tested) {
        self.checks.retain(|(id, _)| id != server);
        self.checks.push((server.to_string(), tested));
    }

    /// The marker the look found on the server of the sheet.
    pub(crate) fn marker(&self) -> Option<&Marker> {
        self.pre.as_ref().and_then(|pre| pre.marker.as_ref())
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
    Ask(Plan),
    /// "I read the notes".
    Tick,
    /// The one button that starts the work.
    Go,
    /// From the step that says what changes back to the list.
    BackToList,
    /// The sheet shuts.
    Close,
    /// "Test mail" of a server.
    Test(String),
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

/// The release a server with `pre` goes to: the approved one, unless the server has a newer one (the app never goes to an older
/// version: the data may not fit it).
pub(crate) fn newest_for(approved: &Release, pre: &Preflight) -> Option<Release> {
    let current = release_of_dir(&pre.current)?;
    let both = |release: &Release| (upgrade::parse_version(&release.stalwart), upgrade::parse_version(&release.cli));
    (both(approved) >= both(&current)).then(|| approved.clone())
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
    let Some(pre) = &up.pre else { return Vec::new() };
    let row = |id: &'static str, level: Level, words: Words| Row { id, level, words };
    let mut out = vec![row("answers", Level::Ok, Words::new("azworkspace-upgrade-row-answers"))];
    match release_of_dir(&pre.current) {
        Some(release) => out.push(row("from", Level::Ok, Words::new("azworkspace-upgrade-row-from").arg("release", &release.stalwart))),
        None => out.push(row("from", Level::Fail, Words::new("azworkspace-upgrade-no-install"))),
    }
    out.push(match &up.target {
        Some(target) if dir_of(target) == pre.current => row("to", Level::Fail, Words::new("azworkspace-upgrade-same").arg("version", &target.stalwart)),
        Some(target) => row("to", Level::Ok, Words::new("azworkspace-upgrade-row-to").arg("release", &target.stalwart)),
        None => row("to", Level::Fail, Words::new("azworkspace-upgrade-row-no-newest")),
    });
    if let Some(words) = pre.place_problem() {
        out.push(row("place", Level::Fail, words));
    }
    out.push(match pre.space_problem() {
        Some(words) => row("space", Level::Fail, words),
        None => {
            let (need_backup, need_opt) = pre.needed_kb();
            let (need, free) = if pre.same_fs { (need_backup + need_opt, pre.free_backup_kb) } else { (need_backup.max(need_opt), pre.free_backup_kb.min(pre.free_opt_kb)) };
            row("space", Level::Ok, Words::new("azworkspace-upgrade-row-space").arg("need_mb", need / 1024).arg("free_mb", free / 1024))
        }
    });
    out.push(row("backup", Level::Ok, Words::new("azworkspace-upgrade-row-backup").arg("path", format!("{BACKUP_ROOT}/{}", pre.current))));
    out.push(if pre.firewall == "none" {
        row("hold", Level::Warn, Words::new("azworkspace-upgrade-row-hold-none"))
    } else {
        row("hold", Level::Ok, Words::new("azworkspace-upgrade-row-hold").arg("firewall", &pre.firewall))
    });
    out.push(if pre.marker.is_some() { row("marker", Level::Fail, Words::new("azworkspace-upgrade-unfinished")) } else { row("marker", Level::Ok, Words::new("azworkspace-upgrade-row-clean")) });
    out
}

/// The upgrade can start: nothing on the list is red.
pub(crate) fn can_start(up: &UpUi) -> bool {
    up.pre.is_some() && rows(up).iter().all(|row| row.level != Level::Fail)
}

// ---- the work ----

/// One piece of work.
#[derive(Clone)]
pub(crate) enum Job {
    /// Look at the server: the marker, the version that runs, the room, the firewall. Changes nothing.
    Look { server: String, target: Target, services: Services },
    /// Do `plan`. The one call that changes the server; it is never repeated by the app.
    Run { plan: Plan, server: String, target: Target, domain: String, release: Release, addresses: Vec<String>, services: Services },
    /// Try the mail. Two test mailboxes are on the server while it runs.
    Test { server: String, target: Target, domain: String, addresses: Vec<String>, services: Services },
}

/// The addresses of the mailboxes whose mail is on `server`.
fn addresses_at(ws: &Ws, server: &str) -> Vec<String> {
    let mails = ws.workspace.people.iter().filter(|person| person.has_mailbox()).filter_map(|person| person.mail.as_ref());
    mails.filter(|mail| mail.domain.name().and_then(|domain| ws_jobs::mail_server_of(ws, domain)).as_deref() == Some(server)).filter_map(|mail| mail.address()).map(|address| address.to_ascii_lowercase()).collect()
}

/// The mailboxes whose password AzMail keeps on this computer. One that cannot be read is one that is not here.
fn accounts_here(services: &Services, addresses: &[String]) -> Vec<Account> {
    let password = |address: &String| services.keyring.get(&azmail_core::account::keyring_key(address)).ok().flatten().filter(|text| !text.is_empty());
    addresses.iter().filter_map(|address| Some(Account { address: address.clone(), password: Secret::from_string(password(address)?) })).collect()
}

impl Job {
    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match self {
            Job::Look { .. } => Kind::Looks,
            Job::Run { .. } | Job::Test { .. } => Kind::Changes,
        }
    }
}

/// What a job found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Looked { server: String, result: Result<Box<Preflight>, Words> },
    /// A step began, ended or failed (sent while the job still runs).
    Step { server: String, step: UpStep, mark: Mark },
    /// The work ended, with the steps as they went.
    Ended { server: String, plan: Plan, steps: Vec<(UpStep, Mark)>, result: Result<Box<Finish>, Words> },
    Tested { server: String, result: Result<Box<Checked>, Words> },
}

/// Keeps how `step` went: the mark of a step that is in the list is replaced.
fn put(steps: &mut Vec<(UpStep, Mark)>, step: UpStep, mark: Mark) {
    match steps.iter_mut().find(|(known, _)| *known == step) {
        Some(entry) => entry.1 = mark,
        None => steps.push((step, mark)),
    }
}

/// Runs `job`. Blocking. `emit` is handed each step as it begins and ends.
pub(crate) fn run(job: Job, limits: &Limits, emit: &mut dyn FnMut(Answer)) -> Answer {
    match job {
        Job::Look { server, target, services } => {
            let up = Upgrade::new(services.ssh.as_ref(), &target, services.reach.as_ref(), limits);
            let result = up.preflight().map(Box::new);
            Answer::Looked { server, result }
        }
        Job::Test { server, target, domain, addresses, services } => {
            let accounts = accounts_here(&services, &addresses);
            let result = Spec::approved(&domain, &services.approved, limits).and_then(|spec| {
                let names = names(&services);
                let check = MailCheck { ssh: services.ssh.as_ref(), target: &target, reach: services.reach.as_ref(), names: names.as_ref(), domain: &spec.domain, mail_host: &spec.mail_host, accounts: &accounts, mailboxes: addresses.len(), limits };
                check.run().map(Box::new)
            });
            Answer::Tested { server, result }
        }
        Job::Run { plan, server, target, domain, release, addresses, services } => {
            let accounts = accounts_here(&services, &addresses);
            let names = names(&services);
            let mut steps: Vec<(UpStep, Mark)> = Vec::new();
            let result = Spec::of(&domain, release, &services.approved, limits)
                .and_then(|spec| {
                    let check = MailCheck { ssh: services.ssh.as_ref(), target: &target, reach: services.reach.as_ref(), names: names.as_ref(), domain: &spec.domain, mail_host: &spec.mail_host, accounts: &accounts, mailboxes: addresses.len(), limits };
                    let up = Upgrade::new(services.ssh.as_ref(), &target, services.reach.as_ref(), limits).with_mail(check);
                    let mut on_step = |step: UpStep, event: &Event| {
                        let mark = match event {
                            Event::Started => Mark::Running,
                            Event::Done(_) => Mark::Done,
                            Event::Failed(words) => Mark::Failed(words.clone()),
                        };
                        put(&mut steps, step, mark.clone());
                        emit(Answer::Step { server: server.clone(), step, mark });
                    };
                    match plan {
                        Plan::Upgrade => up.run(&spec, &mut on_step),
                        Plan::Resume => up.resume(&spec, &mut on_step),
                        Plan::Back => up.go_back(&spec, &mut on_step),
                    }
                })
                .map(Box::new);
            Answer::Ended { server, plan, steps, result }
        }
    }
}

/// DNS as the check asks it: the one of this computer, or the one of a sample run, which has every record.
fn names(services: &Services) -> Box<dyn Names> {
    if services.sample_dns.is_some() { Box::new(GoodNames) } else { Box::new(SystemNames) }
}

/// Puts an answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    match answer {
        Answer::Looked { server, result } => {
            if ws.upgrade.server != server || ws.upgrade.step != Step::Looking {
                return Next::default();
            }
            match result {
                Ok(pre) => {
                    ws.upgrade.target = newest_for(&ws.services.approved.release, &pre);
                    if pre.marker.is_some() {
                        if !ws.upgrade.pending.contains(&server) {
                            ws.upgrade.pending.push(server);
                        }
                    } else {
                        ws.upgrade.pending.retain(|id| *id != server);
                    }
                    ws.upgrade.pre = Some(*pre);
                    ws.upgrade.step = Step::Listed;
                }
                Err(words) => ws.upgrade.step = Step::Failed(words),
            }
            Next::default()
        }
        Answer::Step { server, step, mark } => {
            if ws.upgrade.server == server && matches!(ws.upgrade.step, Step::Running(_)) {
                put(&mut ws.upgrade.steps, step, mark);
            }
            Next::default()
        }
        Answer::Tested { server, result } => {
            let words = match &result {
                Ok(checked) if checked.works() => Words::new("azworkspace-mailcheck-works"),
                Ok(_) => Words::new("azworkspace-mailcheck-broken"),
                Err(why) => why.clone(),
            };
            let at = azul_appkit::update::unix_now();
            ws.log(at, words);
            ws.upgrade.put_check(&server, Tested::Done { at, result: result.map(|checked| *checked) });
            Next::default()
        }
        Answer::Ended { server, plan, steps, result } => {
            if ws.upgrade.server != server || ws.upgrade.step != Step::Running(plan) {
                return Next::default();
            }
            let began = steps.iter().any(|(step, _)| !matches!(step, UpStep::Preflight | UpStep::MailBefore));
            ws.upgrade.steps = steps;
            let mut next = Next::default();
            match result {
                Ok(finish) => {
                    if finish.server_runs() {
                        ws.upgrade.pending.retain(|id| *id != server);
                    } else if !ws.upgrade.pending.contains(&server) {
                        ws.upgrade.pending.push(server.clone());
                    }
                    if let Some(first) = finish.lines().into_iter().next() {
                        let went = match *finish {
                            Finish::Upgraded { .. } => Went::Well,
                            Finish::RolledBack { .. } | Finish::RollbackFailed { .. } | Finish::Undecided { .. } => Went::Wrong,
                        };
                        ws.workspace.note_done(&server, azul_appkit::update::unix_now(), went, first);
                        next.save = true;
                    }
                    ws.upgrade.finish = Some(*finish);
                    ws.upgrade.step = Step::Ended(plan);
                    // the card reads the version that runs now
                    next.jobs.extend(ws_jobs::facts_job(ws, &server));
                }
                Err(words) if began => {
                    if !ws.upgrade.pending.contains(&server) {
                        ws.upgrade.pending.push(server);
                    }
                    ws.upgrade.step = Step::Lost(words);
                }
                Err(words) => ws.upgrade.step = Step::Failed(words),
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
            if matches!(ws.upgrade.step, Step::Listed | Step::Failed(_) | Step::Lost(_) | Step::Ended(_)) {
                open(ws, &server, out);
            }
        }
        UpAct::Ask(plan) => ask(ws, plan),
        UpAct::Tick => {
            if ws.upgrade.step == Step::Confirm(Plan::Upgrade) {
                ws.upgrade.ticked = !ws.upgrade.ticked;
            }
        }
        UpAct::Go => go(ws, out),
        UpAct::Test(server) => test(ws, &server, out),
        UpAct::BackToList => {
            if matches!(ws.upgrade.step, Step::Confirm(_)) {
                ws.upgrade.step = Step::Listed;
            }
        }
        UpAct::Close => {
            ws.sheet = Sheet::None;
            if !matches!(ws.upgrade.step, Step::Running(_)) {
                ws.upgrade.step = Step::Idle;
            }
        }
    }
}

/// The sheet opens and the server is looked at.
fn open(ws: &mut Ws, server: &str, out: &mut Vec<Effect>) {
    if matches!(ws.upgrade.step, Step::Running(_)) {
        // one upgrade at a time: the one that runs is shown
        ws.sheet = Sheet::Upgrade(UpSheet::Run);
        return;
    }
    let ready = ws.workspace.server(server).is_some_and(|entry| entry.host_key.is_some());
    let Some(target) = ws_jobs::target_of(ws, server).filter(|_| ready) else {
        ws.notice = Some(Words::new("azworkspace-upgrade-no-key"));
        return;
    };
    let notes_first = card_of(ws, server).is_some_and(|card| card.needs_tick);
    let (pending, checks) = (std::mem::take(&mut ws.upgrade.pending), std::mem::take(&mut ws.upgrade.checks));
    ws.upgrade = UpUi { server: server.to_string(), step: Step::Looking, notes_first, pending, checks, ..UpUi::default() };
    ws.sheet = Sheet::Upgrade(UpSheet::Run);
    let job = WsJob::Upgrade(Box::new(Job::Look { server: server.to_string(), target, services: ws.services_for(server) }));
    work(ws, "azworkspace-upgrade-busy-look", job, out);
}

/// From the list to the step that says what changes.
fn ask(ws: &mut Ws, plan: Plan) {
    if ws.upgrade.step != Step::Listed {
        return;
    }
    let possible = match plan {
        Plan::Upgrade => can_start(&ws.upgrade) && ws.upgrade.target.is_some(),
        Plan::Resume | Plan::Back => ws.upgrade.marker().is_some(),
    };
    if possible {
        ws.upgrade.ticked = false;
        ws.upgrade.step = Step::Confirm(plan);
    }
}

/// The button of the step that says what changes: the work starts, once.
fn go(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Step::Confirm(plan) = ws.upgrade.step else { return };
    if plan == Plan::Upgrade && ws.upgrade.notes_first && !ws.upgrade.ticked {
        ws.notice = Some(Words::new("azworkspace-upgrade-tick-first"));
        return;
    }
    let server = ws.upgrade.server.clone();
    let release = match plan {
        Plan::Upgrade => ws.upgrade.target.clone(),
        Plan::Resume | Plan::Back => Some(Release::default()),
    };
    let (Some(target), Some(domain), Some(release)) = (ws_jobs::target_of(ws, &server), ws_jobs::mail_domain_of(ws, &server), release) else {
        ws.notice = Some(Words::new("azworkspace-upgrade-no-key"));
        return;
    };
    // the step changes before the job goes: a second press finds the work running and does nothing
    ws.upgrade.step = Step::Running(plan);
    ws.upgrade.steps.clear();
    ws.upgrade.finish = None;
    let job = WsJob::Upgrade(Box::new(Job::Run { plan, server: server.clone(), target, domain, release, addresses: addresses_at(ws, &server), services: ws.services_for(&server) }));
    work(ws, "azworkspace-upgrade-busy-run", job, out);
}

/// "Test mail": once at a time for a server, and not while its mail server is exchanged.
fn test(ws: &mut Ws, server: &str, out: &mut Vec<Effect>) {
    if ws.upgrade.runs_on(server) || matches!(ws.upgrade.check_of(server), Some(Tested::Running)) {
        return;
    }
    let ready = ws.workspace.server(server).is_some_and(|entry| entry.host_key.is_some());
    let (Some(target), Some(domain)) = (ws_jobs::target_of(ws, server).filter(|_| ready), ws_jobs::mail_domain_of(ws, server)) else {
        ws.notice = Some(Words::new("azworkspace-upgrade-no-key"));
        return;
    };
    let job = Job::Test { server: server.to_string(), target, domain, addresses: addresses_at(ws, server), services: ws.services_for(server) };
    ws.upgrade.put_check(server, Tested::Running);
    work(ws, "azworkspace-mailcheck-busy", WsJob::Upgrade(Box::new(job)), out);
}

#[cfg(test)]
#[path = "ws_upgrade_test.rs"]
mod ws_upgrade_test;
