//! Finding the servers of a mail address: what a person would otherwise type. In this order:
//!
//! 1. the domain's own autoconfig file, `https://autoconfig.<domain>/mail/config-v1.1.xml`;
//! 2. the same file at `https://<domain>/.well-known/autoconfig/mail/config-v1.1.xml`;
//! 3. the SRV records of RFC 6186 (`_imaps._tcp`, `_imap._tcp`, `_submissions._tcp`, `_submission._tcp`);
//! 4. the providers AzMail knows by heart (`account::PROVIDERS`);
//! 5. Mozilla's database of mail providers, `https://autoconfig.thunderbird.net/v1.1/<domain>` - only when the
//!    caller says so ([`Options::isp_database`]: a setting that is off until the owner decides, because the
//!    request tells that service which domain a person is adding).
//!
//! Everything an answer says is untrusted: a host name is checked, a port is a number, a server that would
//! take the password unencrypted is no answer, and the document's size is capped by the transport. The
//! fetches and the lookups are blocking: call from a worker thread. No azul types.

use azul_storage::{CallLimits, HttpCall, Method, Transport};

use crate::account::{self, Security, Server};

/// Where an answer came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The domain's autoconfig file, at `autoconfig.<domain>` or at its `.well-known` path.
    Autoconfig,
    /// The domain's SRV records.
    Srv,
    /// A provider AzMail knows.
    Provider,
    /// Mozilla's database.
    IspDatabase,
}

/// How the login name is made from the address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginName {
    /// The whole address.
    Address,
    /// What is before the `@`.
    LocalPart,
}

/// What was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub imap: Server,
    pub imap_security: Security,
    pub smtp: Server,
    pub login: LoginName,
    pub source: Source,
}

/// What to try.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Options {
    /// Ask Mozilla's database as the last step.
    pub isp_database: bool,
}

/// One SRV record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Srv {
    pub priority: u16,
    pub weight: u16,
    pub port: u16,
    pub target: String,
}

/// Whether `host` is a name a mail server can have: dot-separated labels of letters, digits and hyphens.
#[must_use]
pub fn is_host_name(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// The address's domain when it can stand in a URL and a DNS name.
fn domain_of(email: &str) -> Option<String> {
    let domain = account::email_domain(email)?;
    is_host_name(&domain).then_some(domain)
}

fn percent(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The autoconfig documents to ask for, in order; none for an address without a usable domain.
#[must_use]
pub fn autoconfig_urls(email: &str) -> Vec<String> {
    let Some(domain) = domain_of(email) else {
        return Vec::new();
    };
    let who = percent(email.trim());
    vec![
        format!("https://autoconfig.{domain}/mail/config-v1.1.xml?emailaddress={who}"),
        format!("https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml?emailaddress={who}"),
    ]
}

/// Mozilla's database's document for the address's domain.
#[must_use]
pub fn isp_database_url(email: &str) -> Option<String> {
    domain_of(email).map(|domain| format!("https://autoconfig.thunderbird.net/v1.1/{domain}"))
}

/// The text between `<tag ...>` and `</tag>` of the first such element of `xml` whose opening tag has
/// `attribute="value"` (any when `attribute` is empty).
fn element<'a>(xml: &'a str, tag: &str, attribute: &str, value: &str) -> Option<&'a str> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut from = 0;
    while let Some(at) = xml[from..].find(&open) {
        let start = from + at;
        let rest = &xml[start + open.len()..];
        // `<incomingServer` must not be the start of `<incomingServers`.
        if !rest.starts_with(|c: char| c == '>' || c == '/' || c.is_whitespace()) {
            from = start + open.len();
            continue;
        }
        let head_end = rest.find('>')?;
        let head = &rest[..head_end];
        let wanted = attribute.is_empty()
            || head.contains(&format!("{attribute}=\"{value}\""))
            || head.contains(&format!("{attribute}='{value}'"));
        let body_start = start + open.len() + head_end + 1;
        if wanted {
            let end = xml[body_start..].find(&close)?;
            return Some(&xml[body_start..body_start + end]);
        }
        from = body_start;
    }
    None
}

/// The text of `<tag>` inside `block`, trimmed, the five XML entities decoded.
fn text_of(block: &str, tag: &str) -> Option<String> {
    let text = element(block, tag, "", "")?.trim();
    Some(
        text.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

/// One server of an autoconfig document: its host (the `%EMAIL...%` marks replaced), port, how it is
/// protected and how the login name is made. `None` for a server that would take the password unencrypted
/// or one with a host or a port that is none.
fn server_of(block: &str, email: &str) -> Option<(Server, Security, LoginName)> {
    let local = email.split('@').next().unwrap_or_default();
    let domain = account::email_domain(email)?;
    let host = text_of(block, "hostname")?
        .replace("%EMAILDOMAIN%", &domain)
        .replace("%EMAILLOCALPART%", local)
        .to_ascii_lowercase();
    if !is_host_name(&host) {
        return None;
    }
    let port: u16 = text_of(block, "port")?.parse().ok().filter(|port| *port > 0)?;
    let security = match text_of(block, "socketType")?.to_ascii_uppercase().as_str() {
        "SSL" | "TLS" => Security::Tls,
        "STARTTLS" => Security::StartTls,
        _ => return None,
    };
    let login = match text_of(block, "username").as_deref() {
        Some("%EMAILLOCALPART%") => LoginName::LocalPart,
        _ => LoginName::Address,
    };
    Some((Server { host, port }, security, login))
}

/// The servers an autoconfig document (Mozilla's format, version 1.1) names for `email`: the first IMAP server
/// and the first SMTP server it offers that are encrypted. `None` when it names no usable pair.
#[must_use]
pub fn parse_config(xml: &str, email: &str, source: Source) -> Option<Found> {
    let mut imap = None;
    let mut from = 0;
    while let Some(block) = element(&xml[from..], "incomingServer", "type", "imap") {
        let offset = block.as_ptr() as usize - xml.as_ptr() as usize + block.len();
        imap = server_of(block, email);
        if imap.is_some() {
            break;
        }
        from = offset;
    }
    let mut smtp = None;
    let mut from = 0;
    while let Some(block) = element(&xml[from..], "outgoingServer", "type", "smtp") {
        let offset = block.as_ptr() as usize - xml.as_ptr() as usize + block.len();
        smtp = server_of(block, email);
        if smtp.is_some() {
            break;
        }
        from = offset;
    }
    let (imap, imap_security, login) = imap?;
    let (smtp, _, _) = smtp?;
    Some(Found {
        imap,
        imap_security,
        smtp,
        login,
        source,
    })
}

/// The SRV records an answer packet of DNS holds (what UDP gives: at most 512 bytes). Names are followed
/// through their compression pointers; a malformed packet gives what was read before the fault.
#[must_use]
pub fn parse_srv_answers(packet: &[u8]) -> Vec<Srv> {
    fn name_end(packet: &[u8], mut at: usize) -> Option<usize> {
        loop {
            let len = *packet.get(at)?;
            if len & 0xC0 == 0xC0 {
                return Some(at + 2);
            }
            if len == 0 {
                return Some(at + 1);
            }
            at += 1 + len as usize;
        }
    }
    fn name_at(packet: &[u8], mut at: usize) -> Option<String> {
        let mut out = String::new();
        let mut jumps = 0;
        loop {
            let len = *packet.get(at)? as usize;
            if len & 0xC0 == 0xC0 {
                jumps += 1;
                if jumps > 8 {
                    return None;
                }
                at = ((len & 0x3F) << 8) | usize::from(*packet.get(at + 1)?);
                continue;
            }
            if len == 0 {
                return Some(out);
            }
            let label = packet.get(at + 1..at + 1 + len)?;
            if !out.is_empty() {
                out.push('.');
            }
            out.push_str(&String::from_utf8_lossy(label).to_ascii_lowercase());
            at += 1 + len;
        }
    }
    let be16 = |at: usize| -> Option<u16> { Some(u16::from_be_bytes([*packet.get(at)?, *packet.get(at + 1)?])) };
    let mut found = Vec::new();
    let (Some(questions), Some(answers)) = (be16(4), be16(6)) else {
        return found;
    };
    let mut at = 12;
    for _ in 0..questions {
        let Some(end) = name_end(packet, at) else {
            return found;
        };
        at = end + 4;
    }
    for _ in 0..answers {
        let Some(end) = name_end(packet, at) else {
            return found;
        };
        let (Some(kind), Some(length)) = (be16(end), be16(end + 8)) else {
            return found;
        };
        let data = end + 10;
        if kind == 33 {
            let (Some(priority), Some(weight), Some(port), Some(target)) =
                (be16(data), be16(data + 2), be16(data + 4), name_at(packet, data + 6))
            else {
                return found;
            };
            found.push(Srv {
                priority,
                weight,
                port,
                target,
            });
        }
        at = data + length as usize;
    }
    found
}

/// The usable target of a service's SRV records: the lowest priority, the highest weight, its host a name
/// (a target of `.` says the service is not offered).
fn best(mut records: Vec<Srv>) -> Option<Server> {
    records.retain(|r| r.port > 0 && is_host_name(&r.target));
    records.sort_by(|a, b| (a.priority, std::cmp::Reverse(a.weight)).cmp(&(b.priority, std::cmp::Reverse(b.weight))));
    records.into_iter().next().map(|r| Server {
        host: r.target,
        port: r.port,
    })
}

/// Finds the servers of `email`. `get` fetches a document (`None`: no answer, or not a 200); `srv` looks the
/// SRV records of a name up (empty: none). See the module's list for the order.
pub fn discover_with(
    email: &str,
    options: Options,
    get: &mut dyn FnMut(&str) -> Option<String>,
    srv: &mut dyn FnMut(&str) -> Vec<Srv>,
) -> Option<Found> {
    let domain = domain_of(email)?;
    for url in autoconfig_urls(email) {
        if let Some(found) = get(&url).and_then(|xml| parse_config(&xml, email, Source::Autoconfig)) {
            return Some(found);
        }
    }
    // SRV (RFC 6186): the mail server by IMAPS, else IMAP (which must start TLS); the outgoing one by
    // submissions, else submission.
    let imaps = best(srv(&format!("_imaps._tcp.{domain}")));
    let imap = imaps.clone().or_else(|| best(srv(&format!("_imap._tcp.{domain}"))));
    if let Some(imap) = imap {
        let smtp = best(srv(&format!("_submissions._tcp.{domain}")))
            .or_else(|| best(srv(&format!("_submission._tcp.{domain}"))))
            .or_else(|| account::guess_servers(email).map(|(_, smtp)| smtp))?;
        return Some(Found {
            imap_security: if imaps.is_some() { Security::Tls } else { Security::StartTls },
            imap,
            smtp,
            login: LoginName::Address,
            source: Source::Srv,
        });
    }
    if let Some(provider) = account::provider_for(email) {
        return Some(Found {
            imap: Server {
                host: provider.imap.0.to_string(),
                port: provider.imap.1,
            },
            imap_security: Security::Tls,
            smtp: Server {
                host: provider.smtp.0.to_string(),
                port: provider.smtp.1,
            },
            login: LoginName::Address,
            source: Source::Provider,
        });
    }
    if options.isp_database {
        let url = isp_database_url(email)?;
        return get(&url).and_then(|xml| parse_config(&xml, email, Source::IspDatabase));
    }
    None
}

/// [`discover_with`] over the network: documents through `transport`, SRV records over DNS (UDP).
pub fn discover(email: &str, options: Options, transport: &dyn Transport) -> Option<Found> {
    let mut get = |url: &str| {
        let call = HttpCall {
            method: Method::Get,
            url: url.to_string(),
            headers: vec![(String::from("Accept"), String::from("application/xml, text/xml"))],
            body: Vec::new(),
            content_type: String::new(),
            limits: CallLimits::json(),
        };
        let reply = transport.send(&call).ok()?;
        (reply.status == 200).then(|| String::from_utf8_lossy(&reply.body).into_owned())
    };
    let mut srv = |name: &str| {
        // Two seconds a server: a wizard that waits for a name server that is down is worse than none.
        let dns = microdns::DnsConfig {
            timeout: 2,
            ..microdns::DnsConfig::default()
        };
        microdns::lookup_dns_records(name, 33, Some(dns))
            .map(|packet| parse_srv_answers(&packet))
            .unwrap_or_default()
    };
    discover_with(email, options, &mut get, &mut srv)
}

#[cfg(test)]
#[path = "autoconfig_test.rs"]
mod autoconfig_test;
