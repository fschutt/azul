//! The reputation of the mail server as history (WS-30b): the same look the Reputation tab makes
//! ([`crate::rep_look::look`]), taken now and then, and kept as four numbers for each mail domain.
//!
//! | metric | what it says |
//! |---|---|
//! | `mail.rep.rdns.failed` | 1 when the address of the server has no reverse name, or one that does not give the address back |
//! | `mail.rep.listed.count` | how many block lists name the address or the domain |
//! | `mail.rep.bounce.percent` | the share of mails of the last day that the next server refused for good |
//! | `mail.rep.dmarc.pass.percent` | the share of mails in the DMARC reports of the providers that passed |
//!
//! A number that was not measured is not written: a server that did not answer is a gap, a delivery
//! rate of too few mails is left out (as the tab says "too early to say"), and a domain that sends
//! through a relay has no reverse name to judge. The block lists and the reports are asked a few times
//! a day at most ([`crate::metrics::gather::REPUTATION_STEP`]): the lists answer a computer that asks
//! too often with a refusal, which is not a listing.

use std::{path::Path, sync::Arc};

use azlin_metrics::Kind;

use crate::{
    admin_model::{Server, ServerRole, Workspace},
    dns::DnsLookup,
    limits::Limits as CoreLimits,
    metrics::{
        gather::target_of,
        source::{Collected, Context, Gap, Part, Source},
    },
    rep_dmarc::summarise,
    rep_dnsbl::BlStatus,
    rep_look,
    reputation::{Rdns, MIN_SAMPLE},
    ssh::{SshTransport, Target},
};

/// What the id of every reputation source starts with.
pub const ID_PREFIX: &str = "reputation:";

/// The look at one domain's mail server.
#[derive(Clone)]
pub struct ReputationSource {
    /// The id of the server in the workspace (the label `server`).
    pub server: String,
    pub domain: String,
    /// The domain sends through a relay.
    pub relay: bool,
    /// The public address of the server, when it is known.
    pub ip: Option<String>,
    pub ssh: Arc<dyn SshTransport>,
    pub target: Target,
    /// The DNS that reads reverse names.
    pub dns: Arc<dyn DnsLookup>,
}

/// The percent of `part` in `whole`, 0 for an empty whole.
fn percent(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 * 100.0 / whole as f64
    }
}

impl Source for ReputationSource {
    fn id(&self) -> String {
        format!("{ID_PREFIX}{}:{}", self.server, self.domain)
    }

    fn part(&self) -> Part {
        Part::Mail
    }

    fn collect(&self, ctx: &Context) -> Collected {
        let found = rep_look::look(self.ssh.as_ref(), self.dns.as_ref(), &self.target, &self.domain, self.ip.clone(), self.relay, &CoreLimits::default());
        let labels = [("server", self.server.as_str()), ("domain", self.domain.as_str())];
        let mut out = Collected::default();
        if let Some(why) = found.server {
            out.gaps.push(Gap::unreachable(Part::Mail, &self.id(), "reputation", why));
        }
        match found.rdns {
            Some(Rdns::Confirmed(_)) => out.put(&ctx.limits, "mail.rep.rdns.failed", &labels, Kind::State, 0.0),
            Some(Rdns::Missing | Rdns::NotConfirmed(_)) => out.put(&ctx.limits, "mail.rep.rdns.failed", &labels, Kind::State, 1.0),
            Some(Rdns::CouldNotAsk) | None => {}
        }
        if !found.lists.is_empty() {
            let listed = found.lists.iter().filter(|r| matches!(r.status, BlStatus::Listed(_))).count();
            out.put(&ctx.limits, "mail.rep.listed.count", &labels, Kind::Gauge, listed as f64);
        }
        if let Some(delivery) = found.delivery.filter(|d| d.total() >= MIN_SAMPLE) {
            out.put(&ctx.limits, "mail.rep.bounce.percent", &labels, Kind::Gauge, percent(u64::from(delivery.bounced), u64::from(delivery.total())));
        }
        if let Some(read) = &found.dmarc {
            let sum = summarise(&read.reports);
            if sum.messages > 0 {
                out.put(&ctx.limits, "mail.rep.dmarc.pass.percent", &labels, Kind::Gauge, percent(sum.passed, sum.messages));
            }
        }
        out
    }
}

/// The server that holds the mail of `domain`: the one the domain names, else the one of the first
/// setup, else the first one that is a mail server.
fn mail_server_of<'a>(workspace: &'a Workspace, domain: &str) -> Option<&'a Server> {
    let named = workspace.domain(domain).and_then(|d| d.mail_server.clone());
    let wanted = named.or_else(|| workspace.onboarding.server.clone());
    match wanted {
        Some(id) => workspace.server(&id),
        None => workspace.servers.iter().find(|s| s.roles.contains(&ServerRole::Mail)),
    }
}

/// The address of a server: the one its check found, else its host when that is an address.
fn address_of(server: &Server) -> Option<String> {
    server.ipv4.clone().or_else(|| server.host.parse::<std::net::IpAddr>().ok().map(|ip| ip.to_string()))
}

/// The reputation sources of a workspace: one for each domain whose mail server has a key and a
/// confirmed code (the two things every action on a server needs). `relay_domains` are the domains that
/// send through a relay.
#[must_use]
pub fn sources(workspace: &Workspace, known_hosts: &Path, ssh: &Arc<dyn SshTransport>, dns: &Arc<dyn DnsLookup>, relay_domains: &[String]) -> Vec<Arc<dyn Source>> {
    let mut out: Vec<Arc<dyn Source>> = Vec::new();
    for domain in &workspace.domains {
        let Some(server) = mail_server_of(workspace, &domain.name) else { continue };
        let Some(target) = target_of(server, known_hosts) else { continue };
        out.push(Arc::new(ReputationSource {
            server: server.id.clone(),
            domain: domain.name.clone(),
            relay: relay_domains.iter().any(|d| d.eq_ignore_ascii_case(&domain.name)),
            ip: address_of(server),
            ssh: ssh.clone(),
            target,
            dns: dns.clone(),
        }));
    }
    out
}

#[cfg(test)]
#[path = "source_reputation_test.rs"]
mod source_reputation_test;
