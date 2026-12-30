//! What a server that joins a network needs to serve what the other servers of the network serve (`azproxy install --network NAME`):
//! for each site of the network, the plan reads one server that has it live and says what the new server gets. A site that follows a
//! public link is followed on the new server too when the owner's own key signs what lies there, or a key that he approved: the link is the word of the
//! other server, and one that was taken over would name a page of its own. A site that was put on the servers as a file is sent again from the build that this
//! computer keeps (`builds/HOST.sdt`) when that build is the version that is live, so the new server never serves a version the others
//! do not. A site whose versions need an approval ([`crate::approval`]) is brought only when this computer signed the approval that the
//! other server holds: it goes to the new server first. Everything else is a step that is left out, with the reason.

use std::path::PathBuf;

use crate::{
    outcome::End,
    push::Put,
    sitelist::{Listing, SiteInfo},
};

/// The most sites that one install brings (the cap of the sites of a proxy, so never more than a server holds).
pub const MOST_SITES: usize = 64;

/// What is done for one site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// The new server follows the same public link.
    Follow { host: String, link: String, from: String },
    /// The build of this computer goes to the new server and is live there; `staged` keeps the site in the mode staged, `acme` brings
    /// the certificate that the authority gave the network. A site that has the certificate of another one (`shares`) is not asked for: it
    /// comes with that one, on the new server too. `put` says what is known there of the database of its app: a site that has an address on a
    /// server of the network does not begin with an empty file on the new server.
    Push { host: String, file: PathBuf, version: u64, from: String, staged: bool, acme: bool, shares: Option<String>, put: Put },
    /// The new server has this version live already. `acme` names a server that has the certificate of the authority which this one lacks.
    Have { host: String, version: u64, acme: Option<String> },
    /// The new server takes it from the others by itself ([`crate::netsite`]): this computer has no build of the version that is live. `acme`
    /// says that the authority gave the network a certificate for it, which does not come with it. An app with a database address (`address`) waits for
    /// it there.
    Wait { host: String, version: u64, from: String, acme: bool, address: Address },
    /// Not brought, with the reason.
    Skip { host: String, why: Skipped },
}

/// Why a site is not brought.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Skipped {
    /// Its versions need an approval, and what the server `other` holds is not the approval of this computer.
    Approval { other: String },
    /// The server `from` follows a public link. `publisher` signs what lies there: neither the owner nor somebody whose build he approved for the site.
    /// `None`: the server did not name the whole link.
    ForeignLink { from: String, publisher: Option<[u8; 32]> },
    /// The server `from` follows a place of a drive.
    PlaceOfDrive { from: String, object: String },
    /// The build of the version that is live on `from` is not the one that this computer keeps.
    OtherBuild { from: String, version: u64 },
    /// This computer keeps no build of the site.
    NoBuild { from: String, version: u64 },
    /// One run brings [`MOST_SITES`].
    TooMany,
    /// No server has a version of it live, so the new one lacks nothing.
    NowhereLive,
    /// The owner took it away from the network. The server `from` was off then, or a stranger took it over, and shows it still. `other`: it has the site
    /// for that network too.
    TakenAway { from: String, other: Option<String> },
    /// What this computer noted of it cannot be read, with the reason: nobody knows whether the owner took it away.
    NoteUnread { why: String },
}

impl Skipped {
    /// The reason for a person, with the command that brings the site.
    #[must_use]
    pub fn words(&self, host: &str, network: &str) -> String {
        match self {
            Skipped::Approval { other } => format!("its versions need an approval, and what {other} holds is not the approval of this computer: azproxy site approve {host} FILE.sdt --network {network}, then azproxy deploy FILE.sdt --network {network}"),
            Skipped::ForeignLink { from, publisher } => {
                let whose = publisher.as_ref().map_or_else(|| "and does not say which one".to_string(), |key| format!("of {}, which is not your key and which you did not approve for {host}", crate::changes::publisher(key)));
                format!("{from} follows a public link {whose}. With the link that you know to be right: azproxy follow LINK --site {host} --network {network}")
            }
            Skipped::PlaceOfDrive { from, object } => format!("{from} follows {object}, a place of a drive: connect the new server to it with azproxy connect"),
            Skipped::OtherBuild { from, version } => format!("version {version} is live on {from}, and the build of it is not on this computer: azproxy deploy FOLDER --site {host} --network {network}"),
            Skipped::NoBuild { from, version } => format!("version {version} is live on {from}, and this computer keeps no build of {host}: azproxy deploy FOLDER --site {host} --network {network}"),
            Skipped::TooMany => format!("one run brings {MOST_SITES} sites, and the next run of azproxy install brings the next ones; for this one alone: azproxy deploy FOLDER --site {host} --network {network}"),
            Skipped::NowhereLive => "no server of the network has a version of it live".to_string(),
            Skipped::TakenAway { from, other: None } => format!("it was taken away from the network {network}, and {from} still shows it (azproxy site remove {host} --proxy {from} takes it away there too)"),
            Skipped::TakenAway { from, other: Some(other) } => format!("it was taken away from the network {network}, and {from} has it for the network {other}"),
            Skipped::NoteUnread { why } => why.clone(),
        }
    }

    /// Whether the new server lacks something that the others have.
    pub const fn end(&self) -> End {
        match self {
            Skipped::NowhereLive | Skipped::TakenAway { .. } => End::Done,
            Skipped::NoteUnread { .. } => End::NotKnown,
            Skipped::Approval { .. } | Skipped::ForeignLink { .. } | Skipped::PlaceOfDrive { .. } | Skipped::OtherBuild { .. } | Skipped::NoBuild { .. } | Skipped::TooMany => End::NotDone,
        }
    }
}

impl Step {
    /// The host the step is for.
    #[must_use]
    pub fn host(&self) -> &str {
        match self {
            Step::Follow { host, .. } | Step::Push { host, .. } | Step::Have { host, .. } | Step::Wait { host, .. } | Step::Skip { host, .. } => host,
        }
    }

    /// The site whose certificate the authority gave the network and which the new server has to get once all sites are there, and the server
    /// that has it now.
    #[must_use]
    fn certificate(&self) -> Option<(String, String)> {
        match self {
            Step::Push { host, from, acme: true, .. } | Step::Have { host, acme: Some(from), .. } => Some((host.clone(), from.clone())),
            _ => None,
        }
    }
}

/// A build that this computer keeps.
pub struct Build {
    pub file: PathBuf,
    /// Its root, 64 hexadecimal digits.
    pub root: String,
    /// The hosts that it names.
    pub hosts: Vec<String>,
}

/// The build file of `host` and its root. A build is kept under the first host that it names, so `www.example.org` has the one of
/// `example.org`. Left out, a new server would have the site at one of its hosts only, and sign-in settings that are made at the other one
/// later would not reach it. `hosts` are the sites of the network, `build` gives what is kept under a host.
#[must_use]
pub fn build_for(host: &str, hosts: &[String], build: &dyn Fn(&str) -> Option<Build>) -> Option<(PathBuf, String)> {
    let named = |kept: &Build| kept.hosts.iter().any(|named| named.eq_ignore_ascii_case(host));
    build(host).or_else(|| hosts.iter().filter(|other| *other != host).find_map(|other| build(other).filter(named))).map(|kept| (kept.file, kept.root))
}

/// The servers that did not say which sites they have, with the reason: a site that only one of them has is in no plan.
#[must_use]
pub fn unread(listing: &Listing, new: &str) -> Vec<(String, String)> {
    listing.proxies.iter().filter(|proxy| proxy.proxy != new).filter_map(|proxy| Some((proxy.proxy.clone(), proxy.sites.as_ref().err()?.clone()))).collect()
}

/// Whether the site holds its new versions back until the owner says that they go live. One server that says so is enough: one that a stranger took over
/// cannot take that away from the new server while another one still has it.
fn is_staged(listing: &Listing, new: &str, host: &str) -> bool {
    listing.proxies.iter().filter(|proxy| proxy.proxy != new).filter_map(|proxy| proxy.sites.as_ref().ok()).flatten().any(|site| site.host == host && site.mode == "staged")
}

/// The plan for the server `new` of a network. `kept` gives, for a host, the build file of this computer and its root (64 hexadecimal digits).
/// `approved` gives the approval of a host that this computer signed, as [`crate::approval::word_of`] writes it. `ours` says whether a publisher is one of
/// the owner for a host ([`crate::approval::is_ours`]). `spreads` says whether the servers of the network know the host as a site of it.
#[must_use]
pub fn plan(listing: &Listing, new: &str, kept: &dyn Fn(&str) -> Option<(PathBuf, String)>, approved: &dyn Fn(&str) -> Option<String>, ours: &dyn Fn(&str, &[u8; 32]) -> bool, spreads: &dyn Fn(&str) -> bool) -> Vec<Step> {
    let on_new = |host: &str| -> Option<SiteInfo> { listing.proxies.iter().find(|proxy| proxy.proxy == new)?.sites.as_ref().ok()?.iter().find(|site| site.host == host).cloned() };
    let mut steps: Vec<Step> = Vec::new();
    let mut silent: Vec<String> = Vec::new();
    for proxy in listing.proxies.iter().filter(|proxy| proxy.proxy != new) {
        let Ok(sites) = &proxy.sites else { continue };
        for site in sites {
            let host = site.host.clone();
            if steps.iter().any(|step| step.host() == host) {
                continue;
            }
            // A server that has nothing live for the host says nothing about it: another server may.
            let Some(live) = &site.live else {
                if !silent.contains(&host) {
                    silent.push(host);
                }
                continue;
            };
            // What another server says is never signed: a server that lies would have its approval on the new one.
            // Every server is asked, because one of them may have missed the record.
            let held: Vec<(&str, &String)> = listing.proxies.iter().filter(|proxy| proxy.proxy != new).filter_map(|proxy| Some((proxy.proxy.as_str(), proxy.sites.as_ref().ok()?.iter().find(|site| site.host == host)?.approval.as_ref()?))).collect();
            let signed = approved(&host);
            let other = held.iter().find(|(_, word)| Some(*word) != signed.as_ref()).map(|(name, _)| *name).or_else(|| (signed.is_some() && held.is_empty()).then_some(proxy.proxy.as_str()));
            if let Some(other) = other {
                let why = Skipped::Approval { other: other.to_string() };
                steps.push(Step::Skip { host, why });
                continue;
            }
            let from = proxy.proxy.clone();
            let certificate = site.certificate.as_ref();
            let shares = certificate.and_then(|certificate| certificate.shares.clone());
            let acme = shares.is_none() && certificate.is_some_and(|certificate| certificate.renewal.is_some());
            if let Some((row, held)) = on_new(&host).and_then(|row| row.live.clone().map(|live| (row, live))) {
                if held.root == live.root {
                    let lacks = !row.certificate.as_ref().is_some_and(crate::sitelist::CertificateInfo::in_use);
                    steps.push(Step::Have { host, version: held.version, acme: (acme && lacks).then_some(from) });
                    continue;
                }
            }
            // The ones that are in place already do not count, so the next run brings the next ones.
            if steps.iter().filter(|step| matches!(step, Step::Follow { .. } | Step::Push { .. })).count() >= MOST_SITES {
                steps.push(Step::Skip { host, why: Skipped::TooMany });
                continue;
            }
            let step = match (&site.follows, kept(&host)) {
                // The new server takes what the publisher in the link signed, and shows it under the name of the site.
                (Some(link), _) if link.is_empty() || link.contains("://") => match crate::link::parse_pinned(link) {
                    Ok((_, publisher)) if ours(&host, &publisher) => Step::Follow { host, link: link.clone(), from },
                    Ok((_, publisher)) => Step::Skip { host, why: Skipped::ForeignLink { from, publisher: Some(publisher) } },
                    Err(_) => Step::Skip { host, why: Skipped::ForeignLink { from, publisher: None } },
                },
                (Some(object), _) => Step::Skip { why: Skipped::PlaceOfDrive { from, object: object.clone() }, host },
                (None, Some((file, root))) if root == live.root => {
                    let put = match address_in(listing, new, &host) {
                        Address::There | Address::NotSaid => Put::AsSet,
                        Address::Nowhere => Put::Known,
                    };
                    let staged = is_staged(listing, new, &host);
                    Step::Push { host, file, version: live.version, from, staged, acme, shares, put }
                }
                (None, _) if spreads(&host) => Step::Wait { version: live.version, from, acme, address: address_in(listing, new, &host), host },
                (None, Some(_)) => Step::Skip { why: Skipped::OtherBuild { from, version: live.version }, host },
                (None, None) => Step::Skip { why: Skipped::NoBuild { from, version: live.version }, host },
            };
            steps.push(step);
        }
    }
    for host in silent {
        if !steps.iter().any(|step| step.host() == host) {
            steps.push(Step::Skip { why: Skipped::NowhereLive, host });
        }
    }
    steps
}

/// Whether a server of the network has a database address for a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Address {
    /// The database of the site is there, also when another server still has a file.
    There,
    /// No server that answered has one, and one of them did not answer.
    NotSaid,
    Nowhere,
}

/// The [`Address`] of `host` as the servers of `listing` say it; `new` is the one that comes to them.
#[must_use]
pub fn address_in(listing: &Listing, new: &str, host: &str) -> Address {
    let mut sites = listing.proxies.iter().filter_map(|proxy| proxy.sites.as_ref().ok()).flatten();
    match (sites.any(|site| site.host == host && site.services.relay.is_some()), unread(listing, new).is_empty()) {
        (true, _) => Address::There,
        (false, false) => Address::NotSaid,
        (false, true) => Address::Nowhere,
    }
}

/// What is done about the certificate of a site that was brought.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Certificate {
    /// The site needs none from the authority.
    Nothing,
    /// It is ordered: the host, and a server that has it.
    Order { host: String, from: String },
    /// It is not ordered, because `others` do not say what `from` says: the owner decides.
    Ask { host: String, from: String, others: Vec<String> },
}

/// What is done about the certificate of the site of `step` on the server `new`. The one way to an order: no step gives its certificate away
/// without the question whether the other servers say the same.
#[must_use]
pub fn certificate_of(step: &Step, listing: &Listing, new: &str) -> Certificate {
    let Some((host, from)) = step.certificate() else { return Certificate::Nothing };
    let others = without_authority(listing, new, &host);
    if others.is_empty() { Certificate::Order { host, from } } else { Certificate::Ask { host, from, others } }
}

/// The servers of the network, without `new`, that do not say that they renew a certificate of the authority for `host`: they have the site
/// with another certificate or with none, or they could not be read. The key of a certificate that is ordered goes to every server, so the
/// word of one that was broken into is not enough for the order of a site that another one has.
#[must_use]
fn without_authority(listing: &Listing, new: &str, host: &str) -> Vec<String> {
    let renews = |site: &SiteInfo| site.certificate.as_ref().is_some_and(|certificate| certificate.renewal.is_some() && certificate.shares.is_none());
    let others = listing.proxies.iter().filter(|proxy| proxy.proxy != new);
    others.filter(|proxy| proxy.sites.as_ref().map_or(true, |sites| sites.iter().any(|site| site.host == host && !renews(site)))).map(|proxy| proxy.proxy.clone()).collect()
}

#[cfg(test)]
#[path = "bring_test.rs"]
mod tests;
