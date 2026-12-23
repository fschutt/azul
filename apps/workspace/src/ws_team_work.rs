//! The work of a shared workspace (`ws_team`), on a worker: it opens the space, reads the signed list, writes what the person here changed, and lets
//! people in and out as the list says.
//!
//! The space is one of `azlin-space-kit`. It lies in a folder of a file server or on a drive of AzDrive's list, and whoever keeps those bytes reads
//! nothing and forges nothing. What counts of a line is decided by `azworkspace_core::team`, on every computer for itself.

use std::{path::PathBuf, sync::Arc, time::Duration};

use azlin_space_kit::{Host, MemberInfo, Rank, Role as SpaceRole, Service, ServiceFolder, Space};
use azul_storage::{
    config::{keyring_key, DriveAuth, DriveEntry, DriveLocation, DrivesFile},
    keyring::KeyringStore,
    meta::RestoreSource,
    Drive, DriveError, ScopedDrive,
};
use azul_storage_azul::azul_transport::AzulTransport;
use azworkspace_core::{
    admin_model::Role,
    team::{self, Change, Key, Said, Team},
    team_file::{Place, TeamFile},
    words::Words,
};
use zeroize::Zeroizing;

/// The folder of the space in the folder, and on the drive, that was chosen.
const FOLDER: &str = "AzWorkspace";
/// The most lines that are read at once.
const PAGE: usize = 500;
/// How long what the drive said of the members is good, for one that is behind a network.
const RECHECK: Duration = Duration::from_secs(5);

/// What the work does before it reads the list.
#[derive(Clone)]
pub(crate) enum Call {
    /// Makes the space. The person here, `name`, is in it first, with the id of the own account.
    Share { name: String, account: String },
    /// With the id of the own account.
    Join { code: Zeroizing<String>, account: String },
    /// Reads, and writes what the person here changed.
    Look,
    /// Only reads.
    Read,
    /// A code for the person with this address.
    Invite { address: String },
    /// Takes the code `id` back.
    Withdraw { id: String },
    /// A code for one more computer of the person here.
    AddComputer,
    RemoveComputer { device: String },
}

/// One piece of work.
#[derive(Clone)]
pub(crate) struct Job {
    pub(crate) call: Call,
    pub(crate) place: Place,
    /// `None` before the workspace is shared, and before this computer joined.
    pub(crate) file: Option<TeamFile>,
    /// What the person here changed since the state of `file`; all of it when the workspace is shared now.
    pub(crate) send: Vec<Change>,
    /// The connection of the look before.
    pub(crate) service: Option<Service>,
    pub(crate) keyring: Arc<dyn KeyringStore>,
    /// The folder of the workspace on this computer.
    pub(crate) dir: PathBuf,
    /// AzDrive's list of drives.
    pub(crate) drives: Option<PathBuf>,
    pub(crate) now: u64,
}

/// Somebody who used the code of a person and waits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Arrival {
    pub(crate) address: String,
    pub(crate) member: String,
}

/// A code that nobody has used yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpenCode {
    pub(crate) id: String,
    pub(crate) address: String,
    pub(crate) until: u64,
}

/// A computer of a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Computer {
    pub(crate) id: String,
    pub(crate) address: String,
    pub(crate) joined: u64,
    pub(crate) own: bool,
}

/// What the work found.
#[derive(Clone)]
pub(crate) struct Found {
    pub(crate) file: TeamFile,
    pub(crate) service: Service,
    /// The person here joined, and nobody let him in yet.
    pub(crate) waits: bool,
    pub(crate) arrivals: Vec<Arrival>,
    pub(crate) codes: Vec<OpenCode>,
    pub(crate) computers: Vec<Computer>,
    /// What the person here changed and may not: the entries, and why.
    pub(crate) undone: Vec<(Key, Words)>,
    /// What this work was given to write, when it came to that.
    pub(crate) sent: Vec<Change>,
    /// What of it somebody else changed at the same time, so that it does not hold.
    pub(crate) overtaken: Vec<Key>,
    /// The list has another history than this computer had read.
    pub(crate) is_another: bool,
    /// The code that was asked for, and the address it is for (empty: another computer of the person here).
    pub(crate) code: Option<Zeroizing<String>>,
    pub(crate) code_for: String,
    /// Something did not work after the list was read.
    pub(crate) problem: Option<Words>,
}

impl std::fmt::Debug for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Found(line {}, waits: {}, arrivals: {:?}, code: {})", self.file.state.read, self.waits, self.arrivals, self.code.is_some())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Answer {
    /// The call was the first one: the workspace is shared, or joined, from now on.
    pub(crate) begins: bool,
    pub(crate) result: Result<Box<Found>, Words>,
}

/// What a drive says, in words.
fn drive_words(error: &DriveError) -> Words {
    let key = match error {
        DriveError::Transport(_) | DriveError::Io(_) => "azworkspace-team-place-down",
        DriveError::Locked { .. } => "azworkspace-team-place-taken",
        DriveError::Unsupported(_) => "azworkspace-team-place-unfit",
        _ => "azworkspace-team-failed",
    };
    let why: String = error.to_string().chars().take(300).collect();
    Words::new(key).arg("why", why)
}

/// Whether a drive of the list can hold a workspace.
pub(crate) fn is_fit(entry: &DriveEntry) -> bool {
    matches!(&entry.location, DriveLocation::S3 { auth: DriveAuth::Keyring | DriveAuth::Azlin { .. }, .. })
}

/// The drives of AzDrive's list that can hold a workspace: id and name.
pub(crate) fn drives(list: Option<&std::path::Path>) -> Vec<(String, String)> {
    let file = list.and_then(|path| DrivesFile::load(path).ok());
    file.map(|file| file.drives.iter().filter(|entry| is_fit(entry)).map(|entry| (entry.id.clone(), entry.name.clone())).collect()).unwrap_or_default()
}

/// The bytes of the space: a folder, or a folder on a drive.
fn drive_of(job: &Job) -> Result<(Arc<dyn Drive>, Duration), Words> {
    match &job.place {
        Place::Folder(path) => {
            let root = std::fs::canonicalize(path).map_err(|_| Words::new("azworkspace-team-no-folder").arg("path", path))?;
            Ok((Arc::new(ServiceFolder::new(root.join(FOLDER))), Duration::ZERO))
        }
        Place::Drive(id) => {
            let gone = || Words::new("azworkspace-team-no-drive");
            let list = job.drives.as_deref().and_then(|path| DrivesFile::load(path).ok()).ok_or_else(gone)?;
            let entry = list.drives.iter().find(|entry| entry.id == *id && is_fit(entry)).ok_or_else(gone)?;
            let transport = || Box::new(AzulTransport::azlin("AzWorkspace"));
            let drive: Arc<dyn Drive> = match &entry.location {
                DriveLocation::S3 { endpoint, region, bucket, auth: DriveAuth::Azlin { drive_id, .. }, .. } => {
                    let ask = crate::ws_mail_back::CopyAsk { drive: drive_id.clone(), endpoint: endpoint.clone(), region: region.clone(), bucket: bucket.clone(), address: String::new() };
                    crate::ws_mail_back::open_drive(&job.keyring, &ask)?
                }
                _ => {
                    let secret = job.keyring.get(&keyring_key(&entry.id)).map_err(|_| Words::new("azworkspace-back-keyring"))?.map(Zeroizing::new);
                    Arc::from(entry.open_with_secret(secret.as_ref().map(|text| text.as_str()), transport()).map_err(|e| drive_words(&e))?)
                }
            };
            let scoped = ScopedDrive::new(drive, &format!("{FOLDER}/"), true).map_err(|e| drive_words(&e))?;
            Ok((Arc::new(scoped), RECHECK))
        }
    }
}

/// The name that the keys of the space are kept under in the keyring.
fn service_name(place: &Place) -> String {
    match place {
        Place::Folder(path) => format!("azworkspace:folder:{}", std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path)).display()),
        Place::Drive(id) => format!("azworkspace:drive:{id}"),
    }
}

fn host(job: &Job) -> Result<Host, Words> {
    let (drive, recheck) = drive_of(job)?;
    let state = job.dir.join("space");
    let service = service_name(&job.place);
    Ok(Host {
        drive,
        keyring: job.keyring.clone(),
        cache: Some(state.join("index")),
        state,
        service: service.clone(),
        device: String::from("azworkspace"),
        // gate:restore-none allow: only a log is kept there, and this computer knows its newest line (`Team::mark`) [X-DELTA-AZDRIVE-SYNC-3]
        restore: RestoreSource::none("the space of a workspace keeps no index that a restore could put back"),
        link_base: service,
        recheck,
    })
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: Job) -> Answer {
    let begins = matches!(job.call, Call::Share { .. } | Call::Join { .. });
    Answer { begins, result: work(&job).map(Box::new) }
}

fn work(job: &Job) -> Result<Found, Words> {
    let said = |e: DriveError| drive_words(&e);
    let service = match (&job.call, &job.service) {
        (Call::Share { name, .. }, _) => Service::connect(host(job)?, name).map_err(said)?,
        (Call::Join { code, .. }, _) => Service::join(host(job)?, code).map_err(|e| match e {
            DriveError::Denied { .. } | DriveError::InvalidConfig(_) => Words::new("azworkspace-team-code-bad").arg("why", e.to_string()),
            e => drive_words(&e),
        })?,
        (_, Some(service)) => service.clone(),
        _ => Service::open(host(job)?).map_err(said)?,
    };
    let info = service.info().map_err(said)?;
    let mut members = service.members().map_err(said)?;
    let mut file = match &job.file {
        Some(file) => file.clone(),
        None => {
            let me = members.iter().find(|member| member.devices.contains(&info.device)).ok_or_else(|| Words::new("azworkspace-team-nobody"))?;
            let account = match &job.call {
                Call::Share { account, .. } | Call::Join { account, .. } => account.as_str(),
                _ => "",
            };
            TeamFile::new(job.place.clone(), &me.id, account)
        }
    };
    file.read_at = job.now;
    file.ended = !info.active;
    let is_owner = members.iter().any(|member| member.id == file.member && member.rank == Rank::Owner);
    let mut found = Found {
        file,
        service: service.clone(),
        waits: false,
        arrivals: Vec::new(),
        codes: Vec::new(),
        computers: Vec::new(),
        undone: Vec::new(),
        sent: Vec::new(),
        overtaken: Vec::new(),
        is_another: false,
        code: None,
        code_for: String::new(),
        problem: None,
    };
    if found.file.ended {
        return Ok(found);
    }
    let is_new = found.file.state.read == 0;
    let mut space = service.space(team::SPACE, matches!(job.call, Call::Share { .. }));
    let is_shut = |space: &Result<Space, DriveError>| matches!(space, Err(DriveError::NotFound { .. } | DriveError::Denied { .. }));
    // An owner of the account whom an administrator put out of the space takes that one out of the account. Then the space is his again.
    if is_shut(&space) && is_owner && take_out(job, &service, &found.file) {
        space = service.space(team::SPACE, false);
    }
    let space = match space {
        Ok(space) => space,
        Err(DriveError::NotFound { .. } | DriveError::Denied { .. }) if is_owner && !is_new => {
            let words = Words::new("azworkspace-team-shut-out");
            if matches!(job.call, Call::Read) {
                return Err(words);
            }
            found.computers = computers(&service, &found.file.state).unwrap_or_default();
            found.problem = Some(words);
            return Ok(found);
        }
        Err(DriveError::NotFound { .. } | DriveError::Denied { .. }) => {
            // Before the first line: nobody let him in yet. After it: the role was taken.
            (found.waits, found.file.ended) = (is_new, !is_new);
            return Ok(found);
        }
        Err(e) => return Err(said(e)),
    };
    if is_new {
        found.file.state = Team::new(&space.maker().map_err(said)?);
    }
    if matches!(job.call, Call::Read) {
        // Nobody looks at the window now who could say that another history is right.
        return if read(&space, &mut found.file)? { Err(Words::new("azworkspace-team-put-back")) } else { Ok(found) };
    }
    let before = found.file.state.clone();
    found.is_another = match read(&space, &mut found.file) {
        Ok(is_another) => is_another,
        // Somebody signed what nobody can read over, and it stays so until he is out: that does not wait for the list.
        Err(words) => {
            found.file.state = before.clone();
            if !take_out(job, &service, &found.file) {
                return Err(words);
            }
            read(&space, &mut found.file)?
        }
    };
    write(job, &space, &before, &mut found)?;
    // Whoever is among the members has a person in a list that is read after them: an invitation is made for a person that the list has.
    members = service.members().map_err(said)?;
    read(&space, &mut found.file)?;
    let mut trouble = Trouble(None);
    if found.file.me().is_some_and(|(_, role)| role >= Role::Admin) {
        trouble.of(settle(&service, &space, &found.file, &members));
        let is_behind = found.file.state.is_behind(job.now);
        if trouble.of(end_the_old_state(&space, is_behind)).unwrap_or(false) {
            read(&space, &mut found.file)?;
        }
        found.arrivals = arrivals(&found.file.state, &members);
        found.codes = trouble.of(open_codes(&service)).unwrap_or_default();
    }
    match &job.call {
        Call::Invite { address } => {
            found.code = trouble.of(invite(&service, &found, address));
            found.code_for.clone_from(address);
        }
        Call::AddComputer => found.code = trouble.of(service.invite_device().map_err(said)),
        Call::Withdraw { id } => drop(trouble.of(service.withdraw(id).map_err(said))),
        Call::RemoveComputer { device } => {
            trouble.of(service.remove_device(device, true).map_err(said));
            // whoever has that computer signs nothing any more
            if trouble.of(end_the_old_state(&space, false)).unwrap_or(false) {
                read(&space, &mut found.file)?;
            }
        }
        Call::Share { .. } | Call::Join { .. } | Call::Look | Call::Read => {}
    }
    if matches!(job.call, Call::Invite { .. } | Call::Withdraw { .. }) {
        found.codes = trouble.of(open_codes(&service)).unwrap_or_default();
    }
    found.computers = trouble.of(computers(&service, &found.file.state)).unwrap_or_default();
    found.problem = trouble.0;
    Ok(found)
}

/// The first thing that did not work, of several that do not need each other.
struct Trouble(Option<Words>);

impl Trouble {
    fn of<T>(&mut self, result: Result<T, Words>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(words) => {
                self.0.get_or_insert(words);
                None
            }
        }
    }
}

/// Takes out of the account whom the person here wants out, before the list is read or written: the people that he took out of it, and the computer that
/// the call is about. As the list of before allows it. Answers whether somebody went.
fn take_out(job: &Job, service: &Service, file: &TeamFile) -> bool {
    let Some((_, mine)) = file.me().filter(|(_, role)| *role >= Role::Admin) else { return false };
    let people = file.state.members();
    let goes = |change: &&Change| change.kind == team::Kind::Person && change.value.is_none();
    let mut went = false;
    for change in job.send.iter().filter(goes) {
        if let Some((_, _, member)) = people.iter().find(|(address, role, member)| *address == change.id && *role <= mine && *member != file.member) {
            went |= service.remove_member(member, true).is_ok();
        }
    }
    if let Call::RemoveComputer { device } = &job.call {
        went |= service.remove_device(device, true).is_ok();
    }
    went
}

/// Reads the lines that came since, and judges each. Answers whether the list has another history than the one that was judged before: then all of it is
/// judged anew. The space keeps that history from being an old one ([`azlin_space_kit::log`]).
fn read(space: &Space, file: &mut TeamFile) -> Result<bool, Words> {
    let said = |e: DriveError| drive_words(&e);
    let log = space.log(team::LOG).map_err(said)?;
    let state = &mut file.state;
    let is_another = state.read > 0 && log.mark(state.read).map_err(said)?.as_deref() != Some(state.mark.as_str());
    if is_another {
        *state = Team::new(&space.maker().map_err(said)?);
    }
    let before = state.read;
    loop {
        let lines = match log.read(state.read + 1, PAGE) {
            // The last line is one that nobody can read over. Whoever looks after the list writes one in its place ([`azlin_space_kit::log`]).
            Err(DriveError::Corrupt { .. }) if state.person_of(&file.member).is_some_and(|(_, role)| role >= Role::Admin) && log.append("").is_ok() => log.read(state.read + 1, PAGE).map_err(said)?,
            read => read.map_err(said)?,
        };
        for line in &lines {
            state.take(&Said { number: line.number, member: &line.member, at: line.at, text: &line.text });
        }
        if lines.len() < PAGE {
            break;
        }
    }
    // Only a line that was judged is remembered. What lies behind it is nobody's yet, and can be something else the next time.
    if state.read > before {
        state.mark = log.mark(state.read).map_err(said)?.ok_or_else(|| Words::new("azworkspace-team-failed").arg("why", team::LOG))?;
    }
    Ok(is_another)
}

/// Writes what the person here changed since `before`, on top of what the others changed meanwhile, and reads again.
fn write(job: &Job, space: &Space, before: &Team, found: &mut Found) -> Result<(), Words> {
    let value = |state: &Team, change: &Change| state.entry(change.kind, &change.id).map(|held| held.value.clone());
    let me = found.file.member.clone();
    // Whoever shares the workspace is in the list before anything else is: the rest is his to say.
    let own = |change: &Change| matches!(&job.call, Call::Share { name, .. } if change.kind == team::Kind::Person && change.id == *name);
    let mut send = Vec::new();
    for change in &job.send {
        let mut change = change.clone();
        if let (true, Call::Share { account, .. }, Some(value)) = (own(&change), &job.call, change.value.as_mut()) {
            value["member"] = me.as_str().into();
            value["account"] = account.as_str().into();
        }
        let (left, is_lost) = before.rebase(&found.file.state, &change, &me);
        if is_lost {
            found.overtaken.push((change.kind, change.id.clone()));
        }
        send.extend(left);
    }
    let (first, rest): (Vec<Change>, Vec<Change>) = send.into_iter().partition(own);
    for part in [first, rest] {
        if part.is_empty() {
            continue;
        }
        let log = space.log(team::LOG).map_err(|e| drive_words(&e))?;
        for line in team::lines(&part)? {
            log.append(&line).map_err(|e| drive_words(&e))?;
        }
        let from = found.file.state.read;
        found.is_another |= read(space, &mut found.file)?;
        for refused in found.file.state.refused.iter().filter(|refused| refused.line > from && refused.by == me) {
            found.undone.extend(part.iter().filter(|change| value(&found.file.state, change) != change.value).map(|change| ((change.kind, change.id.clone()), refused.why.clone())));
        }
    }
    found.sent.clone_from(&job.send);
    Ok(())
}

/// Gives the members what the list says, and takes from everybody whom it does not have.
fn settle(service: &Service, space: &Space, file: &TeamFile, members: &[MemberInfo]) -> Result<(), Words> {
    let said = |e: DriveError| drive_words(&e);
    let Some((_, my_role)) = file.me() else { return Ok(()) };
    let here = space.members().map_err(said)?;
    let mut trouble = Trouble(None);
    let people = file.state.members();
    for info in members.iter().filter(|info| info.id != file.member) {
        let Some((_, role, _)) = people.iter().find(|(_, _, member)| *member == info.id) else {
            // The one who made the space is the owner as long as the list names no other; a person who is still to be let in waits.
            if file.state.person_of(&info.id).is_some() || file.state.expects(&info.name) {
                continue;
            }
            if let Err(e) = service.remove_member(&info.id, true) {
                // Only an owner takes an administrator out. The space is closed for him at once all the same.
                let closed = here.iter().any(|member| member.id == info.id).then(|| space.revoke(&info.id));
                trouble.of::<()>(Err(match (&e, closed) {
                    (DriveError::Denied { .. }, None | Some(Ok(_))) => Words::new("azworkspace-team-owner-finishes").arg("address", &info.name),
                    _ => said(e),
                }));
            }
            continue;
        };
        let (rank, wanted) = match role {
            Role::Owner => (Rank::Owner, SpaceRole::Manager),
            Role::Admin => (Rank::Administrator, SpaceRole::Manager),
            // A guest writes nothing that counts but the own account.
            Role::Member | Role::Guest => (Rank::Member, SpaceRole::Editor),
        };
        if my_role == Role::Owner && info.rank != rank {
            trouble.of(service.set_rank(&info.id, rank).map_err(said));
        }
        let has = here.iter().find(|member| member.id == info.id).map(|member| member.role);
        if has != Some(wanted) {
            trouble.of(space.grant(&info.id, wanted).map_err(said));
        }
    }
    trouble.0.map_or(Ok(()), Err)
}

/// Somebody who lost something can sign as of before until the log has a line from after it: this is that line. So does one say that a day has come on which
/// a right ended (`is_behind`). Answers whether one was written.
fn end_the_old_state(space: &Space, is_behind: bool) -> Result<bool, Words> {
    let said = |e: DriveError| drive_words(&e);
    let log = space.log(team::LOG).map_err(said)?;
    if !is_behind && log.is_settled().map_err(said)? {
        return Ok(false);
    }
    log.append("").map_err(said)?;
    Ok(true)
}

/// The members who used the code of a person and are not that person yet.
fn arrivals(state: &Team, members: &[MemberInfo]) -> Vec<Arrival> {
    members
        .iter()
        .filter(|info| !info.devices.is_empty() && state.expects(&info.name) && state.person_of(&info.id).is_none())
        .map(|info| Arrival { address: info.name.clone(), member: info.id.clone() })
        .collect()
}

fn open_codes(service: &Service) -> Result<Vec<OpenCode>, Words> {
    let codes = service.invitations().map_err(|e| drive_words(&e))?;
    Ok(codes.into_iter().map(|code| OpenCode { id: code.id, address: code.member, until: code.until }).collect())
}

/// A code for the person `address`. The one of before ends: one code, one person.
fn invite(service: &Service, found: &Found, address: &str) -> Result<Zeroizing<String>, Words> {
    let said = |e: DriveError| drive_words(&e);
    if !found.file.state.expects(address) {
        return Err(Words::new("azworkspace-team-not-expected").arg("address", address));
    }
    for code in found.codes.iter().filter(|code| code.address == address) {
        service.withdraw(&code.id).map_err(said)?;
    }
    service.invite_member(address).map_err(said)
}

/// The computers of the people, by the address of each.
fn computers(service: &Service, state: &Team) -> Result<Vec<Computer>, Words> {
    let said = |e: DriveError| drive_words(&e);
    let members = service.members().map_err(said)?;
    let address = |device: &str| {
        let info = members.iter().find(|info| info.devices.iter().any(|one| one == device))?;
        state.person_of(&info.id).map(|(address, _)| if address.is_empty() { info.name.clone() } else { address })
    };
    let devices = service.devices().map_err(said)?;
    Ok(devices.into_iter().filter_map(|device| Some(Computer { address: address(&device.id)?, id: device.id, joined: device.joined, own: device.own })).collect())
}

/// How old the list may be when its place does not answer, for a secret that goes to another machine.
const LIST_HOLDS_SECS: u64 = 24 * 60 * 60;

/// The workspace that decides who gets a secret of this computer: the signed list as it is now. For a program without a window: the keyring is asked for
/// the key of the space, and never the person. When the place of the list does not answer, the list of the last day holds; a list that is damaged or has
/// another history gives nobody a secret.
///
/// # Errors
///
/// `azworkspace-team-not-yours` for somebody who looks after no machine, or was taken out, and `azworkspace-team-too-old` for an older list.
pub(crate) fn signed_now(dir: &std::path::Path, file: TeamFile, workspace: &azworkspace_core::admin_model::Workspace) -> Result<azworkspace_core::admin_model::Workspace, Words> {
    let keyring = azul_storage_azul::azul_keyring::AppKeyrings::opened_for("a job of AzCI").background();
    signed_with(dir, file, workspace, keyring, azul_appkit::update::unix_now())
}

fn signed_with(dir: &std::path::Path, file: TeamFile, workspace: &azworkspace_core::admin_model::Workspace, keyring: Arc<dyn KeyringStore>, now: u64) -> Result<azworkspace_core::admin_model::Workspace, Words> {
    let read_at = file.read_at;
    let drives = crate::ws_team::drives_file();
    let job = Job { call: Call::Read, place: file.place.clone(), file: Some(file.clone()), send: Vec::new(), service: None, keyring, dir: dir.to_path_buf(), drives, now };
    let file = match work(&job) {
        Ok(found) => found.file,
        Err(words) if !matches!(words.key.as_str(), "azworkspace-team-place-down" | "azworkspace-team-no-folder") => return Err(words),
        Err(_) if now.saturating_sub(read_at) <= LIST_HOLDS_SECS => file,
        Err(words) => return Err(Words::new("azworkspace-team-too-old").arg("why", words.key)),
    };
    file.signed(workspace).ok_or_else(|| Words::new("azworkspace-team-not-yours"))
}

#[cfg(test)]
#[path = "ws_team_work_test.rs"]
mod ws_team_work_test;
