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
        acme_change::{self, Changed, Gone, Had, Leaving, Left, OldAccount, Shown, Ways, Whose},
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
            return Err(Failure::new(exit::REFUSED, "no-login", "this computer has no login for it: another computer of yours put it into the network. On that one: azproxy cert HOST --acme --new-account".to_string()));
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

    /// The list of the network that a note is about. `None` when another network has the name now.
    fn list_of(home: &Home, leaving: &Leaving) -> Result<Option<serverlist::ServerList>, Failure> {
        let Some(network) = &leaving.network else { return Ok(None) };
        match serverlist::saved(home, network)? {
            Saved::Damaged(why) => Err(Failure::config("list-damaged", why)),
            Saved::List(list) if list.id() == leaving.scope => Ok(Some(list)),
            Saved::List(_) | Saved::Nothing => Ok(None),
        }
    }

    fn removal(home: &Home, leaving: &Leaving) -> Result<Removal, Failure> {
        if leaving.servers.is_empty() {
            return Ok(Removal::NotYet);
        }
        let Some(network) = &leaving.network else {
            let is_here = leaving.servers.iter().any(|server| home.record(&server.name).is_ok());
            return Ok(if is_here { Removal::NotYet } else { Removal::Done { gone: leaving.servers.clone(), staying: Vec::new() } });
        };
        // Its servers may go on with the account, so nothing is ended from here.
        let is_gone = || Failure::config("network-gone", format!("the network {network} that it was in is not on this computer any more. On the computer that has it: azproxy acme new-account --network {network}"));
        if !home.network_names().contains(network) {
            return Err(is_gone());
        }
        let list = list_of(home, leaving)?.ok_or_else(is_gone)?;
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
                Removal::NotYet => Ok(Vec::new()),
                Removal::Done { gone, staying } => {
                    let changed = acme_change::begin(home, &leaving.scope, &gone, &staying, &mut OsRng)?;
                    if changed.is_empty() && (leaving.network.is_none() || staying.is_empty()) {
                        // There is no key: none was ever made, or it went with the last server.
                        acme_change::settled(home, &leaving.scope, &gone)?;
                    }
                    Ok(changed)
                }
            });
            match begun {
                Ok(changed) => {
                    had_account = had_account || !changed.is_empty();
                    say_lost(&changed, &name, err);
                }
                Err(failure) => {
                    open = Left::Something;
                    // drop: as above
                    let _ = writeln!(err, "azproxy: {name} keeps its ACME account, whose key {} still knows: {}. It is written down. To try it again: azproxy acme go-on", names_of(&leaving.servers), failure.message);
                }
            }
            // Nothing can be done about these on this computer, so the command is as good as done.
            match elsewhere(ssh, home, leaving) {
                Ok(rest) => {
                    had_account = had_account || !rest.is_empty();
                    for line in &rest {
                        // drop: as above
                        let _ = writeln!(err, "azproxy: {line}");
                    }
                }
                Err(failure) => {
                    // drop: as above
                    let _ = writeln!(err, "azproxy: whether another computer of yours changed the ACME account of {name} is not known: {}", failure.message);
                }
            }
        }
        let left = match finish_open(env, ssh, home, out, err) {
            Left::Nothing => open,
            Left::Something => Left::Something,
        };
        After { left, had_account }
    }

    /// The servers of a note that know an account of another computer, and are out by the list of this one.
    fn out_elsewhere(home: &Home, leaving: &Leaving) -> Result<Vec<(Gone, Shown)>, Failure> {
        if leaving.elsewhere.is_empty() {
            return Ok(Vec::new());
        }
        let list = list_of(home, leaving)?;
        // Without the list nobody can be in it.
        let is_out = |server: &Gone| list.as_ref().is_none_or(|list| serverlist::is_out(home, list, server));
        Ok(leaving.elsewhere.iter().filter(|(server, _)| is_out(server)).cloned().collect())
    }

    /// What is open about an account of another computer of the owner, in sentences. This one can neither end the account nor replace it. A leaving is settled only when
    /// every server that stays shows a key, and none of the keys that were there when the server went. A server that is silent or has no key shows nothing, and with
    /// no server left nobody does. When a server was silent at the removal, the first time that all of them show a key says which ones count ([`Shown::compared`]).
    fn elsewhere(ssh: &dyn SshTransport, home: &Home, leaving: &Leaving) -> Result<Vec<String>, Failure> {
        let out = out_elsewhere(home, leaving)?;
        let (Some(network), false) = (&leaving.network, out.is_empty()) else { return Ok(Vec::new()) };
        let is_known = |shown: &Shown| match shown {
            Shown::Keys(_) | Shown::Partly(_) | Shown::Since(_) => true,
            Shown::NotKnown => false,
        };
        let now = if out.iter().any(|(_, shown)| is_known(shown)) { keys_of_all(ssh, home, &keepers(home, network)?, &leaving.scope) } else { None };
        let (mut over, mut open, mut learnt) = (Vec::new(), Vec::new(), Vec::new());
        for (server, before) in out {
            match now.as_ref().map_or_else(|| Some(before.clone()), |now| before.compared(now)) {
                None => over.push(server),
                Some(known) => {
                    if known != before {
                        learnt.push((server.clone(), known.clone()));
                    }
                    open.push((server, known));
                }
            }
        }
        if !learnt.is_empty() {
            acme_change::known_since(home, &leaving.scope, &learnt)?;
        }
        if !over.is_empty() {
            acme_change::settled_elsewhere(home, &leaving.scope, &over)?;
        }
        Ok(open.iter().map(|(server, shown)| line_elsewhere(network, server, shown)).collect())
    }

    /// The keys that `servers` have for the network `scope`. `None` unless there is a server and each one shows a key.
    fn keys_of_all(ssh: &dyn SshTransport, home: &Home, servers: &[String], scope: &str) -> Option<Vec<String>> {
        let mut keys = Vec::new();
        for server in servers {
            keys.extend(crate::acme_owner::keys_on(ssh, home, server, scope).filter(|keys| !keys.is_empty())?);
        }
        (!keys.is_empty()).then_some(keys)
    }

    fn line_elsewhere(network: &str, server: &Gone, shown: &Shown) -> String {
        let name = &server.name;
        match shown {
            Shown::Keys(_) => format!("the network {network} has an ACME account that another computer of yours made, and {name} still knows its key. On that computer: azproxy acme new-account --network {network}"),
            Shown::Partly(_) | Shown::Since(_) => format!("the network {network} has an ACME account that another computer of yours made, and {name} may still know its key: not every server answered when {name} went out. On that computer: azproxy acme new-account --network {network}. When you did that after {name} went out: azproxy acme done --network {network}"),
            Shown::NotKnown => format!("whether the network {network} has an ACME account of another computer of yours is not known: not every server answered when {name} went out. If there is one, {name} still knows its key. On that computer: azproxy acme new-account --network {network}. When it is done, or when there is none: azproxy acme done --network {network}"),
        }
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

    /// `acme done --network NAME`: the word of the owner that the account of the other computer is changed, or that there is none. Used when a server did not answer
    /// while another one was taken out, because nothing else can settle that.
    fn done_elsewhere(home: &Home, parsed: &Parsed, out: &mut dyn Write) -> Result<i32, Failure> {
        let network = parsed.value("network").ok_or_else(|| Failure::usage("acme done: say which network: --network NAME"))?;
        let scope = network_holder(home, network)?.scope;
        let gone: Vec<Gone> = acme_change::leaving_of(home, &scope)?.map(|leaving| leaving.elsewhere.into_iter().map(|(server, _)| server).collect()).unwrap_or_default();
        if gone.is_empty() {
            say(out, &format!("Nothing is open about an ACME account of {network} that another computer made\n"))?;
            return Ok(exit::OK);
        }
        acme_change::settled_elsewhere(home, &scope, &gone)?;
        say(out, &format!("Taken from the notes of this computer, because you said that it is done: {} and the ACME account of {network}\n", names_of(&gone)))?;
        Ok(exit::OK)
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
        if word == "done" {
            return done_elsewhere(&home, parsed, out);
        }
        // Another computer of the owner may have taken a server out: with the newest list one change is enough.
        if let Some(network) = parsed.value("network").filter(|network| !parsed.has("proxy") && home.network_names().iter().any(|name| name == network)) {
            let _turn = serverlist::catch_up(&ssh, &home, network, About::Network, out, err)?.turn;
        }
        let (holder, servers) = holder_of(&home, parsed)?;
        let changed = change_now(&home, &holder, &servers)?;
        say_lost(&changed, &holder.name, err);
        if changed.is_empty() {
            return Err(Failure::new(exit::REFUSED, "no-account", format!("this computer has no ACME account of {}. The first certificate makes one: azproxy cert HOST --acme. When another computer of yours made it and is gone: azproxy cert HOST --acme --new-account", holder.name)));
        }
        finish(env, &ssh, &home, out, err).map(status)
    }

    /// `cert HOST --acme --new-account`: a new account on every server before the certificate is ordered with it. Whether there was one: without a key here, the order makes
    /// it.
    pub(in crate::cli) fn renew(env: &Env, ssh: &dyn SshTransport, home: &Home, scope: &crate::acme_owner::Scope<'_>, out: &mut dyn Write, err: &mut dyn Write) -> Result<bool, Failure> {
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
        Ok(!changed.is_empty())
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

    /// What is open about an account of another computer, by the notes alone: no server is asked.
    fn lines_elsewhere(home: &Home, leaving: &Leaving) -> Vec<String> {
        let network = leaving.network.as_deref().unwrap_or_default();
        match out_elsewhere(home, leaving) {
            Ok(out) => out.iter().map(|(server, shown)| line_elsewhere(network, server, shown)).collect(),
            Err(failure) => vec![format!("ACME account of the network {network}: whether another computer of yours changed it is not known: {}", failure.message)],
        }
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
                    Ok(Removal::NotYet) if leaving.servers.is_empty() => None,
                    // A server that the list still names is in the network, and may know the key.
                    Ok(Removal::NotYet) => leaving.network.is_none().then(|| format!("ACME account of {name}: it is changed when {} is out, and that removal did not end", names_of(&leaving.servers))),
                    Ok(Removal::Done { gone, .. }) => Some(format!("ACME account of {name}: {} was taken out and may still know its key", names_of(&gone))),
                    Err(failure) => Some(format!("ACME account of {name}: {} may still know its key: {}", names_of(&leaving.servers), failure.message)),
                }
            };
            let mut lines = Vec::new();
            for note in notes.iter().filter(|(scope, _)| only.is_none_or(|only| only == scope)) {
                lines.extend(line(note));
                if let (_, Ok(leaving)) = note {
                    lines.extend(lines_elsewhere(home, leaving));
                }
            }
            lines
        }));
        lines
    }
}

#[cfg(all(test, feature = "install"))]
#[path = "account_test.rs"]
mod tests;
