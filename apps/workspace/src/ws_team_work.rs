//! The work of a shared workspace (`ws_team`), on a worker: it opens the space, reads the signed list, writes what the person here changed, and lets
//! people in and out as the list says.
//!
//! The space is one of `azlin-space-kit`. It lies in a folder of a file server or on a drive of AzDrive's list, and whoever keeps those bytes reads
//! nothing and forges nothing. What counts of a line is decided by `azworkspace_core::team`, on every computer for itself.

use std::{path::PathBuf, sync::Arc, time::Duration};

use azlin_space_kit::{Host, MemberInfo, Rank, Role as SpaceRole, Service, ServiceFolder, Space, Unfinished, Work, Written};
use azul_storage::{
    config::{keyring_key, DriveAuth, DriveEntry, DriveLocation, DrivesFile},
    keyring::KeyringStore,
    meta::RestoreSource,
    Drive, DriveError, ScopedDrive,
};
use azul_storage_azul::azul_transport::AzulTransport;
use azworkspace_core::{
    admin_model::Role,
    secret_stores::Zeroizing,
    team::{self, Change, Key, Said, Team},
    team_file::{Place, TeamFile},
    words::Words,
};

use crate::ws_sign_out::Kind;

/// The folder of the space in the folder, and on the drive, that was chosen.
const FOLDER: &str = "AzWorkspace";
/// The most lines that are read at once.
const PAGE: usize = 500;
/// How often what the person here changed is put on top of what somebody else was first with, in one look.
const TRIES: usize = 8;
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
    /// Takes a member out whom the list does not have ([`Found::strangers`]).
    TakeOut { member: String },
}

/// What a call is for a computer that has no list yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum First {
    /// Its workspace is shared from now on.
    Shares,
    /// It gets the workspace of somebody else.
    Joins,
    /// It has a list already.
    No,
}

impl First {
    /// Whether the shared workspace begins for this computer.
    pub(crate) const fn begins(self) -> bool {
        match self {
            First::Shares | First::Joins => true,
            First::No => false,
        }
    }
}

impl Call {
    pub(crate) const fn first(&self) -> First {
        match self {
            Call::Share { .. } => First::Shares,
            Call::Join { .. } => First::Joins,
            Call::Look | Call::Read | Call::Invite { .. } | Call::Withdraw { .. } | Call::AddComputer | Call::RemoveComputer { .. } | Call::TakeOut { .. } => First::No,
        }
    }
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

impl Job {
    /// What it does, as far as a sign-out goes. What a look writes is in the workspace already, and the next look writes it.
    pub(crate) const fn kind(&self) -> Kind {
        match &self.call {
            Call::Look | Call::Read => Kind::Looks,
            Call::Share { .. } | Call::Join { .. } | Call::Invite { .. } | Call::Withdraw { .. } | Call::AddComputer | Call::RemoveComputer { .. } | Call::TakeOut { .. } => Kind::Changes,
        }
    }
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

/// How the person here comes to the list, when the space is there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Door {
    #[default]
    Open,
    /// An administrator closed the space for an owner of the account. It is hers again when that person is out.
    ClosedToOwner,
    /// Nobody but the person with this address has the key of the list: when he goes, nobody reads it any more.
    OnlyKeyOf(String),
    /// The person here may read, and no computer that has the key was there since to hand it on.
    NoKeyYet,
    /// Something is missing or was exchanged in the list, or somebody pretends it: `by` is whose line shows it, when that can be told. A computer that has
    /// read more puts it right.
    Damaged { by: Option<Arrival>, why: DriveError },
}

impl Door {
    pub(crate) fn words(&self) -> Option<Words> {
        match self {
            Door::Open => None,
            Door::ClosedToOwner => Some(Words::new("azworkspace-team-shut-out")),
            Door::OnlyKeyOf(address) => Some(Words::new("azworkspace-team-only-key").arg("address", address)),
            Door::NoKeyYet => Some(Words::new("azworkspace-team-no-key-yet")),
            Door::Damaged { by: Some(one), why } => Some(Words::new("azworkspace-team-held-up").arg("name", &one.address).arg("why", short(why))),
            Door::Damaged { by: None, why } => Some(Words::new("azworkspace-team-damaged").arg("why", short(why))),
        }
    }

    /// Whether it can be that the list never opens again: then the owner may share her workspace anew.
    pub(crate) fn may_stay_shut(&self) -> bool {
        match self {
            Door::OnlyKeyOf(_) | Door::NoKeyYet | Door::Damaged { .. } => true,
            Door::Open | Door::ClosedToOwner => false,
        }
    }
}

/// Why a look, or a part of it, came to nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// The drive or the space says it.
    Drive(DriveError),
    /// The folder of the list is not there: a server that is not connected.
    NoFolder(String),
    /// The keyring of this computer has no keys for the space.
    NoKeys,
    /// Somebody shares a workspace in this place already.
    Taken,
    Shut(Door),
    /// The list has another history than this computer had read, and nobody looks at the window who could say that it is the right one.
    Another,
    /// Others wrote into the list each time that this computer wanted to.
    OthersFirst,
    /// A line was sent, and it is not certain that the list has it.
    Unsure(DriveError),
    /// The only computer that has the key of the list cannot go.
    LastKey,
    /// Work of the space that is still to be done.
    Unfinished(Unfinished),
    /// It cannot be, and the words say why.
    Said(Words),
}

impl From<DriveError> for Stop {
    fn from(why: DriveError) -> Stop {
        Stop::Drive(why)
    }
}

impl From<Words> for Stop {
    fn from(words: Words) -> Stop {
        Stop::Said(words)
    }
}

impl Stop {
    pub(crate) fn words(&self) -> Words {
        let with = |key: &str, why: &DriveError| Words::new(key).arg("why", short(why));
        match self {
            Stop::Drive(why) => drive_words(why),
            Stop::NoFolder(path) => Words::new("azworkspace-team-no-folder").arg("path", path),
            Stop::NoKeys => Words::new("azworkspace-team-no-own-keys"),
            Stop::Taken => Words::new("azworkspace-team-place-taken"),
            Stop::Shut(door) => door.words().unwrap_or_else(|| Words::new("azworkspace-team-no-key-yet")),
            Stop::Another => Words::new("azworkspace-team-put-back"),
            Stop::OthersFirst => Words::new("azworkspace-team-others-first"),
            Stop::Unsure(why) => with("azworkspace-team-unsure", why),
            Stop::LastKey => Words::new("azworkspace-team-last-key"),
            Stop::Unfinished(left) => with(
                match &left.work {
                    // Whoever lost a right may still use it as of before.
                    Work::NewKeys | Work::CloseLogs { .. } | Work::EndOldCodes => "azworkspace-team-unfinished-out",
                    // It is written, and this computer would not see when somebody takes it away.
                    Work::NoteLine { .. } => "azworkspace-team-unfinished-note",
                    Work::MendMembers | Work::MendSpace { .. } | Work::MendLog { .. } | Work::TakeBackMembers | Work::TakeBackSpace { .. } | Work::SayAgainMembers => "azworkspace-team-unfinished",
                    Work::SayAgainSpace { .. } | Work::SayAgainLog { .. } | Work::RaiseVersion => "azworkspace-team-unfinished",
                    Work::SettleMembers | Work::SettleSpace { .. } | Work::SettleLog { .. } => "azworkspace-team-undecided",
                },
                &left.why,
            ),
            Stop::Said(words) => words.clone(),
        }
    }
}

/// What the list is against what this computer has judged of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum History {
    GoesOn,
    /// It has other lines there. All of it was judged anew.
    Another,
}

/// Something that the person here changed and that does not count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Undone {
    pub(crate) key: Key,
    pub(crate) name: String,
    pub(crate) why: Words,
}

/// What the work found.
#[derive(Clone)]
pub(crate) struct Found {
    pub(crate) file: TeamFile,
    pub(crate) service: Service,
    /// The person here joined, and nobody let him in yet.
    pub(crate) waits: bool,
    pub(crate) arrivals: Vec<Arrival>,
    /// Members of the space whom the list does not have and never had: it may not be whole yet, or somebody let them in past it. When the list is held up
    /// or the space is closed, whoever can have done it and is no person of the list.
    pub(crate) strangers: Vec<Arrival>,
    pub(crate) codes: Vec<OpenCode>,
    pub(crate) computers: Vec<Computer>,
    /// What the person here changed and may not, or what somebody else made impossible meanwhile.
    pub(crate) undone: Vec<Undone>,
    /// What of the changes that this work was given is dealt with: it is in the list, or does not hold. The rest is still to be said.
    pub(crate) sent: Vec<Change>,
    /// The same as long as `file` does not have it: the list was not read since. All of it is still to be said then.
    unread: Vec<Change>,
    /// The lines that this work wrote and that were not read yet, by number.
    signed: Vec<(u64, Vec<Change>)>,
    /// What of them somebody else changed at the same time, so that it does not hold.
    pub(crate) overtaken: Vec<Key>,
    pub(crate) history: History,
    pub(crate) door: Door,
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
    /// Whether the call was the first one: the workspace is shared, or joined, from now on.
    pub(crate) first: First,
    /// The member whose list was looked at; `None` when the call was the first one.
    pub(crate) of: Option<String>,
    pub(crate) result: Result<Box<Found>, Stop>,
}

fn short(error: &DriveError) -> String {
    error.to_string().chars().take(300).collect()
}

/// What a drive says, in words.
fn drive_words(error: &DriveError) -> Words {
    let key = match error {
        DriveError::Transport(_) | DriveError::Io(_) => "azworkspace-team-place-down",
        DriveError::Locked { .. } => "azworkspace-team-no-key-yet",
        DriveError::Unsupported(_) => "azworkspace-team-place-unfit",
        DriveError::InvalidKey { .. } | DriveError::NotFound { .. } | DriveError::InvalidRange { .. } | DriveError::Denied { .. } | DriveError::KeyRefused { .. } | DriveError::Service(_) => "azworkspace-team-failed",
        DriveError::Protocol(_) | DriveError::InvalidConfig(_) | DriveError::Conflict { .. } | DriveError::Corrupt { .. } | DriveError::Cancelled => "azworkspace-team-failed",
    };
    Words::new(key).arg("why", short(error))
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
fn drive_of(job: &Job) -> Result<(Arc<dyn Drive>, Duration), Stop> {
    match &job.place {
        Place::Folder(path) => {
            let root = std::fs::canonicalize(path).map_err(|_| Stop::NoFolder(path.clone()))?;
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
                    Arc::from(entry.open_with_secret(secret.as_ref().map(|text| text.as_str()), transport())?)
                }
            };
            let scoped = ScopedDrive::new(drive, &format!("{FOLDER}/"), true)?;
            Ok((Arc::new(scoped), RECHECK))
        }
    }
}

/// The name that the keys of the space are kept under in the keyring. The accounts of a computer have one keyring, and each is a member of its own.
fn service_name(job: &Job) -> String {
    let account = match (&job.file, &job.call) {
        (Some(file), _) => file.account.as_str(),
        (None, Call::Share { account, .. } | Call::Join { account, .. }) => account.as_str(),
        (None, Call::Look | Call::Read | Call::Invite { .. } | Call::Withdraw { .. } | Call::AddComputer | Call::RemoveComputer { .. } | Call::TakeOut { .. }) => "",
    };
    match &job.place {
        Place::Folder(path) => format!("azworkspace:{account}:folder:{}", std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path)).display()),
        Place::Drive(id) => format!("azworkspace:{account}:drive:{id}"),
    }
}

fn host(job: &Job) -> Result<Host, Stop> {
    let (drive, recheck) = drive_of(job)?;
    let state = job.dir.join("space");
    let service = service_name(job);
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
    Answer { first: job.call.first(), of: job.file.as_ref().map(|file| file.member.clone()), result: work(&job).map(Box::new) }
}

fn work(job: &Job) -> Result<Found, Stop> {
    let is_share = matches!(job.call, Call::Share { .. });
    let service = match (&job.call, &job.service) {
        (Call::Share { name, .. }, _) => Service::connect(host(job)?, name).map_err(|e| match e {
            DriveError::Locked { .. } => Stop::Taken,
            e => Stop::Drive(e),
        })?,
        (Call::Join { code, .. }, _) => Service::join(host(job)?, code).map_err(|e| match e {
            DriveError::Denied { .. } | DriveError::InvalidConfig(_) => Stop::Said(Words::new("azworkspace-team-code-bad").arg("why", e.to_string())),
            e => Stop::Drive(e),
        })?,
        (_, Some(service)) => service.clone(),
        _ => Service::open(host(job)?).map_err(|e| match e {
            DriveError::Locked { .. } => Stop::NoKeys,
            e => Stop::Drive(e),
        })?,
    };
    let info = service.info()?;
    let members = service.members()?;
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
    file.ended = !info.active;
    let is_owner = members.iter().any(|member| member.id == file.member && member.rank == Rank::Owner);
    let mut found = Found {
        file,
        service: service.clone(),
        waits: false,
        arrivals: Vec::new(),
        strangers: Vec::new(),
        codes: Vec::new(),
        computers: Vec::new(),
        undone: Vec::new(),
        sent: Vec::new(),
        unread: Vec::new(),
        signed: Vec::new(),
        overtaken: Vec::new(),
        history: History::GoesOn,
        door: Door::Open,
        code: None,
        code_for: String::new(),
        problem: None,
    };
    if found.file.ended {
        found.file.read_at = job.now;
        return Ok(found);
    }
    let is_new = found.file.state.read == 0;
    let mut space = service.space(team::SPACE, is_share);
    let mut taken = TakenOut::Nobody;
    // An owner of the account whom an administrator put out of the space takes that one out of the account. Then the space is his again.
    if is_owner && !is_new && matches!(space, Err(DriveError::NotFound { .. } | DriveError::Denied { .. })) {
        taken = take_out(job, &service, &found.file);
        space = match taken {
            TakenOut::Nobody | TakenOut::OnlyKeyOf(_) => space,
            TakenOut::Somebody | TakenOut::Failed(_) => service.space(team::SPACE, false),
        };
    }
    let space = match space {
        Ok(space) => space,
        Err(DriveError::NotFound { .. } | DriveError::Denied { .. } | DriveError::Locked { .. }) if is_share => return Err(Stop::Taken),
        Err(DriveError::NotFound { .. } | DriveError::Denied { .. }) if is_owner && !is_new => {
            let (door, why) = match taken {
                TakenOut::OnlyKeyOf(address) => (Door::OnlyKeyOf(address), None),
                TakenOut::Failed(why) => (Door::ClosedToOwner, Some(why)),
                TakenOut::Nobody | TakenOut::Somebody => (Door::ClosedToOwner, None),
            };
            // Whoever closed it can be somebody whom the list does not have, or who was not let in yet: she can take out each of them.
            let is_nobody = |info: &MemberInfo| info.id != found.file.member && found.file.state.person_of(&info.id).is_none();
            found.strangers = service.members()?.into_iter().filter(is_nobody).map(|info| Arrival { address: info.name, member: info.id }).collect();
            return shut(job, found, door, why);
        }
        Err(DriveError::NotFound { .. } | DriveError::Denied { .. }) => {
            // Before the first line: nobody let him in yet. After it: the role was taken.
            (found.waits, found.file.ended, found.file.read_at) = (is_new, !is_new, job.now);
            return Ok(found);
        }
        Err(e) => return Err(Stop::Drive(e)),
    };
    if is_new {
        found.file.state = Team::new(&space.maker()?);
    }
    let before = found.file.state.clone();
    let mut history = read(&space, &mut found.file);
    if matches!(job.call, Call::Read) {
        // Nobody looks at the window now who could say that another history is right.
        return match (history?, undecided(&service)) {
            (History::GoesOn, None) => {
                found.file.read_at = job.now;
                Ok(found)
            }
            (History::GoesOn, Some(left)) => Err(Stop::Unfinished(left)),
            (History::Another, _) => Err(Stop::Another),
        };
    }
    let mut door = Door::NoKeyYet;
    // Somebody signed what nobody can read over, and it stays so until he is out: that does not wait for the list.
    if let Err(why) = &history {
        let why = why.clone();
        history = match take_out(job, &service, &found.file) {
            TakenOut::Nobody => Err(why),
            TakenOut::Somebody => read(&space, &mut found.file),
            TakenOut::OnlyKeyOf(address) => {
                door = Door::OnlyKeyOf(address);
                Err(why)
            }
            TakenOut::Failed(why) => Err(why),
        };
    }
    found.history = match history {
        Ok(history) => history,
        Err(DriveError::Locked { .. }) if is_share => return Err(Stop::Taken),
        Err(DriveError::Locked { .. }) => {
            found.waits = is_new;
            return shut(job, found, door, None);
        }
        Err(why @ DriveError::Corrupt { .. }) if !is_share => {
            found.waits = is_new;
            let door = damaged(&space, &before, &members, why);
            return shut(job, found, door, None);
        }
        Err(why) => return Err(Stop::Drive(why)),
    };
    // For as long as nobody has decided, this is the list of before.
    if undecided(&service).is_none() {
        found.file.read_at = job.now;
    }
    let mut trouble = Trouble(None);
    match write(job, &space, &before, &mut found) {
        Ok(()) => {}
        // It is shared when all of it is in the list. The button goes on where this stopped.
        Err(why) if is_share => return Err(why),
        // The list can be read, and nobody can write behind what is damaged.
        Err(Stop::Drive(why @ DriveError::Corrupt { .. })) => found.door = damaged(&space, &before, &members, why),
        Err(why) => {
            trouble.of::<(), Stop>(Err(why));
        }
    }
    show_who_holds_it_up(&mut found);
    // From here on nothing takes back what this look has read and written.
    let ended = tend(job, &service, &space, &mut found, &mut trouble);
    trouble.of(ended);
    found.problem = trouble.0.or_else(|| service.unfinished().into_iter().next().map(Stop::Unfinished)).map(|why| why.words());
    Ok(found)
}

/// Two histories that contradict each other, and nobody has decided which one is right.
fn undecided(service: &Service) -> Option<Unfinished> {
    service.unfinished().into_iter().find(|left| is_undecided(&left.work))
}

fn is_undecided(work: &Work) -> bool {
    match work {
        Work::SettleMembers | Work::SettleSpace { .. } | Work::SettleLog { .. } => true,
        Work::MendMembers | Work::MendSpace { .. } | Work::MendLog { .. } | Work::TakeBackMembers | Work::TakeBackSpace { .. } => false,
        Work::SayAgainMembers | Work::SayAgainSpace { .. } | Work::SayAgainLog { .. } | Work::RaiseVersion | Work::EndOldCodes => false,
        Work::NewKeys | Work::CloseLogs { .. } | Work::NoteLine { .. } => false,
    }
}

/// Brings the members of the space to what the list says, does what the call asks for, and looks who is there.
fn tend(job: &Job, service: &Service, space: &Space, found: &mut Found, trouble: &mut Trouble) -> Result<(), Stop> {
    // Whoever is among the members has a person in a list that is read after them: an invitation is made for a person that the list has.
    let members = service.members()?;
    read_again(space, found)?;
    if found.file.me().is_some_and(|(_, role)| role >= Role::Admin) {
        trouble.of(settle(service, space, &found.file, &members, &mut found.strangers));
        let is_behind = found.file.state.is_behind(job.now);
        if let Some(OldState::EndsNow) = trouble.of(end_the_old_state(space, is_behind)) {
            read_again(space, found)?;
        }
        found.arrivals = arrivals(&found.file.state, &members);
        found.codes = trouble.of(open_codes(service)).unwrap_or_default();
    }
    let removed = match &job.call {
        Call::Invite { address } => {
            found.code = trouble.of(invite(service, found, address));
            found.code_for.clone_from(address);
            None
        }
        Call::AddComputer => {
            found.code = trouble.of(service.invite_device());
            None
        }
        Call::Withdraw { id } => {
            trouble.of(service.withdraw(id));
            None
        }
        Call::RemoveComputer { device } => Some(remove_computer(service, device)),
        // The list can have this one by now.
        Call::TakeOut { member } if found.strangers.iter().any(|one| one.member == *member) => {
            found.strangers.retain(|one| one.member != *member);
            Some(remove_person(service, member))
        }
        Call::Share { .. } | Call::Join { .. } | Call::Look | Call::Read | Call::TakeOut { .. } => None,
    };
    if let Some(removed) = removed {
        trouble.of(match removed {
            Ok(Removed::Gone) => Ok(()),
            Ok(Removed::HasTheOnlyKey) => Err(Stop::LastKey),
            Err(why) => Err(Stop::Drive(why)),
        });
        // whoever has that computer signs nothing any more
        if let Some(OldState::EndsNow) = trouble.of(end_the_old_state(space, false)) {
            read_again(space, found)?;
        }
    }
    if matches!(job.call, Call::Invite { .. } | Call::Withdraw { .. }) {
        found.codes = trouble.of(open_codes(service)).unwrap_or_default();
    }
    found.computers = trouble.of(computers(service, &found.file.state)).unwrap_or_default();
    Ok(())
}

/// The space is there, and the person here cannot read it. What this computer has read holds, and the time when it was.
fn shut(job: &Job, mut found: Found, door: Door, why: Option<DriveError>) -> Result<Found, Stop> {
    if matches!(job.call, Call::Read) {
        return Err(Stop::Shut(door));
    }
    let mut trouble = Trouble(why.map(Stop::Drive));
    found.computers = trouble.of(computers(&found.service, &found.file.state)).unwrap_or_default();
    (found.door, found.problem) = (door, trouble.0.map(|why| why.words()));
    show_who_holds_it_up(&mut found);
    Ok(found)
}

/// Whoever holds the list up is taken out on the page People. When the list does not have him, he is shown as one of the strangers.
fn show_who_holds_it_up(found: &mut Found) {
    let Door::Damaged { by: Some(one), .. } = &found.door else { return };
    if found.file.state.person_of(&one.member).is_none() && !found.strangers.contains(one) {
        found.strangers.push(one.clone());
    }
}

/// The first thing that did not work, of several that do not need each other.
struct Trouble(Option<Stop>);

impl Trouble {
    fn of<T, E: Into<Stop>>(&mut self, result: Result<T, E>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(why) => {
                self.0.get_or_insert(why.into());
                None
            }
        }
    }
}

/// What became of the people whom the person here wants out of the account before the list is read or written.
enum TakenOut {
    /// There is none.
    Nobody,
    Somebody,
    /// He stays: nobody else has the key of the list.
    OnlyKeyOf(String),
    Failed(DriveError),
}

/// Takes out of the account whom the person here wants out: the people that he took out of the list, and the computer or the stranger that the call is
/// about. As the list of before allows it.
fn take_out(job: &Job, service: &Service, file: &TeamFile) -> TakenOut {
    let Some((_, mine)) = file.me().filter(|(_, role)| *role >= Role::Admin) else { return TakenOut::Nobody };
    let people = file.state.members();
    let goes = |change: &&Change| change.kind == team::Kind::Person && change.value.is_none();
    let mut taken = TakenOut::Nobody;
    for change in job.send.iter().filter(goes) {
        let Some((address, _, member)) = people.iter().find(|(address, role, member)| *address == change.id && *role <= mine && *member != file.member) else { continue };
        // Whoever is not in the account any more was taken out by somebody else.
        match service.closed_without_member(member) {
            Ok(closed) if !closed.is_empty() => return TakenOut::OnlyKeyOf(address.clone()),
            Ok(_) | Err(DriveError::NotFound { .. }) => {}
            Err(why) => return TakenOut::Failed(why),
        }
        match service.remove_member(member, true) {
            Ok(_) => taken = TakenOut::Somebody,
            Err(why) => return TakenOut::Failed(why),
        }
    }
    let (of_whom, removed) = match &job.call {
        Call::RemoveComputer { device } => {
            let of_whom = computers(service, &file.state).ok().and_then(|all| all.into_iter().find(|one| one.id == *device)).map(|one| one.address);
            (of_whom, remove_computer(service, device))
        }
        Call::TakeOut { member } if file.state.person_of(member).is_none() => {
            let of_whom = service.members().ok().and_then(|all| all.into_iter().find(|one| one.id == *member)).map(|one| one.name);
            (of_whom, remove_person(service, member))
        }
        Call::Share { .. } | Call::Join { .. } | Call::Look | Call::Read | Call::Invite { .. } | Call::Withdraw { .. } | Call::AddComputer | Call::TakeOut { .. } => return taken,
    };
    match removed {
        Ok(Removed::Gone) => TakenOut::Somebody,
        Ok(Removed::HasTheOnlyKey) => TakenOut::OnlyKeyOf(of_whom.unwrap_or_default()),
        Err(why) => TakenOut::Failed(why),
    }
}

/// Whether a computer went, or a person with all of them.
enum Removed {
    Gone,
    /// It stays: no other one has the key of the list.
    HasTheOnlyKey,
}

fn remove_computer(service: &Service, device: &str) -> Result<Removed, DriveError> {
    if !service.closed_without_device(device)?.is_empty() {
        return Ok(Removed::HasTheOnlyKey);
    }
    service.remove_device(device, true)?;
    Ok(Removed::Gone)
}

fn remove_person(service: &Service, member: &str) -> Result<Removed, DriveError> {
    if !service.closed_without_member(member)?.is_empty() {
        return Ok(Removed::HasTheOnlyKey);
    }
    service.remove_member(member, true)?;
    Ok(Removed::Gone)
}

/// The list cannot be read or written on: whose line it is, when somebody can tell.
fn damaged(space: &Space, state: &Team, members: &[MemberInfo], why: DriveError) -> Door {
    // drop: what cannot be told is not told; `why` has what the list says itself
    let member = space.log(team::LOG).and_then(|log| log.held_up_by()).ok().flatten();
    let by = member.and_then(|member| {
        let address = state.person_of(&member).map(|(address, _)| address).filter(|address| !address.is_empty());
        let address = address.or_else(|| members.iter().find(|info| info.id == member).map(|info| info.name.clone()))?;
        Some(Arrival { address, member })
    });
    Door::Damaged { by, why }
}

/// Reads the lines that came since, and judges each: all of them, or the file stays as it was. When the list has another history than the one that was
/// judged before, all of it is judged anew. The space keeps that history from being an old one ([`azlin_space_kit::log`]).
fn read(space: &Space, file: &mut TeamFile) -> Result<History, DriveError> {
    let log = space.log(team::LOG)?;
    let mut history = History::GoesOn;
    let mut tries = 0;
    let mut state = file.state.clone();
    loop {
        let lines = log.read(state.read + 1, PAGE)?;
        // Asked after the lines were read: whoever writes here can exchange his own last line while somebody reads.
        if state.read > 0 && log.mark(state.read)?.as_deref() != Some(state.mark.as_str()) {
            if tries == TRIES {
                return Err(DriveError::Conflict { key: team::LOG.to_string() });
            }
            tries += 1;
            history = History::Another;
            state = Team::new(&space.maker()?);
            continue;
        }
        for line in &lines {
            state.take(&Said { number: line.number, member: &line.member, at: line.at, text: &line.text });
        }
        // Only a line that was judged is remembered. What lies behind it is nobody's yet, and can be something else the next time.
        if let Some(last) = lines.last() {
            state.mark.clone_from(&last.mark);
        }
        if lines.len() < PAGE {
            file.state = state;
            return Ok(history);
        }
    }
}

fn read_again(space: &Space, found: &mut Found) -> Result<(), DriveError> {
    match read(space, &mut found.file)? {
        History::GoesOn => {}
        History::Another => found.history = History::Another,
    }
    found.sent.append(&mut found.unread);
    let state = &found.file.state;
    let (read, later): (Vec<_>, Vec<_>) = std::mem::take(&mut found.signed).into_iter().partition(|(number, _)| *number <= state.read);
    found.signed = later;
    // They were judged before they were signed, and a right can end in that moment.
    for (number, changes) in read {
        if let Some(refused) = state.refused.iter().find(|refused| refused.line == number && refused.by == found.file.member) {
            found.undone.extend(changes.iter().map(|change| Undone { key: key_of(change), name: state.name_in(change), why: refused.why.clone() }));
        }
    }
    Ok(())
}

/// Writes what the person here changed since `before`, on top of what the others changed meanwhile, and reads again. What could not be written stays
/// what he still has to say ([`Found::sent`]).
fn write(job: &Job, space: &Space, before: &Team, found: &mut Found) -> Result<(), Stop> {
    let mut open = job.send.clone();
    let written = write_open(job, space, before, found, &mut open);
    let is_open = |change: &Change| open.iter().any(|one| (one.kind, &one.id) == (change.kind, &change.id));
    found.unread = job.send.iter().filter(|change| !is_open(change)).cloned().collect();
    read_again(space, found)?;
    written
}

fn key_of(change: &Change) -> Key {
    (change.kind, change.id.clone())
}

/// Takes out of `open` what is dealt with, and says in [`Found::signed`] which line has what.
fn write_open(job: &Job, space: &Space, before: &Team, found: &mut Found, open: &mut Vec<Change>) -> Result<(), Stop> {
    let me = found.file.member.clone();
    // Whoever shares the workspace is in the list before anything else is: the rest is his to say.
    let is_own = |change: &Change| matches!(&job.call, Call::Share { name, .. } if change.kind == team::Kind::Person && change.id == *name);
    if let Call::Share { account, .. } = &job.call {
        for value in open.iter_mut().filter(|change| is_own(change)).filter_map(|change| change.value.as_mut()) {
            value["member"] = me.as_str().into();
            value["account"] = account.as_str().into();
        }
    }
    let mut unsure = None;
    let mut others = 0;
    'look: while !open.is_empty() {
        let log = space.log(team::LOG)?;
        let end = log.end()?;
        read_again(space, found)?;
        // The state that is judged and written on: a line that anybody adds behind it is one more look.
        let mut last = end.max(found.file.state.read);
        let first_only = open.iter().any(is_own);
        let (mut part, mut lost) = (Vec::new(), Vec::new());
        open.retain(|change| {
            if first_only && !is_own(change) {
                return true;
            }
            let (left, is_lost) = before.rebase(&found.file.state, change, &me);
            let stays = left.is_some();
            if is_lost {
                // Told when it is dealt with, and not each time that somebody else was first.
                if stays { &mut lost } else { &mut found.overtaken }.push(key_of(change));
            }
            part.extend(left);
            stays
        });
        if let Some(why) = unsure.take().filter(|_| !part.is_empty()) {
            // It may still come: a second line would say the same twice, or something that does not hold any more.
            return Err(Stop::Unsure(why));
        }
        let sorted = found.file.state.sort_out(&part, &me, job.now);
        for (key, why) in sorted.refused {
            let name = part.iter().find(|change| key_of(change) == key).map(|change| found.file.state.name_in(change)).unwrap_or_default();
            open.retain(|change| key_of(change) != key);
            found.undone.push(Undone { key, name, why });
        }
        for line in team::lines(&sorted.fit)? {
            match log.add(&line, Some(last)) {
                // What could not be noted the space tells by itself ([`Service::unfinished`]).
                Written::Done(number) | Written::Unnoted { number, .. } => last = number,
                Written::Theirs if others == TRIES => return Err(Stop::OthersFirst),
                Written::Theirs => {
                    others += 1;
                    continue 'look;
                }
                Written::Unsure { why, .. } => {
                    unsure = Some(why);
                    continue 'look;
                }
                Written::NotReached(why) | Written::Refused(why) => return Err(Stop::Drive(why)),
            }
            let said = team::keys_of(&line);
            open.retain(|change| !said.contains(&key_of(change)));
            found.overtaken.extend(lost.iter().filter(|key| said.contains(key)).cloned());
            found.signed.push((last, sorted.fit.iter().filter(|change| said.contains(&key_of(change))).cloned().collect()));
        }
    }
    Ok(())
}

/// Gives the members what the list says, and takes from everybody whom it took out. Whom it never had stays, and is one of the `strangers`.
fn settle(service: &Service, space: &Space, file: &TeamFile, members: &[MemberInfo], strangers: &mut Vec<Arrival>) -> Result<(), Stop> {
    let Some((_, my_role)) = file.me() else { return Ok(()) };
    let here = space.members()?;
    let mut trouble = Trouble(None);
    let people = file.state.members();
    for info in members.iter().filter(|info| info.id != file.member) {
        let Some((_, role, _)) = people.iter().find(|(_, _, member)| *member == info.id) else {
            // The one who made the space is the owner as long as the list names no other; a person who is still to be let in waits.
            if file.state.person_of(&info.id).is_some() || file.state.expects(&info.name) {
                continue;
            }
            if !file.state.took_out(&info.id) {
                let one = Arrival { address: info.name.clone(), member: info.id.clone() };
                if !strangers.contains(&one) {
                    strangers.push(one);
                }
                continue;
            }
            if let Err(e) = service.remove_member(&info.id, true) {
                // Only an owner takes an administrator out. The space is closed for him at once all the same.
                let closed = here.iter().any(|member| member.id == info.id).then(|| space.revoke(&info.id));
                let why = match (&e, closed) {
                    (DriveError::Denied { .. }, None | Some(Ok(_))) => Stop::Said(Words::new("azworkspace-team-owner-finishes").arg("address", &info.name)),
                    _ => Stop::Drive(e.clone()),
                };
                trouble.of::<(), Stop>(Err(why));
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
            trouble.of(service.set_rank(&info.id, rank));
        }
        let has = here.iter().find(|member| member.id == info.id).map(|member| member.role);
        if has != Some(wanted) {
            trouble.of(space.grant(&info.id, wanted));
        }
    }
    trouble.0.map_or(Ok(()), Err)
}

/// Whether somebody could still sign as of before.
enum OldState {
    HadEnded,
    /// With the line that was written just now.
    EndsNow,
}

/// Somebody who lost something can sign as of before until the log has a line from after it: this is that line. So does one say that a day has come on which
/// a right ended (`is_behind`).
fn end_the_old_state(space: &Space, is_behind: bool) -> Result<OldState, Stop> {
    let log = space.log(team::LOG)?;
    if !is_behind && log.is_settled()? {
        return Ok(OldState::HadEnded);
    }
    match log.add("", None) {
        // What could not be noted the space tells by itself ([`Service::unfinished`]).
        Written::Done(_) | Written::Unnoted { .. } => Ok(OldState::EndsNow),
        Written::Theirs => Err(Stop::OthersFirst),
        Written::Unsure { why, .. } => Err(Stop::Unsure(why)),
        Written::NotReached(why) | Written::Refused(why) => Err(Stop::Drive(why)),
    }
}

/// The members who used the code of a person and are not that person yet.
fn arrivals(state: &Team, members: &[MemberInfo]) -> Vec<Arrival> {
    members
        .iter()
        .filter(|info| !info.devices.is_empty() && state.expects(&info.name) && state.person_of(&info.id).is_none())
        .map(|info| Arrival { address: info.name.clone(), member: info.id.clone() })
        .collect()
}

fn open_codes(service: &Service) -> Result<Vec<OpenCode>, DriveError> {
    let codes = service.invitations()?;
    Ok(codes.into_iter().map(|code| OpenCode { id: code.id, address: code.member, until: code.until }).collect())
}

/// A code for the person `address`. The one of before ends: one code, one person.
fn invite(service: &Service, found: &Found, address: &str) -> Result<Zeroizing<String>, Stop> {
    if !found.file.state.expects(address) {
        return Err(Stop::Said(Words::new("azworkspace-team-not-expected").arg("address", address)));
    }
    for code in found.codes.iter().filter(|code| code.address == address) {
        service.withdraw(&code.id)?;
    }
    Ok(service.invite_member(address)?)
}

/// The computers of the people, by the address of each.
fn computers(service: &Service, state: &Team) -> Result<Vec<Computer>, DriveError> {
    let members = service.members()?;
    let address = |device: &str| {
        let info = members.iter().find(|info| info.devices.iter().any(|one| one == device))?;
        state.person_of(&info.id).map(|(address, _)| if address.is_empty() { info.name.clone() } else { address })
    };
    let devices = service.devices()?;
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
    let away = |why: String| if now.saturating_sub(read_at) <= LIST_HOLDS_SECS { Ok(file) } else { Err(Words::new("azworkspace-team-too-old").arg("why", why)) };
    let file = match work(&job) {
        Ok(found) => found.file,
        // Only a place that does not answer lets the list of the last day hold.
        Err(Stop::Drive(why @ (DriveError::Transport(_) | DriveError::Io(_)))) => away(short(&why))?,
        Err(Stop::NoFolder(path)) => away(path)?,
        Err(why @ (Stop::Drive(_) | Stop::NoKeys | Stop::Taken | Stop::Shut(_) | Stop::Another | Stop::OthersFirst | Stop::Unsure(_) | Stop::LastKey | Stop::Unfinished(_) | Stop::Said(_))) => return Err(why.words()),
    };
    file.signed(workspace).ok_or_else(|| Words::new("azworkspace-team-not-yours"))
}

#[cfg(test)]
#[path = "ws_team_work_test.rs"]
mod ws_team_work_test;
