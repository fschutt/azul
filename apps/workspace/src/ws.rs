//! What the workspace window holds while it runs: the saved workspace, the section and tab that are
//! open, the sheet that lies over the page, the texts being typed, what the worker is doing.
//!
//! Nothing here draws and nothing waits: the screens read it (`ws_frame` and the section files),
//! the callbacks change it (`ws_actions`), the worker's answers are put into it (`ws_jobs`). The
//! saved part is `Workspace` of the core crate, written to `workspace.json` on the worker after
//! every change. A pasted private key is in `Drafts` until it is taken into the key store; it is
//! never written to a file.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use azul_storage::{
    keyring::{Asking, KeyringGate, KeyringStore},
    transport::Transport,
};
use azul_storage_azul::azul_keyring::{azlin_keyring, azlin_keyring_of};
use azworkspace_core::{
    admin_model::{self, TypedServer, Workspace},
    advanced::AdvancedView,
    dns::{DnsLookup, MicroDns},
    dns_records::Expected,
    domain_connect::{Discovery, Route, UrlSigner},
    limits::Limits,
    secrets_flow,
    ssh::{HostKey, SshTransport},
    ssh_keys::KeyRef,
    stalwart_approved::Approved,
    stalwart_ssh::{Reach, TcpReach},
    upgrade::{ReleaseCache, RefreshState, ServerFacts},
    words::Words,
    zone_net::{MicroNet, ZoneNet},
    wants::{Want, Wants},
};

use crate::{
    ws_jobs::{TeamSave, WsJob},
    ws_fakes,
    ws_keystore::{OfAccount, Owner, StoreSsh},
    ws_lines::{self, Line},
    ws_nav::{Section, View},
    ws_team::OnDisk,
};

/// The outside world a worker may touch. A run for users has the real one; `--sample` and the
/// scenarios have the stand-ins of `ws_fakes` and touch nothing.
#[derive(Clone)]
pub(crate) struct Services {
    pub(crate) ssh: Arc<dyn SshTransport>,
    pub(crate) reach: Arc<dyn Reach>,
    pub(crate) http: Arc<dyn Transport>,
    /// The signing service of the Domain Connect links; none until it exists.
    pub(crate) signer: Option<Arc<dyn UrlSigner>>,
    /// `None`: the real name servers. `Some(n)`: the sample DNS holds the first `n` lines asked.
    pub(crate) sample_dns: Option<usize>,
    /// What "Add server" touches besides the web: the list of the servers that an earlier version ordered (and the simulators of a sample run).
    pub(crate) vm: crate::ws_vm_fakes::VmServices,
    /// What "Get a domain" touches besides the web: the journals of the purchases and the clock (and the simulators of a sample run).
    pub(crate) buy: crate::ws_buy_fakes::BuyServices,
    /// The keyring of the system: the tokens and secrets of the user live here and nowhere else.
    /// Blocking: only a worker reads or writes it. It is the keyring of what the person does: its
    /// first operation opens the gate. Behind the gate the start of the app does nothing with it.
    pub(crate) keyring: Arc<dyn KeyringStore>,
    /// The keyring of what runs by itself (the timer's looks): the same keyring behind the same gate,
    /// but it never opens it and never shows the system's prompt.
    pub(crate) timer_keyring: Arc<dyn KeyringStore>,
    /// The same of the keys that sign pages, and of the secrets of builds.
    pub(crate) timer_owner: Arc<dyn KeyringStore>,
    pub(crate) timer_ci: Option<Arc<dyn KeyringStore>>,
    /// Makes the services of another workspace of this computer, and those of a new session. None in a sample run: it has one workspace.
    pub(crate) maker: Option<Maker>,
    /// The account whose keys the keyrings hand out.
    pub(crate) owner: Owner,
    /// The keyring of the system as it is, for the keys that an earlier version kept without an account. None in a sample run.
    pub(crate) unnamed: Option<crate::ws_old_keys::Unnamed>,
    /// The gate of both: closed until the person's first action that reaches for a credential.
    pub(crate) gate: KeyringGate,
    /// The keyring of azproxy's keys (service `io.azlin.azproxy`: the owner key and the control key, shared with the command
    /// line), behind the same gate. Only a job of "Connect" hands it to azproxy.
    pub(crate) owner_keyring: Arc<dyn KeyringStore>,
    /// What the move of a domain's DNS to Cloudflare touches besides the web: the name servers, the clock, the saved state.
    pub(crate) mover: crate::ws_move_fakes::MoveServices,
    /// The stores of secrets and the question to the person before a value is shown.
    pub(crate) secrets: crate::ws_secrets::SecretServices,
    /// The seams to the machines that serve the pages and build together: the proxy, the mesh, the install of their programs.
    pub(crate) backends: crate::ws_backends::Backends,
    /// The DNS of "Connect" of a page: who keeps the zone of a host, and whether the host answers with the servers.
    pub(crate) connect_dns: Arc<dyn DnsLookup>,
    /// The way to Azlin's own hosts, for the signed list of that version; none in a sample run.
    pub(crate) azlin: Option<Arc<dyn Transport>>,
    /// The version of the mail server that is installed and updated to, with its files and the known holes.
    pub(crate) approved: Arc<Approved>,
    /// The same seams for a look that runs by itself: their keyrings never open the gate and never ask.
    pub(crate) timer_backends: crate::ws_backends::Backends,
    /// The copies of the mail in the drive, for a mailbox that is brought back.
    pub(crate) copies: Arc<dyn crate::ws_mail_back::MailCopies>,
    /// The keyring of the stores of secrets of CI. None in a sample run.
    pub(crate) ci_keyring: Option<Arc<dyn KeyringStore>>,
    /// Which account proved its key in this run: its keys are copied for the recovery code.
    pub(crate) proven: crate::ws_recovery::Proven,
    /// The home of azproxy, which notes the keys of the servers and websites that this computer has. None in a sample run.
    pub(crate) proxy_home: Option<PathBuf>,
    /// The store of azci, with the machines that this computer reaches. None in a sample run.
    pub(crate) azci_store: Option<PathBuf>,
    /// The way of the signed orders to the servers.
    pub(crate) door: Arc<dyn crate::ws_orders::Door>,
}

/// The client of the signing service of the Domain Connect links, at its own address. The private key is
/// in the service, never in this app. Where the service does not answer, the page offers the lines
/// to copy, as it does for a provider that has not switched our template on.
pub(crate) fn production_signer(http: Arc<dyn Transport>) -> Arc<dyn UrlSigner> {
    Arc::new(azworkspace_core::signer_client::HttpSigner::production(http))
}

/// Makes the services behind a gate for the workspace in a folder and its account.
pub(crate) type Maker = Arc<dyn Fn(&KeyringGate, &Path, &Owner) -> Services + Send + Sync>;

impl Services {
    /// The real world.
    pub(crate) fn real() -> Services {
        // The start reaches for no credential: the gate opens when somebody signed in, and nothing else opens it.
        let maker: Maker = Arc::new(|gate, dir, owner| Services::real_behind(gate.clone(), Some(dir), owner).with_secret_stores(dir));
        Services { maker: Some(maker), ..Services::real_behind(KeyringGate::closed(), None, &Owner::not_yet()) }
    }

    /// The services of the workspace in `dir` for its account `owner`: a key that is kept there is copied for the account's recovery code.
    /// Their keyrings belong to the session of the gate that runs now.
    pub(crate) fn at(&self, dir: &Path, owner: &Owner) -> Services {
        self.behind(&self.gate, dir, owner)
    }

    /// The same for the work that finds out who sits here, and for that alone: as long as nobody has shown who they are, the gate lets only
    /// these keyrings through ([`KeyringGate::open_for_proof`]).
    pub(crate) fn for_proof(&self, dir: &Path, owner: &Owner) -> Services {
        self.behind(&self.gate.for_proof(), dir, owner)
    }

    /// The services with keyrings behind `gate`, which is the one of these services.
    fn behind(&self, gate: &KeyringGate, dir: &Path, owner: &Owner) -> Services {
        match &self.maker {
            Some(make) => {
                // the signed list of the approved mail servers was read at the start or looked up since: it is the same for everybody
                let mut next = Services { maker: self.maker.clone(), approved: self.approved.clone(), gate: self.gate.clone(), owner: owner.clone(), ..make(gate, dir, owner) };
                next.secrets.keep_question(self.secrets.system.clone());
                next
            }
            None => self.clone(),
        }
    }

    /// The keyrings that hold the keys of the workspace.
    pub(crate) fn keyrings(&self) -> crate::ws_recovery::Keyrings {
        crate::ws_recovery::Keyrings { shared: self.keyring.clone(), owner: self.owner_keyring.clone(), ci: self.ci_keyring.clone() }
    }

    /// The same for work that nobody asked for: they ask the person nothing.
    pub(crate) fn quiet_keyrings(&self) -> crate::ws_recovery::Keyrings {
        crate::ws_recovery::Keyrings { shared: self.timer_keyring.clone(), owner: self.timer_owner.clone(), ci: self.timer_ci.clone() }
    }

    /// The real world behind `gate`. The keyrings belong to the session of the gate as it is now: after it was closed they
    /// read nothing any more, and the next sign-in makes new ones.
    fn real_behind(gate: KeyringGate, dir: Option<&Path>, owner: &Owner) -> Services {
        // a phone has no `ssh-keyscan`: it reads a host key with the pure-Rust client
        let ssh: Arc<dyn SshTransport> = if cfg!(any(target_os = "android", target_os = "ios")) { Arc::new(StoreSsh::scanner()) } else { Arc::new(crate::ws_keyssh::KeySsh::new(None)) };
        let http: Arc<dyn Transport> = Arc::new(azul_storage_azul::azul_transport::AzulTransport::foreign("AzWorkspace"));
        // Each belongs to the session that runs now: after a sign-out it reads nothing, also when somebody has signed in again. Work of
        // somebody who left goes on with it. None opens the gate: the sign-in does.
        let asking: Arc<dyn KeyringStore> = Arc::new(azlin_keyring(&gate, Asking::User).of_this_session());
        let quiet: Arc<dyn KeyringStore> = Arc::new(azlin_keyring(&gate, Asking::Never).of_this_session());
        let keyring = OfAccount::new(asking.clone(), quiet.clone(), owner);
        let owner_keyring: Arc<dyn KeyringStore> = Arc::new(azlin_keyring_of(&gate, azproxy::keychain::OWNER_SERVICE, Asking::User).of_this_session());
        let timer_keyring = OfAccount::new(quiet.clone(), quiet.clone(), owner);
        let unnamed = Some(crate::ws_old_keys::Unnamed { asking, quiet, gate: gate.clone(), records: crate::ws_key_records::Records::of_this_computer() });
        let timer_owner: Arc<dyn KeyringStore> = Arc::new(azlin_keyring_of(&gate, azproxy::keychain::OWNER_SERVICE, Asking::Never).of_this_session());
        let proven = crate::ws_recovery::Proven::default();
        let with_copy = |keyring: Arc<dyn KeyringStore>, service: &'static str| match dir {
            Some(dir) => crate::ws_recovery::WithCopy::new(keyring, service, dir.to_path_buf(), proven.clone()),
            None => keyring,
        };
        let (keyring, owner_keyring) = (with_copy(keyring, crate::ws_recovery::SHARED), with_copy(owner_keyring, azproxy::keychain::OWNER_SERVICE));
        let copies = Arc::new(crate::ws_mail_back::DriveCopies { keyring: keyring.clone(), quiet: timer_keyring.clone() });
        let proxy_home = crate::ws_connect_real::AzproxyConnect::of_this_computer().home().map(|home| home.dir().to_path_buf());
        let door = Arc::new(crate::ws_orders::RealDoor { keyring: keyring.clone(), home: proxy_home.clone() });
        Services {
            ci_keyring: None,
            proven,
            proxy_home,
            azci_store: crate::ws_mesh_real::store_root(),
            ssh,
            copies,
            reach: Arc::new(TcpReach::default()),
            signer: Some(production_signer(http.clone())),
            http,
            sample_dns: None,
            vm: crate::ws_vm_fakes::VmServices::real(),
            buy: crate::ws_buy_fakes::BuyServices::real(),
            keyring: keyring.clone(),
            timer_keyring: timer_keyring.clone(),
            timer_backends: crate::ws_backends::Backends::real(timer_keyring.clone(), timer_keyring.clone(), timer_owner.clone()),
            timer_owner,
            timer_ci: None,
            maker: None,
            owner_keyring: owner_keyring.clone(),
            owner: owner.clone(),
            unnamed,
            gate,
            mover: crate::ws_move_fakes::MoveServices::real(),
            secrets: crate::ws_secrets::SecretServices::real(),
            backends: crate::ws_backends::Backends::real(keyring, timer_keyring, owner_keyring),
            connect_dns: Arc::new(MicroDns::default()),
            azlin: Some(Arc::new(azul_storage_azul::azul_transport::AzulTransport::azlin("AzWorkspace"))),
            approved: Arc::new(Approved::default()),
            door,
        }
    }

    /// The services of a job that signs in to a server with `key`. A key that is in the key store
    /// (it has no file) is read from there when a call needs it. A key file, and a sample run, keep the
    /// services as they are.
    pub(crate) fn for_key(&self, key: Option<&KeyRef>) -> Services {
        match key.and_then(KeyRef::store_name) {
            Some(name) if self.sample_dns.is_none() => Services { ssh: Arc::new(StoreSsh::device(self.keyring.clone(), name)), ..self.clone() },
            _ => self.clone(),
        }
    }

    /// The services of work that starts by itself (a timer's look): the keyring of it never opens the
    /// gate and never asks the person.
    pub(crate) fn for_timer(&self) -> Services {
        Services { keyring: self.timer_keyring.clone(), backends: self.timer_backends.clone(), ..self.clone() }
    }

    /// Whether this is the real world (a sample run has no keyring and no servers).
    pub(crate) fn is_real(&self) -> bool {
        self.sample_dns.is_none()
    }

    /// The stores of secrets of the workspace in `dir`: they live in `<azlin folder>/ci`, where AzCI looks too.
    fn with_secret_stores(mut self, dir: &std::path::Path) -> Services {
        if self.is_real() {
            let keyring: Arc<dyn KeyringStore> = Arc::new(azlin_keyring_of(&self.gate, azworkspace_core::secret_stores_library::KEYRING_SERVICE, Asking::User).of_this_session());
            let keyring = crate::ws_recovery::WithCopy::new(keyring, azworkspace_core::secret_stores_library::KEYRING_SERVICE, dir.to_path_buf(), self.proven.clone());
            self.ci_keyring = Some(keyring.clone());
            self.timer_ci = Some(Arc::new(azlin_keyring_of(&self.gate, azworkspace_core::secret_stores_library::KEYRING_SERVICE, Asking::Never).of_this_session()));
            self.secrets = crate::ws_secrets::SecretServices::real_in(dir.join("ci"), keyring);
        }
        self
    }

    /// The keyring a job that keeps a key is given: none in a sample run (it keeps the key in memory and
    /// touches no keyring).
    pub(crate) fn keyring_for_jobs(&self) -> Option<Arc<dyn KeyringStore>> {
        self.sample_dns.is_none().then(|| self.keyring.clone())
    }

    /// The keyring of azproxy's keys for a job of "Connect": none in a sample run.
    pub(crate) fn owner_keyring_for_jobs(&self) -> Option<Arc<dyn KeyringStore>> {
        self.sample_dns.is_none().then(|| self.owner_keyring.clone())
    }

    /// Whether a credential may be read: somebody signed in (the gate of a sample run is always open).
    pub(crate) fn keys_ready(&self) -> bool {
        self.gate.is_open()
    }

    /// The stand-ins: nothing leaves this computer.
    pub(crate) fn sample() -> Services {
        #[cfg(test)]
        crate::l10n::in_english_as_a_callback();
        let backends = crate::ws_backends::Backends::sample(azul_appkit::update::unix_now());
        let world = crate::ws_vm_fakes::VmWorld::new();
        let buy_world = crate::ws_buy_fakes::BuyWorld::new();
        let keyring: Arc<dyn KeyringStore> = Arc::new(ws_fakes::SampleKeyring::default());
        Services {
            ssh: Arc::new(ws_fakes::SampleSsh::default()),
            reach: Arc::new(ws_fakes::SampleReach(true)),
            http: Arc::new(ws_fakes::SampleHttp::with_worlds(world.clone(), buy_world.clone())),
            signer: Some(Arc::new(ws_fakes::SampleSigner { works: true })),
            sample_dns: Some(0),
            vm: crate::ws_vm_fakes::VmServices::sample(world),
            buy: crate::ws_buy_fakes::BuyServices::sample(buy_world),
            timer_keyring: keyring.clone(),
            keyring,
            owner_keyring: Arc::new(ws_fakes::SampleKeyring::default()),
            timer_owner: Arc::new(ws_fakes::SampleKeyring::default()),
            timer_ci: None,
            maker: None,
            owner: Owner::not_yet(),
            unnamed: None,
            gate: KeyringGate::opened_for("a sample run"),
            mover: crate::ws_move_fakes::MoveServices::sample(crate::ws_move_fakes::MoveWorld::new()),
            secrets: crate::ws_secrets::SecretServices::sample(),
            timer_backends: backends.clone(),
            backends,
            connect_dns: Arc::new(ws_fakes::connect_dns()),
            azlin: None,
            approved: Arc::new(Approved::default()),
            copies: Arc::new(crate::ws_mail_back::SampleCopies),
            ci_keyring: None,
            proven: crate::ws_recovery::Proven::default(),
            proxy_home: None,
            azci_store: None,
            door: Arc::new(ws_fakes::SampleDoor::default()),
        }
    }

    /// The DNS that finds out who looks after a domain.
    pub(crate) fn discovery_dns(&self) -> Box<dyn DnsLookup> {
        match self.sample_dns {
            Some(_) => Box::new(ws_fakes::discovery_dns()),
            None => Box::new(MicroDns::default()),
        }
    }

    /// The DNS that reads the reverse names of the addresses of servers (public names, asked from this
    /// computer).
    pub(crate) fn reverse_dns(&self) -> Box<dyn DnsLookup> {
        match self.sample_dns {
            Some(_) => Box::new(crate::ws_mail_fakes::sample_reverse_dns()),
            None => Box::new(MicroDns::default()),
        }
    }

    /// The network that reads the lines of a zone back from the zone's own name servers.
    pub(crate) fn zone_net_for(&self, records: &[Expected]) -> Box<dyn ZoneNet> {
        match self.sample_dns {
            Some(found) => Box::new(ws_fakes::SampleZone::new(records, found)),
            None => Box::new(MicroNet::default()),
        }
    }

    /// Whether a signing service is configured (matching `dns_path::apply_or_rows`).
    /// No probe query is sent because the real signer refuses unknown parameters.
    pub(crate) fn can_sign(&self) -> bool {
        self.signer.is_some()
    }
}

/// The texts a field holds while it is typed (nothing of it is saved before a button keeps it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Field {
    #[default]
    None,
    ServerName,
    ServerHost,
    ServerPort,
    ServerUser,
    KeyText,
    Domain,
    /// A name the user would like ("I have no domain yet").
    Idea,
    /// The key pasted for one domain at the company that keeps its names. In memory only.
    CfToken(crate::ws_cloudflare::KeyFor),
    NameServer,
    FirstAddress,
    PersonName,
    PersonLocal,
    /// What is typed to find a person in the sheet that puts one into a group.
    GroupQuery,
    /// The name of a group being made or renamed.
    GroupName,
    /// The recovery code, as it is typed. In memory only.
    RecoveryCode,
    /// The password of the local account of this computer. In memory only.
    LocalPassword,
    /// What the person calls the account.
    AccountName,
    /// The folder that several people write to, on the card of the groups file.
    SharedFolder,
    /// The folder of a shared workspace.
    TeamFolder,
    /// The code of somebody else's workspace. In memory only.
    TeamCode,
    /// The name of the person who is invited, and the one of whoever invites and stands in no list yet.
    InviteName,
    OwnName,
    /// The folder or the file of a copy of the workspace.
    RecoveryPath,
    /// A text of the form of a new site.
    NewSite(crate::ws_newsite::NewField),
    /// A text of the sheet of an opened `.sdt` file.
    File(crate::ws_openfile::FileField),
    /// A text of the pages (the file, the name and the address of a page, a share link being pasted).
    Pages(crate::ws_pages::PageField),
    /// A text of the Sending tab of Mail.
    Mail(crate::ws_mail_work::MailField),
    /// A text of "Add server".
    Vm(crate::ws_vm_picker::VmField),
    /// The address of the repository that a server runs.
    CiRepository,
    /// The name of the server that is to be ended, typed again.
    VmEndName,
    /// A text of the form of the copy to the drive.
    Drive(crate::ws_drive::DriveField),
    /// The key of the Cloudflare account for the move of a domain's DNS. In memory only.
    MoveKey,
    /// The zone file pasted for the move of a domain's DNS.
    MoveFile,
    /// A text of "Get a domain" (the key of the seller: in memory only).
    Buy(crate::ws_buy::BuyField),
    /// A text of the stores of secrets (the token and the values: in memory only).
    Secrets(crate::ws_secrets::SecretField),
    /// A text of the calls to the machines that serve a page (the folder or the file a new version comes from).
    Deploy(crate::ws_deploy::DeployField),
    /// A text of the networks (the name of the one being made).
    Networks(crate::ws_networks::NetworkField),
    /// A text of the databases (the name and the address of the one being added; an address never holds a password).
    Databases(crate::ws_databases::DatabaseField),
    /// A text of the advanced part of the databases (a password among them).
    Adv(crate::ws_advdb::AdvField),
    /// A text of the mail server of a site (its password: in memory only, cleared when the servers have it).
    Out(crate::ws_outside::OutField),
    /// The form of a new deploy key.
    SiteKeys(crate::ws_site_keys::KeyField),
    /// A text of the Runners section (the name of a secret or of an agent being put into the list; never the secret itself).
    Runners(crate::ws_runners::RunnerField),
    /// A text of the SSH keys (a passphrase, a password: in memory only, cleared when used).
    Ssh(crate::ws_key_work::SshField),
    /// A text of "Connect" of a page (the host name, the Cloudflare token: in memory only, the source).
    PageConnect(crate::ws_connect::ConnectField),
    /// A text of "Advanced" of a domain (the Cloudflare token: in memory only; the fields of one DNS record).
    Zone(crate::ws_zone::ZoneField),
    /// A text of the requests (the folder, the name of the admin, the reason of a refusal).
    Requests(crate::ws_requests::RequestField),
    /// A text of the form of an alert rule.
    Rule(crate::ws_rule_editor::RuleField),
}

/// The drafts, one per field.
#[derive(Clone, Debug, Default)]
pub(crate) struct Drafts {
    pub(crate) server_name: String,
    pub(crate) server_host: String,
    pub(crate) server_port: String,
    pub(crate) server_user: String,
    /// A pasted private key. In memory only: never in `workspace.json`, a log or a command line.
    pub(crate) key_text: String,
    pub(crate) domain: String,
    /// A name the user would like to buy, typed on the page "I have no domain yet".
    pub(crate) idea: String,
    /// The key pasted for Cloudflare: in memory only, never in `workspace.json`, a log or a command line.
    pub(crate) cf_token: crate::ws_cloudflare::PastedKey,
    /// One name server typed for "Check now" (empty: the zone's own).
    pub(crate) name_server: String,
    pub(crate) first_address: String,
    pub(crate) person_name: String,
    /// The recovery code as it is typed again, or typed to come back.
    pub(crate) recovery_code: String,
    pub(crate) local_password: crate::ws_person_ui::PasswordDraft,
    pub(crate) account_name: String,
    /// The folder that several people write to, on the card of the groups file.
    pub(crate) shared_folder: String,
    /// The folder of a shared workspace, and the code somebody sent.
    pub(crate) team_folder: String,
    pub(crate) team_code: String,
    pub(crate) invite_name: String,
    pub(crate) own_name: String,
    /// The folder a copy of the workspace goes to, or the file one comes from.
    pub(crate) recovery_path: String,
    pub(crate) person_local: String,
    /// The domain that was picked for the new person; none: the one whose mail works, else the first.
    pub(crate) person_domain: Option<String>,
    /// Whom the new address is for, as it was picked ([`crate::ws_people::whose`]).
    pub(crate) whose: Option<crate::ws_people::Whose>,
    pub(crate) group_query: String,
    pub(crate) group_name: String,
    /// The texts typed on the Sending tab of Mail (the secrets among them print as `***`).
    pub(crate) mail: crate::ws_mail_work::MailDrafts,
    pub(crate) vm_end_name: String,
    /// The key of the Cloudflare account for the move of a domain's DNS: in memory only, and it prints as `***`.
    pub(crate) move_key: crate::ws_move_dns::KeyDraft,
    /// The zone file pasted for the move of a domain's DNS.
    pub(crate) move_file: String,
    /// The texts of the form of the copy to the drive (the key is the public half).
    pub(crate) drive: crate::ws_drive::DriveDrafts,
    /// The texts typed in "Get a domain" (the key prints as `***`).
    pub(crate) buy: crate::ws_buy::BuyDrafts,
    /// The texts typed for the stores of secrets (the token and the values print as `***`).
    pub(crate) secrets: crate::ws_secrets::SecretDrafts,
}

impl Drafts {
    /// The draft of `field`.
    #[cfg(test)]
    pub(crate) fn get(&self, field: &Field) -> &str {
        match field {
            Field::None => "",
            Field::ServerName => &self.server_name,
            Field::ServerHost => &self.server_host,
            Field::ServerPort => &self.server_port,
            Field::ServerUser => &self.server_user,
            Field::KeyText => &self.key_text,
            Field::Domain => &self.domain,
            Field::Idea => &self.idea,
            Field::CfToken(_) => self.cf_token.text(),
            Field::NameServer => &self.name_server,
            Field::FirstAddress => &self.first_address,
            Field::PersonName => &self.person_name,
            Field::RecoveryCode => &self.recovery_code,
            Field::LocalPassword => self.local_password.text(),
            Field::AccountName => &self.account_name,
            Field::SharedFolder => &self.shared_folder,
            Field::TeamFolder => &self.team_folder,
            Field::TeamCode => &self.team_code,
            Field::InviteName => &self.invite_name,
            Field::OwnName => &self.own_name,
            Field::RecoveryPath => &self.recovery_path,
            Field::PersonLocal => &self.person_local,
            Field::GroupQuery => &self.group_query,
            Field::GroupName => &self.group_name,
            Field::Mail(field) => self.mail.get(*field),
            Field::VmEndName => &self.vm_end_name,
            Field::Drive(field) => self.drive.get(*field),
            Field::MoveKey => &self.move_key.0,
            Field::MoveFile => &self.move_file,
            Field::Buy(field) => self.buy.get(*field),
            Field::Secrets(field) => self.secrets.get(*field),
            Field::Deploy(_) | Field::SiteKeys(_) => "",
            // the texts of "Connect" are kept by its screen (`Ws::draft`)
            Field::PageConnect(_) | Field::Zone(_) => "",
            // the texts of the requests and of a rule are kept by their screens (`Ws::draft`)
            Field::Requests(_) | Field::Rule(_) => "",
            // the texts of the networks are kept by their screen (`Ws::draft`)
            Field::Networks(_) => "",
            // the texts of the databases are kept by their screen (`Ws::draft`)
            Field::Databases(_) | Field::Adv(_) | Field::Out(_) => "",
            // the texts of the Runners section are kept by their screen (`Ws::draft`)
            Field::Runners(_) | Field::Ssh(_) => "",
            // the texts of the pages and of a new site are kept by their screens (`Ws::draft`)
            Field::Pages(_) | Field::File(_) | Field::NewSite(_) => "",
            // the texts of "Add server" are kept by its flow (`Ws::draft`)
            Field::Vm(_) | Field::CiRepository => "",
        }
    }

    /// Keeps `text` as the draft of `field`.
    pub(crate) fn set(&mut self, field: &Field, text: &str) {
        let slot = match field {
            Field::None => return,
            Field::ServerName => &mut self.server_name,
            Field::ServerHost => &mut self.server_host,
            Field::ServerPort => &mut self.server_port,
            Field::ServerUser => &mut self.server_user,
            Field::KeyText => &mut self.key_text,
            Field::Domain => &mut self.domain,
            Field::Idea => &mut self.idea,
            Field::CfToken(owner) => {
                self.cf_token = crate::ws_cloudflare::PastedKey::typed(owner, text);
                return;
            }
            Field::NameServer => &mut self.name_server,
            Field::FirstAddress => &mut self.first_address,
            Field::PersonName => &mut self.person_name,
            Field::RecoveryCode => &mut self.recovery_code,
            Field::LocalPassword => {
                self.local_password = crate::ws_person_ui::PasswordDraft::of(text);
                return;
            }
            Field::AccountName => &mut self.account_name,
            Field::SharedFolder => &mut self.shared_folder,
            Field::TeamFolder => &mut self.team_folder,
            Field::TeamCode => &mut self.team_code,
            Field::InviteName => &mut self.invite_name,
            Field::OwnName => &mut self.own_name,
            Field::RecoveryPath => &mut self.recovery_path,
            Field::PersonLocal => &mut self.person_local,
            Field::GroupQuery => &mut self.group_query,
            Field::GroupName => &mut self.group_name,
            Field::Mail(field) => {
                self.mail.set(*field, text);
                return;
            }
            Field::VmEndName => &mut self.vm_end_name,
            Field::Drive(field) => {
                self.drive.set(*field, text);
                return;
            }
            Field::MoveKey => &mut self.move_key.0,
            Field::MoveFile => &mut self.move_file,
            Field::Buy(field) => {
                self.buy.set(*field, text);
                return;
            }
            Field::Secrets(field) => {
                self.secrets.set(*field, text);
                return;
            }
            Field::Deploy(_) | Field::SiteKeys(_) => return,
            // the texts of "Connect" are kept by its screen (`Ws::keep_draft`)
            Field::PageConnect(_) | Field::Zone(_) => return,
            // the texts of the requests and of a rule are kept by their screens (`Ws::keep_draft`)
            Field::Requests(_) | Field::Rule(_) => return,
            // the texts of the networks are kept by their screen (`Ws::keep_draft`)
            Field::Networks(_) => return,
            // the texts of the databases are kept by their screen (`Ws::keep_draft`)
            Field::Databases(_) | Field::Adv(_) | Field::Out(_) => return,
            // the texts of the Runners section are kept by their screen (`Ws::keep_draft`)
            Field::Runners(_) | Field::Ssh(_) => return,
            // the texts of the pages and of a new site are kept by their screens (`Ws::keep_draft`)
            Field::Pages(_) | Field::File(_) | Field::NewSite(_) => return,
            // the texts of "Add server" are kept by its flow (`Ws::keep_draft`)
            Field::Vm(_) | Field::CiRepository => return,
        };
        *slot = text.to_string();
    }
}

/// Which text the Advanced page shows its lines in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lines {
    Table,
    Zone,
}

/// Whom the "Check now" of the Advanced page asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    /// The name servers of the zone, each one directly.
    ZoneServers,
    /// A public resolver: what the world sees.
    Public,
    /// One name server typed by the user.
    OneServer,
}

/// What is known of one domain beyond what is saved: the discovery and the page the user is on.
#[derive(Clone, Debug)]
pub(crate) struct DomainView {
    pub(crate) name: String,
    /// What the discovery found; `None` before it ran or when it failed.
    pub(crate) discovery: Option<Discovery>,
    /// Why the discovery failed.
    pub(crate) failed: Option<Words>,
    /// Whether the signing service answered when the discovery ran.
    pub(crate) can_sign: bool,
    /// The user took the way of copying the lines, or there is no other way.
    pub(crate) advanced: bool,
    pub(crate) lines: Lines,
    pub(crate) ask: Ask,
    /// What the last look found, as the Advanced page shows it (the rows, which servers answered,
    /// the texts to copy); `None` before the first look.
    pub(crate) adv: Option<Box<AdvancedView>>,
    /// When the last look was made (seconds since 1970; 0: none).
    pub(crate) looked_at: u64,
    /// Where the lines stand at Cloudflare, for a domain whose names are kept there.
    pub(crate) cf: crate::ws_cloudflare::Cf,
    /// Whether the key that a write would take now is the one that was checked.
    pub(crate) cf_key: crate::ws_cloudflare::KeyCheck,
}

impl DomainView {
    pub(crate) fn new(name: &str) -> DomainView {
        DomainView {
            name: name.to_string(),
            discovery: None,
            failed: None,
            can_sign: false,
            advanced: false,
            lines: Lines::Table,
            ask: Ask::ZoneServers,
            adv: None,
            looked_at: 0,
            cf: crate::ws_cloudflare::Cf::default(),
            cf_key: crate::ws_cloudflare::KeyCheck::Open,
        }
    }

    /// What the app does about the lines of this domain.
    pub(crate) fn route(&self) -> Route {
        match &self.discovery {
            Some(found) => found.route(self.can_sign),
            None => Route::Checklist { why: Words::new("azworkspace-dc-why-no-provider") },
        }
    }

    /// The button that has the provider add the lines is offered: the template is known and the
    /// signing service answers. Otherwise the checklist is the page.
    pub(crate) fn connect_offered(&self) -> bool {
        self.route() == Route::Automatic
    }
}

/// What lies over the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Sheet {
    #[default]
    None,
    /// The name and the address of a server that is in the list.
    ChangeServer { id: String },
    /// The key of the server shown for the user to confirm (`changed`: another than before).
    HostKey { host: String, port: u16, key: HostKey, changed: bool },
    /// The pasted key (or the one the app makes).
    Key,
    /// The provider's page that adds the lines, in a web view.
    Connect { domain: String, url: String },
    /// A text to copy or save: the lines of the Advanced page.
    Text { title: &'static str, text: String, name: String },
    /// "Check now" on a phone: whom is asked, what each one said, what is not green yet.
    Check { domain: String },
    /// The question before something that cannot be taken back.
    Question(Box<crate::ws_actions::Act>),
    /// The question before a mailbox gets a new password.
    NewPassword(crate::ws_password::Ask),
    /// The new recovery code, shown once, and the field where it is typed again.
    Recovery,
    /// The question before this computer forgets the account.
    ForgetAccount,
    /// The keys that an earlier version kept without an account, and whose they are.
    OldKeys,
    /// The shared workspace: where it is, the code to join, a code that was made.
    Team(crate::ws_team::TeamSheet),
    /// A mailbox password shown once, with what ended when it replaced another one.
    Password { address: String, password: String, ended: Option<Box<azworkspace_core::server_orders::mail::EndedSignIns>> },
    /// A person or a group, or a form about one (the people sections).
    Groups(crate::ws_groups::GroupSheet),
    /// A runner, a secret name or an agent, or a question about one (the Runners section).
    Runners(crate::ws_runners::RunnerSheet),
    /// A page, a Pages VM, or a form or a question about one (the Pages section).
    Pages(crate::ws_pages::PageSheet),
    /// A sheet of the Sending tab of Mail.
    Mail(crate::ws_mail_work::MailSheet),
    /// What the (?) of a light says, or the end of a server that an earlier version ordered.
    Vm(crate::ws_vm_picker::VmSheet),
    /// The form of the copy to the drive, or the question before its inputs are forgotten.
    Drive(crate::ws_drive::DriveSheet),
    /// The upgrade of the mail server: the look, the list, what changes, the steps, the end.
    Upgrade(crate::ws_upgrade_sheets::UpSheet),
    /// The move of the DNS of a domain to Cloudflare: every page of it.
    Move(crate::ws_move_dns_sheets::MoveSheet),
    /// The confirmation of a purchase ("Get a domain").
    Buy(crate::ws_buy::BuySheet),
    /// A form or a question of the stores of secrets (the Stores tab of the Runners section).
    Secrets(crate::ws_secrets::SecretSheet),
    /// A sheet of the SSH keys (the removal of an old key).
    Ssh(crate::ws_sshkeys::SshSheet),
    /// The counted steps of the install of a program on a server.
    Programs(crate::ws_programs::ProgramSheet),
    /// A network, or a form or a question about one.
    Networks(crate::ws_networks::NetworkSheet),
    /// The form that adds a database, or the question before one is taken out of the list.
    Databases(crate::ws_databases::DatabaseSheet),
    /// A call to the machines that serve a page: deploy, roll out, roll back, preview, the links.
    Deploy(crate::ws_deploy::DeploySheet),
    /// The form of a new deploy key, or its secret half, once.
    SiteKeys(crate::ws_site_keys::KeySheet),
    /// The form of a new site, or the site that was made, with its password once.
    NewSite(crate::ws_newsite::NewSheet),
    /// The `.sdt` file that was opened, and where it goes.
    File(crate::ws_openfile::FileSheet),
    /// The question before servers go back, or before imported key files are deleted.
    Fleet(crate::ws_fleet::FleetSheet),
    /// A request to join the mesh of the runners, or the question before a machine leaves it.
    Mesh(crate::ws_mesh::MeshSheet),
    /// "Connect" of a page: the host name, the way the records are written, the servers, the progress.
    PageConnect(crate::ws_connect::ConnectSheet),
    /// One DNS record of a domain: add, edit, delete.
    Zone(crate::ws_zone::ZoneSheet),
    /// "What this page asks for": the request that is open.
    Requests(crate::ws_requests::RequestSheet),
    /// The form of an alert rule.
    Rule,
}

/// The test mail sent to a mailbox that was just made: whom it went to, and what it found once that
/// is known (`None` while it runs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MailTest {
    pub(crate) address: String,
    pub(crate) check: Option<azworkspace_core::checks::Check>,
}

/// What the last look at the install of one server found: the rows of the drift view.
#[derive(Clone, Debug)]
pub(crate) struct DriftLook {
    pub(crate) server: String,
    pub(crate) at: u64,
    pub(crate) rows: Vec<azworkspace_core::drift::Row>,
    /// Why the look could not be made.
    pub(crate) failed: Option<Words>,
}

/// What the last look at the versions on one server found: what the server said, or why it did not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VersionsLook {
    pub(crate) server: String,
    pub(crate) at: u64,
    pub(crate) facts: Result<ServerFacts, Words>,
}

/// What the app knows of the newest published version of the mail program: the last answer (kept
/// in a small file, so that "last checked 3 days ago" survives a restart) and how the last try went
/// in this run. Nothing of the user is in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Releases {
    pub(crate) cache: Option<ReleaseCache>,
    /// How the last try of this run went; `None`: no try yet.
    pub(crate) last: Option<RefreshState>,
    /// When the last question by itself was sent (seconds since 1970; 0: none in this run).
    pub(crate) asked_at: u64,
}

/// The file of the last answer about the newest version, in the workspace folder.
pub(crate) const RELEASES_FILE: &str = "releases.json";
/// Without a sign-in somebody acts all the same: a workspace that has no administrator is one that the sample account has just made.
pub(crate) fn sample_maker(workspace: &mut Workspace) {
    if !workspace.people.iter().any(|person| person.role >= azworkspace_core::admin_model::Role::Admin) && !workspace.names_an_account() {
        workspace.maker = Some(SAMPLE_ACCOUNT.to_string());
    }
}

/// The samples and the pictures show every area. A scene of a first start puts the question back.
pub(crate) fn sample_wants(workspace: &mut Workspace) {
    if workspace.wants.is_open() {
        workspace.wants = Wants::of(&[Want::Everything]);
    }
}

/// The account of the samples and the pictures, which have no sign-in. No key has this id.
pub(crate) const SAMPLE_ACCOUNT: &str = "sample";

/// The longest the file of the last answer is read, in bytes.
const RELEASES_FILE_MAX: u64 = 64 * 1024;

/// The last answer of an earlier run. A file that is missing, too big, not readable or pointing
/// anywhere but GitHub is no answer: it is left out and nothing is said.
pub(crate) fn load_releases(dir: &Path) -> Option<ReleaseCache> {
    let path = dir.join(RELEASES_FILE);
    if std::fs::metadata(&path).ok()?.len() > RELEASES_FILE_MAX {
        return None;
    }
    let cache: ReleaseCache = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let fine = cache.newest.as_ref().is_none_or(|n| n.notes_url.starts_with("https://github.com/") && n.notes_url.bytes().all(|b| b.is_ascii_graphic()));
    fine.then_some(cache)
}

/// What a worker is doing, for the line at the foot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Busy {
    pub(crate) words: Words,
}

/// One line of the Activity tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Activity {
    pub(crate) at: u64,
    pub(crate) words: Words,
}

/// The longest the activity list gets.
pub(crate) const ACTIVITY_MAX: usize = 200;

/// The state of the workspace window.
pub(crate) struct Ws {
    /// Where `workspace.json` is: the folder of the account that is chosen or signed in.
    pub(crate) dir: PathBuf,
    /// Where the list of the accounts is. The first account has this folder for its workspace too.
    pub(crate) home: PathBuf,
    /// Raised when the window opens the workspace of another account: what was found for the one before is not put into this one.
    pub(crate) turn: u64,
    /// What other programs want of this window, in the order in which they asked ([`crate::ws_waiting`]).
    pub(crate) waiting: Vec<crate::ws_waiting::Order>,
    pub(crate) workspace: Workspace,
    pub(crate) limits: Limits,
    pub(crate) services: Services,
    pub(crate) section: Section,
    /// The index of the open tab among the views of the section.
    pub(crate) tab: usize,
    /// The sidebar's state (a phone's drawer starts shut, a desktop's sidebar open).
    pub(crate) sidebar: azul::widgets::SidebarState,
    /// The form the sidebar's state was decided for.
    pub(crate) seen_phone: Option<bool>,
    /// The window is laid out as a phone's.
    pub(crate) phone: bool,
    /// The width of the window in px at the last layout (0: not laid out yet); the charts are drawn to fit it.
    pub(crate) width: f32,
    /// The form the window was asked to be (`AZWORKSPACE_FORM`: a scenario or a picture of a desktop
    /// window uses `phone`); else the window decides.
    pub(crate) form: azul::widgets::FormFactor,
    pub(crate) sheet: Sheet,
    pub(crate) drafts: Drafts,
    /// The key made or kept for the server being added (the path and the public half; never the key).
    pub(crate) pending_key: Option<KeyRef>,
    /// The field that has the keyboard (what a scenario types into).
    pub(crate) field: Field,
    /// The field of a secret whose text can be read now, after a press on "Show" beside it.
    pub(crate) readable: Field,
    pub(crate) domains: Vec<DomainView>,
    /// The domain the Domains page shows.
    pub(crate) domain_open: Option<String>,
    /// The server whose page is open.
    pub(crate) server_open: Option<String>,
    /// What the list of the servers shows, and the open tab of the page of a server.
    pub(crate) servers_ui: crate::ws_servers::ServersUi,
    pub(crate) activity: Vec<Activity>,
    /// The looks at the install, one per server.
    pub(crate) drift: Vec<DriftLook>,
    /// The test mail of the last mailbox that was made.
    pub(crate) mail_test: Option<MailTest>,
    /// The servers that were told to ask for their certificate in this run (the card says it takes a
    /// minute or two until the look finds the real one).
    pub(crate) cert_asked: Vec<String>,
    /// The looks at the versions, one per server.
    pub(crate) versions: Vec<VersionsLook>,
    /// The newest published version of the mail program.
    pub(crate) releases: Releases,
    /// When the versions were looked at last in this run (0: not yet), for the page that looks again by itself.
    pub(crate) versions_at: u64,
    /// The mail copy to the storage: the last looks at the server and the settings of the user.
    pub(crate) sync: crate::ws_sync::SyncState,
    /// What the drive says to the AzMail of the team.
    pub(crate) team_mail: crate::ws_team_mail::TeamMail,
    /// The Sending tab of Mail: port 25 and what comes with it.
    pub(crate) mail_ui: crate::ws_mail_work::MailUi,
    pub(crate) busy: Option<Busy>,
    /// How many jobs the window waits for. Only `ws_claims` writes it.
    pub(crate) running: usize,
    /// One claim for each of them that is on its thread.
    pub(crate) claims: crate::ws_claims::Claims,
    /// What a sign-out ended before it was done, until somebody signs in.
    pub(crate) left_off: Vec<crate::ws_sign_out::Left>,
    /// The account that was signed in when the last job started.
    pub(crate) acted: Option<String>,
    /// The account whose work an answer is, while it is put in behind the login page ([`Ws::as_who_acted`]).
    pub(crate) answers_for: Option<String>,
    /// One of them changes something: a window that closes now would stop it in the middle.
    pub(crate) holds: bool,
    /// The last thing to tell the user, in words.
    pub(crate) notice: Option<Words>,
    /// What the clipboard answered to the last copy; `None`: nothing yet. The sheet with the lines of a domain says it.
    pub(crate) copy_answer: Option<azul::dom::CopyAnswer>,
    /// How many apps have an update waiting (the manager's table). `None`: not every app was looked at yet.
    pub(crate) updates_ready: Option<usize>,
    /// The onboarding is on its pages (before the frame).
    pub(crate) onboarding_open: bool,
    /// Whether that key is being made now.
    pub(crate) key_work: crate::ws_servers::KeyWork,
    /// "Advanced" of that key.
    pub(crate) key_more: crate::ws_servers::KeyMore,
    /// The parts of the pages that are open ("Show details").
    pub(crate) unfolded: std::collections::BTreeSet<crate::ws_look::Part>,
    /// Which areas the sidebar lists.
    pub(crate) listed: crate::ws_shown::Listed,
    /// What is ticked in the question of a new account, until "Next" is pressed.
    pub(crate) wanting: Wants,
    /// The flows that were begun, and the one in the content area.
    pub(crate) flows: crate::ws_flow::Flows,
    /// The way to something that a half done thing needs.
    pub(crate) errand: Option<crate::ws_half::Errand>,
    /// "Add person" and "Join team", as long as each is begun.
    pub(crate) invite: crate::ws_invite::InviteUi,
    pub(crate) join: crate::ws_invite::JoinUi,
    /// Whether the system has a share sheet for this window.
    pub(crate) can_share: bool,
    pub(crate) onboard: crate::ws_onboard::Transient,
    /// What the people sections have open and what their forms hold.
    pub(crate) groups_ui: crate::ws_groups::GroupsUi,
    /// What the Runners section has open.
    pub(crate) runners_ui: crate::ws_runners::RunnersUi,
    /// What the Pages section has open and what its form holds.
    pub(crate) pages_ui: crate::ws_pages::PagesUi,
    /// What "Add server" holds: the step, the key made for the server, the servers that an earlier version ordered.
    pub(crate) vm: crate::ws_vm_picker::VmUi,
    /// What the copy to the drive knows beyond the workspace file.
    pub(crate) drive_ui: crate::ws_drive::DriveUi,
    /// What the upgrade of the mail server holds: the look, the steps, the way it ended.
    pub(crate) upgrade: crate::ws_upgrade::UpUi,
    /// The move of the DNS of one domain to Cloudflare.
    pub(crate) mover: crate::ws_move_dns::MoveUi,
    /// What "Get a domain" holds: the seller, the key, the price, the purchase, the journals, the expiry.
    pub(crate) buy: crate::ws_buy::BuyUi,
    /// What the Stores tab holds: the stores and secrets that were read, the value on the screen.
    pub(crate) secrets_ui: crate::ws_secrets::SecretsUi,
    /// What the Runs tab holds: the runs that were read, and the one that is open.
    pub(crate) runs_ui: crate::ws_runs::RunsUi,
    /// The repository or the workflow that is open on the CI jobs tab.
    pub(crate) ci_ui: crate::ws_ci::CiUi,
    pub(crate) ci_server: crate::ws_ci_server::CiServerUi,
    /// The saved workspace could not be read: nothing was deleted, and nothing is saved over it.
    pub(crate) unreadable: Option<Words>,
    /// A save runs on a worker, and the workspace changed since it started.
    pub(crate) saving: bool,
    /// Whether the computer slept since the last step of the timer, and since when the program runs.
    pub(crate) watch: crate::ws_suspend::Watch,
    pub(crate) started: std::time::Instant,
    pub(crate) save_again: bool,
    /// The history of the numbers, the alerts, and the work that keeps them.
    pub(crate) monitor: crate::ws_monitor::MonitorState,
    /// The install of a program on a server that runs or ran last.
    pub(crate) programs_ui: crate::ws_programs::ProgramsUi,
    /// The network the Networks tab shows.
    pub(crate) networks_ui: crate::ws_networks::NetworksUi,
    /// What the databases screen holds: the form of the one being added.
    pub(crate) databases_ui: crate::ws_databases::DatabasesUi,
    /// The site that is watched, and the advanced part of the databases.
    pub(crate) site_ui: crate::ws_site::SiteUi,
    /// The server makes a mailbox or a password now. Its answer is shown once, so there is one at a time.
    pub(crate) password_runs: bool,
    /// What the places say about who gets in, and the forms about it.
    pub(crate) access_ui: crate::ws_access::AccessUi,
    /// What the jobs of the runners cost.
    pub(crate) times_ui: crate::ws_times::TimesUi,
    /// The path field that waits for the dialog of the system.
    pub(crate) browsing: Option<Field>,
    /// What the window holds of the calls to the machines that serve the pages.
    pub(crate) deploy_ui: crate::ws_deploy::DeployUi,
    /// The machines of the mesh and the requests to join.
    pub(crate) mesh_ui: crate::ws_mesh::MeshUi,
    /// The versions of the servers and the update that runs.
    pub(crate) fleet_ui: crate::ws_fleet::FleetUi,
    /// The `.sdt` file that is open, and how the files of the pages stand on the disk.
    pub(crate) file_ui: crate::ws_openfile::FileUi,
    /// "New site": the form, the steps, the site that was made.
    pub(crate) newsite_ui: crate::ws_newsite::NewUi,
    /// The SSH keys: the company of the steps, the audit, the keys being moved.
    pub(crate) ssh_ui: crate::ws_sshkeys::SshUi,
    /// "Connect" of a page while its sheets are open (the token in memory only).
    pub(crate) connect_ui: crate::ws_connect::ConnectUi,
    /// "Advanced" of the domain that is open: the token and the records of its zone.
    pub(crate) zone_ui: crate::ws_zone::ZoneUi,
    /// Moves when a token in the keychain is saved or removed.
    pub(crate) saved_tokens: crate::ws_cloudflare::SavedTokens,
    /// The requests of the people who send a page.
    pub(crate) requests_ui: crate::ws_requests::RequestsUi,
    /// The notifications of the system that an answer asked for; the window posts them and empties the list.
    pub(crate) outbox: Vec<crate::ws_notify::Outgoing>,
    /// The login screen: before the workspace in a real run, signed in from the start in a sample run.
    pub(crate) login: crate::ws_login::LoginUi,
    /// What is known of the workspace when several people have it.
    pub(crate) team: crate::ws_team::TeamUi,
    /// The recovery code: whether there is one, and the one that is shown.
    pub(crate) recovery: crate::ws_recovery::RecoveryUi,
    pub(crate) accounts_ui: crate::ws_accounts::AccountsUi,
    /// The keys that an earlier version kept without an account, found at the sign-in.
    pub(crate) old_keys: crate::ws_old_keys::Found,
    /// Whether the person has shown himself for what touches a secret.
    pub(crate) proof: crate::ws_proof::Proof,
    /// The last thing to tell, kept while the window is locked: it is said to whoever signs in again ([`crate::ws_lock`]).
    pub(crate) aside: Option<Words>,
    /// The services of the session whose person left while his work ran: what follows from that work has them. `None`: no work goes on
    /// behind the page that signs in.
    pub(crate) at_work: Option<Box<Services>>,
    /// The language of the system (a BCP 47 tag; empty: not known): its own dialogs are in it, whatever language the window has.
    pub(crate) system_language: String,
    /// The picture of the art panel of the login screen, decoded the first time the screen is laid out.
    pub(crate) login_art: Option<azul::image::ImageRef>,
    /// The picture was decoded once (or could not be): it is not tried again.
    pub(crate) login_art_tried: bool,
    /// The commands a phone's sheet shows ([`crate::ws_commands`]).
    pub(crate) opened: Option<azul_appkit::commands::Opened<crate::ws_actions::Act>>,
}

impl Ws {
    /// Closes the open sheet. A sheet that holds typed keys forgets them.
    pub(crate) fn close_sheet(&mut self) {
        self.readable = Field::None;
        self.opened = None;
        match std::mem::take(&mut self.sheet) {
            Sheet::Password { mut password, .. } => secrets_flow::wipe(&mut password),
            Sheet::Mail(sheet) => crate::ws_mail_work::closed(self, &sheet),
            Sheet::Secrets(_) => crate::ws_secrets::closed(self),
            Sheet::Programs(_) => crate::ws_host_programs::closed(self),
            Sheet::Deploy(_) => crate::ws_host_deploy::closed(self),
            Sheet::SiteKeys(_) => self.site_ui.keys.closed(),
            Sheet::NewSite(_) => self.newsite_ui.closed(),
            Sheet::PageConnect(_) => crate::ws_host_connect::closed(self),
            Sheet::Databases(_) => crate::ws_host_databases::closed(self),
            Sheet::Requests(_) => crate::ws_host_requests::closed(self),
            Sheet::Recovery => crate::ws_recovery::closed(self),
            Sheet::ForgetAccount => crate::ws_accounts::closed(self),
            Sheet::Team(_) => crate::ws_team::closed(self),
            Sheet::Rule => self.monitor.alerts.editor = None,
            // a private key, or its password, does not wait behind a closed sheet
            Sheet::Key | Sheet::Ssh(_) => {
                secrets_flow::wipe(&mut self.drafts.key_text);
                secrets_flow::wipe(&mut self.ssh_ui.drafts.password);
                self.ssh_ui.drafts = crate::ws_key_work::SshDrafts::default();
            }
            // the form of a new server does not start with what was typed for another one
            Sheet::ChangeServer { .. } => {
                for draft in [&mut self.drafts.server_name, &mut self.drafts.server_host, &mut self.drafts.server_port, &mut self.drafts.server_user] {
                    draft.clear();
                }
            }
            _ => {}
        }
    }

    /// What is typed about the server of the first setup goes into the workspace with every save: closing the app loses no answer, and no
    /// second key is made for a server that has the first one already.
    fn keep_typed_server(&mut self) {
        let typed = TypedServer::of(&self.drafts.server_name, &self.drafts.server_host, &self.drafts.server_port, &self.drafts.server_user, self.pending_key.clone());
        let setup = &mut self.workspace.onboarding;
        if setup.resume_page().is_none() || setup.server.is_some() {
            setup.typed = TypedServer::default();
        } else if !typed.is_empty() {
            // the fields are empty after a sign-out: then what was kept stays
            setup.typed = typed;
        }
    }

    /// Back in the first setup: the fields have what was typed before the app was closed or somebody signed out.
    pub(crate) fn bring_typed_server(&mut self) {
        let here = !self.drafts.server_name.is_empty() || !self.drafts.server_host.is_empty() || self.pending_key.is_some();
        if here || self.workspace.onboarding.typed.is_empty() {
            return;
        }
        let typed = self.workspace.onboarding.typed.clone();
        (self.drafts.server_name, self.drafts.server_host, self.drafts.server_port, self.drafts.server_user) = (typed.name, typed.host, typed.port, typed.user);
        self.pending_key = typed.key;
    }

    /// The save to start now: one at a time, always of the newest state. `None` while one runs (the next one starts with its
    /// answer), and when the file is not this program's to write (a newer version made it).
    pub(crate) fn take_save(&mut self) -> Option<WsJob> {
        if self.unreadable.is_some() {
            return None;
        }
        if self.saving {
            self.save_again = true;
            return None;
        }
        self.saving = true;
        self.save_again = false;
        crate::ws_half::settle(self);
        self.keep_typed_server();
        let team = match (&self.team.file, self.team.on_disk) {
            (Some(file), _) => TeamSave::Write(Box::new(file.clone())),
            (None, OnDisk::GivenUp) => TeamSave::Forget,
            (None, OnDisk::AsItIs) => TeamSave::Leave,
        };
        Some(WsJob::Save { dir: self.dir.clone(), workspace: Box::new(self.workspace.clone()), team })
    }

    /// Work whose next step does not come, because somebody signed out: nothing waits for it any more. The servers of an earlier version
    /// are read anew with the next sign-in.
    pub(crate) fn let_go(&mut self) {
        self.fleet_ui.no_more();
        self.vm.loaded = false;
        self.buy.loaded = false;
    }

    /// The person signed out, or his account goes: the keyring is closed for everything that still runs, and what was typed or shown is gone.
    /// When the window locks by itself, more of it stays ([`crate::ws_lock`]).
    pub(crate) fn lock(&mut self) {
        if self.connect_ui.is_going() {
            self.leave(crate::ws_sign_out::Left::Page);
        }
        if self.fleet_ui.has_more() {
            self.leave(crate::ws_sign_out::Left::Update);
        }
        self.close_password();
        self.proof.forget();
        self.close_sheet();
        self.drafts = Drafts::default();
        self.field = Field::None;
        self.pending_key = None;
        self.key_work = crate::ws_servers::KeyWork::Idle;
        self.aside = None;
        crate::ws_accounts::closed(self);
        self.connect_ui.forget();
        self.zone_ui.forget();
        // the pasted key went with the drafts, and whoever comes back may have another one in the keychain
        crate::ws_cloudflare::saved_tokens_changed(self);
        self.databases_ui.clear_secret();
        self.newsite_ui.closed();
        self.deploy_ui.forget_links();
        self.site_ui.keys.closed();
        self.site_ui.out.forget();
        self.buy.session = None;
        self.ssh_ui.signed_out();
        crate::ws_secrets::signed_out(self);
        // a check that goes on is stopped, and the tab starts over at the next sign-in
        self.ci_ui = crate::ws_ci::CiUi::default();
        self.ci_server = crate::ws_ci_server::CiServerUi::default();
        crate::ws_team::locked(self);
        self.let_go();
        self.work_ends();
        self.close_keyring();
    }

    /// The keyring is closed, and what was read of it is forgotten, also what a question that is still open brings later. The next press
    /// opens it again, and the system decides anew whether it asks.
    pub(crate) fn close_keyring(&mut self) {
        let gate = self.services.gate.clone();
        gate.close();
        self.services.proven.set(None);
        self.renew_services();
    }

    /// The services of the session that runs now: those of the one before have keyrings that are shut, or at work for him who left.
    pub(crate) fn renew_services(&mut self) {
        if self.services.is_real() {
            self.services = self.services.at(&self.dir, &self.login.owner());
        }
    }

    /// The account that signed in has its own keys from now on. The keyrings of a window that knew no account yet hand out none.
    pub(crate) fn has_its_own_keys(&mut self) {
        if self.services.owner != self.login.owner() {
            self.renew_services();
        }
    }

    /// The window goes to the workspace of the account that `login` has chosen. What belongs to the window stays; everything of the
    /// workspace before is gone.
    pub(crate) fn go_to(&mut self, login: crate::ws_login::LoginUi) {
        self.work_ends();
        let mut next = Ws::in_folder(self.home.clone(), login, self.services.clone());
        next.turn = self.turn.wrapping_add(1);
        (next.phone, next.seen_phone, next.width, next.form) = (self.phone, self.seen_phone, self.width, self.form);
        next.system_language = std::mem::take(&mut self.system_language);
        (next.login_art, next.login_art_tried) = (self.login_art.take(), self.login_art_tried);
        (next.watch, next.started, next.updates_ready) = (std::mem::take(&mut self.watch), self.started, self.updates_ready);
        // what still runs of the workspace before ends by itself; a window that closes now waits for it
        next.takes_over(self);
        next.waiting = std::mem::take(&mut self.waiting);
        *self = next;
    }

    /// A window on the workspaces in `home`, read now (at the start, before a window exists): on the one of the account that was used last.
    pub(crate) fn open(home: PathBuf, services: Services) -> Ws {
        if services.is_real() {
            azworkspace_core::account_remove::go_on(&home);
            let login = crate::ws_login::LoginUi::at_start(&home, azul_appkit::form::touch_platform());
            Ws::in_folder(home, login, services)
        } else {
            Ws::read(home.clone(), home, services)
        }
    }

    /// The same on the workspace of the account that `login` has chosen. A real run starts on the login screen. It reads the files of the
    /// account and asks the keyring nothing: the keyring is reached after a press of the screen.
    fn in_folder(home: PathBuf, login: crate::ws_login::LoginUi, services: Services) -> Ws {
        let dir = login.dir_in(&home);
        let services = services.at(&dir, &login.owner());
        let mut ws = Ws::read(home, dir, services);
        ws.login = login;
        ws.look_recovery();
        ws
    }

    fn read(home: PathBuf, dir: PathBuf, mut services: Services) -> Ws {
        let limits = Limits::default();
        let (workspace, notice, mut unreadable) = match admin_model::load(&dir, &limits) {
            Ok(loaded) => (loaded.workspace, loaded.notice, None),
            Err(words) => (Workspace::default(), None, Some(words)),
        };
        // Without the file of a shared workspace this computer alone would decide about it: nothing is changed then.
        let team = azworkspace_core::team_file::load(&dir).unwrap_or_else(|words| {
            unreadable.get_or_insert(words);
            None
        });
        let releases = Releases { cache: load_releases(&dir), last: None, asked_at: 0 };
        let real = services.sample_dns.is_none();
        if real {
            let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(i64::MAX);
            services.approved = Arc::new(Approved::default().with_list(crate::ws_mail_release::load(&dir, now)));
        }
        let mut ws = Ws::on(dir, workspace, limits, services, unreadable);
        ws.team.file = team;
        crate::ws_team::restore(&mut ws);
        ws.releases = releases;
        // the history is kept in the folder of the workspace, but only by a run that looks at the real world
        if real && ws.unreadable.is_none() {
            ws.monitor.keep_in(&ws.dir, &ws.workspace.monitor);
        }
        ws.sync = crate::ws_sync::SyncState::open(&ws.dir);
        ws.mail_ui = crate::ws_mail_work::MailUi::open(&ws.dir);
        // a relay of a version that did not plan the line
        crate::ws_mail_relay::plan_all_spf(&mut ws);
        ws.notice = notice;
        ws.home = home;
        if real {
            crate::ws_host_deploy::read_folders(&mut ws);
        }
        ws
    }

    /// A window on `workspace`: always opens on the Overview inside the main frame; unfinished
    /// onboarding is started or continued from the Overview's setup card rather than auto-launching.
    ///
    /// It has no sign-in: the samples, the pictures and the tests. One without an administrator is one that was just made. A run for users is
    /// made by [`Ws::open`], which asks for the sign-in.
    pub(crate) fn with(dir: PathBuf, mut workspace: Workspace, limits: Limits, services: Services, unreadable: Option<Words>) -> Ws {
        sample_maker(&mut workspace);
        sample_wants(&mut workspace);
        Ws::on(dir, workspace, limits, services, unreadable)
    }

    fn on(dir: PathBuf, workspace: Workspace, limits: Limits, services: Services, unreadable: Option<Words>) -> Ws {
        let domains = workspace.domains.iter().map(|d| DomainView::new(&d.name)).collect();
        let monitor = crate::ws_monitor::MonitorState::new(&workspace.monitor, services.sample_dns.is_none(), services.http.clone());
        Ws {
            home: dir.clone(),
            turn: 0,
            dir,
            waiting: Vec::new(),
            onboarding_open: false,
            key_work: crate::ws_servers::KeyWork::default(),
            key_more: crate::ws_servers::KeyMore::default(),
            unfolded: std::collections::BTreeSet::new(),
            listed: crate::ws_shown::Listed::default(),
            wanting: Wants::default(),
            flows: crate::ws_flow::Flows::default(),
            errand: None,
            invite: crate::ws_invite::InviteUi::default(),
            join: crate::ws_invite::JoinUi::default(),
            can_share: false,
            workspace,
            limits,
            services,
            section: Section::Overview,
            tab: 0,
            sidebar: azul_appkit::shell::initial_sidebar(false),
            seen_phone: None,
            phone: false,
            width: 0.0,
            form: azul::widgets::FormFactor::Auto,
            sheet: Sheet::None,
            drafts: Drafts::default(),
            pending_key: None,
            field: Field::None,
            readable: Field::None,
            domains,
            domain_open: None,
            server_open: None,
            servers_ui: crate::ws_servers::ServersUi::default(),
            activity: Vec::new(),
            drift: Vec::new(),
            mail_test: None,
            cert_asked: Vec::new(),
            versions: Vec::new(),
            releases: Releases::default(),
            versions_at: 0,
            sync: crate::ws_sync::SyncState::default(),
            team_mail: crate::ws_team_mail::TeamMail::default(),
            mail_ui: crate::ws_mail_work::MailUi::default(),
            busy: None,
            running: 0,
            claims: crate::ws_claims::Claims::default(),
            left_off: Vec::new(),
            acted: None,
            answers_for: None,
            holds: false,
            notice: None,
            copy_answer: None,
            updates_ready: None,
            onboard: crate::ws_onboard::Transient::default(),
            groups_ui: crate::ws_groups::GroupsUi::default(),
            runners_ui: crate::ws_runners::RunnersUi::default(),
            pages_ui: crate::ws_pages::PagesUi::default(),
            vm: crate::ws_vm_picker::VmUi::default(),
            drive_ui: crate::ws_drive::DriveUi::default(),
            upgrade: crate::ws_upgrade::UpUi::default(),
            mover: crate::ws_move_dns::MoveUi::default(),
            buy: crate::ws_buy::BuyUi::default(),
            secrets_ui: crate::ws_secrets::SecretsUi::default(),
            runs_ui: crate::ws_runs::RunsUi::default(),
            ci_ui: crate::ws_ci::CiUi::default(),
            ci_server: crate::ws_ci_server::CiServerUi::default(),
            unreadable,
            saving: false,
            watch: crate::ws_suspend::Watch::default(),
            started: std::time::Instant::now(),
            save_again: false,
            monitor,
            programs_ui: crate::ws_programs::ProgramsUi::default(),
            networks_ui: crate::ws_networks::NetworksUi::default(),
            databases_ui: crate::ws_databases::DatabasesUi::default(),
            site_ui: crate::ws_site::SiteUi::default(),
            password_runs: false,
            access_ui: crate::ws_access::AccessUi::default(),
            times_ui: crate::ws_times::TimesUi::default(),
            browsing: None,
            deploy_ui: crate::ws_deploy::DeployUi::default(),
            mesh_ui: crate::ws_mesh::MeshUi::default(),
            fleet_ui: crate::ws_fleet::FleetUi::default(),
            file_ui: crate::ws_openfile::FileUi::default(),
            newsite_ui: crate::ws_newsite::NewUi::default(),
            ssh_ui: crate::ws_sshkeys::SshUi::default(),
            connect_ui: crate::ws_connect::ConnectUi::default(),
            zone_ui: crate::ws_zone::ZoneUi::default(),
            saved_tokens: crate::ws_cloudflare::SavedTokens::default(),
            requests_ui: crate::ws_requests::RequestsUi::default(),
            outbox: Vec::new(),
            login: crate::ws_login::LoginUi::default(),
            system_language: String::new(),
            login_art: None,
            login_art_tried: false,
            opened: None,
            aside: None,
            at_work: None,
            recovery: crate::ws_recovery::RecoveryUi::default(),
            old_keys: crate::ws_old_keys::Found::default(),
            accounts_ui: crate::ws_accounts::AccountsUi::default(),
            proof: crate::ws_proof::Proof::default(),
            team: crate::ws_team::TeamUi::default(),
        }
    }

    /// What the engine says this window is, asked once per layout. A window that turns into a
    /// phone's starts as a phone does, with the drawer shut; one that is widened is a desktop's
    /// again, with its sidebar open.
    pub(crate) fn set_phone(&mut self, phone: bool) {
        self.phone = phone;
        azul_appkit::shell::follow_form_factor(&mut self.seen_phone, &mut self.sidebar, phone);
    }

    /// The open view.
    pub(crate) fn view(&self) -> View {
        let views = self.views();
        views[self.tab.min(views.len() - 1)]
    }

    /// One step back on a phone: the open server or the open workflow closes, the way to a missing thing ends where it began, then the overview
    /// shows. False on the overview: the phone leaves the app. An open drawer closes itself (`AppFrame`).
    pub(crate) fn step_back(&mut self) -> bool {
        if self.phone && self.sidebar == azul::widgets::SidebarState::Expanded {
            return false;
        }
        if self.view() == View::Servers && self.server_open.take().is_some() {
            return true;
        }
        if self.errand.is_some() {
            crate::ws_half::back(self);
            return true;
        }
        if self.phone && self.view() == View::CiJobs && self.ci_ui.flow.take().is_some() {
            return true;
        }
        if self.view() == View::Keys {
            crate::ws_sshkeys::step_back(self);
            return true;
        }
        if self.view().is_of_a_website() {
            self.open_view(Section::Pages, View::Pages);
            return true;
        }
        if self.view() == View::Names {
            crate::ws_cloudflare::open(self, None);
            self.open_view(Section::Domains, View::Domains);
            return true;
        }
        let elsewhere = self.section != Section::Overview;
        if elsewhere {
            self.open_section(Section::Overview);
        }
        elsewhere
    }

    /// Goes to `section`, on its first tab.
    pub(crate) fn open_section(&mut self, section: Section) {
        self.section = section;
        self.tab = 0;
        self.monitor.export = None;
        // what was typed or shown of a secret goes with its sheet
        self.close_sheet();
        // a preview link is held until its sheet is gone, by whatever way
        crate::ws_host_deploy::closed(self);
        crate::ws_host_connect::closed(self);
        self.newsite_ui.closed();
        // the token and the records of a domain are in memory only while its page is open
        self.zone_ui.forget();
        self.onboarding_open = false;
        // a flow stays begun, and the Overview goes on with it
        self.flows.hide();
        // the next person is somebody else again until it is said
        self.drafts.whose = None;
        // whoever goes somewhere else is no longer on the way for something
        self.errand = None;
    }

    /// Goes to the page of the server `id`, at `tab`. One that is gone leaves the list.
    pub(crate) fn show_server(&mut self, id: &str, tab: crate::ws_servers::ServerTab) {
        if (self.section, self.view()) != (Section::Servers, View::Servers) {
            self.open_section(Section::Servers);
        }
        self.server_open = self.workspace.server(id).map(|server| server.id.clone());
        self.show_server_tab(tab);
    }

    /// Opens a tab of the page of the open server. The programs are looked at when their tab opens.
    pub(crate) fn show_server_tab(&mut self, tab: crate::ws_servers::ServerTab) {
        self.servers_ui.tab = tab;
        if tab == crate::ws_servers::ServerTab::Programs {
            self.versions_at = 0;
        }
    }

    /// Whether the programs of a server show: their tab on its page.
    pub(crate) fn shows_programs(&self) -> bool {
        self.view() == View::Servers && self.server_open.is_some() && self.servers_ui.tab == crate::ws_servers::ServerTab::Programs
    }

    /// Opens `section` at `view`; at its first one while it does not have that one.
    pub(crate) fn open_view(&mut self, section: Section, view: View) {
        self.open_section(section);
        self.tab = self.views().iter().position(|one| *one == view).unwrap_or(0);
    }

    /// Whether a look of the timer that needs the SSH key of a server has to wait: the key is in the key
    /// store, and nobody has signed in yet.
    pub(crate) fn servers_wait_for_keys(&self) -> bool {
        !self.services.keys_ready() && self.workspace.servers.iter().any(|s| s.key.as_ref().and_then(KeyRef::store_name).is_some())
    }

    /// The workspace's own `known_hosts`: the keys the user confirmed.
    pub(crate) fn known_hosts(&self) -> PathBuf {
        self.dir.join("known_hosts")
    }

    /// The services a job takes to reach `server`: the ones of the window, and for a server whose
    /// key is in the key store the SSH that reads the key from there.
    pub(crate) fn services_for(&self, server: &str) -> Services {
        self.services.for_key(self.workspace.server(server).and_then(|s| s.key.as_ref()))
    }

    /// The lines to look at now, the worst first: what is wrong by the rules and what the looks found, each thing once.
    pub(crate) fn lines(&self) -> Vec<Line> {
        let mut lines = crate::ws_monitor::with_alerts(self, self.found_lines());
        lines.sort_by_key(|line| std::cmp::Reverse(line.rank()));
        lines
    }

    /// The lines of the looks alone, also what an alert says too or what is silenced.
    pub(crate) fn found_lines(&self) -> Vec<Line> {
        let mut lines = ws_lines::lines(&self.workspace, self.updates_ready.unwrap_or(0));
        lines.extend(self.recovery_line());
        lines.extend(crate::ws_versions::lines(self));
        lines.extend(crate::ws_sync::lines(self));
        lines.extend(crate::ws_host_pages::lines(self));
        lines.extend(crate::ws_mail_work::lines(self));
        lines.extend(crate::ws_vm_picker::lines(self));
        lines.extend(crate::ws_buy::lines(self));
        lines.extend(crate::ws_host_deploy::lines(self));
        lines.extend(crate::ws_host_mesh::lines(self));
        lines.extend(crate::ws_host_fleet::lines(self));
        lines.extend(crate::ws_access::lines(self));
        lines.extend(crate::ws_project_end::lines(self));
        lines.extend(crate::ws_recovery::lines(self));
        lines.extend(crate::ws_old_keys::lines(self));
        lines.extend(crate::ws_new_key::lines(self));
        lines
    }

    /// The view of `domain` (made when it is not there yet).
    pub(crate) fn domain_view(&mut self, name: &str) -> &mut DomainView {
        if let Some(i) = self.domains.iter().position(|d| d.name == name) {
            return &mut self.domains[i];
        }
        self.domains.push(DomainView::new(name));
        let last = self.domains.len() - 1;
        &mut self.domains[last]
    }

    /// The view of `domain`, if there is one.
    pub(crate) fn domain_view_of(&self, name: &str) -> Option<&DomainView> {
        self.domains.iter().find(|d| d.name == name)
    }

    /// Adds a line to the Activity tab (the newest first, the list is capped).
    pub(crate) fn log(&mut self, at: u64, words: Words) {
        self.activity.insert(0, Activity { at, words });
        self.activity.truncate(ACTIVITY_MAX);
    }
}

#[cfg(test)]
#[path = "ws_test.rs"]
mod ws_test;
