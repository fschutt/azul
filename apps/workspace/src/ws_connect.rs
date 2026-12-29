//! "Connect" of a page: a host name is pointed at the servers that serve the page, and the page gets its certificate.
//!
//! One sheet asks only what nobody knows yet: the host name (the address of the page at first), a Cloudflare token or the key of
//! another provider when the keychain has none, and the folder, file or link of the site when the servers do not have it
//! ([`Lacks`]). The rest is found: the provider from the NS records, the token in the keychain, the version of azproxy on each
//! server and whether the servers have the site ([`Servers`]). Servers that are too old are updated from the same sheet
//! ([`ConnectAct::UpdateServers`]), and the flow goes on when they are. Another way to write the records, or other servers, are
//! behind "Change" ([`Choosing`]).
//!
//! Then the progress: Token, Records, Resolves, Registered, Certificate, one row each, which says what happens and what came of it. A
//! red row shows its fix and "Try again", which runs again from that row.
//!
//! The steps are the core crate's (`connect`). Each runs as one job on a worker; its answer starts the next. "Resolves" asks
//! DNS again every `RESOLVE_EVERY_SECONDS` through the timer of the window ([`due`]), up to `RESOLVE_WAIT_SECONDS`.
//! Nothing here sleeps.
//!
//! On this computer the token is in the keychain and in memory only: in the field, in the state of the open sheet and in the jobs,
//! never in a file, an argument or a log. The DNS proof puts it on the servers, which keep it to renew the certificate: the flow stops
//! and asks before that ([`ConnectAct::SendToken`]), and "Stop renewal" of the page card takes it away again. A typed token goes into
//! the keychain under the entry of its zone (`connect::zone_token_entry`), where "Advanced" of the domain keeps it too, as soon as
//! Cloudflare said that it is good. The keychain is read and written in jobs that a press of the person started, never at the start of
//! the app and never by the timer. Closing the sheet forgets the token and stops the flow; what the servers showed for a page is kept
//! for its card.

use std::{collections::BTreeMap, fmt, net::IpAddr, sync::Arc};

use azul_storage::{keyring::KeyringStore, transport::Transport};
use azworkspace_core::{
    admin_model::{Id, Workspace},
    cf_access::{token_of, TokenText},
    cloudflare::{Cloudflare, Endpoints},
    connect::{
        certify, clean_host, dc_apply_link, find_provider, manual_rows, provider_records, provider_token, register, resolves, too_old, zone_token_entry, CertKind, ConnectBackend, ConnectFix, Connector, Found,
        Goes, Plan, Points, RecordsDone, Registration, Resolved, Serve, Step, Stop, Way, Yes, ZoneFound,
    },
    dns::DnsLookup,
    domain_connect::{discover_pages, page_variables, site_of, Discovery, PageSite, PagesDiscovery as DcDiscovery, TemplateState, UrlSigner},
    fleet::{FleetBackend, Node, Step as UpdateStep},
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

use crate::{
    screen::{self, Facts},
    ws_fleet::{self, Run, ALONE},
    ws_zone::{self, LoadEnd},
};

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
    /// The host name, and what is still needed for it.
    Setup { page: Id },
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
            ConnectField::Token => self.token = Zeroizing::new(text.chars().take(azworkspace_core::cf_access::MAX_TOKEN_CHARS + 1).collect()),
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

/// What the keychain has for the DNS of the host.
#[derive(Clone, Debug, Default)]
pub(crate) enum Access {
    /// Nobody looked, or the way needs nothing.
    #[default]
    NotLooked,
    Missing,
    /// The keychain did not answer.
    Silent(Words),
    /// The Cloudflare token of the zone. In memory only, as a typed one.
    Token(Secret),
    /// The key of the provider: each step reads it itself.
    Key,
}

/// Whether the servers have the site of the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SiteThere {
    There,
    NotThere,
    /// They did not say it.
    Silent(Words),
}

/// Why "Connect" does not start on a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NotReady {
    /// Its azproxy is this version.
    TooOld(String),
    /// It said no version: it may be too old.
    Silent(Words),
}

/// What the servers of the target said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Servers {
    #[default]
    NotAsked,
    /// These come first, by the names of their machines.
    NotReady(Vec<(String, NotReady)>),
    Ready(SiteThere),
}

/// What follows when the servers have answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Then {
    /// The person presses "Connect".
    Wait,
    /// The steps start, when nothing is missing: the person pressed "Update servers" to get on.
    Connect,
}

/// What runs now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Doing {
    #[default]
    Nothing,
    /// The provider of the host is looked up.
    Finding,
    /// The servers are asked.
    Asking(Then),
    /// The servers of this group are updated (`ws_fleet`), each at this step.
    Updating { group: Id, steps: BTreeMap<String, UpdateStep> },
    /// A step of the flow, a key that is kept, or a look at the certificates.
    Working,
}

/// Which choice is open: what was found is used until the person wants something else.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Choosing {
    #[default]
    Nothing,
    Way,
    Servers,
}

/// Where the token of the flow came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TokenFrom {
    #[default]
    Keychain,
    /// The field: it goes into the keychain when it is good.
    Field,
}

/// What became of a typed token.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Kept {
    /// It was not typed, or there is no keychain (a sample run).
    #[default]
    AsBefore,
    Saved,
    /// The keychain refused it: the flow goes on with it, and the next one asks again.
    Refused(Words),
}

/// What is still missing before "Connect" can start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lacks {
    /// The provider of the typed host was not looked up.
    Host,
    Token,
    ProviderKey,
    /// There is no server to serve it.
    Target,
    /// The servers did not answer yet, are too old, or did not say whether they have the site.
    Servers,
    /// They do not have the site, and nobody said where it comes from.
    Source,
}

impl Lacks {
    /// The key of the words.
    pub(crate) const fn words(self) -> &'static str {
        match self {
            Lacks::Host => "azworkspace-pageconnect-need-host",
            Lacks::Token => "azworkspace-pageconnect-need-token",
            Lacks::ProviderKey => "azworkspace-pageconnect-provider-key-empty",
            Lacks::Target => "azworkspace-pageconnect-no-target",
            Lacks::Servers => "azworkspace-pageconnect-need-servers",
            Lacks::Source => "azworkspace-pageconnect-source-missing",
        }
    }
}

/// What the screen holds while a sheet of "Connect" is open. Everything but [`ConnectUi::kinds`] is forgotten when the sheet closes.
#[derive(Clone, Debug, Default)]
pub(crate) struct ConnectUi {
    /// The number of the flow: it rises when the sheet closes, when something is looked up anew and when the steps start again. An
    /// answer of another flow is dropped ([`crate::ws_host_connect::apply`]).
    pub(crate) flow: u64,
    /// The page the sheets are about.
    pub(crate) page: Option<Id>,
    /// The host that `found` is about.
    pub(crate) looked: String,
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
    /// What the keychain has for the found way.
    pub(crate) access: Access,
    pub(crate) target: Option<Target>,
    pub(crate) servers: Servers,
    pub(crate) choosing: Choosing,
    pub(crate) rows: [Row; 5],
    /// The token of the flow. In memory only.
    pub(crate) token: Option<Secret>,
    pub(crate) from: TokenFrom,
    pub(crate) kept: Kept,
    pub(crate) zone: Option<ZoneFound>,
    pub(crate) plan: Option<Plan>,
    pub(crate) serve: Option<Serve>,
    /// What the records step did.
    pub(crate) records: Option<RecordsDone>,
    /// The second of the first question to DNS.
    pub(crate) since: u64,
    /// When DNS is asked again.
    pub(crate) next_at: Option<u64>,
    /// What DNS did not answer yet.
    pub(crate) missing: Vec<String>,
    pub(crate) doing: Doing,
    /// What the servers showed for each page when they were last looked at: by the certificate step, and by the button of the card.
    pub(crate) kinds: BTreeMap<Id, Kinds>,
    /// What the person said yes to on the Certificate row, in this run of the steps: the certificates of a person that go.
    pub(crate) yes: Yes,
    /// What the Registered step did.
    pub(crate) registration: Option<Registration>,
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

    /// The window locked by itself: no token stays in the memory, and the flow stays as it is. Steps that are on their way keep the token they
    /// need: it goes when they are done.
    pub(crate) fn forget_keys(&mut self) {
        if self.is_going() {
            return;
        }
        self.token = None;
        for typed in [&mut self.drafts.token, &mut self.drafts.provider_key, &mut self.drafts.owner_key] {
            *typed = Zeroizing::new(String::new());
        }
        self.access = match std::mem::take(&mut self.access) {
            Access::Token(_) => Access::NotLooked,
            other @ (Access::NotLooked | Access::Missing | Access::Silent(_) | Access::Key) => other,
        };
    }

    /// The way of the flow: the picked one, else the found one.
    pub(crate) fn way(&self) -> Option<Way> {
        self.way.or_else(|| self.found.as_ref().map(|found| found.way))
    }

    pub(crate) fn idle(&self) -> bool {
        self.doing == Doing::Nothing
    }

    /// The provider is known, and for the host that stands in the field.
    pub(crate) fn host_known(&self) -> bool {
        self.found.is_some() && clean_host(&self.drafts.host).is_ok_and(|host| host == self.looked)
    }
}

/// What is missing before the steps can start, the first thing first.
pub(crate) fn lacks(st: &ConnectUi, model: &Workspace) -> Option<Lacks> {
    if !st.host_known() {
        return Some(Lacks::Host);
    }
    match (st.way(), &st.access) {
        (None, _) => return Some(Lacks::Host),
        (Some(Way::Cloudflare), Access::NotLooked | Access::Missing | Access::Silent(_) | Access::Key) if st.drafts.token.trim().is_empty() => return Some(Lacks::Token),
        (Some(Way::Provider(_)), Access::NotLooked | Access::Missing | Access::Silent(_) | Access::Token(_)) => return Some(Lacks::ProviderKey),
        (Some(Way::Cloudflare | Way::Provider(_) | Way::DomainConnect | Way::Manual), _) => {}
    }
    if st.target.as_ref().and_then(|target| serve_of(model, target)).is_none() {
        return Some(Lacks::Target);
    }
    match &st.servers {
        Servers::NotAsked | Servers::NotReady(_) | Servers::Ready(SiteThere::Silent(_)) => Some(Lacks::Servers),
        Servers::Ready(SiteThere::NotThere) if Points::of_text(&st.drafts.source).is_none() => Some(Lacks::Source),
        Servers::Ready(SiteThere::There | SiteThere::NotThere) => None,
    }
}

/// What the buttons of "Connect" do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConnectAct {
    /// The button of the page card: the first sheet, with the address of the page, which is looked up at once.
    Open { page: Id },
    /// Looks the typed host up: its provider, the keychain, the servers.
    Find,
    /// "Change": this choice is open, or closed again.
    Choose(Choosing),
    Way(Way),
    Target(Target),
    /// Asks the servers again.
    AskServers,
    /// Updates the servers that are too old, and goes on.
    UpdateServers,
    /// Back to the first sheet, which asks for another token or key.
    NewToken,
    /// Back to the first sheet, which asks where the site comes from.
    NameSource,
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
    /// The updates of the servers, from the servers that did not answer.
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
    /// Which azproxy the servers run, by the names of their proxies, and whether they have the site of `host`.
    Servers { proxies: Vec<String>, serve: Serve, host: String },
    Look { page: Id, serve: Serve, host: String },
    /// The servers stop renewing, and are looked at after it.
    StopRenewal { page: Id, serve: Serve, host: String },
    Token { plan: Plan, way: Way, zone: String, token: Option<Secret>, from: TokenFrom },
    Records { plan: Plan, way: Way, zone: ZoneFound, token: Option<Secret>, dc: Option<Discovery> },
    Resolves { plan: Plan, since: u64, now: u64 },
    /// `points`: where the site comes from, when the servers do not have it.
    Registered { serve: Serve, host: String, points: Option<Points> },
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
    /// The provider of `host`; what the keychain has for it; `dc` when Domain Connect discovery ran; `can_sign` when a signer is configured.
    Found { host: String, result: Result<Found, Words>, access: Access, dc: Option<DcDiscovery>, can_sign: bool },
    /// What the servers said, by the names of their proxies.
    Servers(Servers),
    Looked { page: Id, result: Result<Kinds, Words> },
    /// The zone, and what became of the token.
    Token(Result<(ZoneFound, Kept), Stop>),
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
            // a server that did not stop its renewal still holds the token
            Answer::KeySaved(Err(words)) | Answer::KeyImported(Err(words)) | Answer::Looked { result: Err(words), .. } => Some(words),
            Answer::Records(Err(stop)) | Answer::Registered(Err(stop)) => Some(stop.words),
            Answer::KeySaved(Ok(()))
            | Answer::KeyImported(Ok(()))
            | Answer::Records(Ok(_))
            | Answer::Registered(Ok(_))
            | Answer::Found { .. }
            | Answer::Servers(_)
            | Answer::Looked { result: Ok(_), .. }
            | Answer::Token(_)
            | Answer::DcLink(_)
            | Answer::Resolves(_)
            | Answer::Certificate(_) => None,
        }
    }
}

fn token_stop(words: Words) -> Stop {
    Stop::new(Step::Token, words, ConnectFix::NewToken)
}

fn no_token(zone: &str) -> Stop {
    token_stop(Words::new("azworkspace-pageconnect-token-missing").arg("zone", zone))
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

/// What the keychain has for the records of `host`, written in this way.
fn access_of(world: &World, way: Way, host: &str) -> Access {
    let Some(keyring) = world.keyring.as_ref() else { return Access::Missing };
    match way {
        Way::Cloudflare => match ws_zone::load(keyring.as_ref(), host) {
            Ok(LoadEnd::Found(kept)) => Access::Token(kept.token),
            Ok(LoadEnd::Nothing) => Access::Missing,
            Err(words) => Access::Silent(words),
        },
        Way::Provider(id) => match SavedKey::load(id, keyring.as_ref()) {
            Ok(Some(_)) => Access::Key,
            Ok(None) => Access::Missing,
            Err(words) => Access::Silent(words),
        },
        Way::DomainConnect | Way::Manual => Access::NotLooked,
    }
}

/// The servers of the proxies: ready, with whether they have the site, or the ones that come first.
fn ask(world: &World, proxies: &[String], serve: &Serve, host: &str) -> Servers {
    let mut late = Vec::new();
    for (name, seen) in world.fleet.look(proxies) {
        let version = match seen {
            Ok(seen) => seen.nodes.into_iter().find(|node| node.node == Node::Azproxy).map(|node| node.version).ok_or_else(|| Words::new("azworkspace-fleet-nothing-there")),
            Err(error) => Err(error.words()),
        };
        match version {
            Ok(version) if too_old(&version) => late.push((name, NotReady::TooOld(version))),
            Ok(_) => {}
            Err(words) => late.push((name, NotReady::Silent(words))),
        }
    }
    if !late.is_empty() {
        return Servers::NotReady(late);
    }
    Servers::Ready(match world.backend.serves(serve, host) {
        Ok(true) => SiteThere::There,
        Ok(false) => SiteThere::NotThere,
        Err(words) => SiteThere::Silent(words),
    })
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

/// A typed token that is good goes into the keychain, for this zone.
fn keep_token(world: &World, zone: &str, token: &Secret, from: TokenFrom) -> Kept {
    match (from, world.keyring.as_ref()) {
        (TokenFrom::Keychain, _) | (TokenFrom::Field, None) => Kept::AsBefore,
        (TokenFrom::Field, Some(keyring)) => match keyring.set(&zone_token_entry(zone), token.expose()) {
            Ok(()) => Kept::Saved,
            Err(why) => Kept::Refused(Words::new("azworkspace-zone-keychain").arg("why", why)),
        },
    }
}

fn token_step(world: &World, plan: &Plan, way: Way, zone: &str, token: Option<Secret>, from: TokenFrom) -> Result<(ZoneFound, Kept), Stop> {
    match way {
        Way::Cloudflare => {
            let token = token.ok_or_else(|| no_token(zone))?;
            let cf = Cloudflare::new(world.http.as_ref(), token.clone(), Endpoints::production(), world.limits.clone());
            let found = Connector::new(&cf).token(plan)?;
            let kept = keep_token(world, &found.name, &token, from);
            Ok((found, kept))
        }
        Way::Provider(id) => {
            let key = saved_key(world, id)?;
            let pace = SystemPace;
            let api = providers::connect(id, &key, &Site::Production, world.http.as_ref(), &pace, world.limits.clone()).map_err(token_stop)?;
            Ok((provider_token(api.as_ref(), zone)?, Kept::AsBefore))
        }
        Way::DomainConnect | Way::Manual => Ok((ZoneFound { id: String::new(), name: zone.to_string() }, Kept::AsBefore)),
    }
}

fn dc_link_step(world: &World, plan: &Plan, dc: Option<&Discovery>) -> Result<String, Stop> {
    let again = |words: Words| Stop::new(Step::Records, words, ConnectFix::TryAgain);
    let dc = dc.ok_or_else(|| again(Words::new("azworkspace-pageconnect-dc-unavailable")))?;
    let ips: Vec<String> = plan.addresses.iter().map(ToString::to_string).collect();
    let (service, _) = page_variables(&ips).map_err(|_| again(Words::new("azworkspace-pageconnect-dc-addresses")))?;
    dc_apply_link(dc, service, &plan.host, &plan.addresses, world.signer.as_deref()).map_err(again)
}

fn records_step(world: &World, plan: &Plan, way: Way, zone: &ZoneFound, token: Option<&Secret>) -> Result<RecordsDone, Stop> {
    match way {
        Way::Cloudflare => {
            let token = token.ok_or_else(|| no_token(&zone.name))?;
            let cf = Cloudflare::new(world.http.as_ref(), token.clone(), Endpoints::production(), world.limits.clone());
            Connector::new(&cf).records(plan, zone)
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
            let access = result.as_ref().map_or(Access::NotLooked, |found| access_of(world, found.way, &host));
            let dc = if result.is_ok() {
                discover_pages(world.dns.as_ref(), world.http.as_ref(), &host, &world.limits).ok()
            } else {
                None
            };
            let can_sign = world.signer.is_some();
            Answer::Found { host, result, access, dc, can_sign }
        }
        Work::SaveKey { id, key } => Answer::KeySaved(save_key(world, id, &key)),
        Work::ImportKey { key } => Answer::KeyImported(world.backend.import_owner_key(&key)),
        Work::Token { plan, way, zone, token, from } => Answer::Token(token_step(world, &plan, way, &zone, token, from)),
        Work::Records { plan, way: Way::DomainConnect, dc, .. } => Answer::DcLink(dc_link_step(world, &plan, dc.as_ref())),
        Work::Records { plan, way, zone, token, .. } => Answer::Records(records_step(world, &plan, way, &zone, token.as_ref())),
        Work::Resolves { plan, since, now } => Answer::Resolves(resolves(world.dns.as_ref(), &plan, since, now)),
        Work::Registered { serve, host, points } => Answer::Registered(register(world.backend.as_ref(), &serve, &host, points.as_ref())),
        Work::Servers { proxies, serve, host } => Answer::Servers(ask(world, &proxies, &serve, &host)),
        Work::Look { page, serve, host } => Answer::Looked { page, result: world.backend.certificates(&serve, &host) },
        Work::StopRenewal { page, serve, host } => Answer::Looked { page, result: world.backend.stop_renewal(&serve, &host).and_then(|()| world.backend.certificates(&serve, &host)) },
        Work::Certificate { serve, plan, token, yes } => {
            let reached = plan.addresses.iter().all(|address| world.reach.can_connect(&address.to_string(), 80));
            Answer::Certificate(certify(world.backend.as_ref(), &serve, &plan.host, reached, token.as_ref(), &yes).map(|(_, shown)| shown))
        }
    }
}

// ---- the screen ----

/// What only this screen asks of its host.
pub(crate) enum Out {
    /// A step goes to a worker; the host gives it its world. `busy` is the key of the words shown while it runs.
    Job { busy: &'static str, work: Work },
    /// These servers of the group are updated.
    Update { group: Id, proxies: Vec<String> },
    /// The updates of the servers are shown.
    OpenUpdates,
    /// Opens a link in the user's browser.
    OpenUrl(String),
}

pub(crate) type Cmd = screen::Cmd<ConnectSheet, Out>;

/// What the state op calls a sheet.
pub(crate) fn name(sheet: &ConnectSheet) -> &'static str {
    match sheet {
        ConnectSheet::Setup { .. } => "page-connect",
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

/// The servers that the page names itself: its first network, else its first server.
pub(crate) fn target_of_page(model: &Workspace, page: &str) -> Option<Target> {
    let page = model.page(page)?;
    page.networks.first().cloned().map(Target::Network).or_else(|| page.vms.first().cloned().map(Target::Server))
}

/// The target a page starts with: the servers it names, else the first ones there are.
fn first_target(model: &Workspace, page: &str) -> Option<Target> {
    let list = targets(model);
    target_of_page(model, page).filter(|t| list.contains(t)).or_else(|| list.into_iter().next())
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

/// The names of the proxies of `target`.
fn proxies_of(model: &Workspace, target: &Target) -> Vec<String> {
    match target {
        Target::Network(id) => model.network(id).map(|network| network.members.iter().map(|server| model.program_name(server, Program::Azproxy)).collect()).unwrap_or_default(),
        Target::Server(id) => vec![model.program_name(id, Program::Azproxy)],
    }
}

/// The group of servers that is updated together (`ws_fleet`) and holds `target`: a network has one version on all its servers.
pub(crate) fn group_of(model: &Workspace, target: &Target) -> Id {
    match target {
        Target::Network(id) => id.clone(),
        Target::Server(id) => model.networks_of_kind(NetworkKind::Pages).into_iter().find(|network| network.members.contains(id)).map_or_else(|| ALONE.to_string(), |network| network.id.clone()),
    }
}

/// The proxies that "Update servers" updates for `target`: a network has one version on all its servers, a server in no network goes alone.
pub(crate) fn updated_with(model: &Workspace, target: &Target, group: &str) -> Vec<String> {
    if group == ALONE {
        proxies_of(model, target)
    } else {
        ws_fleet::proxies_of(model, group)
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
    (st.page.is_some() && st.idle() && st.next_at.is_some_and(|at| f.now >= at)).then_some(ConnectAct::Poll)
}

fn job(st: &mut ConnectUi, work: Work, cmds: &mut Vec<Cmd>) {
    st.doing = Doing::Working;
    let busy = match work {
        Work::Look { .. } => "azworkspace-busy-pageconnect-look",
        Work::StopRenewal { .. } => "azworkspace-busy-pages-rollout",
        Work::Find { .. }
        | Work::Servers { .. }
        | Work::Token { .. }
        | Work::Records { .. }
        | Work::Resolves { .. }
        | Work::Registered { .. }
        | Work::Certificate { .. }
        | Work::SaveKey { .. }
        | Work::ImportKey { .. } => "azworkspace-busy-pageconnect-step",
    };
    cmds.push(Cmd::Out(Out::Job { busy, work }));
}

/// Looks the typed host up. What was known of another one is gone, and the answer to an older question goes nowhere.
fn find(st: &mut ConnectUi, cmds: &mut Vec<Cmd>) {
    match clean_host(&st.drafts.host) {
        Ok(host) => {
            st.found = None;
            st.way = None;
            st.access = Access::NotLooked;
            st.servers = Servers::NotAsked;
            st.dc = None;
            st.can_sign = false;
            st.dc_url = None;
            st.flow += 1;
            st.doing = Doing::Finding;
            cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-pageconnect-find", work: Work::Find { host } }));
        }
        Err(words) => cmds.push(Cmd::Notice(Some(words))),
    }
}

/// Asks the servers of the target. The answer to an older question goes nowhere.
fn ask_servers(st: &mut ConnectUi, model: &Workspace, then: Then, cmds: &mut Vec<Cmd>) {
    st.servers = Servers::NotAsked;
    st.doing = Doing::Nothing;
    let Some(target) = st.target.as_ref().filter(|_| st.found.is_some()) else { return };
    let Some((serve, _)) = serve_of(model, target) else { return };
    let proxies = proxies_of(model, target);
    if proxies.is_empty() {
        return;
    }
    st.flow += 1;
    st.doing = Doing::Asking(then);
    cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-pageconnect-servers", work: Work::Servers { proxies, serve, host: st.looked.clone() } }));
}

/// The update that "Update servers" asked for: it is at these steps, or over (`run`: what `ws_fleet` holds). Then the servers are asked again,
/// and the flow goes on when nothing is missing.
pub(crate) fn servers_moved(st: &mut ConnectUi, model: &Workspace, run: Option<&Run>) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    let Doing::Updating { group, steps } = &mut st.doing else { return cmds };
    match run.filter(|run| run.running && run.network == *group) {
        Some(run) => steps.clone_from(&run.steps),
        None => ask_servers(st, model, Then::Connect, &mut cmds),
    }
    cmds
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
        st.registration = None;
    }
    if at <= index(Step::Records) {
        st.records = None;
    }
    st.next_at = None;
    let zone_name = st.found.as_ref().map(|found| found.zone.clone()).unwrap_or_default();
    let work = match step {
        Step::Token => Work::Token { plan, way, zone: zone_name, token: st.token.clone(), from: st.from },
        Step::Records => match st.zone.clone() {
            Some(zone) => Work::Records { plan, way, zone, token: st.token.clone(), dc: st.dc.as_ref().map(|d| d.discovery.clone()) },
            None => return run_from(st, f, Step::Token, cmds),
        },
        Step::Resolves => {
            st.since = f.now;
            st.missing.clear();
            Work::Resolves { plan, since: f.now, now: f.now }
        }
        Step::Registered => {
            let points = match &st.servers {
                Servers::Ready(SiteThere::NotThere) => Points::of_text(&st.drafts.source),
                Servers::Ready(SiteThere::There | SiteThere::Silent(_)) | Servers::NotAsked | Servers::NotReady(_) => None,
            };
            Work::Registered { serve, host: plan.host.clone(), points }
        }
        Step::Certificate => Work::Certificate { serve, plan, token: st.token.clone(), yes: st.yes.clone() },
    };
    st.rows[at] = Row::Running;
    job(st, work, cmds);
}

/// "Connect": the plan is made from what the sheet holds, and the first step runs.
fn start(st: &mut ConnectUi, model: &Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) {
    let Some(page) = st.page.clone().filter(|_| st.idle()) else { return };
    if let Some(what) = lacks(st, model) {
        cmds.push(Cmd::Notice(Some(Words::new(what.words()))));
        return;
    }
    let (Some(found), Some((serve, addresses))) = (st.found.clone(), st.target.as_ref().and_then(|target| serve_of(model, target))) else { return };
    let way = st.way.unwrap_or(found.way);
    if let Some(name) = st.target.as_ref().and_then(|target| without_address(model, target)) {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pageconnect-no-address").arg("name", name))));
        return;
    }
    let plan = match Plan::new(&st.drafts.host, &addresses) {
        Ok(plan) => plan,
        Err(words) => {
            cmds.push(Cmd::Notice(Some(words)));
            return;
        }
    };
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
    let (token, from) = match (way, token_of(&st.drafts.token), &st.access) {
        (Way::Cloudflare, Ok(typed), _) => (Some(Secret::new(typed)), TokenFrom::Field),
        (Way::Cloudflare, Err(TokenText::NotAToken), _) => {
            cmds.push(Cmd::Notice(Some(Words::new("azworkspace-cf-token-shape"))));
            return;
        }
        (Way::Cloudflare, Err(TokenText::Empty), Access::Token(saved)) => (Some(saved.clone()), TokenFrom::Keychain),
        (Way::Cloudflare, Err(TokenText::Empty), Access::NotLooked | Access::Missing | Access::Silent(_) | Access::Key) | (Way::Provider(_) | Way::DomainConnect | Way::Manual, _, _) => (None, TokenFrom::Keychain),
    };
    st.token = token;
    st.from = from;
    st.kept = Kept::AsBefore;
    st.way = Some(way);
    st.rows = Default::default();
    st.zone = None;
    st.dc_url = None;
    st.flow += 1;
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
    st.yes = Yes::default();
    cmds.push(Cmd::Unfocus);
    cmds.push(Cmd::Notice(None));
    cmds.push(Cmd::Open(ConnectSheet::Progress { page }));
    run_from(st, f, Step::Token, cmds);
}

/// What a yes to the red row of `step` takes away.
fn gone_with(st: &ConnectUi, step: Step) -> Goes {
    match &st.rows[index(step)] {
        Row::Failed(stop) => stop.goes.clone(),
        Row::Waiting | Row::Running | Row::Done | Row::Skipped => Goes::Nothing,
    }
}

/// Back to the first sheet, which asks for what the red row lacks.
fn back(st: &ConnectUi, cmds: &mut Vec<Cmd>) {
    if let Some(page) = st.page.clone() {
        cmds.push(Cmd::Unfocus);
        cmds.push(Cmd::Notice(None));
        cmds.push(Cmd::Open(ConnectSheet::Setup { page }));
    }
}

/// The servers and the host of a page that is served by azproxy at an address.
pub(crate) fn served(model: &Workspace, page: &str) -> Option<(Serve, String)> {
    let target = target_of_page(model, page)?;
    let page = model.page(page).filter(|page| page.mode == PageMode::Proxy && !page.address.is_empty())?;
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
            cmds.push(Cmd::Open(ConnectSheet::Setup { page }));
            // a page that has an address: nobody has to press anything to see what is missing
            if clean_host(&st.drafts.host).is_ok() {
                find(st, &mut cmds);
            }
        }
        ConnectAct::Find => {
            match st.doing {
                // an update that runs goes on without this sheet
                Doing::Nothing | Doing::Finding | Doing::Asking(_) | Doing::Updating { .. } => {
                    cmds.push(Cmd::Notice(None));
                    find(st, &mut cmds);
                }
                Doing::Working => cmds.push(Cmd::Notice(Some(Words::new("azworkspace-busy")))),
            }
        }
        ConnectAct::Choose(which) => st.choosing = if st.choosing == which { Choosing::Nothing } else { which },
        ConnectAct::Way(way) => st.way = Some(way),
        ConnectAct::Target(target) => match st.doing {
            Doing::Nothing | Doing::Asking(_) => {
                st.target = Some(target);
                ask_servers(st, model, Then::Wait, &mut cmds);
            }
            // the servers are asked when the provider was found
            Doing::Finding => st.target = Some(target),
            Doing::Updating { .. } | Doing::Working => cmds.push(Cmd::Notice(Some(Words::new("azworkspace-busy")))),
        },
        ConnectAct::AskServers => {
            if st.idle() {
                cmds.push(Cmd::Notice(None));
                ask_servers(st, model, Then::Wait, &mut cmds);
            }
        }
        ConnectAct::UpdateServers => {
            if let (true, Some(target)) = (st.idle(), &st.target) {
                cmds.push(Cmd::Notice(None));
                let group = group_of(model, target);
                cmds.push(Cmd::Out(Out::Update { proxies: updated_with(model, target, &group), group }));
            }
        }
        ConnectAct::NewToken => {
            st.access = Access::Missing;
            st.token = None;
            st.drafts.token = Zeroizing::new(String::new());
            back(st, &mut cmds);
        }
        ConnectAct::NameSource => {
            st.servers = Servers::Ready(SiteThere::NotThere);
            back(st, &mut cmds);
        }
        ConnectAct::Start => start(st, model, f, &mut cmds),
        ConnectAct::Again(step) => {
            if st.idle() {
                run_from(st, f, step, &mut cmds);
            }
        }
        // each yes is about what its red row shows, and about nothing else
        ConnectAct::Replace => {
            if st.idle() {
                // a row that only saw the wrong address in DNS lists no record: the records step looks, and asks when there is one
                let given_up = match gone_with(st, Step::Records) {
                    Goes::Records(records) => records,
                    Goes::Nothing | Goes::Certificates(_) => Vec::new(),
                };
                if let Some(plan) = &mut st.plan {
                    plan.given_up = given_up;
                }
                run_from(st, f, Step::Records, &mut cmds);
            }
        }
        ConnectAct::ReplaceCertificate => {
            if let (true, Goes::Certificates(certificates)) = (st.idle(), gone_with(st, Step::Certificate)) {
                st.yes.replace = certificates;
                run_from(st, f, Step::Certificate, &mut cmds);
            }
        }
        ConnectAct::SendToken => {
            if st.idle() {
                st.yes.keep_token = true;
                run_from(st, f, Step::Certificate, &mut cmds);
            }
        }
        ConnectAct::OpenUpdates => cmds.push(Cmd::Out(Out::OpenUpdates)),
        ConnectAct::StopRenewal { page } => {
            if !f.may_manage_servers(model) {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pages-not-allowed"))));
            } else if let (true, Some((serve, host))) = (st.idle(), served(model, &page)) {
                job(st, Work::StopRenewal { page, serve, host }, &mut cmds);
            }
        }
        ConnectAct::Look { page } => {
            if let (true, Some((serve, host))) = (st.idle(), served(model, &page)) {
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
            if let (true, Some(at), Some(plan)) = (st.idle(), st.next_at, st.plan.clone()) {
                if f.now >= at {
                    st.next_at = None;
                    let since = st.since;
                    job(st, Work::Resolves { plan, since, now: f.now }, &mut cmds);
                }
            }
        }
        ConnectAct::SaveKey => {
            let Some(Way::Provider(id)) = st.way() else { return cmds };
            if !st.idle() {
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
            if !st.idle() {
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
            Some(ConnectSheet::Setup { .. }) if st.host_known() => start(st, model, f, &mut cmds),
            Some(ConnectSheet::Setup { .. }) => return update(st, model, f, sheet, ConnectAct::Find),
            Some(ConnectSheet::Progress { .. }) | None => {}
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
    let was = std::mem::take(&mut st.doing);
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
        Answer::Found { host, result, access, dc, can_sign } => match result {
            Ok(found) => {
                match &access {
                    // the sheet shows no field for what is saved: a text that nobody sees must not count
                    Access::Token(_) => st.drafts.token = Zeroizing::new(String::new()),
                    Access::Key => st.drafts.provider_key = Zeroizing::new(String::new()),
                    Access::NotLooked | Access::Missing | Access::Silent(_) => {}
                }
                st.looked = host;
                st.way = Some(found.way);
                st.found = Some(found);
                st.access = access;
                st.dc = dc;
                st.can_sign = can_sign;
                ask_servers(st, model, Then::Wait, &mut cmds);
            }
            Err(words) => cmds.push(Cmd::Notice(Some(words))),
        },
        Answer::Servers(servers) => {
            st.servers = match servers {
                Servers::NotReady(late) => Servers::NotReady(late.into_iter().map(|(name, why)| (model.proxy_label(&name), why)).collect()),
                Servers::NotAsked => Servers::NotAsked,
                Servers::Ready(site) => Servers::Ready(site),
            };
            if was == Doing::Asking(Then::Connect) && lacks(st, model).is_none() {
                start(st, model, f, &mut cmds);
            }
        }
        Answer::Token(Ok((zone, kept))) => {
            st.rows[index(Step::Token)] = Row::Done;
            st.zone = Some(zone);
            // it is in the keychain now: the field is empty, and the next flow does not ask
            if kept == Kept::Saved {
                st.from = TokenFrom::Keychain;
                st.access = st.token.clone().map_or(Access::Missing, Access::Token);
                st.drafts.token = Zeroizing::new(String::new());
            }
            st.kept = kept;
            run_from(st, f, Step::Records, &mut cmds);
        }
        Answer::Records(Ok(done)) => {
            st.rows[index(Step::Records)] = Row::Done;
            st.records = Some(done);
            run_from(st, f, Step::Resolves, &mut cmds);
        }
        Answer::DcLink(Ok(url)) => {
            st.dc_url = Some(url.clone());
            st.rows[index(Step::Records)] = Row::Running;
            match site_of(&url) {
                PageSite::Known(_) => cmds.push(Cmd::Out(Out::OpenUrl(url))),
                // the row names the host, and the button beside it opens the page
                PageSite::Other(_) => {}
            }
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
            st.registration = Some(registration);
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
            st.access = Access::Key;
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
