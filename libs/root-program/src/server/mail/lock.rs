//! Locking the mailbox of somebody who is gone.
//!
//! ```text
//! description   "Anna Berg"        ->  "azlin-locked-0123456789abcdef Anna Berg"
//! credentials   password, 2 apps   ->  one password that nobody is told
//! programs, notices                ->  ended
//! rules, script, vacation answer   ->  off
//! ```
//!
//! The mail stays where it is, and the copy of it into the drive goes on with the new password.

use std::collections::BTreeMap;

use azlin_orders::{
    server::{Carried, Place},
    Rng,
};

use super::{
    password::{ready, seen, After, Part, Update},
    random, Changed, Credential, Credentials, MailServer,
};
use crate::mail::{Address, Done, Locked, Mark, No, Others};

/// The new description: the mark, and behind it what stood there, without the mark of an earlier lock.
fn description(mark: &Mark, before: &str) -> String {
    let before = before.trim();
    let rest = match Mark::of(before) {
        Some(old) => before.strip_prefix(old.as_str()).unwrap_or(before),
        None => before,
    };
    format!("{} {}", mark.as_str(), rest.trim()).trim_end().to_string()
}

pub(super) fn lock(server: &dyn MailServer, place: &Place, address: &Address, rng: &mut dyn Rng) -> Carried<Done, No> {
    let begun = ready(server, place, address, rng).and_then(|ready| random::<8>(rng).map(|random| (ready, Mark::made(&random))));
    let ((password, mail, mailbox), mark) = match begun {
        Ok(begun) => begun,
        Err(no) => return Carried::No(no),
    };
    let id = mailbox.id.as_str();
    let had = mail.programs(id).map_or(0, |programs| programs.len());
    let description = description(&mark, mailbox.description.as_deref().unwrap_or(""));
    let change = BTreeMap::from([
        ("description".to_string(), Part::Text(&description)),
        ("credentials".to_string(), Part::Only(Credentials { first: Credential::Password { secret: password.expose() } })),
    ]);
    match mail.set("x:Account/set", id, Update { update: BTreeMap::from([(id, change)]) }) {
        Changed::Made => {}
        Changed::No(no) => return Carried::No(no),
        Changed::NotKnown => return Carried::NotSeen,
    }
    // Nobody gets in with the old password any more. Whatever fails from here on is said in the answer, and the order can be given again.
    let After { ways_in, programs, notices, copy } = mail.after(place, address, &mailbox, Others::End, had, password.expose());
    Carried::Done(Done::Locked(Locked { mark, ways_in, programs, notices, sends: seen(mail.stop_sending(id)), copy }))
}

#[cfg(test)]
#[path = "lock_test.rs"]
mod lock_test;
