//! Whoever wants to see, hand out, change or remove a password, a key or another secret shows once more that he is the person of the local
//! account of this computer, although he is signed in: somebody else may sit at the open window.
//!
//! The question is the one of the sign-in ([`crate::ws_person`]), and it is asked in one place: before an action is carried out ([`pass`], from
//! [`crate::ws_actions::reduce`]). The action waits, and after a yes it is done. The proof holds for [`HOLDS`], from the moment it was given,
//! and it goes with every lock and every sign-out. [`wants`] is the table: a new action has to say there whether it touches a
//! secret. The groups that it lets through as a whole (`Act::Runners`, `Act::Pages`, `Act::Vm` and others) show, hand out and change no value today:
//! whoever adds an action that does names its group there.

use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use azworkspace_core::{
    secret_stores::{CheckError, CheckFor, UserCheck},
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_access::AccessAct,
    ws_actions::{work, Act, Effect},
    ws_buy::BuyAct,
    ws_ci::CiAct,
    ws_ci_server::CiServerAct,
    ws_connect::ConnectAct,
    ws_databases::DatabasesAct,
    ws_drive::DriveAct,
    ws_fleet::FleetAct,
    ws_jobs::{Next, WsJob},
    ws_key_work::KeyAct,
    ws_new_key::NewKeyAct,
    ws_mail_relay::RelayAct,
    ws_mail_work::MailAct,
    ws_move_dns::MoveAct,
    ws_nav::Section,
    ws_old_keys::OldKeysAct,
    ws_newsite::NewAct,
    ws_outside::OutAct,
    ws_password::PasswordAct,
    ws_person::{Asked, Begun, SystemCheck},
    ws_port25::Port25Act,
    ws_recovery::RecoveryAct,
    ws_secrets::SecretsAct,
    ws_site::SiteAct,
    ws_site_keys::KeysAct,
    ws_sshkeys::SshAct,
    ws_team::TeamAct,
    ws_zone::ZoneAct,
};

/// How long the proof holds. Nothing makes it longer: not what is done in that time either.
pub(crate) const HOLDS: Duration = Duration::from_secs(5 * 60);

/// A moment on two clocks: one stops while the computer sleeps, the other one can be set.
#[derive(Clone, Copy, Debug)]
struct Moment {
    steady: Instant,
    wall: SystemTime,
}

impl Moment {
    fn now() -> Moment {
        Moment { steady: Instant::now(), wall: SystemTime::now() }
    }

    /// Whether `now` is so soon after this one that the proof holds. A clock that was set back does not say how long it is: then it does not.
    fn holds_at(self, now: Moment) -> bool {
        now.steady.saturating_duration_since(self.steady) < HOLDS && now.wall.duration_since(self.wall).is_ok_and(|since| since < HOLDS)
    }
}

/// An action that waits for the person, and where the window stood.
#[derive(Clone, Debug)]
struct Waiting {
    act: Act,
    sheet: Sheet,
    place: (Section, usize),
}

/// The proof of the person at the window.
#[derive(Debug, Default)]
pub(crate) struct Proof {
    since: Option<Moment>,
    /// The number of the question that was asked last. The answer to another one is nobody's.
    asked: u64,
    waits: Option<Waiting>,
}

/// The person has shown himself, and it still holds. Only [`Proof::shown`] makes one.
#[derive(Debug)]
pub(crate) struct Shown(());

impl UserCheck for Shown {
    fn confirm(&self, _why: &Words) -> Result<(), CheckError> {
        Ok(())
    }
}

impl Proof {
    /// The person has shown himself just now.
    pub(crate) fn given(&mut self) {
        self.since = Some(Moment::now());
    }

    /// Nobody has shown himself: the window locked, or somebody signed out. What waited is not done.
    pub(crate) fn forget(&mut self) {
        self.since = None;
        self.waits = None;
        self.asked = self.asked.wrapping_add(1);
    }

    pub(crate) fn shown(&self) -> Option<Shown> {
        self.since.filter(|since| since.holds_at(Moment::now())).map(|_| Shown(()))
    }

    /// As if the proof was given so long ago.
    #[cfg(test)]
    pub(crate) fn given_before(&mut self, ago: Duration) {
        let now = Moment::now();
        self.since = Some(Moment { steady: now.steady.checked_sub(ago).expect("the computer runs for longer"), wall: now.wall - ago });
    }
}

/// What an action needs of the person who is signed in.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Wants {
    Nothing,
    /// He shows who he is. This is what the dialog of the system says it is for.
    Proof(Words),
}

/// Whether an action goes on now.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gate {
    Open,
    /// The person is asked first, or cannot be asked.
    Shut,
}

/// The wait for the person.
#[derive(Clone)]
pub(crate) struct Job {
    asked: Arc<Asked>,
    number: u64,
}

/// What the person said.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Answer {
    number: u64,
    said: Result<(), CheckError>,
}

/// Blocking: a worker waits for the person.
pub(crate) fn run(job: &Job) -> Answer {
    Answer { number: job.number, said: job.asked.answer() }
}

/// Before `act` is carried out: whether it goes on. When not, the person is asked, and it is done after his yes.
pub(crate) fn pass(ws: &mut Ws, act: &Act, out: &mut Vec<Effect>) -> Gate {
    let why = match wants(ws, act) {
        Wants::Nothing => return Gate::Open,
        Wants::Proof(why) => why,
    };
    if ws.proof.shown().is_some() {
        return Gate::Open;
    }
    let system = match (&ws.services.secrets.system, ws.services.is_real()) {
        (Some(system), _) => system.clone(),
        // a sample run has nobody's secrets
        (None, false) => return Gate::Open,
        (None, true) => {
            ws.notice = Some(CheckError::Unavailable.words());
            return Gate::Shut;
        }
    };
    match SystemCheck::begin(&system) {
        Begun::Asked(asked) => {
            ws.proof.asked = ws.proof.asked.wrapping_add(1);
            ws.proof.waits = Some(Waiting { act: act.clone(), sheet: ws.sheet.clone(), place: (ws.section, ws.tab) });
            out.push(Effect::AskPerson(why));
            let job = Job { asked: Arc::new(asked), number: ws.proof.asked };
            work(ws, "azworkspace-busy-kept-ask", WsJob::Proof(Box::new(job)), out);
        }
        Begun::StillOpen => ws.notice = Some(Words::new("azworkspace-kept-check-open")),
    }
    Gate::Shut
}

/// The person answered: what waited is done, or the window says why not.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    if answer.number != ws.proof.asked {
        return Next::nothing();
    }
    let Some(waiting) = ws.proof.waits.take() else { return Next::nothing() };
    if let Err(error) = answer.said {
        ws.notice = Some(error.words());
        return Next::nothing();
    }
    ws.proof.given();
    // he went somewhere else in the meantime: what the action is about may be another thing there
    let is_there = waiting.sheet == ws.sheet && waiting.place == (ws.section, ws.tab);
    Next { act: is_there.then_some(waiting.act), ..Next::nothing() }
}

/// What `act` needs. An action that puts a new key, password or invitation beside the others is none of these: nothing that is kept is seen,
/// replaced or lost by it.
pub(crate) fn wants(ws: &Ws, act: &Act) -> Wants {
    match act {
        Act::Secrets(act) => of_secrets(act),
        Act::Ssh(act) => of_ssh(act),
        Act::Recovery(act) => of_recovery(*act),
        Act::Team(act) => of_team(act),
        Act::Site(act) => of_site(act),
        Act::Databases(act) => of_databases(ws, act),
        Act::Zone(act) => of_zone(act),
        Act::PageConnect(act) => of_connect(ws, act),
        Act::Buy(act) => of_buy(act),
        Act::Move(act) => of_move(ws, act),
        Act::Drive(act) => of_drive(act),
        Act::Mail(act) => of_mail(act),
        Act::Access(act) => of_access(act),
        Act::Ci(act) => of_ci(act),
        // the mailbox gets a new password
        Act::Password(PasswordAct::Go) | Act::MakeMailbox(_) => touches(),
        Act::NewSite(NewAct::NewPassword(_)) => touches(),
        // the files with the private keys
        Act::Fleet(FleetAct::DeleteKeys) => touches(),
        Act::CfKeep(_) | Act::CfForget(_) => touches(),
        // whoever gets a key can use it from then on
        Act::OldKeys(OldKeysAct::Assign) => Wants::Proof(Words::new("azworkspace-old-keys-reason")),
        Act::OldKeys(OldKeysAct::Open | OldKeysAct::For { .. }) => Wants::Nothing,
        Act::Password(PasswordAct::Ask(_) | PasswordAct::Switch) => Wants::Nothing,
        Act::NewSite(
            NewAct::Ask | NewAct::Open | NewAct::OpenFor(_) | NewAct::Language(_) | NewAct::Network(_) | NewAct::Data(_) | NewAct::Make | NewAct::AskPassword(_) | NewAct::Copy | NewAct::Connect(_) | NewAct::Enter | NewAct::Close,
        ) => Wants::Nothing,
        Act::Fleet(
            FleetAct::Look
            | FleetAct::Update(_)
            | FleetAct::UpdateThese { .. }
            | FleetAct::Runner { .. }
            | FleetAct::AskBack(_)
            | FleetAct::Back(_)
            | FleetAct::Auto { .. }
            | FleetAct::PickFolder
            | FleetAct::Import(_)
            | FleetAct::Adopt(_)
            | FleetAct::Publish(_)
            | FleetAct::OpenApps
            | FleetAct::Close,
        ) => Wants::Nothing,
        // a workspace of an earlier version goes to whoever says that it is theirs: not to somebody who made the first account of this computer a
        // moment ago, and whom nobody has asked yet
        Act::Own(_) if ws.is_unowned() => Wants::Proof(Words::new("azworkspace-own-reason").arg("name", crate::ws_login_ui::unowned_name(ws))),
        Act::Own(_) => Wants::Nothing,
        // the question before an action asks nobody who he is, and what a yes to it does comes here by itself
        Act::Ask(_) | Act::Sure(_) => Wants::Nothing,
        // the sign-in and the removal of an account ask by themselves, each time
        Act::Login(_) | Act::Person(_) => Wants::Nothing,
        // a repair can lead to one of the actions above, which comes here by itself
        Act::Fix(_) => Wants::Nothing,
        // what is on the screen already
        Act::Reveal(_) | Act::CopyPassword | Act::CopyText(_) => Wants::Nothing,
        // a key or a password beside the others
        Act::CfCheck(_) | Act::CfWrite { .. } | Act::MoveMail(_) | Act::KeySheet | Act::UseKey | Act::MakeKey | Act::DropKey | Act::KeyMore | Act::AddPerson | Act::GiveAddress(_) => Wants::Nothing,
        Act::Open(_)
        | Act::OpenView(..)
        | Act::Start(_)
        | Act::Want(_)
        | Act::Wanted
        | Act::Unfold(_)
        | Act::Half(_)
        | Act::CheckNow
        | Act::Flow(_)
        | Act::CloseSheet
        | Act::Browse(..)
        | Act::TakeFolder(..)
        | Act::Dismiss
        | Act::AddDomain
        | Act::OpenDomain(_)
        | Act::BackToDomains
        | Act::Discover(_)
        | Act::ConnectAt(_)
        | Act::Advanced(..)
        | Act::LinesAs(..)
        | Act::AskWho(..)
        | Act::CopyRow(..)
        | Act::CopyAll(_)
        | Act::CopyZone(_)
        | Act::SaveZone(_)
        | Act::LookNow(_)
        | Act::CheckLines(_)
        | Act::OpenUrl(_)
        | Act::ConnectDone(_)
        | Act::AddServerSheet
        | Act::SubmitServer
        | Act::ConfirmHostKey
        | Act::RefuseHostKey
        | Act::OpenServer(_)
        | Act::ServerTab(_)
        | Act::ServersOf(_)
        | Act::BackToServers
        | Act::CheckServer(_)
        | Act::LookVersions
        | Act::LookReleases
        | Act::RemoveServer(_)
        | Act::ChangeServerSheet(_)
        | Act::ChangeServer
        | Act::RemoveDomain(_)
        | Act::PickPersonDomain(_)
        | Act::PickWhose(_)
        | Act::AddMyself
        | Act::ServerFix(..)
        | Act::Sync(_)
        | Act::GroupsFile(_)
        | Act::Vm(_)
        | Act::Upgrade(_)
        | Act::Runs(_)
        | Act::People(_)
        | Act::Runners(_)
        | Act::Pages(_)
        | Act::Monitor(_)
        | Act::Programs(_)
        | Act::Networks(_)
        | Act::Times(_)
        | Act::Deploy(_)
        | Act::Mesh(_)
        | Act::File(_)
        | Act::Requests(_)
        | Act::Next
        | Act::Back
        | Act::Stop
        | Act::Resume
        | Act::StartAgain
        | Act::GoTo(_)
        | Act::QuickAddress
        | Act::Pick(_)
        | Act::NoDomain
        | Act::BackToList
        | Act::CheckName
        | Act::SelectName(_)
        | Act::OpenSeller { .. }
        | Act::Bought(_)
        | Act::WaitLook
        | Act::WaitYes
        | Act::WaitNo
        | Act::InstallNow
        | Act::LookInstall(_)
        | Act::ApplyStep(..)
        | Act::KeepStep(..) => Wants::Nothing,
    }
}

/// The dialog says that a secret is seen or changed.
fn touches() -> Wants {
    Wants::Proof(Words::new("azworkspace-person-reason"))
}

/// A yes to an azci.json opens hosts, secrets and native jobs: a program that presses the button is no person.
fn of_ci(act: &CiAct) -> Wants {
    match act {
        CiAct::Allow | CiAct::Server(CiServerAct::Start) => Wants::Proof(Words::new("azworkspace-ci-allow-reason")),
        CiAct::Server(CiServerAct::Find | CiServerAct::Other | CiServerAct::Runs) | CiAct::PickFolder | CiAct::PickFile | CiAct::Open(_) | CiAct::Again | CiAct::Close | CiAct::OpenFlow(_) | CiAct::CloseFlow | CiAct::Job(_) | CiAct::Run | CiAct::Results(_) => Wants::Nothing,
    }
}

fn of_secrets(act: &SecretsAct) -> Wants {
    match act {
        SecretsAct::Show(key) => Wants::Proof(CheckFor::Show.words(&key.name)),
        SecretsAct::EditOpen(key) => Wants::Proof(CheckFor::Edit.words(&key.name)),
        SecretsAct::Connect | SecretsAct::DeleteStore(_) | SecretsAct::Save | SecretsAct::MakeRandom | SecretsAct::EditSave | SecretsAct::EditReload | SecretsAct::Rotate(_) | SecretsAct::DeleteSecret => touches(),
        SecretsAct::Reload
        | SecretsAct::Sheet(_)
        | SecretsAct::AskDelete(_)
        | SecretsAct::PickKind(_)
        | SecretsAct::PickScope(_)
        | SecretsAct::PickTarget(_)
        | SecretsAct::Switch(_)
        | SecretsAct::CheckStore(_)
        | SecretsAct::Hide => Wants::Nothing,
    }
}

fn of_ssh(act: &SshAct) -> Wants {
    match act {
        SshAct::Key(KeyAct::Delete(_) | KeyAct::WriteBack(_) | KeyAct::Replace(_) | KeyAct::NewKey(NewKeyAct::Make | NewKeyAct::Again)) | SshAct::RemoveClassical(_) => touches(),
        SshAct::Key(
            KeyAct::NewAsk
            | KeyAct::New
            | KeyAct::PutAsk(_)
            | KeyAct::Put { .. }
            | KeyAct::DeleteAsk(_)
            | KeyAct::Protect(_)
            | KeyAct::ProtectFolder(_)
            | KeyAct::UseForServer(_)
            | KeyAct::ReplaceAsk(_)
            | KeyAct::FirstLoginAsk(_)
            | KeyAct::FirstLogin(_)
            | KeyAct::Lock(_)
            | KeyAct::NewKey(NewKeyAct::Open),
        )
        | SshAct::PickProvider(_)
        | SshAct::OpenKey(_)
        | SshAct::CloseKey
        | SshAct::OpenServer(_)
        | SshAct::ConfigNotes
        | SshAct::AskRemoveClassical(_)
        | SshAct::WholeKey(_) => Wants::Nothing,
    }
}

fn of_recovery(act: RecoveryAct) -> Wants {
    match act {
        // the code opens the account on every computer, and the file holds every key
        RecoveryAct::Open | RecoveryAct::Save | RecoveryAct::SaveCopy => touches(),
        RecoveryAct::Copy | RecoveryAct::CopyRest | RecoveryAct::OpenCopy => Wants::Nothing,
    }
}

fn of_team(act: &TeamAct) -> Wants {
    match act {
        // whoever has its code gets into the account
        TeamAct::AddComputer => touches(),
        TeamAct::OpenShare
        | TeamAct::OpenJoin
        | TeamAct::JoinAgain
        | TeamAct::JoinNext
        | TeamAct::JoinBack
        | TeamAct::AddPerson
        | TeamAct::Invite(_)
        | TeamAct::InviteNext
        | TeamAct::InviteBack
        | TeamAct::InviteLater
        | TeamAct::PickDrive(_)
        | TeamAct::Share
        | TeamAct::Look
        | TeamAct::CopyCode
        | TeamAct::ShareCode
        | TeamAct::ForgetTried(_)
        | TeamAct::Withdraw(_)
        | TeamAct::LetIn { .. }
        | TeamAct::TakeOut(_)
        | TeamAct::AskRemoveComputer(_)
        | TeamAct::RemoveComputer { .. }
        | TeamAct::StartAnew => Wants::Nothing,
    }
}

fn of_site(act: &SiteAct) -> Wants {
    match act {
        SiteAct::Keys(KeysAct::Make | KeysAct::Stop { .. }) | SiteAct::Out(OutAct::Save | OutAct::Off) => touches(),
        SiteAct::Keys(KeysAct::Look | KeysAct::New | KeysAct::Renew(_) | KeysAct::Enough(_) | KeysAct::May(_) | KeysAct::Days(_) | KeysAct::Place(_) | KeysAct::CopyShown | KeysAct::Let(_))
        | SiteAct::Out(OutAct::Toggle | OutAct::Look | OutAct::Previews | OutAct::Test)
        | SiteAct::Pick(_)
        | SiteAct::Open { .. }
        | SiteAct::Look
        | SiteAct::Refresh
        | SiteAct::Numbers(_)
        | SiteAct::Changes(_)
        | SiteAct::Adv(_) => Wants::Nothing,
    }
}

fn of_databases(ws: &Ws, act: &DatabasesAct) -> Wants {
    match act {
        DatabasesAct::RotateSecret => touches(),
        // the form of a database takes its password too
        DatabasesAct::Enter | DatabasesAct::Add | DatabasesAct::Bind if !ws.databases_ui.drafts.secret_value.expose().is_empty() => touches(),
        DatabasesAct::Enter
        | DatabasesAct::Add
        | DatabasesAct::Bind
        | DatabasesAct::Sheet(_)
        | DatabasesAct::Back
        | DatabasesAct::Remove(_)
        | DatabasesAct::Unbind { .. }
        | DatabasesAct::AuditResult(_)
        | DatabasesAct::AuditSince(_)
        | DatabasesAct::Access(_)
        | DatabasesAct::PickHost(_)
        | DatabasesAct::HostTyped
        | DatabasesAct::Check { .. }
        | DatabasesAct::LoadStatements { .. }
        | DatabasesAct::ApproveStatement { .. }
        | DatabasesAct::DisableStatement { .. }
        | DatabasesAct::LoadAudit { .. }
        | DatabasesAct::VerifyAudit { .. }
        | DatabasesAct::ExportAudit { .. } => Wants::Nothing,
    }
}

fn of_zone(act: &ZoneAct) -> Wants {
    match act {
        ZoneAct::Save | ZoneAct::RemoveToken => touches(),
        ZoneAct::Toggle(_)
        | ZoneAct::Check
        | ZoneAct::Replace
        | ZoneAct::KeepSaved
        | ZoneAct::Look
        | ZoneAct::Sheet(_)
        | ZoneAct::Kind(_)
        | ZoneAct::Server(_)
        | ZoneAct::Add
        | ZoneAct::Change
        | ZoneAct::Delete
        | ZoneAct::Enter(_) => Wants::Nothing,
    }
}

fn of_connect(ws: &Ws, act: &ConnectAct) -> Wants {
    match act {
        // the servers get the token, or delete it
        ConnectAct::SaveKey | ConnectAct::ImportKey | ConnectAct::SendToken | ConnectAct::StopRenewal { .. } => touches(),
        // a typed token takes the place of the one that is kept
        ConnectAct::Start | ConnectAct::Enter if !ws.connect_ui.drafts.token.trim().is_empty() => touches(),
        ConnectAct::Open { .. }
        | ConnectAct::Find
        | ConnectAct::Choose(_)
        | ConnectAct::Way(_)
        | ConnectAct::Target(_)
        | ConnectAct::AskServers
        | ConnectAct::UpdateServers
        | ConnectAct::NewToken
        | ConnectAct::NameSource
        | ConnectAct::Start
        | ConnectAct::Again(_)
        | ConnectAct::Replace
        | ConnectAct::ReplaceCertificate
        | ConnectAct::OpenUpdates
        | ConnectAct::Look { .. }
        | ConnectAct::CopyRows
        | ConnectAct::OpenDcLink
        | ConnectAct::CopyDcLink
        | ConnectAct::Poll
        | ConnectAct::Enter => Wants::Nothing,
    }
}

fn of_buy(act: &BuyAct) -> Wants {
    match act {
        BuyAct::KeySave | BuyAct::KeyForget(_) => touches(),
        BuyAct::Load
        | BuyAct::ReadKeys
        | BuyAct::Seller(_)
        | BuyAct::Pick(_)
        | BuyAct::Review
        | BuyAct::Buy(_)
        | BuyAct::Cancel
        | BuyAct::Poll
        | BuyAct::LookAgain
        | BuyAct::Dismiss(..)
        | BuyAct::OpenSeller(_)
        | BuyAct::UseName(_)
        | BuyAct::CloseReceipt
        | BuyAct::LookExpiry => Wants::Nothing,
    }
}

fn of_move(ws: &Ws, act: &MoveAct) -> Wants {
    match act {
        MoveAct::SaveKey => touches(),
        // a typed key takes the place of the one that is kept
        MoveAct::Start if ws.mover.key_kept && !ws.drafts.move_key.0.trim().is_empty() => touches(),
        MoveAct::Start
        | MoveAct::Open(_)
        | MoveAct::Close
        | MoveAct::Pick(_)
        | MoveAct::Paste
        | MoveAct::AskCopy
        | MoveAct::Copy
        | MoveAct::BackToReview
        | MoveAct::ToServers
        | MoveAct::CheckAgain
        | MoveAct::Switched
        | MoveAct::Look
        | MoveAct::Verify
        | MoveAct::AskBack
        | MoveAct::CancelBack
        | MoveAct::Back
        | MoveAct::Again => Wants::Nothing,
    }
}

fn of_drive(act: &DriveAct) -> Wants {
    match act {
        // a run can give the server its key
        DriveAct::Run | DriveAct::TakeKey => touches(),
        DriveAct::Sheet(_) | DriveAct::Back | DriveAct::Save | DriveAct::Remove | DriveAct::OpenNames | DriveAct::AskSender | DriveAct::CopyCommand | DriveAct::AskBack(_) | DriveAct::BringBack | DriveAct::Tell => Wants::Nothing,
    }
}

fn of_mail(act: &MailAct) -> Wants {
    match act {
        MailAct::Relay(RelayAct::SwitchOn | RelayAct::SwitchOff(_)) | MailAct::Port25(Port25Act::SaveKey | Port25Act::ForgetKey) => touches(),
        MailAct::Relay(
            RelayAct::Open(_)
            | RelayAct::Pick(_)
            | RelayAct::Host(_)
            | RelayAct::Port(_)
            | RelayAct::OpenSignup
            | RelayAct::OpenDocs
            | RelayAct::CopyInclude(_)
            | RelayAct::Test
            | RelayAct::TestSaved(_)
            | RelayAct::Close,
        )
        | MailAct::Port25(
            Port25Act::Probe
            | Port25Act::Provider(_)
            | Port25Act::CopyTicket
            | Port25Act::OpenSupport
            | Port25Act::Filed
            | Port25Act::NotFiled
            | Port25Act::OpenTicket
            | Port25Act::OtherKey
            | Port25Act::Send
            | Port25Act::CloseTicket,
        )
        | MailAct::Reputation(_) => Wants::Nothing,
    }
}

fn of_access(act: &AccessAct) -> Wants {
    match act {
        AccessAct::NewPassword(_) => touches(),
        AccessAct::Look
        | AccessAct::Successor(_)
        | AccessAct::Choose { .. }
        | AccessAct::EndsAt { .. }
        | AccessAct::TakeStranger { .. }
        | AccessAct::Allow(_)
        | AccessAct::TakeForeign { .. }
        | AccessAct::Remove(_)
        | AccessAct::GoOn
        | AccessAct::Again(_)
        | AccessAct::Confirm { .. }
        | AccessAct::AskOwner { .. }
        | AccessAct::PickOwner(_)
        | AccessAct::PickDevice(_)
        | AccessAct::SaveOwner
        | AccessAct::Lost { .. }
        | AccessAct::AskRelease(_)
        | AccessAct::Release(_)
        | AccessAct::StartAgain { .. }
        | AccessAct::ShowLog
        | AccessAct::DayIsRight
        | AccessAct::Tick => Wants::Nothing,
    }
}

#[cfg(test)]
#[path = "ws_proof_test.rs"]
pub(crate) mod ws_proof_test;
