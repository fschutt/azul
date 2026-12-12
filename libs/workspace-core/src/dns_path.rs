//! Which way the DNS lines get written, and the plain sentence for the way that is not automatic.
//!
//! There are three ways: the app writes with the user's Cloudflare token ([`Path::Native`]), the
//! provider's own page writes after the user approves ([`Path::OneClick`]), or the user copies rows
//! and the app checks each one ([`Path::Rows`]). The first two need something to be there: a token,
//! a provider that has switched on our template, a signature. When it is not there, the answer is
//! never an error. It is the rows, with one calm sentence: "ExampleDNS can add lines, but not for
//! Azlin yet. You will copy six lines. Azlin checks each one for you."
//!
//! The cases that take the rows, and the tests that name each of them: the signer does not answer,
//! the provider answers 404 for our template, the provider is not known at all, and the name
//! servers belong to the user.

use crate::{
    dns::{DnsLookup, Kind},
    domain_connect::{apply_url, ApplyRequest, Discovery, Route, UrlSigner},
    presets::{dns_host, Api, DnsHost, Preset},
    words::Words,
};

/// The way the lines are written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Path {
    /// The app writes with the token the user pasted.
    Native(&'static Preset),
    /// The provider's page writes. The link is built by the DNS writer for Domain Connect.
    OneClick,
    /// The user copies rows; `why` says why the lines are not written for them.
    Rows { why: Words },
}

/// The way and the words for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathChoice {
    pub path: Path,
    /// The name of the DNS host for the page, when known.
    pub provider: Option<String>,
    /// One plain sentence that tells the user what happens next.
    pub sentence: Words,
}

/// What the choice depends on.
#[derive(Clone, Copy, Debug)]
pub struct PathInput<'a> {
    pub discovery: &'a Discovery,
    /// The signer is there (the link can be signed). [`apply_or_rows`] sets it from the signer it is
    /// given.
    pub can_sign: bool,
    /// The user pasted a working Cloudflare token.
    pub cloudflare_token: bool,
    /// The name servers of the domain belong to the user (see [`own_servers`]).
    pub own_servers: bool,
    /// How many lines the user would copy.
    pub lines: usize,
}

/// Whether the name servers of `zone` are the user's own: every one of them is a name inside the
/// zone itself (`ns1.example.org` for `example.org`), or resolves to one of `server_ips` (the
/// server that is being installed).
#[must_use]
pub fn own_servers(dns: &dyn DnsLookup, zone: &str, name_servers: &[String], server_ips: &[String]) -> bool {
    if name_servers.is_empty() {
        return false;
    }
    let zone = zone.trim().trim_end_matches('.').to_ascii_lowercase();
    name_servers.iter().all(|host| {
        let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if host.ends_with(&format!(".{zone}")) {
            return true;
        }
        [Kind::A, Kind::Aaaa].iter().any(|kind| match dns.lookup(&host, *kind) {
            Ok(found) => found.iter().any(|ip| server_ips.iter().any(|s| s.trim() == ip.trim())),
            Err(_) => false,
        })
    })
}

/// The calm sentence of the rows: who can add lines, and how many the user copies.
fn calm_sentence(provider: Option<&str>, count: usize) -> Words {
    match provider {
        Some(name) => Words::new("azworkspace-path-calm").arg("provider", name).arg("count", count),
        None => Words::new("azworkspace-path-calm-unknown").arg("count", count),
    }
}

/// Chooses the way. A way that is not available is skipped, never an error.
#[must_use]
pub fn choose(input: &PathInput<'_>) -> PathChoice {
    let host = dns_host(&input.discovery.name_servers);
    let preset_name = match &host {
        DnsHost::Known(preset) => Some(preset.name.to_string()),
        DnsHost::Unknown(_) | DnsHost::None => None,
    };
    let provider = input.discovery.provider_name().or(preset_name);
    let count = input.lines;

    if input.own_servers {
        return PathChoice {
            path: Path::Rows { why: Words::new("azworkspace-path-why-own-servers") },
            provider,
            sentence: Words::new("azworkspace-path-own").arg("count", count),
        };
    }
    if let DnsHost::Known(preset) = &host {
        if preset.api == Api::Native && input.cloudflare_token {
            return PathChoice { path: Path::Native(preset), provider, sentence: Words::new("azworkspace-path-native").arg("provider", preset.name) };
        }
    }
    match input.discovery.route(input.can_sign) {
        Route::Automatic => PathChoice {
            path: Path::OneClick,
            sentence: Words::new("azworkspace-path-one-click").arg("provider", provider.clone().unwrap_or_default()),
            provider,
        },
        Route::Checklist { why } => {
            let sentence = calm_sentence(provider.as_deref(), count);
            PathChoice { path: Path::Rows { why }, provider, sentence }
        }
    }
}

/// What the page does for the one-click way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
    /// The signed link: open it, the provider's page writes the lines after the user approves.
    Link { url: String, choice: PathChoice },
    /// The calm way: the user copies the rows. `choice.path` is [`Path::Rows`] and `choice.sentence`
    /// says so. Never an error: a provider without our template, a signer that is not there, a signer
    /// that does not answer or refuses all end here.
    Rows(PathChoice),
}

/// Chooses the way and, for the one-click way, asks the signer for the link now. The signer is
/// asked at the address of the settings ([`crate::signer_client::HttpSigner::configured`]). When it
/// is missing, does not answer, refuses (a rate limit, a name it does not sign) or answers with an
/// algorithm no provider verifies, the answer is the rows with the calm sentence and the reason
/// the signer gave in `why`: the page never shows a failure for a thing the user can do by hand.
#[must_use]
pub fn apply_or_rows(input: &PathInput<'_>, request: &ApplyRequest<'_>, signer: Option<&dyn UrlSigner>) -> Applied {
    let input = PathInput { can_sign: signer.is_some(), ..*input };
    let choice = choose(&input);
    if choice.path != Path::OneClick {
        return Applied::Rows(choice);
    }
    match apply_url(request, signer) {
        Ok(url) => Applied::Link { url, choice },
        Err(why) => {
            let sentence = calm_sentence(choice.provider.as_deref(), input.lines);
            Applied::Rows(PathChoice { path: Path::Rows { why }, provider: choice.provider, sentence })
        }
    }
}
