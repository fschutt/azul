//! The mail server (Stalwart): the length of its queue, the days its certificate has left, and the
//! mail ports as the app sees them from outside.
//!
//! The server's own history timer cannot read the queue (it needs the administrator's secret,
//! which only the Stalwart tool reads, from its own file) and cannot see the ports from outside, so
//! these three numbers are taken by the app while it runs, and the page says so
//! ([`app_only_gaps`]).
//!
//! The queue and the certificate come with a signed order ([`crate::server_orders::watch`]). A mail server that does not say how much waits gives a
//! gap, never a zero.

use std::sync::Arc;

use azlin_metrics::{host::MAIL_PORTS, Kind, Limits};
use azlin_root::names::DnsName;

use crate::{
    metrics::source::{Collected, Context, Gap, Part, Source},
    server_orders::{
        watch::{Asks, Mail, Silent},
        Seen,
    },
    stalwart_ssh::Reach,
    upgrade::parse_not_after,
    words::Words,
};

/// The mail server the app looks at.
#[derive(Clone)]
pub struct MailSource {
    /// The id of the server in the workspace (the label `server`).
    pub server: String,
    pub asks: Arc<dyn Asks>,
    /// Where its ports are looked at from here.
    pub host: String,
    pub reach: Arc<dyn Reach>,
    /// The name of the mail server, the one its certificate is for.
    pub mail_host: String,
}

/// The samples of what the server says about its mail.
#[must_use]
pub fn samples_of(mail: &Mail, server: &str, limits: &Limits) -> Collected {
    let mut out = Collected::default();
    let source = format!("mail:{server}");
    match mail.waiting {
        Seen::Known(waiting) => out.put(limits, "mail.queue.length", &[("server", server)], Kind::Gauge, waiting as f64),
        Seen::NotKnown => out.gaps.push(Gap::not_available(Part::Mail, &source, "queue", Words::new("azworkspace-gap-mail-queue"))),
    }
    let ends = match &mail.certificate_ends {
        Seen::Known(text) => parse_not_after(text.as_str()),
        Seen::NotKnown => None,
    };
    match (ends, &mail.now) {
        (Some(ends), Seen::Known(now)) => out.put(limits, "mail.cert.days", &[("server", server)], Kind::Gauge, (ends as f64 - *now as f64) / 86_400.0),
        (None, _) | (_, Seen::NotKnown) => out.gaps.push(Gap::not_available(Part::Mail, &source, "certificate", Words::new("azworkspace-gap-mail-cert"))),
    }
    out
}

/// The gaps of the numbers that the history timer of the server cannot take, which the app takes
/// while it runs.
#[must_use]
pub fn app_only_gaps(server: &str) -> Vec<Gap> {
    ["queue", "certificate", "ports-outside"]
        .iter()
        .map(|what| Gap::not_available(Part::Mail, &format!("mail:{server}"), what, Words::new(&format!("azworkspace-gap-app-only-{what}"))))
        .collect()
}

impl Source for MailSource {
    fn id(&self) -> String {
        format!("mail:{}", self.server)
    }

    fn part(&self) -> Part {
        Part::Mail
    }

    fn collect(&self, ctx: &Context) -> Collected {
        let gap = |gap: Gap| Collected { gaps: vec![gap], ..Collected::default() };
        let mut out = match DnsName::try_from(self.mail_host.clone()) {
            Err(_) => gap(Gap::not_available(Part::Mail, &self.id(), "queue", Words::new("azworkspace-gap-mail-host"))),
            Ok(host) => match self.asks.look_mail(host) {
                Ok(mail) => samples_of(&mail, &self.server, &ctx.limits),
                Err(why) => gap(match Silent::of(&why) {
                    Silent::Unreachable => Gap::unreachable(Part::Mail, &self.id(), "queue", why),
                    Silent::NoAnswer | Silent::NotAsked => Gap::not_available(Part::Mail, &self.id(), "queue", why),
                }),
            },
        };
        // the ports, from here, all at once (a closed port takes seconds to say no)
        let results: Vec<(u16, bool)> = std::thread::scope(|scope| {
            let handles: Vec<_> = MAIL_PORTS.iter().map(|port| scope.spawn(|| (*port, self.reach.can_connect(&self.host, *port)))).collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for (port, open) in results {
            out.put(&ctx.limits, "mail.port.closed", &[("server", &self.server), ("port", &port.to_string()), ("from", "app")], Kind::State, if open { 0.0 } else { 1.0 });
        }
        out
    }
}
