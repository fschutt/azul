//! "Connect" of a page: a host name is pointed at the servers that serve the page, and the page gets its certificate.
//!
//! Four sheets, one after the other: the host name and its DNS provider (found from the NS records), the way the records
//! are written (a Cloudflare token for the zone, the saved key of another provider, or by hand), the servers (an azproxy
//! network or one Pages server, with the folder, file or link the site comes from), and the progress: Token, Records,
//! Resolves, Registered, Certificate, one row each. A red row shows its fix and "Try again", which runs again from that row.
//!
//! The steps are the core crate's (`connect`). Each runs as one job on a worker; its answer starts the next. "Resolves" asks
//! DNS again every `RESOLVE_EVERY_SECONDS` through the timer of the window ([`due`]), up to `RESOLVE_WAIT_SECONDS`.
//! Nothing here sleeps.
//!
//! Before the first step the servers say which azproxy they run ([`too_old`]): one that is too old would take the site and
//! order no certificate, so the sheet says "Update the servers first" and leads to the updates, and nothing is started.
//!
//! On this computer the token is in memory only: in the field, in the state of the open sheet and in the jobs, never in a file,
//! an argument or a log. The DNS proof puts it on the servers, which keep it to renew the certificate: the flow stops and asks before
//! that ([`ConnectAct::SendToken`]), and "Stop renewal" of the page card takes it away again. A typed token is
//! kept in the keychain under the entry of its zone (`connect::zone_token_entry`) once the records were written with it; with no
//! typed token, the Token step reads that entry. Both happen in a job that the person's press started, never at the start of the
//! app. Closing the sheet forgets the token and stops the flow; what the servers showed for a page is kept for its card.

use std::{collections::BTreeMap, fmt, net::IpAddr, sync::Arc};

use azul_storage::{keyring::KeyringStore, transport::Transport};
use azworkspace_core::{
    admin_model::{Id, Workspace},
    cloudflare::{Cloudflare, Endpoints},
    connect::{
        certify, clean_host, dc_apply_link, find_provider, manual_rows, provider_records, provider_token, register, resolves, too_old, zone_token_entry, CertKind, ConnectBackend, ConnectFix, Connector, Found,
        Plan, Points, RecordsDone, Registration, Resolved, Serve, Step, Stop, Way, Yes, ZoneFound,
    },
    dns::DnsLookup,
    domain_connect::{discover_pages, page_variables, Discovery, PagesDiscovery as DcDiscovery, TemplateState, UrlSigner},
    fleet::{FleetBackend, Node},
    installs::Program,
    limits::Limits,
    networks::NetworkKind,
    pages::{PageMode, PagesCtx},
    providers::{self, ProviderId, SavedKey, Site},
    secret_stores::Zeroizing,
    stalwart_plan::Secret,
    stalwart_ssh::Reach,
    timing::SystemPace,
    words::Words,
};

use crate::screen::{self, Facts};

/// The longest token that is taken (a Cloudflare token is 40 characters).
pub(crate) const MAX_TOKEN_CHARS: usize = 256;

/// The longest source (a folder, a file or a link).
pub(crate) const MAX_SOURCE_CHARS: usize = 2048;

/// The longest pasted key of a provider (all its parts, with the spaces between them).
pub(crate) const MAX_PROVIDER_KEY_CHARS: usize = 4 * (providers::MAX_KEY_CHARS + 1);

/// The longest pasted owner key (a key file is a few hundred characters).
pub(crate) const MAX_OWNER_KEY_CHARS: usize = 4096;

/// The most rows of the records to type by hand that are shown.
pub(crate) const MAX_MANUAL_ROWS: usize = 32;

/// The sheets of "Connect", in their order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConnectSheet {
    /// The host name and its DNS provider.
    Domain { page: Id },
    /// The way the records are written.
    Credentials { page: Id },
    /// The servers and the source of the site.
    Target { page: Id },
    /// The five rows.
    Progress { page: Id },
}

/// The texts that are typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConnectField {
    Host,
    /// The Cloudflare token: in memory only.
    Token,
    /// The folder, the `.sdt` file or the public link of the site.
    Source,
    /// The pasted key of the provider: in memory until Save keeps it in the keychain.
    ProviderKey,
    /// The pasted owner key of azproxy: in memory until "Import key" keeps it in the keychain.
    OwnerKey,
}

/// What the fields hold. The token is wiped when it is replaced or dropped and has no `Debug` output.
#[derive(Clone)]
pub(crate) struct ConnectDrafts {
    pub(crate) host: String,
    pub(crate) token: Zeroizing<String>,
    pub(crate) source: String,
    pub(crate) provider_key: Zeroizing<String>,
    pub(crate) owner_key: Zeroizing<String>,
}

impl Default for ConnectDrafts {
    fn default() -> ConnectDrafts {
        ConnectDrafts { host: String::new(), token: Zeroizing::new(String::new()), source: String::new(), provider_key: Zeroizing::new(String::new()), owner_key: Zeroizing::new(String::new()) }
    }
}

impl fmt::Debug for ConnectDrafts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectDrafts").field("host", &self.host).field("token", &if self.token.is_empty() { "" } else { "***" }).field("source", &self.source)
            .field("provider_key", &if self.provider_key.is_empty() { "" } else { "***" })
            .field("owner_key", &if self.owner_key.is_empty() { "" } else { "***" })
            .finish()
    }
}

impl ConnectDrafts {
    #[cfg(test)]
    pub(crate) fn get(&self, field: ConnectField) -> &str {
        match field {
            ConnectField::Host => &self.host,
            ConnectField::Token => self.token.as_str(),
            ConnectField::Source => &self.source,
            ConnectField::ProviderKey => self.provider_key.as_str(),
            ConnectField::OwnerKey => self.owner_key.as_str(),
        }
    }

    /// Keeps `text`, cut at the length the field takes.
    pub(crate) fn set(&mut self, field: ConnectField, text: &str) {
        match field {
            ConnectField::Host => self.host = text.chars().take(253).collect(),
            ConnectField::Token => self.token = Zeroizing::new(text.chars().take(MAX_TOKEN_CHARS + 1).collect()),
            ConnectField::Source => self.source = text.chars().take(MAX_SOURCE_CHARS).collect(),
            ConnectField::ProviderKey => self.provider_key = Zeroizing::new(text.chars().take(MAX_PROVIDER_KEY_CHARS + 1).collect()),
            ConnectField::OwnerKey => self.owner_key = Zeroizing::new(text.chars().take(MAX_OWNER_KEY_CHARS + 1).collect()),
        }
    }
}

/// The machines that serve the host, as the model knows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    /// A Pages network, by id.
    Network(Id),
    /// One server with the Pages role, by id.
    Server(Id),
}

/// How a row stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Row {
    #[default]
    Waiting,
    Running,
    Done,
    /// Not a step of this way (the records by hand have no token).
    Skipped,
    Failed(Stop),
}

/// What each server showed a visitor, by its name.
pub(crate) type Kinds = Vec<(String, CertKind)>;

/// What the screen holds while a sheet of "Connect" is open. Everything but [`ConnectUi::kinds`] is forgotten when the sheet closes.
#[derive(Clone, Debug, Default)]
pub(crate) struct ConnectUi {
    /// The number of the flow: it rises when the sheet closes and when the steps start again. An answer of another flow is
    /// dropped ([`crate::ws_host_connect::apply`]).
    pub(crate) flow: u64,
    /// The page the sheets are about.
    pub(crate) page: Option<Id>,
    /// The provider of the host, once it was found.
    pub(crate) found: Option<Found>,
    /// What Domain Connect discovery found for the host (both Pages templates).
    pub(crate) dc: Option<DcDiscovery>,
    /// Whether a Domain Connect URL signer was configured when the host was checked.
    pub(crate) can_sign: bool,
    /// The signed Domain Connect approval link generated for the current run.
    pub(crate) dc_url: Option<String>,
    /// The way the person picked (the found one at first).
    pub(crate) way: Option<Way>,
    pub(crate) target: Option<Target>,
    pub(crate) rows: [Row; 5],
    /// The person said the records in the way go.
    pub(crate) replace: bool,
    /// The token of the flow: the typed one, or the one read from the keychain. In memory only.
    pub(crate) token: Option<Secret>,
    /// The token was typed: it is kept in the keychain once the records were written with it.
    pub(crate) keep: bool,
    pub(crate) zone: Option<ZoneFound>,
    pub(crate) plan: Option<Plan>,
    pub(crate) serve: Option<Serve>,
    /// The second of the first question to DNS.
    pub(crate) since: u64,
    /// When DNS is asked again.
    pub(crate) next_at: Option<u64>,
    /// What DNS did not answer yet.
    pub(crate) missing: Vec<String>,
    /// A job of the sheet runs.
    pub(crate) busy: bool,
    /// What the servers showed for each page when they were last looked at: by the certificate step, and by the button of the card.
    pub(crate) kinds: BTreeMap<Id, Kinds>,
    /// What the person said yes to on the Certificate row, in this run of the steps.
    pub(crate) yes: Yes,
    /// The servers that "Connect" does not start on: each with its version when it is too old, or with why it did not say one.
    pub(crate) not_ready: Vec<(String, Result<String, Words>)>,
    /// The machines already served the site: the Registered row sent nothing.
    pub(crate) served: bool,
    /// The keychain holds a key of the found provider (read by the job that found it, or kept by Save).
    pub(crate) key_saved: bool,
    pub(crate) drafts: ConnectDrafts,
}

impl ConnectUi {
    /// Whether the steps are on their way: one runs, or DNS is asked again later.
    pub(crate) fn is_going(&self) -> bool {
        self.next_at.is_some() || self.rows.contains(&Row::Running)
    }

    /// The sheet was closed: the token, the fields and the flow are gone.
    pub(crate) fn forget(&mut self) {
        *self = ConnectUi { flow: self.flow + 1, kinds: std::mem::take(&mut self.kinds), ..ConnectUi::default() };
    }

    /// The way of the flow: the picked one, else the found one.
    pub(crate) fn way(&self) -> Option<Way> {
        self.way.or_else(|| self.found.as_ref().map(|found| found.way))
    }
}

/// What the buttons of "Connect" do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConnectAct {
    /// The button of the page card: the first sheet, with the address of the page.
    Open { page: Id },
    /// Finds the provider of the typed host.
    Find,
    /// Next or Back: this sheet.
    Go(ConnectSheet),
    Way(Way),
    Target(Target),
    /// Starts the steps from the first.
    Start,
    /// Runs again from this step.
    Again(Step),
    /// The records in the way go; the records step runs again.
    Replace,
    /// The certificate files on the servers go; the certificate step runs again.
    ReplaceCertificate,
    /// The servers may keep the token of the DNS proof; the certificate step runs again.
    SendToken,
    /// "Stop renewal" of the page card, after its question: the servers delete what renews the certificate, a token with it.
    StopRenewal { page: Id },
    /// The updates of the servers, from "Update the servers first".
    OpenUpdates,
    /// "Check certificate" of the page card: the servers of the page are looked at as a visitor sees them.
    Look { page: Id },
    /// Puts the records to type by hand on the clipboard.
    CopyRows,
    /// Opens the Domain Connect approval link in the browser.
    OpenDcLink,
    /// Puts the Domain Connect approval link on the clipboard.
    CopyDcLink,
    /// The timer: DNS is asked again.
    Poll,
    /// Save under the pasted key of the provider: it goes into the keychain.
    SaveKey,
    /// "Import key" under a row that stopped for want of an owner key: the pasted key goes into the keychain, then the row
    /// runs again.
    ImportKey,
    /// Enter in a field.
    Enter,
}

// ---- the work ----

/// What one job does. A token in it prints as `***`.
#[derive(Clone, Debug)]
pub(crate) enum Work {
    Find { host: String },
    /// Which azproxy the servers run, by the names of their proxies.
    Versions { proxies: Vec<String> },
    Look { page: Id, serve: Serve, host: String },
    /// The servers stop renewing, and are looked at after it.
    StopRenewal { page: Id, serve: Serve, host: String },
    Token { plan: Plan, way: Way, zone: String, token: Option<Secret> },
    Records { plan: Plan, way: Way, zone: ZoneFound, token: Option<Secret>, keep: bool, dc: Option<Discovery> },
    Resolves { plan: Plan, since: u64, now: u64 },
    Registered { serve: Serve, host: String, points: Points },
    Certificate { serve: Serve, plan: Plan, token: Option<Secret>, yes: Yes },
    SaveKey { id: ProviderId, key: Secret },
    ImportKey { key: Secret },
}

/// What a job reaches: the web, DNS, the keychain (none in a sample run), port 80 of the servers, azproxy, the signer.
#[derive(Clone)]
pub(crate) struct World {
    pub(crate) http: Arc<dyn Transport>,
    pub(crate) dns: Arc<dyn DnsLookup>,
    pub(crate) keyring: Option<Arc<dyn KeyringStore>>,
    pub(crate) reach: Arc<dyn Reach>,
    pub(crate) backend: Arc<dyn ConnectBackend>,
    pub(crate) fleet: Arc<dyn FleetBackend>,
    pub(crate) signer: Option<Arc<dyn UrlSigner>>,
    pub(crate) limits: Limits,
}

/// One job: the work and the world it runs in.
#[derive(Clone)]
pub(crate) struct Job {
    pub(crate) work: Work,
    pub(crate) world: World,
    /// The flow the job belongs to.
    pub(crate) flow: u64,
}

/// What a job found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    /// The provider of `host`; `key_saved` when the keychain holds a key of it; `dc` when Domain Connect discovery ran; `can_sign` when a signer is configured.
    Found { host: String, result: Result<Found, Words>, key_saved: bool, dc: Option<DcDiscovery>, can_sign: bool },
    /// The version of azproxy on each server, or why it did not say one.
    Versions(Vec<(String, Result<String, Words>)>),
    Looked { page: Id, result: Result<Kinds, Words> },
    /// The zone, and the token when it was read from the keychain.
    Token(Result<(ZoneFound, Option<Secret>), Stop>),
    Records(Result<RecordsDone, Stop>),
    /// The signed Domain Connect approval link to open in the browser.
    DcLink(Result<String, Stop>),
    Resolves(Result<Resolved, Stop>),
    Registered(Result<Registration, Stop>),
    Certificate(Result<Kinds, Stop>),
    KeySaved(Result<(), Words>),
    KeyImported(Result<(), Words>),
}

impl Answer {
    /// Whether the token of a zone in the keychain may be another one after this. A refusal counts: nobody knows how far it came.
    pub(crate) fn touched_keychain(&self) -> bool {
        match self {
            Answer::Token(Ok((_, Kept::Saved | Kept::Refused(_)))) => true,
            Answer::Token(Ok((_, Kept::AsBefore)) | Err(_))
            | Answer::Found { .. }
            | Answer::Servers(_)
            | Answer::Looked { .. }
            | Answer::Records(_)
            | Answer::DcLink(_)
            | Answer::Resolves(_)
            | Answer::Registered(_)
            | Answer::Certificate(_)
            | Answer::KeySaved(_)
            | Answer::KeyImported(_) => false,
        }
    }

    /// What a person has to know who closed the sheet, or signed out: a key or a change that did not come to its place.
    pub(crate) fn not_done(self) -> Option<Words> {
        match self {
            Answer::KeySaved(Err(words)) | Answer::KeyImported(Err(words)) => Some(words),
            Answer::Records(Err(stop)) | Answer::Registered(Err(stop)) => Some(stop.words),
            Answer::KeySaved(Ok(()))
            | Answer::KeyImported(Ok(()))
            | Answer::Records(Ok(_))
            | Answer::Registered(Ok(_))
            | Answer::Found { .. }
            | Answer::Versions(_)
            | Answer::Looked { .. }
            | Answer::Token(_)
            | Answer::DcLink(_)
            | Answer::Resolves(_)
            | Answer::Certificate(_) => None,
        }
    }
}

fn token_stop(words: Words) -> Stop {
    Stop { step: Step::Token, words, fix: ConnectFix::NewToken }
}

/// The Cloudflare token of `zone` in the keychain, when there is a keychain and an entry.
fn load_zone_token(world: &World, zone: &str) -> Option<Secret> {
    let keyring = world.keyring.as_ref()?;
    keyring.get(&zone_token_entry(zone)).ok().flatten().filter(|token| !token.trim().is_empty()).map(Secret::from_string)
}

/// The saved key of a provider.
fn saved_key(world: &World, id: ProviderId) -> Result<SavedKey, Stop> {
    let missing = || token_stop(Words::new("azworkspace-pageconnect-no-provider-key").arg("provider", id.name()));
    let Some(keyring) = world.keyring.as_ref() else { return Err(missing()) };
    match SavedKey::load(id, keyring.as_ref()) {
        Ok(Some(key)) => Ok(key),
        Ok(None) => Err(missing()),
        Err(words) => Err(token_stop(words)),
    }
}

/// Whether the keychain holds a key of the provider `id`.
fn has_key(world: &World, id: ProviderId) -> bool {
    world.keyring.as_ref().is_some_and(|keyring| matches!(SavedKey::load(id, keyring.as_ref()), Ok(Some(_))))
}

/// The pasted key of a provider as its fields: the parts of the text, split at spaces and line ends, in the order the
/// provider names its fields (OVHcloud: app key, app secret, consumer key, then the region or nothing).
///
/// # Errors
///
/// `azworkspace-prov-key-invalid` when there are more parts than fields.
pub(crate) fn pasted_fields(id: ProviderId, text: &str) -> Result<Vec<(&'static str, &str)>, Words> {
    let names = id.key_fields();
    let parts: Vec<&str> = text.split_whitespace().take(names.len() + 1).collect();
    if parts.len() > names.len() {
        return Err(Words::new("azworkspace-prov-key-invalid").arg("field", names.last().map_or("", |field| field.name)));
    }
    Ok(names.iter().map(|field| field.name).zip(parts).collect())
}

/// Keeps the pasted key of a provider in the keychain, as the other screens keep one (`SavedKey`).
fn save_key(world: &World, id: ProviderId, pasted: &Secret) -> Result<(), Words> {
    let saved = SavedKey::new(id, &pasted_fields(id, pasted.expose())?)?;
    let Some(keyring) = world.keyring.as_ref() else { return Err(Words::new("azworkspace-prov-keyring")) };
    saved.save(keyring.as_ref())
}

fn token_step(world: &World, plan: &Plan, way: Way, zone: &str, typed: Option<Secret>) -> Result<(ZoneFound, Option<Secret>), Stop> {
    match way {
        Way::Cloudflare => {
            let (token, loaded) = match typed {
                Some(token) => (token, false),
                None => (load_zone_token(world, zone).ok_or_else(|| token_stop(Words::new("azworkspace-pageconnect-token-missing").arg("zone", zone)))?, true),
            };
            let cf = Cloudflare::new(world.http.as_ref(), token.clone(), Endpoints::production(), world.limits.clone());
            let found = Connector::new(&cf).token(plan)?;
            Ok((found, loaded.then_some(token)))
        }
        Way::Provider(id) => {
            let key = saved_key(world, id)?;
            let pace = SystemPace;
            let api = providers::connect(id, &key, &Site::Production, world.http.as_ref(), &pace, world.limits.clone()).map_err(token_stop)?;
            Ok((provider_token(api.as_ref(), zone)?, None))
        }
        Way::DomainConnect | Way::Manual => Ok((ZoneFound { id: String::new(), name: zone.to_string() }, None)),
    }
}

fn dc_link_step(world: &World, plan: &Plan, dc: Option<&Discovery>) -> Result<String, Stop> {
    let Some(dc) = dc else {
        return Err(Stop { step: Step::Records, words: Words::new("azworkspace-pageconnect-dc-unavailable"), fix: ConnectFix::TryAgain });
    };
    let ips: Vec<String> = plan.addresses.iter().map(ToString::to_string).collect();
    let (service, _) = page_variables(&ips)
        .map_err(|_| Stop { step: Step::Records, words: Words::new("azworkspace-pageconnect-dc-addresses"), fix: ConnectFix::TryAgain })?;
    dc_apply_link(dc, service, &plan.host, &plan.addresses, world.signer.as_deref())
        .map_err(|words| Stop { step: Step::Records, words, fix: ConnectFix::TryAgain })
}

fn records_step(world: &World, plan: &Plan, way: Way, zone: &ZoneFound, token: Option<&Secret>, keep: bool) -> Result<RecordsDone, Stop> {
    match way {
        Way::Cloudflare => {
            let Some(token) = token else { return Err(token_stop(Words::new("azworkspace-pageconnect-token-missing").arg("zone", &zone.name))) };
            let cf = Cloudflare::new(world.http.as_ref(), token.clone(), Endpoints::production(), world.limits.clone());
            let done = Connector::new(&cf).records(plan, zone)?;
            // the token worked for the zone: it is kept for it (a keychain that refuses changes nothing of the flow)
            if keep {
                if let Some(keyring) = world.keyring.as_ref() {
                    let _kept = keyring.set(&zone_token_entry(&zone.name), token.expose());
                }
            }
            Ok(done)
        }
        Way::Provider(id) => {
            let key = saved_key(world, id)?;
            let pace = SystemPace;
            let api = providers::connect(id, &key, &Site::Production, world.http.as_ref(), &pace, world.limits.clone()).map_err(token_stop)?;
            provider_records(api.as_ref(), plan, &zone.name)
        }
        Way::DomainConnect | Way::Manual => Ok(RecordsDone::default()),
    }
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job) -> Answer {
    let world = &job.world;
    match job.work {
        Work::Find { host } => {
            let result = find_provider(world.dns.as_ref(), &host);
            let key_saved = match &result {
                Ok(Found { way: Way::Provider(id), .. }) => has_key(world, *id),
                _ => false,
            };
            let dc = if result.is_ok() {
                discover_pages(world.dns.as_ref(), world.http.as_ref(), &host, &world.limits).ok()
            } else {
                None
            };
            let can_sign = world.signer.is_some();
            Answer::Found { host, result, key_saved, dc, can_sign }
        }
        Work::SaveKey { id, key } => Answer::KeySaved(save_key(world, id, &key)),
        Work::ImportKey { key } => Answer::KeyImported(world.backend.import_owner_key(&key)),
        Work::Token { plan, way, zone, token } => Answer::Token(token_step(world, &plan, way, &zone, token)),
        Work::Records { plan, way: Way::DomainConnect, dc, .. } => Answer::DcLink(dc_link_step(world, &plan, dc.as_ref())),
        Work::Records { plan, way, zone, token, keep, .. } => Answer::Records(records_step(world, &plan, way, &zone, token.as_ref(), keep)),
        Work::Resolves { plan, since, now } => Answer::Resolves(resolves(world.dns.as_ref(), &plan, since, now)),
        Work::Registered { serve, host, points } => Answer::Registered(register(world.backend.as_ref(), &serve, &host, &points)),
        Work::Versions { proxies } => Answer::Versions(
            world
                .fleet
                .look(&proxies)
                .into_iter()
                .map(|(name, seen)| {
                    let nothing = || Words::new("azworkspace-fleet-nothing-there");
                    let version = seen.map_err(|error| error.words()).and_then(|seen| seen.nodes.into_iter().find(|node| node.node == Node::Azproxy).map(|node| node.version).ok_or_else(nothing));
                    (name, version)
                })
                .collect(),
        ),
        Work::Look { page, serve, host } => Answer::Looked { page, result: world.backend.certificates(&serve, &host) },
        Work::StopRenewal { page, serve, host } => Answer::Looked { page, result: world.backend.stop_renewal(&serve, &host).and_then(|()| world.backend.certificates(&serve, &host)) },
        Work::Certificate { serve, plan, token, yes } => {
            let reached = plan.addresses.iter().all(|address| world.reach.can_connect(&address.to_string(), 80));
            Answer::Certificate(certify(world.backend.as_ref(), &serve, &plan.host, reached, token.as_ref(), yes).map(|(_, shown)| shown))
        }
    }
}

// ---- the screen ----

/// What only this screen asks of its host.
pub(crate) enum Out {
    /// A step goes to a worker; the host gives it its world. `busy` is the key of the words shown while it runs.
    Job { busy: &'static str, work: Work },
    /// The updates of the servers are shown.
    OpenUpdates,
    /// Opens a link in the user's browser.
    OpenUrl(String),
}

pub(crate) type Cmd = screen::Cmd<ConnectSheet, Out>;

/// What the state op calls a sheet.
pub(crate) fn name(sheet: &ConnectSheet) -> &'static str {
    match sheet {
        ConnectSheet::Domain { .. } => "page-connect-domain",
        ConnectSheet::Credentials { .. } => "page-connect-credentials",
        ConnectSheet::Target { .. } => "page-connect-target",
        ConnectSheet::Progress { .. } => "page-connect-progress",
    }
}

/// The place of a step in the rows.
pub(crate) fn index(step: Step) -> usize {
    match step {
        Step::Token => 0,
        Step::Records => 1,
        Step::Resolves => 2,
        Step::Registered => 3,
        Step::Certificate => 4,
    }
}

/// The servers the person can pick: the Pages networks that have a server, then the Pages servers.
pub(crate) fn targets(model: &Workspace) -> Vec<Target> {
    let mut list: Vec<Target> = model.networks_of_kind(NetworkKind::Pages).iter().filter(|n| !n.members.is_empty()).map(|n| Target::Network(n.id.clone())).collect();
    list.extend(model.pages_vm_servers().iter().map(|s| Target::Server(s.id.clone())));
    list
}

/// The target a page starts with: its first network, else the first one there is.
fn first_target(model: &Workspace, page: &str) -> Option<Target> {
    let list = targets(model);
    let of_page = model.page(page).and_then(|p| p.networks.first().cloned()).map(Target::Network);
    of_page.filter(|t| list.contains(t)).or_else(|| list.into_iter().next())
}

/// The address of a server: the IPv4 address, else the host when it is an address.
fn address_of(server: &azworkspace_core::admin_model::Server) -> Option<IpAddr> {
    server.ipv4.as_ref().unwrap_or(&server.host).trim().parse::<IpAddr>().ok()
}

/// The addresses of servers, by id.
fn addresses_of(model: &Workspace, servers: &[Id]) -> Vec<IpAddr> {
    servers.iter().filter_map(|id| model.server(id)).filter_map(address_of).collect()
}

/// The first server of `target` whose address is not known yet: the records would leave it out, and no visitor would reach it.
fn without_address(model: &Workspace, target: &Target) -> Option<String> {
    let ids = match target {
        Target::Network(id) => model.network(id)?.members.clone(),
        Target::Server(id) => vec![id.clone()],
    };
    ids.iter().filter_map(|id| model.server(id)).find(|server| address_of(server).is_none()).map(|server| server.name.clone())
}

/// What azproxy is told, and the addresses the records point at.
pub(crate) fn serve_of(model: &Workspace, target: &Target) -> Option<(Serve, Vec<IpAddr>)> {
    match target {
        Target::Network(id) => {
            let network = model.network(id)?;
            Some((Serve::Network(network.name.clone()), addresses_of(model, &network.members)))
        }
        Target::Server(id) => {
            let _server = model.server(id)?;
            Some((Serve::Proxy(model.program_name(id, Program::Azproxy)), addresses_of(model, std::slice::from_ref(id))))
        }
    }
}

/// Whether Domain Connect can be offered for the current host (`urlSyncUX` present, at least one template `Known`, and a signer configured).
pub(crate) fn dc_offered(st: &ConnectUi) -> bool {
    st.can_sign && st.dc.as_ref().is_some_and(DcDiscovery::offered)
}

/// The records to type by hand and their text, for the open flow.
pub(crate) fn manual(st: &ConnectUi) -> Option<(Vec<azworkspace_core::dns_records::ChecklistRow>, String)> {
    let plan = st.plan.as_ref()?;
    let zone = st.found.as_ref()?.zone.clone();
    let (mut rows, text) = manual_rows(plan, &zone);
    rows.truncate(MAX_MANUAL_ROWS);
    Some((rows, text))
}

/// The timer asks DNS again when its second came and nothing runs.
pub(crate) fn due(st: &ConnectUi, f: &Facts<'_>) -> Option<ConnectAct> {
    (st.page.is_some() && !st.busy && st.next_at.is_some_and(|at| f.now >= at)).then_some(ConnectAct::Poll)
}

fn job(st: &mut ConnectUi, work: Work, cmds: &mut Vec<Cmd>) {
    st.busy = true;
    let busy = match work {
        Work::Find { .. } => "azworkspace-busy-pageconnect-find",
        Work::Look { .. } => "azworkspace-busy-pageconnect-look",
        Work::StopRenewal { .. } => "azworkspace-busy-pages-rollout",
        _ => "azworkspace-busy-pageconnect-step",
    };
    cmds.push(Cmd::Out(Out::Job { busy, work }));
}

/// A row is red: the rows after it wait again.
fn fail(st: &mut ConnectUi, stop: Stop) {
    let at = index(stop.step);
    for row in st.rows.iter_mut().skip(at + 1) {
        if *row != Row::Skipped {
            *row = Row::Waiting;
        }
    }
    st.next_at = None;
    st.rows[at] = Row::Failed(stop);
}

/// Runs the flow from `step`: this row runs, the ones after wait.
fn run_from(st: &mut ConnectUi, f: &Facts<'_>, step: Step, cmds: &mut Vec<Cmd>) {
    let (Some(plan), Some(serve), Some(way)) = (st.plan.clone(), st.serve.clone(), st.way()) else { return };
    let mut plan = plan;
    plan.replace = st.replace;
    st.plan = Some(plan.clone());
    let at = index(step);
    if st.rows[at] == Row::Skipped {
        let next = match step {
            Step::Token => Step::Records,
            Step::Records => Step::Resolves,
            _ => return,
        };
        return run_from(st, f, next, cmds);
    }
    for row in st.rows.iter_mut().skip(at) {
        if *row != Row::Skipped {
            *row = Row::Waiting;
        }
    }
    if at <= index(Step::Registered) {
        st.served = false;
    }
    st.next_at = None;
    let zone_name = st.found.as_ref().map(|found| found.zone.clone()).unwrap_or_default();
    let work = match step {
        Step::Token => Work::Token { plan, way, zone: zone_name, token: st.token.clone() },
        Step::Records => match st.zone.clone() {
            Some(zone) => Work::Records { plan, way, zone, token: st.token.clone(), keep: st.keep, dc: st.dc.as_ref().map(|d| d.discovery.clone()) },
            None => return run_from(st, f, Step::Token, cmds),
        },
        Step::Resolves => {
            st.since = f.now;
            st.missing.clear();
            Work::Resolves { plan, since: f.now, now: f.now }
        }
        Step::Registered => match Points::of_text(&st.drafts.source) {
            Some(points) => Work::Registered { serve, host: plan.host.clone(), points },
            None => {
                fail(st, Stop { step: Step::Registered, words: Words::new("azworkspace-pageconnect-source-missing"), fix: ConnectFix::TryAgain });
                return;
            }
        },
        Step::Certificate => Work::Certificate { serve, plan, token: st.token.clone(), yes: st.yes },
    };
    st.rows[at] = Row::Running;
    job(st, work, cmds);
}

/// "Connect" on the servers sheet: the plan is made from what the sheets hold, and the first step runs.
fn start(st: &mut ConnectUi, model: &Workspace, cmds: &mut Vec<Cmd>) {
    if st.page.is_none() {
        return;
    }
    let Some(found) = st.found.clone() else {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pageconnect-find-first"))));
        return;
    };
    let way = st.way.unwrap_or(found.way);
    let Some((serve, addresses)) = st.target.as_ref().and_then(|target| serve_of(model, target)) else {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pageconnect-no-target"))));
        return;
    };
    if let Some(name) = st.target.as_ref().and_then(|target| without_address(model, target)) {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pageconnect-no-address").arg("name", name))));
        return;
    }
    let plan = match Plan::new(&st.drafts.host, &addresses, st.replace) {
        Ok(plan) => plan,
        Err(words) => {
            cmds.push(Cmd::Notice(Some(words)));
            return;
        }
    };
    if Points::of_text(&st.drafts.source).is_none() {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pageconnect-source-missing"))));
        return;
    }
    if way == Way::DomainConnect {
        let Some(dc) = st.dc.as_ref() else {
            cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pageconnect-dc-unavailable"))));
            return;
        };
        if !st.can_sign {
            cmds.push(Cmd::Notice(Some(Words::new("azworkspace-dc-why-no-signer"))));
            return;
        }
        if dc.discovery.settings.as_ref().and_then(|s| s.url_sync_ux.as_deref()).is_none_or(|u| u.trim().is_empty()) {
            cmds.push(Cmd::Notice(Some(Words::new("azworkspace-dc-why-no-sync"))));
            return;
        }
        let ips: Vec<String> = plan.addresses.iter().map(ToString::to_string).collect();
        let service = match page_variables(&ips) {
            Ok((service, _)) => service,
            Err(_) => {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pageconnect-dc-addresses"))));
                return;
            }
        };
        match dc.template_for(service) {
            TemplateState::Known => {}
            TemplateState::NotOnboarded => {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-dc-why-no-template"))));
                return;
            }
            TemplateState::NotChecked => {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-dc-why-unchecked"))));
                return;
            }
        }
    }
    let typed = st.drafts.token.trim();
    if way == Way::Cloudflare && (typed.chars().count() > MAX_TOKEN_CHARS || typed.chars().any(char::is_whitespace)) {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-cf-token-shape"))));
        return;
    }
    st.token = (way == Way::Cloudflare && !typed.is_empty()).then(|| Secret::new(typed));
    st.keep = st.token.is_some();
    st.way = Some(way);
    st.rows = Default::default();
    st.zone = None;
    st.dc_url = None;
    // a job of the steps before may still run: its answer is not for this start
    st.flow += 1;
    st.busy = false;
    st.plan = Some(plan);
    st.serve = Some(serve);
    match way {
        Way::Manual => {
            st.rows[index(Step::Token)] = Row::Skipped;
            st.rows[index(Step::Records)] = Row::Skipped;
            st.zone = Some(ZoneFound { id: String::new(), name: found.zone.clone() });
        }
        Way::DomainConnect => {
            st.rows[index(Step::Token)] = Row::Skipped;
            st.zone = Some(ZoneFound { id: String::new(), name: found.zone.clone() });
        }
        Way::Cloudflare | Way::Provider(_) => {}
    }
    st.not_ready.clear();
    st.yes = Yes::default();
    let proxies = match &st.target {
        Some(Target::Network(id)) => model.network(id).map(|network| network.members.iter().map(|server| model.program_name(server, Program::Azproxy)).collect()).unwrap_or_default(),
        Some(Target::Server(id)) => vec![model.program_name(id, Program::Azproxy)],
        None => Vec::new(),
    };
    cmds.push(Cmd::Unfocus);
    cmds.push(Cmd::Notice(None));
    job(st, Work::Versions { proxies }, cmds);
}

/// The servers said which azproxy they run: the steps start, or the sheet says what comes first. One that says nothing may be too
/// old, so nothing is started on it.
fn after_versions(st: &mut ConnectUi, model: &Workspace, f: &Facts<'_>, versions: Vec<(String, Result<String, Words>)>, cmds: &mut Vec<Cmd>) {
    let Some(page) = st.page.clone() else { return };
    if versions.is_empty() {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pageconnect-no-target"))));
        return;
    }
    st.not_ready = versions.into_iter().filter(|(_, version)| version.as_ref().map_or(true, |version| too_old(version))).map(|(name, version)| (model.proxy_label(&name), version)).collect();
    if st.not_ready.is_empty() {
        cmds.push(Cmd::Open(ConnectSheet::Progress { page }));
        run_from(st, f, Step::Token, cmds);
    }
}

/// The servers and the host of a page that is served by azproxy at an address.
pub(crate) fn served(model: &Workspace, page: &str) -> Option<(Serve, String)> {
    let page = model.page(page).filter(|page| page.mode == PageMode::Proxy && !page.address.is_empty())?;
    let target = page.networks.first().cloned().map(Target::Network).or_else(|| page.vms.first().cloned().map(Target::Server))?;
    Some((serve_of(model, &target)?.0, page.address.clone()))
}

/// What the buttons of "Connect" do.
pub(crate) fn update(st: &mut ConnectUi, model: &Workspace, f: &Facts<'_>, sheet: Option<&ConnectSheet>, act: ConnectAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match act {
        ConnectAct::Open { page } => {
            if !f.may_manage_servers(model) {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pages-not-allowed"))));
                return cmds;
            }
            let Some(found) = model.page(&page) else { return cmds };
            st.forget();
            st.drafts.host = found.address.clone();
            // a page that came from a file on this computer: the sheet asks nobody for it again
            st.drafts.source = found.source.as_ref().map(|source| source.path.clone()).unwrap_or_default();
            st.target = first_target(model, &page);
            st.page = Some(page.clone());
            cmds.push(Cmd::Open(ConnectSheet::Domain { page }));
        }
        ConnectAct::Find => match clean_host(&st.drafts.host) {
            Ok(host) => {
                st.found = None;
                st.way = None;
                st.dc = None;
                st.can_sign = false;
                st.dc_url = None;
                job(st, Work::Find { host }, &mut cmds);
            }
            Err(words) => cmds.push(Cmd::Notice(Some(words))),
        },
        ConnectAct::Go(next) => {
            if !matches!(next, ConnectSheet::Domain { .. }) && st.found.is_none() {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pageconnect-find-first"))));
                return cmds;
            }
            cmds.push(Cmd::Unfocus);
            cmds.push(Cmd::Open(next));
        }
        ConnectAct::Way(way) => st.way = Some(way),
        ConnectAct::Target(target) => st.target = Some(target),
        ConnectAct::Start => start(st, model, &mut cmds),
        ConnectAct::Again(step) => {
            if !st.busy {
                run_from(st, f, step, &mut cmds);
            }
        }
        ConnectAct::Replace => {
            st.replace = true;
            if !st.busy {
                run_from(st, f, Step::Records, &mut cmds);
            }
        }
        ConnectAct::ReplaceCertificate | ConnectAct::SendToken => {
            if act == ConnectAct::SendToken {
                st.yes.keep_token = true;
            } else {
                st.yes.replace = true;
            }
            if !st.busy {
                run_from(st, f, Step::Certificate, &mut cmds);
            }
        }
        ConnectAct::OpenUpdates => cmds.push(Cmd::Out(Out::OpenUpdates)),
        ConnectAct::StopRenewal { page } => {
            if !f.may_manage_servers(model) {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pages-not-allowed"))));
            } else if let (false, Some((serve, host))) = (st.busy, served(model, &page)) {
                job(st, Work::StopRenewal { page, serve, host }, &mut cmds);
            }
        }
        ConnectAct::Look { page } => {
            if let (false, Some((serve, host))) = (st.busy, served(model, &page)) {
                job(st, Work::Look { page, serve, host }, &mut cmds);
            }
        }
        ConnectAct::CopyRows => {
            if let Some((_, text)) = manual(st) {
                cmds.push(Cmd::Copy(text));
            }
        }
        ConnectAct::OpenDcLink => {
            if let Some(url) = st.dc_url.clone() {
                cmds.push(Cmd::Out(Out::OpenUrl(url)));
            }
        }
        ConnectAct::CopyDcLink => {
            if let Some(url) = st.dc_url.clone() {
                cmds.push(Cmd::Copy(url));
            }
        }
        ConnectAct::Poll => {
            if let (false, Some(at), Some(plan)) = (st.busy, st.next_at, st.plan.clone()) {
                if f.now >= at {
                    st.next_at = None;
                    let since = st.since;
                    job(st, Work::Resolves { plan, since, now: f.now }, &mut cmds);
                }
            }
        }
        ConnectAct::SaveKey => {
            let Some(Way::Provider(id)) = st.way() else { return cmds };
            if st.busy {
                return cmds;
            }
            if st.drafts.provider_key.trim().is_empty() {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pageconnect-provider-key-empty"))));
                return cmds;
            }
            let key = Secret::new(st.drafts.provider_key.trim());
            st.drafts.provider_key = Zeroizing::new(String::new());
            job(st, Work::SaveKey { id, key }, &mut cmds);
        }
        ConnectAct::ImportKey => {
            if st.busy {
                return cmds;
            }
            if st.drafts.owner_key.trim().is_empty() {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pageconnect-owner-key-empty"))));
                return cmds;
            }
            let key = Secret::new(st.drafts.owner_key.trim());
            st.drafts.owner_key = Zeroizing::new(String::new());
            job(st, Work::ImportKey { key }, &mut cmds);
        }
        ConnectAct::Enter => match sheet {
            Some(ConnectSheet::Domain { page }) if st.found.is_some() => {
                cmds.push(Cmd::Unfocus);
                cmds.push(Cmd::Open(ConnectSheet::Credentials { page: page.clone() }));
            }
            Some(ConnectSheet::Domain { .. }) => return update(st, model, f, sheet, ConnectAct::Find),
            Some(ConnectSheet::Credentials { page }) => {
                cmds.push(Cmd::Unfocus);
                cmds.push(Cmd::Open(ConnectSheet::Target { page: page.clone() }));
            }
            Some(ConnectSheet::Target { .. }) => start(st, model, &mut cmds),
            _ => {}
        },
    }
    cmds
}

/// The flow got the certificate: the address of the page becomes the host, through the setter of the Address sheet (so it
/// is saved like a change there). Nothing changes when it is the host already.
fn set_address(st: &ConnectUi, model: &mut Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) {
    let (Some(page), Some(plan)) = (st.page.as_deref(), st.plan.as_ref()) else { return };
    match model.page(page) {
        Some(found) if found.address != plan.host => {}
        _ => return,
    }
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    screen::done(model.set_page_address(&c, page, &plan.host), |()| Vec::new(), cmds);
}

/// Puts an answer into the screen and starts the next step.
pub(crate) fn apply(st: &mut ConnectUi, model: &mut Workspace, f: &Facts<'_>, answer: Answer) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    st.busy = false;
    // the look of the page card belongs to no sheet
    if let Answer::Looked { page, result } = answer {
        match result {
            Ok(kinds) => {
                cmds.push(Cmd::Notice(None));
                st.kinds.insert(page, kinds);
            }
            Err(words) => cmds.push(Cmd::Notice(Some(words))),
        }
        return cmds;
    }
    // the sheet was closed while the job ran: the answer goes nowhere
    if st.page.is_none() {
        return cmds;
    }
    match answer {
        Answer::Looked { .. } => {}
        Answer::Found { host, result, key_saved, dc, can_sign } => {
            if clean_host(&st.drafts.host).ok().as_deref() != Some(host.as_str()) {
                return cmds;
            }
            st.dc = None;
            st.can_sign = false;
            match result {
                Ok(found) => {
                    st.way = Some(found.way);
                    st.found = Some(found);
                    st.key_saved = key_saved;
                    st.dc = dc;
                    st.can_sign = can_sign;
                }
                Err(words) => cmds.push(Cmd::Notice(Some(words))),
            }
        }
        Answer::Versions(versions) => after_versions(st, model, f, versions, &mut cmds),
        Answer::Token(Ok((zone, loaded))) => {
            st.rows[index(Step::Token)] = Row::Done;
            st.zone = Some(zone);
            if let Some(token) = loaded {
                st.token = Some(token);
            }
            run_from(st, f, Step::Records, &mut cmds);
        }
        Answer::Records(Ok(_)) => {
            st.rows[index(Step::Records)] = Row::Done;
            run_from(st, f, Step::Resolves, &mut cmds);
        }
        Answer::DcLink(Ok(url)) => {
            st.dc_url = Some(url.clone());
            st.rows[index(Step::Records)] = Row::Running;
            cmds.push(Cmd::Out(Out::OpenUrl(url)));
            run_from(st, f, Step::Resolves, &mut cmds);
        }
        Answer::Resolves(Ok(Resolved::Done)) => {
            if st.way() == Some(Way::DomainConnect) && st.rows[index(Step::Records)] == Row::Running {
                st.rows[index(Step::Records)] = Row::Done;
            }
            st.rows[index(Step::Resolves)] = Row::Done;
            st.missing.clear();
            run_from(st, f, Step::Registered, &mut cmds);
        }
        Answer::Resolves(Ok(Resolved::Again { at, missing })) => {
            st.rows[index(Step::Resolves)] = Row::Running;
            st.next_at = Some(at);
            st.missing = missing;
        }
        Answer::Registered(Ok(registration)) => {
            st.rows[index(Step::Registered)] = Row::Done;
            st.served = registration == Registration::AlreadyServed;
            run_from(st, f, Step::Certificate, &mut cmds);
        }
        Answer::Certificate(Ok(shown)) => {
            st.rows[index(Step::Certificate)] = Row::Done;
            if let Some(page) = st.page.clone() {
                st.kinds.insert(page, shown);
            }
            if let Some(plan) = &st.plan {
                cmds.push(Cmd::Log(f.now, Words::new("azworkspace-pageconnect-connected").arg("host", &plan.host)));
            }
            set_address(st, model, f, &mut cmds);
        }
        Answer::KeySaved(Ok(())) => {
            st.key_saved = true;
            cmds.push(Cmd::Notice(None));
        }
        Answer::KeySaved(Err(words)) => cmds.push(Cmd::Notice(Some(words))),
        Answer::KeyImported(Ok(())) => {
            cmds.push(Cmd::Notice(None));
            // the row that stopped for want of the key runs again
            let stopped = st.rows.iter().find_map(|row| match row {
                Row::Failed(stop) if stop.fix == ConnectFix::ImportKey => Some(stop.step),
                _ => None,
            });
            if let Some(step) = stopped {
                run_from(st, f, step, &mut cmds);
            }
        }
        Answer::KeyImported(Err(words)) => cmds.push(Cmd::Notice(Some(words))),
        Answer::Token(Err(stop)) | Answer::Records(Err(stop)) | Answer::DcLink(Err(stop)) | Answer::Resolves(Err(stop)) | Answer::Registered(Err(stop)) | Answer::Certificate(Err(stop)) => fail(st, stop),
    }
    cmds
}

#[cfg(test)]
#[path = "ws_connect_test.rs"]
mod ws_connect_test;
