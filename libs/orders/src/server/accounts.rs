//! The accounts of the machine, as `/etc/passwd` lists them.
//!
//! ```text
//! stalwart:x:998:998::/var/lib/stalwart:/usr/sbin/nologin      name, password, user, group, ...
//! ```

use std::path::Path;

use azlin_known::{Read, Why};

use super::Place;

const PASSWD: &str = "/etc/passwd";
const FILE_MOST: u64 = 8 << 20;

/// The numbers by which the kernel knows an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Account {
    pub user: u32,
    pub group: u32,
}

/// The account with this name. [`Read::NotThere`] when the machine has none.
///
/// Two lines with the same name are not known: programs do not agree on which of them counts.
pub fn account(place: &Place, name: &str) -> Read<Account> {
    let text = match place.read(Path::new(PASSWD), FILE_MOST) {
        Read::Known(content) => content.bytes,
        // each Linux has this file
        Read::NotThere => return Read::NotKnown(Why::NoAnswer),
        Read::NotKnown(why) => return Read::NotKnown(why),
    };
    let Ok(text) = std::str::from_utf8(&text) else { return Read::NotKnown(Why::Unreadable) };
    let mut found = Read::NotThere;
    for line in text.lines() {
        let mut fields = line.split(':');
        if fields.next() != Some(name) {
            continue;
        }
        let mut number = |skip: usize| fields.nth(skip).and_then(|field| field.parse::<u32>().ok());
        found = match (&found, number(1), number(0)) {
            (Read::NotThere, Some(user), Some(group)) => Read::Known(Account { user, group }),
            (Read::NotThere | Read::Known(_) | Read::NotKnown(_), _, _) => return Read::NotKnown(Why::Unreadable),
        };
    }
    found
}

#[cfg(test)]
#[path = "accounts_test.rs"]
mod accounts_test;
