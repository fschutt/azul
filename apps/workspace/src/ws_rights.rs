//! Which right each action of the window needs, in one table ([`needs`]), and the one place that refuses ([`refused`]). Every action goes through
//! `ws_actions::reduce`, which asks here first; every button asks here too, so that one that would be refused cannot be pressed. A new action does
//! not compile without its line in the table.
//!
//! **Who acts** is the person whose account key this computer holds and has proven (`ws_login`), never a name that is typed or written in a file.
//! An account that the workspace does not know is shown its code and nothing of the workspace ([`Ws::is_stranger`]). A sign-in that is remembered
//! from an earlier start is a file: it may look, and the first action that needs a right proves the key ([`asks_key`]).
//!
//! This is what the window offers. It holds nobody who changes the program: what holds then is a key (the control key of the pages, the owner key
//! of the runners, a token, an SSH login).

use azworkspace_core::{admin_model::Action, words::Words};

use crate::{
    ws::{Field, Ws}, ws_guide::Step, ws_login, ws_access::AccessAct, ws_actions::Act, ws_advdb::AdvAct, ws_buy::BuyAct, ws_connect::ConnectAct, ws_databases::DatabasesAct, ws_deploy::DeployAct, ws_drive::DriveAct,
    ws_fleet::FleetAct, ws_groups_file::FileAct as GroupsFileAct, ws_half::HalfAct, ws_mail_relay::RelayAct, ws_mail_reputation::RepAct, ws_mail_work::MailAct, ws_mesh::MeshAct, ws_monitor::MonitorAct,
    ws_move_dns::MoveAct, ws_networks::NetworksAct, ws_newsite::NewAct, ws_openfile::FileAct, ws_outside::OutAct, ws_pages::PagesAct, ws_port25::Port25Act, ws_programs::ProgramsAct, ws_requests::RequestsAct,
    ws_rule_editor::RuleAct, ws_runners::RunnersAct, ws_secrets::SecretsAct, ws_site::SiteAct, ws_site_keys::KeysAct, ws_key_work::KeyAct, ws_sshkeys::SshAct, ws_sync::SyncAct, ws_team::TeamAct, ws_upgrade::UpAct, ws_vm_picker::VmAct,
};

/// What an action needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Need {
    /// Nothing: an account that the workspace does not know may do it.
    Nothing,
    /// A person of the workspace. What it does beyond a look it checks itself: a group may have admins of its own.
    Person,
    /// The right, and the words of a refusal (a key of the resources).
    Right(Action, &'static str),
}

const ANY: &str = "azworkspace-not-allowed";
const GROUPS: &str = "azworkspace-groups-not-allowed";
const PAGES: &str = "azworkspace-pages-not-allowed";
const NETWORKS: &str = "azworkspace-networks-not-allowed";
const RUNNERS: &str = "azworkspace-runners-not-allowed";
const DATABASES: &str = "azworkspace-databases-not-allowed";
const DRIVE: &str = "azworkspace-drive-not-allowed";
const KEPT: &str = "azworkspace-kept-not-allowed";

const fn servers(words: &'static str) -> Need {
    Need::Right(Action::ManageServers, words)
}

const fn people() -> Need {
    Need::Right(Action::ManagePeople, GROUPS)
}

/// What `act` needs.
#[allow(clippy::too_many_lines)] // the table: an action, its right
pub(crate) fn needs(act: &Act) -> Need {
    match act {
        // whose workspace it is, it asks itself: once, of a file that names nobody ([`Ws::is_unowned`])
        Act::Login(_) | Act::CopyText(_) | Act::Dismiss | Act::CloseSheet | Act::Reveal(_) | Act::Own(_) | Act::Browse(Field::RecoveryPath, _) => Need::Nothing,
        Act::Ask(inner) | Act::Sure(inner) => needs(inner),
        // looks, and moving about
        // the server, the email and the database begin with a form that only a person with the right can send
        Act::Start(Step::Email | Step::Server) => servers(ANY),
        Act::Start(Step::Database) => servers(DATABASES),
        Act::Start(Step::Join) => team(&TeamAct::OpenJoin),
        Act::Start(Step::Website | Step::Files | Step::People | Step::Ci | Step::Domain) => Need::Person,
        Act::Open(_) | Act::OpenView(..) | Act::Want(_) | Act::Wanted | Act::KeyMore | Act::Unfold(_) | Act::Flow(_) | Act::CheckNow | Act::ReadKeys | Act::OpenDomain(_) | Act::BackToDomains | Act::Discover(_) | Act::Advanced(..) | Act::LinesAs(..) | Act::AskWho(..) | Act::WaitLook => Need::Person,
        Act::CopyRow(..) | Act::CopyAll(_) | Act::CopyZone(_) | Act::SaveZone(_) | Act::LookNow(_) | Act::CheckLines(_) | Act::OpenUrl(_) | Act::ConnectDone(_) => Need::Person,
        Act::OpenServer(_) | Act::BackToServers | Act::CheckServer(_) | Act::LookVersions | Act::LookReleases | Act::LookInstall(_) | Act::Back | Act::Stop | Act::Browse(..) | Act::PickPersonDomain(_) | Act::PickWhose(_) | Act::AddMyself => Need::Person,
        Act::Half(HalfAct::Show(_) | HalfAct::Back) => Need::Person,
        Act::Half(HalfAct::Get { need, .. }) => match need {
            azworkspace_core::half::Need::WhichDomain => people(),
            azworkspace_core::half::Need::Domain | azworkspace_core::half::Need::ThisDomain(_) | azworkspace_core::half::Need::MailServer | azworkspace_core::half::Need::WebServer => servers(ANY),
        },
        Act::Half(HalfAct::Choose { .. }) => people(),
        Act::Half(HalfAct::MailAt(_) | HalfAct::KeepFolder(_) | HalfAct::PutOnline(_) | HalfAct::DropFolder(_)) => servers(ANY),
        // opens what a line is about; one that repairs a server needs more ([`need`])
        Act::Fix(_) => Need::Person,
        // the names, the servers, and the first setup, which makes both
        // the check may read the token of the company that this computer keeps
        Act::AddDomain | Act::ConnectAt(_) | Act::CfCheck(_) | Act::CfWrite { .. } | Act::CfForget(_) => servers(ANY),
        Act::AddServerSheet | Act::SubmitServer | Act::KeySheet | Act::UseKey | Act::MakeKey | Act::ConfirmHostKey | Act::RefuseHostKey | Act::DropKey | Act::RemoveServer(_) => servers(ANY),
        Act::ChangeServerSheet(_) | Act::ChangeServer | Act::RemoveDomain(_) => servers(ANY),
        Act::ServerFix(..) | Act::ApplyStep(..) | Act::KeepStep(..) => servers(ANY),
        Act::Next | Act::Resume | Act::StartAgain | Act::GoTo(_) | Act::Choose(_) | Act::QuickAddress | Act::PickAnswer(_) | Act::Pick(_) | Act::NoDomain | Act::BackToList => servers(ANY),
        Act::CheckName | Act::SelectName(_) | Act::OpenSeller { .. } | Act::Bought(_) | Act::WaitYes | Act::WaitNo | Act::InstallNow | Act::SkipStorage => servers(ANY),
        Act::AddPerson | Act::GiveAddress(_) | Act::MakeMailbox(_) | Act::Password(_) => people(),
        Act::People(_) => Need::Person,
        Act::Access(act) => access(act),
        Act::GroupsFile(GroupsFileAct::Cancel | GroupsFileAct::Folder) => Need::Person,
        Act::GroupsFile(GroupsFileAct::Write | GroupsFileAct::Read | GroupsFileAct::Import) => people(),
        Act::Sync(SyncAct::Look) => Need::Person,
        Act::Sync(SyncAct::Delete(..) | SyncAct::Delay(..) | SyncAct::Backlog(..) | SyncAct::Hold(..) | SyncAct::Export | SyncAct::AddStorage) => servers(ANY),
        Act::Mail(act) => mail(act),
        Act::Drive(DriveAct::Back | DriveAct::OpenNames | DriveAct::CopyRights) => Need::Person,
        Act::Drive(DriveAct::Sheet(_) | DriveAct::Save | DriveAct::Run | DriveAct::Remove | DriveAct::GiveKey | DriveAct::TakeKey | DriveAct::AskBack(_) | DriveAct::BringBack | DriveAct::Tell) => servers(DRIVE),
        Act::Vm(act) => vm(act),
        Act::Upgrade(UpAct::Ask(_) | UpAct::Go) => servers(ANY),
        Act::Upgrade(UpAct::Open(_) | UpAct::Show | UpAct::Look | UpAct::Tick | UpAct::BackToList | UpAct::Close) => Need::Person,
        Act::Move(MoveAct::Close | MoveAct::CancelBack | MoveAct::BackToReview | MoveAct::Look) => Need::Person,
        Act::Move(_) => servers(ANY),
        Act::Buy(act) => buy(act),
        Act::Secrets(act) => secrets(act),
        // the runs and the files of this computer: whoever sits at it started them, as `azci cancel` asks for no role
        Act::Runs(_) | Act::Ci(_) | Act::Times(_) => Need::Person,
        // the keys of this computer, for the one who has them
        Act::Recovery(_) => Need::Person,
        Act::Team(act) => team(act),
        Act::Ssh(act) => ssh(act),
        Act::Runners(RunnersAct::OpenRunner(_) | RunnersAct::Sheet(_) | RunnersAct::Advanced) => Need::Person,
        Act::Runners(_) => servers(RUNNERS),
        Act::Pages(act) => pages(act),
        Act::Monitor(act) => monitor(act),
        Act::Programs(ProgramsAct::Install { .. } | ProgramsAct::InstallBoth { .. }) => servers(NETWORKS),
        Act::Programs(ProgramsAct::Show | ProgramsAct::Done | ProgramsAct::OpenNetworks) => Need::Person,
        Act::Networks(NetworksAct::Open(_) | NetworksAct::Back(_)) => Need::Person,
        Act::Networks(NetworksAct::Sheet(_) | NetworksAct::Create(_) | NetworksAct::Member { .. } | NetworksAct::PageNetwork { .. } | NetworksAct::Enter) => servers(NETWORKS),
        Act::Databases(DatabasesAct::Back) => Need::Person,
        Act::Databases(_) => servers(DATABASES),
        Act::Site(SiteAct::Pick(_) | SiteAct::Look | SiteAct::Numbers(_) | SiteAct::Changes(_) | SiteAct::Adv(AdvAct::Toggle | AdvAct::Look) | SiteAct::Out(OutAct::Toggle | OutAct::Look)) => Need::Person,
        Act::Site(SiteAct::Adv(_)) => servers(DATABASES),
        Act::Site(SiteAct::Refresh | SiteAct::Out(OutAct::Previews | OutAct::Save | OutAct::Off | OutAct::Test)) => servers(PAGES),
        Act::Site(SiteAct::Keys(KeysAct::Look | KeysAct::CopyShown)) => Need::Person,
        Act::Site(SiteAct::Keys(_)) => servers(PAGES),
        Act::Deploy(DeployAct::Look | DeployAct::LookFolder | DeployAct::Back(_) | DeployAct::CopyLink(_)) => Need::Person,
        Act::Deploy(_) => servers(PAGES),
        Act::Mesh(MeshAct::Look | MeshAct::Check | MeshAct::OpenRequest(_) | MeshAct::Find | MeshAct::Close) => Need::Person,
        Act::Mesh(_) => servers(RUNNERS),
        Act::NewSite(NewAct::Copy | NewAct::Close) => Need::Person,
        Act::NewSite(_) => servers(PAGES),
        Act::File(FileAct::Stamps | FileAct::Close) => Need::Person,
        Act::File(FileAct::Pick | FileAct::Open(_) | FileAct::Again(_) | FileAct::Host(_) | FileAct::Network(_) | FileAct::Push | FileAct::Enter) => servers(PAGES),
        Act::Fleet(FleetAct::Look | FleetAct::OpenApps | FleetAct::Close) => Need::Person,
        Act::Fleet(_) => servers(NETWORKS),
        Act::PageConnect(ConnectAct::Look { .. } | ConnectAct::Poll | ConnectAct::CopyRows | ConnectAct::CopyDcLink | ConnectAct::OpenUpdates) => Need::Person,
        Act::PageConnect(ConnectAct::UpdateServers) => servers(NETWORKS),
        Act::PageConnect(_) => servers(PAGES),
        // the token and the DNS of the company
        Act::Zone(_) => servers(ANY),
        Act::Requests(RequestsAct::Close | RequestsAct::LookAgain) => Need::Person,
        Act::Requests(_) => servers(PAGES),
    }
}

/// Who gets in where. "Go on" confirms a change that checked its right before it asked ([`crate::ws_access::guarded`]).
fn access(act: &AccessAct) -> Need {
    match act {
        AccessAct::Look | AccessAct::Successor(_) | AccessAct::Choose { .. } | AccessAct::GoOn | AccessAct::ShowLog | AccessAct::Tick | AccessAct::PickOwner(_) | AccessAct::PickDevice(_) => Need::Person,
        AccessAct::TakeStranger { .. } | AccessAct::Allow(_) | AccessAct::TakeForeign { .. } | AccessAct::Remove(_) | AccessAct::Again(_) | AccessAct::Confirm { .. } | AccessAct::DayIsRight => people(),
        AccessAct::AskOwner { .. } | AccessAct::SaveOwner | AccessAct::Lost { .. } | AccessAct::NewPassword(_) | AccessAct::AskRelease(_) | AccessAct::Release(_) => people(),
    }
}

fn mail(act: &MailAct) -> Need {
    match act {
        MailAct::Port25(act) => port25(act),
        MailAct::Relay(RelayAct::Open(_) | RelayAct::Pick(_) | RelayAct::OpenSignup | RelayAct::OpenDocs | RelayAct::CopyInclude(_) | RelayAct::Close) => Need::Person,
        MailAct::Relay(RelayAct::Host(_) | RelayAct::Port(_) | RelayAct::Test | RelayAct::TestSaved(_) | RelayAct::SwitchOn | RelayAct::SwitchOff(_)) => servers(ANY),
        MailAct::Reputation(RepAct::Check(_) | RepAct::OpenList(_) | RepAct::OpenCard(_)) => Need::Person,
        MailAct::Reputation(RepAct::FixDns(_)) => servers(ANY),
    }
}

fn port25(act: &Port25Act) -> Need {
    match act {
        Port25Act::Probe | Port25Act::CopyTicket | Port25Act::OpenSupport | Port25Act::CloseTicket => Need::Person,
        Port25Act::Provider(_) | Port25Act::Filed | Port25Act::NotFiled | Port25Act::OpenTicket | Port25Act::SaveKey | Port25Act::ForgetKey | Port25Act::OtherKey | Port25Act::Send => servers(ANY),
    }
}

/// What a member of a shared workspace does with it. The space itself refuses more ([`crate::ws_team_work`]).
fn team(act: &TeamAct) -> Need {
    match act {
        // somebody who waits, or was taken out, looks too
        TeamAct::Look => Need::Nothing,
        TeamAct::OpenShare | TeamAct::OpenJoin | TeamAct::JoinNext | TeamAct::JoinBack | TeamAct::PickDrive(_) | TeamAct::Share | TeamAct::StartAnew => Need::Right(Action::ManageOwners, "azworkspace-team-owner-only"),
        // only an owner shares a workspace: the first invitation asks for that right once more ([`crate::ws_team::share`])
        TeamAct::AddPerson | TeamAct::InviteNext | TeamAct::InviteBack | TeamAct::InviteLater => people(),
        TeamAct::Invite(_) | TeamAct::Withdraw(_) | TeamAct::LetIn { .. } | TeamAct::TakeOut(_) | TeamAct::ForgetTried(_) => people(),
        // the own ones; whose else he may take out the space says
        TeamAct::AddComputer | TeamAct::RemoveComputer(_) | TeamAct::CopyCode | TeamAct::ShareCode => Need::Person,
    }
}

fn vm(act: &VmAct) -> Need {
    match act {
        // the key of the server is made with the first two
        VmAct::Open(_) | VmAct::Own | VmAct::MakeKey | VmAct::Add => servers("azworkspace-vmp-not-allowed"),
        VmAct::AskEnd(_) | VmAct::End(_) | VmAct::Gone(_) => servers("azworkspace-vmp-end-not-allowed"),
        VmAct::Load | VmAct::Start | VmAct::Role(_) | VmAct::SortBy(_) | VmAct::Next | VmAct::Back | VmAct::More | VmAct::Done | VmAct::CloseSheet | VmAct::Light { .. } => Need::Person,
    }
}

fn buy(act: &BuyAct) -> Need {
    match act {
        BuyAct::Buy(_) | BuyAct::KeySave | BuyAct::KeyForget(_) | BuyAct::UseName(_) | BuyAct::Dismiss(..) => servers("azworkspace-buy-not-allowed"),
        BuyAct::Load | BuyAct::ReadKeys | BuyAct::Seller(_) | BuyAct::Pick(_) | BuyAct::Review | BuyAct::Cancel | BuyAct::Poll | BuyAct::LookAgain | BuyAct::OpenSeller(_) | BuyAct::CloseReceipt | BuyAct::LookExpiry => Need::Person,
    }
}

fn secrets(act: &SecretsAct) -> Need {
    match act {
        SecretsAct::Reload | SecretsAct::Hide | SecretsAct::PickKind(_) | SecretsAct::PickScope(_) | SecretsAct::PickTarget(_) => Need::Person,
        SecretsAct::Sheet(_) | SecretsAct::AskDelete(_) | SecretsAct::Connect | SecretsAct::Switch(_) | SecretsAct::CheckStore(_) | SecretsAct::DeleteStore(_) | SecretsAct::Save => servers(KEPT),
        SecretsAct::MakeRandom | SecretsAct::Show(_) | SecretsAct::EditOpen(_) | SecretsAct::EditSave | SecretsAct::EditReload | SecretsAct::Rotate(_) | SecretsAct::DeleteSecret => servers(KEPT),
    }
}

/// The keys are the ones of this computer: whoever sits at it has them. What changes a login on a server needs the right.
fn ssh(act: &SshAct) -> Need {
    match act {
        SshAct::PickProvider(_) | SshAct::OpenKey(_) | SshAct::CloseKey | SshAct::OpenServer(_) | SshAct::ConfigNotes | SshAct::AskRemoveClassical(_) | SshAct::WholeKey(_) => Need::Person,
        SshAct::RemoveClassical(_) => servers(ANY),
        SshAct::Key(KeyAct::Put { .. } | KeyAct::Replace(_) | KeyAct::FirstLogin(_) | KeyAct::PasswordOff(_) | KeyAct::PasswordOn(_)) => servers(ANY),
        SshAct::Key(KeyAct::NewAsk | KeyAct::New | KeyAct::PutAsk(_) | KeyAct::DeleteAsk(_) | KeyAct::Delete(_) | KeyAct::Protect(_) | KeyAct::ProtectFolder(_) | KeyAct::UseForServer(_)) => Need::Person,
        SshAct::Key(KeyAct::WriteBack(_) | KeyAct::ReplaceAsk(_) | KeyAct::FirstLoginAsk(_) | KeyAct::PasswordOffAsk(_)) => Need::Person,
    }
}

fn pages(act: &PagesAct) -> Need {
    match act {
        PagesAct::OpenPage(_) | PagesAct::Back(_) | PagesAct::OpenVm(_) | PagesAct::CopyLines(_) | PagesAct::DraftMode(_) | PagesAct::DraftVm(_) | PagesAct::DraftNetwork(_) | PagesAct::Sheet(_) => Need::Person,
        PagesAct::AddVm | PagesAct::SavePage | PagesAct::Enter | PagesAct::Mode { .. } | PagesAct::Vm { .. } | PagesAct::SaveName | PagesAct::SaveAddress | PagesAct::SaveLink | PagesAct::ClearLink(_) => servers(PAGES),
        PagesAct::RollBack(_) | PagesAct::SetLive { .. } | PagesAct::RemovePage(_) => servers(PAGES),
    }
}

/// The dashboards are shared work; what decides whether somebody is warned needs the right for the servers.
fn monitor(act: &MonitorAct) -> Need {
    match act {
        MonitorAct::Tick | MonitorAct::Refresh | MonitorAct::Tell(_) | MonitorAct::Range(_) | MonitorAct::Dashboard(_) | MonitorAct::RenameCancel | MonitorAct::EditorCancel | MonitorAct::Csv(_) | MonitorAct::CsvAll => Need::Person,
        MonitorAct::Alerts(_) | MonitorAct::Fold(_) | MonitorAct::Go(_) | MonitorAct::Rule(RuleAct::Cancel) => Need::Person,
        MonitorAct::ExportDashboard | MonitorAct::ImportCancel | MonitorAct::ExportCopy | MonitorAct::ExportSave | MonitorAct::ExportClose => Need::Person,
        MonitorAct::AutoRefresh(_) | MonitorAct::NewDashboard | MonitorAct::CopyDashboard | MonitorAct::DeleteDashboard | MonitorAct::RenameOpen | MonitorAct::RenameSave | MonitorAct::PanelNew | MonitorAct::PanelEdit(_) => Need::Right(Action::Write, ANY),
        MonitorAct::PanelCopy(_) | MonitorAct::PanelDelete(_) | MonitorAct::PanelMove(..) | MonitorAct::PanelPlace(..) | MonitorAct::Arrange(_) | MonitorAct::EditorSave | MonitorAct::ImportOpen | MonitorAct::ImportApply => Need::Right(Action::Write, ANY),
        MonitorAct::RuleOn(..) | MonitorAct::Rule(_) | MonitorAct::Silence { .. } | MonitorAct::Unsilence(_) | MonitorAct::InstallTimer(_) => servers(ANY),
    }
}

impl Ws {
    /// Whether somebody signed in whom this workspace does not know: he sees his code, and nothing of the workspace. A file that cannot be read is
    /// another thing: that is said on the Overview, and nothing is saved over it.
    pub(crate) fn is_stranger(&self) -> bool {
        self.has_sign_in() && !self.login.shown() && self.unreadable.is_none() && self.actor_role().is_none()
    }

    /// The sentence for such an account, with its code.
    pub(crate) fn stranger_words(&self) -> Words {
        if let Some(file) = &self.team.file {
            if !self.is_of_the_team() {
                return Words::new("azworkspace-team-other-account");
            }
            return if file.state.read == 0 { Words::new("azworkspace-team-waiting").arg("code", azworkspace_core::account::short_id(&file.member)) } else { Words::new("azworkspace-team-ended") };
        }
        Words::new("azworkspace-who-unknown").arg("code", self.login.account_label().unwrap_or_default())
    }
}

/// What `act` needs in `ws`: the table, and for a line of the Overview what pressing it does.
fn need(ws: &Ws, act: &Act) -> Need {
    match act {
        Act::Ask(inner) | Act::Sure(inner) => need(ws, inner),
        Act::Fix(id) if crate::ws_actions::repairs(ws, id) => servers(ANY),
        act => needs(act),
    }
}

/// Why the person who acts may not do `act`; `None` when he may.
pub(crate) fn refused(ws: &Ws, act: &Act) -> Option<Words> {
    match (need(ws, act), ws.actor_role(), &ws.unreadable) {
        (Need::Nothing, _, _) | (Need::Person, Some(_), _) => None,
        // the file could not be read: nobody knows who has a role, the pages say what is wrong, and nothing is saved
        (Need::Person, None, Some(_)) if !ws.login.shown() => None,
        (Need::Right(..), None, Some(words)) if !ws.login.shown() => Some(words.clone()),
        (_, None, _) => Some(ws.stranger_words()),
        (Need::Right(action, words), Some(role), _) => (!role.allows(action)).then(|| Words::new(words)),
    }
}

/// Whether `act` opens a form of a deploy or changes a choice in it: no server and no folder is touched.
fn only_fills_in(act: &DeployAct) -> bool {
    match act {
        DeployAct::Sheet(_) | DeployAct::Back(_) | DeployAct::Folder(_) | DeployAct::RollOutFolder(_) | DeployAct::Form { .. } | DeployAct::NewPage(_) | DeployAct::CopyLink(_) => true,
        DeployAct::Source(_) | DeployAct::LookFolder | DeployAct::Made(_) | DeployAct::AllFrameworks | DeployAct::Staged(_) | DeployAct::Advanced | DeployAct::Smaller(..) => true,
        DeployAct::Version(_) | DeployAct::Percent(_) | DeployAct::Minutes(_) | DeployAct::Look => true,
        DeployAct::Workflow | DeployAct::Deploy | DeployAct::Rollout | DeployAct::RollBack | DeployAct::Preview | DeployAct::EndPreviews(_) => false,
        DeployAct::Remove(_) | DeployAct::Pause { .. } | DeployAct::Resend(_) | DeployAct::Pin { .. } | DeployAct::Memory | DeployAct::Enter => false,
    }
}

/// Whether the key has to be proven before `act` is done: nobody proved it in this run, the sign-in is remembered, and `act` is more than a look.
pub(crate) fn asks_key(ws: &Ws, act: &Act) -> bool {
    let looks = match act {
        Act::Ask(inner) | Act::Sure(inner) => return asks_key(ws, inner),
        Act::People(act) => crate::ws_groups::only_looks(act),
        // a folder is only kept, and its form opens
        Act::Half(HalfAct::KeepFolder(_) | HalfAct::PutOnline(_)) => true,
        // it leads to a form; the flow of a server makes a key for it
        Act::Half(HalfAct::Get { need, .. }) => match need {
            azworkspace_core::half::Need::Domain | azworkspace_core::half::Need::ThisDomain(_) | azworkspace_core::half::Need::WhichDomain => true,
            azworkspace_core::half::Need::MailServer | azworkspace_core::half::Need::WebServer => false,
        },
        Act::Own(_) | Act::Recovery(crate::ws_recovery::RecoveryAct::Save | crate::ws_recovery::RecoveryAct::CopyRest | crate::ws_recovery::RecoveryAct::SaveCopy) => false,
        // a form is filled in before anything is asked: AzDrive opens one, and a start asks the keyring nothing
        Act::Deploy(act) if only_fills_in(act) => true,
        Act::NewSite(NewAct::Open | NewAct::OpenFor(_) | NewAct::Language(_) | NewAct::Network(_) | NewAct::Data(_)) => true,
        // the keys of the space are in the keyring
        Act::Team(act) => matches!(act, TeamAct::OpenShare | TeamAct::OpenJoin | TeamAct::JoinBack | TeamAct::AddPerson | TeamAct::InviteBack | TeamAct::PickDrive(_) | TeamAct::CopyCode | TeamAct::ShareCode),
        act => !matches!(need(ws, act), Need::Right(..)),
    };
    !looks && ws.has_sign_in() && ws.login.step == ws_login::Step::Remembered
}

/// Whether the timer may do `act` by itself now: the right is there, and no key has to be asked for first.
pub(crate) fn by_itself(ws: &Ws, act: &Act) -> bool {
    refused(ws, act).is_none() && !asks_key(ws, act)
}

#[cfg(test)]
#[path = "ws_rights_test.rs"]
mod ws_rights_test;
