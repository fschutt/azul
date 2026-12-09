//! "Let Cloudflare look after your DNS" for a domain that was bought somewhere else (design 9.6).
//! The domain stays at its seller. Only the name servers change, and the old lines are copied first.
//!
//! The steps, each one a function of [`Mover`]:
//!
//! 1. [`Mover::start`]: make the zone at Cloudflare (it is "pending") and keep the two name servers
//!    Cloudflare gave it. A zone that is already in the account is reused.
//! 2. [`Mover::scan`]: ask the OLD name servers for the usual names (the apex, `www`, `mail`,
//!    `autoconfig`, `autodiscover`, `_dmarc`, the usual DKIM selectors, the usual SRV names).
//!    [`Mover::add_file`]: a pasted BIND zone file adds what asking cannot find.
//! 3. [`Mover::review`] and [`review_of`]: one table, every old line against what Cloudflare holds.
//!    A row is copied, to copy, different, cannot be copied, or only at Cloudflare.
//! 4. [`Mover::copy`]: the lines that are still to copy go in with Cloudflare's import call, as
//!    "DNS only". What Cloudflare does not take is listed and never retried blindly.
//! 5. [`Mover::dnssec`] and [`ready_to_switch`]: a domain whose parent holds a `DS` record is red,
//!    and "Change the name servers" stays off until it is gone.
//! 6. [`Mover::wait_once`] and [`Mover::wait_until`]: ask the parent for the name servers every
//!    30 seconds; when Cloudflare's appear, ask Cloudflare to check (at most once an hour) and wait
//!    for the zone to be active.
//! 7. [`Mover::verify`]: ask the new name servers directly for every line of the table.
//! 8. [`go_back`]: the old name servers, to put back at the seller. The app never deletes the
//!    Cloudflare zone, and it never touches the old zone.
//!
//! What microdns cannot read (an `SRV` value, a `DS` value) is counted, not read: the scan says "there
//! is an SRV line here that the app cannot read", and the paste box is the way to bring it over.
//! Nothing here sleeps by itself: waiting goes through the [`Pace`] seam, so a test does not wait.
//! No secret is in the session: the token stays in the client, and the saved session holds only names.

use std::{
    collections::BTreeSet,
    net::{IpAddr, SocketAddr},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
    thread,
};

use azul_storage::transport::{HttpReply, Method};
use microdns::RecordType;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    cloudflare::{safe_id, txt_text, zone_of, CfRecord, Cloudflare, Zone},
    dns::{error_words, normalize_name, DnsLookup, Kind, MicroDns},
    dns_records::State,
    limits::cap_text,
    record::{Header, Kind as RecordKind, SUITE_PLAIN},
    timing::Pace,
    words::{Outcome, Words},
    zone_file::{self, SkipReason, ZoneRecord},
    zone_net::{MicroNet, ServerEntry, ZoneNet, MAX_SERVERS},
};

/// The layout of a saved [`MoveSession`].
pub const MOVE_VERSION: u8 = 1;
/// How often the parent zone is asked for the name servers while the user waits, in seconds.
pub const PARENT_EVERY_SECS: u64 = 30;
/// Cloudflare is asked to check the zone at most this often (about once an hour on the free plan).
pub const ACTIVATION_EVERY_SECS: i64 = 3600;
/// The status of the zone is read at most this often while the parent shows the new servers.
pub const ZONE_POLL_EVERY_SECS: i64 = 300;
/// The longest the app waits for a change of name servers: three days.
pub const MAX_WAIT_SECS: u64 = 3 * 86_400;
/// The most lines a session keeps (scanned and pasted, each).
pub const MAX_SESSION_RECORDS: usize = 5000;
/// Lines in one import call. Cloudflare's own limit is not published; a short call is the safe one.
pub const IMPORT_CHUNK_RECORDS: usize = 500;
/// The ending of a Cloudflare name server.
pub const CLOUDFLARE_NS_SUFFIX: &str = ".ns.cloudflare.com";
/// The type number of an SRV record.
pub const SRV_TYPE: u16 = 33;
/// The type number of a DS record.
pub const DS_TYPE: u16 = 43;
/// Worker threads of the scan.
const SCAN_WORKERS: usize = 8;

/// The names under the domain that the scan asks for, besides the apex.
pub static SCAN_NAMES: [&str; 4] = ["www", "mail", "autoconfig", "autodiscover"];
/// The usual DKIM selectors.
pub static DKIM_SELECTORS: [&str; 9] = ["default", "selector1", "selector2", "google", "k1", "s1", "s2", "mail", "dkim"];
/// The usual SRV names (mail clients, calendars, contacts).
pub static SRV_NAMES: [&str; 8] = [
    "_submission._tcp",
    "_submissions._tcp",
    "_imap._tcp",
    "_imaps._tcp",
    "_pop3s._tcp",
    "_autodiscover._tcp",
    "_caldavs._tcp",
    "_carddavs._tcp",
];

static ADDRESS_KINDS: [Kind; 4] = [Kind::A, Kind::Aaaa, Kind::Mx, Kind::Txt];
static TEXT_KINDS: [Kind; 1] = [Kind::Txt];

/// What microdns cannot read, asked as a count.
pub trait ExtraLookup: Send + Sync {
    /// The CAA records at `name`, as `0 issue "letsencrypt.org"`; empty when there are none.
    ///
    /// # Errors
    ///
    /// The name is no domain name, or no server answered.
    fn caa(&self, name: &str) -> Outcome<Vec<String>>;

    /// How many records of the type `type_code` (SRV 33, DS 43) are at `name`. Their value is not read.
    ///
    /// # Errors
    ///
    /// The name is no domain name, or no server answered.
    fn count(&self, name: &str, type_code: u16) -> Outcome<usize>;
}

impl ExtraLookup for MicroDns {
    fn caa(&self, name: &str) -> Outcome<Vec<String>> {
        let name = normalize_name(name, &self.limits)?;
        match self.resolver().lookup(&name, RecordType::CAA) {
            Ok(found) => {
                let mut values = found.values();
                values.truncate(self.limits.dns_records_per_answer);
                Ok(values)
            }
            Err(error) if error.is_missing() => Ok(Vec::new()),
            Err(error) => Err(error_words(&error, &name, &self.servers.join(", "))),
        }
    }

    fn count(&self, name: &str, type_code: u16) -> Outcome<usize> {
        let name = normalize_name(name, &self.limits)?;
        match self.resolver().lookup(&name, RecordType::Other(type_code)) {
            Ok(found) => Ok(found.records.len()),
            Err(error) if error.is_missing() => Ok(0),
            Err(error) => Err(error_words(&error, &name, &self.servers.join(", "))),
        }
    }
}

/// The network of the move: the zone net, and what it needs beyond it.
pub trait MoveNet: ZoneNet {
    /// The same as `ZoneNet::ask`, for the records [`ExtraLookup`] reads.
    fn ask_more(&self, addresses: &[SocketAddr], recursion: bool) -> Box<dyn ExtraLookup>;

    /// The addresses of name servers that are only named (the two servers Cloudflare gave the zone).
    /// A name that has no address comes back with an empty list.
    fn resolve_servers(&self, hosts: &[String]) -> Vec<ServerEntry>;
}

impl MoveNet for MicroNet {
    fn ask_more(&self, addresses: &[SocketAddr], recursion: bool) -> Box<dyn ExtraLookup> {
        Box::new(MicroDns { servers: addresses.iter().map(SocketAddr::to_string).collect(), recursion, ..self.resolver.clone() })
    }

    fn resolve_servers(&self, hosts: &[String]) -> Vec<ServerEntry> {
        let resolver = MicroDns { recursion: true, ..self.resolver.clone() };
        hosts
            .iter()
            .take(MAX_SERVERS)
            .map(|host| {
                let mut addresses = Vec::new();
                for kind in [Kind::A, Kind::Aaaa] {
                    for value in resolver.lookup(host, kind).unwrap_or_default() {
                        if let Ok(ip) = value.parse::<IpAddr>() {
                            addresses.push(SocketAddr::new(ip, self.port.unwrap_or(53)));
                        }
                    }
                }
                ServerEntry { host: host.clone(), addresses }
            })
            .collect()
    }
}

/// Where the user is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Step {
    /// The zone is made; the old lines are being found and copied.
    Copy,
    /// The user looks at the table.
    Review,
    /// The user changes the name servers at the seller.
    NameServers,
    /// The app waits for the change.
    Wait,
    /// The zone is active; the new servers are asked for every line.
    Verify,
    /// Done.
    Done,
    /// The user went back to the old name servers.
    GoneBack,
}

/// Why a line cannot be copied.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CannotWhy {
    /// A redirect of the old provider: at Cloudflare it is a redirect rule.
    Redirect,
    /// A DNSSEC record: Cloudflare makes its own.
    Dnssec,
    /// A type the app does not read.
    UnknownType(String),
    /// A directive of the file that is never followed.
    Directive(String),
    /// A class other than IN.
    Class,
    /// A name that is not in the zone.
    OutOfZone,
    /// A line that did not parse.
    BadLine,
    /// The scan saw the line (an SRV record) and cannot read its value.
    Unreadable,
    /// Cloudflare did not take the line when it was imported.
    Refused,
}

impl CannotWhy {
    /// The sentence that says it.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            CannotWhy::Redirect => Words::new("azworkspace-move-cannot-redirect"),
            CannotWhy::Dnssec => Words::new("azworkspace-move-cannot-dnssec"),
            CannotWhy::UnknownType(kind) => Words::new("azworkspace-move-cannot-type").arg("type", kind),
            CannotWhy::Directive(name) => Words::new("azworkspace-move-cannot-directive").arg("name", name),
            CannotWhy::Class => Words::new("azworkspace-move-cannot-class"),
            CannotWhy::OutOfZone => Words::new("azworkspace-move-cannot-outside"),
            CannotWhy::BadLine => Words::new("azworkspace-move-cannot-badline"),
            CannotWhy::Unreadable => Words::new("azworkspace-move-cannot-unreadable"),
            CannotWhy::Refused => Words::new("azworkspace-move-cannot-refused"),
        }
    }
}

/// A line that cannot be copied, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CannotCopy {
    pub name: String,
    pub kind: String,
    pub why: CannotWhy,
    /// The line of the pasted file; `None` for a line the scan saw.
    pub line: Option<usize>,
}

/// One move, saved between runs. It holds names and lines only, never a token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveSession {
    pub header: Header,
    pub domain: String,
    pub account_id: String,
    pub zone_id: String,
    /// `pending` or `active`, as Cloudflare last said.
    pub zone_status: String,
    /// The two name servers of the Cloudflare zone.
    pub new_name_servers: Vec<String>,
    /// The name servers of the domain before the move: where "go back" goes.
    pub old_name_servers: Vec<String>,
    pub step: Step,
    /// The lines the scan found at the old name servers.
    pub found: Vec<ZoneRecord>,
    /// The lines of the pasted zone file.
    pub pasted: Vec<ZoneRecord>,
    pub cannot: Vec<CannotCopy>,
    /// Lines that Cloudflare did not take at the last import.
    pub refused: Vec<ZoneRecord>,
    pub started_at: i64,
    /// When the user said "I changed them".
    pub switched_at: Option<i64>,
    pub last_activation_check: Option<i64>,
    pub last_zone_poll: Option<i64>,
}

impl MoveSession {
    /// The session as bytes to save.
    ///
    /// # Errors
    ///
    /// `azworkspace-move-session-write`.
    pub fn to_bytes(&self) -> Outcome<Vec<u8>> {
        serde_json::to_vec_pretty(self).map_err(|_| Words::new("azworkspace-move-session-write"))
    }

    /// A saved session. A file that is not one, or is of a newer layout, is refused.
    ///
    /// # Errors
    ///
    /// `azworkspace-move-session-unreadable`.
    pub fn from_bytes(bytes: &[u8]) -> Outcome<MoveSession> {
        let unreadable = || Words::new("azworkspace-move-session-unreadable");
        let session: MoveSession = serde_json::from_slice(bytes).map_err(|_| unreadable())?;
        session.header.accepted(RecordKind::File, MOVE_VERSION, &[SUITE_PLAIN]).map_err(|_| unreadable())?;
        Ok(session)
    }

    /// Every old line: the scan's and the pasted file's, the file's first (it has the TTL), once each.
    #[must_use]
    pub fn old_lines(&self) -> Vec<ZoneRecord> {
        let mut seen: BTreeSet<(String, String, String)> = BTreeSet::new();
        let mut out = Vec::new();
        for record in self.pasted.iter().chain(&self.found) {
            if seen.insert((record.name.clone(), record.kind.clone(), canon(&record.kind, &record.value))) {
                out.push(record.clone());
            }
        }
        out
    }
}

/// What the scan did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanReport {
    /// Lines found.
    pub found: usize,
    /// SRV lines that were seen and cannot be read.
    pub unreadable: usize,
    /// Questions that got no answer.
    pub could_not_ask: usize,
    /// The old name servers had no address, so the public resolvers were asked.
    pub via_resolvers: bool,
}

/// What a pasted file did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileReport {
    /// Lines of the file that are kept.
    pub lines: usize,
    /// Lines that cannot be copied.
    pub cannot: usize,
    /// A cap was reached (the text was cut, or the list).
    pub cap: Option<Words>,
}

/// What an import did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyReport {
    /// Lines sent.
    pub sent: usize,
    /// Lines Cloudflare says it added.
    pub added: usize,
    /// Lines that are still not at Cloudflare afterwards.
    pub refused: usize,
}

/// What the table says about one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowState {
    /// Cloudflare holds it.
    Copied,
    /// Cloudflare does not hold it yet; the import takes it.
    ToCopy,
    /// Cloudflare holds another value at this name, and the import leaves it alone.
    Different,
    /// It cannot be copied.
    CannotCopy,
    /// Cloudflare holds it, and the app did not find it at the old servers.
    OnlyCloudflare,
}

impl RowState {
    /// The key of the word for the state.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            RowState::Copied => "azworkspace-move-state-copied",
            RowState::ToCopy => "azworkspace-move-state-to-copy",
            RowState::Different => "azworkspace-move-state-different",
            RowState::CannotCopy => "azworkspace-move-state-cannot",
            RowState::OnlyCloudflare => "azworkspace-move-state-only-cloudflare",
        }
    }
}

/// One row of the table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The whole name.
    pub name: String,
    pub kind: String,
    /// The old value; empty for a line only Cloudflare holds.
    pub old: String,
    /// What Cloudflare holds at this name and type (as text).
    pub cloudflare: Vec<String>,
    pub state: RowState,
    /// The old line was an ALIAS or ANAME: Cloudflare flattens it as a CNAME.
    pub alias: bool,
    pub why: Option<CannotWhy>,
    /// The old line, for the import.
    pub record: Option<ZoneRecord>,
}

/// The table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Review {
    pub rows: Vec<Row>,
}

impl Review {
    /// How many rows are in `state`.
    #[must_use]
    pub fn count(&self, state: RowState) -> usize {
        self.rows.iter().filter(|row| row.state == state).count()
    }

    /// The rows the import takes.
    #[must_use]
    pub fn to_copy(&self) -> Vec<&Row> {
        self.rows.iter().filter(|row| row.state == RowState::ToCopy).collect()
    }
}

/// What the parent zone says about the name servers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wait {
    /// Only the old name servers.
    Old { seen: Vec<String> },
    /// Some of both.
    Mixed { seen: Vec<String> },
    /// Other name servers than the old ones and Cloudflare's.
    Other { seen: Vec<String> },
    /// Only Cloudflare's. `asked` says whether Cloudflare was asked to check just now.
    New { asked: bool },
    /// The zone is active.
    Active,
    /// The parent could not be asked.
    CouldNotAsk(Words),
    /// Cloudflare could not be asked or refused; the wait goes on.
    Trouble(Words),
}

impl Wait {
    /// The sentence that says it.
    #[must_use]
    pub fn words(&self) -> Words {
        let list = |seen: &[String]| seen.join(", ");
        match self {
            Wait::Old { seen } => Words::new("azworkspace-move-wait-old").arg("servers", list(seen)),
            Wait::Mixed { seen } => Words::new("azworkspace-move-wait-mixed").arg("servers", list(seen)),
            Wait::Other { seen } => Words::new("azworkspace-move-wait-other").arg("servers", list(seen)),
            Wait::New { asked: true } => Words::new("azworkspace-move-wait-new-asked"),
            Wait::New { asked: false } => Words::new("azworkspace-move-wait-new"),
            Wait::Active => Words::new("azworkspace-move-wait-active"),
            Wait::CouldNotAsk(words) | Wait::Trouble(words) => words.clone(),
        }
    }
}

/// What the parent holds about DNSSEC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dnssec {
    /// No DS record at the parent.
    Off,
    /// This many DS records: DNSSEC is on and has to be turned off at the seller first.
    On(usize),
    /// The parent could not be asked.
    Unknown(Words),
}

impl Dnssec {
    /// Whether this stops the change of name servers.
    #[must_use]
    pub fn blocks(&self) -> bool {
        matches!(self, Dnssec::On(_))
    }

    /// The sentence that says it.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            Dnssec::Off => Words::new("azworkspace-move-dnssec-off"),
            Dnssec::On(count) => Words::new("azworkspace-move-dnssec-on").arg("count", count),
            Dnssec::Unknown(words) => Words::new("azworkspace-move-dnssec-unknown").arg("why", &words.key),
        }
    }
}

/// One line asked at the new name servers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyRow {
    pub name: String,
    pub kind: String,
    pub value: String,
    pub state: State,
}

/// The new name servers, asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Verification {
    pub servers: Vec<ServerEntry>,
    pub rows: Vec<VerifyRow>,
}

impl Verification {
    /// Every line is there.
    #[must_use]
    pub fn all_found(&self) -> bool {
        !self.rows.is_empty() && self.rows.iter().all(|row| row.state == State::Found)
    }
}

/// The move of one domain.
pub struct Mover<'a> {
    pub cf: &'a Cloudflare<'a>,
    pub net: &'a dyn MoveNet,
    pub pace: &'a dyn Pace,
}

/// The name servers of a zone as lower-case names without the trailing dot.
fn hosts_of(entries: &[ServerEntry]) -> Vec<String> {
    entries.iter().map(|entry| entry.host.trim_end_matches('.').to_ascii_lowercase()).collect()
}

fn all_cloudflare(hosts: &[String]) -> bool {
    !hosts.is_empty() && hosts.iter().all(|host| host.ends_with(CLOUDFLARE_NS_SUFFIX))
}

fn addresses_of(entries: &[ServerEntry]) -> Vec<SocketAddr> {
    entries.iter().flat_map(|entry| entry.addresses.iter().copied()).collect()
}

/// One question of the scan, or the questions of one name.
struct Task {
    name: String,
    cname_first: bool,
    kinds: &'static [Kind],
    caa: bool,
    srv: bool,
}

#[derive(Default)]
struct TaskResult {
    records: Vec<ZoneRecord>,
    unreadable: Vec<String>,
    asked: usize,
    failed: usize,
}

fn tasks_of(domain: &str) -> Vec<Task> {
    let mut tasks = vec![Task { name: domain.to_string(), cname_first: false, kinds: &ADDRESS_KINDS, caa: true, srv: false }];
    for label in SCAN_NAMES {
        tasks.push(Task { name: format!("{label}.{domain}"), cname_first: true, kinds: &ADDRESS_KINDS, caa: false, srv: false });
    }
    tasks.push(Task { name: format!("_dmarc.{domain}"), cname_first: true, kinds: &TEXT_KINDS, caa: false, srv: false });
    for selector in DKIM_SELECTORS {
        tasks.push(Task { name: format!("{selector}._domainkey.{domain}"), cname_first: true, kinds: &TEXT_KINDS, caa: false, srv: false });
    }
    for service in SRV_NAMES {
        tasks.push(Task { name: format!("{service}.{domain}"), cname_first: false, kinds: &[], caa: false, srv: true });
    }
    tasks
}

fn line_of(name: &str, kind: &str, value: String) -> ZoneRecord {
    ZoneRecord { name: name.to_string(), ttl: None, kind: kind.to_string(), value, alias: false }
}

fn run_task(task: &Task, dns: &dyn DnsLookup, more: &dyn ExtraLookup) -> TaskResult {
    let mut out = TaskResult::default();
    if task.cname_first {
        out.asked += 1;
        match dns.lookup(&task.name, Kind::Cname) {
            Ok(values) if !values.is_empty() => {
                out.records.extend(values.into_iter().map(|value| line_of(&task.name, "CNAME", value)));
                return out;
            }
            Ok(_) => {}
            Err(_) => out.failed += 1,
        }
    }
    for kind in task.kinds {
        out.asked += 1;
        match dns.lookup(&task.name, *kind) {
            Ok(values) => out.records.extend(values.into_iter().map(|value| line_of(&task.name, kind.label(), value))),
            Err(_) => out.failed += 1,
        }
    }
    if task.caa {
        out.asked += 1;
        match more.caa(&task.name) {
            Ok(values) => out.records.extend(values.into_iter().map(|value| line_of(&task.name, "CAA", value))),
            Err(_) => out.failed += 1,
        }
    }
    if task.srv {
        out.asked += 1;
        match more.count(&task.name, SRV_TYPE) {
            Ok(0) => {}
            Ok(_) => out.unreadable.push(task.name.clone()),
            Err(_) => out.failed += 1,
        }
    }
    out
}

/// A value in one form for comparing: the form of the zone file reader, lower case where case does
/// not matter, no trailing dots, one space between the numbers of MX, SRV and CAA.
#[must_use]
pub fn canon(kind: &str, value: &str) -> String {
    let name = |text: &str| text.trim().trim_end_matches('.').to_ascii_lowercase();
    let value = value.trim();
    match kind {
        "A" | "AAAA" => value.parse::<IpAddr>().map_or_else(|_| value.to_ascii_lowercase(), |ip| ip.to_string()),
        "CNAME" | "NS" | "PTR" => name(value),
        "MX" => match value.split_once(char::is_whitespace) {
            Some((priority, host)) => format!("{} {}", priority.trim(), name(host)),
            None => value.to_string(),
        },
        "SRV" => {
            let parts: Vec<&str> = value.split_whitespace().collect();
            match parts.as_slice() {
                [priority, weight, port, target] => format!("{priority} {weight} {port} {}", name(target)),
                _ => value.to_string(),
            }
        }
        "CAA" => {
            let mut parts = value.splitn(3, char::is_whitespace);
            let flags = parts.next().unwrap_or_default();
            let tag = parts.next().unwrap_or_default().to_ascii_lowercase();
            let rest = parts.next().unwrap_or_default().trim().trim_matches('"');
            format!("{flags} {tag} {rest}")
        }
        _ => value.to_string(),
    }
}

/// What Cloudflare holds, in the form of the zone file reader (priority first for MX and SRV, the
/// text of a TXT value without quotes).
#[must_use]
pub fn cloudflare_value(record: &CfRecord) -> String {
    match record.kind.as_str() {
        "MX" | "SRV" => match record.priority {
            Some(priority) => format!("{priority} {}", record.content.trim()),
            None => record.content.trim().to_string(),
        },
        "TXT" => txt_text(&record.content),
        _ => record.content.trim().to_string(),
    }
}

/// A TXT value of which a name holds only one (SPF, DMARC, TLS reports, one DKIM key).
fn exclusive_text(value: &str) -> Option<&'static str> {
    let lower = value.trim_start().to_ascii_lowercase();
    ["v=spf1", "v=dmarc1", "v=tlsrptv1", "v=dkim1"].into_iter().find(|prefix| lower.starts_with(prefix))
}

/// The table: every old line against the lines Cloudflare holds.
///
/// A line is copied when Cloudflare holds the same value. It is different when Cloudflare holds
/// another value where only one fits (a CNAME, or the SPF, DMARC, TLS reports or DKIM text) or only
/// values the old zone does not have. Otherwise it is to copy: a name may hold several values.
#[must_use]
pub fn review_of(session: &MoveSession, cloudflare: &[CfRecord]) -> Review {
    let old = session.old_lines();
    let held: Vec<(String, String, String, &CfRecord)> =
        cloudflare.iter().map(|record| (record.name.clone(), record.kind.clone(), canon(&record.kind, &cloudflare_value(record)), record)).collect();
    let mut rows: Vec<Row> = Vec::new();
    let mut matched: BTreeSet<usize> = BTreeSet::new();
    for line in &old {
        let value = canon(&line.kind, &line.value);
        let same_key: Vec<usize> = held.iter().enumerate().filter(|(_, (name, kind, _, _))| *name == line.name && *kind == line.kind).map(|(i, _)| i).collect();
        let same_value = same_key.iter().copied().find(|i| held[*i].2 == value);
        let shown: Vec<String> = same_key.iter().map(|i| cloudflare_value(held[*i].3)).collect();
        let state = if let Some(index) = same_value {
            matched.insert(index);
            RowState::Copied
        } else if session.refused.iter().any(|r| r.name == line.name && r.kind == line.kind && canon(&r.kind, &r.value) == value) {
            RowState::CannotCopy
        } else if !same_key.is_empty() && is_replacement(line, &same_key, &held, &old) {
            RowState::Different
        } else {
            RowState::ToCopy
        };
        let why = (state == RowState::CannotCopy).then_some(CannotWhy::Refused);
        rows.push(Row { name: line.name.clone(), kind: line.kind.clone(), old: line.value.clone(), cloudflare: shown, state, alias: line.alias, why, record: Some(line.clone()) });
    }
    for cannot in &session.cannot {
        if cannot.why == CannotWhy::Unreadable && (old.iter().any(|l| l.name == cannot.name && l.kind == cannot.kind) || cloudflare.iter().any(|r| r.name == cannot.name && r.kind == cannot.kind)) {
            continue;
        }
        rows.push(Row { name: cannot.name.clone(), kind: cannot.kind.clone(), old: String::new(), cloudflare: Vec::new(), state: RowState::CannotCopy, alias: false, why: Some(cannot.why.clone()), record: None });
    }
    for (index, (name, kind, _, record)) in held.iter().enumerate() {
        if matched.contains(&index) || record.is_ours() {
            continue;
        }
        rows.push(Row { name: name.clone(), kind: kind.clone(), old: String::new(), cloudflare: vec![cloudflare_value(record)], state: RowState::OnlyCloudflare, alias: false, why: None, record: None });
    }
    let depth = |name: &str| name.matches('.').count();
    rows.sort_by(|a, b| {
        (depth(&a.name), &a.name, &a.kind, &a.old).cmp(&(depth(&b.name), &b.name, &b.kind, &b.old))
    });
    Review { rows }
}

/// Whether the values Cloudflare holds at the name of `line` stand in the place of it.
fn is_replacement(line: &ZoneRecord, same_key: &[usize], held: &[(String, String, String, &CfRecord)], old: &[ZoneRecord]) -> bool {
    match line.kind.as_str() {
        "CNAME" => true,
        "TXT" => {
            let Some(prefix) = exclusive_text(&line.value) else { return false };
            same_key.iter().any(|i| exclusive_text(&cloudflare_value(held[*i].3)) == Some(prefix))
        }
        // Cloudflare holds values at this name that the old zone does not have: the zone is another
        // zone's copy, and the app does not add next to them.
        _ => {
            let at_old: BTreeSet<String> = old.iter().filter(|l| l.name == line.name && l.kind == line.kind).map(|l| canon(&l.kind, &l.value)).collect();
            same_key.iter().all(|i| !at_old.contains(&held[*i].2))
        }
    }
}

/// Whether "Change the name servers" may be pressed: DNSSEC is off, and nothing is left to copy.
///
/// # Errors
///
/// `azworkspace-move-dnssec-on` or `azworkspace-move-not-copied`.
pub fn ready_to_switch(review: &Review, dnssec: &Dnssec) -> Outcome<()> {
    if let Dnssec::On(count) = dnssec {
        return Err(Words::new("azworkspace-move-dnssec-on").arg("count", count));
    }
    let left = review.count(RowState::ToCopy);
    if left > 0 {
        return Err(Words::new("azworkspace-move-not-copied").arg("count", left));
    }
    Ok(())
}

/// The old name servers, to put back at the seller. The Cloudflare zone stays where it is.
pub fn go_back(session: &mut MoveSession) -> Vec<String> {
    session.step = Step::GoneBack;
    session.old_name_servers.clone()
}

/// The code of the first error of a Cloudflare answer.
fn error_code(reply: &HttpReply) -> Option<u64> {
    let value: Value = serde_json::from_slice(&reply.body).ok()?;
    value.get("errors")?.as_array()?.first()?.get("code")?.as_u64()
}

/// A form with a zone file and the switch "DNS only", as the import call wants it.
fn import_form(boundary: &str, file: &str) -> Vec<u8> {
    let mut body = String::new();
    body.push_str(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"zone.txt\"\r\nContent-Type: text/plain\r\n\r\n{file}\r\n"));
    body.push_str(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"proxied\"\r\n\r\nfalse\r\n"));
    body.push_str(&format!("--{boundary}--\r\n"));
    body.into_bytes()
}

impl<'a> Mover<'a> {
    /// A mover over a client, a network and a clock.
    #[must_use]
    pub fn new(cf: &'a Cloudflare<'a>, net: &'a dyn MoveNet, pace: &'a dyn Pace) -> Mover<'a> {
        Mover { cf, net, pace }
    }

    /// Makes the zone (or finds it, when it is in the account already) and starts a session.
    ///
    /// # Errors
    ///
    /// The name is no domain, the domain has no name servers, it is at Cloudflare already
    /// (`azworkspace-move-already-cloudflare`), the account id is no id, the token may not make
    /// zones, the zone is at another account (`azworkspace-move-zone-elsewhere`), or Cloudflare
    /// cannot be reached.
    pub fn start(&self, domain: &str, account_id: &str) -> Outcome<MoveSession> {
        let domain = normalize_name(domain, self.cf.limits())?;
        if !domain.contains('.') || domain.starts_with('_') {
            return Err(Words::new("azworkspace-dns-name-invalid").arg("name", &domain));
        }
        let account = safe_id(account_id).map_err(|_| Words::new("azworkspace-reg-account-invalid"))?.to_string();
        let old = hosts_of(&self.net.name_servers(&domain)?);
        if all_cloudflare(&old) {
            return Err(Words::new("azworkspace-move-already-cloudflare").arg("domain", &domain));
        }
        let zone = self.open_zone(&account, &domain)?;
        if zone.name_servers.is_empty() {
            return Err(Words::new("azworkspace-cf-answer-unreadable").arg("status", 0));
        }
        Ok(MoveSession {
            header: Header::plain(RecordKind::File, MOVE_VERSION),
            domain,
            account_id: account,
            zone_id: zone.id,
            zone_status: zone.status,
            new_name_servers: zone.name_servers,
            old_name_servers: old,
            step: Step::Copy,
            found: Vec::new(),
            pasted: Vec::new(),
            cannot: Vec::new(),
            refused: Vec::new(),
            started_at: self.pace.now(),
            switched_at: None,
            last_activation_check: None,
            last_zone_poll: None,
        })
    }

    fn open_zone(&self, account: &str, domain: &str) -> Outcome<Zone> {
        let existing = |this: &Mover<'_>| -> Outcome<Option<Zone>> { Ok(this.cf.zones(Some(domain))?.into_iter().find(|zone| zone.name == domain)) };
        if let Some(zone) = existing(self)? {
            return Ok(zone);
        }
        let body = json!({ "account": { "id": account }, "name": domain, "type": "full" });
        let reply = self.cf.send_raw(Method::Post, "/zones", &[], Some(&body), &[])?;
        match self.cf.read(&reply) {
            Ok(value) => value.get("result").and_then(zone_of).ok_or_else(|| Words::new("azworkspace-cf-answer-unreadable").arg("status", reply.status)),
            // "Zone already exists": made a moment ago, or by another run
            Err(_) if error_code(&reply) == Some(1061) => existing(self)?.ok_or_else(|| Words::new("azworkspace-move-zone-elsewhere").arg("domain", domain)),
            Err(why) => Err(why),
        }
    }

    /// Asks the old name servers for the usual names and keeps what they hold.
    ///
    /// # Errors
    ///
    /// The delegation cannot be read, it is Cloudflare's already (the old servers are gone), or not
    /// one question was answered (`azworkspace-move-scan-failed`).
    pub fn scan(&self, session: &mut MoveSession) -> Outcome<ScanReport> {
        let entries = self.net.name_servers(&session.domain)?;
        if all_cloudflare(&hosts_of(&entries)) {
            return Err(Words::new("azworkspace-move-scan-after-switch").arg("domain", &session.domain));
        }
        let mut addresses = addresses_of(&entries);
        let via_resolvers = addresses.is_empty();
        if via_resolvers {
            addresses = addresses_of(&self.net.public_servers());
        }
        let dns = self.net.ask(&addresses, via_resolvers);
        let more = self.net.ask_more(&addresses, via_resolvers);
        let tasks = tasks_of(&session.domain);
        let results = Mutex::new(Vec::<(usize, TaskResult)>::new());
        let next = AtomicUsize::new(0);
        let work = || loop {
            let index = next.fetch_add(1, Ordering::SeqCst);
            let Some(task) = tasks.get(index) else { return };
            let result = run_task(task, dns.as_ref(), more.as_ref());
            results.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((index, result));
        };
        thread::scope(|scope| {
            for _ in 1..SCAN_WORKERS.min(tasks.len()) {
                let _ = thread::Builder::new().spawn_scoped(scope, work);
            }
            // this thread works too, so a computer that cannot make threads still scans
            work();
        });
        let mut results = results.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
        results.sort_by_key(|(index, _)| *index);
        let (mut asked, mut failed) = (0, 0);
        let mut found = Vec::new();
        let mut unreadable = Vec::new();
        for (_, result) in results {
            asked += result.asked;
            failed += result.failed;
            found.extend(result.records);
            unreadable.extend(result.unreadable);
        }
        if asked > 0 && failed == asked {
            return Err(Words::new("azworkspace-move-scan-failed").arg("domain", &session.domain));
        }
        found.truncate(MAX_SESSION_RECORDS);
        let report = ScanReport { found: found.len(), unreadable: unreadable.len(), could_not_ask: failed, via_resolvers };
        session.found = found;
        session.cannot.retain(|c| c.why != CannotWhy::Unreadable);
        for name in unreadable {
            session.cannot.push(CannotCopy { name, kind: "SRV".to_string(), why: CannotWhy::Unreadable, line: None });
        }
        Ok(report)
    }

    /// Reads a pasted zone file. It takes the place of an earlier paste.
    pub fn add_file(&self, session: &mut MoveSession, text: &str) -> FileReport {
        let parsed = zone_file::parse(text, &session.domain, self.cf.limits());
        let cap = parsed.truncated_words();
        // the old name servers of the file are what "go back" shows, when the lookup gave none
        let mut lines = Vec::new();
        for record in parsed.records {
            if record.kind == "NS" && record.name == session.domain {
                if session.old_name_servers.is_empty() {
                    session.old_name_servers.push(record.value.clone());
                }
                continue;
            }
            lines.push(record);
        }
        lines.truncate(MAX_SESSION_RECORDS);
        session.cannot.retain(|c| c.line.is_none());
        let mut cannot = 0;
        for skipped in parsed.skipped {
            let why = match skipped.reason {
                SkipReason::Soa => continue,
                SkipReason::Dnssec => CannotWhy::Dnssec,
                SkipReason::Redirect => CannotWhy::Redirect,
                SkipReason::UnknownType(kind) => CannotWhy::UnknownType(kind),
                SkipReason::Directive(name) => CannotWhy::Directive(name),
                SkipReason::Class => CannotWhy::Class,
                SkipReason::OutOfZone => CannotWhy::OutOfZone,
                SkipReason::BadLine => CannotWhy::BadLine,
            };
            session.cannot.push(CannotCopy { name: skipped.name, kind: skipped.kind, why, line: Some(skipped.line) });
            cannot += 1;
        }
        let report = FileReport { lines: lines.len(), cannot, cap };
        session.pasted = lines;
        report
    }

    /// The table, against what Cloudflare holds now.
    ///
    /// # Errors
    ///
    /// The token cannot read the zone, or Cloudflare cannot be reached.
    pub fn review(&self, session: &MoveSession) -> Outcome<Review> {
        let held = self.cf.records(&session.zone_id)?;
        Ok(review_of(session, &held))
    }

    /// Imports the lines that are still to copy, as "DNS only". Lines that Cloudflare does not take
    /// are remembered (`MoveSession::refused`) and shown as lines that cannot be copied; they are
    /// not sent again until the user presses "copy" again.
    ///
    /// # Errors
    ///
    /// The token cannot edit the zone, the import is refused, or Cloudflare cannot be reached. A
    /// call whose answer was lost may have been taken: look at the table before copying again.
    pub fn copy(&self, session: &mut MoveSession) -> Outcome<CopyReport> {
        session.refused.clear();
        let review = self.review(session)?;
        let wanted: Vec<ZoneRecord> = review.to_copy().iter().filter_map(|row| row.record.clone()).collect();
        let mut report = CopyReport { sent: wanted.len(), ..CopyReport::default() };
        if wanted.is_empty() {
            return Ok(report);
        }
        let path = format!("/zones/{}/dns_records/import", safe_id(&session.zone_id)?);
        for chunk in wanted.chunks(IMPORT_CHUNK_RECORDS) {
            let text = zone_file::render(chunk);
            let mut boundary = "azlin-import-boundary".to_string();
            while text.contains(&boundary) {
                boundary.push('x');
            }
            let reply = self.cf.send_form(Method::Post, &path, &format!("multipart/form-data; boundary={boundary}"), import_form(&boundary, &text))?;
            let value = self.cf.read(&reply)?;
            report.added += value.get("result").and_then(|r| r.get("recs_added")).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        }
        let after = self.review(session)?;
        session.refused = after.to_copy().iter().filter_map(|row| row.record.clone()).collect();
        report.refused = session.refused.len();
        session.step = Step::Review;
        Ok(report)
    }

    /// Whether the parent holds a DS record for the domain.
    #[must_use]
    pub fn dnssec(&self, session: &MoveSession) -> Dnssec {
        let addresses = addresses_of(&self.net.public_servers());
        match self.net.ask_more(&addresses, true).count(&session.domain, DS_TYPE) {
            Ok(0) => Dnssec::Off,
            Ok(count) => Dnssec::On(count),
            Err(why) => Dnssec::Unknown(why),
        }
    }

    /// The user said "I changed them".
    pub fn mark_switched(&self, session: &mut MoveSession) {
        session.switched_at = Some(self.pace.now());
        session.step = Step::Wait;
    }

    /// One look: ask the parent; when Cloudflare's name servers are there, ask Cloudflare to check
    /// (at most once an hour) and read the zone (at most every five minutes).
    pub fn wait_once(&self, session: &mut MoveSession) -> Wait {
        let entries = match self.net.name_servers(&session.domain) {
            Ok(entries) => entries,
            Err(why) => return Wait::CouldNotAsk(why),
        };
        let seen: BTreeSet<String> = hosts_of(&entries).into_iter().collect();
        let new: BTreeSet<String> = session.new_name_servers.iter().map(|h| h.trim_end_matches('.').to_ascii_lowercase()).collect();
        let old: BTreeSet<String> = session.old_name_servers.iter().map(|h| h.trim_end_matches('.').to_ascii_lowercase()).collect();
        let list: Vec<String> = seen.iter().cloned().collect();
        if seen.is_empty() || !seen.is_subset(&new) {
            return if seen.is_empty() || seen.is_subset(&old) {
                Wait::Old { seen: list }
            } else if seen.intersection(&new).next().is_some() {
                Wait::Mixed { seen: list }
            } else {
                Wait::Other { seen: list }
            };
        }
        let now = self.pace.now();
        let mut asked = false;
        if session.last_activation_check.is_none_or(|at| now - at >= ACTIVATION_EVERY_SECS) {
            session.last_activation_check = Some(now);
            match self.activation_check(&session.zone_id) {
                Ok(()) => asked = true,
                Err(why) => return Wait::Trouble(why),
            }
        }
        if asked || session.last_zone_poll.is_none_or(|at| now - at >= ZONE_POLL_EVERY_SECS) {
            session.last_zone_poll = Some(now);
            match self.zone_status(&session.zone_id) {
                Ok(status) => session.zone_status = status,
                Err(why) => return Wait::Trouble(why),
            }
        }
        if session.zone_status == "active" {
            session.step = Step::Verify;
            return Wait::Active;
        }
        Wait::New { asked }
    }

    /// Looks every 30 seconds until the zone is active, the wait is over (`max_secs`), or `sink`
    /// says stop (it sees every look; it returns whether to go on). Call it from a worker thread.
    pub fn wait_until(&self, session: &mut MoveSession, max_secs: u64, sink: &mut dyn FnMut(&MoveSession, &Wait) -> bool) -> Wait {
        let started = self.pace.now();
        loop {
            let wait = self.wait_once(session);
            let go_on = sink(session, &wait);
            if matches!(wait, Wait::Active) || !go_on {
                return wait;
            }
            let spent = u64::try_from(self.pace.now() - started).unwrap_or(0);
            if spent >= max_secs {
                return wait;
            }
            self.pace.sleep(PARENT_EVERY_SECS);
        }
    }

    fn activation_check(&self, zone_id: &str) -> Outcome<()> {
        let path = format!("/zones/{}/activation_check", safe_id(zone_id)?);
        let reply = self.cf.send_raw(Method::Put, &path, &[], None, &[])?;
        // Cloudflare lets the check run about once an hour: a "too many" answer is not a failure,
        // the zone is looked at anyway
        if reply.status == 429 {
            return Ok(());
        }
        self.cf.read(&reply).map(|_| ())
    }

    fn zone_status(&self, zone_id: &str) -> Outcome<String> {
        let value = self.cf.call(Method::Get, &format!("/zones/{}", safe_id(zone_id)?), &[], None)?;
        let zone = value.get("result").and_then(zone_of).ok_or_else(|| Words::new("azworkspace-cf-answer-unreadable").arg("status", 0))?;
        Ok(zone.status)
    }

    /// Asks the new name servers, directly, for every old line that was to be copied.
    ///
    /// # Errors
    ///
    /// The new name servers have no address (`azworkspace-move-new-servers-unreachable`), or the
    /// table cannot be read from Cloudflare.
    pub fn verify(&self, session: &mut MoveSession) -> Outcome<Verification> {
        let servers = self.net.resolve_servers(&session.new_name_servers);
        let addresses = addresses_of(&servers);
        if addresses.is_empty() {
            return Err(Words::new("azworkspace-move-new-servers-unreachable"));
        }
        let dns = self.net.ask(&addresses, false);
        let more = self.net.ask_more(&addresses, false);
        let review = self.review(session)?;
        let mut rows = Vec::new();
        for row in review.rows.iter().filter(|row| row.record.is_some() && row.state != RowState::CannotCopy) {
            let state = ask_line(dns.as_ref(), more.as_ref(), &row.name, &row.kind, &row.old);
            rows.push(VerifyRow { name: row.name.clone(), kind: row.kind.clone(), value: row.old.clone(), state });
        }
        let verification = Verification { servers, rows };
        if verification.all_found() {
            session.step = Step::Done;
        }
        Ok(verification)
    }
}

/// One line, asked at the servers.
fn ask_line(dns: &dyn DnsLookup, more: &dyn ExtraLookup, name: &str, kind: &str, value: &str) -> State {
    let wanted = canon(kind, value);
    let found: Outcome<Vec<String>> = match kind {
        "CAA" => more.caa(name),
        "SRV" => return more.count(name, SRV_TYPE).map_or(State::CouldNotAsk, |n| if n > 0 { State::Found } else { State::Missing }),
        other => match kind_of(other) {
            Some(kind) => dns.lookup(name, kind),
            None => return State::CouldNotAsk,
        },
    };
    match found {
        Err(_) => State::CouldNotAsk,
        Ok(values) if values.is_empty() => State::Missing,
        Ok(values) => {
            if values.iter().any(|found| canon(kind, found) == wanted) {
                State::Found
            } else {
                let (shown, _) = cap_text(&values.join(" | "), 160, "azworkspace-limit-name");
                State::Wrong(shown)
            }
        }
    }
}

fn kind_of(label: &str) -> Option<Kind> {
    Some(match label {
        "A" => Kind::A,
        "AAAA" => Kind::Aaaa,
        "NS" => Kind::Ns,
        "CNAME" => Kind::Cname,
        "PTR" => Kind::Ptr,
        "MX" => Kind::Mx,
        "TXT" => Kind::Txt,
        _ => return None,
    })
}

#[cfg(test)]
#[path = "move_dns_test.rs"]
mod move_dns_test;
