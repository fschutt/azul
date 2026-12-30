//! The copy of mail to the drive, set up from the app: what the user gives (the line of [`crate::ws_mail_copy`] and the folder of the drive on this
//! computer), the four steps that write it on the server, and what the buttons do.
//!
//! What was given is kept in the workspace ([`DriveSetup`]), without a secret. The program list is
//! the one the repository pins (`azlin-deliver/server-binaries.json`), built into the app. The
//! rules are the ones of the Sync tab.
//!
//! The four steps run in one job: the program, the lines of the domain (read back from the zone, not written), where the drive is, the rules. All but the
//! second are orders to the server ([`crate::ws_orders`]). When the lines are not all in the zone yet, the job stops there and says so. The user adds them on the Names page and runs the steps again.
//!
//! The key of the server comes in the same line. It waits in the memory until the four steps are done, goes to the server with an order of its own, and is
//! wiped here then ([`DriveUi::held`]). This computer keeps the last digits of the number under which the team has the server.

use std::path::Path;

use azworkspace_core::{
    admin_model::{Action, Install, StepStatus},
    advanced::{self, AdvancedRequest},
    dns_records::Expected,
    drive_setup::{self, DriveSetup},
    limits::cap_text,
    mail_setup::triple_of,
    server_files::{chosen_binary, ServerBinary},
    server_key::KeyNote,
    server_orders::drive::{Brought, Drive, Key, Rules},
    stalwart_flow::{run_storage, AppSteps, StorageRun},
    stalwart_plan::{StepId, StepState},
    stalwart_ssh::Event,
    words::{Outcome, Words},
    zone_net::CheckSource,
};

use crate::{
    ws::{Field, Services, Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_jobs::{self, Next, WsJob, WsResult},
    ws_nav::Section,
    ws_orders::Way,
    ws_sign_out::Kind,
};

/// The list of programs the repository pins: one entry of `azdrive` for each CPU, with its address
/// and its checksum. The app is built from the same tree, so the list and the sources agree.
const PINNED_LIST: &str = include_str!("../../../libs/deliver/server-binaries.json");

/// The longest bucket name (the storage's own limit is 63).
const BUCKET_MAX: usize = 63;

/// The longest region name.
const REGION_MAX: usize = 32;

/// The longest folder path.
const FOLDER_MAX: usize = 1024;

/// What a text field of the form is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DriveField {
    /// The line of `azdrive cloud mail-server`. It holds a key: in memory only, and it prints as `***`.
    Line,
    Folder,
    /// The bucket of a drive from before.
    Bucket,
    Region,
}

/// The texts typed in the form. Nothing of it is kept by typing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DriveDrafts {
    pub(crate) line: crate::ws_move_dns::KeyDraft,
    pub(crate) folder: String,
    pub(crate) bucket: String,
    pub(crate) region: String,
}

impl DriveDrafts {
    /// The draft of `field`.
    #[cfg(test)]
    pub(crate) fn get(&self, field: DriveField) -> &str {
        match field {
            DriveField::Line => &self.line.0,
            DriveField::Folder => &self.folder,
            DriveField::Bucket => &self.bucket,
            DriveField::Region => &self.region,
        }
    }

    /// Keeps `text` as the draft of `field`, cut to what the field may hold.
    pub(crate) fn set(&mut self, field: DriveField, text: &str) {
        let (slot, max) = match field {
            DriveField::Line => {
                // the text before is wiped
                self.line = crate::ws_move_dns::KeyDraft(cap_text(text, crate::ws_mail_copy::LINE_MAX, "azworkspace-limit-name").0);
                return;
            }
            DriveField::Folder => (&mut self.folder, FOLDER_MAX),
            DriveField::Bucket => (&mut self.bucket, BUCKET_MAX),
            DriveField::Region => (&mut self.region, REGION_MAX),
        };
        *slot = cap_text(text, max, "azworkspace-limit-name").0;
    }

    /// The form with what the workspace holds (the line is not shown again: an empty field keeps what came out of it).
    pub(crate) fn of(setup: &DriveSetup) -> DriveDrafts {
        DriveDrafts { bucket: setup.bucket.clone(), region: setup.region.clone(), folder: setup.folder.clone(), ..DriveDrafts::default() }
    }
}

/// The button that Enter in `field` presses.
pub(crate) fn enter(field: DriveField) -> Option<Act> {
    match field {
        DriveField::Line | DriveField::Folder | DriveField::Bucket | DriveField::Region => Some(act(DriveAct::Save)),
    }
}

/// What the window knows of the copy that the workspace file does not hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DriveUi {
    /// The last run stopped before the names: the lines of the domain are not all in the zone.
    pub(crate) waiting: bool,
    /// The address of the mailbox the question is about.
    pub(crate) back: Option<String>,
    /// The public key of the mail server, for the command on the other computer.
    pub(crate) sender: Option<crate::ws_mail_copy::Sender>,
    /// The key out of a pasted line, until the server has it. The lock of the window wipes it, and then the line has to be pasted again.
    pub(crate) held: Option<Key>,
}

/// The sheets over the Sync tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DriveSheet {
    /// The inputs of the steps.
    Form,
    /// The question before the inputs are forgotten.
    Remove,
    /// The question before the key is taken off the server.
    TakeKey,
    /// The question before a mailbox is brought back ([`DriveUi::back`] names it).
    BringBack,
}

/// What a sheet is called in the state op.
pub(crate) fn name(sheet: DriveSheet) -> &'static str {
    match sheet {
        DriveSheet::Form => "drive-form",
        DriveSheet::Remove => "drive-remove",
        DriveSheet::TakeKey => "drive-take-key",
        DriveSheet::BringBack => "drive-bring-back",
    }
}

/// A button of the card and its sheets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DriveAct {
    /// Opens a sheet.
    Sheet(DriveSheet),
    /// A sheet is left without a change.
    Back,
    /// Keeps the form after every field is checked.
    Save,
    /// Runs the four steps that are not done.
    Run,
    /// Forgets the inputs (after the question).
    Remove,
    /// Goes to the Names page of the mail domain.
    OpenNames,
    /// Asks the server for the public key with which it signs.
    AskSender,
    /// Copies the command for the other computer, with that key in it.
    CopyCommand,
    /// Takes the key off the server (after the question).
    TakeKey,
    /// Asks before the copies of this mailbox are put back into it.
    AskBack(String),
    /// Puts them back (after the question).
    BringBack,
    /// Tell the AzMail of the team where the mailboxes are, once more.
    Tell,
}

/// A button of the card as an action of the window.
pub(crate) fn act(act: DriveAct) -> Act {
    Act::Drive(act)
}

impl Ws {
    /// Whether the person who acts may set up the copy (what the model asks of them for servers).
    pub(crate) fn may_change_drive(&self) -> bool {
        self.actor_role().is_some_and(|role| role.allows(Action::ManageServers))
    }
}

// ---- the inputs ----

/// The id of the mail server.
pub(crate) fn mail_server_id(ws: &Ws) -> Option<String> {
    crate::ws_lines::mail_server(&ws.workspace).map(|s| s.id.clone())
}

/// The list of programs the app carries.
pub(crate) fn pinned_list() -> Outcome<Vec<ServerBinary>> {
    drive_setup::program_list(PINNED_LIST)
}

/// The folder as typed: empty, or a path that exists on this computer (a sample run does not look).
fn checked_folder(ws: &Ws, typed: &str) -> Outcome<String> {
    let folder = typed.trim();
    if folder.is_empty() {
        return Ok(String::new());
    }
    if folder.chars().count() > FOLDER_MAX || folder.chars().any(char::is_control) {
        return Err(Words::new("azworkspace-drive-folder-bad"));
    }
    if ws.services.sample_dns.is_none() && !Path::new(folder).is_dir() {
        return Err(Words::new("azworkspace-drive-folder-missing").arg("folder", folder));
    }
    Ok(folder.to_string())
}

/// What the form holds as the inputs, and the key of the server when a line was pasted. Without one the inputs of before stay.
fn setup_of(ws: &Ws) -> Outcome<(DriveSetup, Option<Key>)> {
    let form = &ws.drafts.drive;
    let (copy, key) = if form.line.0.trim().is_empty() {
        (ws.workspace.drive.copy.clone(), None)
    } else {
        let (copy, key) = crate::ws_mail_copy::read(&form.line.0)?;
        (Some(copy), Some(key))
    };
    let bucket = form.bucket.trim().to_string();
    let region = match form.region.trim() {
        _ if bucket.is_empty() => "",
        "" => "auto",
        region => region,
    };
    // another bucket has not been told the mailboxes
    let mail_told = if bucket == ws.workspace.drive.bucket { ws.workspace.drive.mail_told.clone() } else { String::new() };
    let folder = checked_folder(ws, &form.folder)?;
    Ok((DriveSetup { copy, region: region.to_string(), bucket, folder, upload: ws.workspace.drive.upload.clone(), mail_told }, key))
}

// ---- what a button does ----

/// Why the person who acts may not change the copy, if so.
pub(crate) fn refused(ws: &mut Ws) -> bool {
    if ws.may_change_drive() {
        return false;
    }
    ws.notice = Some(Words::new("azworkspace-drive-not-allowed"));
    true
}

fn open_sheet(ws: &mut Ws, sheet: DriveSheet) {
    ws.drafts.drive = if sheet == DriveSheet::Form { DriveDrafts::of(&ws.workspace.drive) } else { DriveDrafts::default() };
    ws.field = Field::None;
    ws.notice = None;
    ws.sheet = Sheet::Drive(sheet);
}

pub(crate) fn close_sheet(ws: &mut Ws) {
    ws.drafts.drive = DriveDrafts::default();
    ws.sheet = Sheet::None;
}

/// Keeps the form. Every field is checked first, as the steps check them before they write: a
/// form that would be refused later is refused here, with the field.
fn save(ws: &mut Ws, out: &mut Vec<Effect>) {
    if refused(ws) {
        return;
    }
    let (setup, key) = match setup_of(ws) {
        Ok(made) => made,
        Err(words) => {
            ws.notice = Some(words);
            return;
        }
    };
    if let Err(words) = setup.drive() {
        ws.notice = Some(words);
        return;
    }
    ws.workspace.drive = setup;
    if let Some(entry) = mail_server_id(ws).and_then(|id| ws.workspace.server_mut(&id)) {
        entry.install.set_storage(true);
        if key.is_some() {
            // a new line can name another place, so the server is told again, also after a run that had told it
            entry.install.set(StepId::Drive, StepStatus::Pending);
        }
    }
    // without a new line the key that waits goes on waiting
    ws.drive_ui.held = key.or_else(|| ws.drive_ui.held.take());
    ws.drive_ui.waiting = false;
    close_sheet(ws);
    ws.notice = Some(Words::new("azworkspace-drive-saved"));
    out.push(Effect::Save);
}

/// Forgets the inputs and takes the four steps out of the install. What is on the server stays.
fn remove(ws: &mut Ws, out: &mut Vec<Effect>) {
    if refused(ws) {
        return;
    }
    // a key that is still on the server stays in the list, so that it can be taken off
    ws.workspace.drive = DriveSetup { upload: ws.workspace.drive.upload.take(), ..DriveSetup::default() };
    if let Some(entry) = mail_server_id(ws).and_then(|id| ws.workspace.server_mut(&id)) {
        entry.install.set_storage(false);
    }
    ws.drive_ui.waiting = false;
    ws.drive_ui.held = None;
    close_sheet(ws);
    ws.notice = Some(Words::new("azworkspace-drive-removed"));
    out.push(Effect::Save);
}

/// The Names page of the domain the mail is for.
fn open_names(ws: &mut Ws) {
    let domain = mail_server_id(ws).and_then(|id| ws_jobs::mail_domain_of(ws, &id));
    ws.open_section(Section::Domains);
    ws.tab = 1;
    let domain = domain.or_else(|| ws.workspace.domains.first().map(|d| d.name.clone()));
    crate::ws_cloudflare::open(ws, domain);
}

/// Everything the four steps need, checked here so that a refusal costs no connection.
fn steps_job(ws: &mut Ws) -> Outcome<WsJob> {
    let server = mail_server_id(ws).ok_or_else(|| Words::new("azworkspace-sync-needs-server"))?;
    let no_server = || Words::new("azworkspace-sync-needs-server");
    // a server whose key nobody confirmed has no target
    crate::ws_sync::server_target(ws).ok_or_else(no_server)?;
    let (_, way) = crate::ws_sync::server_way(ws).ok_or_else(no_server)?;
    if !ws.workspace.server(&server).is_some_and(|s| s.install.finished()) {
        return Err(Words::new("azworkspace-drive-needs-mail"));
    }
    let drive = ws.workspace.drive.drive()?;
    let binaries = pinned_list()?;
    let domain = ws_jobs::mail_domain_of(ws, &server).ok_or_else(|| Words::new("azworkspace-sync-needs-server"))?;
    let records = ws.workspace.domain(&domain).map(|d| d.records.clone()).unwrap_or_default();
    let rules = crate::ws_sync::rules_of(ws, &ws.sync.settings)?;
    let services = ws.services_for(&server);
    let entry = ws.workspace.server_mut(&server).ok_or_else(|| Words::new("azworkspace-sync-needs-server"))?;
    entry.install.set_storage(true);
    entry.install.reset_unfinished();
    entry.install.storage_again();
    let install = entry.install.clone();
    let key = ws.drive_ui.held.clone();
    Ok(WsJob::Drive(Box::new(Job::Steps(Box::new(Steps { server, way, domain, install, drive, rules, key, binaries, records, services })))))
}

/// `act` on the state.
pub(crate) fn reduce(ws: &mut Ws, act: DriveAct, out: &mut Vec<Effect>) {
    match act {
        DriveAct::Sheet(sheet) => open_sheet(ws, sheet),
        DriveAct::Back => close_sheet(ws),
        DriveAct::Save => save(ws, out),
        DriveAct::Remove => remove(ws, out),
        DriveAct::OpenNames => open_names(ws),
        DriveAct::AskSender => crate::ws_mail_copy::ask(ws, out),
        DriveAct::CopyCommand => crate::ws_mail_copy::copy(ws, out),
        DriveAct::TakeKey => crate::ws_drive_key::take(ws, out),
        DriveAct::AskBack(address) => {
            open_sheet(ws, DriveSheet::BringBack);
            ws.drive_ui.back = Some(address);
        }
        DriveAct::BringBack => crate::ws_mail_back::start(ws, out),
        DriveAct::Tell => crate::ws_team_mail::again(ws, out),
        DriveAct::Run => {
            if refused(ws) {
                return;
            }
            match steps_job(ws) {
                Ok(job) => {
                    ws.drive_ui.waiting = false;
                    ws.notice = None;
                    out.push(Effect::Save);
                    work(ws, "azworkspace-busy-drive", job, out);
                }
                Err(words) => ws.notice = Some(words),
            }
        }
    }
}

// ---- the work ----

/// What one run of the steps needs.
#[derive(Clone)]
pub(crate) struct Steps {
    pub(crate) server: String,
    pub(crate) way: Way,
    pub(crate) domain: String,
    pub(crate) install: Install,
    pub(crate) drive: Drive,
    pub(crate) rules: Rules,
    /// The key of the server, when a line with one was pasted since it got its last.
    pub(crate) key: Option<Key>,
    pub(crate) binaries: Vec<ServerBinary>,
    pub(crate) records: Vec<Expected>,
    pub(crate) services: Services,
}

/// A piece of work of the card.
#[derive(Clone)]
pub(crate) enum Job {
    /// The four steps that are not done; all four when none is open. Then the key of the server.
    Steps(Box<Steps>),
    /// The server shows the key with which it signs.
    Sender(Box<crate::ws_mail_copy::SenderJob>),
    /// The key is taken off the server.
    Key(Box<crate::ws_drive_key::KeyJob>),
    /// The copies of a mailbox, back into it.
    Back(Box<crate::ws_mail_back::BackJob>),
    /// The mail server and the mailboxes, into the drive for the AzMail of the team.
    Tell(Box<crate::ws_team_mail::TellJob>),
}

impl Job {
    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match self {
            // every look at the copy makes the settings for the team anew
            Job::Tell(_) => Kind::Looks,
            Job::Steps(_) | Job::Sender(_) | Job::Key(_) | Job::Back(_) => Kind::Changes,
        }
    }
}

/// What a piece of work found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    /// The steps ended: where each stands now, and whether the run came to the end.
    Stepped { server: String, install: Box<Install>, result: Result<StorageRun, Words>, key: KeyGiven },
    /// The key with which the server signs.
    Sender(Outcome<crate::ws_mail_copy::Sender>),
    /// What came of taking the key off.
    Key(Outcome<()>),
    /// How far a mailbox is, or what came of it.
    Back(crate::ws_mail_back::BackAnswer),
    /// What came of the settings for AzMail.
    Told(crate::ws_team_mail::Told),
}

/// What became of the key of the server at the end of a run. The key is not in it.
#[derive(Clone, Debug)]
pub(crate) enum KeyGiven {
    /// The storage lets the server in with it.
    Yes(KeyNote),
    /// The server goes on with the one from before, if it had one.
    No(Words),
    /// None was pasted, or a step before it stopped the run.
    NotSent,
}

/// Whether the lines of `domain` are all in the zone, read from the zone's own name servers. The
/// step does not write them: the Names page does, by the way the user chose.
fn names_there(services: &Services, domain: &str, records: &[Expected]) -> Outcome<Option<StepState>> {
    if records.is_empty() {
        return Err(Words::new("azworkspace-drive-names-none"));
    }
    let net = services.zone_net_for(records);
    let request = AdvancedRequest { zone: domain.to_string(), records: records.to_vec(), source: CheckSource::ZoneServers, ptr: None };
    let at = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(i64::MAX);
    Ok(advanced::advanced(net.as_ref(), &request, at).ready.then_some(StepState::Unchanged))
}

/// The steps: a look at the zone, and three orders.
struct Own<'a> {
    way: &'a Way,
    binaries: &'a [ServerBinary],
    domain: &'a str,
    records: &'a [Expected],
    drive: &'a Drive,
    rules: &'a Rules,
    services: &'a Services,
}

impl AppSteps for Own<'_> {
    fn deliver(&mut self) -> Outcome<StepState> {
        let binary = chosen_binary(self.binaries, triple_of(self.way)?)?;
        self.way.give(|door, at| door.bring_drive(at, binary, self.services.http.as_ref())).map(|brought| match brought {
            Brought::New => StepState::Changed,
            Brought::AsItWas => StepState::Unchanged,
        })
    }

    fn names(&mut self) -> Outcome<Option<StepState>> {
        names_there(self.services, self.domain, self.records)
    }

    fn drive(&mut self) -> Outcome<StepState> {
        // whether the copying starts now or waits for the key of the storage is a line of its own on the card
        self.way.give(|door, at| door.set_drive(at, self.drive)).map(|_| StepState::Changed)
    }

    fn rules(&mut self) -> Outcome<StepState> {
        self.way.give(|door, at| door.set_rules(at, self.rules)).map(|()| StepState::Changed)
    }
}

/// Runs `job`. Blocking. Each step tells the window when it begins and when it ends.
pub(crate) fn run(job: Job, emit: &mut dyn FnMut(WsResult)) -> Answer {
    let job = match job {
        Job::Steps(job) => job,
        Job::Sender(job) => return Answer::Sender(crate::ws_mail_copy::run(*job, emit)),
        Job::Key(job) => return Answer::Key(crate::ws_drive_key::run(*job, emit)),
        Job::Tell(job) => return Answer::Told(crate::ws_team_mail::run(*job)),
        Job::Back(job) => return Answer::Back(crate::ws_mail_back::run(*job, emit)),
    };
    let Steps { server, way, domain, mut install, drive, rules, key, binaries, records, services } = *job;
    let mut own = Own { way: &way, binaries: &binaries, domain: &domain, records: &records, drive: &drive, rules: &rules, services: &services };
    let result = run_storage(&mut install, &mut own, &mut |step, event| {
        let status = match event {
            Event::Started => StepStatus::Running,
            Event::Done(state) => StepStatus::Done(*state),
            Event::Failed(words) => StepStatus::Failed(words.clone()),
        };
        emit(WsResult::InstallStep { server: server.clone(), step, status });
    });
    let key = match (&result, key) {
        (Ok(StorageRun::Done), Some(key)) => match way.give(|door, at| door.give_key(at, &key)) {
            Ok(()) => KeyGiven::Yes(KeyNote::of(&key, &server, azul_appkit::update::unix_now())),
            Err(words) => KeyGiven::No(words),
        },
        (Ok(StorageRun::Done | StorageRun::WaitingForNames) | Err(_), _) => KeyGiven::NotSent,
    };
    way.tell(emit);
    Answer::Stepped { server, install: Box::new(install), result, key }
}

/// Puts an answer into the state. A look at the copy follows a run that came to the end.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let (server, install, result, key) = match answer {
        Answer::Stepped { server, install, result, key } => (server, install, result, key),
        Answer::Sender(answer) => return crate::ws_mail_copy::apply(ws, answer),
        Answer::Key(answer) => return crate::ws_drive_key::apply(ws, answer),
        Answer::Back(answer) => return crate::ws_mail_back::apply(ws, answer),
        Answer::Told(told) => return crate::ws_team_mail::apply(ws, told),
    };
    let mut next = Next { save: true, ..Next::default() };
    if let Some(entry) = ws.workspace.server_mut(&server) {
        entry.install = *install;
    }
    ws.drive_ui.waiting = matches!(result, Ok(StorageRun::WaitingForNames));
    ws.notice = Some(match result {
        Ok(StorageRun::Done) => {
            let words = match key {
                KeyGiven::Yes(note) => {
                    ws.workspace.drive.upload = Some(note);
                    // the server has it, and this computer needs it no more
                    ws.drive_ui.held = None;
                    Words::new("azworkspace-drive-key-given")
                }
                KeyGiven::No(words) => words,
                KeyGiven::NotSent if crate::ws_drive_key::note_of(ws).is_some() => Words::new("azworkspace-drive-done"),
                KeyGiven::NotSent => Words::new("azworkspace-drive-done-no-key"),
            };
            next.jobs.extend(crate::ws_sync::look_job(ws));
            words
        }
        Ok(StorageRun::WaitingForNames) => Words::new("azworkspace-drive-wait-names"),
        Err(words) => words,
    });
    next
}

// ---- what the card shows ----

/// The four steps of the mail server that are part of the install, with where each stands.
pub(crate) fn steps_of(ws: &Ws) -> Vec<(StepId, StepStatus)> {
    let Some(server) = crate::ws_lines::mail_server(&ws.workspace) else { return Vec::new() };
    azworkspace_core::stalwart_flow::STORAGE_STEPS.iter().filter_map(|step| server.install.steps.iter().find(|(s, _)| s == step).cloned()).collect()
}

/// Every one of the four steps is done.
pub(crate) fn all_done(ws: &Ws) -> bool {
    let steps = steps_of(ws);
    !steps.is_empty() && steps.iter().all(|(_, status)| matches!(status, StepStatus::Done(_)))
}

/// What the state op shows of the copy.
pub(crate) fn add_state(state: &mut serde_json::Value, ws: &Ws) {
    let steps: Vec<serde_json::Value> = steps_of(ws)
        .iter()
        .map(|(step, status)| {
            let word = match status {
                StepStatus::Pending => "pending",
                StepStatus::Running => "running",
                StepStatus::Done(_) => "done",
                StepStatus::Failed(_) => "failed",
            };
            serde_json::json!({ "step": step.name(), "status": word })
        })
        .collect();
    state["drive"] = serde_json::json!({
        "complete": ws.workspace.drive.is_complete(),
        "request": ws.workspace.drive.request_short(),
        "bucket": ws.workspace.drive.bucket,
        "region": ws.workspace.drive.region,
        "sender_known": ws.drive_ui.sender.is_some(),
        "key_waits": ws.drive_ui.held.is_some(),
        "folder": ws.workspace.drive.folder,
        "waiting": ws.drive_ui.waiting,
        "steps": steps,
        "done": all_done(ws),
        "upload_key": crate::ws_drive_key::note_of(ws).map(|note| note.tail.clone()),
    });
}

#[cfg(test)]
#[path = "ws_drive_test.rs"]
mod ws_drive_test;
