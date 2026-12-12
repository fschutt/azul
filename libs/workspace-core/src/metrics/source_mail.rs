//! The mail server (Stalwart): the length of its queue, the days its certificate has left, and the
//! mail ports as the app sees them from outside.
//!
//! The server's own history timer cannot read the queue (it needs the administrator's secret,
//! which only the Stalwart tool reads, from its own file) and cannot see the ports from outside, so
//! these three numbers are taken by the app while it runs, and the page says so
//! ([`app_only_gaps`]).
//!
//! The queue is read with the tool of the server, the way the install reads the domains, through the
//! object `QueuedMessage`. It is a plain count of the lines the tool prints. When the tool does not
//! know the object (another version of Stalwart), the number is a gap, never a zero.

use std::{sync::Arc, time::Duration};

use crate::{
    metrics::source::{Collected, Context, Gap, Part, Source},
    ssh::{SshTransport, Target},
    stalwart_ssh::Reach,
    words::Words,
};
use azlin_metrics::{host::MAIL_PORTS, Kind, Limits};

/// How long the look at the mail server may take.
pub const LOOK_TIMEOUT: Duration = Duration::from_secs(30);

/// The mail server the app looks at.
#[derive(Clone)]
pub struct MailSource {
    /// The id of the server in the workspace (the label `server`).
    pub server: String,
    pub ssh: Arc<dyn SshTransport>,
    pub target: Target,
    pub reach: Arc<dyn Reach>,
    /// The name of the mail server, the one its certificate is for.
    pub mail_host: String,
}

fn host_ok(host: &str) -> bool {
    !host.is_empty() && host.len() <= 253 && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

/// The script that reads the queue and the certificate. `None` for a name that is no host name (it
/// goes into the script).
#[must_use]
pub fn script(mail_host: &str) -> Option<String> {
    host_ok(mail_host).then(|| {
        format!(
            "set -u\nif [ \"$(id -u)\" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi\n{}\
             if Q=$(cli query QueuedMessage --json --fields id 2>/dev/null); then echo \"QUEUE=$(printf '%s\\n' \"$Q\" | grep -c '[^[:space:]]')\"; else echo QUEUE=unknown; fi\n\
             END=$(echo | openssl s_client -connect 127.0.0.1:443 -servername '{mail_host}' 2>/dev/null | openssl x509 -noout -enddate 2>/dev/null | sed 's/^notAfter=//')\n\
             if [ -n \"$END\" ] && E=$(date -d \"$END\" +%s 2>/dev/null); then echo \"CERT_END=$E\"; else echo CERT_END=none; fi\n\
             echo \"NOW=$(date +%s)\"\n",
            crate::stalwart_plan::CLI_FUNCTION
        )
    })
}

fn value<'a>(stdout: &'a str, key: &str) -> Option<&'a str> {
    stdout.lines().find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('=')).map(str::trim)
}

/// The samples of the answer of [`script`].
#[must_use]
pub fn parse(stdout: &str, server: &str, limits: &Limits) -> Collected {
    let mut out = Collected::default();
    let source = format!("mail:{server}");
    match value(stdout, "QUEUE").and_then(|v| v.parse::<u64>().ok()) {
        Some(n) => out.put(limits, "mail.queue.length", &[("server", server)], Kind::Gauge, n as f64),
        None => out.gaps.push(Gap::not_available(Part::Mail, &source, "queue", Words::new("azworkspace-gap-mail-queue"))),
    }
    let end = value(stdout, "CERT_END").and_then(|v| v.parse::<i64>().ok());
    let now = value(stdout, "NOW").and_then(|v| v.parse::<i64>().ok());
    match (end, now) {
        (Some(end), Some(now)) => out.put(limits, "mail.cert.days", &[("server", server)], Kind::Gauge, (end - now) as f64 / 86_400.0),
        _ => out.gaps.push(Gap::not_available(Part::Mail, &source, "certificate", Words::new("azworkspace-gap-mail-cert"))),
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
        let mut out = match script(&self.mail_host) {
            None => {
                let mut empty = Collected::default();
                empty.gaps.push(Gap::not_available(Part::Mail, &self.id(), "queue", Words::new("azworkspace-gap-mail-host")));
                empty
            }
            Some(script) => match self.ssh.run(&self.target, &script, LOOK_TIMEOUT) {
                Ok(output) => parse(&output.stdout, &self.server, &ctx.limits),
                Err(why) => {
                    let mut empty = Collected::default();
                    empty.gaps.push(Gap::unreachable(Part::Mail, &self.id(), "queue", why));
                    empty
                }
            },
        };
        // the ports, from here, all at once (a closed port takes seconds to say no)
        let host = self.target.host.clone();
        let results: Vec<(u16, bool)> = std::thread::scope(|scope| {
            let handles: Vec<_> = MAIL_PORTS.iter().map(|port| scope.spawn(|| (*port, self.reach.can_connect(&host, *port)))).collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for (port, open) in results {
            out.put(&ctx.limits, "mail.port.closed", &[("server", &self.server), ("port", &port.to_string()), ("from", "app")], Kind::State, if open { 0.0 } else { 1.0 });
        }
        out
    }
}
