//! A new password for a mailbox that is there: what ends with it, and what stays.
//!
//! What this file relies on, as it was seen on a real mail server of version 1.3.2:
//! - A change of `credentials/N/secret` alone leaves the other ways to sign in as they are. Sessions that were opened with the old password are closed,
//!   those of an app password go on.
//! - The mail server numbers the ways to sign in anew after a change. It refuses a second password and a number that is not there: when one moved in the
//!   meantime, nothing is changed.
//! - Push subscriptions stay after every change. Only the mailbox itself can list and delete them.
//! - Programs that are signed in (OAuth) are listed for one account at a time, and the list is empty without an error when the account is not named.
//!
//! The rules of the mailbox, its script and its vacation answer stay as they are: this is a new password, not a lock.

use std::collections::BTreeMap;

use azlin_orders::{
    server::{Carried, Place},
    Rng, SecretText,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{basic, copy_file, made, write_copy, Administered, Changed, Credential, Credentials, Holder, MailServer, Named};
use crate::{
    mail::{Address, Done, No, Others, Renewed, WaysIn},
    Seen,
};

/// How many objects one request deletes. The mail server takes no more than 500.
const AT_ONCE: usize = 100;

/// `{"update": {"a": {"credentials/0/secret": "..."}}}`
#[derive(Serialize)]
struct Update<'a> {
    update: BTreeMap<&'a str, BTreeMap<String, Part<'a>>>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Part<'a> {
    /// This password alone.
    Only(Credentials<'a>),
    /// This password beside the others.
    Beside(Credential<'a>),
    Secret(&'a str),
    /// `null`
    Nothing,
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

/// A rule is on when it does not say otherwise.
#[derive(Deserialize)]
struct Rule {
    #[serde(rename = "isEnabled", default = "on")]
    on: bool,
}

fn on() -> bool {
    true
}

#[derive(Deserialize)]
struct Script {
    #[serde(rename = "isActive")]
    on: bool,
}

impl Named {
    fn count(&self, kind: &str) -> usize {
        self.credentials.iter().flatten().filter(|(_, way)| way.kind == kind).count()
    }

    fn ways(&self) -> usize {
        self.credentials.as_ref().map_or(0, BTreeMap::len)
    }

    /// What is changed so that `password` is the password of this mailbox.
    fn with<'a>(&self, password: &'a str, others: Others) -> BTreeMap<String, Part<'a>> {
        let new = Credential::Password { secret: password };
        let held = self.credentials.iter().flatten().find(|(_, way)| way.kind == "Password").map(|(number, _)| number);
        match (others, held) {
            (Others::End, _) => BTreeMap::from([("credentials".to_string(), Part::Only(Credentials { first: new }))]),
            // an end date of the old password is not one of the new one
            (Others::Keep, Some(number)) => BTreeMap::from([(format!("credentials/{number}/secret"), Part::Secret(password)), (format!("credentials/{number}/expiresAt"), Part::Nothing)]),
            (Others::Keep, None) => {
                let free = self.credentials.iter().flatten().filter_map(|(number, _)| number.parse::<usize>().ok()).max().map_or(0, |last| last.saturating_add(1));
                BTreeMap::from([(format!("credentials/{free}"), Part::Beside(new))])
            }
        }
    }
}

/// An id of the mail server and the numbers of its credentials become names in a request. One that is more than a plain word is not taken.
fn plain(word: &str) -> bool {
    !word.is_empty() && word.len() <= 128 && word.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

impl Administered<'_> {
    fn mailbox(&self, address: &Address) -> Result<Named, No> {
        match self.find(address)? {
            (_, Holder::Nobody) => Err(No::NoMailbox),
            (_, Holder::Has(found)) if found.kind != "User" => Err(No::NotAMailbox),
            (_, Holder::Has(found)) if !plain(&found.id) || !found.credentials.iter().flatten().all(|(number, _)| plain(number)) => Err(No::Answer),
            (_, Holder::Has(found)) => Ok(found),
        }
    }

    /// The programs that are signed in at this account without a password of their own.
    fn programs(&self, account: &str) -> Result<Vec<String>, No> {
        let mut answers = self.ask(&json!([["x:OAuthGrant/get", { "accountId": account, "ids": null }, "g"]]))?;
        Ok(answers.list::<Id>("x:OAuthGrant/get", "g")?.into_iter().map(|grant| grant.id).collect())
    }

    /// Ends the programs that the mail server left signed in after the new password, and looks whether any is left. `had` were there before.
    fn end_programs(&self, account: &str, had: usize) -> Result<usize, No> {
        let left = self.programs(account)?;
        for some in left.chunks(AT_ONCE) {
            // the next look says what came of it
            self.ask(&json!([["x:OAuthGrant/set", { "accountId": account, "destroy": some }, "e"]]))?;
        }
        if left.is_empty() || self.programs(account)?.is_empty() { Ok(had.max(left.len())) } else { Err(No::Refused) }
    }

    /// Deletes the push subscriptions, signed in as the mailbox itself.
    fn end_notices(&self, address: &Address, password: &str) -> Result<usize, No> {
        let calls = json!([
            ["PushSubscription/get", { "ids": null }, "p"],
            ["PushSubscription/set", { "#destroy": { "resultOf": "p", "name": "PushSubscription/get", "path": "/list/*/id" } }, "d"],
            ["PushSubscription/get", { "ids": null }, "l"],
        ]);
        let mut answers = self.ask_as(&basic(&address.to_string(), password), &["urn:ietf:params:jmap:core"], &calls)?;
        let had: Vec<Id> = answers.list("PushSubscription/get", "p")?;
        let left: Vec<Id> = answers.list("PushSubscription/get", "l")?;
        if left.is_empty() { Ok(had.len()) } else { Err(No::Refused) }
    }

    /// How many rules and scripts of the mailbox are on.
    fn rules(&self, account: &str) -> Result<usize, No> {
        let mut answers = self.ask(&json!([["x:MailRule/get", { "accountId": account, "ids": null }, "r"], ["SieveScript/get", { "accountId": account, "ids": null }, "s"]]))?;
        let rules: Vec<Rule> = answers.list("x:MailRule/get", "r")?;
        let scripts: Vec<Script> = answers.list("SieveScript/get", "s")?;
        Ok(rules.iter().filter(|rule| rule.on).count() + scripts.iter().filter(|script| script.on).count())
    }

    /// Reads the mailbox again and compares it with what it was before.
    fn ways_in(&self, address: &Address, before: &Named, others: Others) -> Result<WaysIn, No> {
        let now = self.mailbox(address)?;
        let only = match others {
            Others::End => now.ways() == 1,
            Others::Keep => true,
        };
        if now.count("Password") != 1 || !only {
            return Err(No::Refused);
        }
        let ended = |kind: &str| before.count(kind).saturating_sub(now.count(kind));
        Ok(WaysIn { app_passwords: ended("AppPassword"), api_keys: ended("ApiKey"), passkeys: ended("Passkey"), kept: now.ways() - 1 })
    }
}

/// A part that failed is not known: nobody can say that it ended.
fn seen<T>(part: Result<T, No>) -> Seen<T> {
    part.map_or(Seen::NotKnown, Seen::Known)
}

/// Everything that can refuse, before anything is changed.
fn ready<'a>(server: &'a dyn MailServer, place: &Place, address: &Address, rng: &mut dyn Rng) -> Result<(SecretText, Administered<'a>, Named), No> {
    let mail = Administered::new(server, place)?;
    let mailbox = mail.mailbox(address)?;
    Ok((made(rng)?, mail, mailbox))
}

pub(super) fn renew(server: &dyn MailServer, place: &Place, address: &Address, others: Others, rng: &mut dyn Rng) -> Carried<Done, No> {
    let (password, mail, mailbox) = match ready(server, place, address, rng) {
        Ok(ready) => ready,
        Err(no) => return Carried::No(no),
    };
    let id = mailbox.id.as_str();
    // This number is only for the person to read. Whether a program is still signed in is asked again after the change.
    let had = mail.programs(id).map_or(0, |programs| programs.len());
    match mail.set("x:Account/set", id, Update { update: BTreeMap::from([(id, mailbox.with(password.expose(), others))]) }) {
        Changed::Made => {}
        Changed::No(no) => return Carried::No(no),
        Changed::NotKnown => return Carried::NotSeen,
    }
    // The new password is in force. Whatever fails from here on is said beside it, so that the person gets the password in any case.
    Carried::Done(Done::Renewed(Renewed {
        copy: write_copy(place, &copy_file(address), password.expose()),
        ways_in: seen(mail.ways_in(address, &mailbox, others)),
        programs: seen(mail.end_programs(id, had)),
        notices: seen(mail.end_notices(address, password.expose())),
        rules: seen(mail.rules(id)),
        password,
    }))
}

#[cfg(test)]
#[path = "password_test.rs"]
mod password_test;
