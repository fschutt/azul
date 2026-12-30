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
        _ => accounts_of(&store),
    });
    let done = answer.and_then(|value| say(out, &crate::json::pretty(&value)).map(|()| exit::OK));
    crate::relay::command::said(parsed, out, done)
}

/// The accounts of a server with the thumbprint of each key, for the computer of the owner. A key that cannot be read has an empty one.
pub(crate) fn accounts_of(store: &Store) -> Result<serde_json::Value, Failure> {
    let one = |account: &AccountName| json!({ "name": account.as_str(), "thumbprint": acme_site::thumbprint_of(store, account).unwrap_or_default() });
    Ok(json!({ "ok": true, "accounts": acme_site::accounts(store)?.iter().map(one).collect::<Vec<_>>() }))
}

#[cfg(feature = "install")]
pub(super) use over_ssh::{after_removal, command, go_on, open_lines, open_of, renew};

#[cfg(feature = "install")]
mod over_ssh {
    use std::io::Write;

    use azdrive_cli::tools::exit::{self, Failure};
    use azul_crypto::rng::OsRng;
    use azworkspace_core::ssh::SshTransport;

    use crate::{
        acme::{AccountName, Holder},
        acme_change::{self, Changed, Gone, Had, Leaving, Left, OldAccount, Ways, Whose},
        args::Parsed,
        cli::{acme_connect, home_of, network_holder, say, CliSsh, Env},
        home::Home,
        networks, outcome,
        relay::remote,
        serverlist::{self, About, Saved},
    };

    /// The network on this computer that an account is of.
    enum NetworkOf {
        Known(String),
        /// None of them.
        Unknown,
        /// The list of one of them cannot be read, and why.
        Unread(String),
    }

    fn network_of(home: &Home, account: &AccountName) -> NetworkOf {
        let Some(id) = account.network() else { return NetworkOf::Unknown };
        let mut found = NetworkOf::Unknown;
        for network in home.network_names() {
            match serverlist::saved(home, &network) {
                Ok(Saved::List(list)) if list.id() == id => return NetworkOf::Known(network),
                // A network without a list never asked for a certificate.
                Ok(Saved::List(_) | Saved::Nothing) => {}
                Ok(Saved::Damaged(why)) | Err(Failure { message: why, .. }) => found = NetworkOf::Unread(why),
            }
        }
        found
    }

    /// The network or the proxy that an account is of. Its name has the id of a network, or the name of the proxy.
    fn whose(home: &Home, account: &AccountName) -> Whose {
        let unread = match network_of(home, account) {
            NetworkOf::Known(network) => return Whose { servers: keepers(home, &network).map_err(|failure| failure.message), name: format!("the network {network}") },
            NetworkOf::Unknown => None,
            NetworkOf::Unread(why) => Some(why),
        };
        // The longest name that fits: `web` and `web-1` may both be names.
        let proxy = home.names().into_iter().filter(|name| account.as_str().starts_with(&format!("account-{name}-"))).max_by_key(String::len);
        match (proxy, unread) {
            (Some(name), _) => Whose { name: format!("the server {name}"), servers: Ok(vec![name]) },
            (None, Some(why)) => Whose { name: format!("a network whose server list cannot be read, or that is not here any more ({})", account.as_str()), servers: Err(why) },
            (None, None) => Whose { name: format!("a network or a server that is not here any more ({})", account.as_str()), servers: Ok(Vec::new()) },
        }
    }

    /// The servers that are to have the account of `network`: the ones that are in it, without one that a person took out while nobody could take a list without it.
    fn keepers(home: &Home, network: &str) -> Result<Vec<String>, Failure> {
        let mut servers = networks::all_servers(home, network)?;
        servers.retain(|name| !serverlist::is_leaving(home, network, name));
        Ok(servers)
    }

    /// Whose account the scope `scope` is: in a sentence, and the words of `azproxy acme new-account` for it.
    fn scope_name(home: &Home, scope: &str) -> (String, String) {
        let is_it = |network: &String| network_holder(home, network).is_ok_and(|holder| holder.scope == scope);
        match home.network_names().into_iter().find(is_it) {
            Some(network) => (format!("the network {network}"), format!("--network {network}")),
            None => (format!("the server or the network {scope}"), format!("--proxy {scope}")),
        }
    }

    /// Hands an account key to a server. For the account of a network the server holds the newest list first ([`serverlist::bring_newest`]).
    fn give(ssh: &dyn SshTransport, home: &Home, server: &str, account: &AccountName, pem: &str) -> Result<Had, Failure> {
        if home.record(server).is_err() {
            return Err(Failure::new(exit::REFUSED, "no-login", "this computer has no login for it: another computer of the owner put it into the network. On that one: azproxy acme new-account".to_string()));
        }
        match network_of(home, account) {
            NetworkOf::Known(network) => serverlist::bring_newest(ssh, home, &network, server)?,
            NetworkOf::Unread(why) => return Err(Failure::config("list-damaged", why)),
            NetworkOf::Unknown if account.network().is_some() => return Err(Failure::config("network-gone", "this computer does not know the network of this account".to_string())),
            NetworkOf::Unknown => {}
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

    /// Where the removal behind a note is.
    enum Removal {
        /// Every server that it names is still there: the removal did not get that far, or it was taken back.
        NotYet,
        /// `gone` are out and know the account, whatever became of the others of the note. `staying` are to get the new key.
        Done { gone: Vec<Gone>, staying: Vec<String> },
    }

    fn removal(home: &Home, leaving: &Leaving) -> Result<Removal, Failure> {
        let Some(network) = &leaving.network else {
            let is_here = leaving.servers.iter().any(|server| home.record(&server.name).is_ok());
            return Ok(if is_here { Removal::NotYet } else { Removal::Done { gone: leaving.servers.clone(), staying: Vec::new() } });
        };
        // Its servers may go on with the account, so nothing is ended from here.
        let is_gone = || Failure::config("network-gone", format!("the network {network} that it was in is not on this computer any more. On the computer that has it: azproxy acme new-account --network {network}"));
        if !home.network_names().contains(network) {
            return Err(is_gone());
        }
        let list = match serverlist::saved(home, network)? {
            Saved::Damaged(why) => return Err(Failure::config("list-damaged", why)),
            Saved::List(list) if list.id() == leaving.scope => list,
            // Another network has the name now.
            Saved::List(_) | Saved::Nothing => return Err(is_gone()),
        };
        let gone: Vec<Gone> = leaving.servers.iter().filter(|server| serverlist::is_out(home, &list, server)).cloned().collect();
        if gone.is_empty() {
            return Ok(Removal::NotYet);
        }
        Ok(Removal::Done { gone, staying: keepers(home, network)? })
    }

    fn names_of(servers: &[Gone]) -> String {
        servers.iter().map(|server| server.name.as_str()).collect::<Vec<_>>().join(", ")
    }

    /// Changes the accounts of `holder` now, whether somebody is noted as out or not. `servers` get the new key.
    fn change_now(home: &Home, holder: &Holder, servers: &[String]) -> Result<Vec<Changed>, Failure> {
        let gone = match acme_change::leaving_of(home, &holder.scope) {
            Ok(Some(leaving)) => match removal(home, &leaving)? {
                Removal::Done { gone, .. } => gone,
                Removal::NotYet => Vec::new(),
            },
            // drop: whoever the note named knows the old account, and that one ends now
            Ok(None) | Err(_) => Vec::new(),
        };
        acme_change::begin(home, &holder.scope, &gone, servers, &mut OsRng)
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

    /// The servers of a network know the key of its account, so it is changed as soon as one of them is out ([`acme_change::went_out`]). The removal holds whatever comes of
    /// this: what does not work is said, written down and tried again.
    pub(in crate::cli) fn after_removal(env: &Env, ssh: &dyn SshTransport, home: &Home, out: &mut dyn Write, err: &mut dyn Write) -> After {
        let (mut open, mut had_account) = (Left::Nothing, false);
        let notes = acme_change::leaving(home).unwrap_or_else(|failure| {
            open = Left::Something;
            // drop: a reader that went away ends no command that is under way
            let _ = writeln!(err, "azproxy: whether a removal has to change an ACME account is not known: {}", failure.message);
            Vec::new()
        });
        for (scope, leaving) in &notes {
            let leaving = match leaving {
                Ok(leaving) => leaving,
                Err(failure) => {
                    open = Left::Something;
                    let (name, words) = scope_name(home, scope);
                    // drop: as above
                    let _ = writeln!(err, "azproxy: a server went out of {name} and knows its ACME account, and which one is not known: {}. Next: azproxy acme new-account {words}", failure.message);
                    continue;
                }
            };
            let name = holder_name(leaving);
            let begun = removal(home, leaving).and_then(|removal| match removal {
                // The removal said what to do, and `azproxy status` names it.
                Removal::NotYet => Ok(None),
                Removal::Done { gone, staying } => {
                    let changed = acme_change::begin(home, &leaving.scope, &gone, &staying, &mut OsRng)?;
                    let elsewhere = if changed.is_empty() { look_elsewhere(ssh, home, leaving, &gone, &staying)? } else { Elsewhere::Nowhere };
                    Ok(Some((changed, elsewhere)))
                }
            });
            match begun {
                Ok(None) => {}
                Ok(Some((_, Elsewhere::Open(line)))) => {
                    (open, had_account) = (Left::Something, true);
                    // drop: as above
                    let _ = writeln!(err, "azproxy: {line}");
                }
                Ok(Some((changed, Elsewhere::Nowhere))) => {
                    had_account = had_account || !changed.is_empty();
                    say_lost(&changed, &name, err);
                }
                Err(failure) => {
                    open = Left::Something;
                    // drop: as above
                    let _ = writeln!(err, "azproxy: {name} keeps its ACME account, whose key {} still knows: {}. It is written down. To try it again: azproxy acme go-on", names_of(&leaving.servers), failure.message);
                }
            }
        }
        let left = match finish_open(env, ssh, home, out, err) {
            Left::Nothing => open,
            Left::Something => Left::Something,
        };
        After { left, had_account }
    }

    /// Whether another computer of the owner still has to change the account that `gone` know.
    enum Elsewhere {
        /// There is no account of the network, or it is changed already.
        Nowhere,
        /// What is open, in a sentence.
        Open(String),
    }

    fn made_elsewhere(network: &str, gone: &[Gone]) -> String {
        format!("the network {network} has an ACME account that another computer of yours made, and {} still knows its key. On that computer: azproxy acme new-account --network {network}", names_of(gone))
    }

    fn not_said(network: &str, gone: &[Gone]) -> String {
        format!("whether the network {network} has an ACME account is not known yet. If it has one, {} still knows its key", names_of(gone))
    }

    /// The thumbprints of the accounts of `scope` that `server` has a key of. `None` when it did not say it.
    fn thumbprints(ssh: &dyn SshTransport, home: &Home, server: &str, scope: &str) -> Option<Vec<String>> {
        let answer = remote::ask(ssh, home, server, &["acme", "accounts", "--json"], None).ok()?;
        let is_of = |one: &serde_json::Value| one["name"].as_str().and_then(|name| AccountName::parse(name).ok()).is_some_and(|account| account.network() == Some(scope));
        Some(answer["accounts"].as_array()?.iter().filter(|one| is_of(one)).filter_map(|one| one["thumbprint"].as_str().map(str::to_string)).collect())
    }

    /// For a network whose account this computer has no key of. It can neither end the account nor replace it, so it asks the servers which key they have: the note
    /// stays until none of them has one of the keys that `gone` know.
    fn look_elsewhere(ssh: &dyn SshTransport, home: &Home, leaving: &Leaving, gone: &[Gone], staying: &[String]) -> Result<Elsewhere, Failure> {
        let done = || acme_change::settled(home, &leaving.scope, gone).map(|()| Elsewhere::Nowhere);
        let Some(network) = &leaving.network else { return done() };
        if staying.is_empty() {
            return done();
        }
        let (mut said, mut silent): (Vec<String>, bool) = (Vec::new(), false);
        let mut has_none = false;
        for server in staying.iter().filter(|server| home.record(server).is_ok()) {
            match thumbprints(ssh, home, server, &leaving.scope) {
                Some(keys) => {
                    has_none = has_none || keys.is_empty();
                    said.extend(keys.into_iter().filter(|key| acme_change::is_thumbprint(key)));
                }
                None => silent = true,
            }
        }
        said.sort_unstable();
        said.dedup();
        if leaving.keys.is_empty() {
            if !said.is_empty() {
                acme_change::note_keys(home, leaving, said)?;
                return Ok(Elsewhere::Open(made_elsewhere(network, gone)));
            }
            // One server that has none is enough: they all have the same accounts.
            return if has_none { done() } else { Ok(Elsewhere::Open(not_said(network, gone))) };
        }
        if silent || said.iter().any(|key| leaving.keys.contains(key)) {
            return Ok(Elsewhere::Open(made_elsewhere(network, gone)));
        }
        done()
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

    /// Takes over the newest list of each network whose account this computer has: another computer of the owner may have taken a server out.
    fn read_lists(ssh: &dyn SshTransport, home: &Home, out: &mut dyn Write, err: &mut dyn Write) -> Result<Left, Failure> {
        let mut left = Left::Nothing;
        for network in home.network_names() {
            // drop: a network without a list that can be read has no account that could be named
            let Ok(holder) = network_holder(home, &network) else { continue };
            if acme_change::accounts_of(home, &holder.scope)?.is_empty() {
                continue;
            }
            if let Err(failure) = serverlist::catch_up(ssh, home, &network, About::Network, out, err) {
                left = Left::Something;
                // drop: a reader that went away ends no command that is under way
                let _ = writeln!(err, "azproxy: whether a server went out of the network {network} is not known: {}", failure.message);
            }
        }
        Ok(left)
    }

    pub(in crate::cli) fn command(parsed: &Parsed, env: &Env, word: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        let (home, ssh) = (home_of(env)?, CliSsh::of(env));
        if word == "go-on" {
            let read = read_lists(&ssh, &home, out, err)?;
            if read == Left::Nothing && acme_change::open(&home)?.is_empty() && acme_change::leaving(&home)?.is_empty() {
                say(out, "No change of an ACME account is open\n")?;
                return Ok(exit::OK);
            }
            return Ok(status(match go_on(env, &ssh, &home, out, err) {
                Left::Nothing => read,
                Left::Something => Left::Something,
            }));
        }
        // Another computer of the owner may have taken a server out: with the newest list one change is enough.
        if let Some(network) = parsed.value("network").filter(|network| !parsed.has("proxy") && home.network_names().iter().any(|name| name == network)) {
            let _turn = serverlist::catch_up(&ssh, &home, network, About::Network, out, err)?.turn;
        }
        let (holder, servers) = holder_of(&home, parsed)?;
        let changed = change_now(&home, &holder, &servers)?;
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
        let changed = change_now(home, &holder, &servers)?;
        say_lost(&changed, &holder.name, err);
        if !changed.is_empty() {
            // drop: what is open is said and written down, and the order goes on with the new account
            let _ = finish(env, ssh, home, out, err)?;
        }
        Ok(())
    }

    /// What is open, a line each, for `azproxy status` and `azproxy network`.
    pub(in crate::cli) fn open_lines(home: &Home) -> Vec<String> {
        lines_of(home, None)
    }

    /// What is open about the account of `network`, a line each.
    pub(in crate::cli) fn open_of(home: &Home, network: &str) -> Result<Vec<String>, Failure> {
        Ok(match serverlist::saved(home, network)? {
            Saved::List(list) => lines_of(home, Some(&Holder::network(network, &list.origin).scope)),
            // Without a list no certificate was ordered.
            Saved::Nothing => Vec::new(),
            Saved::Damaged(why) => return Err(Failure::config("list-damaged", why)),
        })
    }

    /// `only`: the id of the network whose lines are wanted.
    fn lines_of(home: &Home, only: Option<&str>) -> Vec<String> {
        let unread = |failure: Failure| vec![format!("ACME accounts: what is open cannot be read: {}", failure.message)];
        let is_wanted = |account: &AccountName| only.is_none_or(|scope| account.as_str().starts_with(&format!("account-{scope}-")));
        let mut lines = acme_change::open(home).map_or_else(unread, |rests| rests.iter().filter(|rest| is_wanted(&rest.account)).map(|rest| rest.line(&whose(home, &rest.account).name)).collect());
        lines.extend(acme_change::leaving(home).map_or_else(unread, |notes| {
            let line = |(scope, leaving): &(String, Result<Leaving, Failure>)| -> Option<String> {
                let leaving = match leaving {
                    Ok(leaving) => leaving,
                    Err(failure) => {
                        let (name, words) = scope_name(home, scope);
                        return Some(format!("ACME account of {name}: a server that went out knows its key, and which one is not known: {}. Next: azproxy acme new-account {words}", failure.message));
                    }
                };
                let name = holder_name(leaving);
                match removal(home, leaving) {
                    // A server that the list still names is in the network, and may know the key.
                    Ok(Removal::NotYet) => leaving.network.is_none().then(|| format!("ACME account of {name}: it is changed when {} is out, and that removal did not end", names_of(&leaving.servers))),
                    Ok(Removal::Done { gone, .. }) => Some(match &leaving.network {
                        Some(network) if !leaving.keys.is_empty() => made_elsewhere(network, &gone),
                        Some(network) if acme_change::accounts_of(home, scope).is_ok_and(|accounts| accounts.is_empty()) => not_said(network, &gone),
                        Some(_) | None => format!("ACME account of {name}: {} was taken out and may still know its key", names_of(&gone)),
                    }),
                    Err(failure) => Some(format!("ACME account of {name}: {} may still know its key: {}", names_of(&leaving.servers), failure.message)),
                }
            };
            notes.iter().filter(|(scope, _)| only.is_none_or(|only| only == scope)).filter_map(line).collect()
        }));
        lines
    }
}

#[cfg(all(test, feature = "install"))]
#[path = "account_test.rs"]
mod tests;
