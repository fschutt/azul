//! Carries out the orders about the accounts of the server.
//!
//! The rights of the account are used for its files ([`keys`]), and the kernel is asked about its processes ([`connections`], [`runs`]). What an order says
//! at its end comes from a look after the change, and never from what a program said while it was made.

#[cfg(test)]
mod bed;
mod connections;
mod keys;
mod runs;
mod stopped;

use std::{collections::BTreeSet, path::Path, time::Duration};

use azlin_known::Read;
use azlin_orders::{
    send::{Command, Login as SignsInAs},
    server::{Account as Numbers, CameBy, Carried, Content, Desk, NotChanged, Place, Right},
};
use serde::Serialize;

use self::{
    keys::{KeyFile, Opening, Text, With, Without},
    runs::All,
    stopped::List,
};
use super::{
    sshd,
    system::{Answered, System},
    undo_no, Root, LIMIT,
};
use crate::{
    accounts::{Account, Accounts, Done, KeyLine, KeyPrint, Login, No, Opens, Order, OtherWay, Runs, Still, StillWhy, TookKeys, Whose},
    Seen, SshdNo,
};

/// More accounts than a server of a team has, with the ones of its directory (LDAP). sshd is asked about each.
const PEOPLE_MOST: usize = 500;
/// How many lines of its key files the answer has for one account.
const KEYS_MOST: usize = 200;
/// How long the list of accounts can get, in bytes, and how long every other list. The app reads 1 MiB.
const ACCOUNTS_MOST: usize = 500 << 10;
const LIST_MOST: usize = 200 << 10;
/// After this time a file is read again. A program that writes a key back does it within a few seconds.
const TO_COME_BACK: Duration = Duration::from_secs(5);

impl From<SshdNo> for No {
    fn from(no: SshdNo) -> No {
        No::Sshd(no)
    }
}

/// What an order asks about.
#[derive(Clone, Copy)]
struct Server<'a> {
    system: &'a dyn System,
    place: &'a Place,
    /// `/proc`.
    proc: &'a Path,
}

/// An account, as the server lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Person {
    login: Login,
    account: Numbers,
    home: String,
}

impl Person {
    /// Root, or the account that the app signed in with.
    fn is_ours(&self, own: CameBy) -> bool {
        self.account.user == 0 || self.account.user == own.user
    }
}

/// All accounts, with the ones of a directory. A line is `deploy:x:1001:1001:Deploy:/home/deploy:/bin/bash`.
fn people(system: &dyn System) -> Result<Vec<Person>, No> {
    let Answered::Well(list) = system.ask("getent", &["passwd"]) else { return Err(No::Accounts) };
    let mut people = Vec::new();
    for line in list.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        let [name, _, user, group, _, home, _] = fields[..] else { return Err(No::Accounts) };
        let (Ok(login), Ok(user), Ok(group)) = (Login::try_from(name.to_string()), user.parse(), group.parse()) else { return Err(No::Accounts) };
        people.push(Person { login, account: Numbers { user, group }, home: home.to_string() });
        if people.len() > PEOPLE_MOST {
            return Err(No::TooMany);
        }
    }
    // without root it is no list of a server
    if people.iter().any(|person| person.account.user == 0) { Ok(people) } else { Err(No::Accounts) }
}

fn person<'a>(people: &'a [Person], login: &Login) -> Result<&'a Person, No> {
    people.iter().find(|person| person.login == *login).ok_or(No::NoAccount)
}

fn own(came_by: Read<CameBy>) -> Result<CameBy, No> {
    match came_by {
        Read::Known(own) => Ok(own),
        Read::NotThere | Read::NotKnown(_) => Err(No::OwnLogin),
    }
}

fn seen<T>(read: Result<T, No>) -> Seen<T> {
    read.map_or(Seen::NotKnown, Seen::Known)
}

fn length(of: &impl Serialize) -> usize {
    serde_json::to_vec(of).map_or(usize::MAX, |text| text.len())
}

/// An account can make such a list as long as it wants. One that does not fit into the answer is not known.
fn fitting<T: Serialize>(list: T) -> Seen<T> {
    if length(&list) <= LIST_MOST { Seen::Known(list) } else { Seen::NotKnown }
}

fn connections(open: Read<Vec<connections::Open>>) -> Seen<Vec<crate::accounts::Connection>> {
    match open {
        Read::Known(open) => fitting(open.iter().map(connections::Open::shown).collect()),
        Read::NotThere | Read::NotKnown(_) => Seen::NotKnown,
    }
}

fn look(server: Server<'_>, came_by: Read<CameBy>) -> Result<Accounts, No> {
    let people = people(server.system)?;
    let own = own(came_by)?;
    let settings = keys::settings(server, &people)?;
    let all = All::read(server);
    let mut accounts = Vec::new();
    let mut room = ACCOUNTS_MOST;
    for (of, person) in people.iter().enumerate() {
        let mut account = Account { login: person.login.clone(), whose: Whose::Ours, keys: Vec::new(), more_keys: 0, unread: Vec::new() };
        for file in settings.files.iter().filter(|file| file.of == of) {
            match keys::read(server.place, person, &file.path) {
                Read::Known(text) => {
                    let mut lines = keys::listed(&text);
                    let free = KEYS_MOST.saturating_sub(account.keys.len());
                    account.keys.extend(lines.by_ref().take(free));
                    account.more_keys += lines.count();
                }
                Read::NotThere => {}
                Read::NotKnown(_) => account.unread.push((&*file.path.to_string_lossy()).into()),
            }
        }
        if account.keys.is_empty() && account.unread.is_empty() {
            continue;
        }
        if !person.is_ours(own) {
            account.whose = Whose::Other { runs: all.as_ref().map_or(Seen::NotKnown, |all| seen(all.of(server, person))) };
        }
        match room.checked_sub(length(&account)) {
            Some(left) => room = left,
            // an account can fill its key file with any lines. It must not hide the other accounts by that
            None => {
                account.more_keys += account.keys.len();
                account.keys.clear();
                if matches!(account.whose, Whose::Other { .. }) {
                    account.whose = Whose::Other { runs: Seen::NotKnown };
                }
            }
        }
        accounts.push(account);
    }
    let other_ways = match sshd::matches(server.place) {
        Read::Known(matches) => Seen::Known(settings.ways.into_iter().chain(matches.iter().map(|line| OtherWay::Match(line.as_str().into()))).collect()),
        Read::NotThere | Read::NotKnown(_) => Seen::NotKnown,
    };
    Ok(Accounts {
        accounts,
        sign_in: sshd::sign_in(server.system, server.place).map_or(Seen::NotKnown, Seen::Known),
        other_ways,
        connections: connections(connections::open(server, &people, own)),
    })
}

fn still(person: &Person, file: &KeyFile, why: StillWhy) -> Still {
    Still { login: person.login.clone(), file: (&*file.path.to_string_lossy()).into(), why }
}

/// What has to go out of one key file.
struct Change<'a> {
    file: &'a KeyFile,
    person: &'a Person,
}

/// Reads all key files, and finds the ones that change. Nothing is written yet.
fn changes<'a>(
    server: Server<'_>,
    people: &'a [Person],
    files: &'a BTreeSet<KeyFile>,
    own: CameBy,
    keys: &BTreeSet<KeyPrint>,
    keep: &KeyPrint,
) -> Result<(Vec<Change<'a>>, Vec<Still>), No> {
    let (mut changes, mut unread) = (Vec::new(), Vec::new());
    let mut is_kept = false;
    for file in files {
        let person = &people[file.of];
        let text = match keys::read(server.place, person, &file.path) {
            Read::Known(text) => text,
            Read::NotThere => continue,
            Read::NotKnown(_) => {
                unread.push(still(person, file, StillWhy::NotRead));
                continue;
            }
        };
        // the key of the app in the file of somebody else would not let the app in where it signs in
        is_kept |= person.account.user == own.user && keys::has(&text, keep);
        match keys::without(&text, keys, keep) {
            Without::Same => {}
            Without::Now(_) => changes.push(Change { file, person }),
            Without::TakesOwn => return Err(No::WouldTakeOwn),
        }
    }
    if is_kept { Ok((changes, unread)) } else { Err(No::NotKept) }
}

/// Writes one file. It is read again right before, because its owner can have changed it in the meantime.
fn write(server: Server<'_>, change: &Change<'_>, keys: &BTreeSet<KeyPrint>, keep: &KeyPrint) -> Result<(), StillWhy> {
    let old: Text = match keys::read(server.place, change.person, &change.file.path) {
        Read::Known(old) => old,
        Read::NotThere => return Ok(()),
        Read::NotKnown(_) => return Err(StillWhy::NotRead),
    };
    match keys::without(&old, keys, keep) {
        Without::Same => Ok(()),
        Without::Now(new) => keys::write(server.place, change.person, &change.file.path, &old, &new).map_err(|_| StillWhy::NotWritten),
        Without::TakesOwn => Err(StillWhy::NotWritten),
    }
}

/// Puts the new line into one file. It is read again right before, as in [`write`].
fn put(server: Server<'_>, change: &Change<'_>, line: &KeyLine, new: &KeyPrint, like: &KeyPrint) -> Result<(), StillWhy> {
    let old: Text = match keys::read(server.place, change.person, &change.file.path) {
        Read::Known(old) => old,
        Read::NotThere | Read::NotKnown(_) => return Err(StillWhy::NotRead),
    };
    match keys::with(&old, line, new, like) {
        With::Same => Ok(()),
        With::Now(now) => keys::write(server.place, change.person, &change.file.path, &old, &now).map_err(|_| StillWhy::NotWritten),
        // its owner took the key of the app out in the meantime
        With::NotLike => Err(StillWhy::NotWritten),
    }
}

fn let_in(server: Server<'_>, came_by: Read<CameBy>, line: &KeyLine, like: &KeyPrint) -> Result<Vec<Still>, No> {
    let new = keys::print_of(line).ok_or(No::NoKey)?;
    let people = people(server.system)?;
    let own = own(came_by)?;
    let settings = keys::settings(server, &people)?;
    // a file that cannot be read may have the key of the app. The new one does not open that account then
    let has_like = |file: &&KeyFile| matches!(keys::read(server.place, &people[file.of], &file.path), Read::Known(text) if keys::has(&text, like));
    let changes = settings.files.iter().filter(has_like).map(|file| Change { file, person: &people[file.of] });
    let (ours, others): (Vec<_>, Vec<_>) = changes.partition(|change| change.person.account.user == own.user);
    if ours.is_empty() {
        return Err(No::NotKept);
    }
    let put_all = |changes: Vec<Change<'_>>| -> Vec<Still> {
        let failed = |change: &Change<'_>| put(server, change, line, &new, like).err().map(|why| still(change.person, change.file, why));
        changes.iter().filter_map(failed).collect()
    };
    let count = ours.len();
    let mut not = put_all(ours);
    if not.len() == count {
        return Err(No::NotWritten);
    }
    not.extend(put_all(others));
    Ok(not)
}

/// The options of a key that starts this program and nothing else. `restrict` switches off all that a connection can do beside a command, for example a
/// tunnel to another port. sshd starts the command whatever the other side asks for.
fn only_orders() -> String {
    format!("restrict,command=\"{}\"", Command::order::<crate::Order>(SignsInAs::Root).text())
}

/// Everything that can refuse comes before the first change.
fn key_opens(server: Server<'_>, desk: &Desk<'_, Root>, key: &KeyPrint, opens: Opens) -> Result<Done, No> {
    let people = people(server.system)?;
    if own(desk.came_by())?.user != 0 {
        return Err(No::NotAsRoot);
    }
    let settings = keys::settings(server, &people)?;
    let mut changes: Vec<(&Path, Content)> = Vec::new();
    let mut is_there = false;
    for file in settings.files.iter().filter(|file| people[file.of].account.user == 0) {
        let text = match keys::read(server.place, &people[file.of], &file.path) {
            Read::Known(text) => text,
            Read::NotThere => continue,
            // the key can be in it, and would open there what it opened before
            Read::NotKnown(_) => return Err(No::NotKept),
        };
        match keys::opening(&text, key, opens, &only_orders()) {
            Opening::NotThere => continue,
            Opening::Same => {}
            Opening::OtherOptions => return Err(No::OtherOptions),
            Opening::Now(now) => changes.push((&file.path, text.for_root(now).ok_or(No::NotAsRoot)?)),
        }
        is_there = true;
    }
    if !is_there {
        return Err(No::NotKept);
    }
    match opens {
        Opens::Shell => {
            for (path, content) in &changes {
                server.place.put(path, content).map_err(|_| No::NotWritten)?;
            }
        }
        Opens::OnlyOrders if changes.is_empty() => {}
        Opens::OnlyOrders => {
            let paths: Vec<&Path> = changes.iter().map(|(path, _)| *path).collect();
            let no_undo = |no| No::Undo(undo_no(no));
            let mut change = desk.with_undo(&paths, Vec::new(), LIMIT).map_err(no_undo)?;
            // from here on every error leaves `change` open, and the order loop puts the old files back before it answers
            for (path, content) in &changes {
                change.put(path, content).map_err(|_: NotChanged| No::NotWritten)?;
            }
            change.made().map_err(no_undo)?;
        }
    }
    Ok(Done::KeyOpens(opens))
}

fn take_keys(server: Server<'_>, came_by: Read<CameBy>, keys: &BTreeSet<KeyPrint>, keep: &KeyPrint) -> Result<TookKeys, No> {
    if keys.contains(keep) {
        return Err(No::WouldTakeOwn);
    }
    let people = people(server.system)?;
    let own = own(came_by)?;
    let settings = keys::settings(server, &people)?;
    let (changes, mut all_still) = changes(server, &people, &settings.files, own, keys, keep)?;

    let mut written = Vec::new();
    for change in changes {
        match write(server, &change, keys, keep) {
            Ok(()) => written.push(change),
            Err(why) => all_still.push(still(change.person, change.file, why)),
        }
    }
    let open = connections(connections::end(server, &people, own, keys));
    if !written.is_empty() {
        server.system.wait(TO_COME_BACK);
    }
    for change in written {
        match keys::read(server.place, change.person, &change.file.path) {
            Read::NotThere => {}
            Read::Known(text) if keys::without(&text, keys, keep) == Without::Same => {}
            Read::Known(_) => all_still.push(still(change.person, change.file, StillWhy::CameBack)),
            Read::NotKnown(_) => all_still.push(still(change.person, change.file, StillWhy::NotRead)),
        }
    }
    Ok(TookKeys { still: all_still, open })
}

fn end(server: Server<'_>, came_by: Read<CameBy>, home: &Path, login: &Login) -> Result<Done, No> {
    let people = people(server.system)?;
    let person = person(&people, login)?;
    if person.is_ours(own(came_by)?) {
        return Err(No::Ours);
    }
    let units = All::read(server)?.units_of(server.system, person)?;
    // everything that can refuse comes before this. From here on the look at the end says what became of it
    let mut list = List::begin(server, home, person, &units)?;
    list.put_aside(person);
    runs::stop(server, person, &units);
    // a program can have written a crontab until it ended
    list.put_aside(person);
    let stays = All::read(server).and_then(|all| all.left_of(server, person)).map_or(Seen::NotKnown, fitting);
    Ok(Done::Ended { stays, stopped: fitting(list.stopped()) })
}

fn bring_back(server: Server<'_>, home: &Path, login: &Login) -> Result<BTreeSet<Runs>, No> {
    let people = people(server.system)?;
    stopped::bring_back(server, home, person(&people, login)?)
}

pub(super) fn rights(order: &Order) -> &'static [Right] {
    match order {
        Order::Look => &[Right::Files, Right::ChangeUser, Right::LookIntoOthers],
        Order::OwnConnection => &[Right::Files, Right::LookIntoOthers],
        Order::LetIn { .. } | Order::KeyOpens { .. } => &[Right::Files, Right::ChangeUser],
        Order::TakeKeys { .. } => &[Right::Files, Right::ChangeUser, Right::LookIntoOthers, Right::Signals],
        Order::End { .. } => &[Right::Files, Right::LookIntoOthers, Right::Signals],
        Order::BringBack { .. } => &[Right::Files],
    }
}

pub(super) fn carry_out(order: Order, root: &Root, desk: &Desk<'_, Root>) -> Carried<Done, No> {
    let server = Server { system: &*root.system, place: desk.place(), proc: &root.proc };
    let done = match order {
        Order::Look => look(server, desk.came_by()).map(Done::Accounts),
        Order::OwnConnection => own(desk.came_by()).map(|own| Done::OwnConnection(connections::own(server, own))),
        Order::LetIn { key, like } => let_in(server, desk.came_by(), &key, &like).map(|not| Done::LetIn { not }),
        Order::KeyOpens { key, opens } => key_opens(server, desk, &key, opens),
        Order::TakeKeys { keys, keep } => take_keys(server, desk.came_by(), &keys, &keep).map(Done::TookKeys),
        Order::End { account } => end(server, desk.came_by(), &desk.folder(), &account),
        Order::BringBack { account } => bring_back(server, &desk.folder(), &account).map(|stays_away| Done::Back { stays_away }),
    };
    done.map_or_else(Carried::No, Carried::Done)
}

#[cfg(test)]
#[path = "accounts_test.rs"]
mod accounts_test;
