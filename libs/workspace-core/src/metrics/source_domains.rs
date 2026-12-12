//! The domains: whether the records they have to hold are there, how many are missing, which mail
//! record is wrong, how long a name has before it expires, and how long DNS took to answer.
//!
//! The check is the one the Domains page makes ([`crate::dns_records::verify`]), through the DNS
//! seam. The expiry comes from the registry (RDAP) behind its own seam; a registry that has no
//! service for the ending (`.eu`), or no answer, is a gap, not a zero.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use azlin_metrics::{Kind, Limits, Time};
use azul_storage::transport::Transport;

use crate::{
    admin_model::Domain,
    dns::DnsLookup,
    dns_records::{self, Expected, Need, Role, State},
    limits::Limits as CoreLimits,
    metrics::source::{Collected, Context, Gap, Part, Source},
    rdap::{Answer, Bootstrap, Rdap},
    words::Words,
};

/// When a domain name stops being registered, as the registry writes it (`2027-05-02T10:00:00Z`).
pub trait Expiry: Send + Sync {
    /// The date, or `None` when the registry knows no date for the name.
    ///
    /// # Errors
    ///
    /// The registry cannot be asked (no service for the ending, no answer).
    fn expires(&self, domain: &str) -> Result<Option<String>, Words>;
}

/// An [`Expiry`] that says it does not know: what the app uses until the registry is wired in.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoExpiry;

impl Expiry for NoExpiry {
    fn expires(&self, _domain: &str) -> Result<Option<String>, Words> {
        Err(Words::new("azworkspace-gap-domain-expiry"))
    }
}

/// How long the answer of the registry is kept before it is asked again: a name's end date does not
/// change from one minute to the next, and a registry is asked at most a few times a day.
pub const EXPIRY_KEEP: Duration = Duration::from_secs(12 * 3600);

/// How long a failed question is not asked again.
pub const EXPIRY_RETRY: Duration = Duration::from_secs(15 * 60);

type Kept = BTreeMap<String, (Instant, Result<Option<String>, Words>)>;

/// The registry's own service (RDAP), through the transport of the app. The answers are kept in
/// this value, not anywhere global.
pub struct RdapExpiry {
    transport: Arc<dyn Transport>,
    bootstrap: Bootstrap,
    kept: Mutex<Kept>,
}

impl RdapExpiry {
    /// An asker with the built-in list of services.
    #[must_use]
    pub fn new(transport: Arc<dyn Transport>) -> RdapExpiry {
        RdapExpiry::with_bootstrap(transport, Bootstrap::builtin())
    }

    /// An asker with this list of services.
    #[must_use]
    pub fn with_bootstrap(transport: Arc<dyn Transport>, bootstrap: Bootstrap) -> RdapExpiry {
        RdapExpiry { transport, bootstrap, kept: Mutex::new(BTreeMap::new()) }
    }
}

impl Expiry for RdapExpiry {
    fn expires(&self, domain: &str) -> Result<Option<String>, Words> {
        let name = domain.trim().to_ascii_lowercase();
        {
            let kept = self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((at, answer)) = kept.get(&name) {
                let keep = if answer.is_ok() { EXPIRY_KEEP } else { EXPIRY_RETRY };
                if at.elapsed() < keep {
                    return answer.clone();
                }
            }
        }
        let answer = match Rdap::new(&*self.transport, &self.bootstrap, CoreLimits::default()).domain(&name) {
            Ok(Answer::Registered(registration)) => Ok(registration.expires),
            // not registered, or no service for the ending: the registry has no date to give
            Ok(Answer::NotRegistered | Answer::NoService) => Ok(None),
            Err(why) => Err(why),
        };
        self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(name, (Instant::now(), answer.clone()));
        answer
    }
}

/// The domains of the workspace.
#[derive(Clone)]
pub struct DomainsSource {
    pub domains: Vec<Domain>,
    pub dns: Arc<dyn DnsLookup>,
    pub expiry: Arc<dyn Expiry>,
}

/// A short name of a record's role, the label `check` of `mail.dns.drift`.
#[must_use]
pub const fn role_code(role: Role) -> &'static str {
    match role {
        Role::Address => "address",
        Role::MailExchanger => "mx",
        Role::Spf => "spf",
        Role::Dkim => "dkim",
        Role::Dmarc => "dmarc",
        Role::TlsReport => "tlsrpt",
        Role::Alias => "alias",
        Role::Service => "service",
    }
}

/// The days from `now` to a date written `YYYY-MM-DD...`, as a fraction. `None` for text that is
/// no date.
#[must_use]
pub fn days_until(date: &str, now: Time) -> Option<f64> {
    let day = date.trim().get(..10)?;
    let mut parts = day.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&d) {
        return None;
    }
    // days from 1970-01-01 to a civil date (proleptic Gregorian)
    let y = if month <= 2 { year - 1 } else { year };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let year_of_era = y - era * 400;
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + d - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    // the time of day is taken as the end of the day: a name that expires "today" has less than a day
    let end = (days + 1) * 86_400;
    let now = i64::try_from(now).ok()?;
    Some((end - now) as f64 / 86_400.0)
}

/// How wrong a record is: 0 there, 1 advised and not right, 2 required and not right. A record that
/// could not be asked is `None`.
fn badness(record: &Expected) -> Option<f64> {
    match record.state {
        State::Found | State::Waiting => Some(0.0),
        State::CouldNotAsk => None,
        State::Missing | State::Wrong(_) => Some(if record.need == Need::Required { 2.0 } else { 1.0 }),
    }
}

/// The samples of the records of one domain after a check.
#[must_use]
pub fn samples_of(domain: &str, records: &[Expected], limits: &Limits) -> Collected {
    let mut out = Collected::default();
    let mut worst = 0.0f64;
    let mut missing = 0u32;
    let mut per_role: Vec<(Role, f64)> = Vec::new();
    let mut unasked = false;
    for record in records {
        match badness(record) {
            None => unasked = true,
            Some(b) => {
                worst = worst.max(b);
                if record.state == State::Missing {
                    missing += 1;
                }
                match per_role.iter_mut().find(|(r, _)| *r == record.role) {
                    Some((_, w)) => *w = w.max(b),
                    None => per_role.push((record.role, b)),
                }
            }
        }
    }
    if unasked && per_role.is_empty() {
        out.gaps.push(Gap::unreachable(Part::Domains, "domains", "records", Words::new("azworkspace-gap-dns").arg("domain", domain)));
        return out;
    }
    out.put(limits, "domain.records.drift", &[("domain", domain)], Kind::State, worst);
    out.put(limits, "domain.records.missing", &[("domain", domain)], Kind::Gauge, f64::from(missing));
    for (role, b) in per_role {
        out.put(limits, "mail.dns.drift", &[("domain", domain), ("check", role_code(role))], Kind::State, b);
    }
    out
}

impl Source for DomainsSource {
    fn id(&self) -> String {
        "domains".to_string()
    }

    fn part(&self) -> Part {
        Part::Domains
    }

    fn collect(&self, ctx: &Context) -> Collected {
        let mut out = Collected::default();
        for domain in &self.domains {
            let mut records = domain.records.clone();
            let started = Instant::now();
            dns_records::verify(&*self.dns, &mut records);
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            if !records.is_empty() {
                out.append(samples_of(&domain.name, &records, &ctx.limits));
                out.put(&ctx.limits, "domain.dns.ms", &[("domain", &domain.name)], Kind::Gauge, ms);
            }
            match self.expiry.expires(&domain.name) {
                Ok(Some(date)) => match days_until(&date, ctx.now) {
                    Some(days) => out.put(&ctx.limits, "domain.expiry.days", &[("domain", &domain.name)], Kind::Gauge, days),
                    None => out.gaps.push(Gap::not_available(Part::Domains, "domains", "expiry", Words::new("azworkspace-gap-domain-expiry").arg("domain", &domain.name))),
                },
                Ok(None) | Err(_) => out.gaps.push(Gap::not_available(Part::Domains, "domains", "expiry", Words::new("azworkspace-gap-domain-expiry").arg("domain", &domain.name))),
            }
        }
        out
    }
}
