//! The work of a shared workspace (`ws_team`), on a worker: it opens the space, reads the signed list, writes what the person here changed, and lets
//! people in and out as the list says.
//!
//! The space is one of `azlin-space-kit`. It lies in a folder of a file server or on a drive of AzDrive's list, and whoever keeps those bytes reads
//! nothing and forges nothing. What counts of a line is decided by `azworkspace_core::team`, on every computer for itself.
//!
//! A workspace can lie on an Azlin storage as well. There the account says who the people are, and [`crate::ws_azlin_work`] does the work. The list is
//! read and written here for both ([`crate::ws_list`]).

use std::{path::PathBuf, sync::Arc, time::Duration};

use azlin_space_kit::{AccountInfo, CodeState, Host, MemberInfo, Rank, Role as SpaceRole, Service, ServiceFolder, Space, Unfinished, Work, Written};
use azul_storage::{
    config::{keyring_key, DriveAuth, DriveEntry, DriveLocation, DrivesFile},
    keyring::KeyringStore,
    meta::RestoreSource,
    Drive, DriveError, ScopedDrive,
};
use azul_storage_azul::azul_transport::AzulTransport;
use azworkspace_core::{
    access::{
        audit,
        shared::{self, Entry},
    },
    admin_model::{Id, Role},
    secret_stores::Zeroizing,
    team::{self, Change, Key, Said, Team},
    team_file::{Place, Standing, TeamFile},
    words::Words,
};

use crate::{
    ws_azlin::AzlinHere,
    ws_azlin_work::{self, OnAccount},
    ws_list::{ListSpace, OldRights},
    ws_sign_out::Kind,
};

/// The folder of the space in the folder, and on the drive, that was chosen.
const FOLDER: &str = "AzWorkspace";
/// The most lines that are read at once.
const PAGE: usize = 500;
/// The most entries of the log of rights that one look brings into the space, and how many of its last lines are read for the page.
const ENTRIES: usize = 200;
/// How often what the person here changed is put on top of what somebody else was first with, in one look.
const TRIES: usize = 8;
/// How long what the drive said of the members is good, for one that is behind a network.
const RECHECK: Duration = Duration::from_secs(5);

/// Why a computer goes out of the workspace. It decides what becomes of the links that were made on it: those to documents, and those that let others
/// add files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Leaves {
    /// Its person has another one now. The links go on: the computer that takes it out signs them in its place.
    Replaced,
    /// It is lost, stolen, sold, or somebody else's. The links end, because whoever has it could have made some.
    Lost,
}

/// What the work does before it reads the list.
#[derive(Clone)]
pub(crate) enum Call {
    /// Makes the space. The person here is in it first, with the id of the own account.
    Share { person: Id, account: String },
    /// With the id of the own account.
    Join { code: Zeroizing<String>, account: String },
    /// This computer is in the Azlin account of a team already: finds the list there. With the id of the own account.
    Enter { account: String },
    /// Reads, and writes what the person here changed.
    Look,
    /// A code for this person.
    Invite { person: Id },
    /// Takes the code `id` back.
    Withdraw { id: String },
    /// A code for one more computer of the person here.
    AddComputer,
    RemoveComputer { device: String, leaves: Leaves },
    /// Takes a member out whom the list does not have ([`Found::strangers`]).
    TakeOut { member: String },
    /// Somebody has read that the code `id` was used a second time ([`Found::tried`]).
    ForgetTried { id: String },
    /// What only an Azlin account has.
    Azlin(ws_azlin_work::Ask),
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
            Call::Join { .. } | Call::Enter { .. } => First::Joins,
            Call::Look | Call::Invite { .. } | Call::Withdraw { .. } | Call::AddComputer | Call::RemoveComputer { .. } | Call::TakeOut { .. } | Call::ForgetTried { .. } | Call::Azlin(_) => First::No,
        }
    }
}

/// The way to the space of the workspace, kept from one look to the next.
#[derive(Clone)]
pub(crate) enum Connection {
    /// The space in a folder or a bucket of one's own.
    OwnDrive(Service),
    Azlin(Arc<AzlinHere>),
}

impl Connection {
    pub(crate) const fn own_drive(&self) -> Option<&Service> {
        match self {
            Connection::OwnDrive(service) => Some(service),
            Connection::Azlin(_) => None,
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
    pub(crate) service: Option<Connection>,
    /// The Azlin account of this computer, when it has one that is open.
    pub(crate) azlin: Option<Arc<AzlinHere>>,
    pub(crate) keyring: Arc<dyn KeyringStore>,
    /// The folder of the workspace on this computer.
    pub(crate) dir: PathBuf,
    /// AzDrive's list of drives.
    pub(crate) drives: Option<PathBuf>,
    pub(crate) now: u64,
    /// The page of the log of rights is open: what the other computers wrote there is read, too.
    pub(crate) shows_log: bool,
}

impl Job {
    /// What it does, as far as a sign-out goes. What a look writes is in the workspace already, and the next look writes it.
    pub(crate) const fn kind(&self) -> Kind {
        match &self.call {
            Call::Look => Kind::Looks,
            Call::Share { .. } | Call::Join { .. } | Call::Enter { .. } | Call::Invite { .. } | Call::Withdraw { .. } | Call::AddComputer => Kind::Changes,
            Call::RemoveComputer { .. } | Call::TakeOut { .. } | Call::ForgetTried { .. } => Kind::Changes,
            Call::Azlin(ask) => ask.kind(),
        }
    }
}

/// Somebody of the space, with the name there: the id of a person, whom the list may not have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Arrival {
    pub(crate) person: Id,
    pub(crate) member: String,
}

/// Somebody who used the code of a person and is not that person in the list yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Newcomer {
    pub(crate) person: Id,
    pub(crate) member: String,
    pub(crate) vouched: Vouched,
}

/// Whether the code that a newcomer came with is the answer already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Vouched {
    /// Somebody made it who may let this person in, and may do so now: the newcomer comes in without a press.
    Yes,
    /// Somebody has to press: the person gets more than a member has, whoever made the code has lost that right, several came for one person, or the last
    /// day of the code is over by the clock of this computer.
    No,
}

/// Somebody came with a code that was used already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tried {
    /// The id of the code.
    pub(crate) id: String,
    pub(crate) person: Id,
    pub(crate) at: u64,
}

/// Whom a code is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ForWhom {
    /// One more computer of the person here.
    OwnComputer,
    Person(Id),
}

/// A code that was made now. It is a secret until somebody has used it.
#[derive(Clone)]
pub(crate) struct Made {
    /// The id of the code, which is no secret.
    pub(crate) id: String,
    pub(crate) for_whom: ForWhom,
    pub(crate) code: Zeroizing<String>,
    /// The last second in which it works, since 1970.
    pub(crate) until: u64,
}

impl std::fmt::Debug for Made {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Made").field("for_whom", &self.for_whom).field("until", &self.until).finish_non_exhaustive()
    }
}

/// A code that nobody has used yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpenCode {
    pub(crate) id: String,
    pub(crate) person: Id,
    pub(crate) until: u64,
}

/// A computer of a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Computer {
    pub(crate) id: String,
    pub(crate) person: Id,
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
    /// Nobody but this person has the key of the list: when he goes, nobody reads it any more.
    OnlyKeyOf(Id),
    /// The person here may read, and no computer that has the key was there since to hand it on.
    NoKeyYet,
    /// Something is missing or was exchanged in the list, or somebody pretends it: `by` is whose line shows it, when that can be told. A computer that has
    /// read more puts it right.
    Damaged { by: Option<Arrival>, why: DriveError },
}

impl Door {
    /// `name` says what a person is called.
    pub(crate) fn words(&self, name: &dyn Fn(&str) -> String) -> Option<Words> {
        match self {
            Door::Open => None,
            Door::ClosedToOwner => Some(Words::new("azworkspace-team-shut-out")),
            Door::OnlyKeyOf(person) => Some(Words::new("azworkspace-team-only-key").arg("name", name(person))),
            Door::NoKeyYet => Some(Words::new("azworkspace-team-no-key-yet")),
            Door::Damaged { by: Some(one), why } => Some(Words::new("azworkspace-team-held-up").arg("name", name(&one.person)).arg("why", short(why))),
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
    /// Others wrote into the list each time that this computer wanted to.
    OthersFirst,
    /// A line was sent, and it is not certain that the list has it.
    Unsure(DriveError),
    /// The only computer that has the key of the list cannot go.
    LastKey,
    /// Work of the space that is still to be done.
    Unfinished(Unfinished),
    /// Only an owner takes this person out of the space for good. It is closed for him already.
    OwnerFinishes(Id),
    /// The list has no such person who is still to come.
    NotExpected(Id),
    /// Nobody joins with this code: what became of it, and what the space said.
    Code { state: CodeState, why: DriveError },
    /// It cannot be, and the words say why.
    Said(Words),
    /// The Azlin account says it.
    Account(ws_azlin_work::No),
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
    /// `name` says what a person is called.
    pub(crate) fn words(&self, name: &dyn Fn(&str) -> String) -> Words {
        let with = |key: &str, why: &DriveError| Words::new(key).arg("why", short(why));
        match self {
            Stop::Drive(why) => drive_words(why),
            Stop::NoFolder(path) => Words::new("azworkspace-folder-missing").arg("folder", path),
            Stop::NoKeys => Words::new("azworkspace-team-no-own-keys"),
            Stop::Taken => Words::new("azworkspace-team-place-taken"),
            Stop::OthersFirst => Words::new("azworkspace-team-others-first"),
            Stop::Unsure(why) => with("azworkspace-team-unsure", why),
            Stop::LastKey => Words::new("azworkspace-team-last-key"),
            Stop::Unfinished(left) => with(
                match &left.work {
                    // Whoever lost a right may still use it as of before.
                    Work::NewKeys | Work::CloseLogs { .. } | Work::EndOldCodes => "azworkspace-team-unfinished-out",
                    // It is written, and this computer would not see when somebody takes it away.
                    Work::NoteLine { .. } => "azworkspace-team-unfinished-note",
                    Work::FixMembers | Work::FixSpace { .. } | Work::FixLog { .. } | Work::TakeBackMembers | Work::TakeBackSpace { .. } | Work::SayAgainMembers => "azworkspace-team-unfinished",
                    Work::SayAgainSpace { .. } | Work::SayAgainLog { .. } | Work::TakeInIndex { .. } | Work::TellLostChanges { .. } => "azworkspace-team-unfinished",
                    Work::SettleMembers | Work::SettleSpace { .. } | Work::SettleLog { .. } => "azworkspace-team-undecided",
                },
                &left.why,
            ),
            Stop::OwnerFinishes(person) => Words::new("azworkspace-team-owner-finishes").arg("name", name(person)),
            Stop::NotExpected(person) => Words::new("azworkspace-team-not-expected").arg("name", name(person)),
            Stop::Code { state, why } => match state {
                CodeState::Used => Words::new("azworkspace-team-code-used"),
                CodeState::TakenBack => Words::new("azworkspace-team-code-back"),
                CodeState::Ended => Words::new("azworkspace-team-code-ended"),
                CodeState::NotOfThisAccount => Words::new("azworkspace-team-code-other"),
                CodeState::Open => with("azworkspace-team-code-bad", why),
            },
            Stop::Said(words) => words.clone(),
            Stop::Account(why) => why.words(name),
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
    pub(crate) service: Connection,
    /// The person here joined, and nobody let him in yet.
    pub(crate) waits: bool,
    pub(crate) arrivals: Vec<Newcomer>,
    /// Members of the space whom the list does not have and never had: it may not be whole yet, or somebody let them in past it. When the list is held up
    /// or the space is closed, whoever can have done it and is no person of the list.
    pub(crate) strangers: Vec<Arrival>,
    pub(crate) codes: Vec<OpenCode>,
    /// The codes that somebody came with a second time.
    pub(crate) tried: Vec<Tried>,
    /// Who never came, and whose last code is over by its last day.
    pub(crate) ran_out: Vec<Id>,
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
    /// The code that was asked for.
    pub(crate) code: Option<Made>,
    /// What the shared log of rights says and the file of this computer does not. `None`: it was not read.
    pub(crate) log: Option<Vec<Entry>>,
    /// Something did not work after the list was read.
    pub(crate) problem: Option<Stop>,
    /// What the Azlin account says. `None` for a workspace in another place.
    pub(crate) account: Option<OnAccount>,
}

impl Found {
    /// The result before the first step: the list as it is in `file`, and the door is open.
    pub(crate) fn new(file: TeamFile, service: Connection) -> Found {
        Found {
            file,
            service,
            waits: false,
            arrivals: Vec::new(),
            strangers: Vec::new(),
            codes: Vec::new(),
            tried: Vec::new(),
            ran_out: Vec::new(),
            computers: Vec::new(),
            undone: Vec::new(),
            sent: Vec::new(),
            unread: Vec::new(),
            signed: Vec::new(),
            overtaken: Vec::new(),
            history: History::GoesOn,
            door: Door::Open,
            code: None,
            log: None,
            problem: None,
            account: None,
        }
    }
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

pub(crate) fn short(error: &impl std::fmt::Display) -> String {
    error.to_string().chars().take(300).collect()
}

/// What a drive says, in words.
fn drive_words(error: &DriveError) -> Words {
    let key = match error {
        DriveError::Transport(_) | DriveError::Io(_) => "azworkspace-team-place-down",
        DriveError::NotArrived { .. } => "azworkspace-team-on-the-way",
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
        // `run` sends such a job to `ws_azlin_work`: there the servers keep the members, and not a file on a drive.
        Place::Azlin { .. } => Err(Stop::Account(ws_azlin_work::No::NoAccountHere)),
    }
}

/// The name that the keys of the space are kept under in the keyring. The accounts of a computer have one keyring, and each is a member of its own.
fn service_name(job: &Job) -> String {
    let account = match (&job.file, &job.call) {
        (Some(file), _) => file.account.as_str(),
        (None, Call::Share { account, .. } | Call::Join { account, .. }) => account.as_str(),
        (None, Call::Enter { .. } | Call::Look | Call::Invite { .. } | Call::Withdraw { .. } | Call::AddComputer | Call::RemoveComputer { .. }) => "",
        (None, Call::TakeOut { .. } | Call::ForgetTried { .. } | Call::Azlin(_)) => "",
    };
    match &job.place {
        Place::Folder(path) => format!("azworkspace:{account}:folder:{}", std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path)).display()),
        Place::Drive(id) => format!("azworkspace:{account}:drive:{id}"),
        Place::Azlin { .. } => format!("azworkspace:{account}:azlin"),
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
    let found = match &job.place {
        Place::Folder(_) | Place::Drive(_) => work(&job),
        Place::Azlin { space } => ws_azlin_work::work(&job, space.as_deref()),
    };
    Answer { first: job.call.first(), of: job.file.as_ref().map(|file| file.member.clone()), result: found.map(Box::new) }
}

/// Why nobody joins with `code`: what became of it, as the members of the space say.
fn refused(job: &Job, code: &str, why: DriveError) -> Stop {
    match why {
        DriveError::Denied { .. } | DriveError::InvalidConfig(_) => {
            // drop: a place that cannot say what became of the code leaves what the space said
            let state = host(job).ok().and_then(|host| Service::code_state(&host, code).ok());
            match state {
                Some(state) => Stop::Code { state, why },
                None => Stop::Said(Words::new("azworkspace-team-code-bad").arg("why", short(&why))),
            }
        }
        why => Stop::Drive(why),
    }
}

fn work(job: &Job) -> Result<Found, Stop> {
    let is_share = matches!(job.call, Call::Share { .. });
    let service = match (&job.call, job.service.as_ref().and_then(Connection::own_drive)) {
        (Call::Share { person, .. }, _) => Service::connect(host(job)?, person).map_err(|e| match e {
            DriveError::Locked { .. } => Stop::Taken,
            e => Stop::Drive(e),
        })?,
        (Call::Join { code, .. }, _) => Service::join(host(job)?, code).map_err(|why| refused(job, code, why))?,
        (_, Some(service)) => service.clone(),
        _ => Service::open(host(job)?).map_err(|e| match e {
            DriveError::Locked { .. } => Stop::NoKeys,
            e => Stop::Drive(e),
        })?,
    };
    let info = service.info()?;
    // This computer was removed, or the account is locked. Stop here, because all following steps need its keys.
    if !info.active {
        let file = job.file.clone().ok_or_else(|| Words::new("azworkspace-team-nobody"))?;
        return Ok(ended(job, &service, &info, file));
    }
    let members = service.members()?;
    let mut file = match &job.file {
        Some(file) => file.clone(),
        None => {
            let me = members.iter().find(|member| member.devices.contains(&info.device)).ok_or_else(|| Words::new("azworkspace-team-nobody"))?;
            let account = match &job.call {
                Call::Share { account, .. } | Call::Join { account, .. } => account.as_str(),
                _ => "",
            };
            let mut file = TeamFile::new(job.place.clone(), &me.id, account);
            // what was done before the workspace was shared stays on this computer
            file.access_shared = audit::check(&job.dir)?.events.last().map_or(0, |last| last.seq);
            file
        }
    };
    file.standing = Standing::In;
    let is_owner = members.iter().any(|member| member.id == file.member && member.rank == Rank::Owner);
    let mut found = Found::new(file, Connection::OwnDrive(service.clone()));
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
                TakenOut::OnlyKeyOf(person) => (Door::OnlyKeyOf(person), None),
                TakenOut::Failed(why) => (Door::ClosedToOwner, Some(why)),
                TakenOut::Nobody | TakenOut::Somebody => (Door::ClosedToOwner, None),
            };
            // Whoever closed it can be somebody whom the list does not have, or who was not let in yet: she can take out each of them.
            let is_nobody = |info: &MemberInfo| info.id != found.file.member && found.file.state.person_of(&info.id).is_none();
            found.strangers = service.members()?.into_iter().filter(is_nobody).map(|info| Arrival { person: info.name, member: info.id }).collect();
            return Ok(shut(&service, found, door, why));
        }
        Err(DriveError::NotFound { .. } | DriveError::Denied { .. }) => {
            // Before the first line: nobody let him in yet. After it: the role was taken.
            found.file.standing = if is_new { Standing::In } else { Standing::Closed };
            (found.waits, found.file.read_at) = (is_new, job.now);
            return Ok(found);
        }
        Err(e) => return Err(Stop::Drive(e)),
    };
    if is_new {
        found.file.state = Team::new(&space.maker()?);
    }
    let before = found.file.state.clone();
    let mut history = read(&space, &mut found.file);
    let mut door = Door::NoKeyYet;
    // Somebody signed what nobody can read over, and it stays so until he is out: that does not wait for the list.
    if let Err(why) = &history {
        let why = why.clone();
        history = match take_out(job, &service, &found.file) {
            TakenOut::Nobody => Err(why),
            TakenOut::Somebody => read(&space, &mut found.file),
            TakenOut::OnlyKeyOf(person) => {
                door = Door::OnlyKeyOf(person);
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
            return Ok(shut(&service, found, door, None));
        }
        Err(why @ DriveError::Corrupt { .. }) if !is_share => {
            found.waits = is_new;
            let door = damaged(&space, &before, &members, why);
            return Ok(shut(&service, found, door, None));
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
    found.problem = trouble.0.or_else(|| service.unfinished().into_iter().next().map(Stop::Unfinished));
    Ok(found)
}

/// The result for a computer that may not act in the account any more. If it was removed, its keys are deleted. Only then it counts as `Standing::Out`: if
/// the keyring reports an error, the standing is `Closed`, and the next look tries to delete the keys again.
fn ended(job: &Job, service: &Service, info: &AccountInfo, file: TeamFile) -> Found {
    let mut found = Found::new(file, Connection::OwnDrive(service.clone()));
    found.file.read_at = job.now;
    found.file.standing = Standing::Closed;
    if !info.locked_down {
        match service.forget_device() {
            Ok(()) => found.file.standing = Standing::Out,
            Err(why) => found.problem = Some(Stop::Drive(why)),
        }
    }
    found
}

/// Two histories that contradict each other, and nobody has decided which one is right.
fn undecided(service: &Service) -> Option<Unfinished> {
    service.unfinished().into_iter().find(|left| is_undecided(&left.work))
}

fn is_undecided(work: &Work) -> bool {
    match work {
        Work::SettleMembers | Work::SettleSpace { .. } | Work::SettleLog { .. } => true,
        Work::FixMembers | Work::FixSpace { .. } | Work::FixLog { .. } | Work::TakeBackMembers | Work::TakeBackSpace { .. } => false,
        Work::SayAgainMembers | Work::SayAgainSpace { .. } | Work::SayAgainLog { .. } | Work::EndOldCodes => false,
        Work::TakeInIndex { .. } | Work::TellLostChanges { .. } => false,
        Work::NewKeys | Work::CloseLogs { .. } | Work::NoteLine { .. } => false,
    }
}

/// Brings the members of the space to what the list says, does what the call asks for, and looks who is there.
fn tend(job: &Job, service: &Service, space: &Space, found: &mut Found, trouble: &mut Trouble) -> Result<(), Stop> {
    // Whoever is among the members has a person in a list that is read after them: an invitation is made for a person that the list has.
    let members = service.members()?;
    let invited = trouble.of(service.invitations()).unwrap_or_default();
    read_again(space, found)?;
    if found.file.me().is_some_and(|(_, role)| role >= Role::Admin) {
        trouble.of(settle(service, space, &found.file, &members, &mut found.strangers));
        let is_behind = found.file.state.is_behind(job.now);
        if let Some(OldState::EndsNow) = trouble.of(end_the_old_state(space, is_behind)) {
            read_again(space, found)?;
        }
        found.arrivals = newcomers(service, &found.file.state, &members, job.now, trouble);
        match undecided(service) {
            None => end_vain_codes(service, &found.file.state, &invited, trouble),
            // Two histories that contradict each other end no code: the right one can have the person. And they let nobody in by themselves: the code can
            // be one that was taken back in the other.
            Some(_) => found.arrivals.iter_mut().for_each(|one| one.vouched = Vouched::No),
        }
        found.codes = trouble.of(open_codes(service)).unwrap_or_default();
        found.tried = trouble.of(tried(service, &members)).unwrap_or_default();
        found.ran_out = trouble.of(service.ran_out()).unwrap_or_default();
        found.ran_out.retain(|person| found.file.state.expects(person));
        let said = service.info().map_err(Stop::from).and_then(|info| share_log(job, &info.device, space, found));
        trouble.of(said);
    }
    let removed = match &job.call {
        Call::Invite { person } => {
            found.code = trouble.of(invite(service, found, person));
            None
        }
        Call::AddComputer => {
            found.code = trouble.of(invite_computer(service, &members, &found.file.member));
            None
        }
        Call::ForgetTried { id } => {
            if trouble.of(service.forget_second_use(id)).is_some() {
                found.tried.retain(|one| one.id != *id);
            }
            None
        }
        Call::Withdraw { id } => {
            trouble.of(service.withdraw(id));
            None
        }
        Call::RemoveComputer { device, leaves } => Some(remove_computer(service, device, *leaves)),
        // The list can have this one by now.
        Call::TakeOut { member } if found.strangers.iter().any(|one| one.member == *member) => {
            found.strangers.retain(|one| one.member != *member);
            Some(remove_person(service, member))
        }
        Call::Share { .. } | Call::Join { .. } | Call::Enter { .. } | Call::Look | Call::TakeOut { .. } => None,
        // It is for a workspace on an Azlin storage.
        Call::Azlin(_) => None,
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

/// Brings the new entries of this computer's log of rights into the space, where the member signs them, and reads what the others wrote there when the page
/// is open. What is not in the space yet comes with the next look.
pub(crate) fn share_log(job: &Job, device: &str, space: &dyn ListSpace, found: &mut Found) -> Result<(), Stop> {
    let own = audit::check(&job.dir)?.events;
    let open = shared::still_to_say(&own, found.file.access_shared);
    if open.is_empty() && !job.shows_log {
        return Ok(());
    }
    let log = space.list_log(shared::LOG)?;
    for event in open.iter().take(ENTRIES) {
        match log.put(&shared::line_of(event)?, None) {
            Written::Done(_) | Written::Unnoted { .. } => found.file.access_shared = event.seq,
            // Somebody else writes at this moment. An entry that is said twice is shown once.
            Written::Theirs => return Ok(()),
            Written::Unsure { why, .. } | Written::NotReached(why) | Written::Refused(why) => return Err(Stop::Drive(why)),
        }
    }
    if job.shows_log {
        let last = log.last()?;
        let lines = log.lines(last.saturating_sub(ENTRIES as u64) + 1, ENTRIES)?;
        let said: Vec<shared::Said> = lines.iter().filter_map(|line| shared::Said::read(&line.member, &line.device, &line.text)).collect();
        found.log = Some(shared::beside(&own, &said, device));
    }
    Ok(())
}

/// The space is there, and the person here cannot read it. What this computer has read holds, and the time when it was.
fn shut(service: &Service, mut found: Found, door: Door, why: Option<DriveError>) -> Found {
    let mut trouble = Trouble(why.map(Stop::Drive));
    found.computers = trouble.of(computers(service, &found.file.state)).unwrap_or_default();
    (found.door, found.problem) = (door, trouble.0);
    show_who_holds_it_up(&mut found);
    found
}

/// Whoever holds the list up is taken out on the page People. When the list does not have him, he is shown as one of the strangers.
pub(crate) fn show_who_holds_it_up(found: &mut Found) {
    let Door::Damaged { by: Some(one), .. } = &found.door else { return };
    if found.file.state.person_of(&one.member).is_none() && !found.strangers.contains(one) {
        found.strangers.push(one.clone());
    }
}

/// The first thing that did not work, of several that do not need each other.
pub(crate) struct Trouble(pub(crate) Option<Stop>);

impl Trouble {
    pub(crate) fn of<T, E: Into<Stop>>(&mut self, result: Result<T, E>) -> Option<T> {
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
    OnlyKeyOf(Id),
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
        let Some((person, _, member)) = people.iter().find(|(person, role, member)| *person == change.id && *role <= mine && *member != file.member) else { continue };
        // An owner stays until the wait is over, whatever the workspace of this computer says.
        if file.state.has_to_wait(person, &file.member, job.now) {
            continue;
        }
        // Whoever is not in the account any more was taken out by somebody else.
        match service.closed_without_member(member) {
            Ok(closed) if !closed.is_empty() => return TakenOut::OnlyKeyOf(person.clone()),
            Ok(_) | Err(DriveError::NotFound { .. }) => {}
            Err(why) => return TakenOut::Failed(why),
        }
        match service.remove_member(member, true) {
            Ok(_) => taken = TakenOut::Somebody,
            Err(why) => return TakenOut::Failed(why),
        }
    }
    let (of_whom, removed) = match &job.call {
        Call::RemoveComputer { device, leaves } => {
            let of_whom = computers(service, &file.state).ok().and_then(|all| all.into_iter().find(|one| one.id == *device)).map(|one| one.person);
            (of_whom, remove_computer(service, device, *leaves))
        }
        Call::TakeOut { member } if file.state.person_of(member).is_none() => {
            let there = match service.members() {
                Ok(all) => all.into_iter().find(|one| one.id == *member),
                Err(why) => return TakenOut::Failed(why),
            };
            // The person is already removed, by another owner or earlier in this look. The look gets here twice if the space is closed and its list
            // has no key.
            let Some(stranger) = there else { return taken };
            (Some(stranger.name), remove_person(service, member))
        }
        Call::Share { .. } | Call::Join { .. } | Call::Enter { .. } | Call::Look | Call::Invite { .. } | Call::Withdraw { .. } | Call::AddComputer => return taken,
        Call::TakeOut { .. } | Call::ForgetTried { .. } | Call::Azlin(_) => return taken,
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

fn remove_computer(service: &Service, device: &str, leaves: Leaves) -> Result<Removed, DriveError> {
    if !service.closed_without_device(device)?.is_empty() {
        return Ok(Removed::HasTheOnlyKey);
    }
    // Whoever has a lost one is out before anything else happens. For one that is replaced the space first takes its links over.
    let at_once = match leaves {
        Leaves::Replaced => false,
        Leaves::Lost => true,
    };
    service.remove_device(device, at_once)?;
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
        let person = state.person_of(&member).map(|(person, _)| person).filter(|person| !person.is_empty());
        let person = person.or_else(|| members.iter().find(|info| info.id == member).map(|info| info.name.clone()))?;
        Some(Arrival { person, member })
    });
    Door::Damaged { by, why }
}

/// Reads the lines that came since, and judges each: all of them, or the file stays as it was. When the list has another history than the one that was
/// judged before, all of it is judged anew. The space keeps that history from being an old one ([`azlin_space_kit::log`]).
pub(crate) fn read(space: &dyn ListSpace, file: &mut TeamFile) -> Result<History, DriveError> {
    let log = space.list_log(team::LOG)?;
    let mut history = History::GoesOn;
    let mut tries = 0;
    let mut state = file.state.clone();
    loop {
        let lines = log.lines(state.read + 1, PAGE)?;
        // Asked after the lines were read: whoever writes here can exchange his own last line while somebody reads.
        if state.read > 0 && log.mark_of(state.read)?.as_deref() != Some(state.mark.as_str()) {
            if tries == TRIES {
                return Err(DriveError::Conflict { key: team::LOG.to_string() });
            }
            tries += 1;
            history = History::Another;
            state = Team::new(&space.made_by()?);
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

pub(crate) fn read_again(space: &dyn ListSpace, found: &mut Found) -> Result<(), DriveError> {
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
pub(crate) fn write(job: &Job, space: &dyn ListSpace, before: &Team, found: &mut Found) -> Result<(), Stop> {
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
fn write_open(job: &Job, space: &dyn ListSpace, before: &Team, found: &mut Found, open: &mut Vec<Change>) -> Result<(), Stop> {
    let me = found.file.member.clone();
    // Whoever shares the workspace is in the list before anything else is: the rest is his to say.
    let is_own = |change: &Change| matches!(&job.call, Call::Share { person, .. } if change.kind == team::Kind::Person && change.id == *person);
    if let Call::Share { account, .. } = &job.call {
        for value in open.iter_mut().filter(|change| is_own(change)).filter_map(|change| change.value.as_mut()) {
            value["member"] = me.as_str().into();
            value["account"] = account.as_str().into();
        }
    }
    let mut unsure = None;
    let mut others = 0;
    'look: while !open.is_empty() {
        let log = space.list_log(team::LOG)?;
        let end = log.last()?;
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
            match log.put(&line, Some(last)) {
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
                let one = Arrival { person: info.name.clone(), member: info.id.clone() };
                if !strangers.contains(&one) {
                    strangers.push(one);
                }
                continue;
            }
            if let Err(e) = service.remove_member(&info.id, true) {
                // Only an owner takes an administrator out. The space is closed for him at once all the same.
                let closed = here.iter().any(|member| member.id == info.id).then(|| space.revoke(&info.id));
                let why = match (&e, closed) {
                    (DriveError::Denied { .. }, None | Some(Ok(_))) => Stop::OwnerFinishes(info.name.clone()),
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
pub(crate) enum OldState {
    HadEnded,
    /// With the line that was written just now.
    EndsNow,
}

/// Somebody who lost something can sign as of before until the log has a line from after it: this is that line. So does one say that a day has come on which
/// a right ended (`is_behind`).
pub(crate) fn end_the_old_state(space: &dyn ListSpace, is_behind: bool) -> Result<OldState, Stop> {
    let log = space.list_log(team::LOG)?;
    if !is_behind {
        match log.old_rights()? {
            OldRights::Ended => return Ok(OldState::HadEnded),
            OldRights::MayStillSign => {}
        }
    }
    match log.put("", None) {
        // What could not be noted the space tells by itself ([`Service::unfinished`]).
        Written::Done(_) | Written::Unnoted { .. } => Ok(OldState::EndsNow),
        Written::Theirs => Err(Stop::OthersFirst),
        Written::Unsure { why, .. } => Err(Stop::Unsure(why)),
        Written::NotReached(why) | Written::Refused(why) => Err(Stop::Drive(why)),
    }
}

/// The members who used the code of a person and are not that person yet.
fn newcomers(service: &Service, state: &Team, members: &[MemberInfo], now: u64, trouble: &mut Trouble) -> Vec<Newcomer> {
    let is_waiting = |info: &&MemberInfo| !info.devices.is_empty() && state.expects(&info.name) && state.person_of(&info.id).is_none();
    let waiting: Vec<&MemberInfo> = members.iter().filter(is_waiting).collect();
    let mut all = Vec::new();
    for info in &waiting {
        let is_alone = waiting.iter().filter(|other| other.name == info.name).count() == 1;
        let code = trouble.of(service.came_with(&info.id)).flatten();
        // That it was in time the space knows from the clock of the newcomer only.
        let is_in_time = code.as_ref().is_some_and(|code| now <= code.until);
        // Who made the code is in the signed members of the space, and what he may do is in the signed list.
        let by = code.and_then(|code| code.by).and_then(|member| state.person_of(&member)).map(|(_, role)| role);
        let vouched = if is_alone && is_in_time && !state.runs_a_group(&info.name) { vouched(by, state.expected_role(&info.name)) } else { Vouched::No };
        all.push(Newcomer { person: info.name.clone(), member: info.id.clone(), vouched });
    }
    all
}

/// Whether somebody with the role `by` answers for a newcomer who gets the role `gets`. `None`: it is nobody of the list.
pub(crate) fn vouched(by: Option<Role>, gets: Option<Role>) -> Vouched {
    match (by, gets) {
        (Some(Role::Owner | Role::Admin), Some(Role::Member | Role::Guest)) => Vouched::Yes,
        (Some(Role::Owner | Role::Admin), Some(Role::Owner | Role::Admin) | None) => Vouched::No,
        (Some(Role::Member | Role::Guest) | None, _) => Vouched::No,
    }
}

/// Takes back the codes of `invited` for whom the list does not expect any more: he was taken out before he came, or he is in. They were read before the
/// list was: a code is made for a person that the list has. A code for one more computer of whoever made it stays.
fn end_vain_codes(service: &Service, state: &Team, invited: &[azlin_space_kit::Invitation], trouble: &mut Trouble) {
    for code in invited.iter().filter(|code| code.member != code.by && !state.expects(&code.member)) {
        trouble.of(service.withdraw(&code.id));
    }
}

fn open_codes(service: &Service) -> Result<Vec<OpenCode>, DriveError> {
    let codes = service.invitations()?;
    Ok(codes.into_iter().map(|code| OpenCode { id: code.id, person: code.member, until: code.until }).collect())
}

/// The codes that were used a second time, by the person each was for.
fn tried(service: &Service, members: &[MemberInfo]) -> Result<Vec<Tried>, DriveError> {
    let named = |member: &str| members.iter().find(|info| info.id == member).map(|info| info.name.clone());
    Ok(service.second_uses()?.into_iter().filter_map(|one| Some(Tried { person: named(&one.member)?, id: one.id, at: one.at })).collect())
}

/// A code for `person`. The one of before ends: one code, one person.
fn invite(service: &Service, found: &Found, person: &str) -> Result<Made, Stop> {
    if !found.file.state.expects(person) {
        return Err(Stop::NotExpected(person.to_string()));
    }
    for code in found.codes.iter().filter(|code| code.person == person) {
        service.withdraw(&code.id)?;
    }
    let code = service.invite_member(person)?;
    made(service, ForWhom::Person(person.to_string()), person, code)
}

/// A code for one more computer of the person here, `me` in the space.
fn invite_computer(service: &Service, members: &[MemberInfo], me: &str) -> Result<Made, Stop> {
    let name = members.iter().find(|info| info.id == me).map(|info| info.name.clone()).ok_or_else(|| Words::new("azworkspace-team-nobody"))?;
    let code = service.invite_device()?;
    made(service, ForWhom::OwnComputer, &name, code)
}

/// `code`, which was made now for the member `name`, with its last day.
fn made(service: &Service, for_whom: ForWhom, name: &str, code: Zeroizing<String>) -> Result<Made, Stop> {
    let newest = service.invitations()?.into_iter().filter(|one| one.member == name).max_by_key(|one| one.made);
    let newest = newest.ok_or_else(|| Words::new("azworkspace-team-code-back"))?;
    Ok(Made { id: newest.id, for_whom, code, until: newest.until })
}

/// The computers of the people.
fn computers(service: &Service, state: &Team) -> Result<Vec<Computer>, DriveError> {
    let members = service.members()?;
    let person = |device: &str| {
        let info = members.iter().find(|info| info.devices.iter().any(|one| one == device))?;
        state.person_of(&info.id).map(|(person, _)| if person.is_empty() { info.name.clone() } else { person })
    };
    let devices = service.devices()?;
    Ok(devices.into_iter().filter_map(|device| Some(Computer { person: person(&device.id)?, id: device.id, joined: device.joined, own: device.own })).collect())
}

#[cfg(test)]
#[path = "ws_team_work_test.rs"]
mod ws_team_work_test;
