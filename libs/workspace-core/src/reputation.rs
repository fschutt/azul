//! The reputation panel of the Email section: what a mailbox provider looks at before it lets
//! mail from this server into the inbox, said in plain words, with a calm tip for each finding.
//!
//! Every finding is a [`Check`] of the one check list (`crate::checks`). A finding has a fix button
//! only where the app can do the fix: the DNS records go through the DNS flow
//! ([`Fix::AddDnsRecords`]), the reverse name only the company that hosts the server can set
//! ([`Fix::AtTheHost`]). A listing on a block list or a poor delivery rate has no button: the tip
//! says what to do and the page of the list opens on request.
//!
//! The inputs are measured elsewhere and handed in, so this module makes no call:
//!
//! - the reverse name of the server address, forward-confirmed ([`fcrdns`], through a [`DnsLookup`]);
//! - SPF, DKIM and DMARC: the rows of the domain's DNS check (`crate::dns_records::Expected`);
//! - the block lists ([`crate::rep_dnsbl`]), asked from the server;
//! - the DMARC aggregate reports ([`crate::rep_dmarc`]);
//! - what the server did with the mail of the last day ([`Delivery`], read from the service log with
//!   [`delivery_script`]).
//!
//! With a relay for the domain ([`crate::mail_relay`]) the mail leaves from the addresses of the
//! relay. The reverse-name check and the block lists of the server address do not apply then, and the
//! panel says so ([`Inputs::relay`]). The warm-up advice is the relay's too.
//!
//! The rows of the monitoring history (a finding over time) are the metric source of the monitoring
//! lane. That seam is not on master yet, so nothing here writes a history.
//!
//! Where it may differ from the real world: the rates in [`BOUNCE_WARN`] and the next constants are
//! the rules of thumb of the sender guides of the big providers, not a rule that any of them
//! publishes. The patterns that [`delivery_script`] counts are the event names of the log of a real
//! Stalwart 1.2.4 (`azworkspace-vmrelay`, ledger row WS-29d). A pattern that matches nothing gives
//! "too early to say" ([`MIN_SAMPLE`]), never a false alarm. The count of mail without TLS is zero
//! with the log at its default level: the server writes that line at debug level only.

use std::net::IpAddr;

use crate::{
    checks::{Check, Fix, Level},
    dns::{DnsLookup, Kind},
    dns_records::{mail_host, Expected, Role, State},
    limits::Limits,
    rep_dmarc,
    rep_dnsbl::{BlResult, BlStatus, Target},
    stalwart_plan::values,
    words::Words,
};

/// The fewest mails a rate is said for. Below it the panel says "too early to say".
pub const MIN_SAMPLE: u32 = 20;
/// The share of bounced mails above which the panel warns (2 of 100).
pub const BOUNCE_WARN: f64 = 0.02;
/// The share of bounced mails above which the panel calls it bad (5 of 100).
pub const BOUNCE_FAIL: f64 = 0.05;
/// The share of deferred mails above which the panel warns (1 of 10).
pub const DEFER_WARN: f64 = 0.10;
/// The share of mails sent without TLS above which the panel warns (1 of 10).
pub const PLAIN_WARN: f64 = 0.10;
/// A server younger than this many days is told to start slowly.
pub const NEW_DAYS: u32 = 14;
/// A server younger than this many days is told to keep growing slowly.
pub const GROWING_DAYS: u32 = 30;
/// The most names of a reverse record that are looked at.
pub const MAX_PTR_NAMES: usize = 4;

/// The reverse name of the server address, and whether it is confirmed forwards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rdns {
    /// The address names a host and the host's own record gives the address back.
    Confirmed(String),
    /// The address names hosts, and none of them gives the address back.
    NotConfirmed(Vec<String>),
    /// The address names no host.
    Missing,
    /// DNS could not be asked, or the address is no address.
    CouldNotAsk,
}

/// The reverse name of `ip` and the forward check of it (forward-confirmed reverse DNS).
pub fn fcrdns(dns: &dyn DnsLookup, ip: &str) -> Rdns {
    let Ok(address) = ip.trim().parse::<IpAddr>() else { return Rdns::CouldNotAsk };
    let Ok(names) = dns.lookup(&microdns::reverse_name(address), Kind::Ptr) else { return Rdns::CouldNotAsk };
    let names: Vec<String> = names.iter().map(|n| n.trim().trim_end_matches('.').to_ascii_lowercase()).filter(|n| !n.is_empty()).take(MAX_PTR_NAMES).collect();
    if names.is_empty() {
        return Rdns::Missing;
    }
    let kind = if address.is_ipv4() { Kind::A } else { Kind::Aaaa };
    let mut asked_any = false;
    for name in &names {
        let Ok(back) = dns.lookup(name, kind) else { continue };
        asked_any = true;
        if back.iter().filter_map(|b| b.trim().parse::<IpAddr>().ok()).any(|b| b == address) {
            return Rdns::Confirmed(name.clone());
        }
    }
    if asked_any {
        Rdns::NotConfirmed(names)
    } else {
        Rdns::CouldNotAsk
    }
}

/// What the server did with the mail of the last hours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Delivery {
    /// Mails delivered to the next server.
    pub delivered: u32,
    /// Of them, delivered without TLS. Zero when the log is at its default level (info): the server
    /// writes the line about a delivery without TLS at debug level.
    pub plain: u32,
    /// Delivery attempts the next server asked to try again later (4xx).
    pub deferred: u32,
    /// Mails the next server refused for good (5xx), or that gave up.
    pub bounced: u32,
}

impl Delivery {
    /// Mails that have an outcome.
    #[must_use]
    pub fn total(&self) -> u32 {
        self.delivered.saturating_add(self.bounced)
    }
}

/// Where the log of the mail service is. The default log of Stalwart 1.2.4 is a file per day,
/// `stalwart.log.<date>`, in `/var/log/stalwart`; the unit of the install has `LogsDirectory=stalwart`,
/// which makes the directory for the service user (without it the server wrote no log at all).
pub const LOG_DIR: &str = "/var/log/stalwart";

/// The Stalwart log patterns that are counted, read from the log of a real Stalwart 1.2.4
/// (`azworkspace-vmrelay`, run on 2026-12-10). A line is `<UTC time> <LEVEL> <text> (<event>) <fields>`;
/// the event is the word in brackets, and that is what is counted.
///
/// - `delivery.delivered`: the next server took the message (`code = 250`).
/// - `delivery.dsn-perm-fail`: the message was given up for good and the sender gets a report: a 5xx at
///   the recipient, a relay that offers no STARTTLS when it is required, an address that has no MX.
/// - `queue.rescheduled`: an attempt failed for now and the message waits for the next one: a 4xx, a
///   login that was refused, a certificate that was not good, a STARTTLS that was refused.
/// - `delivery.start-tls-unavailable`: the next server offers no STARTTLS and the policy lets the message
///   go in the clear. The server writes it at debug level only, so a server that logs at info (the
///   default) counts none; `delivery.start-tls-disabled` (info) is the same for a policy that
///   switches STARTTLS off.
const P_DELIVERED: &str = "\\(delivery\\.delivered\\)";
const P_BOUNCED: &str = "\\(delivery\\.dsn-perm-fail\\)";
const P_DEFERRED: &str = "\\(queue\\.rescheduled\\)";
const P_PLAIN: &str = "\\(delivery\\.start-tls-(unavailable|disabled)\\)";

/// The script that counts the outcomes of the last `hours` hours in the log of the mail service. It
/// prints `AZ-DELIVERY=<delivered> <plain> <deferred> <bounced>`, for example `AZ-DELIVERY=120 3 7 2`, or `AZ-DELIVERY=not-known`
/// when reading the log failed.
#[must_use]
pub fn delivery_script(hours: u32) -> String {
    delivery_script_in(hours, LOG_DIR, "if [ \"$(id -u)\" = 0 ]; then AS='runuser -u stalwart --'; else AS='sudo -n -u stalwart'; fi")
}

/// [`delivery_script`] with another log directory and another command to switch to the user of the mail service. The tests use it with a
/// directory of their own. `dir` is inserted into the script unescaped, so it has to be a fixed path.
#[must_use]
pub(crate) fn delivery_script_in(hours: u32, dir: &str, become_user: &str) -> String {
    let hours = hours.clamp(1, 24 * 14);
    // the files that may hold a line of the window: a file is written until its day ends
    let minutes = u64::from(hours) * 60 + 24 * 60;
    format!(
        "{become_user}\ncd /\n\
         CUT=$(date -u -d \"{hours} hours ago\" +%Y-%m-%dT%H:%M:%SZ) || CUT=''\n\
         {{ $AS find '{dir}' -maxdepth 1 -type f -name 'stalwart.log*' -mmin -{minutes} -exec cat {{}} + && printf '\\nAZ-LOG-READ\\n'; }} 2>/dev/null | awk -v cut=\"$CUT\" '\n\
         $0 == \"AZ-LOG-READ\" {{ all = 1; next }}\n\
         $1 < cut {{ next }}\n\
         /{P_DELIVERED}/ {{ delivered++ }}\n\
         /{P_PLAIN}/ {{ plain++ }}\n\
         /{P_DEFERRED}/ {{ deferred++ }}\n\
         /{P_BOUNCED}/ {{ bounced++ }}\n\
         END {{ if (cut == \"\" || !all) print \"AZ-DELIVERY=not-known\"; else printf \"AZ-DELIVERY=%d %d %d %d\\n\", delivered, plain, deferred, bounced }}'\n"
    )
}

/// Reads the answer of [`delivery_script`]. `None` when the script could not read the log, or when the line is missing or malformed.
#[must_use]
pub fn parse_delivery(stdout: &str, limits: &Limits) -> Option<Delivery> {
    let line = values(stdout, "AZ-DELIVERY", limits.name_chars).into_iter().next()?;
    let numbers: Vec<u32> = line.split_whitespace().map(|n| n.parse().ok()).collect::<Option<Vec<u32>>>()?;
    let [delivered, plain, deferred, bounced] = numbers[..] else { return None };
    Some(Delivery { delivered, plain: plain.min(delivered), deferred, bounced })
}

/// What the panel is told.
#[derive(Clone, Copy, Debug)]
pub struct Inputs<'a> {
    pub domain: &'a str,
    /// The public address of the server, when it is known.
    pub server_ip: Option<&'a str>,
    /// The domain sends through a relay: its mail leaves from the relay's addresses.
    pub relay: bool,
    /// The DNS rows of the domain, with the state of the last check.
    pub records: &'a [Expected],
    pub rdns: Option<&'a Rdns>,
    pub lists: &'a [BlResult],
    pub dmarc: Option<&'a rep_dmarc::Summary>,
    pub delivery: Option<&'a Delivery>,
    /// Days since the server sent its first mail, when it is known.
    pub age_days: Option<u32>,
}

/// An explain-only card: a service of a mailbox provider that shows a sender its own reputation. The
/// app does not log in there and does not automate it: the card says what it is and opens the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    pub id: &'static str,
    pub title: &'static str,
    pub body: &'static str,
    pub url: &'static str,
    /// Read on its page on 2026-12-09. False: from memory.
    pub verified: bool,
}

/// The cards, in the order the panel shows them.
pub static CARDS: [Card; 2] = [
    Card { id: "gmail-postmaster", title: "azworkspace-rep-card-gmail-title", body: "azworkspace-rep-card-gmail-body", url: "https://postmaster.google.com/", verified: false },
    Card { id: "microsoft-snds", title: "azworkspace-rep-card-snds-title", body: "azworkspace-rep-card-snds-body", url: "https://sendersupport.olc.protection.outlook.com/snds/", verified: false },
];

fn percent(share: f64) -> String {
    format!("{:.0}", share * 100.0)
}

fn share(part: u32, whole: u32) -> f64 {
    if whole == 0 {
        0.0
    } else {
        f64::from(part) / f64::from(whole)
    }
}

fn rdns_check(i: &Inputs<'_>) -> Option<Check> {
    if i.relay {
        return Some(Check::new("rep-rdns", Level::Ok, Words::new("azworkspace-rep-rdns-relay")));
    }
    let ip = i.server_ip.unwrap_or_default();
    let wanted = mail_host(i.domain);
    Some(match i.rdns? {
        Rdns::Confirmed(host) if *host == wanted => Check::new("rep-rdns", Level::Ok, Words::new("azworkspace-rep-rdns-ok").arg("ip", ip).arg("host", host)),
        Rdns::Confirmed(host) => Check::new("rep-rdns", Level::Warn, Words::new("azworkspace-rep-rdns-other-name").arg("ip", ip).arg("host", host).arg("wanted", &wanted))
            .fixed_by(Fix::AtTheHost),
        Rdns::NotConfirmed(names) => {
            Check::new("rep-rdns", Level::Warn, Words::new("azworkspace-rep-rdns-not-confirmed").arg("ip", ip).arg("names", names.join(", ")).arg("wanted", &wanted))
                .fixed_by(Fix::AtTheHost)
        }
        Rdns::Missing => Check::new("rep-rdns", Level::Fail, Words::new("azworkspace-rep-rdns-missing").arg("ip", ip).arg("wanted", &wanted)).fixed_by(Fix::AtTheHost),
        Rdns::CouldNotAsk => Check::new("rep-rdns", Level::Warn, Words::new("azworkspace-rep-rdns-unknown").arg("ip", ip)),
    })
}

fn row_state(rows: &[&Expected]) -> Option<State> {
    // the worst state of the rows: a missing one, then a wrong one, then one that could not be asked
    let rank = |s: &State| match s {
        State::Missing => 4,
        State::Wrong(_) => 3,
        State::CouldNotAsk => 2,
        State::Found => 1,
        State::Waiting => 0,
    };
    rows.iter().map(|r| &r.state).max_by_key(|s| rank(s)).filter(|s| **s != State::Waiting).cloned()
}

/// The words of a DNS finding: found, missing, another value there.
struct DnsWords {
    ok: &'static str,
    missing: &'static str,
    wrong: &'static str,
}

static SPF_WORDS: DnsWords = DnsWords { ok: "azworkspace-rep-spf-ok", missing: "azworkspace-rep-spf-missing", wrong: "azworkspace-rep-spf-wrong" };
static DKIM_WORDS: DnsWords = DnsWords { ok: "azworkspace-rep-dkim-ok", missing: "azworkspace-rep-dkim-missing", wrong: "azworkspace-rep-dkim-wrong" };
static DMARC_WORDS: DnsWords = DnsWords { ok: "azworkspace-rep-dmarc-ok", missing: "azworkspace-rep-dmarc-missing", wrong: "azworkspace-rep-dmarc-wrong" };

fn dns_check(i: &Inputs<'_>, role: Role, id: &str, words: &DnsWords, level_if_missing: Level) -> Option<Check> {
    let rows: Vec<&Expected> = i.records.iter().filter(|r| r.role == role).collect();
    let state = row_state(&rows)?;
    let fqdn = rows.first().map(|r| r.fqdn.clone()).unwrap_or_default();
    Some(match state {
        State::Found => Check::new(id, Level::Ok, Words::new(words.ok).arg("name", &fqdn)),
        State::Missing => Check::new(id, level_if_missing, Words::new(words.missing).arg("name", &fqdn)).fixed_by(Fix::AddDnsRecords),
        State::Wrong(found) => Check::new(id, Level::Warn, Words::new(words.wrong).arg("name", &fqdn).arg("found", found)).fixed_by(Fix::AddDnsRecords),
        State::CouldNotAsk | State::Waiting => Check::new(id, Level::Warn, Words::new("azworkspace-rep-dns-unknown").arg("name", &fqdn)),
    })
}

fn dmarc_policy_check(i: &Inputs<'_>) -> Option<Check> {
    let mut check = dns_check(i, Role::Dmarc, "rep-dmarc", &DMARC_WORDS, Level::Warn)?;
    if check.level == Level::Ok {
        let policy = i
            .records
            .iter()
            .find(|r| r.role == Role::Dmarc)
            .and_then(|r| r.value.split(';').map(str::trim).find_map(|p| p.strip_prefix("p=")))
            .unwrap_or("none")
            .to_string();
        if policy == "none" {
            check.words = Words::new("azworkspace-rep-dmarc-ok-none").arg("name", check.words.get("name").unwrap_or_default());
        } else {
            check.words = check.words.arg("policy", policy);
        }
    }
    Some(check)
}

fn tls_check(i: &Inputs<'_>) -> Option<Check> {
    if i.relay {
        return Some(Check::new("rep-tls", Level::Ok, Words::new("azworkspace-rep-tls-relay")));
    }
    let d = i.delivery.filter(|d| d.delivered >= MIN_SAMPLE)?;
    let plain = share(d.plain, d.delivered);
    Some(if plain > PLAIN_WARN {
        Check::new("rep-tls", Level::Warn, Words::new("azworkspace-rep-tls-plain").arg("percent", percent(plain)).arg("mails", d.delivered))
    } else {
        Check::new("rep-tls", Level::Ok, Words::new("azworkspace-rep-tls-ok").arg("percent", percent(1.0 - plain)).arg("mails", d.delivered))
    })
}

fn list_checks(i: &Inputs<'_>) -> Vec<Check> {
    // with a relay the mail leaves from the relay's addresses: the address lists say nothing about it
    let lists: Vec<&BlResult> = i.lists.iter().filter(|l| !(i.relay && l.target == Target::Address)).collect();
    if lists.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut clear = 0;
    let mut unclear = Vec::new();
    for list in &lists {
        let subject = match list.target {
            Target::Address => i.server_ip.unwrap_or_default(),
            Target::Domain => i.domain,
        };
        match &list.status {
            BlStatus::Clear => clear += 1,
            BlStatus::Listed(code) => out.push(Check::new(
                &format!("rep-dnsbl-{}", list.id),
                Level::Fail,
                Words::new("azworkspace-rep-dnsbl-listed").arg("list", list.name).arg("subject", subject).arg("code", code),
            )),
            BlStatus::Refused => out.push(Check::new(&format!("rep-dnsbl-{}", list.id), Level::Warn, Words::new("azworkspace-rep-dnsbl-refused").arg("list", list.name))),
            BlStatus::Unclear => unclear.push(list.name),
        }
    }
    if clear > 0 && out.is_empty() && unclear.is_empty() {
        out.push(Check::new("rep-dnsbl", Level::Ok, Words::new("azworkspace-rep-dnsbl-clear").arg("count", clear)));
    } else if clear > 0 {
        out.push(Check::new("rep-dnsbl-clear", Level::Ok, Words::new("azworkspace-rep-dnsbl-clear-some").arg("count", clear)));
    }
    if !unclear.is_empty() {
        out.push(Check::new("rep-dnsbl-unclear", Level::Warn, Words::new("azworkspace-rep-dnsbl-unclear").arg("lists", unclear.join(", "))));
    }
    out
}

fn delivery_check(i: &Inputs<'_>) -> Option<Check> {
    let d = i.delivery?;
    if d.total() < MIN_SAMPLE {
        return Some(Check::new("rep-delivery", Level::Ok, Words::new("azworkspace-rep-delivery-early").arg("mails", d.total()).arg("needed", MIN_SAMPLE)));
    }
    let bounced = share(d.bounced, d.total());
    let deferred = share(d.deferred, d.total().saturating_add(d.deferred));
    let args = |w: Words| w.arg("bounced", percent(bounced)).arg("deferred", percent(deferred)).arg("mails", d.total());
    Some(if bounced > BOUNCE_FAIL {
        Check::new("rep-delivery", Level::Fail, args(Words::new("azworkspace-rep-delivery-bounces")))
    } else if bounced > BOUNCE_WARN || deferred > DEFER_WARN {
        Check::new("rep-delivery", Level::Warn, args(Words::new(if bounced > BOUNCE_WARN { "azworkspace-rep-delivery-some-bounces" } else { "azworkspace-rep-delivery-deferred" })))
    } else {
        Check::new("rep-delivery", Level::Ok, args(Words::new("azworkspace-rep-delivery-ok")))
    })
}

fn warm_up_check(i: &Inputs<'_>) -> Option<Check> {
    if i.relay {
        return Some(Check::new("rep-warmup", Level::Ok, Words::new("azworkspace-rep-warmup-relay")));
    }
    let days = i.age_days?;
    if days < NEW_DAYS {
        Some(Check::new("rep-warmup", Level::Ok, Words::new("azworkspace-rep-warmup-new").arg("days", days)))
    } else if days < GROWING_DAYS {
        Some(Check::new("rep-warmup", Level::Ok, Words::new("azworkspace-rep-warmup-growing").arg("days", days)))
    } else {
        None
    }
}

/// The findings of the panel, in the order it shows them: the reverse name, SPF, DKIM, DMARC, TLS,
/// the block lists, the DMARC reports, the delivery rates, the warm-up advice. A finding of
/// something that was not measured (no input for it) is left out, never guessed.
#[must_use]
pub fn findings(i: &Inputs<'_>) -> Vec<Check> {
    let mut out = Vec::new();
    out.extend(rdns_check(i));
    out.extend(dns_check(i, Role::Spf, "rep-spf", &SPF_WORDS, Level::Fail));
    out.extend(dns_check(i, Role::Dkim, "rep-dkim", &DKIM_WORDS, Level::Warn));
    out.extend(dmarc_policy_check(i));
    out.extend(tls_check(i));
    out.extend(list_checks(i));
    if let Some(summary) = i.dmarc {
        let own: Vec<String> = i.server_ip.map(|ip| vec![ip.to_string()]).unwrap_or_default();
        out.extend(rep_dmarc::findings(summary, &own));
    }
    out.extend(delivery_check(i));
    out.extend(warm_up_check(i));
    out
}

#[cfg(test)]
#[path = "reputation_test.rs"]
mod reputation_test;

#[cfg(test)]
#[path = "reputation_log_test.rs"]
mod reputation_log_test;
