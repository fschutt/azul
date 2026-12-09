//! What the app finds out about a domain name: who looks after its DNS and who sold it ("I do not
//! know"), whether a name looks free ("I do not have a domain yet"), and what the waiting screen
//! sees while the user buys a name at a seller's page.
//!
//! All three read two public facts and never trust the name as the user's: the name servers
//! (through the DNS seam) and the registry's RDAP answer. The DNS step later proves that the user
//! controls the zone, by writing a record and reading it back from the zone's own servers.

use crate::{
    dns::{normalize_name, DnsLookup, Kind},
    domain_connect::find_zone,
    limits::Limits,
    presets::{dns_host, seller, DnsHost, Preset},
    rdap::{Answer, Rdap, Registration},
    words::{Outcome, Words},
};

/// A name registered for longer than this many days is not "new": the waiting screen asks whether
/// it is the user's.
pub const NEW_NAME_DAYS: i64 = 2;

/// Name servers shown in a sentence: more are left out.
const SHOWN_SERVERS: usize = 4;

/// What was found out about one domain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainFacts {
    /// The registered domain (the first name up the tree that has name servers).
    pub domain: String,
    pub name_servers: Vec<String>,
    /// Who answers for the domain.
    pub dns_host: DnsHost,
    /// What the registry says, when it says anything.
    pub registration: Option<Registration>,
    /// The seller when the table knows it.
    pub seller: Option<&'static Preset>,
    /// The seller's name as the registry writes it, when the table does not know it.
    pub seller_name: Option<String>,
    /// What went wrong on the way (one source down does not hide the other).
    pub problems: Vec<Words>,
}

/// Where the path goes next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// The DNS host is a known provider: continue with it.
    Provider(&'static Preset),
    /// Nothing fits: Advanced, with the names shown.
    Advanced,
}

impl DomainFacts {
    /// The path: the DNS host decides, never the seller.
    #[must_use]
    pub fn next(&self) -> Next {
        match &self.dns_host {
            DnsHost::Known(preset) => Next::Provider(*preset),
            DnsHost::Unknown(_) | DnsHost::None => Next::Advanced,
        }
    }

    fn seller_label(&self) -> Option<String> {
        self.seller.map(|p| p.name.to_string()).or_else(|| self.seller_name.clone().filter(|n| !n.trim().is_empty()))
    }

    fn servers_label(&self) -> String {
        let names: &[String] = match &self.dns_host {
            DnsHost::Unknown(names) => names,
            _ => &self.name_servers,
        };
        names.iter().take(SHOWN_SERVERS).cloned().collect::<Vec<_>>().join(", ")
    }

    /// The one sentence for the page: "Your domain was sold by Namecheap. Its DNS is at Cloudflare."
    #[must_use]
    pub fn sentence(&self) -> Words {
        let seller = self.seller_label();
        match (&self.dns_host, seller) {
            (DnsHost::Known(host), Some(_)) if self.seller.is_some_and(|s| s.id == host.id) => Words::new("azworkspace-facts-same").arg("host", host.name),
            (DnsHost::Known(host), Some(seller)) => Words::new("azworkspace-facts-both").arg("seller", seller).arg("host", host.name),
            (DnsHost::Known(host), None) => Words::new("azworkspace-facts-host-only").arg("host", host.name),
            (DnsHost::Unknown(_), Some(seller)) => Words::new("azworkspace-facts-unknown-with-seller").arg("seller", seller).arg("servers", self.servers_label()),
            (DnsHost::Unknown(_), None) => Words::new("azworkspace-facts-unknown").arg("servers", self.servers_label()),
            (DnsHost::None, Some(seller)) => Words::new("azworkspace-facts-seller-only").arg("seller", seller),
            (DnsHost::None, None) => Words::new("azworkspace-facts-nothing").arg("domain", &self.domain),
        }
    }
}

/// Finds the zone of `input`, asks DNS for its name servers and RDAP for its seller.
///
/// A source that fails is noted in `problems` and does not hide the other one.
///
/// # Errors
///
/// `input` is no domain name (it needs a dot).
pub fn identify(dns: &dyn DnsLookup, rdap: &Rdap<'_>, input: &str, limits: &Limits) -> Outcome<DomainFacts> {
    let name = normalize_name(input, limits)?;
    if !name.contains('.') {
        return Err(Words::new("azworkspace-dns-name-invalid").arg("name", name));
    }
    let mut problems: Vec<Words> = Vec::new();
    let (domain, mut name_servers) = match find_zone(dns, &name) {
        Ok(Some(found)) => found,
        Ok(None) => (name.clone(), Vec::new()),
        Err(why) => {
            problems.push(why);
            (name.clone(), Vec::new())
        }
    };
    let mut registration = None;
    let mut seller_preset = None;
    let mut seller_name = None;
    match rdap.domain(&domain) {
        Ok(Answer::Registered(reg)) => {
            if let Some(registrar) = &reg.registrar {
                seller_preset = seller(registrar.iana_id, &registrar.name);
                if seller_preset.is_none() && !registrar.name.is_empty() {
                    seller_name = Some(registrar.name.clone());
                }
            }
            if name_servers.is_empty() {
                name_servers = reg.name_servers.clone();
            }
            registration = Some(reg);
        }
        Ok(Answer::NotRegistered | Answer::NoService) => {}
        Err(why) => problems.push(why),
    }
    let host = dns_host(&name_servers);
    Ok(DomainFacts { domain, name_servers, dns_host: host, registration, seller: seller_preset, seller_name, problems })
}

/// What the check of a name says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The registry knows the name, or DNS has name servers for it.
    Taken,
    /// The registry has no object of this name and DNS has no name servers. Not a promise.
    LooksFree,
    /// A source failed or the ending has no public service.
    CannotTell,
}

/// The answer for the page "I do not have a domain yet".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Availability {
    pub name: String,
    pub verdict: Verdict,
    /// What the registry said about a taken name.
    pub registration: Option<Registration>,
    /// Why the verdict is what it is, for the details line.
    pub notes: Vec<Words>,
}

impl Availability {
    /// The line of the verdict. "Looks free" always says that the seller has the last word.
    #[must_use]
    pub fn words(&self) -> Words {
        Words::new(match self.verdict {
            Verdict::Taken => "azworkspace-avail-taken",
            Verdict::LooksFree => "azworkspace-avail-free",
            Verdict::CannotTell => "azworkspace-avail-cannot-tell",
        })
        .arg("name", &self.name)
    }
}

/// Asks RDAP, then DNS, whether `input` is taken.
///
/// # Errors
///
/// `input` is no domain name.
pub fn availability(dns: &dyn DnsLookup, rdap: &Rdap<'_>, input: &str, limits: &Limits) -> Outcome<Availability> {
    let name = normalize_name(input, limits)?;
    if !name.contains('.') {
        return Err(Words::new("azworkspace-dns-name-invalid").arg("name", name));
    }
    let mut notes: Vec<Words> = Vec::new();
    let answer = rdap.domain(&name);
    if let Ok(Answer::Registered(reg)) = &answer {
        if reg.on_hold_or_leaving() {
            notes.push(Words::new("azworkspace-avail-leaving"));
        }
        return Ok(Availability { name, verdict: Verdict::Taken, registration: Some(reg.clone()), notes });
    }
    let name_servers = dns.lookup(&name, Kind::Ns);
    if matches!(&name_servers, Ok(list) if !list.is_empty()) {
        return Ok(Availability { name, verdict: Verdict::Taken, registration: None, notes });
    }
    let verdict = match (&answer, &name_servers) {
        (Ok(Answer::NotRegistered), Ok(_)) => Verdict::LooksFree,
        (Ok(Answer::NotRegistered), Err(why)) => {
            notes.push(why.clone());
            Verdict::CannotTell
        }
        (Ok(Answer::NoService), _) => {
            notes.push(Words::new("azworkspace-avail-no-service"));
            Verdict::CannotTell
        }
        (Err(why), _) => {
            notes.push(why.clone());
            Verdict::CannotTell
        }
        (Ok(Answer::Registered(_)), _) => Verdict::Taken,
    };
    Ok(Availability { name, verdict, registration: None, notes })
}

/// How often the waiting screen looks, as a function of how long it has waited: every 30 seconds
/// for the first 10 minutes, then every 5 minutes for two hours, then every hour. It does not look
/// while the app is closed; it looks once at every start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PollPlan {
    pub fast_secs: u64,
    pub fast_until_secs: u64,
    pub medium_secs: u64,
    pub medium_until_secs: u64,
    pub slow_secs: u64,
}

impl Default for PollPlan {
    fn default() -> PollPlan {
        PollPlan { fast_secs: 30, fast_until_secs: 600, medium_secs: 300, medium_until_secs: 7200, slow_secs: 3600 }
    }
}

impl PollPlan {
    /// Seconds to wait before the next look, after `elapsed_secs` of waiting.
    #[must_use]
    pub fn next_in(&self, elapsed_secs: u64) -> u64 {
        if elapsed_secs < self.fast_until_secs {
            self.fast_secs
        } else if elapsed_secs < self.medium_until_secs {
            self.medium_secs
        } else {
            self.slow_secs
        }
    }
}

/// What one look of the waiting screen found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaitStep {
    /// Nothing yet: no name servers.
    NotYet(Words),
    /// The name servers appeared and the name is new: continue with the provider (or Advanced).
    Appeared { facts: DomainFacts, say: Words },
    /// The name was registered long ago: the app asks "This name was registered in 2019. Is it
    /// yours?" and does not go on by itself.
    AskIfYours { facts: DomainFacts, year: Option<i32>, say: Words },
}

/// One look of the waiting screen at `name`, at the time `now_unix`.
///
/// # Errors
///
/// `name` is no domain name.
pub fn look(dns: &dyn DnsLookup, rdap: &Rdap<'_>, name: &str, now_unix: i64, limits: &Limits) -> Outcome<WaitStep> {
    let facts = identify(dns, rdap, name, limits)?;
    let old = facts.registration.as_ref().and_then(|r| r.days_since_registered(now_unix)).is_some_and(|days| days > NEW_NAME_DAYS);
    if old {
        let year = facts.registration.as_ref().and_then(Registration::registered_year);
        let say = match year {
            Some(year) => Words::new("azworkspace-wait-ask-yours").arg("domain", &facts.domain).arg("year", year),
            None => Words::new("azworkspace-wait-ask-yours-no-year").arg("domain", &facts.domain),
        };
        return Ok(WaitStep::AskIfYours { facts, year, say });
    }
    if facts.name_servers.is_empty() {
        let key = if facts.registration.is_some() { "azworkspace-wait-registered-no-dns" } else { "azworkspace-wait-not-yet" };
        return Ok(WaitStep::NotYet(Words::new(key).arg("domain", &facts.domain)));
    }
    let say = match &facts.dns_host {
        DnsHost::Known(preset) => Words::new("azworkspace-wait-appeared-at").arg("host", preset.name),
        DnsHost::Unknown(_) | DnsHost::None => Words::new("azworkspace-wait-appeared-unknown").arg("servers", facts.servers_label()),
    };
    Ok(WaitStep::Appeared { facts, say })
}
