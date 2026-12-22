//! Mail to a server that asks for no sign-in: a recipient's own mail server (direct delivery) or an SMTP server the person
//! named. Port 25 or the named one, STARTTLS as the settings say, the same client as [`crate::submit`].
//!
//! Whom a person writes to is asked nowhere but at this computer's own DNS: the mail servers of a domain by `azlin-dns`,
//! their addresses by the system.

use std::{
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    sync::{mpsc, Arc},
    thread,
    time::{Duration, Instant},
};

use azlin_dns::{Mx, NoAnswer};
use lettre::transport::smtp::{client::SmtpConnection, extension::ClientId};
use micromail::{message::address_spec, RecipientOutcome, RecipientStatus, Reply};

use crate::{
    send::{helo_name, SendSettings},
    submit::{hand_over, reply_of, tls_parameters, Handing, SubmitFailure},
    tls::describe_error,
};

/// How long connecting to one address may take, and the greeting: some servers let a stranger wait for it.
const GREETING: Duration = Duration::from_secs(20);
/// How long a step of the conversation may take behind it. A server may look at the mail before it answers: ten minutes
/// (RFC 5321 4.5.3.2.6).
const TIMEOUT: Duration = Duration::from_secs(600);
/// How long the good-bye may take.
const GOODBYE: Duration = Duration::from_secs(5);
/// How long all the servers of one domain may take together. A server that says a letter a minute would hold up every
/// other mail otherwise.
const PATIENCE: Duration = Duration::from_secs(20 * 60);
/// The most mail servers of a domain that are tried, and the most addresses of one: a network that blocks the port lets
/// each of them wait to the end.
const MOST_SERVERS: usize = 5;
const MOST_ADDRESSES: usize = 4;

/// Hands `message` over for `recipients`: to the server of `relay`, else to the mail servers of their domain, which `mx`
/// looks up (they all have the same one). One outcome for each recipient. Blocking.
pub(crate) fn deliver(
    settings: &SendSettings,
    relay: Option<(&str, u16)>,
    from: &str,
    recipients: &[String],
    message: &[u8],
    mx: &dyn Fn(&str) -> Result<Option<Vec<Mx>>, NoAnswer>,
) -> Vec<RecipientOutcome> {
    let (known, foreign): (Vec<String>, Vec<String>) = recipients.iter().map(|r| address_spec(r)).partition(|r| r.is_ascii());
    let words = "addresses with non-ASCII characters cannot be sent yet";
    let mut outcomes = all(&foreign, &rejected(Reply::local(553, "5.1.3", words), ""));
    let Some(first) = known.first() else { return outcomes };
    let (hosts, port) = match relay {
        Some((host, port)) => (Ok(vec![host.to_string()]), port),
        None => (mail_servers(&domain_of(first), &domain_of(from), mx), settings.direct_port()),
    };
    // And a second for each 16 KiB: a big mail on a slow line.
    let patience = PATIENCE + Duration::from_secs(message.len() as u64 / (16 * 1024));
    outcomes.extend(match hosts {
        Ok(hosts) => to_one_of(settings, &hosts, port, &address_spec(from), &known, message, patience),
        Err(status) => all(&known, &status),
    });
    outcomes
}

fn domain_of(address: &str) -> String {
    micromail::message::address_domain(address).unwrap_or_default()
}

fn all(recipients: &[String], status: &RecipientStatus) -> Vec<RecipientOutcome> {
    recipients.iter().map(|address| RecipientOutcome { address: address.clone(), status: status.clone() }).collect()
}

fn rejected(reply: Reply, server: &str) -> RecipientStatus {
    RecipientStatus::Rejected { reply, server: server.to_string() }
}

/// The hosts that take mail for `domain`, the first to try first (RFC 5321 5.1): its MX records, the domain itself when it
/// has none, this computer for `localhost`, the address for an IP address; or what becomes of the mail. `own` is the domain
/// of the sender.
fn mail_servers(domain: &str, own: &str, mx: &dyn Fn(&str) -> Result<Option<Vec<Mx>>, NoAnswer>) -> Result<Vec<String>, RecipientStatus> {
    let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    if domain == "localhost" || domain.ends_with(".localhost") {
        return Ok(vec![String::from("127.0.0.1")]);
    }
    let literal = domain.trim_start_matches('[').trim_end_matches(']');
    if literal.parse::<IpAddr>().is_ok() {
        return Ok(vec![literal.to_string()]);
    }
    let later = |why: &str| {
        let hint = "If that stays so, choose an SMTP server under Settings, Sending";
        Err(RecipientStatus::Deferred { reply: None, reason: format!("the mail server of {domain} could not be found: {why}. {hint}") })
    };
    let found = match mx(&domain) {
        Ok(Some(found)) => found,
        // The DNS of a hotel or a company knows no name outside, and that is no news about this one: the person's own
        // domain is there for sure.
        Ok(None) if matches!(mx(&own.to_ascii_lowercase()), Ok(Some(_))) => {
            return Err(rejected(Reply::local(550, "5.1.2", &format!("the domain {domain} does not exist")), ""))
        }
        Ok(None) => return later("the DNS of this network does not know it"),
        Err(NoAnswer) => return later("the DNS of this device did not answer"),
    };
    if found.is_empty() {
        return Ok(vec![domain]);
    }
    let hosts: Vec<String> = found.into_iter().map(|mx| mx.host).filter(|host| is_host(host)).take(MOST_SERVERS).collect();
    if hosts.is_empty() {
        // A record without a host says so (RFC 7505).
        return Err(rejected(Reply::local(556, "5.1.10", &format!("the domain {domain} takes no mail")), ""));
    }
    Ok(hosts)
}

fn is_host(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// What came of one server.
enum Went {
    /// Every recipient has an outcome that stands.
    Done(Vec<RecipientOutcome>),
    /// It has nothing of the mail, and this is what it said: another server of the domain may do.
    Next(Vec<RecipientOutcome>),
}

/// Hands the mail to the first of `hosts` that takes it. Once the text went out to one no other is tried: it may have it.
fn to_one_of(
    settings: &SendSettings,
    hosts: &[String],
    port: u16,
    from: &str,
    recipients: &[String],
    message: &[u8],
    patience: Duration,
) -> Vec<RecipientOutcome> {
    let later = |reason: String| all(recipients, &RecipientStatus::Deferred { reply: None, reason });
    let until = Instant::now() + patience;
    // On a thread of its own: a server can keep every read waiting, and the mail behind this one must not wait with it.
    let job = Arc::new((settings.clone(), from.to_string(), recipients.to_vec(), message.to_vec()));
    let mut last = later(String::from("no mail server to try"));
    let mut is_refused_by_all = true;
    for host in hosts {
        let handing = Arc::new(Handing::default());
        let (tell, told) = mpsc::channel();
        let (work, begun, server) = (job.clone(), handing.clone(), host.clone());
        let started = thread::Builder::new().name(String::from("mail to a server")).spawn(move || {
            let (settings, from, recipients, message) = &*work;
            to_server(settings, &server, port, from, recipients, message, &begun, |went| {
                // Nobody listens any more: the time was up.
                let _ = tell.send(went);
            });
        });
        if let Err(e) = started {
            return later(format!("could not start to send ({e})"));
        }
        match told.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(Went::Done(outcomes)) => return outcomes,
            Ok(Went::Next(outcomes)) => {
                is_refused_by_all &= outcomes.iter().all(|o| matches!(o.status, RecipientStatus::Rejected { .. }));
                last = outcomes;
            }
            Err(_) if handing.stop() => return later(format!("{host} took too long")),
            Err(_) => return later(format!("{host}: no answer after the message was sent; it may have arrived")),
        }
    }
    let wants_us_not = last.iter().all(|o| matches!(o.status, RecipientStatus::Rejected { .. }));
    if wants_us_not && !is_refused_by_all {
        return later(String::from("no mail server of the domain could be reached"));
    }
    last
}

/// One conversation with `host`. What came of it is told before the good-bye, which may take its time.
#[allow(clippy::too_many_arguments)]
fn to_server(
    settings: &SendSettings,
    host: &str,
    port: u16,
    from: &str,
    recipients: &[String],
    message: &[u8],
    handing: &Handing,
    tell: impl FnOnce(Went),
) {
    let mut connection = match connect(settings, host, port, from) {
        Ok(connection) => connection,
        Err(status) => return tell(Went::Next(all(recipients, &status))),
    };
    let outcomes = hand_over(&mut connection, host, from, recipients, message, handing);
    tell(match outcomes {
        // "Not now" for everybody: the next server may say something else.
        Ok(outcomes) if outcomes.iter().all(|o| matches!(o.status, RecipientStatus::Deferred { .. })) => Went::Next(outcomes),
        Ok(outcomes) => Went::Done(outcomes),
        Err(SubmitFailure::Waits(reason) | SubmitFailure::Unreachable(reason)) => {
            let outcomes = all(recipients, &RecipientStatus::Deferred { reply: None, reason });
            if handing.stop() { Went::Next(outcomes) } else { Went::Done(outcomes) }
        }
    });
    let _ = connection.set_timeout(Some(GOODBYE));
    let _ = connection.quit();
}

/// A conversation with `host`, encrypted unless the settings switch that off; or what the recipients are told.
fn connect(settings: &SendSettings, host: &str, port: u16, from: &str) -> Result<SmtpConnection, RecipientStatus> {
    let next = |reason: String| RecipientStatus::Deferred { reply: None, reason };
    // An IPv6 address of a home connection rarely has the reverse name mail servers look for: IPv4 first.
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let mut addresses: Vec<SocketAddr> = (bare, port).to_socket_addrs().map(Iterator::collect).unwrap_or_default();
    addresses.sort_by_key(|address| !address.is_ipv4());
    addresses.truncate(MOST_ADDRESSES);
    if addresses.is_empty() {
        return Err(next(format!("{host}: no address")));
    }
    let hello = ClientId::Domain(helo_name(settings, from));
    let mut connection = SmtpConnection::connect(&addresses[..], Some(GREETING), &hello, None, None).map_err(|e| match reply_of(&e) {
        Some(reply) if reply.is_permanent() => rejected(reply, host),
        Some(reply) => RecipientStatus::Deferred { reason: format!("{host}: {reply}"), reply: Some(reply) },
        None => next(format!("could not connect to {host} port {port} ({e})")),
    })?;
    if !settings.tls.allows_plaintext() {
        if !connection.can_starttls() {
            let _ = connection.quit();
            return Err(next(format!("{host}: TLS required: the server offers no STARTTLS")));
        }
        let memory = &settings.tls_memory;
        tls_parameters(bare, settings.trusted_roots.as_deref(), settings.extra_ca_file.as_deref(), memory)
            .and_then(|tls| connection.starttls(&tls, &hello).map_err(|e| describe_error(memory, bare, &e)))
            .map_err(|why| next(format!("{host}: TLS failed: {why}")))?;
    }
    connection.set_timeout(Some(TIMEOUT)).map_err(|e| next(format!("{host}: {e}")))?;
    Ok(connection)
}

#[cfg(test)]
#[path = "direct_test.rs"]
mod direct_test;
