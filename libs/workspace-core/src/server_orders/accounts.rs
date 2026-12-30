//! Whose keys sign in at a server over SSH, and taking them away from a person, with the orders of [`azlin_root::accounts`].
//!
//! ```text
//! look:        Look
//! take:        Look, End for each account that ends as a whole, TakeKeys for the keys, Look
//! bring back:  BringBack
//! new key:     LetIn with the old key, OwnConnection with the new one, TakeKeys for the old one with the new one
//! no shell:    KeyOpens, then the yes over a new connection
//! ```
//!
//! An account ends before its keys go, because a program of it can write a key back. When it cannot be ended the other accounts and the keys go all the
//! same, and the step stays open.
//!
//! The key that this computer signs in with is never taken away: without it the server would be out of reach.

use std::{collections::BTreeSet, time::Duration};

use azlin_orders::Ended;
pub use azlin_root::accounts::Opens;
use azlin_root::{
    accounts::{self, Accounts, By, Connection, Done, Key, KeyLine, KeyPrint, Login, No, Order, OtherWay, Runs, StillWhy, TookKeys, Whose},
    app::{only_orders, OnlyOrders},
    Seen as Read, SignIn,
};

use super::{Known, OwnedServer, Rng, Sent};
use crate::{
    access::{
        model::{outside_name, outside_names, Account, AccountUse, Aside, Ends, Entry, Names, Passwords, Ref, RefKind, Seen, Sessions, Stops},
        seam::{Off, Taken},
    },
    ssh_keys::{fingerprint, fingerprint_of_line},
    ssh_upgrade::key_words,
    words::{Outcome, Words},
};

type SentAccounts = Sent<azlin_root::Done, azlin_root::No, Words>;

/// The name of the key that this computer signs in with. `line` is its public line.
fn own_key(line: &str) -> Result<KeyPrint, Off> {
    let print = fingerprint_of_line(line).map_err(Off::refused)?;
    KeyPrint::try_from(print).map_err(|_| Off::refused(Words::new("azworkspace-ssh-key-invalid")))
}

fn item_of(login: &Login, key: &Key) -> Ref {
    let (id, about) = match key {
        Key::Is { print, about } => (print.as_str().to_string(), about),
        // named by its hash: a person can see it and is asked about it, and only a person takes it out
        Key::Unreadable { line } => (format!("line-{}", fingerprint(line.as_str().as_bytes())), line),
    };
    Ref::new(RefKind::SshKey, id, format!("{}: {}", login.as_str(), about.as_str()))
}

fn name_of(run: &Runs) -> &str {
    match run {
        Runs::Unit(name) | Runs::OwnUnit(name) | Runs::Job(name) | Runs::JobOfRoot(name) | Runs::Program(name) | Runs::Website(name) => name.as_str(),
        Runs::Lingers => "linger",
        Runs::WebsitesNotRead => "azproxy",
    }
}

fn names_of<'a>(runs: impl IntoIterator<Item = &'a Runs>) -> Vec<String> {
    outside_names(runs.into_iter().map(|run| name_of(run).to_string()).collect())
}

fn stops_of(runs: &Read<BTreeSet<Runs>>) -> Stops {
    let Read::Known(runs) = runs else { return Stops::default() };
    let (mut services, mut jobs, mut root_jobs, mut sites) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for run in runs {
        match run {
            Runs::Unit(_) | Runs::OwnUnit(_) | Runs::Program(_) => services.push(run),
            Runs::Job(_) => jobs.push(run),
            Runs::JobOfRoot(_) => root_jobs.push(run),
            Runs::Website(_) => sites.push(run),
            // the services that start by this mark are in the list by their names, and the websites are looked at below
            Runs::Lingers | Runs::WebsitesNotRead => {}
        }
    }
    Stops {
        services: Names::Of(names_of(services)),
        jobs: Names::Of(names_of(jobs)),
        root_jobs: Names::Of(names_of(root_jobs)),
        sites: if runs.contains(&Runs::WebsitesNotRead) { Names::NotKnown } else { Names::Of(names_of(sites)) },
    }
}

fn account_of(found: &accounts::Account) -> Account {
    let accounts::Account { login, whose, keys, more_keys, unread } = found;
    let (usage, stops) = match whose {
        Whose::Ours => (AccountUse::Ours, Stops::default()),
        Whose::Other { runs } => {
            let has_one_key = keys.len() == 1 && *more_keys == 0 && unread.is_empty();
            let runs_nothing = matches!(runs, Read::Known(runs) if runs.is_empty());
            (if has_one_key && runs_nothing { AccountUse::OnePerson } else { AccountUse::Shared }, stops_of(runs))
        }
    };
    Account { name: login.as_str().to_string(), usage, keys: keys.iter().map(|key| item_of(login, key).id).collect(), stops }
}

/// Whether a key can be on the server that is not in the answer.
fn is_cut(found: &Accounts) -> bool {
    found.accounts.iter().any(|account| account.more_keys > 0 || !account.unread.is_empty())
}

/// The key files that could not be read, for example `deploy: /home/deploy/.ssh/authorized_keys`.
fn unread(found: &Accounts) -> Vec<String> {
    let of = |account: &accounts::Account| account.unread.iter().map(|file| format!("{}: {}", account.login.as_str(), file.as_str())).collect::<Vec<_>>();
    outside_names(found.accounts.iter().flat_map(of).collect())
}

fn passwords(found: &Accounts) -> Passwords {
    match (&found.sign_in, &found.other_ways) {
        (Read::Known(SignIn::Password), _) => Passwords::Taken,
        (Read::Known(SignIn::KeyOnly), Read::Known(_)) => Passwords::KeysOnly,
        // settings for some connections only could not be read, and a password can be allowed there
        (Read::Known(SignIn::KeyOnly), Read::NotKnown) | (Read::NotKnown, _) => Passwords::NotKnown,
    }
}

/// What the access page shows, without the key of this computer.
fn seen_of(found: &Accounts, keep: &KeyPrint) -> Seen {
    let mut entries: Vec<Entry> = Vec::new();
    for account in &found.accounts {
        for item in account.keys.iter().map(|key| item_of(&account.login, key)).filter(|item| item.id != keep.as_str()) {
            // one key for two accounts of the server is one thing with two names
            match entries.iter_mut().find(|entry| entry.item.id == item.id) {
                Some(known) => known.item.opens_too(account.login.as_str()),
                None => entries.push(Entry { item, person: None, made_at: None }),
            }
        }
    }
    let mut outside = unread(found);
    if let Read::Known(ways) = &found.other_ways {
        outside.extend(ways.iter().map(|way| match way {
            OtherWay::Command(command) => format!("AuthorizedKeysCommand {}", command.as_str()),
            OtherWay::Authority(file) => format!("TrustedUserCAKeys {}", file.as_str()),
            OtherWay::Match(line) => line.as_str().to_string(),
        }));
    }
    let sessions = match &found.connections {
        Read::Known(open) => Sessions::Of(open.iter().map(opened_by).collect()),
        Read::NotKnown => Sessions::NotKnown,
    };
    Seen {
        entries,
        cut: is_cut(found),
        passwords: passwords(found),
        outside: outside_names(outside),
        accounts: found.accounts.iter().filter(|account| !account.keys.is_empty()).map(account_of).collect(),
        sessions,
        ..Seen::default()
    }
}

fn opened_by(connection: &Connection) -> String {
    match &connection.by {
        By::Key(print) => print.as_str().to_string(),
        By::NoKey => "by-password".to_string(),
        By::NotKnown => "-".to_string(),
    }
}

/// Whether trying again can help. What a person has to change waits for one.
fn off(no: No, words: Words) -> Off {
    match no {
        No::NotKept | No::WouldTakeOwn | No::Ours | No::TooMany | No::NoKey | No::NotAsRoot | No::OtherOptions => Off::refused(words),
        No::Accounts | No::NoAccount | No::Sshd(_) | No::OwnLogin | No::Runs | No::NotRecorded | No::NothingStopped | No::NotWritten | No::Undo(_) => {
            Off::unreachable(words)
        }
    }
}

/// What came of ending some accounts.
#[derive(Default)]
struct EndedAll {
    /// Nothing of these runs or can start.
    whole: BTreeSet<Login>,
    /// What still does, for example `clara: /etc/cron.d/site`.
    remains: Vec<String>,
    /// The accounts of which nobody can say it.
    not_seen: Vec<String>,
    /// The server did not end these.
    not_ended: Vec<(Login, Off)>,
    asides: Vec<Aside>,
}

impl OwnedServer<'_> {
    fn accounts(&self, known: &mut Known, order: Order, rng: &mut dyn Rng) -> SentAccounts {
        self.with(|sender| sender.own(known, azlin_root::Order::Accounts(order), &[], rng))
    }

    fn of_accounts_no(&self, no: No) -> Off {
        off(no, match no {
            No::NotKept => Words::new("azworkspace-access-shell-keep"),
            No::WouldTakeOwn => Words::new("azworkspace-access-shell-own"),
            No::Ours => Words::new("azworkspace-access-shell-ours"),
            No::Accounts | No::TooMany | No::Sshd(_) | No::OwnLogin => Words::new("azworkspace-access-shell-answer").arg("detail", format!("{no:?}")),
            No::NotAsRoot => self.words("azworkspace-orders-key-not-root"),
            No::OtherOptions => self.words("azworkspace-orders-key-options"),
            No::NoAccount | No::Runs | No::NotRecorded | No::NothingStopped | No::NoKey | No::NotWritten | No::Undo(_) => self.refused(&no),
        })
    }

    fn accounts_done(&self, sent: SentAccounts) -> Result<Done, Off> {
        if let Sent::Ended(Ended::No(azlin_root::No::Accounts(no))) = sent {
            return Err(self.of_accounts_no(no));
        }
        match self.done(sent, |no| self.refused(&no)).map_err(Off::unreachable)? {
            azlin_root::Done::Accounts(done) => Ok(done),
            azlin_root::Done::Around(_)
            | azlin_root::Done::LockedDown { .. }
            | azlin_root::Done::PortOpen { .. }
            | azlin_root::Done::PortClosed
            | azlin_root::Done::UpdatesOn
            | azlin_root::Done::Mail(_)
            | azlin_root::Done::Drive(_)
            | azlin_root::Done::Watch(_) => Err(Off::unreachable(self.no_answer())),
        }
    }

    fn all_accounts(&self, known: &mut Known, rng: &mut dyn Rng) -> Result<Accounts, Off> {
        let sent = self.accounts(known, Order::Look, rng);
        match self.accounts_done(sent)? {
            Done::Accounts(found) => Ok(found),
            Done::OwnConnection(_) | Done::LetIn { .. } | Done::KeyOpens(_) | Done::TookKeys(_) | Done::Ended { .. } | Done::Back { .. } => Err(Off::unreachable(self.no_answer())),
        }
    }

    /// The keys that sign in at this server, without the one of this computer, the accounts they are for with what runs there, and the open sessions.
    /// `keep` is the public line of the key of this computer.
    ///
    /// # Errors
    ///
    /// The server cannot be reached, or does not list its accounts.
    pub fn look_at_accounts(&self, known: &mut Known, keep: &str, rng: &mut dyn Rng) -> Result<Seen, Off> {
        let keep = own_key(keep)?;
        Ok(seen_of(&self.all_accounts(known, rng)?, &keep))
    }

    fn end_accounts(&self, known: &mut Known, logins: &[Login], rng: &mut dyn Rng) -> EndedAll {
        let mut all = EndedAll::default();
        for login in logins.iter().cloned() {
            let name = login.as_str().to_string();
            let sent = self.accounts(known, Order::End { account: login.clone() }, rng);
            if let Sent::Ended(Ended::No(azlin_root::No::Accounts(no))) = sent {
                match no {
                    // nothing runs for an account that is not there
                    No::NoAccount => _ = all.whole.insert(login),
                    No::Runs => all.not_seen.push(name),
                    // it goes on as before
                    No::NotRecorded => all.remains.push(name),
                    No::Accounts
                    | No::TooMany
                    | No::Sshd(_)
                    | No::OwnLogin
                    | No::Ours
                    | No::NotKept
                    | No::WouldTakeOwn
                    | No::NoKey
                    | No::NotWritten
                    | No::NothingStopped
                    | No::NotAsRoot
                    | No::OtherOptions
                    | No::Undo(_) => all.not_ended.push((login, self.of_accounts_no(no))),
                }
                continue;
            }
            let answer = self.accounts_done(sent).and_then(|done| match done {
                Done::Ended { stays, stopped } => Ok((stays, stopped)),
                Done::Accounts(_) | Done::OwnConnection(_) | Done::LetIn { .. } | Done::KeyOpens(_) | Done::TookKeys(_) | Done::Back { .. } => Err(Off::unreachable(self.no_answer())),
            });
            let (stays, stopped) = match answer {
                Ok(answer) => answer,
                Err(off) => {
                    all.not_ended.push((login, off));
                    continue;
                }
            };
            match stopped {
                Read::Known(stopped) if stopped.is_empty() => {}
                Read::Known(stopped) => all.asides.push(Aside { account: name.clone(), programs: Names::Of(names_of(&stopped)) }),
                Read::NotKnown => all.asides.push(Aside { account: name.clone(), programs: Names::NotKnown }),
            }
            match stays {
                Read::Known(stays) if stays.is_empty() => _ = all.whole.insert(login),
                Read::Known(stays) => all.remains.extend(names_of(&stays).iter().map(|run| format!("{name}: {run}"))),
                Read::NotKnown => all.not_seen.push(name),
            }
        }
        all
    }

    fn take_keys(&self, known: &mut Known, keys: BTreeSet<KeyPrint>, keep: KeyPrint, rng: &mut dyn Rng) -> Result<TookKeys, Off> {
        if keys.is_empty() {
            return Ok(TookKeys { still: Vec::new(), open: Read::Known(Vec::new()) });
        }
        let sent = self.accounts(known, Order::TakeKeys { keys, keep }, rng);
        match self.accounts_done(sent)? {
            Done::TookKeys(took) => Ok(took),
            Done::Accounts(_) | Done::OwnConnection(_) | Done::LetIn { .. } | Done::KeyOpens(_) | Done::Ended { .. } | Done::Back { .. } => Err(Off::unreachable(self.no_answer())),
        }
    }

    /// Ends the accounts among `items`, takes the keys among them out of all key files, ends the sessions of these keys, and looks again.
    ///
    /// Each is taken away by itself. An account that the server does not end, for example, is in [`Taken::stuck`] with the reason, and the other accounts
    /// and the keys go all the same.
    ///
    /// # Errors
    ///
    /// The public key of this computer cannot be read, so nobody could say which key has to stay. Nothing happened then.
    pub fn take_from_accounts(&self, known: &mut Known, keep: &str, items: &[Ref], rng: &mut dyn Rng) -> Result<Taken, Off> {
        let keep = own_key(keep)?;
        let mut taken = Taken::default();
        // the accounts by the names in the items, and the keys
        let (mut accounts, mut keys, mut key_items): (Vec<(Login, Ref)>, BTreeSet<KeyPrint>, Vec<Ref>) = (Vec::new(), BTreeSet::new(), Vec::new());
        for item in items {
            match Ends::of(item) {
                _ if item.id == keep.as_str() => taken.stuck_with([item.clone()], self.of_accounts_no(No::WouldTakeOwn)),
                Some(Ends::EverythingOf(name)) => match Login::try_from(name) {
                    Ok(login) => accounts.push((login, item.clone())),
                    Err(_) => taken.stuck_with([item.clone()], Off::refused(Words::new("azworkspace-model-unknown").arg("what", outside_name(&item.id)))),
                },
                Some(Ends::SessionsOfKey) => {
                    // a line that is no key for the server has another name. It stays in the file, so the look at the end finds it
                    keys.extend(KeyPrint::try_from(item.id.clone()));
                    key_items.push(item.clone());
                }
                // a server has no such thing
                None => taken.left.push(item.clone()),
            }
        }
        let before = self.all_accounts(known, rng);
        if accounts.is_empty() && key_items.is_empty() {
            // that nothing is there is only true of a server that answered
            if let Err(off) = before {
                taken.stuck_with([], off);
            }
            return Ok(taken);
        }
        // A server that does not list its accounts now can take a key out all the same, and by itself it ends no account of its own. The look at the end
        // says what is left.
        let before = before.map_or_else(|_| Vec::new(), |found| found.accounts);
        let (ours, accounts): (Vec<_>, Vec<_>) = accounts.into_iter().partition(|(login, _)| before.iter().any(|account| account.whose == Whose::Ours && account.login == *login));
        if !ours.is_empty() {
            taken.stuck_with(ours.into_iter().map(|(_, item)| item), self.of_accounts_no(No::Ours));
        }
        let logins: Vec<Login> = accounts.iter().map(|(login, _)| login.clone()).collect();

        // The programs go first, so that nothing of the account writes its key back. Until the key is gone it still opens the server, and a program that
        // starts then would go on. So the accounts are ended once more, and this answer says what is left.
        let mut ended = self.end_accounts(known, &logins, rng);
        let took = match self.take_keys(known, keys.clone(), keep, rng) {
            Ok(took) => {
                if !keys.is_empty() {
                    let first = std::mem::replace(&mut ended, self.end_accounts(known, &logins, rng));
                    // the second answer names also what the first order stopped, except where the server could not look a second time
                    let missing: Vec<Aside> = first.asides.into_iter().filter(|aside| ended.asides.iter().all(|later| later.account != aside.account)).collect();
                    ended.asides.extend(missing);
                }
                Some(took)
            }
            Err(off) => {
                taken.stuck_with(key_items.clone(), off);
                None
            }
        };
        let after = self.all_accounts(known, rng).and_then(|after| match unread(&after) {
            unread if unread.is_empty() => Ok(after),
            unread => Err(Off::unreachable(Words::new("azworkspace-access-shell-unread").arg("names", outside_name(&unread.join(", "))))),
        });
        for (login, item) in accounts {
            // one that is in neither of the two: `open` says why
            if ended.whole.contains(&login) {
                taken.gone.push(item);
            } else if let Some((_, off)) = ended.not_ended.iter().find(|(not, _)| *not == login) {
                taken.stuck_with([item], off.clone());
            }
        }
        match (took, after) {
            (Some(took), Ok(after)) => {
                taken.open = still_open(&ended, &took, &keys, &after);
                let came_back: BTreeSet<&Login> = took.still.iter().filter(|still| still.why == StillWhy::CameBack).map(|still| &still.login).collect();
                taken.back = came_back
                    .into_iter()
                    .map(|login| match before.iter().find(|account| account.login == *login) {
                        Some(account) => account_of(account),
                        // it appeared after the first look. It is named, without the offer to end its programs
                        None => Account { name: login.as_str().to_string(), usage: AccountUse::Ours, keys: Vec::new(), stops: Stops::default() },
                    })
                    .collect();
                let (gone, left): (Vec<Ref>, Vec<Ref>) = key_items.into_iter().partition(|item| is_key_gone(item, &took, &after));
                taken.gone.extend(gone);
                taken.left.extend(left);
            }
            // the keys are in `stuck` already
            (None, _) => taken.open = what_runs(&ended),
            (Some(_), Err(off)) => {
                taken.open = what_runs(&ended);
                taken.stuck_with(key_items, off);
            }
        }
        taken.kept = ended.asides;
        Ok(taken)
    }

    /// Starts again what [`Self::take_from_accounts`] stopped with an account. The answer names what did not start.
    ///
    /// # Errors
    ///
    /// The server cannot be reached or refused.
    pub fn bring_back(&self, known: &mut Known, account: &str, rng: &mut dyn Rng) -> Result<Vec<String>, Off> {
        let account = Login::try_from(account.to_string()).map_err(|_| Off::refused(Words::new("azworkspace-model-unknown").arg("what", outside_name(account))))?;
        let sent = self.accounts(known, Order::BringBack { account }, rng);
        if let Sent::Ended(Ended::No(azlin_root::No::Accounts(No::NothingStopped))) = sent {
            // an earlier order did it, and its answer was lost
            return Ok(Vec::new());
        }
        match self.accounts_done(sent)? {
            Done::Back { stays_away } => Ok(names_of(&stays_away)),
            Done::Accounts(_) | Done::OwnConnection(_) | Done::LetIn { .. } | Done::KeyOpens(_) | Done::TookKeys(_) | Done::Ended { .. } => Err(Off::unreachable(self.no_answer())),
        }
    }

    /// Lets the key of the public line `line` in wherever `own` opens the server. `own` is the public line of the key that signs in now.
    ///
    /// # Errors
    ///
    /// The server cannot be reached or refused, only an owner may do it, or one of the lines is no public key. An account of the server that `own` opens
    /// and the new key does not is an error too (`azworkspace-orders-key-not-everywhere`).
    pub fn let_key_in(&self, known: &mut Known, line: &str, own: &str, rng: &mut dyn Rng) -> Outcome<()> {
        let (kind, key) = key_words(line)?;
        let key = KeyLine::try_from(format!("{kind} {key}")).map_err(|_| Words::new("azworkspace-ssh-key-invalid"))?;
        let like = own_key(own).map_err(|off| off.why)?;
        match self.accounts_done(self.accounts(known, Order::LetIn { key, like }, rng)).map_err(|off| off.why)? {
            Done::LetIn { not } if not.is_empty() => Ok(()),
            Done::LetIn { not } => {
                let names: Vec<String> = not.iter().map(|still| still.login.as_str().to_string()).collect();
                Err(self.words("azworkspace-orders-key-not-everywhere").arg("names", outside_names(names).join(", ")))
            }
            Done::Accounts(_) | Done::OwnConnection(_) | Done::KeyOpens(_) | Done::TookKeys(_) | Done::Ended { .. } | Done::Back { .. } => Err(self.no_answer()),
        }
    }

    /// The key of the public line `line` opened this connection. The server says it: a config of ssh can name a second key for the host.
    ///
    /// # Errors
    ///
    /// The server cannot be reached or refused, or another key opened it, or the server does not know which one (`azworkspace-ssh-key-test-failed`).
    pub fn opened_by(&self, known: &mut Known, line: &str, rng: &mut dyn Rng) -> Outcome<()> {
        let wanted = own_key(line).map_err(|off| off.why)?;
        match self.accounts_done(self.accounts(known, Order::OwnConnection, rng)).map_err(|off| off.why)? {
            Done::OwnConnection(By::Key(print)) if print == wanted => Ok(()),
            Done::OwnConnection(By::Key(_) | By::NoKey | By::NotKnown) => Err(self.words("azworkspace-ssh-key-test-failed").arg("code", 0)),
            Done::Accounts(_) | Done::LetIn { .. } | Done::KeyOpens(_) | Done::TookKeys(_) | Done::Ended { .. } | Done::Back { .. } => Err(self.no_answer()),
        }
    }

    /// Takes the key `old` out of all key files of the server, and ends the connections that it opened. `keep` is the public line of the key that signs in
    /// now.
    ///
    /// # Errors
    ///
    /// The server cannot be reached or refused, or the key is still in one of the files (`azworkspace-orders-key-stays`).
    pub fn take_key_out(&self, known: &mut Known, old: &str, keep: &str, rng: &mut dyn Rng) -> Outcome<()> {
        let (old, keep) = (own_key(old).map_err(|off| off.why)?, own_key(keep).map_err(|off| off.why)?);
        let took = self.take_keys(known, BTreeSet::from([old]), keep, rng).map_err(|off| off.why)?;
        if took.still.is_empty() {
            return Ok(());
        }
        let names = took.still.iter().map(|still| still.login.as_str().to_string()).collect();
        Err(self.words("azworkspace-orders-key-stays").arg("names", outside_names(names).join(", ")))
    }

    /// The key of the public line `own`, which this computer signs in with as root, starts the program on the server from now on and nothing else: no shell,
    /// no copy of a file, no tunnel. When the app does not get in with it any more, the server takes that back by itself.
    ///
    /// # Errors
    ///
    /// The server cannot be reached or refused, `azworkspace-orders-key-not-root`, `azworkspace-orders-key-options`, or `azworkspace-lock-<reason>`.
    pub fn key_opens_only_orders(&self, known: &mut Known, own: &str, rng: &mut dyn Rng, wait: &mut dyn FnMut(Duration)) -> Outcome<()> {
        let key = own_key(own).map_err(|off| off.why)?;
        Err(match self.with(|sender| only_orders(sender, known, key, rng, wait)) {
            OnlyOrders::Holds => return Ok(()),
            OnlyOrders::Not(sent) => self.accounts_done(sent).map_or_else(|off| off.why, |_| self.no_answer()),
            OnlyOrders::WentBack => self.words("azworkspace-lock-back"),
            OnlyOrders::ShutOut => self.words("azworkspace-lock-shut-out"),
            OnlyOrders::Stuck => self.words("azworkspace-lock-stuck"),
        })
    }

    /// The key opens a shell again, for a program that is still set up by a script.
    ///
    /// # Errors
    ///
    /// As in [`OwnedServer::key_opens_only_orders`]. Only an owner may do it.
    pub fn key_opens_a_shell(&self, known: &mut Known, own: &str, rng: &mut dyn Rng) -> Outcome<()> {
        let key = own_key(own).map_err(|off| off.why)?;
        match self.accounts_done(self.accounts(known, Order::KeyOpens { key, opens: Opens::Shell }, rng)).map_err(|off| off.why)? {
            Done::KeyOpens(Opens::Shell) => Ok(()),
            Done::KeyOpens(Opens::OnlyOrders) | Done::Accounts(_) | Done::OwnConnection(_) | Done::LetIn { .. } | Done::TookKeys(_) | Done::Ended { .. } | Done::Back { .. } => {
                Err(self.no_answer())
            }
        }
    }
}

/// Whether the key is in no key file any more, and no session of it is open.
fn is_key_gone(item: &Ref, took: &TookKeys, after: &Accounts) -> bool {
    let is_there = after.accounts.iter().any(|account| account.keys.iter().any(|key| item_of(&account.login, key).id == item.id));
    let is_open = match &took.open {
        Read::Known(open) => open.iter().any(|connection| opened_by(connection) == item.id),
        Read::NotKnown => true,
    };
    !is_there && !is_open && !is_cut(after)
}

fn open_words(key: &str, names: &[String]) -> Words {
    Words::new(key).arg("names", outside_name(&names.join(", ")))
}

/// What of the ended accounts still runs or can start.
fn what_runs(ended: &EndedAll) -> Option<Words> {
    if !ended.remains.is_empty() {
        return Some(open_words("azworkspace-access-open-remains", &ended.remains));
    }
    (!ended.not_seen.is_empty()).then(|| open_words("azworkspace-access-open-remains-unread", &ended.not_seen))
}

/// Why somebody can still have access although the keys are gone. The page shows one reason at a time.
fn still_open(ended: &EndedAll, took: &TookKeys, keys: &BTreeSet<KeyPrint>, after: &Accounts) -> Option<Words> {
    if let Some(runs) = what_runs(ended) {
        return Some(runs);
    }
    let Read::Known(open) = &took.open else { return Some(Words::new("azworkspace-access-open-sessions-unread")) };
    // the sessions of these keys are in `left`
    let is_of_these = |connection: &&Connection| matches!(&connection.by, By::Key(print) if keys.contains(print));
    let unknown: Vec<String> = open.iter().filter(|connection| !is_of_these(connection)).map(|one| format!("{} ({})", one.login.as_str(), one.process)).collect();
    if !unknown.is_empty() {
        return Some(open_words("azworkspace-access-open-sessions", &unknown).arg("count", unknown.len()));
    }
    match passwords(after) {
        Passwords::NotKnown => Some(Words::new("azworkspace-access-shell-settings")),
        Passwords::Taken | Passwords::KeysOnly | Passwords::NotAsked => None,
    }
}

#[cfg(test)]
#[path = "accounts_test.rs"]
mod accounts_test;
