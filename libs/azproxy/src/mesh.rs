//! The mesh of a network on the computer of the owner: what `azproxy install --network NAME --location LAT,LON --label TEXT` does after the
//! program is on the server (the server joins the network, its place is kept), and the picture of the places that `azproxy status
//! --network NAME` shows (and `--json` carries) beside the servers: where each server is, which servers are nearest to it, and which
//! server orders the certificate of each site ([`crate::orderer`]).
//!
//! No new verb: the flags belong to `install`, the picture to `status`.

use std::{
    io::Write,
    net::{IpAddr, ToSocketAddrs},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::network::{Network, MAX_MEMBERS};
use serde_json::{json, Value};

use crate::{
    args::Parsed,
    folders,
    home::{proxy_failure, valid_name, Home},
    networks::DEFAULT,
    orderer,
    position::Position,
    sitelist::{CertificateRound, Listing},
};

/// The most servers named as the nearest ones of a server.
pub const NEAREST_MOST: usize = 3;

/// What `install` was asked besides the install itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// The network the server joins (made when there is none of that name). `None`: nobody named one, see [`Request::or_default`].
    pub network: Option<String>,
    /// Where the server is declared to be.
    pub place: Option<Position>,
    /// The name in DNS that has an address record for each server of the network (`--dns NAME`).
    pub dns: crate::steer::DnsAsk,
}

impl Request {
    /// Reads `--network`, `--location` and `--label`; no file or server is changed yet, and a refusal comes before the server is touched.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a name that cannot be a network, a place that is none (the range is named), a label without a place;
    /// a failure (78) for a network file that is damaged, without `--network` of any network: the server may be in that one; a refusal (2) for a network that is full when the server is named with
    /// `--name` and is no member of it.
    pub fn read(parsed: &Parsed, home: &Home) -> Result<Request, Failure> {
        let network = parsed.value("network").map(str::to_string);
        if let Some(name) = &network {
            if !valid_name(name) {
                return Err(Failure::usage(format!("install: {name:?} cannot name a network: use letters, digits, . _ - (at most {})", crate::home::NAME_MAX)));
            }
        }
        let place = match (parsed.value("location"), parsed.value("label")) {
            (Some(location), label) => Some(Position::parse(location, label)?),
            (None, Some(_)) => return Err(Failure::usage("install: --label goes with --location LAT,LON, for example --location 37.77,-122.42 --label \"San Francisco\"")),
            (None, None) => None,
        };
        let named = parsed.value("name");
        // Without `--network` it is `default`, also here, before the server is touched.
        let joins = match &network {
            Some(name) => Some(name.clone()),
            None => joined_without_a_word(home, named)?,
        };
        if let Some(name) = &joins {
            if home.network_names().iter().any(|known| known == name) {
                let members = home.network(name)?;
                if members.members.len() >= MAX_MEMBERS && named.is_some_and(|proxy| !members.members.iter().any(|member| member == proxy)) {
                    return Err(Failure::new(exit::REFUSED, "sdt-network-full", format!("the network {name} has {MAX_MEMBERS} servers, the most there can be. Take one out first (azproxy remove NAME), or start a second network: --network OTHER")));
                }
            }
        }
        let dns = crate::steer::DnsAsk::read(parsed)?;
        if network.is_none() && dns.name.is_some() {
            return Err(Failure::usage("install: --dns NAME goes with --network NAME: the name gets an address record for each server of that network"));
        }
        Ok(Request { network, place, dns })
    }

    /// Whether `install` was asked for anything besides the install.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.network.is_none() && self.place.is_none()
    }
}

/// A number of kilometres with a comma between the thousands: `8,600 km`.
#[must_use]
pub fn km_text(km: u32) -> String {
    let digits = km.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            text.push(',');
        }
        text.push(digit);
    }
    format!("{text} km")
}

impl Request {
    /// The request with the network that the installed server `proxy` joins: the one that was named, else `default`. It stays without one for a
    /// server that is in a network and gets its program again: `azproxy install root@example.org` twice does not move it out of `shop`.
    ///
    /// # Errors
    ///
    /// A failure (78) for a network that cannot be read: the server may be in it.
    pub fn or_default(mut self, home: &Home, proxy: &str) -> Result<Request, Failure> {
        if self.network.is_none() {
            self.network = joined_without_a_word(home, Some(proxy))?;
        }
        Ok(self)
    }
}

/// The network that `proxy` joins when nobody named one: `default`, or none for a server that is in a network already, also when another computer of the
/// owner put it in. `None` for a server whose name is not known yet.
///
/// A network that cannot be read may have the server, and then `default` would give it the websites of other servers with their certificates. So the
/// person says where it belongs.
fn joined_without_a_word(home: &Home, proxy: Option<&str>) -> Result<Option<String>, Failure> {
    let mut is_in_one = false;
    for name in home.network_names() {
        let servers = crate::networks::all_servers(home, &name).map_err(|failure| {
            let file = home.networks_dir().join(&name);
            Failure { message: format!("install: the network {name} cannot be read ({}: {}), and the server may be in it. Say which network it is for: --network NAME", file.display(), failure.message), ..failure }
        })?;
        is_in_one |= proxy.is_some_and(|proxy| servers.iter().any(|server| server == proxy));
    }
    Ok((!is_in_one).then(|| DEFAULT.to_string()))
}

/// The text of an install without its last line when that line is `Next: ...` (the text is returned as it is otherwise).
#[must_use]
pub fn without_next(text: &str) -> &str {
    let last = text.trim_end().rfind('\n').map_or(0, |at| at + 1);
    if text[last..].starts_with("Next: ") {
        &text[..last]
    } else {
        text
    }
}

/// What is done after the program is on the server `proxy`: its place is kept, it joins the network (made when there is none), and the
/// lines say what happened and what to type next (`deploy_words`: the flags that a deploy to this server needs besides). A server that is a member already stays one (a second run brings it into line).
///
/// # Errors
///
/// A failure that says the server is installed but did not join, and that the same command run again finishes it.
pub fn after_install(home: &Home, request: &Request, proxy: &str, deploy_words: &str, out: &mut dyn Write) -> Result<(), Failure> {
    let fail = |why: &Failure| {
        Failure::new(why.exit, "mesh-not-joined", format!("{proxy} is installed, but the rest did not finish: {}. Run the same install command again: it brings the server into line as it is", why.message))
    };
    let say = |out: &mut dyn Write, text: String| out.write_all(text.as_bytes()).map_err(|error| Failure::io("the output", &error));
    if let Some(place) = &request.place {
        home.save_place(proxy, place).map_err(|why| fail(&why))?;
        say(out, format!("place of {proxy}: {}\n", place.words()))?;
    }
    let Some(name) = &request.network else { return Ok(()) };
    let existing = home.network_names().iter().any(|known| known == name);
    if !existing {
        // One that another program made just now is as good.
        let _is_new = home.make_network(&Network::new(name).map_err(|error| fail(&proxy_failure(&error)))?).map_err(|why| fail(&why))?;
    }
    let (network, added) = home.change_network(name, |network| network.add(proxy).map_err(|error| proxy_failure(&error))).map_err(|why| fail(&why))?;
    let count = network.members.len();
    let servers = format!("{count} server{}", if count == 1 { "" } else { "s" });
    say(
        out,
        match (existing, added) {
            (false, _) => format!("network {name}: made now, {proxy} is its first server\n"),
            (true, true) => format!("network {name}: {proxy} joined, the network has {servers}\n"),
            (true, false) => format!("network {name}: {proxy} is a member already, the network has {servers}\n"),
        },
    )?;
    // The sites of the network come to the new server by themselves after this (`cli::bring_sites`, one line each); a network that has
    // none yet gets its first one by a deploy.
    if folders::of_network(home, name).unwrap_or_default().is_empty() {
        let which = if name == DEFAULT { String::new() } else { format!(" --network {name}") };
        say(out, format!("Next: azproxy deploy FOLDER --site HOST{which}{deploy_words}\n"))?;
    }
    Ok(())
}

/// One server of the network picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub place: Option<Position>,
    /// Why the place file of the server cannot be read, when it cannot.
    pub place_problem: Option<String>,
    /// The nearest other servers with a place, nearest first, at most [`NEAREST_MOST`], with the distance in kilometres.
    pub nearest: Vec<(String, u32)>,
}

/// The picture of the places of a network and of who orders the certificates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mesh {
    pub network: String,
    pub members: Vec<Member>,
    /// For each site its host and the server that orders its certificate (only for a network of two servers or more).
    pub orders: Vec<(String, String)>,
}

impl Mesh {
    /// The picture of the servers of `listing`, which are the servers of the network `network` (or the ones of it that were asked).
    #[must_use]
    pub fn new(home: &Home, network: &str, listing: &Listing) -> Mesh {
        let names: Vec<String> = listing.proxies.iter().map(|proxy| proxy.proxy.clone()).collect();
        let mut members: Vec<Member> = names
            .iter()
            .map(|name| {
                let (place, place_problem) = match home.place(name) {
                    Ok(place) => (place, None),
                    Err(failure) => (None, Some(failure.message)),
                };
                Member { name: name.clone(), place, place_problem, nearest: Vec::new() }
            })
            .collect();
        let placed: Vec<(String, Position)> = members.iter().filter_map(|member| member.place.clone().map(|place| (member.name.clone(), place))).collect();
        for member in &mut members {
            let Some(own) = &member.place else { continue };
            let mut others: Vec<(String, u32)> = placed.iter().filter(|(name, _)| *name != member.name).map(|(name, place)| (name.clone(), own.distance_km(place))).collect();
            others.sort_by(|left, right| left.1.cmp(&right.1).then_with(|| left.0.cmp(&right.0)));
            others.truncate(NEAREST_MOST);
            member.nearest = others;
        }
        // Only a site that is served over HTTPS has a certificate to order.
        let secure = |host: &String| listing.proxies.iter().any(|proxy| proxy.sites.as_ref().is_ok_and(|sites| sites.iter().any(|info| info.host == *host && info.certificate.is_some())));
        // The order is among the servers that hold the site: a site of another network that one member also serves is ordered there.
        let holders = |host: &String| -> Vec<String> { listing.proxies.iter().filter(|proxy| proxy.sites.as_ref().is_ok_and(|sites| sites.iter().any(|info| info.host == *host))).map(|proxy| proxy.proxy.clone()).collect() };
        let orders = if names.len() >= 2 {
            listing.hosts().into_iter().filter(secure).filter_map(|host| { let held = holders(&host); orderer::orderer(&held, &host).map(|who| (host.clone(), who.to_string())) }).collect()
        } else {
            Vec::new()
        };
        Mesh { network: network.to_string(), members, orders }
    }

    /// The lines of `azproxy status --network`: each server with a place, its nearest servers, then who orders each certificate. Empty
    /// when no server has a place and the network has no site.
    #[must_use]
    pub fn lines(&self) -> String {
        let mut text = String::new();
        let width = self.members.iter().map(|member| member.name.chars().count()).max().unwrap_or(0).min(32);
        if self.members.iter().any(|member| member.place.is_some() || member.place_problem.is_some()) {
            for member in &self.members {
                let what = match (&member.place, &member.place_problem) {
                    (Some(place), _) => {
                        let nearest: Vec<String> = member.nearest.iter().map(|(name, km)| format!("{name} {}", km_text(*km))).collect();
                        if nearest.is_empty() { place.words() } else { format!("{}; nearest: {}", place.words(), nearest.join(", ")) }
                    }
                    (None, Some(problem)) => format!("the place file cannot be read ({problem})"),
                    (None, None) => format!("no place given: azproxy install USER@HOST --name {} --location LAT,LON", member.name),
                };
                text.push_str(&format!("  {:<width$}   {what}\n", member.name));
            }
        }
        if !self.orders.is_empty() {
            let each: Vec<String> = self.orders.iter().map(|(host, who)| format!("{host} by {who}")).collect();
            text.push_str(&format!("Certificates are ordered: {}\n", each.join("; ")));
        }
        text
    }

    /// The picture as JSON: `members` (name, label, location, nearest) and `orders` (host to server).
    #[must_use]
    pub fn to_json(&self) -> Value {
        let members: Vec<Value> = self
            .members
            .iter()
            .map(|member| {
                let location = member.place.as_ref().map(|place| json!({ "lat": f64::from(place.lat) / 1e6, "lon": f64::from(place.lon) / 1e6, "text": place.coordinates() }));
                json!({
                    "name": member.name,
                    "label": member.place.as_ref().and_then(|place| place.label.clone()),
                    "location": location,
                    "place_error": member.place_problem,
                    "nearest": member.nearest.iter().map(|(name, km)| json!({ "name": name, "km": km })).collect::<Vec<_>>(),
                })
            })
            .collect();
        let orders: serde_json::Map<String, Value> = self.orders.iter().map(|(host, who)| (host.clone(), json!(who))).collect();
        json!({ "network": self.network, "members": members, "orders": orders })
    }
}

/// How the name of a site is looked up: the addresses it has, none when it has none.
pub type Resolve = fn(&str) -> Vec<IpAddr>;

/// The look-up of this computer.
#[must_use]
pub fn system_resolve(host: &str) -> Vec<IpAddr> {
    let mut found: Vec<IpAddr> = (host, 443).to_socket_addrs().map(|addresses| addresses.map(|address| address.ip()).collect()).unwrap_or_default();
    found.sort();
    found.dedup();
    found
}

/// The addresses of a site name and of the servers that were asked to serve it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pointing {
    pub host: Vec<IpAddr>,
    /// Each server with its addresses (the host of its login, looked up when it is a name).
    pub servers: Vec<(String, Vec<IpAddr>)>,
}

impl Pointing {
    /// Looks up `host` and the servers `members`.
    ///
    /// # Errors
    ///
    /// A refusal (2) for a server that this computer has no record of.
    pub fn read(home: &Home, host: &str, members: &[String], resolve: Resolve) -> Result<Pointing, Failure> {
        let mut servers = Vec::with_capacity(members.len());
        for name in members {
            let record = home.record(name)?;
            let (_, login_host) = crate::home::split_login(&record.login)?;
            let addresses = login_host.parse::<IpAddr>().map_or_else(|_| resolve(login_host), |address| vec![address]);
            servers.push((name.clone(), addresses));
        }
        Ok(Pointing { host: resolve(host), servers })
    }

    /// Whether the name has an address of one of the servers.
    #[must_use]
    pub fn points(&self) -> bool {
        self.host.iter().any(|address| self.servers.iter().any(|(_, held)| held.contains(address)))
    }

    /// The words for a name that does not point at the servers: what it is now, what the servers are, and what to do.
    #[must_use]
    pub fn words(&self, host: &str) -> String {
        let now = if self.host.is_empty() { "has no address".to_string() } else { format!("is {}", self.host.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")) };
        let servers: Vec<String> = self.servers.iter().map(|(name, addresses)| format!("{name} {}", if addresses.is_empty() { "(address not found)".to_string() } else { addresses.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ") })).collect();
        format!("{host} {now}, and the servers are {}. Point the name at one of them (an A record, or an AAAA record for an IPv6 address)", servers.join("; "))
    }
}

/// What the deploy does about the certificate of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CertificateStep {
    /// Ask the authority: the name points at a server and a server that answered has no certificate in use (the server that
    /// orders brings it to the others).
    Order,
    /// Every server that answered has a certificate in use (these words say how long the first one to end lasts).
    InPlace(String),
    /// The name does not point at a server yet: the words say what is missing and what to do.
    NotPointing(String),
}

/// The step for the site `host`: `round` is what the servers that answered held for its certificate before the file was sent.
#[must_use]
pub fn certificate_step(round: Option<&CertificateRound>, pointing: &Pointing, host: &str) -> CertificateStep {
    let lead = match round {
        Some(CertificateRound { words: Some(words), lacking }) if lacking.is_empty() => return CertificateStep::InPlace(words.clone()),
        Some(CertificateRound { words: Some(_), lacking }) => format!("{} {} no certificate while the others have one", lacking.join(", "), if lacking.len() == 1 { "has" } else { "have" }),
        _ => "the certificate is not ordered yet".to_string(),
    };
    if pointing.points() {
        CertificateStep::Order
    } else {
        CertificateStep::NotPointing(format!("{lead}. {}", pointing.words(host)))
    }
}

#[cfg(test)]
#[path = "mesh_test.rs"]
mod tests;
