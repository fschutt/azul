//! The ping of a monitoring service (healthchecks.io style): `<url>/start` when a backup begins,
//! `<url>` when it ends well, `<url>/fail` when it does not. The URL is a secret, so it is read from
//! the environment or the config file (mode 0600), never from a flag, and never printed: an error
//! message that holds it has it taken out. A ping that does not go through never fails a backup.

use std::time::Duration;

use azlin_tls::{
    agents::Agents,
    trust::{Blocked, Trust},
    ClientTls,
};

/// How long a ping may take.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// The most bytes of a body that is sent.
pub const BODY_MAX: usize = 4096;

/// Calls a URL.
pub trait Pinger {
    /// Sends a GET, or a POST with `body` when it is not empty.
    ///
    /// # Errors
    ///
    /// A sentence without the URL in it.
    fn ping(&self, url: &str, body: &str) -> Result<(), String>;
}

/// A text with `secret` taken out.
#[must_use]
pub fn without(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        return text.to_string();
    }
    text.replace(secret, "<ping url>")
}

/// The URL of one kind of ping: the base, with `/start` or `/fail` added.
#[must_use]
pub fn url_for(base: &str, kind: Kind) -> String {
    let trimmed = base.trim_end_matches('/');
    match kind {
        Kind::Start => format!("{trimmed}/start"),
        Kind::Success => trimmed.to_string(),
        Kind::Fail => format!("{trimmed}/fail"),
    }
}

/// Which ping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Start,
    Success,
    Fail,
}

/// Whether a text can be a ping URL: https, or http to this computer, no space, not too long.
#[must_use]
pub fn valid_url(url: &str) -> bool {
    let host_ok = url.strip_prefix("https://").is_some()
        || url
            .strip_prefix("http://")
            .is_some_and(|rest| rest.starts_with("localhost") || rest.starts_with("127.0.0.1") || rest.starts_with("[::1]"));
    host_ok && url.len() <= 2048 && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// The real thing: ureq with rustls and the pure-Rust provider, as the drive uses.
#[derive(Clone, Debug)]
pub struct UreqPinger {
    agents: Agents,
}

impl Default for UreqPinger {
    fn default() -> UreqPinger {
        UreqPinger::new()
    }
}

impl UreqPinger {
    #[must_use]
    pub fn new() -> UreqPinger {
        UreqPinger::believing(Trust::public_of_this_person(), ClientTls::strict())
    }

    /// A pinger that trusts `roots` and nothing else (a test's throw-away root), with the hybrid groups for
    /// every host.
    #[must_use]
    pub fn with_root_certs(roots: ureq::tls::RootCerts) -> UreqPinger {
        UreqPinger::with_policy(roots, ClientTls::strict())
    }

    /// A pinger that trusts `roots` and reaches the hosts `tls` names with a classical group too
    /// (`ClientTls::allowing`: the host, why, who set it).
    #[must_use]
    pub fn with_policy(roots: ureq::tls::RootCerts, tls: ClientTls) -> UreqPinger {
        let blocked = Blocked::none();
        UreqPinger::believing(Ok(Trust { roots, blocked }), tls)
    }

    fn believing(trust: Result<Trust, String>, tls: ClientTls) -> UreqPinger {
        // One TLS configuration for each agent, and the group each host took.
        let make = |tls| {
            let config = ureq::Agent::config_builder()
                .tls_config(tls)
                .http_status_as_error(false)
                .max_redirects(0)
                .timeout_global(Some(TIMEOUT))
                .build();
            ureq::Agent::with_parts(
                config,
                azlin_tls::agents::connector(crate::transport::TLS_MEMORY_HOSTS),
                ureq::unversioned::resolver::DefaultResolver::default(),
            )
        };
        UreqPinger {
            agents: Agents::following(trust, tls, make),
        }
    }
}

impl Pinger for UreqPinger {
    fn ping(&self, url: &str, body: &str) -> Result<(), String> {
        let mut end = body.len().min(BODY_MAX);
        while !body.is_char_boundary(end) {
            end -= 1;
        }
        let body = body.get(..end).unwrap_or("");
        let agents = &self.agents;
        let response = if body.is_empty() {
            agents.for_url(url).get(url).call()
        } else {
            agents.for_url(url).post(url).send(body.as_bytes())
        }
        .map_err(|e| without(&agents.describe(url, &e), url))?;
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(format!("the monitoring service answered with status {status}"))
        }
    }
}
