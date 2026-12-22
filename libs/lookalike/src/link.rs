//! Where a link really goes, read from its address alone: nothing is opened and nobody is asked.
//!
//! The address is read as a browser reads it (the URL rules of the WHATWG and the mapping of UTS 46), because a link shown
//! as going to one place while the browser goes to another is worse than no look at all. A program opens only what
//! [`read`] understood.

use crate::{
    host::{is_left_out, plain_letters, Host},
    is_invisible, readable, registered,
};

/// How much of what stands behind the host is looked at.
const MOST_BEHIND: usize = 8192;
/// The longest text of a link that can be an address.
const MOST_SHOWN: usize = 2048;

/// What a link's address says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The host it goes to, lower case, without the port. Behind a service that looks at links on their way
    /// (`through`) it is the host that service leads to.
    pub host: String,
    /// The host is a number (an IPv4 or IPv6 address), and not one of the person's own network.
    pub number: bool,
    /// A name stands before an `@`: `https://paypal.com@evil.example` goes to evil.example.
    pub before_at: Option<String>,
    /// A service that hides the real target behind a short address.
    pub short: bool,
    /// A second address inside this one, to which the first may lead on.
    pub inside: Option<String>,
    /// A firm's mail server wrote the link anew, so that each click passes a check: the name of that service.
    pub through: Option<String>,
    /// A place where everybody can put a page without a name of their own (`ipfs.io`, `sites.google.com`, `x.pages.dev`).
    pub free_page: bool,
}

/// Services whose addresses say nothing about the target.
static SHORT: &[&str] = &[
    "bit.ly",
    "bitly.com",
    "tinyurl.com",
    "t.co",
    "goo.gl",
    "ow.ly",
    "is.gd",
    "v.gd",
    "buff.ly",
    "rebrand.ly",
    "cutt.ly",
    "shorturl.at",
    "rb.gy",
    "t.ly",
    "s.id",
    "lnkd.in",
    "tiny.cc",
    "qrco.de",
    "kurzelinks.de",
    "short.io",
    "bl.ink",
    "dub.sh",
    "urlz.fr",
    "l.ead.me",
];

/// Advertising services that lead on to any address: they stand in frauds because filters know their names.
static LEADS_ON: &[&str] = &[
    "googleads.g.doubleclick.net",
    "adclick.g.doubleclick.net",
    "www.googleadservices.com",
    "digidip.net",
    "ad.doubleclick.net",
];

/// Where a page costs nothing and needs no name, beside the hosts below a private suffix.
static FREE_PAGES: &[&str] = &[
    "ipfs.io",
    "ipfs.dweb.link",
    "cloudflare-ipfs.com",
    "sites.google.com",
    "docs.google.com",
    "forms.gle",
    "storage.googleapis.com",
    "forms.office.com",
    "jotform.com",
    "typeform.com",
    "notion.site",
    "canva.site",
    "wixsite.com",
    "weebly.com",
];

/// Services of firms' mail servers that write the links of a mail anew and lead on to the real target, and where in the
/// address it stands.
#[derive(Clone, Copy)]
enum Filter {
    /// `?url=`, percent-encoded.
    Safelinks,
    /// `?u=`, with `-` for `%` and `_` for `/`.
    DefenseTwo,
    /// `/v3/__ADDRESS__;`
    DefenseThree,
}

fn filter_of(host: &str, behind: &str) -> Option<Filter> {
    if host
        .strip_suffix("safelinks.protection.outlook.com")
        .is_some_and(|front| front.is_empty() || front.ends_with('.'))
    {
        Some(Filter::Safelinks)
    } else if host == "urldefense.proofpoint.com"
        || (host == "urldefense.com" && behind.starts_with("/v2/"))
    {
        Some(Filter::DefenseTwo)
    } else if host == "urldefense.com" && behind.starts_with("/v3/__") {
        Some(Filter::DefenseThree)
    } else {
        None
    }
}

/// The address a filter leads on to, from its one place.
fn behind_filter(filter: Filter, behind: &str) -> Option<String> {
    let parameter = |name: &str| {
        let query = behind.split_once('?')?.1.split('#').next()?;
        // the first one of the name, as the services take it
        query.split('&').find_map(|pair| {
            pair.split_once('=')
                .filter(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.to_string())
        })
    };
    match filter {
        Filter::Safelinks => parameter("url").map(|url| decoded(&url)),
        Filter::DefenseTwo => {
            parameter("u").map(|u| decoded(&u.replace('-', "%").replace('_', "/")))
        }
        Filter::DefenseThree => behind
            .strip_prefix("/v3/__")?
            .split("__;")
            .next()
            .map(str::to_string),
    }
}

/// The letters behind `%41`. What is no such code stays.
fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match code {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The number that digits stand for. No sign, no blank: the standard library takes a `+`.
fn number(digits: &str, base: u32) -> Option<u64> {
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(base)) {
        return None;
    }
    u64::from_str_radix(digits, base).ok()
}

/// The numbers of an IPv4 address in any of the forms a browser takes: `192.0.2.1`, `3221225985`, `0xC0.0.2.1`.
fn ipv4(host: &str) -> Option<[u8; 4]> {
    let mut numbers = Vec::new();
    for part in host.split('.') {
        numbers.push(match part.strip_prefix("0x") {
            Some("") => 0,
            Some(hex) => number(hex, 16)?,
            None if part.len() > 1 && part.starts_with('0') => number(part, 8)?,
            None => number(part, 10)?,
        });
    }
    let last = numbers.pop()?;
    if numbers.len() > 3 || numbers.iter().any(|n| *n > 255) {
        return None;
    }
    let room = 8 * (4 - u32::try_from(numbers.len()).ok()?);
    if last >= 1u64 << room {
        return None;
    }
    let mut whole = last;
    for (at, number) in numbers.iter().enumerate() {
        whole |= number << (24 - 8 * u32::try_from(at).ok()?);
    }
    u32::try_from(whole).ok().map(u32::to_be_bytes)
}

/// An address of the home or office network, or of this computer: routers and printers have no name.
fn is_near_by(address: [u8; 4]) -> bool {
    matches!(address, [10 | 127, ..] | [192, 168, ..] | [169, 254, ..])
        || (address[0] == 172 && (16..32).contains(&address[1]))
}

/// Whether an IPv6 address is this computer or one of the home network (`fe80::/10`, `fc00::/7`).
fn is_near_by_six(six: &str) -> bool {
    let first = six.split(':').next().unwrap_or("");
    six == "::1"
        || (first.len() == 4
            && ["fe8", "fe9", "fea", "feb", "fc", "fd"]
                .iter()
                .any(|start| first.starts_with(start)))
}

/// Reads the address of a web link (`http`, `https`, or one that begins with `//` or `www.`). `None` for everything else:
/// `mailto:`, a place in the same message, an address no browser opens. Whoever opens links opens only what was read here.
#[must_use]
pub fn read(address: &str) -> Option<Link> {
    let (link, behind) = read_one(address)?;
    if let Some(filter) = filter_of(&link.host, &behind) {
        // the target is read like any other link, with everything that can be wrong with it. When it cannot be read, the
        // filter's own host is all that is known
        if let Some((target, _)) =
            behind_filter(filter, &behind).and_then(|target| read_one(&target))
        {
            return Some(Link {
                through: Some(link.host),
                ..target
            });
        }
    }
    Some(link)
}

/// One address without what a filter leads on to, and what stands behind its host.
fn read_one(address: &str) -> Option<(Link, String)> {
    // a browser drops line ends and tabs, takes `\` for `/`, and does not care for capitals in front
    let text: String = address
        .trim_matches(|c: char| c.is_control() || c == ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .map(|c| if c == '\\' { '/' } else { c })
        .collect();
    let starts = |with: &str| {
        text.get(..with.len())
            .is_some_and(|front| front.eq_ignore_ascii_case(with))
    };
    let rest = if starts("https:") {
        &text[6..]
    } else if starts("http:") {
        &text[5..]
    } else if starts("//") || starts("www.") {
        &text[..]
    } else {
        return None;
    };
    let rest = rest.trim_start_matches('/');
    // all of it, however long: what stands before the last `@` is only a user's name
    let (front, behind) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let (user, host) = front
        .rsplit_once('@')
        .map_or((None, front), |(user, host)| (Some(user), host));
    let host: String = decoded(host).chars().filter(|c| !is_left_out(*c)).collect();
    let host = plain_letters(&host);
    let (host, number) = if let Some(six) = host.strip_prefix('[') {
        let six = six.split(']').next().unwrap_or("").to_string();
        if six.is_empty()
            || !six
                .chars()
                .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.'))
        {
            return None;
        }
        let near = is_near_by_six(&six);
        (six, !near)
    } else {
        // the port was split off before anything was decoded: `paypal.com%3a.evil.example` is no address
        let host = match host.split_once(':') {
            Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) => name,
            Some(_) => return None,
            None => &host,
        };
        let host = host.strip_suffix('.').unwrap_or(host).to_string();
        match ipv4(&host) {
            Some(four) => (four.map(|n| n.to_string()).join("."), !is_near_by(four)),
            // a single word is a computer of the own network
            None if !host.contains('.')
                && !host.is_empty()
                && host
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') =>
            {
                (host, false)
            }
            None => {
                Host::parse(&host)?;
                (host, false)
            }
        }
    };
    let before_at = user.and_then(|u| {
        // "name:password" is a sign-in; a name with a dot in it wants to be read as the target
        let user: String = decoded(&u.chars().take(MOST_BEHIND).collect::<String>());
        let name = user
            .split([':', '/', '?', '#', '@'])
            .find(|w| Host::parse(w).is_some())?
            .to_string();
        Some(name.to_lowercase())
    });
    let short = SHORT
        .iter()
        .chain(LEADS_ON)
        .any(|s| host == *s || host.strip_suffix(s).is_some_and(|front| front == "www."));
    let below = |list: &[&str]| {
        list.iter().any(|s| {
            host == *s
                || host
                    .strip_suffix(s)
                    .is_some_and(|front| front.ends_with('.'))
        })
    };
    let free_page = below(FREE_PAGES) || Host::parse(&host).is_some_and(|h| h.hosted);
    let behind: String = behind.chars().take(MOST_BEHIND).collect();
    let inside = inner(&behind)
        .into_iter()
        .find(|inner| registered(inner) != registered(&host));
    Some((
        Link {
            host,
            number,
            before_at,
            short,
            inside,
            through: None,
            free_page,
        },
        behind,
    ))
}

/// The hosts of the addresses that stand inside the path or the query, plain or as `%3A%2F%2F`.
fn inner(behind: &str) -> Vec<String> {
    let once = decoded(behind);
    let plain = if once.contains("://") {
        once
    } else {
        decoded(&once)
    };
    let lower = plain.to_ascii_lowercase();
    lower
        .match_indices("http")
        .filter(|(at, _)| {
            lower[*at..].starts_with("http://") || lower[*at..].starts_with("https://")
        })
        .take(20)
        .filter_map(|(at, _)| {
            let end = plain[at..]
                .find(['&', '"', '\'', ' '])
                .map_or(plain.len(), |end| at + end);
            // only its host: what is inside of it again does not matter
            let address: String = plain[at..end].chars().take(1000).collect();
            host_of(&address)
        })
        .collect()
}

/// The host of an address, by the rules of [`read`], without looking further.
fn host_of(address: &str) -> Option<String> {
    let rest = address.split_once("//")?.1.replace('\\', "/");
    let front = rest.trim_start_matches('/').split(['/', '?', '#']).next()?;
    let host = front.rsplit('@').next()?.split(':').next()?.to_string();
    Host::parse(&host).map(|h| h.text())
}

impl Link {
    /// The host as a person can read it, with the form of the network when a letter is foreign.
    #[must_use]
    pub fn shown(&self) -> String {
        if self.number {
            self.host.clone()
        } else {
            readable(&self.host)
        }
    }
}

/// The host a link's text shows, when the text is an address and nothing else: `www.example.com/konto`, `› example.com`.
/// `None` for words ("Read more"), a mail address, a file name, an address cut short (`www.example...`), and an address in a
/// sentence: "Rate us on example.com" names a site and does not pretend to lead there.
#[must_use]
pub fn shown_host(text: &str) -> Option<String> {
    let text: String = text
        .chars()
        .take(MOST_SHOWN + 1)
        .filter(|c| !is_invisible(*c))
        .collect();
    if text.len() > MOST_SHOWN {
        return None;
    }
    let mut words = text
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric));
    let word = words.next()?;
    words.next().is_none().then(|| shown_word(word)).flatten()
}

fn shown_word(word: &str) -> Option<String> {
    if word.ends_with("...") || word.ends_with('…') || word.contains('@') {
        return None;
    }
    let word = word.trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '/' | '-' | '_'));
    let lower = word.to_lowercase();
    let schemed = lower.starts_with("https://") || lower.starts_with("http://");
    let host = if schemed || lower.starts_with("www.") {
        read(&lower)?.host
    } else {
        lower.split(['/', '?', '#', ':']).next()?.to_string()
    };
    let parsed = Host::parse(&host)?;
    // "invoice.pdf", "node.js" and "St.Gallen" are no addresses: without www or https only a common ending counts
    let common = [
        "com", "de", "net", "org", "at", "ch", "eu", "co.uk", "fr", "it", "es", "nl", "info", "me",
        "co", "io", "tv", "biz",
    ];
    (schemed || lower.starts_with("www.") || common.contains(&parsed.ending().as_str()))
        .then(|| parsed.text())
}

/// Whether two hosts belong to one owner as far as their names say: one registered domain, or two domains of one company
/// of the list.
#[must_use]
pub fn same_owner(a: &str, b: &str) -> bool {
    let (Some(a), Some(b)) = (Host::parse(a), Host::parse(b)) else {
        return a == b;
    };
    if a.odd || b.odd {
        // it only seems to be the other one
        return a == b;
    }
    a == b
        || (a.registered().is_some() && a.registered() == b.registered())
        || crate::companies::COMPANIES
            .iter()
            .any(|c| c.owns_host(&a) && c.owns_host(&b))
}

#[cfg(test)]
#[path = "link_test.rs"]
mod link_test;
