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
pub(super) use over_ssh::{after_removal, command, go_on, of_networks, open_lines, renew};

#[cfg(feature = "install")]
mod over_ssh {
    use std::io::Write;

    use azdrive_cli::tools::exit::{self, Failure};
    use azul_crypto::rng::OsRng;
    use azworkspace_core::ssh::SshTransport;

    use crate::{
        acme::{AccountName, Holder},
        acme_change::{self, Had, Left, Ways, Whose},
        args::Parsed,
        cli::{acme_connect, home_of, network_holder, say, CliSsh, Env},
        home::Home,
        networks, outcome,
        relay::remote,
    };

    /// The network or the proxy that an account is of. Its name has the id of a network, or the name of the proxy.
    fn whose(home: &Home, account: &AccountName) -> Whose {
        for network in home.network_names() {
            let Ok(holder) = network_holder(home, &network) else { continue };
            if account.as_str().starts_with(&format!("account-{}-", holder.scope)) {
                return Whose { servers: networks::all_servers(home, &network).unwrap_or_default(), name: format!("the network {network}") };
            }
        }
        // The longest name that fits: `web` and `web-1` may both be names.
        let proxy = home.names().into_iter().filter(|name| account.as_str().starts_with(&format!("account-{name}-"))).max_by_key(String::len);
        proxy.map_or_else(|| Whose { name: format!("a network or a server that is not here any more ({})", account.as_str()), servers: Vec::new() }, |name| Whose { name: format!("the server {name}"), servers: vec![name] })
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

    /// Tries what an earlier change left open. Its trouble is a line, and never the end of the command that it goes with.
    pub(in crate::cli) fn go_on(env: &Env, ssh: &dyn SshTransport, home: &Home, out: &mut dyn Write, err: &mut dyn Write) -> Left {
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

    /// The accounts of these networks, read before a server goes out of them: with its last server a list may go.
    pub(in crate::cli) fn of_networks(home: &Home, networks: &[String], err: &mut dyn Write) -> Vec<(Holder, Option<String>)> {
        let mut holders = Vec::new();
        for network in networks {
            match network_holder(home, network) {
                Ok(holder) => holders.push((holder, Some(network.clone()))),
                Err(failure) => {
                    // drop: as in `go_on`
                    let _ = writeln!(err, "azproxy: whether the network {network} has an ACME account is not known: {}", failure.message);
                }
            }
        }
        holders
    }

    /// What came of the accounts after a removal.
    pub(in crate::cli) struct After {
        pub left: Left,
        /// Whether the server that was taken out knew one.
        pub had_account: bool,
    }

    /// The servers of an account know its key. `knew` are the accounts of a server that was taken out, each with its network. The removal holds whatever comes of this:
    /// what does not work is said, written down and tried again.
    pub(in crate::cli) fn after_removal(env: &Env, ssh: &dyn SshTransport, home: &Home, knew: &[(Holder, Option<String>)], out: &mut dyn Write, err: &mut dyn Write) -> After {
        let (mut open, mut had_account) = (Left::Nothing, false);
        for (holder, network) in knew {
            let staying = network.as_ref().map_or_else(|| Ok(Vec::new()), |network| networks::all_servers(home, network));
            let begun = staying.and_then(|staying| Ok((acme_change::begin(home, &holder.scope, &staying, &mut OsRng)?, staying)));
            match begun {
                Ok((accounts, staying)) if accounts.is_empty() => {
                    if let Some(line) = made_elsewhere(ssh, home, holder, &staying) {
                        // drop: as in `go_on`
                        let _ = writeln!(err, "azproxy: {line}");
                    }
                }
                Ok(_) => had_account = true,
                Err(failure) => {
                    open = Left::Something;
                    // drop: as in `go_on`
                    let _ = writeln!(err, "azproxy: {} keeps its ACME account, whose key the server that was taken out still knows: {}. Next: azproxy acme new-account", holder.name, failure.message);
                }
            }
        }
        let left = match go_on(env, ssh, home, out, err) {
            Left::Nothing => open,
            Left::Something => Left::Something,
        };
        After { left, had_account }
    }

    /// The servers have an account of the network that this computer has no key of: another computer of the owner made it. This one can neither end it nor replace it.
    fn made_elsewhere(ssh: &dyn SshTransport, home: &Home, holder: &Holder, staying: &[String]) -> Option<String> {
        let mut unknown = Vec::new();
        for server in staying.iter().filter(|server| home.record(server).is_ok()) {
            let answer = remote::ask(ssh, home, server, &["acme", "accounts", "--json"], None);
            match answer.ok().and_then(|answer| Some(answer["accounts"].as_array()?.iter().filter_map(|name| name.as_str().map(str::to_string)).collect::<Vec<String>>())) {
                Some(accounts) if accounts.iter().any(|name| name.starts_with(&format!("account-{}-", holder.scope))) => {
                    return Some(format!("the network {} has an ACME account that another computer of the owner made, and the server that was taken out still knows its key. On that computer: azproxy acme new-account --network {}", holder.name, holder.name));
                }
                // One server that says no is enough: they all have the same accounts.
                Some(_) => return None,
                None => unknown.push(server.as_str()),
            }
        }
        (!unknown.is_empty()).then(|| format!("{} did not say whether the network {} has an ACME account. If it has one, the server that was taken out still knows its key: azproxy acme new-account", unknown.join(", "), holder.name))
    }

    /// The scope of a command: the account's holder and the servers that get the new key.
    fn holder_of(home: &Home, parsed: &Parsed) -> Result<(Holder, Vec<String>), Failure> {
        match (parsed.value("network"), parsed.value("proxy")) {
            (Some(network), None) => Ok((network_holder(home, network)?, networks::all_servers(home, network)?)),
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
            if acme_change::open(&home)?.is_empty() {
                say(out, "No change of an ACME account is open\n")?;
                return Ok(exit::OK);
            }
            return finish(env, &ssh, &home, out, err).map(status);
        }
        let (holder, servers) = holder_of(&home, parsed)?;
        if acme_change::begin(&home, &holder.scope, &servers, &mut OsRng)?.is_empty() {
            return Err(Failure::new(exit::REFUSED, "no-account", format!("this computer has no ACME account of {}. The first certificate makes one: azproxy cert HOST --acme", holder.name)));
        }
        finish(env, &ssh, &home, out, err).map(status)
    }

    /// `cert HOST --acme --new-account`: a new account on every server before the certificate is ordered with it. Without an account yet, the order makes the first.
    pub(in crate::cli) fn renew(env: &Env, ssh: &dyn SshTransport, home: &Home, holder: &Holder, servers: &[String], out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
        if !acme_change::begin(home, &holder.scope, servers, &mut OsRng)?.is_empty() {
            // drop: what is open is said and written down, and the order goes on with the new account
            let _ = finish(env, ssh, home, out, err)?;
        }
        Ok(())
    }

    /// What is open, a line each, for `azproxy status` and `azproxy network`.
    pub(in crate::cli) fn open_lines(home: &Home) -> Vec<String> {
        match acme_change::open(home) {
            Ok(rests) => rests.iter().map(|rest| rest.line(&whose(home, &rest.account).name)).collect(),
            Err(failure) => vec![format!("ACME accounts: what is open cannot be read: {}", failure.message)],
        }
    }
}

#[cfg(all(test, feature = "install"))]
#[path = "account_test.rs"]
mod tests;
