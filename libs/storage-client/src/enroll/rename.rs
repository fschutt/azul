//! Another name for a person or for a device.
//!
//! *Example.* Anna Huber marries. An administrator writes "Anna Maier" into her page ([`rename_member`]), and all colleagues see that name
//! from then on. Anna does not do it herself, unless she is an owner: a name tells the others with whom they share, and Mallory could call
//! himself "Anna Huber".
//!
//! A device has its name from its own person ([`rename_device`]). Somebody who comes in by an invitation gets the key of the names only when
//! another device is awake, so her first device begins without a name, and she gives it one later.
//!
//! A new name counts at once. It changes no right, no key and no wait. A stolen laptop can call itself "Anna's phone" as long as it is in the
//! account, so a list of devices shows the number and the day beside each name, and no order names a device by its name.

use azlin_seams::{DeviceId, Entropy, MemberId};
use azlin_teamlog::{About, NameOf, Op};
use azlin_wire::verbs::TeamChange;

use super::{
    entry::{Inside, NoEntry, Order},
    person::only_entries,
    rules::AdminOrder,
};
use crate::new_keys::names::{EntryNames, Name, Names, NoNameNow, NoNames};

/// What becomes of the mail address that stands beside the name of a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MailBeside {
    /// She keeps the one that this device has read.
    Stays,
    Becomes(Name),
    /// None stands there any more.
    Goes,
}

/// The order that gives a person or an app another name (`rename`). `names` are those that this device has read: the new ones are sealed with
/// their key, and the mail address goes along once more, because the newest entry counts whole.
///
/// # Errors
///
/// [`NoNames::NoKey`] or [`NoNames::KeptBack`] in [`NoEntry::Names`], or the rules refuse it: this person does not decide about that one.
pub fn rename_member(
    member: &MemberId,
    name: Name,
    mail: MailBeside,
    names: &Names,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NoEntry> {
    let mail = match mail {
        MailBeside::Becomes(mail) => Some(mail),
        MailBeside::Goes => None,
        MailBeside::Stays => match names.not_shown(&About::Member(*member)) {
            Some(NoNameNow::KeptBack) => return Err(NoNames::KeptBack.into()),
            Some(NoNameNow::Unreadable) | None => names.mail(member).cloned(),
        },
    };
    let who = NameOf::Member { member: *member };
    let text = EntryNames::Person {
        name,
        mail,
        device: None,
    };
    AdminOrder::make(inside, order(who, &text, names, inside, ent)?, ent)
}

/// The change that gives a device of this person another name (`rename`).
///
/// # Errors
///
/// [`NoNames::NoKey`] in [`NoEntry::Names`], or the device belongs to somebody else.
pub fn rename_device(
    device: &DeviceId,
    name: Name,
    names: &Names,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoEntry> {
    let who = NameOf::Device { device: *device };
    let order = order(who, &EntryNames::Device { name }, names, inside, ent)?;
    Ok(only_entries(inside.sign(vec![order], ent)?.entries)?)
}

fn order(
    who: NameOf,
    text: &EntryNames,
    names: &Names,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<Order, NoEntry> {
    // With the key of another account the name could be read by nobody here.
    let of_this_log = inside.log.names_key();
    let key = names.key().filter(|key| Some(key.id()) == of_this_log);
    let key = key.ok_or(NoNames::NoKey)?;
    Ok(Order::named(Op::Rename { who }, text, key, ent)?)
}
