//! "Who looks after your domain?": the providers the app knows, as one table of data.
//!
//! A new provider is a new row of [`PRESETS`], not new code. The table says how the app
//! recognises a provider (the name servers of the DNS host, the id and name of the seller in
//! RDAP), what the app can do with it, where the user clicks when the app cannot write the lines,
//! and where a name is searched. Names are text only: no logo, no brand art.
//!
//! Two facts are kept apart on purpose. The **DNS host** is who answers for the domain (its name
//! servers). The **seller** is the registrar the domain was bought from (RDAP). A domain sold by
//! one company can have its DNS at another. The DNS host decides the path, the seller decides
//! where the user goes to change name servers.
//!
//! The marks of the research (read on the official page, or reported by a third party) are in the
//! planning notes. Where the table says "not verified" there, the row has `search_prefills:
//! false` and the page shows a "Copy the name" button next to "Open the seller's page".

use crate::{domain_connect::percent_encode, words::Words};

/// What the app does with the DNS of the provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Api {
    /// The app writes the lines with a token the user pastes (first release: Cloudflare).
    Native,
    /// The provider has an API that fits. Where a writer for it exists (see `providers`), the app
    /// writes with a key the user pastes; the page keeps this value so Cloudflare stays the only
    /// path with a token of its own and a Domain Connect probe. Without a writer: rows.
    Planned,
    /// No API, or one that does not fit a phone (an allow-listed address, a password and a 2FA
    /// secret). Rows only.
    RowsOnly,
}

/// One provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preset {
    /// A short stable id (`cloudflare`), saved in the workspace.
    pub id: &'static str,
    /// The name as the provider writes it. A proper noun: it is not translated.
    pub name: &'static str,
    /// Patterns of the name servers (see [`pattern_matches`]).
    pub name_servers: &'static [&'static str],
    /// The IANA registrar ids of the seller (RDAP `publicIds`).
    pub iana_ids: &'static [u32],
    /// Lower-case parts of the seller's name, for a seller with no id in the answer.
    pub registrar_names: &'static [&'static str],
    pub api: Api,
    /// The provider offers Domain Connect for some templates. Whether it takes OUR template is
    /// decided by the probe at run time, never by this flag.
    pub domain_connect: bool,
    /// The address of the provider's search page for a name; `{name}` is replaced.
    pub search_url: &'static str,
    /// The page fills in the name from the address (read on the page, not reported).
    pub search_prefills: bool,
    /// The hosts of the provider; a search page is on one of them.
    pub hosts: &'static [&'static str],
    /// Where to click to add a line by hand (key of the resources).
    pub where_key: &'static str,
    /// The one trap that matters, in a sentence (key of the resources).
    pub trap_key: Option<&'static str>,
}

/// The providers, in the order the page shows them: Cloudflare first (the app can write DNS
/// there), then the others.
pub static PRESETS: [Preset; 13] = [
    Preset {
        id: "cloudflare",
        name: "Cloudflare",
        name_servers: &["*.ns.cloudflare.com"],
        iana_ids: &[1910],
        registrar_names: &["cloudflare"],
        api: Api::Native,
        domain_connect: true,
        search_url: "https://www.cloudflare.com/domains/search/?q={name}",
        search_prefills: true,
        hosts: &["cloudflare.com"],
        where_key: "azworkspace-preset-cloudflare-where",
        trap_key: Some("azworkspace-preset-cloudflare-trap"),
    },
    Preset {
        id: "godaddy",
        name: "GoDaddy",
        name_servers: &["ns*.domaincontrol.com"],
        iana_ids: &[146],
        registrar_names: &["godaddy"],
        api: Api::Planned,
        domain_connect: true,
        search_url: "https://www.godaddy.com/domainsearch/find?domainToCheck={name}",
        search_prefills: false,
        hosts: &["godaddy.com"],
        where_key: "azworkspace-preset-godaddy-where",
        trap_key: Some("azworkspace-preset-godaddy-trap"),
    },
    Preset {
        id: "namecheap",
        name: "Namecheap",
        name_servers: &["dns*.registrar-servers.com", "pdns*.registrar-servers.com"],
        iana_ids: &[1068],
        registrar_names: &["namecheap"],
        api: Api::RowsOnly,
        domain_connect: false,
        search_url: "https://www.namecheap.com/domains/registration/results/?domain={name}",
        search_prefills: false,
        hosts: &["namecheap.com"],
        where_key: "azworkspace-preset-namecheap-where",
        trap_key: Some("azworkspace-preset-namecheap-trap"),
    },
    Preset {
        id: "porkbun",
        name: "Porkbun",
        name_servers: &["*.ns.porkbun.com"],
        iana_ids: &[1861],
        registrar_names: &["porkbun"],
        api: Api::Planned,
        domain_connect: false,
        search_url: "https://porkbun.com/checkout/search?q={name}",
        search_prefills: true,
        hosts: &["porkbun.com"],
        where_key: "azworkspace-preset-porkbun-where",
        trap_key: Some("azworkspace-preset-porkbun-trap"),
    },
    Preset {
        id: "gandi",
        name: "Gandi",
        name_servers: &["ns-*.gandi.net", "*.dns.gandi.net"],
        iana_ids: &[81],
        registrar_names: &["gandi"],
        api: Api::Planned,
        domain_connect: false,
        search_url: "https://www.gandi.net/en/domain",
        search_prefills: false,
        hosts: &["gandi.net"],
        where_key: "azworkspace-preset-gandi-where",
        trap_key: Some("azworkspace-preset-gandi-trap"),
    },
    Preset {
        id: "ionos",
        name: "IONOS",
        name_servers: &["ns*.ui-dns.com", "ns*.ui-dns.biz", "ns*.ui-dns.de", "ns*.ui-dns.org"],
        iana_ids: &[83],
        registrar_names: &["ionos", "1&1"],
        api: Api::Planned,
        domain_connect: true,
        search_url: "https://www.ionos.com/domains/domain-names",
        search_prefills: false,
        hosts: &["ionos.com", "ionos.de"],
        where_key: "azworkspace-preset-ionos-where",
        trap_key: Some("azworkspace-preset-ionos-trap"),
    },
    Preset {
        id: "hetzner",
        name: "Hetzner",
        name_servers: &["*.ns.hetzner.com", "*.ns.hetzner.de"],
        iana_ids: &[828],
        registrar_names: &["hetzner"],
        api: Api::Planned,
        domain_connect: false,
        search_url: "https://www.hetzner.com/",
        search_prefills: false,
        hosts: &["hetzner.com", "hetzner.de"],
        where_key: "azworkspace-preset-hetzner-where",
        trap_key: Some("azworkspace-preset-hetzner-trap"),
    },
    Preset {
        id: "ovh",
        name: "OVHcloud",
        name_servers: &["dns*.ovh.net", "ns*.ovh.net", "dns*.anycast.me", "ns*.anycast.me"],
        iana_ids: &[433],
        registrar_names: &["ovh"],
        api: Api::Planned,
        domain_connect: false,
        search_url: "https://www.ovhcloud.com/en/domains/",
        search_prefills: false,
        hosts: &["ovhcloud.com", "ovh.com"],
        where_key: "azworkspace-preset-ovh-where",
        trap_key: Some("azworkspace-preset-ovh-trap"),
    },
    Preset {
        id: "squarespace",
        name: "Squarespace",
        name_servers: &["ns0*.squarespacedns.com", "ns-cloud-*.googledomains.com"],
        iana_ids: &[895, 3827],
        registrar_names: &["squarespace", "google domains"],
        api: Api::RowsOnly,
        domain_connect: true,
        search_url: "https://domains.squarespace.com/",
        search_prefills: false,
        hosts: &["squarespace.com"],
        where_key: "azworkspace-preset-squarespace-where",
        trap_key: Some("azworkspace-preset-squarespace-trap"),
    },
    Preset {
        id: "strato",
        name: "Strato",
        name_servers: &["docks*.rzone.de", "shades*.rzone.de"],
        iana_ids: &[],
        registrar_names: &["strato"],
        api: Api::RowsOnly,
        domain_connect: false,
        search_url: "https://www.strato.de/domains/",
        search_prefills: false,
        hosts: &["strato.de", "strato.com"],
        where_key: "azworkspace-preset-strato-where",
        trap_key: Some("azworkspace-preset-strato-trap"),
    },
    Preset {
        id: "inwx",
        name: "INWX",
        name_servers: &["ns*.inwx.de", "ns*.inwx.eu", "ns.inwx.*"],
        iana_ids: &[1420],
        registrar_names: &["inwx"],
        api: Api::RowsOnly,
        domain_connect: false,
        search_url: "https://www.inwx.com/en/domain/check?domain={name}",
        search_prefills: true,
        hosts: &["inwx.com", "inwx.de"],
        where_key: "azworkspace-preset-inwx-where",
        trap_key: None,
    },
    Preset {
        id: "hostinger",
        name: "Hostinger",
        name_servers: &["ns*.dns-parking.com", "*.ns.hostinger.com"],
        iana_ids: &[1636],
        registrar_names: &["hostinger"],
        api: Api::Planned,
        domain_connect: false,
        search_url: "https://www.hostinger.com/domain-name-search",
        search_prefills: false,
        hosts: &["hostinger.com"],
        where_key: "azworkspace-preset-hostinger-where",
        trap_key: Some("azworkspace-preset-hostinger-trap"),
    },
    // Epik: the name servers are the two in its API description (read 2026-12-09), the id is
    // "Epik LLC" in the IANA list of registrars (read 2026-12-09). The search page was not read.
    Preset {
        id: "epik",
        name: "Epik",
        name_servers: &["ns*.epik.com"],
        iana_ids: &[617],
        registrar_names: &["epik"],
        api: Api::Planned,
        domain_connect: false,
        search_url: "https://www.epik.com/",
        search_prefills: false,
        hosts: &["epik.com"],
        where_key: "azworkspace-preset-epik-where",
        trap_key: None,
    },
];

/// The preset with this id.
#[must_use]
pub fn by_id(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// Whether a host name fits a pattern of [`Preset::name_servers`]. A pattern is matched whole,
/// label by label. `*` stands for any run of letters, digits and hyphens inside one label, even an
/// empty one, and never crosses a dot: `ns*.domaincontrol.com` fits `ns12.domaincontrol.com`,
/// `*.ns.cloudflare.com` fits `ada.ns.cloudflare.com`. The host is compared without case and
/// without a trailing dot.
#[must_use]
pub fn pattern_matches(pattern: &str, host: &str) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let pattern = pattern.to_ascii_lowercase();
    let host_labels: Vec<&str> = host.split('.').collect();
    let pattern_labels: Vec<&str> = pattern.split('.').collect();
    host_labels.len() == pattern_labels.len() && pattern_labels.iter().zip(&host_labels).all(|(p, h)| label_matches(p, h))
}

/// One label against one label of a pattern.
fn label_matches(pattern: &str, label: &str) -> bool {
    if label.is_empty() {
        return false;
    }
    match pattern.split_once('*') {
        None => pattern == label,
        Some((head, tail)) => {
            // At most one `*` per label: a second one is kept as a plain character, which no host has.
            label.len() >= head.len() + tail.len() && label.starts_with(head) && label.ends_with(tail) && label[head.len()..label.len() - tail.len()].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        }
    }
}

/// What the name servers of a domain say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DnsHost {
    /// Every name server belongs to this provider.
    Known(&'static Preset),
    /// No row fits, or the servers belong to different rows. The names are shown so nothing is
    /// guessed; the path is Advanced.
    Unknown(Vec<String>),
    /// The domain has no name servers.
    None,
}

/// Who looks after the DNS of a domain, from its name servers (lower case, no trailing dot).
#[must_use]
pub fn dns_host(name_servers: &[String]) -> DnsHost {
    let cleaned: Vec<String> = name_servers.iter().map(|n| n.trim().trim_end_matches('.').to_ascii_lowercase()).filter(|n| !n.is_empty()).collect();
    if cleaned.is_empty() {
        return DnsHost::None;
    }
    let fits = |preset: &Preset, host: &str| preset.name_servers.iter().any(|pattern| pattern_matches(pattern, host));
    for preset in &PRESETS {
        if cleaned.iter().all(|host| fits(preset, host)) {
            return DnsHost::Known(preset);
        }
    }
    DnsHost::Unknown(cleaned)
}

/// The preset of the seller named in an RDAP answer: by the IANA id first, then by a part of the
/// name.
#[must_use]
pub fn seller(iana_id: Option<u32>, name: &str) -> Option<&'static Preset> {
    if let Some(id) = iana_id {
        if let Some(found) = PRESETS.iter().find(|p| p.iana_ids.contains(&id)) {
            return Some(found);
        }
    }
    let lower = name.to_ascii_lowercase();
    if lower.trim().is_empty() {
        return None;
    }
    PRESETS.iter().find(|p| p.registrar_names.iter().any(|part| lower.contains(part)))
}

/// The address of the provider's search page for `name`, or `None` when `name` is no domain name.
/// The name is put into the address percent-encoded, and only letters, digits, hyphens and dots
/// are accepted, so an odd input never changes the address.
#[must_use]
pub fn search_link(preset: &Preset, name: &str) -> Option<String> {
    let name = name.trim().trim_end_matches('.').to_ascii_lowercase();
    let fine = !name.is_empty() && name.len() <= 253 && name.contains('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.');
    fine.then(|| preset.search_url.replace("{name}", &percent_encode(&name)))
}

/// One card of "Buy somewhere else".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SellerCard {
    pub id: &'static str,
    pub name: &'static str,
    /// Opened in the system browser.
    pub link: String,
    /// Show "Copy the name" next to the link: the page may not fill in the name.
    pub copy_name: bool,
}

/// The cards for a name that looks free, in the order of the table.
#[must_use]
pub fn seller_cards(name: &str) -> Vec<SellerCard> {
    PRESETS
        .iter()
        .filter_map(|p| search_link(p, name).map(|link| SellerCard { id: p.id, name: p.name, link, copy_name: !p.search_prefills }))
        .collect()
}

/// One line of the first question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// A provider; the first one also says why (the app writes the lines for you).
    Provider(&'static Preset),
    /// "I do not have a domain yet".
    NoDomainYet,
    /// "I do not know": the app looks it up.
    DoNotKnow,
    /// "I manage my DNS myself": Advanced.
    ManageMyself,
}

impl Choice {
    /// The line of the choice, as words (a provider is a proper noun and has no words).
    #[must_use]
    pub fn words(&self) -> Option<Words> {
        match self {
            Choice::Provider(_) => None,
            Choice::NoDomainYet => Some(Words::new("azworkspace-choice-no-domain")),
            Choice::DoNotKnow => Some(Words::new("azworkspace-choice-do-not-know")),
            Choice::ManageMyself => Some(Words::new("azworkspace-choice-manage-myself")),
        }
    }

    /// The reason that stands under a provider, when it has one.
    #[must_use]
    pub fn reason(&self) -> Option<Words> {
        match self {
            Choice::Provider(p) if p.api == Api::Native => Some(Words::new("azworkspace-choice-native-reason")),
            _ => None,
        }
    }
}

/// The lines of the page in their fixed order.
#[must_use]
pub fn choices() -> Vec<Choice> {
    let mut out: Vec<Choice> = PRESETS.iter().map(Choice::Provider).collect();
    out.push(Choice::NoDomainYet);
    out.push(Choice::DoNotKnow);
    out.push(Choice::ManageMyself);
    out
}

#[cfg(test)]
#[path = "presets_epik_test.rs"]
mod presets_epik_test;
