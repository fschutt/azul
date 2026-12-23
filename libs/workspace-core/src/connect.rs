//! "Connect an address" on the Pages page: a host name in a zone at Cloudflare is pointed at the servers of a network, and the
//! page gets its certificate. The steps, in this order:
//!
//! 1. [`Step::Token`]: the token is active, sees the zone of the host and may change its DNS records ([`Connector::token`]).
//! 2. [`Step::Records`]: the address records of the host, one per server, not proxied, TTL 300 ([`Connector::records`]). A
//!    record of somebody else at the host (another address, an alias, or one behind Cloudflare's proxy, the orange cloud) is
//!    replaced only when the person said so ([`Plan::replace`]); records of Azlin with an address that is no server any more go.
//! 3. [`Step::Resolves`]: DNS answers with exactly those addresses ([`resolves`]); asked again until [`RESOLVE_WAIT_SECONDS`].
//! 4. [`Step::Registered`]: azproxy takes the site (`deploy LINK|FOLDER --site HOST --network NET`, [`deploy_args`]), unless the
//!    machines serve it already.
//! 5. [`Step::Certificate`]: the proof over HTTP when port 80 of the servers is reached, else the DNS proof with the same token
//!    ([`proof_for`], [`cert_args`]). The servers renew it by themselves; for the DNS proof they keep the token, in a file that only
//!    their service reads. So the step stops and asks before a token goes there ([`ConnectFix::SendToken`]), whatever the reason of
//!    the HTTP proof was, and [`ConnectBackend::stop_renewal`] takes it away again. The step is done
//!    when every server shows a certificate that browsers trust and that it renews ([`CertKind::Kept`]): what a server says of
//!    itself is not enough, because one that holds a file of a person says "serving" too.
//!
//! Before all of it the versions of the servers are looked at: a server below [`LEAST_AZPROXY`] orders no certificate over DNS.
//!
//! Every stop carries the fix the sheet shows ([`ConnectFix`]). Nothing here sleeps or keeps the token: the caller holds both.
//!
//! Before the steps, [`find_provider`] reads the name servers of the host's zone and says which way the records are
//! written ([`Way`]): with a Cloudflare token, with the saved key of another provider ([`provider_records`]), or by the
//! person from the rows of [`manual_rows`]. Steps 4 and 5 go through a [`ConnectBackend`], so this crate never calls azproxy:
//! the app holds the real one, the tests and the sample run hold `connect_fake::FakeConnect`.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::{
    cf_access::{check_token, Inactive, Right, TokenCheck, ZoneSeen, RIGHT_DNS_EDIT, RIGHT_DNS_READ, RIGHT_ZONE_READ},
    cloudflare::{CfRecord, Cloudflare},
    cloudflare_edge::is_cloudflare_edge,
    dns::DnsLookup,
    dns_records::{page_records, verify, ChecklistRow, Expected, State},
    dns_writer::{DnsWriter, Handoff, RowsWriter, Wanted},
    domain_connect::{apply_url, find_zone, page_variables, ApplyRequest, Discovery, Service, SignatureOrder, UrlSigner},
    presets::{dns_host, DnsHost},
    providers::{self, ProviderApi, ProviderId, ProviderRecord},
    stalwart_plan::Secret,
    words::Words,
};

/// How long the app asks DNS again before it says the records do not arrive.
pub const RESOLVE_WAIT_SECONDS: u64 = 600;

/// The seconds between two questions to DNS.
pub const RESOLVE_EVERY_SECONDS: u64 = 15;

/// The oldest azproxy that "Connect" works with. One before it takes no token for the DNS proof.
pub const LEAST_AZPROXY: &str = "0.3.0";

/// Whether a server with this version of azproxy (`0.2.0`, `azproxy 0.2.0`) has to be updated before "Connect".
#[must_use]
pub fn too_old(version: &str) -> bool {
    let version = version.trim();
    crate::fleet::newer(LEAST_AZPROXY, version.strip_prefix("azproxy").unwrap_or(version).trim())
}

/// What a server shows a visitor of the host, and who looks after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CertKind {
    /// Browsers trust it and the server renews it.
    Kept { by: String },
    /// Browsers trust it and nobody renews it: a person put it there.
    ByHand { by: String },
    /// Self-signed, and a person put it there.
    SelfSigned,
    /// Of an authority that browsers do not trust.
    Untrusted { by: String },
    /// The self-signed pair that the server made for itself until there is a certificate.
    StandIn,
    /// The server answers no HTTPS for the host.
    None,
    /// The server holds a certificate that it does not renew, and answers no HTTPS here: nobody can say whose it is.
    NotSeen,
}

/// What a visitor is shown: who issued it, whether it is its own issuer, whether browsers trust it for the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub issuer: String,
    pub own: bool,
    pub trusted: bool,
}

/// The word of azproxy for a site whose server answers with the pair it made for itself.
pub const OWN_PAIR: &str = "self-signed";

/// The word of azproxy for a site that has no certificate at all.
pub const NO_PAIR: &str = "none";

/// What stands in the name of every issuer of the test service of Let's Encrypt.
const TEST_ISSUER: &str = "(STAGING)";

impl CertKind {
    /// The kind, from what a visitor is shown (`None`: no certificate came) and from what the server says of the site: the word
    /// of its state, and whether it renews it. What is shown decides; the server only says who put it there.
    #[must_use]
    pub fn of(shown: Option<&Shown>, state: &str, renews: bool) -> CertKind {
        match shown {
            None if renews || state == OWN_PAIR || state == NO_PAIR => CertKind::None,
            None => CertKind::NotSeen,
            Some(shown) if shown.trusted && renews => CertKind::Kept { by: shown.issuer.clone() },
            Some(shown) if shown.trusted => CertKind::ByHand { by: shown.issuer.clone() },
            Some(_) if state == OWN_PAIR => CertKind::StandIn,
            // what a trial left behind: the server ordered it itself, and the next order puts the real one in its place
            Some(shown) if renews && shown.issuer.contains(TEST_ISSUER) => CertKind::StandIn,
            Some(shown) if shown.own => CertKind::SelfSigned,
            Some(shown) => CertKind::Untrusted { by: shown.issuer.clone() },
        }
    }

    /// Whether it is the file of a person: a server that holds one orders nothing, and it goes only when the person says so.
    #[must_use]
    pub const fn in_the_way(&self) -> bool {
        matches!(self, CertKind::SelfSigned | CertKind::Untrusted { .. } | CertKind::ByHand { .. })
    }

    /// The words for the person.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            CertKind::Kept { by } => Words::new("azworkspace-sitecert-kept").arg("by", by),
            CertKind::ByHand { by } => Words::new("azworkspace-sitecert-by-hand").arg("by", by),
            CertKind::SelfSigned => Words::new("azworkspace-sitecert-self-signed"),
            CertKind::Untrusted { by } => Words::new("azworkspace-sitecert-untrusted").arg("by", by),
            CertKind::StandIn => Words::new("azworkspace-sitecert-stand-in"),
            CertKind::None => Words::new("azworkspace-sitecert-none"),
            CertKind::NotSeen => Words::new("azworkspace-sitecert-not-seen"),
        }
    }
}

/// The most servers one address points at (the most members of an azproxy network).
pub const MOST_ADDRESSES: usize = 15;

/// One step of the flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Step {
    Token,
    Records,
    Resolves,
    Registered,
    Certificate,
}

impl Step {
    pub const ALL: [Step; 5] = [Step::Token, Step::Records, Step::Resolves, Step::Registered, Step::Certificate];

    /// The words of the step's row.
    #[must_use]
    pub fn words(self) -> Words {
        Words::new(match self {
            Step::Token => "azworkspace-connect-step-token",
            Step::Records => "azworkspace-connect-step-records",
            Step::Resolves => "azworkspace-connect-step-resolves",
            Step::Registered => "azworkspace-connect-step-registered",
            Step::Certificate => "azworkspace-connect-step-certificate",
        })
    }
}

/// What the sheet offers when a step stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectFix {
    /// Paste a new token (this one is not active, or Cloudflare refused it).
    NewToken,
    /// The token needs the permissions Zone Read and DNS Edit on the zone.
    TokenPermission,
    /// No zone of the token holds the host: add the domain to Cloudflare first (the move-DNS flow).
    AddZone,
    /// The zone is pending: its name servers are not Cloudflare's yet.
    SwitchNameServers,
    /// Records of somebody else stand at the host: replace them (the person confirms the list).
    ReplaceRecords,
    /// DNS does not answer with the servers yet: wait, or look at the records.
    WaitForDns,
    /// The certificate could not be had over HTTP: use the DNS proof.
    UseDnsProof,
    /// Cloudflare or a server did not answer: try again.
    TryAgain,
    /// This computer has no owner key: import it (into the keychain).
    ImportKey,
    /// The DNS proof would put the token on the servers, where it stays: the person says yes, or opens port 80.
    SendToken,
    /// A server holds a certificate of a person: replace it (the person says so).
    ReplaceCertificate,
    /// The machines do not have the site: name the folder, file or link it comes from.
    NameSource,
}

impl ConnectFix {
    #[must_use]
    pub fn words(self) -> Words {
        Words::new(match self {
            ConnectFix::NewToken => "azworkspace-connect-fix-new-token",
            ConnectFix::TokenPermission => "azworkspace-connect-fix-token-permission",
            ConnectFix::AddZone => "azworkspace-connect-fix-add-zone",
            ConnectFix::SwitchNameServers => "azworkspace-connect-fix-name-servers",
            ConnectFix::ReplaceRecords => "azworkspace-connect-fix-replace",
            ConnectFix::WaitForDns => "azworkspace-connect-fix-wait-dns",
            ConnectFix::UseDnsProof => "azworkspace-connect-fix-dns-proof",
            ConnectFix::TryAgain => "azworkspace-connect-fix-try-again",
            ConnectFix::ImportKey => "azworkspace-connect-fix-import-key",
            ConnectFix::SendToken => "azworkspace-connect-fix-send-token",
            ConnectFix::ReplaceCertificate => "azworkspace-connect-fix-replace-certificate",
            ConnectFix::NameSource => "azworkspace-connect-fix-name-source",
        })
    }
}

/// Why a step stopped, and what fixes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stop {
    pub step: Step,
    pub words: Words,
    pub fix: ConnectFix,
    /// What a yes to the fix takes away.
    pub goes: Goes,
}

/// What is lost when the person says yes. The yes is about exactly this: what comes to light later is asked for anew.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Goes {
    #[default]
    Nothing,
    /// With [`ConnectFix::ReplaceRecords`]: the DNS records of somebody else at the host.
    Records(Vec<OldRecord>),
    /// With [`ConnectFix::ReplaceCertificate`]: the certificates of a person, by the name of the machine.
    Certificates(Vec<(String, CertKind)>),
}

/// A DNS record at the host as the person is shown it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OldRecord {
    pub kind: String,
    pub value: String,
    /// Behind the proxy of Cloudflare.
    pub proxied: bool,
}

impl OldRecord {
    fn of(record: &CfRecord) -> OldRecord {
        OldRecord { kind: record.kind.clone(), value: record.content.trim().to_string(), proxied: record.proxied }
    }
}

impl std::fmt::Display for OldRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}{}", self.kind, self.value, if self.proxied { " (proxied)" } else { "" })
    }
}

/// The key of the words a backend answers with when this computer has no owner key: the flow stops and offers the import.
pub const NO_OWNER_KEY: &str = "azworkspace-connect-no-owner-key";

impl Stop {
    #[must_use]
    pub fn new(step: Step, words: Words, fix: ConnectFix) -> Stop {
        Stop { step, words, fix, goes: Goes::Nothing }
    }

    /// A refusal of the backend on `step`: no owner key stops with [`ConnectFix::ImportKey`], anything else with
    /// [`ConnectFix::TryAgain`].
    #[must_use]
    pub fn of_backend(step: Step, words: Words) -> Stop {
        let fix = if words.key == NO_OWNER_KEY { ConnectFix::ImportKey } else { ConnectFix::TryAgain };
        Stop::new(step, words, fix)
    }

    /// A refusal of Cloudflare, in the words of the client, with its fix. A refusal of the token stops on the Token row,
    /// whichever step asked (a token without DNS Edit is refused only when the records are written).
    fn of_cloudflare(step: Step, words: Words) -> Stop {
        match words.key.as_str() {
            "azworkspace-cf-token-inactive" => Stop::new(Step::Token, words, ConnectFix::NewToken),
            "azworkspace-cf-token-denied" => Stop::new(Step::Token, words, ConnectFix::TokenPermission),
            _ => Stop::new(step, words, ConnectFix::TryAgain),
        }
    }

    /// A refusal of a provider's API, in the words of the client, with its fix.
    fn of_provider(step: Step, words: Words) -> Stop {
        match words.key.as_str() {
            "azworkspace-prov-key-denied" | "azworkspace-prov-key-unreadable" => Stop::new(Step::Token, words, ConnectFix::NewToken),
            "azworkspace-prov-no-zone" => Stop::new(Step::Token, words, ConnectFix::AddZone),
            _ => Stop::new(step, words, ConnectFix::TryAgain),
        }
    }
}

/// What the person asked for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// The host name: `www.example.org`, or the apex.
    pub host: String,
    /// The addresses of the servers of the network.
    pub addresses: Vec<IpAddr>,
    /// The records of somebody else at the host that the person gave up, as they were shown. Any other one stops the records step.
    pub given_up: Vec<OldRecord>,
}

/// The host name as the steps use it: trimmed, lower case, no final dot, with a dot inside, at most 253 characters, labels of
/// letters, digits and dashes.
///
/// # Errors
///
/// `azworkspace-connect-host-invalid` with the host.
pub fn clean_host(host: &str) -> Result<String, Words> {
    let shown: String = host.trim().chars().take(253).collect();
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let valid = host.contains('.') && host.len() <= 253 && host.split('.').all(|label| !label.is_empty() && label.len() <= 63 && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !label.starts_with('-') && !label.ends_with('-'));
    if valid {
        Ok(host)
    } else {
        Err(Words::new("azworkspace-connect-host-invalid").arg("host", shown))
    }
}

impl Plan {
    /// The plan, checked: a host name with a dot, 1 to [`MOST_ADDRESSES`] addresses, none twice.
    ///
    /// # Errors
    ///
    /// The words that say what is wrong.
    pub fn new(host: &str, addresses: &[IpAddr]) -> Result<Plan, Words> {
        let host = clean_host(host)?;
        if addresses.is_empty() || addresses.len() > MOST_ADDRESSES {
            return Err(Words::new("azworkspace-connect-addresses-count").arg("most", MOST_ADDRESSES));
        }
        let mut seen: Vec<IpAddr> = Vec::new();
        for address in addresses {
            if !seen.contains(address) {
                seen.push(*address);
            }
        }
        Ok(Plan { host, addresses: seen, given_up: Vec::new() })
    }

    /// The records the host must have.
    #[must_use]
    pub fn expected(&self) -> Vec<Expected> {
        page_records(&self.host, &self.addresses.iter().map(ToString::to_string).collect::<Vec<_>>())
    }
}

/// The zone the token sees for the host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneFound {
    pub id: String,
    pub name: String,
}

/// What the records step did, or would do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordsDone {
    /// `A 203.0.113.10`: made now.
    pub created: Vec<String>,
    /// Right already.
    pub kept: Vec<String>,
    /// Taken away: records of Azlin with an old address, and the records of somebody else in [`Plan::given_up`].
    pub deleted: Vec<String>,
}

/// The records of somebody else that stand in the way (they are named in the stop, so the person sees what goes).
#[must_use]
pub fn in_the_way(plan: &Plan, records: &[CfRecord]) -> Vec<CfRecord> {
    at_host(plan, records).filter(|record| !record.is_ours() && !is_wanted(plan, record)).cloned().collect()
}

fn at_host<'p, 'r: 'p>(plan: &'p Plan, records: &'r [CfRecord]) -> impl Iterator<Item = &'r CfRecord> + 'p {
    records.iter().filter(move |record| record.name.eq_ignore_ascii_case(&plan.host) && matches!(record.kind.as_str(), "A" | "AAAA" | "CNAME"))
}

/// A record that is one of the wanted ones as it must be: an address of a server, not behind the proxy.
fn is_wanted(plan: &Plan, record: &CfRecord) -> bool {
    !record.proxied && (record.kind == "A" || record.kind == "AAAA") && record.content.trim().parse::<IpAddr>().is_ok_and(|address| plan.addresses.contains(&address))
}

/// What the records step has to do in a zone.
struct Sorted<'r> {
    /// The records that go.
    going: Vec<&'r CfRecord>,
    /// The records that are missing.
    wanted: Vec<Expected>,
    /// What the person is told when it is done.
    done: RecordsDone,
}

/// Compares the records of the zone with the plan.
///
/// # Errors
///
/// A [`Stop`] that names the records of somebody else in the way, when one of them is not in [`Plan::given_up`].
fn sort_out<'r>(plan: &Plan, records: &'r [CfRecord]) -> Result<Sorted<'r>, Stop> {
    let foreign: Vec<OldRecord> = in_the_way(plan, records).iter().map(OldRecord::of).collect();
    if foreign.iter().any(|record| !plan.given_up.contains(record)) {
        let list: Vec<String> = foreign.iter().map(ToString::to_string).collect();
        let words = Words::new("azworkspace-connect-records-in-the-way").arg("host", &plan.host).arg("records", list.join(", "));
        return Err(Stop { goes: Goes::Records(foreign), ..Stop::new(Step::Records, words, ConnectFix::ReplaceRecords) });
    }
    let (staying, going): (Vec<&CfRecord>, Vec<&CfRecord>) = at_host(plan, records).partition(|record| is_wanted(plan, record));
    let mut done = RecordsDone { deleted: going.iter().map(|record| OldRecord::of(record).to_string()).collect(), ..RecordsDone::default() };
    let mut wanted: Vec<Expected> = Vec::new();
    for record in plan.expected() {
        let label = format!("{} {}", record.kind.label(), record.value);
        let there = staying.iter().any(|have| have.kind == record.kind.label() && have.content.trim().parse::<IpAddr>().ok() == record.value.parse::<IpAddr>().ok());
        if there {
            done.kept.push(label);
        } else {
            done.created.push(label);
            wanted.push(record);
        }
    }
    Ok(Sorted { going, wanted, done })
}

/// The calls of the steps that talk to Cloudflare.
pub struct Connector<'a> {
    cf: &'a Cloudflare<'a>,
}

impl<'a> Connector<'a> {
    #[must_use]
    pub fn new(cf: &'a Cloudflare<'a>) -> Connector<'a> {
        Connector { cf }
    }

    /// Step 1: the token is active, a zone of it holds the host and is active, and it may change the DNS records there. A right that
    /// Cloudflare does not tell counts as there: the records step shows it.
    ///
    /// # Errors
    ///
    /// A [`Stop`] with the fix. A right that is missing is named as Cloudflare names it.
    pub fn token(&self, plan: &Plan) -> Result<ZoneFound, Stop> {
        let stop = |words: Words, fix: ConnectFix| Stop::new(Step::Token, words, fix);
        let lacks = |right: &str| stop(Words::new("azworkspace-connect-token-lacks").arg("right", right), ConnectFix::TokenPermission);
        let zone = match check_token(self.cf, &plan.host).map_err(|words| stop(words, ConnectFix::TryAgain))? {
            TokenCheck::Unknown => return Err(stop(Words::new("azworkspace-connect-token-unknown"), ConnectFix::NewToken)),
            TokenCheck::Inactive(Inactive::Disabled) => return Err(stop(Words::new("azworkspace-connect-token-disabled"), ConnectFix::NewToken)),
            TokenCheck::Inactive(Inactive::Expired) => return Err(stop(Words::new("azworkspace-connect-token-expired"), ConnectFix::NewToken)),
            TokenCheck::Inactive(Inactive::Other) => return Err(stop(Words::new("azworkspace-connect-token-inactive"), ConnectFix::NewToken)),
            TokenCheck::Active { zone: ZoneSeen::NotListed, .. } => {
                return Err(stop(Words::new("azworkspace-connect-not-listed").arg("host", &plan.host).arg("right", RIGHT_ZONE_READ), ConnectFix::AddZone));
            }
            TokenCheck::Active { zone: ZoneSeen::Found { zone, read, change, .. }, .. } => match (read, change) {
                // the right to edit holds the one to read
                (_, Right::No) => return Err(lacks(RIGHT_DNS_EDIT)),
                (Right::No, Right::Yes | Right::NotKnown) => return Err(lacks(RIGHT_DNS_READ)),
                (Right::Yes | Right::NotKnown, Right::Yes | Right::NotKnown) => zone,
            },
        };
        if zone.status != "active" {
            return Err(stop(Words::new("azworkspace-connect-zone-pending").arg("zone", &zone.name).arg("servers", zone.name_servers.join(", ")), ConnectFix::SwitchNameServers));
        }
        Ok(ZoneFound { id: zone.id, name: zone.name })
    }

    /// Step 2: the address records, in one batch. Records of somebody else in the way stop the step until the person gave them up.
    ///
    /// # Errors
    ///
    /// A [`Stop`]: records in the way ([`ConnectFix::ReplaceRecords`], the words name them), or a refusal of Cloudflare.
    pub fn records(&self, plan: &Plan, zone: &ZoneFound) -> Result<RecordsDone, Stop> {
        let records = self.cf.records(&zone.id).map_err(|words| Stop::of_cloudflare(Step::Records, words))?;
        let Sorted { going, wanted, done } = sort_out(plan, &records)?;
        let ids: Vec<String> = going.iter().map(|record| record.id.clone()).collect();
        if !ids.is_empty() || !wanted.is_empty() {
            self.cf.swap_records(&zone.id, &ids, &wanted).map_err(|words| Stop::of_cloudflare(Step::Records, words))?;
        }
        Ok(done)
    }
}

/// What DNS says about the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// Every address of the servers, and no other.
    Done,
    /// Not yet: ask again at this second.
    Again { at: u64, missing: Vec<String> },
}

/// Step 3: DNS answers the host with the addresses of the servers. `since` is the second of the first question.
///
/// # Errors
///
/// A [`Stop`]: an address of Cloudflare's proxy (the orange cloud: the records step replaces it), or no answer after
/// [`RESOLVE_WAIT_SECONDS`].
pub fn resolves(dns: &dyn DnsLookup, plan: &Plan, since: u64, now: u64) -> Result<Resolved, Stop> {
    let mut records = plan.expected();
    verify(dns, &mut records);
    let mut missing = Vec::new();
    for record in &records {
        match &record.state {
            State::Found => {}
            State::Wrong(found) if found.split(',').any(|address| is_cloudflare_edge(address.trim())) => {
                return Err(Stop::new(Step::Resolves, Words::new("azworkspace-connect-orange-cloud").arg("host", &plan.host).arg("found", found), ConnectFix::ReplaceRecords));
            }
            State::Wrong(found) => missing.push(format!("{} {} ({found})", record.kind.label(), record.value)),
            _ => missing.push(format!("{} {}", record.kind.label(), record.value)),
        }
    }
    if missing.is_empty() {
        return Ok(Resolved::Done);
    }
    if now.saturating_sub(since) >= RESOLVE_WAIT_SECONDS {
        return Err(Stop::new(Step::Resolves, Words::new("azworkspace-connect-not-resolving").arg("host", &plan.host).arg("missing", missing.join(", ")).arg("minutes", RESOLVE_WAIT_SECONDS / 60), ConnectFix::WaitForDns));
    }
    Ok(Resolved::Again { at: now + RESOLVE_EVERY_SECONDS, missing })
}

/// Where the address points.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Points {
    /// A public link of a page (`https://drive.azlin.io/l/...#pk=...`).
    Link(String),
    /// A folder or a `.sdt` file on this computer.
    Folder(String),
}

impl Points {
    /// What the person typed: a link of `https://`, else a folder or a file. `None` for an empty text.
    #[must_use]
    pub fn of_text(text: &str) -> Option<Points> {
        let text = text.trim();
        if text.is_empty() {
            None
        } else if text.starts_with("https://") {
            Some(Points::Link(text.to_string()))
        } else {
            Some(Points::Folder(text.to_string()))
        }
    }
}

/// The machines that serve the host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Serve {
    /// Every server of an azproxy network, by the network's name.
    Network(String),
    /// One server with the pages role, by the name its proxy has on this computer.
    Proxy(String),
}

impl Serve {
    /// The flag and its value: `--network NAME` or `--proxy NAME`.
    #[must_use]
    pub fn flag(&self) -> [String; 2] {
        match self {
            Serve::Network(name) => ["--network".to_string(), name.clone()],
            Serve::Proxy(name) => ["--proxy".to_string(), name.clone()],
        }
    }

    /// The name, for the words.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Serve::Network(name) | Serve::Proxy(name) => name,
        }
    }
}

/// Step 4: the arguments of azproxy that register the site on the network (or the one server).
#[must_use]
pub fn deploy_args(points: &Points, host: &str, serve: &Serve) -> Vec<String> {
    let what = match points {
        Points::Link(link) => link.clone(),
        Points::Folder(path) => path.clone(),
    };
    let mut args: Vec<String> = ["deploy", &what, "--site", host].iter().map(ToString::to_string).collect();
    args.extend(serve.flag());
    args
}

/// The proof of the certificate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Proof {
    /// Over HTTP, port 80 of every server: the servers renew it by themselves.
    Http,
    /// A text record at Cloudflare, with the token: the servers keep the token and renew it by themselves.
    Dns,
}

/// Step 5: the HTTP proof when the authority reaches port 80 of the servers, else the DNS proof.
#[must_use]
pub fn proof_for(port_80_reached: bool) -> Proof {
    if port_80_reached {
        Proof::Http
    } else {
        Proof::Dns
    }
}

/// The arguments of azproxy that get the certificate. The DNS proof reads the token on its standard input (`--token -`): the caller
/// hands it over in memory, never as an argument. `replace` orders a new one whatever file is there: without it a server that holds
/// any certificate file orders nothing.
#[must_use]
pub fn cert_args(host: &str, serve: &Serve, proof: Proof, replace: bool) -> Vec<String> {
    let mut args: Vec<String> = ["cert", host, "--acme"].iter().map(ToString::to_string).collect();
    args.extend(serve.flag());
    args.push("--accept-terms".to_string());
    if replace {
        args.push("--renew".to_string());
    }
    if proof == Proof::Dns {
        args.extend(["--dns-01", "cloudflare", "--token", "-"].iter().map(ToString::to_string));
    }
    args
}

/// The same steps at the test service of the authority: [`cert_args`] with `--staging`. What fails there would have failed at the real
/// one, which gives a host five certificates in a week and few tries in an hour.
#[must_use]
pub fn trial_args(host: &str, serve: &Serve, proof: Proof, replace: bool) -> Vec<String> {
    let mut args = cert_args(host, serve, proof, replace);
    args.push("--staging".to_string());
    args
}

/// The keychain entry of the Cloudflare token of one zone: `azworkspace.cloudflare.zone-token.example.org`. A token that
/// sees one zone is kept for that zone, beside the account-wide token of the move-DNS flow (`azworkspace.cloudflare.token`).
#[must_use]
pub fn zone_token_entry(zone: &str) -> String {
    format!("azworkspace.cloudflare.zone-token.{}", zone.trim().trim_end_matches('.').to_ascii_lowercase())
}

/// How the records of the host are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Way {
    /// The app writes them with a Cloudflare token the person pastes.
    Cloudflare,
    /// The app writes them with the saved key of this provider.
    Provider(ProviderId),
    /// The provider's own Domain Connect page writes the records after the person approves them.
    DomainConnect,
    /// The person types them at the provider.
    Manual,
}

/// Who looks after the DNS of the host, and the way the records are written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    /// The zone: the host, or the nearest name up the tree with name servers.
    pub zone: String,
    pub name_servers: Vec<String>,
    /// The provider's name as it writes it (`Cloudflare`, `GoDaddy`); `None` when the name servers belong to no provider we know.
    pub provider: Option<String>,
    pub way: Way,
}

/// Finds the zone of `host` and its provider from the NS records. A provider with a writer of its own gets [`Way::Provider`];
/// one we know without a writer, and an unknown one, get [`Way::Manual`].
///
/// # Errors
///
/// The host is no host name (`azworkspace-connect-host-invalid`), DNS could not be asked, or no zone was found
/// (`azworkspace-connect-no-name-servers`).
pub fn find_provider(dns: &dyn DnsLookup, host: &str) -> Result<Found, Words> {
    let plan_host = clean_host(host)?;
    let (zone, name_servers) = find_zone(dns, &plan_host)?.ok_or_else(|| Words::new("azworkspace-connect-no-name-servers").arg("host", &plan_host))?;
    let (provider, way) = match dns_host(&name_servers) {
        DnsHost::Known(preset) if preset.id == "cloudflare" => (Some(preset.name.to_string()), Way::Cloudflare),
        DnsHost::Known(preset) => (Some(preset.name.to_string()), ProviderId::from_slug(preset.id).map_or(Way::Manual, Way::Provider)),
        DnsHost::Unknown(_) | DnsHost::None => (None, Way::Manual),
    };
    Ok(Found { zone, name_servers, provider, way })
}

/// Step 2 for another provider: the address records through its API with the saved key. Records of somebody else in the way
/// stop the step until the person gave them up; another provider marks no record as ours, so an address of before is asked for too.
///
/// # Errors
///
/// A [`Stop`]: the key or the zone is refused (on the Token row), records in the way, or the provider does not answer.
pub fn provider_records(api: &dyn ProviderApi, plan: &Plan, zone: &str) -> Result<RecordsDone, Stop> {
    let refused = |words: Words| Stop::of_provider(Step::Records, words);
    let zone = zone.trim().trim_end_matches('.').to_ascii_lowercase();
    api.check(&zone).map_err(refused)?;
    let existing = api.records(&zone).map_err(refused)?;
    let records: Vec<CfRecord> = existing.iter().map(ProviderRecord::to_cf).collect();
    let Sorted { going, wanted, done } = sort_out(plan, &records)?;
    let removals: Vec<&ProviderRecord> = existing.iter().filter(|record| going.iter().any(|gone| gone.id == record.id)).collect();
    providers::swap(api, &zone, removals, &wanted).map_err(refused)?;
    Ok(done)
}

/// Step 1 for another provider: the saved key works and the account holds the zone.
///
/// # Errors
///
/// A [`Stop`] on the Token row: the key is refused ([`ConnectFix::NewToken`]), the zone is not in the account
/// ([`ConnectFix::AddZone`]), or the provider does not answer.
pub fn provider_token(api: &dyn ProviderApi, zone: &str) -> Result<ZoneFound, Stop> {
    api.check(zone).map_err(|words| Stop::of_provider(Step::Token, words))?;
    Ok(ZoneFound { id: String::new(), name: zone.to_string() })
}

/// Builds the signed Domain Connect apply link for pointing `host` at 1 or 2 IPv4 server `addresses`.
///
/// # Errors
///
/// Refuses non-IPv4 addresses, zero or more than two servers, a `service` that does not match the
/// address count, a host outside `dc.zone`, a provider without a synchronous UX page, a missing
/// signer, or a signer error.
pub fn dc_apply_link(dc: &Discovery, service: Service, host: &str, addresses: &[IpAddr], signer: Option<&dyn UrlSigner>) -> Result<String, Words> {
    let settings = dc.settings.as_ref().ok_or_else(|| Words::new("azworkspace-dc-no-sync"))?;
    let ips: Vec<String> = addresses.iter().map(ToString::to_string).collect();
    let (matched, variables) = page_variables(&ips)?;
    if matched != service {
        return Err(Words::new("azworkspace-dc-variables-missing").arg("what", "ip"));
    }
    let clean = clean_host(host)?;
    let zone = dc.zone.trim().trim_end_matches('.').to_ascii_lowercase();
    let rel_host = if clean == zone {
        None
    } else {
        let suffix = format!(".{zone}");
        let Some(sub) = clean.strip_suffix(&suffix).filter(|h| !h.is_empty()) else {
            return Err(Words::new("azworkspace-connect-host-invalid").arg("host", clean));
        };
        Some(sub)
    };
    let request = ApplyRequest { settings, service, zone: &zone, host: rel_host, variables: &variables, groups: None, state: None, order: SignatureOrder::default() };
    apply_url(&request, signer)
}

/// Step 2 by hand: the rows the person types at the provider, and the same as zone-file text to copy.
#[must_use]
pub fn manual_rows(plan: &Plan, zone: &str) -> (Vec<ChecklistRow>, String) {
    let wanted = Wanted::page(zone, &plan.host, &plan.addresses.iter().map(ToString::to_string).collect::<Vec<_>>());
    match RowsWriter.write(&wanted) {
        Ok(report) => match report.handoff {
            Handoff::CopyRows { rows, zone_text } => (rows, zone_text),
            Handoff::Nothing | Handoff::OpenLink(_) => (Vec::new(), String::new()),
        },
        Err(_) => (Vec::new(), String::new()),
    }
}

/// Steps 4 and 5 on the machines: azproxy in the app, a stand-in in the tests and the sample run. A call blocks: only a job
/// makes it. The token of the DNS proof goes to the machines over SSH and stays there, so that they renew the certificate; on this
/// computer it is handed over in memory.
pub trait ConnectBackend: Send + Sync {
    /// Whether this is the stand-in.
    fn is_sample(&self) -> bool;

    /// Whether the machines of `serve` already serve a site for `host`.
    ///
    /// # Errors
    ///
    /// The words of what failed (the machines could not be asked).
    fn serves(&self, serve: &Serve, host: &str) -> Result<bool, Words>;

    /// Registers the site of `host` on the machines of `serve`, with the content of `points`.
    ///
    /// # Errors
    ///
    /// The words of what failed.
    fn register(&self, serve: &Serve, host: &str, points: &Points) -> Result<(), Words>;

    /// Gets the certificate of `host` with `proof`; the DNS proof needs `token`, and every machine keeps it.
    ///
    /// # Errors
    ///
    /// The words of what failed.
    fn certificate(&self, serve: &Serve, host: &str, proof: Proof, token: Option<&Secret>, replace: bool) -> Result<(), Words>;

    /// The way to the certificate, tried at the test service of the authority: the same steps, and a certificate that no browser trusts.
    /// The real one takes its place with the next [`ConnectBackend::certificate`].
    ///
    /// # Errors
    ///
    /// As [`ConnectBackend::certificate`].
    fn trial(&self, serve: &Serve, host: &str, proof: Proof, token: Option<&Secret>, replace: bool) -> Result<(), Words>;

    /// What every machine of `serve` shows a visitor of `host` now, by the name of the machine.
    ///
    /// # Errors
    ///
    /// The words of what failed (the machines could not be asked).
    fn certificates(&self, serve: &Serve, host: &str) -> Result<Vec<(String, CertKind)>, Words>;

    /// Every machine deletes what it keeps to renew the certificate of `host`, the token of the DNS proof with it. The certificate
    /// serves until it ends.
    ///
    /// # Errors
    ///
    /// The words of what failed; a machine that did not answer keeps the token.
    fn stop_renewal(&self, serve: &Serve, host: &str) -> Result<(), Words>;

    /// Keeps the owner key `text` (the text of a key file, as pasted) in the keychain: never a file. Answers [`NO_OWNER_KEY`]
    /// no more once it worked.
    ///
    /// # Errors
    ///
    /// The words of what failed (no key, another key is kept already, the keychain refused).
    fn import_owner_key(&self, text: &Secret) -> Result<(), Words>;
}

/// What step 4 did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registration {
    /// The site was registered.
    New,
    /// The machines already served the site: nothing was sent.
    AlreadyServed,
}

/// Step 4 through the backend: skipped when the machines already serve the site. `points` is where the site comes from, when the
/// person named it. When the machines cannot be asked, a site with a source is registered (that call says what is wrong).
///
/// # Errors
///
/// A [`Stop`] on the Registered row: [`ConnectFix::NameSource`] when a machine does not have the site and nobody named a source, else
/// [`Stop::of_backend`].
pub fn register(backend: &dyn ConnectBackend, serve: &Serve, host: &str, points: Option<&Points>) -> Result<Registration, Stop> {
    let refused = |words: Words| Stop::of_backend(Step::Registered, words);
    let points = match (backend.serves(serve, host), points) {
        (Ok(true), _) => return Ok(Registration::AlreadyServed),
        (Ok(false) | Err(_), Some(points)) => points,
        (Ok(false), None) => return Err(Stop::new(Step::Registered, Words::new("azworkspace-connect-site-not-there").arg("host", host).arg("servers", serve.name()), ConnectFix::NameSource)),
        (Err(words), None) => return Err(refused(words)),
    };
    backend.register(serve, host, points).map(|()| Registration::New).map_err(refused)
}

/// The stop for the first machine whose certificate is not one that browsers trust and that it renews; `None` when all are fine.
fn unfinished(kinds: &[(String, CertKind)]) -> Option<Stop> {
    kinds.iter().find(|(_, kind)| kind.in_the_way()).or_else(|| kinds.iter().find(|(_, kind)| !matches!(kind, CertKind::Kept { .. }))).map(|one| stop_at(one, kinds))
}

/// The stop for this machine.
fn stop_at((server, kind): &(String, CertKind), kinds: &[(String, CertKind)]) -> Stop {
    let fix = if kind.in_the_way() { ConnectFix::ReplaceCertificate } else { ConnectFix::TryAgain };
    let key = match kind {
        CertKind::SelfSigned => "azworkspace-connect-cert-self-signed",
        CertKind::Untrusted { .. } => "azworkspace-connect-cert-untrusted",
        CertKind::ByHand { .. } => "azworkspace-connect-cert-by-hand",
        CertKind::StandIn | CertKind::Kept { .. } => "azworkspace-connect-cert-stand-in",
        CertKind::None => "azworkspace-connect-cert-none",
        CertKind::NotSeen => "azworkspace-connect-cert-not-seen",
    };
    let words = Words::new(key).arg("server", server);
    let words = match kind {
        CertKind::Untrusted { by } | CertKind::ByHand { by } => words.arg("by", by),
        CertKind::SelfSigned | CertKind::StandIn | CertKind::Kept { .. } | CertKind::None | CertKind::NotSeen => words,
    };
    let goes = if kind.in_the_way() { Goes::Certificates(kinds.iter().filter(|(_, kind)| kind.in_the_way()).cloned().collect()) } else { Goes::Nothing };
    Stop { goes, ..Stop::new(Step::Certificate, words, fix) }
}

/// The key of the words of a backend for a certificate that has to wait: the weekly limit of the authority, or a server or an
/// authority that cannot be reached now. The request stays on the servers. No other proof changes that.
pub const CERTIFICATE_LATER: &str = "azworkspace-connect-cert-later";

/// The key of the words of a backend for a certificate that was not ordered because the servers have different names in it: a person
/// decides which are right. No other proof changes that, so nobody is asked for a token.
pub const CERTIFICATE_NAMES: &str = "azworkspace-connect-cert-names";

/// What the person said yes to on the Certificate row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Yes {
    /// These certificates of a person go, by the name of the machine. Any other one stops the step.
    pub replace: Vec<(String, CertKind)>,
    /// The machines may keep the token of the DNS proof.
    pub keep_token: bool,
}

/// Step 5 through the backend. A certificate that a person put on a machine stops it before anything is changed, until the person
/// says to replace that one; so does a machine whose certificate nobody can see, because the new one goes to every machine. Every order is tried at the test service of the authority first ([`ConnectBackend::trial`]), so that a mistake
/// costs none of the few real tries; not where visitors see a good certificate now, because they would see the one of the test for a
/// minute. Then the HTTP proof when port 80 was reached; when it fails, or port 80 was not reached, the DNS proof with
/// `token`, and only when the person said that the machines may keep it (`yes.keep_token`). At the end every machine is looked at as a visitor sees it: the step is done only when each
/// one shows a certificate that browsers trust and that it renews. Returns the proof that worked and what each machine shows.
///
/// # Errors
///
/// A [`Stop`] on the Certificate row: [`ConnectFix::ReplaceCertificate`] for a file of a person, [`ConnectFix::ImportKey`] when there
/// is no owner key, [`ConnectFix::UseDnsProof`] when the DNS proof is needed and there is no token, [`ConnectFix::SendToken`] when there
/// is one and nobody was asked yet, else [`ConnectFix::TryAgain`].
pub fn certify(backend: &dyn ConnectBackend, serve: &Serve, host: &str, port_80_reached: bool, token: Option<&Secret>, yes: &Yes) -> Result<(Proof, Vec<(String, CertKind)>), Stop> {
    let refused = |words: Words| Stop::of_backend(Step::Certificate, words);
    let before = backend.certificates(serve, host).map_err(refused)?;
    let in_the_way = before.iter().any(|(_, kind)| kind.in_the_way());
    let asks = |one: &&(String, CertKind)| one.1.in_the_way() && !yes.replace.contains(*one);
    if let Some(one) = before.iter().find(asks).or_else(|| before.iter().find(|(_, kind)| *kind == CertKind::NotSeen)) {
        return Err(stop_at(one, &before));
    }
    let good_now = before.iter().any(|(_, kind)| matches!(kind, CertKind::Kept { .. } | CertKind::ByHand { .. }));
    let order = |proof: Proof, token: Option<&Secret>| {
        if !good_now {
            match backend.trial(serve, host, proof, token, in_the_way) {
                // a test service that is not there or is full says nothing about the way
                Err(words) if words.key != CERTIFICATE_LATER => return Err(words),
                _ => {}
            }
        }
        backend.certificate(serve, host, proof, token, in_the_way)
    };
    let http = if proof_for(port_80_reached) == Proof::Http { Some(order(Proof::Http, None)) } else { None };
    let proof = match http {
        Some(Ok(())) => Proof::Http,
        Some(Err(words)) if [NO_OWNER_KEY, CERTIFICATE_LATER, CERTIFICATE_NAMES].contains(&words.key.as_str()) => return Err(refused(words)),
        failed => {
            let why = failed.and_then(Result::err).unwrap_or_else(|| Words::new("azworkspace-connect-port-80-closed").arg("host", host));
            let Some(token) = token else { return Err(Stop::new(Step::Certificate, why, ConnectFix::UseDnsProof)) };
            if !yes.keep_token {
                return Err(Stop::new(Step::Certificate, why, ConnectFix::SendToken));
            }
            order(Proof::Dns, Some(token)).map_err(refused)?;
            Proof::Dns
        }
    };
    let after = backend.certificates(serve, host).map_err(refused)?;
    match unfinished(&after) {
        Some(stop) => Err(stop),
        None if after.is_empty() => Err(refused(Words::new("azworkspace-connect-cert-none").arg("server", host))),
        None => Ok((proof, after)),
    }
}

#[cfg(test)]
#[path = "connect_test.rs"]
mod tests;
