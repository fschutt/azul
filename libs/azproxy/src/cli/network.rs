//! `azproxy network create | move | remove | delete`. The servers of a network know each other by the signed list, so a change of the members signs a new one and
//! gives it to the servers that are in and to the one that left: a server that was taken out is refused by the others from then on.
//!
//! A server is in one network at most. So `network move` takes it out of the one where it is, and then puts it into the other one. When the second half does not
//! work, the server is in no network, and the same command again puts it in.

use std::io::Write;

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::network::{Network, MAX_MEMBERS};
use azworkspace_core::ssh::SshTransport;

use super::{bring_sites, home_of, network_changed, say, secrets_left, still_in, CliSsh, Env};
use crate::{
    args::Parsed,
    folders,
    home::{proxy_failure, Home},
    networks,
    serverlist::{self, About, ServerList},
};

pub(super) fn command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let ssh = CliSsh::of(env);
    let status = with(&ssh, parsed, env, out, err)?;
    match parsed.positionals.as_slice() {
        // The list first: a server that has a site and no list yet takes itself for the only one and starts an app beside its files.
        [verb, server, network] if verb == "move" && status == exit::OK => bring_sites(&home_of(env)?, &ssh, env, network, server, out, err),
        _ => Ok(status),
    }
}

/// [`command`] over any way to the servers, without the sites that a server gets from its new network.
pub(super) fn with(ssh: &dyn SshTransport, parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let to = Servers { ssh, home: &home, env };
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["move", server, network] => to.move_to(server, network, out, err),
        ["move", ..] => Err(Failure::usage("network move: say which server and which network: azproxy network move SERVER NAME")),
        ["remove", server] => to.remove(server, out, err),
        ["remove", ..] => Err(Failure::usage("network remove: say which server: azproxy network remove SERVER")),
        _ => networks::run(parsed, &home, out),
    }
}

/// Whether a server goes into a network or out of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    In,
    Out,
}

/// The servers of this computer, and the way to them.
struct Servers<'a> {
    ssh: &'a dyn SshTransport,
    home: &'a Home,
    env: &'a Env,
}

impl Servers<'_> {
    /// The networks that `server` is in: by the files here, by the lists, and by its own word. More than one only when a change did not end, or when another
    /// computer moved it.
    fn networks_of(&self, server: &str) -> Result<Vec<String>, Failure> {
        let mut all = still_in(self.home, server)?;
        if self.home.record(server).is_ok() {
            // A server that does not answer is said by the command itself, when it needs it.
            all.extend(crate::fleet::network_on(self.ssh, self.home, server).unwrap_or_default());
        }
        all.sort();
        all.dedup();
        Ok(all)
    }

    fn move_to(&self, server: &str, network: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        self.home.record(server)?;
        if network != networks::DEFAULT || self.home.network_names().iter().any(|name| name == network) {
            // Before anything is changed: a server that left its network has to find a place in the other one.
            let there = networks::all_servers(self.home, network)?;
            if there.len() >= MAX_MEMBERS && !there.iter().any(|member| member == server) {
                return Err(Failure::new(exit::REFUSED, "sdt-network-full", format!("the network {network} has {MAX_MEMBERS} servers, the most there can be. Nothing was changed")));
            }
        }
        for old in self.networks_of(server)?.iter().filter(|old| *old != network) {
            let status = self.change(old, server, Way::Out, out, err)?;
            if status != exit::OK {
                // drop: a reader that went away ends no command that is under way
                let _ = writeln!(err, "azproxy: not every server of {old} knows yet that {server} is out of it");
            }
        }
        let status = self.change(network, server, Way::In, out, err)?;
        self.say_what_stays(server, Some(network), out)?;
        Ok(status)
    }

    fn remove(&self, server: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        let all = self.networks_of(server)?;
        if all.is_empty() {
            return Err(Failure::new(exit::REFUSED, "not-a-member", format!("{server} is in no network")));
        }
        let mut status = exit::OK;
        for network in &all {
            let done = self.change(network, server, Way::Out, out, err)?;
            status = if status == exit::OK { done } else { status };
        }
        self.say_what_stays(server, None, out)?;
        if crate::acme::acme_dir(self.home).is_dir() {
            say(out, &super::acme_key_left(server, &format!("azproxy cert HOST --acme --network {} --new-account", all[0])))?;
        }
        Ok(status)
    }

    /// Which sites `server` keeps that no deploy reaches any more. `network`: the one that it is in now, whose sites come to it.
    fn say_what_stays(&self, server: &str, network: Option<&str>, out: &mut dyn Write) -> Result<(), Failure> {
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
                    say(out, &format!("{server} keeps these sites and still answers with them, and no deploy to a network brings them a new version: {}. To take one away: azproxy site remove HOST --proxy {server}\n", stay.join(", ")))?;
                }
            }
            Err(failure) => say(out, &format!("{server} did not say which sites it keeps ({}). It still answers with the ones that it has. To take one away: azproxy site remove HOST --proxy {server}\n", failure.message))?,
        }
        Ok(())
    }

    /// Puts `server` into `network` or takes it out: here first, then in the signed list, then on the servers.
    fn change(&self, network: &str, server: &str, way: Way, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        let (ssh, home) = (self.ssh, self.home);
        let one = [server];
        let (about, left): (About<'_>, &[&str]) = match way {
            Way::In => (About::Servers(&one), &[]),
            Way::Out => (About::Leaving(&one), &one),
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
                Way::Out => members.remove(server),
            }
            .map_err(|error| proxy_failure(&error))
        })?;
        let count = members.members.len();
        let words = match way {
            Way::In => "is in it now",
            Way::Out => "is out of it",
        };
        say(out, &format!("network {network}: {server} {words}, {count} server{}\n", if count == 1 { "" } else { "s" }))?;
        serverlist::will_leave(home, network, left)?;
        // Compared with the list that was signed last, not with the members before: a list that could not be signed, or that a server missed, is
        // made up for.
        let names_it = |list: &ServerList| list.members.iter().any(|member| member.name == server);
        let still_named = way == Way::Out && serverlist::saved(home, network)?.list().is_some_and(|list| names_it(&list));
        if !still_named && serverlist::is_settled(home, &members, &caught, self.env.resolve.unwrap_or(crate::mesh::system_resolve))? {
            // The list goes without the server already, or never named it. The server may not have heard it.
            serverlist::will_leave_no_more(home, network)?;
            serverlist::tell_again(ssh, home, network, left, out, err)?;
            return Ok(exit::OK);
        }
        // Told as well, so that it lets the others go at once and does not go on as a network of its own.
        let done = network_changed(home, ssh, self.env, network, caught, left, &crate::steer::DnsAsk::default(), None, out, err);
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
            let next = match way {
                Way::In => format!("azproxy network move {server} {network}"),
                Way::Out => format!("azproxy network remove {server}"),
            };
            // drop: a reader that went away ends no command that is under way
            let _ = writeln!(err, "azproxy: the new list of {network} is not on {late}: a server that was taken out keeps its access there\nNext: {next}   (until this command ends with 0)");
        }
        done
    }
}
