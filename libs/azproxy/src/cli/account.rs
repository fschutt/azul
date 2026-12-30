//! `azproxy acme new-account | go-on`, and what a removal does about the account at the certificate authority ([`crate::acme_change`]).

use std::{io::Write, path::Path};

use serde_json::json;

use azdrive_cli::tools::exit::{self, Failure};

use super::{say, Env};
use crate::{acme::AccountName, acme_site, args::Parsed, store::Store};

/// The most bytes of a key on the standard input.
const KEY_MAX: usize = 4096;

/// What the computer of the owner runs on a server: `acme take-account ACCOUNT` reads the new key from the standard input, and `acme accounts` names the accounts.
pub(super) fn on_server(parsed: &Parsed, env: &Env, words: &[&str], out: &mut dyn Write) -> Result<i32, Failure> {
    let root = parsed.value("root").ok_or_else(|| Failure::usage("acme: this word is for a server: --root DIR"))?;
    let answer = Store::open(Path::new(root)).and_then(|store| match words {
        ["take-account", account] => {
            let read = env.stdin.as_ref().ok_or_else(|| Failure::usage("acme take-account: the key comes from the standard input"))?;
            let key = zeroize::Zeroizing::new(read.read(KEY_MAX).map_err(|error| Failure::io("the standard input", &error))?);
            let key = std::str::from_utf8(&key).map_err(|_| Failure::usage("acme take-account: the key is not text"))?;
            let had = acme_site::change_account(&store, &AccountName::parse(account)?, key)?;
            Ok(json!({ "ok": true, "had": had.word() }))
        }
        _ => Ok(json!({ "ok": true, "accounts": acme_site::accounts(&store)?.iter().map(AccountName::as_str).collect::<Vec<_>>() })),
    });
    let done = answer.and_then(|value| say(out, &crate::json::pretty(&value)).map(|()| exit::OK));
    crate::relay::command::said(parsed, out, done)
}

#[cfg(feature = "install")]
pub(super) use over_ssh::{after_removal, before_removal, command, go_on, open_lines, renew};

#[cfg(feature = "install")]
mod over_ssh {
    use std::io::Write;

    use azdrive_cli::tools::exit::{self, Failure};
    use azul_crypto::rng::OsRng;
    use azworkspace_core::ssh::SshTransport;

    use crate::{
        acme::{AccountName, Holder},
        acme_change::{self, Changed, Had, Leaving, Left, OldAccount, Ways, Whose},
        args::Parsed,
        cli::{acme_connect, home_of, network_holder, say, CliSsh, Env},
        home::Home,
        machines, networks, outcome,
        relay::remote,
        serverlist::{self, Saved},
    };

    /// The network or the proxy that an account is of. Its name has the id of a network, or the name of the proxy.
    fn whose(home: &Home, account: &AccountName) -> Whose {
        let mut unread = None;
        for network in home.network_names() {
            match serverlist::saved(home, &network) {
                Ok(Saved::List(list)) if account.as_str().starts_with(&format!("account-{}-", Holder::network(&network, &list.origin).scope)) => {
                    return Whose { servers: keepers(home, &network).map_err(|failure| failure.message), name: format!("the network {network}") };
                }
                // A network without a list never asked for a certificate.
                Ok(Saved::List(_) | Saved::Nothing) => {}
                Ok(Saved::Damaged(why)) => unread = Some(why),
                Err(failure) => unread = Some(failure.message),
            }
        }
        // The longest name that fits: `web` and `web-1` may both be names.
        let proxy = home.names().into_iter().filter(|name| account.as_str().starts_with(&format!("account-{name}-"))).max_by_key(String::len);
        match (proxy, unread) {
            (Some(name), _) => Whose { name: format!("the server {name}"), servers: Ok(vec![name]) },
            (None, Some(why)) => Whose { name: format!("a network whose server list cannot be read, or that is not here any more ({})", account.as_str()), servers: Err(why) },
            (None, None) => Whose { name: format!("a network or a server that is not here any more ({})", account.as_str()), servers: Ok(Vec::new()) },
        }
    }

    /// The servers that keep the account of `network`: its own, and the ones that the owner moved from it to another network. Those still show the sites of
    /// before and renew their certificates. A server that is being taken out keeps none.
    fn keepers(home: &Home, network: &str) -> Result<Vec<String>, Failure> {
        let mut servers = networks::all_servers(home, network)?;
        let out = serverlist::taken_out(home, network)?;
        let going: Vec<String> = acme_change::leaving(home)?.into_iter().flat_map(|leaving| leaving.servers).collect();
        for name in home.names() {
            if !servers.contains(&name) && home.record(&name).is_ok_and(|record| out.contains(&record.link)) && !machines::networks_of(home, &name)?.is_empty() {
                servers.push(name);
            }
        }
        servers.retain(|name| !going.contains(name));
        Ok(servers)
    }

    fn give(ssh: &dyn SshTransport, home: &Home, server: &str, account: &AccountName, pem: &str) -> Result<Had, Failure> {
        if home.record(server).is_err() {
            return Err(Failure::new(exit::REFUSED, "no-login", "this computer has no login for it: another computer of the owner put it into the network. On that one: azproxy acme new-account".to_string()));
        }
        let answer = outcome::one(outcome::of_value(remote::ask(ssh, home, server, &["acme", "take-account", account.as_str(), "--json"], Some(pem.as_bytes()))?))?;
        answer["had"].as_str().and_then(Had::of_word).ok_or_else(|| Failure::new(exit::TRY_LATER, "answer-unread", "it did not say which key it had"))
    }

    fn finish(env: &Env, ssh: &dyn SshTransport, home: &Home, out: &mut dyn Write, err: &mut dyn Write) -> Result<Left, Failure> {
        let connect = acme_connect(home, env.now);
        let sleep = |seconds: u64| std::thread::sleep(std::time::Duration::from_secs(seconds));
        let ways = Ways { connect: &connect, sleep: &sleep, give: &|server, account, pem| give(ssh, home, server, account, pem), whose: &|account| whose(home, account) };
        acme_change::finish(home, &ways, &mut OsRng, out, err)
    }

    /// Tries what an earlier change or a removal left open. Its trouble is a line, and never the end of the command that it goes with.
    pub(in crate::cli) fn go_on(env: &Env, ssh: &dyn SshTransport, home: &Home, out: &mut dyn Write, err: &mut dyn Write) -> Left {
        after_removal(env, ssh, home, out, err).left
    }

    /// [`finish`], when something is open.
    fn finish_open(env: &Env, ssh: &dyn SshTransport, home: &Home, out: &mut dyn Write, err: &mut dyn Write) -> Left {
        match acme_change::open(home) {
            Ok(rests) if rests.is_empty() => return Left::Nothing,
            Ok(_) | Err(_) => {}
        }
        finish(env, ssh, home, out, err).unwrap_or_else(|failure| {
            // drop: a reader that went away ends no command that is under way
            let _ = writeln!(err, "azproxy: the change of an ACME account is not finished: {}. To try it again: azproxy acme go-on", failure.message);
            Left::Something
        })
    }

    /// Writes down whose accounts `server` knows, before it goes out of `networks`: the ones of these, and of each network that it was in before, whose sites it may
    /// still show. Whatever stops the removal after its first step, [`after_removal`] finds the note, now or in a later command.
    pub(in crate::cli) fn before_removal(home: &Home, server: &str, networks: &[String], err: &mut dyn Write) -> Result<(), Failure> {
        let link = home.record(server).ok().map(|record| record.link);
        for network in home.network_names() {
            let was_in = link.is_some_and(|link| serverlist::taken_out(home, &network).is_ok_and(|out| out.contains(&link)));
            if !was_in && !networks.contains(&network) {
                continue;
            }
            match serverlist::saved(home, &network) {
                Ok(Saved::List(list)) => acme_change::will_leave(home, &Holder::network(&network, &list.origin).scope, Some(&network), server)?,
                Ok(Saved::Nothing) => {}
                // A list that cannot be read does not keep a server in.
                Ok(Saved::Damaged(why)) | Err(Failure { message: why, .. }) => {
                    // drop: a reader that went away ends no command that is under way
                    let _ = writeln!(err, "azproxy: {server} may know the ACME account of the network {network}, which stays as it is, because its server list here cannot be read: {why}. Later: azproxy acme new-account --network {network}");
                }
            }
        }
        Ok(())
    }

    /// Where the removal behind a note is.
    enum Removal {
        /// A server that it names is still in the network, or in the list of this computer: the removal did not get that far.
        NotYet,
        /// These servers stay and get the new key.
        Done(Vec<String>),
    }

    fn removal(home: &Home, leaving: &Leaving) -> Result<Removal, Failure> {
        let Some(network) = &leaving.network else {
            return Ok(if leaving.servers.iter().any(|name| home.record(name).is_ok()) { Removal::NotYet } else { Removal::Done(Vec::new()) });
        };
        if !home.network_names().contains(network) {
            return Ok(Removal::Done(Vec::new()));
        }
        match serverlist::saved(home, network)? {
            Saved::Damaged(why) => return Err(Failure::config("list-damaged", why)),
            // Another network has the name now.
            Saved::List(list) if Holder::network(network, &list.origin).scope != leaving.scope => return Ok(Removal::Done(Vec::new())),
            Saved::Nothing => return Ok(Removal::Done(Vec::new())),
            Saved::List(_) => {}
        }
        if home.network(network)?.members.iter().any(|member| leaving.servers.contains(member)) {
            return Ok(Removal::NotYet);
        }
        keepers(home, network).map(Removal::Done)
    }

    /// Says which old accounts cannot be ended from here.
    fn say_lost(changed: &[Changed], name: &str, err: &mut dyn Write) {
        for change in changed {
            match &change.old {
                OldAccount::IsEnded => {}
                OldAccount::Lost(why) => {
                    // drop: a reader that went away ends no command that is under way
                    let _ = writeln!(err, "azproxy: {name} gets a new ACME account. The old one cannot be ended from here, because its key file is damaged ({why}): a server that was taken out can still use its key");
                }
            }
        }
    }

    /// What came of the accounts after a removal.
    pub(in crate::cli) struct After {
        pub left: Left,
        /// Whether the server that was taken out knew one.
        pub had_account: bool,
    }

    /// The servers of an account know its key, so the ones that a server knew are changed once it is out ([`before_removal`]). The removal holds whatever comes of
    /// this: what does not work is said, written down and tried again.
    pub(in crate::cli) fn after_removal(env: &Env, ssh: &dyn SshTransport, home: &Home, out: &mut dyn Write, err: &mut dyn Write) -> After {
        let (mut open, mut had_account) = (Left::Nothing, false);
        let notes = acme_change::leaving(home).unwrap_or_else(|failure| {
            open = Left::Something;
            // drop: a reader that went away ends no command that is under way
            let _ = writeln!(err, "azproxy: whether a removal has to change an ACME account is not known: {}", failure.message);
            Vec::new()
        });
        for leaving in &notes {
            let (name, servers) = (holder_name(leaving), leaving.servers.join(", "));
            let begun = removal(home, leaving).and_then(|removal| match removal {
                // The removal said what to do, and `azproxy status` names it.
                Removal::NotYet => Ok(None),
                Removal::Done(staying) => Ok(Some((acme_change::begin(home, &leaving.scope, &staying, &mut OsRng)?, staying))),
            });
            match begun {
                Ok(None) => {}
                Ok(Some((changed, staying))) if changed.is_empty() => {
                    if let Some(line) = leaving.network.as_ref().and_then(|network| made_elsewhere(ssh, home, network, &leaving.scope, &servers, &staying)) {
                        had_account = true;
                        // drop: as above
                        let _ = writeln!(err, "azproxy: {line}");
                    }
                }
                Ok(Some((changed, _))) => {
                    had_account = true;
                    say_lost(&changed, &name, err);
                }
                Err(failure) => {
                    open = Left::Something;
                    // drop: as above
                    let _ = writeln!(err, "azproxy: {name} keeps its ACME account, whose key {servers} still knows: {}. It is written down. To try it again: azproxy acme go-on", failure.message);
                }
            }
        }
        let left = match finish_open(env, ssh, home, out, err) {
            Left::Nothing => open,
            Left::Something => Left::Something,
        };
        After { left, had_account }
    }

    /// The servers have an account of the network that this computer has no key of: another computer of the owner made it. This one can neither end it nor replace it.
    fn made_elsewhere(ssh: &dyn SshTransport, home: &Home, network: &str, scope: &str, out: &str, staying: &[String]) -> Option<String> {
        let mut unknown = Vec::new();
        for server in staying.iter().filter(|server| home.record(server).is_ok()) {
            let answer = remote::ask(ssh, home, server, &["acme", "accounts", "--json"], None);
            match answer.ok().and_then(|answer| Some(answer["accounts"].as_array()?.iter().filter_map(|name| name.as_str().map(str::to_string)).collect::<Vec<String>>())) {
                Some(accounts) if accounts.iter().any(|name| name.starts_with(&format!("account-{scope}-"))) => {
                    return Some(format!("the network {network} has an ACME account that another computer of the owner made, and {out} still knows its key. On that computer: azproxy acme new-account --network {network}"));
                }
                // One server that says no is enough: they all have the same accounts.
                Some(_) => return None,
                None => unknown.push(server.as_str()),
            }
        }
        (!unknown.is_empty()).then(|| format!("{} did not say whether the network {network} has an ACME account. If it has one, {out} still knows its key: azproxy acme new-account --network {network}", unknown.join(", ")))
    }

    fn holder_name(leaving: &Leaving) -> String {
        leaving.network.as_ref().map_or_else(|| format!("the server {}", leaving.scope), |network| format!("the network {network}"))
    }

    /// The scope of a command: the account's holder and the servers that get the new key.
    fn holder_of(home: &Home, parsed: &Parsed) -> Result<(Holder, Vec<String>), Failure> {
        match (parsed.value("network"), parsed.value("proxy")) {
            (Some(network), None) => Ok((network_holder(home, network)?, keepers(home, network)?)),
            (None, Some(name)) => Ok((Holder::proxy(home.record(name).map(|_| name)?), vec![name.to_string()])),
            (None, None) | (Some(_), Some(_)) => Err(Failure::usage("acme new-account: say whose account: --network NAME or --proxy NAME")),
        }
    }

    fn status(left: Left) -> i32 {
        match left {
            Left::Nothing => exit::OK,
            Left::Something => exit::TRY_LATER,
        }
    }

    pub(in crate::cli) fn command(parsed: &Parsed, env: &Env, word: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        let (home, ssh) = (home_of(env)?, CliSsh::of(env));
        if word == "go-on" {
            if acme_change::open(&home)?.is_empty() && acme_change::leaving(&home)?.is_empty() {
                say(out, "No change of an ACME account is open\n")?;
                return Ok(exit::OK);
            }
            return Ok(status(go_on(env, &ssh, &home, out, err)));
        }
        let (holder, servers) = holder_of(&home, parsed)?;
        let changed = acme_change::begin(&home, &holder.scope, &servers, &mut OsRng)?;
        say_lost(&changed, &holder.name, err);
        if changed.is_empty() {
            return Err(Failure::new(exit::REFUSED, "no-account", format!("this computer has no ACME account of {}. The first certificate makes one: azproxy cert HOST --acme", holder.name)));
        }
        finish(env, &ssh, &home, out, err).map(status)
    }

    /// `cert HOST --acme --new-account`: a new account on every server before the certificate is ordered with it. Without an account yet, the order makes the first.
    pub(in crate::cli) fn renew(env: &Env, ssh: &dyn SshTransport, home: &Home, scope: &crate::acme_owner::Scope<'_>, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
        let (holder, servers) = match scope {
            crate::acme_owner::Scope::Network(network) => (network_holder(home, network)?, keepers(home, network)?),
            crate::acme_owner::Scope::Proxy(name) => (Holder::proxy(name), vec![(*name).to_string()]),
        };
        let changed = acme_change::begin(home, &holder.scope, &servers, &mut OsRng)?;
        say_lost(&changed, &holder.name, err);
        if !changed.is_empty() {
            // drop: what is open is said and written down, and the order goes on with the new account
            let _ = finish(env, ssh, home, out, err)?;
        }
        Ok(())
    }

    /// What is open, a line each, for `azproxy status` and `azproxy network`.
    pub(in crate::cli) fn open_lines(home: &Home) -> Vec<String> {
        let unread = |failure: Failure| vec![format!("ACME accounts: what is open cannot be read: {}", failure.message)];
        let mut lines = acme_change::open(home).map_or_else(unread, |rests| rests.iter().map(|rest| rest.line(&whose(home, &rest.account).name)).collect());
        lines.extend(acme_change::leaving(home).map_or_else(unread, |notes| {
            let line = |leaving: &Leaving| {
                let (name, servers) = (holder_name(leaving), leaving.servers.join(", "));
                match removal(home, leaving) {
                    Ok(Removal::NotYet) => format!("ACME account of {name}: it is changed when {servers} is out, and that removal did not end"),
                    Ok(Removal::Done(_)) => format!("ACME account of {name}: {servers} was taken out and may still know its key"),
                    Err(failure) => format!("ACME account of {name}: {servers} may still know its key: {}", failure.message),
                }
            };
            notes.iter().map(line).collect()
        }));
        lines
    }
}

#[cfg(all(test, feature = "install"))]
#[path = "account_test.rs"]
mod tests;
