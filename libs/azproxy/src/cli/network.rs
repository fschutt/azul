//! `azproxy network create | move | remove | delete`. The servers of a network know each other by the signed list, so a change of the members signs a new one and
//! gives it to the servers that are in and to the one that left: a server that was taken out is refused by the others from then on.
//!
//! A server is in one network at most. So `network move` takes it out of the one where it is, and then puts it into the other one. When the second half does not
//! work, the server is in no network, and the same command again puts it in.

use std::io::Write;

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::network::{Network, MAX_MEMBERS};
use azworkspace_core::ssh::SshTransport;

use super::{account, bring_sites, home_of, network_changed, note_leaving, noted_leaving, say, secrets_left, still_in, CliSsh, Env};
use crate::{
    acme_change::{self, Left},
    args::Parsed,
    fleet::Named,
    folders,
    home::{proxy_failure, Home},
    networks,
    serverlist::{self, About, Hears, Leavers, Saved, ServerList},
    sitelist,
};

pub(super) fn command(parsed: &Parsed, env: &Env, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let ssh = CliSsh::of(env);
    with(&ssh, &|home, network, server, out, err| bring_sites(home, &ssh, env, network, server, out, err), parsed, env, ask, out, err)
}

/// Brings the sites of a network (the second word) to its new server (the third), as [`bring_sites`].
pub(super) type Bring<'a> = dyn Fn(&Home, &str, &str, &mut dyn Write, &mut dyn Write) -> Result<i32, Failure> + 'a;

/// [`command`] over any way to the servers.
pub(super) fn with(ssh: &dyn SshTransport, bring: &Bring<'_>, parsed: &Parsed, env: &Env, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    if parsed.has("json") {
        return Err(Failure::usage("network: --json goes with azproxy network alone, which shows every network with its servers"));
    }
    if parsed.has("forget") && parsed.positionals.first().is_none_or(|word| word != "delete") {
        return Err(Failure::usage("network: --forget goes with delete alone: azproxy network delete NAME --forget"));
    }
    if parsed.has("yes") && !parsed.has("forget") && parsed.positionals.first().is_none_or(|word| word != "move") {
        return Err(Failure::usage("network: --yes goes with move and with delete --forget: azproxy network move SERVER NAME --yes"));
    }
    if parsed.has("leave-open") && !(parsed.has("forget") && parsed.has("yes")) {
        return Err(Failure::usage("network: --leave-open goes with delete --forget --yes: azproxy network delete NAME --forget --yes --leave-open"));
    }
    let to = Servers { ssh, bring, home: &home, env };
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["move", server, network] => {
            let mut ask = |question: &str| parsed.has("yes") || ask(question);
            let done = to.move_to(server, network, &mut ask, out, err);
            // Also when the move stopped half way: it is out of its old network then, and knows the ACME account of it.
            let left = account::go_on(env, ssh, &home, out, err);
            with_open(done?, left)
        }
        ["move", ..] => Err(Failure::usage("network move: say which server and which network: azproxy network move SERVER NAME")),
        ["remove", server] => to.remove(server, out, err),
        ["remove", ..] => Err(Failure::usage("network remove: say which server: azproxy network remove SERVER")),
        ["create", network] => create(&home, network, out),
        ["create", ..] => Err(Failure::usage("network create: say one name: azproxy network create NAME. Servers come in with azproxy network move SERVER NAME")),
        ["delete", network] if parsed.has("forget") => {
            if !account::open_of(&home, network)?.is_empty() {
                // drop: what is still open after this stands in the question
                let _ = account::go_on(env, ssh, &home, out, err);
            }
            let yes = match (parsed.has("yes"), parsed.has("leave-open")) {
                (true, true) => Yes::AlsoWithOpen,
                (true, false) => Yes::WhenNothingIsOpen,
                (false, _) => Yes::Asks,
            };
            delete(&home, network, Delete::AlsoWithServers(yes), ask, out)
        }
        ["delete", network] => {
            let done = delete(&home, network, Delete::WhenEmpty, ask, out)?;
            with_open(done, account::go_on(env, ssh, &home, out, err))
        }
        ["delete", ..] => Err(Failure::usage("network delete: say which network: azproxy network delete NAME")),
        [other, ..] => Err(Failure::usage(format!("network: {other:?} is not something it does: create, move, remove or delete. Try: azproxy help network"))),
        [] => Err(Failure::usage("network: say what to do: create, move, remove or delete. Try: azproxy help network")),
    }
}

/// The status of a command that did its work, and of what is open about an ACME account after it.
fn with_open(done: i32, left: Left) -> Result<i32, Failure> {
    Ok(match left {
        Left::Something if done == exit::OK => exit::TRY_LATER,
        Left::Something | Left::Nothing => done,
    })
}

/// An empty network.
fn create(home: &Home, name: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let network = Network::new(name).map_err(|error| proxy_failure(&error))?;
    if !home.make_network(&network)? {
        return Err(Failure::new(exit::REFUSED, "network-exists", format!("the network {name} is there already. To put a server into it: azproxy network move SERVER {name}")));
    }
    say(out, &format!("network {name}: made, it has no server yet\nNext: azproxy network move SERVER {name}\n"))?;
    Ok(exit::OK)
}

/// Which networks `network delete` takes away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Delete {
    WhenEmpty,
    /// Only this computer forgets the network, and its servers go on. Example: a second computer deleted `main` and founded it again. The first one still has the old
    /// `main`, cannot take a server out of it any more, and has to let go of it before it can have the new one.
    AlsoWithServers(Yes),
}

/// What the person who types `network delete NAME --forget` said yes to already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Yes {
    Asks,
    /// `--yes`. When a change of the ACME account is open, it is asked all the same.
    WhenNothingIsOpen,
    /// `--yes --leave-open`.
    AlsoWithOpen,
}

/// What goes on without this computer when it forgets the network `name` with the servers `servers`, for the person who is asked next. `open`: what is open about its
/// ACME account.
fn what_goes_on(home: &Home, name: &str, servers: &[String], open: &[String]) -> String {
    let mut text = format!("This computer forgets the network {name}, and no server is asked.\n");
    let unheard = serverlist::unheard(home, name);
    let is_out = |server: &String| unheard.as_ref().is_ok_and(|(out, _)| out.contains(server));
    let stay: Vec<&str> = servers.iter().filter(|server| !is_out(server)).map(String::as_str).collect();
    if !stay.is_empty() {
        text.push_str(&format!("  these go on as before, with their sites, the secrets of these, the ACME account of the network, and the server list by which they let each other in: {}\n", stay.join(", ")));
    }
    match &unheard {
        Ok((out, missed)) => {
            if !out.is_empty() {
                let which = if missed.is_empty() { "the others".to_string() } else { missed.join(", ") };
                text.push_str(&format!("  {} was taken out, and {which} did not hear of it: they let it in for good when this computer forgets it. To tell them first: azproxy network remove {}\n", out.join(", "), out[0]));
            } else if !missed.is_empty() {
                text.push_str(&format!("  {} did not take the last change of the network\n", missed.join(", ")));
            }
        }
        Err(failure) => text.push_str(&format!("  whether a server that was taken out is still let in is not known: {}\n", failure.message)),
    }
    for line in open {
        text.push_str(&format!("  {line}. When this computer forgets the network, nobody does the rest\n"));
    }
    let notes = match serverlist::notes(home, name) {
        Ok(Some(notes)) => format!(" in {}", notes.dir().display()),
        // drop: a damaged list is a reason to forget the network, and the folder has the id that nobody can read
        Ok(None) | Err(_) => String::new(),
    };
    text.push_str(&format!("  what this computer noted about its sites stays{notes}, and so does the key of its ACME account. A new network named {name} is another one and uses neither\n"));
    text
}

/// Takes away a network, and what this computer keeps of its list.
fn delete(home: &Home, name: &str, which: Delete, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write) -> Result<i32, Failure> {
    let _turn = home.turn(name)?;
    let mut servers = networks::all_servers(home, name)?;
    match (which, serverlist::who_waits(home, name)) {
        (_, Ok(waits)) => servers.extend(waits),
        // drop: a damaged list may name a server that nobody can say here, and the network is let go of whoever is in it
        (Delete::AlsoWithServers(_), Err(_)) => {}
        (Delete::WhenEmpty, Err(failure)) => return Err(failure),
    }
    servers.sort();
    servers.dedup();
    if let (Delete::WhenEmpty, Some(first)) = (which, servers.first()) {
        return Err(Failure::new(exit::REFUSED, "network-not-empty", format!("the network {name} is not empty: {}. Take them out first, or move them: azproxy network remove {first}", servers.join(", "))));
    }
    let list = match serverlist::saved(home, name)? {
        Saved::List(list) => Some(azlin_sdt::text::hex(&list.origin)),
        Saved::Nothing | Saved::Damaged(_) => None,
    };
    match which {
        Delete::AlsoWithServers(yes) => {
            let open = account::open_of(home, name)?;
            if !servers.is_empty() || !open.is_empty() {
                say(out, &what_goes_on(home, name, &servers, &open))?;
                let agrees = match (yes, open.is_empty()) {
                    (Yes::AlsoWithOpen, _) | (Yes::WhenNothingIsOpen, true) => true,
                    (Yes::WhenNothingIsOpen, false) | (Yes::Asks, _) => ask(&format!("Forget {name}?")),
                };
                if !agrees {
                    let words = if open.is_empty() { "" } else { " --leave-open" };
                    return Err(Failure::new(exit::REFUSED, "not-agreed", format!("network delete: {name} is still here. Without a terminal to ask on: azproxy network delete {name} --forget --yes{words}")));
                }
            }
            if let Some(scope) = &list {
                acme_change::drop_notes(home, scope)?;
            }
        }
        // No server is in it any more, so nobody needs its account. It is ended before the name goes: a stop in between leaves the network here.
        Delete::WhenEmpty => {
            if let Some(scope) = &list {
                // drop: a note that cannot be read goes with the network
                let noted = acme_change::leaving_of(home, scope).ok().flatten();
                let (gone, elsewhere) = noted.map(|noted| (noted.servers, noted.elsewhere)).unwrap_or_default();
                // An account whose key file is damaged cannot be ended by anybody.
                let _changed = acme_change::begin(home, scope, &gone, &[], &mut azul_crypto::rng::OsRng)?;
                acme_change::settled(home, scope, &gone)?;
                if !elsewhere.is_empty() {
                    let who = elsewhere.iter().map(|(server, _)| server.name.as_str()).collect::<Vec<_>>().join(", ");
                    say(out, &format!("When another computer of yours made an ACME account of {name}, these still know its key: {who}. On that computer: azproxy acme new-account --network {name}\n"))?;
                    acme_change::settled_elsewhere(home, scope, &elsewhere.into_iter().map(|(server, _)| server).collect::<Vec<_>>())?;
                }
            }
        }
    }
    // A note that a server is on its way out means the network that goes now, and never the next one of this name.
    for server in home.names() {
        let noted = noted_leaving(home, &server);
        if noted.iter().any(|network| network == name) {
            note_leaving(home, &server, &noted.into_iter().filter(|network| network != name).collect::<Vec<_>>())?;
        }
    }
    // The list first: when the file of the network could not be taken away after it, the same command does the rest.
    serverlist::forget(home, name)?;
    if !servers.is_empty() {
        home.save_network(&Network::new(name).map_err(|error| proxy_failure(&error))?)?;
    }
    home.delete_network(name)?;
    say(out, &if servers.is_empty() {
        format!("network {name}: deleted\n")
    } else {
        format!("network {name}: this computer does not know it any more\nTo have it here again: azproxy network create {name}, then azproxy network move SERVER {name}\n")
    })?;
    let sites: Vec<String> = folders::of_network(home, name)?.into_iter().map(|binding| binding.host).collect();
    if !sites.is_empty() {
        say(out, &format!("These sites were deployed to it, and the next deploy of each one has to name another network with --network NAME: {}\n", sites.join(", ")))?;
    }
    Ok(exit::OK)
}

/// Which network a server goes into that was just installed: the one that `install --network` names; without that word the one where it is, and `default` for a
/// server in none.
///
/// # Errors
///
/// (2, `in-network`) for a server that is in another network than the named one, (78) when the list on the server cannot be read and no network is named.
pub(super) fn of_install(ssh: &dyn SshTransport, home: &Home, server: &str, request: crate::mesh::Request) -> Result<crate::mesh::Request, Failure> {
    // One that cannot be read here stops the command only when `default` would be taken ([`crate::mesh::Request::or_default`]).
    let here = crate::machines::networks_shown(home, server);
    let is_in = match here.first() {
        Some(network) => Named::In(network.clone()),
        None => crate::fleet::network_on(ssh, home, server)?,
    };
    match (is_in, &request.network) {
        (Named::In(held), Some(wanted)) if held != *wanted => Err(Failure::new(exit::REFUSED, "in-network", format!("{server} is in the network {held}, and a server is in one network at most. To move it: azproxy network move {server} {wanted}"))),
        (Named::In(_) | Named::NoNetwork | Named::NotReadable, Some(_)) => Ok(request),
        // One that this computer knows of is asked nothing more: the list is signed anew when something about the server is different.
        (Named::In(held), None) => Ok(if here.is_empty() { crate::mesh::Request { network: Some(held), ..request } } else { request }),
        (Named::NoNetwork, None) => request.or_default(home, server),
        (Named::NotReadable, None) => Err(Failure::config("list-damaged", format!("the list on {server} that says in which network it is cannot be read. Name the network: azproxy install --server {server} --network NAME"))),
    }
}

/// Whether a server goes into a network or out of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    In,
    Out,
}

/// What a server says about its network.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Says {
    NoNetwork,
    In(String),
    /// It does not answer, its list cannot be read, or this computer has no login for it.
    NotHeard,
}

/// Where a server is.
struct Place {
    /// By what this computer keeps ([`still_in`]). More than one only when a change did not end, or for a list that is damaged.
    here: Vec<String>,
    says: Says,
    /// Why it did not say anything, when no connection to it came about.
    silent: Option<Failure>,
}

/// What `network remove SERVER` is about.
enum Meant {
    /// Networks that this computer knew the server in when the command was typed.
    Networks(Vec<String>),
    /// By its own word the server is in another one: another computer of the owner has moved it there.
    MovedTo(String),
}

/// What the servers of the network that this computer knew a server in say about it, when the server itself says that it was moved.
enum Moved {
    /// None of them has it any more, or it was not known to be in one.
    Yes(Failure),
    /// The newest lists of these networks still name it. So nobody has taken it out, whatever it says itself.
    StillNamedIn(Vec<String>),
}

/// What a command does with one server in one network.
struct Step<'a> {
    network: &'a str,
    server: &'a str,
    way: Way,
    /// The command to type again when not everybody could be told.
    again: &'a str,
    says: &'a Says,
}

/// The servers of this computer, and the way to them.
struct Servers<'a> {
    ssh: &'a dyn SshTransport,
    bring: &'a Bring<'a>,
    home: &'a Home,
    env: &'a Env,
}

impl Servers<'_> {
    fn place_of(&self, server: &str) -> Result<Place, Failure> {
        let here = still_in(self.home, server)?;
        let mut silent = None;
        let says = if self.home.record(server).is_err() {
            Says::NotHeard
        } else {
            match crate::fleet::network_on(self.ssh, self.home, server) {
                Ok(Named::In(network)) => Says::In(network),
                Ok(Named::NoNetwork) => Says::NoNetwork,
                Ok(Named::NotReadable) => Says::NotHeard,
                // The question changes nothing there. The files here say enough to take it out, and it is told later.
                Err(failure) => {
                    silent = Some(failure);
                    Says::NotHeard
                }
            }
        };
        Ok(Place { here, says, silent })
    }

    /// The networks that `network remove` takes `server` out of. The person who types it means the one that this computer shows, never one that the server came
    /// into since. Example: `fra1` is in `shop` here, and a second computer has moved it to `blog`. The first computer leaves it in `blog`. A server that was off
    /// while this computer took it out of `shop` still says `shop`: that is no move, and it is told.
    fn meant(&self, server: &str, place: &Place) -> Result<Meant, Failure> {
        let noted = noted_leaving(self.home, server);
        let mut sure = Vec::new();
        for network in &place.here {
            // A damaged list may name the server or not.
            let is_damaged = matches!(serverlist::saved(self.home, network)?, Saved::Damaged(_));
            if !is_damaged || noted.contains(network) || self.home.network(network)?.members.iter().any(|member| member == server) {
                sure.push(network.clone());
            }
        }
        match &place.says {
            Says::In(now) if !place.here.contains(now) && !serverlist::is_behind(self.ssh, self.home, now, server)? => return Ok(Meant::MovedTo(now.clone())),
            Says::In(now) if !sure.contains(now) => sure.push(now.clone()),
            Says::In(_) | Says::NoNetwork | Says::NotHeard => {}
        }
        if !sure.is_empty() || place.here.len() < 2 {
            return Ok(Meant::Networks(if sure.is_empty() { place.here.clone() } else { sure }));
        }
        Err(Failure::config("list-damaged", format!("the server lists of {} on this computer are damaged, so it does not know in which of these networks {server} is, and {server} does not say it either. Nothing was changed. Next: the same command again when {server} answers", place.here.join(", "))))
    }

    /// The refusal to take out a server that another computer has moved into the network `now`. What this computer knows of both networks is read from their servers
    /// first, so that the same command, typed again, means the new one.
    ///
    /// The word of the server is not enough: one that a stranger took over can show an old list of a network where it was before, and would never be taken out of
    /// the one where it is. A move takes a server out of its old network first, so a network that still names it was not left.
    fn moved_meanwhile(&self, server: &str, now: &str, here: &[String], out: &mut dyn Write, err: &mut dyn Write) -> Result<Moved, Failure> {
        let mut still = Vec::new();
        for network in here {
            let _turn = serverlist::catch_up(self.ssh, self.home, network, About::Network, out, err)?.turn;
            if serverlist::members(self.home, network).iter().any(|member| member == server) {
                still.push(network.clone());
            }
        }
        if !still.is_empty() {
            return Ok(Moved::StillNamedIn(still));
        }
        let _turn = serverlist::catch_up(self.ssh, self.home, now, About::Servers(&[server]), out, err)?.turn;
        Ok(Moved::Yes(Failure::new(exit::REFUSED, "other-network", format!("{server} is in the network {now} now: another computer put it there. It stays there, and this computer has read the lists again. To take it out of {now}: azproxy network remove {server}"))))
    }

    fn move_to(&self, server: &str, network: &str, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        self.home.record(server)?;
        if network != networks::DEFAULT || self.home.network_names().iter().any(|name| name == network) {
            // Before anything is changed: a server that left its network has to find a place in the other one.
            if let Saved::Damaged(_) = serverlist::saved(self.home, network)? {
                // The servers of the network have it, and the newest one takes the place of the damaged one.
                let _turn = serverlist::catch_up(self.ssh, self.home, network, About::Network, out, err)?.turn;
            }
            let _is_readable = self.home.network(network)?;
            let there = serverlist::members(self.home, network);
            if there.len() >= MAX_MEMBERS && !there.iter().any(|member| member == server) {
                return Err(Failure::new(exit::REFUSED, "sdt-network-full", format!("the network {network} has {MAX_MEMBERS} servers, the most there can be. Nothing was changed")));
            }
        }
        let place = self.place_of(server)?;
        // It has to take the new list. Out of its old network and not in the new one it would be in none.
        if let Some(failure) = place.silent {
            return Err(Failure { message: format!("{}. Nothing was changed", failure.message), ..failure });
        }
        let again = format!("azproxy network move {server} {network}");
        let mut olds = place.here;
        if let Says::In(now) = &place.says {
            olds.push(now.clone());
        }
        olds.sort();
        olds.dedup();
        olds.retain(|old| old != network);
        // One that is in the network already is told again, and keeps the folder that it works in.
        let stays = matches!(&place.says, Says::In(now) if now == network);
        if !stays {
            self.agree(server, network, ask, out)?;
        }
        acme_change::stays(self.home, server)?;
        let left = self.leave(server, &olds, &place.says, &again, out, err)?;
        let joined = self.change(&Step { network, server, way: Way::In, again: &again, says: &place.says }, out, err)?;
        // The list first: a server that has a site and no list yet takes itself for the only one and starts an app beside its files.
        let brought = if serverlist::undelivered(self.home, network).iter().any(|name| name == server) {
            say(out, &format!("the sites of {network} are not brought to {server}: it has not taken the list\n"))?;
            exit::TRY_LATER
        } else {
            (self.bring)(self.home, network, server, out, err)?
        };
        self.say_what_stays(server, Some(network), out, err)?;
        Ok([joined, brought, left].into_iter().find(|status| *status != exit::OK).unwrap_or(exit::OK))
    }

    /// Names the sites that the server shows, because none of them gets anything new in the other network before it is published there, and asks. A server without a
    /// site is not asked about.
    fn agree(&self, server: &str, network: &str, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write) -> Result<(), Failure> {
        let unchanged = |failure: Failure| Failure { message: format!("{}. Nothing was changed", failure.message), ..failure };
        let listing = sitelist::listing_of(self.ssh, self.home, &[server.to_string()], None);
        if let Some((_, why)) = listing.formers_unknown().first() {
            return Err(Failure::new(exit::TRY_LATER, "sites-unread", format!("{server} did not say which sites it shows: {why}. Nothing was changed")));
        }
        let rows: Vec<&sitelist::SiteInfo> = listing.proxies.iter().flat_map(|proxy| proxy.sites.iter().flatten()).collect();
        let mut hosts: Vec<&str> = rows.iter().map(|row| row.host.as_str()).chain(listing.formers().iter().map(|(_, former)| former.host.as_str())).collect();
        hosts.sort_unstable();
        hosts.dedup();
        if hosts.is_empty() {
            return Ok(());
        }
        let mut text = format!("{server} shows these sites: {}\nIn {network} each of them goes on with the version and the certificate that it has, and gets no new one of either until it is published there: azproxy deploy FOLDER --site HOST --network {network}\n", hosts.join(", "));
        for site in crate::farewell::look(self.ssh, self.home, server).map_err(unchanged)?.kept_sites().iter().filter(|site| hosts.contains(&site.host.as_str())) {
            let mut parts = Vec::new();
            if !site.data.is_empty() {
                parts.push("files that its app wrote".to_string());
            }
            if !site.keys.is_empty() {
                parts.push(format!("the secrets {} of its app", site.keys.join(", ")));
            }
            if !parts.is_empty() {
                text.push_str(&format!("  {} has {}: the deploy asks whether it takes them over\n", site.label(), parts.join(" and ")));
            }
        }
        for row in rows.iter().filter(|row| row.paused.is_some()) {
            text.push_str(&format!("  {} is paused, and stays so until it is published in {network}. To let it go on: azproxy site go-on {} before the move\n", row.host, row.host));
        }
        say(out, &text)?;
        if ask(&format!("Move {server} to {network}?")) {
            return Ok(());
        }
        Err(Failure::new(exit::REFUSED, "not-agreed", format!("network move: nothing was changed. Without a terminal to ask on: azproxy network move {server} {network} --yes")))
    }

    fn remove(&self, server: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        let place = self.place_of(server)?;
        let networks = match self.meant(server, &place)? {
            Meant::Networks(networks) => networks,
            Meant::MovedTo(now) => match self.moved_meanwhile(server, &now, &place.here, out, err)? {
                Moved::Yes(refusal) => {
                    // drop: the lists that were read may say that somebody is out; what is open after this is said, and `azproxy status` names it
                    let _ = account::go_on(self.env, self.ssh, self.home, out, err);
                    return Err(refusal);
                }
                Moved::StillNamedIn(networks) => {
                    // drop: a reader that went away ends no command that is under way
                    let _ = writeln!(err, "azproxy: {server} says that it is in the network {now}, and the newest list of {} still names it. It is taken out of {}. To take it out of {now} as well: the same command again", networks.join(", "), networks.join(", "));
                    networks
                }
            },
        };
        if networks.is_empty() {
            // One that does not answer may be in a network that another computer put it in.
            return Err(place.silent.unwrap_or_else(|| Failure::new(exit::REFUSED, "not-a-member", format!("{server} is in no network"))));
        }
        let left = self.leave(server, &networks, &place.says, &format!("azproxy network remove {server}"), out, err);
        // Also when not everybody could be told: it is out here, and it knows the accounts.
        let after = account::after_removal(self.env, self.ssh, self.home, out, err);
        let status = left?;
        self.say_what_stays(server, None, out, err)?;
        if after.had_account {
            say(out, &super::left_with_the_account(server))?;
        }
        Ok(match after.left {
            Left::Something if status == exit::OK => exit::TRY_LATER,
            Left::Something | Left::Nothing => status,
        })
    }

    /// Takes `server` out of `networks`. They are written down until every server of them knows it, so that the same command again does the rest.
    fn leave(&self, server: &str, networks: &[String], says: &Says, again: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        note_leaving(self.home, server, networks)?;
        let mut whole = exit::OK;
        for network in networks {
            let status = self.change(&Step { network, server, way: Way::Out, again, says }, out, err)?;
            whole = if whole == exit::OK { status } else { whole };
        }
        if whole == exit::OK {
            note_leaving(self.home, server, &[])?;
        }
        Ok(whole)
    }

    /// Which sites `server` keeps that no deploy reaches any more. `network`: the one that it is in now, whose sites come to it.
    fn say_what_stays(&self, server: &str, network: Option<&str>, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
        let of_network: Vec<String> = match network {
            Some(network) => folders::of_network(self.home, network)?.into_iter().map(|binding| binding.host).collect(),
            None => Vec::new(),
        };
        if let (Some(network), false) = (network, of_network.is_empty()) {
            say(out, &format!("{server} gets the sites of {network}: {}\n", of_network.join(", ")))?;
        }
        if self.home.record(server).is_err() {
            return Ok(());
        }
        match crate::fleet::look(self.ssh, self.home, server) {
            Ok(seen) => {
                let stay: Vec<String> = seen.sites.into_iter().filter(|site| !of_network.contains(site)).collect();
                if !stay.is_empty() {
                    let commands: String = stay.iter().map(|site| format!("  azproxy site remove {site} --proxy {server}\n")).collect();
                    say(out, &format!("{server} still answers for these sites, and they get no new version there any more: {}. To take one away:\n{commands}", stay.join(", ")))?;
                }
            }
            Err(failure) => return say(out, &format!("{server} did not say which sites it keeps ({}). It still answers with the ones that it has. To take one away: azproxy site remove HOST --proxy {server}\n", failure.message)),
        }
        // What it shows from the network before. A deploy goes by the note when the server does not answer.
        let listing = sitelist::listing_of(self.ssh, self.home, &[server.to_string()], None);
        let formers = listing.formers();
        if let (Some(network), true) = (network, listing.formers_unknown().is_empty()) {
            let hosts: Vec<String> = formers.iter().filter(|(_, former)| former.asks).map(|(_, former)| former.host.clone()).collect();
            serverlist::note_came(self.home, network, server, &hosts)?;
        }
        for (_, why) in listing.formers_unknown() {
            // drop: a reader that went away ends no command that is under way
            let _ = writeln!(err, "azproxy: {server} did not say what it shows from the network before: {why}");
        }
        if !formers.is_empty() {
            say(out, &format!("{}To take one away: azproxy site remove HOST --from-before --proxy {server}\n", listing.formers_text(None)))?;
        }
        Ok(())
    }

    /// Puts a server into a network or takes it out: here first, then in the signed list, then on the servers.
    fn change(&self, step: &Step<'_>, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        let (ssh, home) = (self.ssh, self.home);
        let Step { network, server, way, again, says } = *step;
        let one = [server];
        let (about, left): (About<'_>, &[&str]) = match way {
            Way::In => (About::Servers(&one), &[]),
            Way::Out => (About::Leaving(&one), &one),
        };
        // One that is out by its own word, or in another network, has nothing to hear from this one.
        let hear = match says {
            Says::NoNetwork => Hears::Nothing,
            Says::In(held) if held != network => Hears::Nothing,
            Says::In(_) | Says::NotHeard => Hears::TheList,
        };
        let caught = serverlist::catch_up(ssh, home, network, about, out, err)?;
        if !home.network_names().iter().any(|name| name == network) {
            // One that another program made just now is as good.
            let _is_new = home.make_network(&Network::new(network).map_err(|error| proxy_failure(&error))?)?;
        }
        // The members are saved before the list is signed. A signing that fails loses no removal.
        let (members, ()) = home.change_network(network, |members| {
            match way {
                Way::In => members.add(server).map(|_is_new| ()),
                // One that is out of it here already may still be named by the list.
                Way::Out => members.remove(server).map(|_was_in| ()),
            }
            .map_err(|error| proxy_failure(&error))
        })?;
        let count = members.members.len();
        let words = match way {
            Way::In => "is in it now",
            Way::Out => "is out of it",
        };
        say(out, &format!("network {network}: {server} {words}, {count} server{}\n", if count == 1 { "" } else { "s" }))?;
        serverlist::will_leave(ssh, home, network, left)?;
        // Compared with the list that was signed last, not with the members before: a list that could not be signed, or that a server missed, is
        // made up for.
        let names_it = |list: &ServerList| list.members.iter().any(|member| member.name == server);
        let still_named = way == Way::Out && serverlist::saved(home, network)?.list().is_some_and(|list| names_it(&list));
        if !still_named && serverlist::is_settled(home, &members, &caught, self.env.resolve.unwrap_or(crate::mesh::system_resolve))? {
            // The list goes without the server already, or never named it. The server may not have heard it.
            serverlist::will_leave_no_more(home, network)?;
            if hear == Hears::TheList {
                serverlist::tell_again(ssh, home, network, left, out, err)?;
            }
            return Ok(exit::OK);
        }
        // Told as well, so that it lets the others go at once and does not go on as a network of its own.
        let done = network_changed(home, ssh, self.env, network, caught, Leavers { servers: left, hear }, &crate::steer::DnsAsk::default(), None, out, err);
        if way == Way::Out && done.is_ok() {
            say(out, &secrets_left(home, network, server))?;
        }
        // It says itself what to do.
        if matches!(&done, Err(failure) if failure.code == "nobody-says") {
            return done;
        }
        let now = serverlist::saved(home, network)?.list();
        let is_named = now.as_ref().is_some_and(names_it);
        let missing = serverlist::undelivered(home, network);
        if !missing.is_empty() || is_named != (way == Way::In) {
            let late = if missing.is_empty() { "the servers".to_string() } else { missing.join(", ") };
            // drop: a reader that went away ends no command that is under way
            let _ = writeln!(err, "azproxy: the new list of {network} is not on {late}: a server that was taken out keeps its access there\nNext: {again}   (until this command ends with 0)");
        }
        done
    }
}

#[cfg(test)]
#[path = "network_test.rs"]
mod tests;
