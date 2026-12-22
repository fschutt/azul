//! The copy of mail to the drive, set up from the app: what the user gives (the bucket, the region,
//! the drive's public key, the folder of the drive on this computer), the four steps that write it
//! on the server, and what the buttons do.
//!
//! The first setup keeps the drive's name and server ([`azworkspace_core::admin_model::StorageAnswer`]).
//! The rest is the form of this file ([`DriveSetup`], kept in the workspace). The program list is
//! the one the repository pins (`azlin-deliver/server-binaries.json`), built into the app. The
//! rules are the ones of the Sync tab.
//!
//! The four steps run in one job: the programs, the lines of the domain (read back from the zone,
//! not written), the link to the drive, the rules. When the lines are not all in the zone yet, the
//! job stops there and says so. The user adds them on the Names page and runs the steps again.
//!
//! Nothing secret is entered here. The key is the public half. The credential that lets the server
//! upload is written later, when the app is signed in to the drive.

use std::path::Path;

use azworkspace_core::{
    admin_model::{Action, Install, StepStatus},
    advanced::{self, AdvancedRequest},
    dns_records::Expected,
    drive_setup::{self, DriveSetup},
    limits::{cap_text, Limits},
    server_files::{DriveLink, DropFile, Rules, ServerBinary},
    ssh::Target,
    stalwart_flow::{Flow, StorageInputs, StorageRun},
    stalwart_plan::{Release, Spec, StepId, StepState},
    stalwart_ssh::{self, Event},
    words::{Outcome, Words},
    zone_net::CheckSource,
};

use crate::{
    ws::{Field, Services, Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_jobs::{self, Next, WsJob, WsResult},
    ws_nav::Section,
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
    Bucket,
    Region,
    /// The public key of the drive, pasted as the record or as the text of `drop.json`.
    Key,
    Folder,
}

/// The texts typed in the form. Nothing of it is kept by typing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DriveDrafts {
    pub(crate) bucket: String,
    pub(crate) region: String,
    pub(crate) key: String,
    pub(crate) folder: String,
}

impl DriveDrafts {
    /// The draft of `field`.
    #[cfg(test)]
    pub(crate) fn get(&self, field: DriveField) -> &str {
        match field {
            DriveField::Bucket => &self.bucket,
            DriveField::Region => &self.region,
            DriveField::Key => &self.key,
            DriveField::Folder => &self.folder,
        }
    }

    /// Keeps `text` as the draft of `field`, cut to what the field may hold.
    pub(crate) fn set(&mut self, field: DriveField, text: &str) {
        let (slot, max) = match field {
            DriveField::Bucket => (&mut self.bucket, BUCKET_MAX),
            DriveField::Region => (&mut self.region, REGION_MAX),
            DriveField::Key => (&mut self.key, drive_setup::MAX_DROP_TEXT_BYTES),
            DriveField::Folder => (&mut self.folder, FOLDER_MAX),
        };
        *slot = cap_text(text, max, "azworkspace-limit-name").0;
    }

    /// The form with what the workspace holds (the key is not shown again: an empty field keeps it).
    pub(crate) fn of(setup: &DriveSetup) -> DriveDrafts {
        DriveDrafts { bucket: setup.bucket.clone(), region: setup.region.clone(), key: String::new(), folder: setup.folder.clone() }
    }
}

/// The button that Enter in `field` presses.
pub(crate) fn enter(field: DriveField) -> Option<Act> {
    match field {
        DriveField::Bucket | DriveField::Region | DriveField::Folder => Some(act(DriveAct::Save)),
        DriveField::Key => None,
    }
}

/// What the window knows of the copy that the workspace file does not hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DriveUi {
    /// The last run stopped before the names: the lines of the domain are not all in the zone.
    pub(crate) waiting: bool,
}

/// The sheets over the Sync tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DriveSheet {
    /// The inputs of the steps.
    Form,
    /// The question before the inputs are forgotten.
    Remove,
}

/// What a sheet is called in the state op.
pub(crate) fn name(sheet: DriveSheet) -> &'static str {
    match sheet {
        DriveSheet::Form => "drive-form",
        DriveSheet::Remove => "drive-remove",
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
fn mail_server_id(ws: &Ws) -> Option<String> {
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

/// What the form holds as the inputs: the key is read when one was pasted, else the saved one stays.
fn setup_of(ws: &Ws) -> Outcome<DriveSetup> {
    let form = &ws.drafts.drive;
    let drop = if form.key.trim().is_empty() { ws.workspace.drive.drop.clone() } else { Some(drive_setup::parse_drop_key(&form.key, &ws.limits)?) };
    let region = if form.region.trim().is_empty() { "auto" } else { form.region.trim() };
    Ok(DriveSetup { bucket: form.bucket.trim().to_string(), region: region.to_string(), drop, folder: checked_folder(ws, &form.folder)? })
}

// ---- what a button does ----

/// Why the person who acts may not change the copy, if so.
fn refused(ws: &mut Ws) -> bool {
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

fn close_sheet(ws: &mut Ws) {
    ws.drafts.drive = DriveDrafts::default();
    ws.sheet = Sheet::None;
}

/// Keeps the form. Every field is checked first, as the steps check them before they write: a
/// form that would be refused later is refused here, with the field.
fn save(ws: &mut Ws, out: &mut Vec<Effect>) {
    if refused(ws) {
        return;
    }
    let setup = match setup_of(ws) {
        Ok(setup) => setup,
        Err(words) => {
            ws.notice = Some(words);
            return;
        }
    };
    if let Err(words) = setup.files(&ws.workspace.onboarding.storage, &ws.limits) {
        ws.notice = Some(words);
        return;
    }
    ws.workspace.drive = setup;
    if let Some(entry) = mail_server_id(ws).and_then(|id| ws.workspace.server_mut(&id)) {
        entry.install.set_storage(true);
    }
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
    ws.workspace.drive = DriveSetup::default();
    if let Some(entry) = mail_server_id(ws).and_then(|id| ws.workspace.server_mut(&id)) {
        entry.install.set_storage(false);
    }
    ws.drive_ui.waiting = false;
    close_sheet(ws);
    ws.notice = Some(Words::new("azworkspace-drive-removed"));
    out.push(Effect::Save);
}

/// The Names page of the domain the mail is for.
fn open_names(ws: &mut Ws) {
    let domain = mail_server_id(ws).and_then(|id| ws_jobs::mail_domain_of(ws, &id));
    ws.open_section(Section::Domains);
    ws.tab = 1;
    ws.domain_open = domain.or_else(|| ws.workspace.domains.first().map(|d| d.name.clone()));
}

/// Everything the four steps need, checked here so that a refusal costs no connection.
fn steps_job(ws: &mut Ws) -> Outcome<WsJob> {
    let server = mail_server_id(ws).ok_or_else(|| Words::new("azworkspace-sync-needs-server"))?;
    let target = crate::ws_sync::server_target(ws).map(|(_, target)| target).ok_or_else(|| Words::new("azworkspace-sync-needs-server"))?;
    if !ws.workspace.server(&server).is_some_and(|s| s.install.finished()) {
        return Err(Words::new("azworkspace-drive-needs-mail"));
    }
    let (link, drop) = ws.workspace.drive.files(&ws.workspace.onboarding.storage, &ws.limits)?;
    let binaries = pinned_list()?;
    let domain = ws_jobs::mail_domain_of(ws, &server).ok_or_else(|| Words::new("azworkspace-sync-needs-server"))?;
    let records = ws.workspace.domain(&domain).map(|d| d.records.clone()).unwrap_or_default();
    let rules = crate::ws_sync::rules_of(ws, &ws.sync.settings);
    let services = ws.services_for(&server);
    let entry = ws.workspace.server_mut(&server).ok_or_else(|| Words::new("azworkspace-sync-needs-server"))?;
    entry.install.set_storage(true);
    entry.install.reset_unfinished();
    let install = entry.install.clone();
    Ok(WsJob::Drive(Box::new(Job::Steps(Box::new(Steps { server, target, domain, install, link, drop, rules, binaries, records, services })))))
}

/// `act` on the state.
pub(crate) fn reduce(ws: &mut Ws, act: DriveAct, out: &mut Vec<Effect>) {
    match act {
        DriveAct::Sheet(sheet) => open_sheet(ws, sheet),
        DriveAct::Back => close_sheet(ws),
        DriveAct::Save => save(ws, out),
        DriveAct::Remove => remove(ws, out),
        DriveAct::OpenNames => open_names(ws),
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
    pub(crate) target: Target,
    pub(crate) domain: String,
    pub(crate) install: Install,
    pub(crate) link: DriveLink,
    pub(crate) drop: DropFile,
    pub(crate) rules: Rules,
    pub(crate) binaries: Vec<ServerBinary>,
    pub(crate) records: Vec<Expected>,
    pub(crate) services: Services,
}

/// A piece of work of the card.
#[derive(Clone)]
pub(crate) enum Job {
    /// The four steps that are not done.
    Steps(Box<Steps>),
}

/// What a piece of work found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    /// The steps ended: where each stands now, and whether the run came to the end.
    Stepped { server: String, install: Box<Install>, result: Result<StorageRun, Words> },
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

/// Runs `job`. Blocking. Each step tells the window when it begins and when it ends.
pub(crate) fn run(job: Job, limits: &Limits, emit: &mut dyn FnMut(WsResult)) -> Answer {
    let Job::Steps(job) = job;
    let Steps { server, target, domain, mut install, link, drop: drop_file, rules, binaries, records, services } = *job;
    let result = (|| {
        let host = stalwart_ssh::check_host(services.ssh.as_ref(), &target, limits)?;
        let spec = Spec::new(&domain, Release::default(), limits)?;
        let storage = StorageInputs { binaries: &binaries, list_dir: Path::new("."), link: &link, drop: &drop_file, credentials: None, rules: &rules, now: azul_appkit::update::unix_now() };
        let flow = Flow { ssh: services.ssh.as_ref(), target: &target, spec: &spec, host: &host, storage: &storage, limits };
        flow.run_storage(&mut install, &mut || names_there(&services, &domain, &records), &mut |step, event| {
            let status = match event {
                Event::Started => StepStatus::Running,
                Event::Done(state) => StepStatus::Done(*state),
                Event::Failed(words) => StepStatus::Failed(words.clone()),
            };
            emit(WsResult::InstallStep { server: server.clone(), step, status });
        })
    })();
    Answer::Stepped { server, install: Box::new(install), result }
}

/// Puts an answer into the state. A look at the copy follows a run that came to the end.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let Answer::Stepped { server, install, result } = answer;
    let mut next = Next { save: true, ..Next::default() };
    if let Some(entry) = ws.workspace.server_mut(&server) {
        entry.install = *install;
    }
    ws.drive_ui.waiting = matches!(result, Ok(StorageRun::WaitingForNames));
    ws.notice = Some(match result {
        Ok(StorageRun::Done) => {
            next.jobs.extend(crate::ws_sync::look_job(ws));
            Words::new("azworkspace-drive-done")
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
        "bucket": ws.workspace.drive.bucket,
        "region": ws.workspace.drive.region,
        "key": ws.workspace.drive.key_short(),
        "folder": ws.workspace.drive.folder,
        "waiting": ws.drive_ui.waiting,
        "steps": steps,
        "done": all_done(ws),
    });
}

#[cfg(test)]
#[path = "ws_drive_test.rs"]
mod ws_drive_test;
