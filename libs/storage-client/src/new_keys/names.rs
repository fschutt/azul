//! The names in the team log: of persons, their devices, and groups.
//!
//! The log itself says "member 0c9e1f2a", and that is what a server reads. The name is sealed with the key of the names,
//! and its hash stands in the signed entry. Everybody in the account has that key, and no guest does.
//!
//! *Example.* Anna invites Bob. Her laptop has the key ([`Names::key`]) and seals "Bob" for the entry
//! ([`EntryNames::seal`]). When Bob's laptop comes in, she seals the key to him ([`names_key_for`]), and he reads her name
//! and his own ([`read_names`]). Later Bob loses his phone and gets a new key of his person. The next device that is
//! awake seals the key of the names to that one ([`keep_names`]).
//!
//! Bob marries, and an administrator gives him a new name ([`rename_member`](crate::enroll::rename_member)). The newest entry about him counts
//! whole. When a server leaves out the name beside it, the list shows Bob's number and not his old name ([`Names::not_shown`]).
//!
//! The first entry of the log names the id of the key. A server that gives another one is not believed.

use std::{collections::BTreeMap, fmt};

use azlin_cbor::{decode, encode, Limits, Value};
use azlin_keys::strong::{
    names::{open_names_key, wrap_names_key, NamesKey},
    Signer, StrongEnvelope,
};
use azlin_regbase::{
    written::{case, case_of, parts},
    NotRead as BadText, Written,
};
use azlin_seams::{ChainSeq, DeviceId, Entropy, Epoch, GroupId, Hash48, KeyId, MemberId, Stamp};
use azlin_teamlog::{
    names_hash, open_names, seal_names, About, Op, PublicKeys, RawEntry, SealError, SealKey,
    SealsTo, Signer as SignedBy, TooLong,
};
use azlin_wire::{
    values::{Envelope, SealedNames},
    verbs::{KeyOf, KeysOf, MissingWrap, NewWraps, WrapKind, WrappedKey},
};
use azul_crypto::{kem::KemPublic, policy::Policy};
use zeroize::Zeroizing;

use super::{space::in_parts, tell_damaged, Damaged, NoNewKey, NotKept, TeamJustRead};
use crate::{
    enroll::{NoEntry, NoKeys, OwnDevice},
    signed_in::{NotRead, OpensWith, TeamLog},
    Client, NotDone,
};

/// The longest name, in bytes.
pub const NAME_MOST: usize = 256;

/// The name of a person, a device or a group, or a mail address: one line that can be shown.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name(String);

/// Why a text is no name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BadName {
    #[error("the name is empty")]
    Empty,
    #[error("the name is too long")]
    TooLong,
    /// A new line, or a character that nobody sees. With one that turns the direction of a text around, "exe.annA" looks
    /// like "Anna.exe".
    #[error("the name has a character that cannot be shown")]
    Hidden,
}

impl Name {
    /// The spaces at both ends are left out.
    ///
    /// # Errors
    ///
    /// See [`BadName`].
    pub fn new(text: &str) -> Result<Name, BadName> {
        let text = text.trim();
        if text.chars().all(joins_others) {
            Err(BadName::Empty)
        } else if text.len() > NAME_MOST {
            Err(BadName::TooLong)
        } else if text.chars().any(is_hidden) {
            Err(BadName::Hidden)
        } else {
            Ok(Name(text.to_owned()))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Changes how the characters beside it look, and shows no mark itself: Persian names and some pictures are written with such
/// ones. A name of nothing else would be an empty line in a list.
fn joins_others(character: char) -> bool {
    matches!(
        character,
        '\u{34f}' | '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}'
    )
}

/// Turns the direction of a text around, begins a new line, or takes up room and shows no mark.
fn is_hidden(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{ad}'
                | '\u{61c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{180e}'
                | '\u{200b}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A name does not get into a log file.
impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Name(***)")
    }
}

/// The names that go with one entry of the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryNames {
    /// For the entry that opens the account, for an invitation, and for a new name of a person.
    Person {
        name: Name,
        mail: Option<Name>,
        /// The device that opens the account. The other entries have none.
        device: Option<Name>,
    },
    /// For an entry that lets a device in, or gives it a new name.
    Device { name: Name },
    /// For a new group, or a new name of one.
    Group { name: Name },
}

/// Why no names were sealed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoNames {
    /// The order names somebody else. Example: the name of a group beside an invitation.
    #[error("this entry has no place for such a name")]
    OtherEntry,
    #[error(transparent)]
    Seal(#[from] SealError),
    /// The names are longer than a message may be. That does not happen with names of [`NAME_MOST`] bytes.
    #[error("the names are too long")]
    TooLong,
    /// Nobody has given this device the key of the names yet. A device of somebody else has to be awake once.
    #[error("this device does not have the key of the names yet")]
    NoKey,
    /// The servers do not give the names that count now, so this device cannot write down again what stays the same.
    #[error("the servers do not give the names of today")]
    KeptBack,
}

/// Why the newest name of somebody is not shown, although the log says that he has one.
///
/// *Example.* Bob has called his old laptop "Broken, do not use". Somebody has broken into a server and leaves the sealed name out. The entry
/// still says that there is one. So the list shows the number of the laptop, and not "Bob's laptop" as before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoNameNow {
    /// No server has given it yet.
    KeptBack,
    /// It does not open, or it is no name. Whoever has given it has a faulty program.
    Unreadable,
}

/// How somebody or something got the name of an entry.
///
/// *Example.* Two people have to sign for a new administrator, and one of them alone gives a name. So whoever is asked to sign sees more than "Anna
/// Huber": her number, that she is called so since this morning, who has named her, and that she was "Mallory" before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Naming {
    pub about: About,
    /// The place of the entry in the log.
    pub entry: ChainSeq,
    /// When the servers took it.
    pub since: Stamp,
    /// Who signed the order. When somebody else has carried it into the log, it is still the one who gave the name.
    pub by: SignedBy,
    /// `None`: there was no name before, or it could not be shown.
    pub before: Option<Name>,
    pub now: Result<Name, NoNameNow>,
}

/// Sealed names have a length that is a multiple of this one and [`SealedNames`] some bytes more. A server that sees the
/// exact length could tell "Bo" from "Maximilian".
const STEP: usize = 128;

/// Stands behind the names. After it come only zeros.
const END: u8 = 0x80;

impl EntryNames {
    /// Seals the names for the entry with this order. The hash goes into the signed entry, so the names are sealed first
    /// and the entry is made afterwards. Both are kept when the entry can be sent twice: sealed again, the same names have
    /// other bytes.
    ///
    /// # Errors
    ///
    /// See [`NoNames`].
    pub fn seal(
        &self,
        key: &NamesKey,
        order: &Op,
        ent: &mut dyn Entropy,
    ) -> Result<(SealedNames, Hash48), NoNames> {
        let about = order.names_about().ok_or(NoNames::OtherEntry)?;
        match (self, &about) {
            (EntryNames::Person { .. }, About::Member(_))
            | (EntryNames::Device { .. }, About::Device(_))
            | (EntryNames::Group { .. }, About::Group(_)) => {}
            (
                EntryNames::Person { .. } | EntryNames::Device { .. } | EntryNames::Group { .. },
                About::Member(_) | About::Device(_) | About::Group(_),
            ) => return Err(NoNames::OtherEntry),
        }
        let sealed = seal_names(&seal_key(key), key.account(), &about, &self.text()?, ent)?;
        let hash = names_hash(&sealed);
        Ok((SealedNames::new(sealed).ok_or(NoNames::TooLong)?, hash))
    }

    pub(super) fn text(&self) -> Result<Zeroizing<Vec<u8>>, NoNames> {
        let text = encode(&self.to_value(), &Limits::OBJECT).map_err(|_| NoNames::TooLong)?;
        let length = text.len().saturating_add(1).next_multiple_of(STEP);
        let mut padded = Zeroizing::new(Vec::with_capacity(length));
        padded.extend_from_slice(&Zeroizing::new(text));
        padded.push(END);
        padded.resize(length, 0);
        Ok(padded)
    }

    pub(super) fn read(padded: &[u8]) -> Result<EntryNames, BadText> {
        let end = padded.iter().rposition(|byte| *byte != 0);
        let text = end.and_then(|end| {
            let (text, rest) = padded.split_at_checked(end)?;
            (rest.first() == Some(&END)).then_some(text)
        });
        let text = text.ok_or(BadText::NotAllowed)?;
        let value = decode(text, &Limits::OBJECT).map_err(|_| BadText::OtherKind)?;
        EntryNames::from_value(&value)
    }
}

fn seal_key(key: &NamesKey) -> SealKey {
    SealKey::new(key.secret().duplicate())
}

impl Written for Name {
    fn to_value(&self) -> Value {
        Value::Text(self.0.clone())
    }

    fn from_value(value: &Value) -> Result<Self, BadText> {
        let text = value.as_text().ok_or(BadText::OtherKind)?;
        // Only a name as it was written: with a space in front it would be a second form of the same one.
        match Name::new(text) {
            Ok(name) if name.0 == text => Ok(name),
            Ok(_) | Err(_) => Err(BadText::NotAllowed),
        }
    }
}

/// As every optional value of the protocol is written: case 1 for "there is none", case 2 with the value.
fn if_any(name: Option<&Name>) -> Value {
    name.map_or_else(|| case(1, []), |name| case(2, [name.to_value()]))
}

fn read_if_any(value: &Value) -> Result<Option<Name>, BadText> {
    match case_of(value)? {
        (1, rest) => {
            let [] = parts(rest)?;
            Ok(None)
        }
        (2, rest) => {
            let [name] = parts(rest)?;
            Name::from_value(name).map(Some)
        }
        _unknown => Err(BadText::UnknownCase),
    }
}

impl Written for EntryNames {
    fn to_value(&self) -> Value {
        match self {
            EntryNames::Person { name, mail, device } => case(
                1,
                [
                    name.to_value(),
                    if_any(mail.as_ref()),
                    if_any(device.as_ref()),
                ],
            ),
            EntryNames::Device { name } => case(2, [name.to_value()]),
            EntryNames::Group { name } => case(3, [name.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, BadText> {
        match case_of(value)? {
            (1, rest) => {
                let [name, mail, device] = parts(rest)?;
                Ok(EntryNames::Person {
                    name: Name::from_value(name)?,
                    mail: read_if_any(mail)?,
                    device: read_if_any(device)?,
                })
            }
            (2, rest) => {
                let [name] = parts(rest)?;
                Name::from_value(name).map(|name| EntryNames::Device { name })
            }
            (3, rest) => {
                let [name] = parts(rest)?;
                Name::from_value(name).map(|name| EntryNames::Group { name })
            }
            _unknown => Err(BadText::UnknownCase),
        }
    }
}

/// The names of an account, as this device could open them. For whom there is none, the program shows the first digits of
/// the number and never an empty line.
#[derive(Debug, Default)]
pub struct Names {
    key: Option<NamesKey>,
    persons: BTreeMap<MemberId, Name>,
    mails: BTreeMap<MemberId, Name>,
    devices: BTreeMap<DeviceId, Name>,
    groups: BTreeMap<GroupId, Name>,
    /// Every entry that names somebody.
    entries: BTreeMap<ChainSeq, Naming>,
    /// The newest one about each.
    newest: BTreeMap<About, ChainSeq>,
    damaged: Vec<Damaged>,
}

impl Names {
    /// The names in a log, with what the servers have sealed for this person (`wraps`). Without the key among them all names
    /// are missing.
    #[must_use]
    pub fn read(log: &TeamLog, person: &OpensWith, wraps: &[WrappedKey], now: Stamp) -> Names {
        Names::of(log, open_key(log, person, wraps, now))
    }

    /// Reads the names in a log. The newest entry about somebody counts, also when its name cannot be read here.
    #[must_use]
    pub(super) fn of(log: &TeamLog, opened: OpenedKey) -> Names {
        let OpenedKey { key, damaged } = opened;
        let mut names = Names {
            damaged,
            ..Names::default()
        };
        if let Some(key) = &key {
            let (opens, account) = (seal_key(key), log.account());
            for entry in log.entries() {
                // An entry without names says that there is none. Example: an invitation from a device that has no key yet.
                let (Some(about), Some(_), Some(since)) =
                    (entry.op.names_about(), entry.names, log.time_of(entry.seq))
                else {
                    continue;
                };
                let sealed = entry.sealed.as_ref().ok_or(NoNameNow::KeptBack);
                let read = sealed.and_then(|sealed| {
                    let text = open_names(&opens, &account, &about, sealed);
                    let text = text.map_err(|_| NoNameNow::Unreadable)?;
                    EntryNames::read(&text).map_err(|_| NoNameNow::Unreadable)
                });
                names.take(entry, since, about, read);
            }
        }
        Names { key, ..names }
    }

    /// The entry counts whole: what it does not say about somebody is over. So an address that goes is left out of the next entry.
    fn take(
        &mut self,
        entry: &RawEntry,
        since: Stamp,
        about: About,
        read: Result<EntryNames, NoNameNow>,
    ) {
        let before = self.forget(&about);
        let naming = Naming {
            about,
            entry: entry.seq,
            since,
            by: entry.order_in_it().signer,
            before,
            now: read.and_then(|names| self.put(&entry.op, about, names)),
        };
        self.entries.insert(entry.seq, naming);
        self.newest.insert(about, entry.seq);
    }

    /// The name that counted until now.
    fn forget(&mut self, about: &About) -> Option<Name> {
        match about {
            About::Member(member) => {
                self.mails.remove(member);
                self.persons.remove(member)
            }
            About::Device(device) => self.devices.remove(device),
            About::Group(group) => self.groups.remove(group),
        }
    }

    fn put(&mut self, order: &Op, about: About, names: EntryNames) -> Result<Name, NoNameNow> {
        match (names, about) {
            (EntryNames::Person { name, mail, device }, About::Member(member)) => {
                self.persons.insert(member, name.clone());
                self.mails.extend(mail.map(|mail| (member, mail)));
                if let Op::Genesis { device: first, .. } = order {
                    self.devices.extend(device.map(|name| (*first, name)));
                }
                Ok(name)
            }
            (EntryNames::Device { name }, About::Device(device)) => {
                self.devices.insert(device, name.clone());
                Ok(name)
            }
            (EntryNames::Group { name }, About::Group(group)) => {
                self.groups.insert(group, name.clone());
                Ok(name)
            }
            // The device that signed this entry has put a name of another kind beside it.
            (
                EntryNames::Person { .. } | EntryNames::Device { .. } | EntryNames::Group { .. },
                About::Member(_) | About::Device(_) | About::Group(_),
            ) => Err(NoNameNow::Unreadable),
        }
    }

    /// The key, to seal a name for the next entry. `None`: nobody has given it to this person yet. A group is made when it
    /// is there, because a group without a name could not be told from another one.
    #[must_use]
    pub const fn key(&self) -> Option<&NamesKey> {
        self.key.as_ref()
    }

    /// The envelopes that are for this person and give no key of the names. [`keep_names`] tells the servers.
    #[must_use]
    pub fn damaged(&self) -> &[Damaged] {
        &self.damaged
    }

    #[must_use]
    pub fn person(&self, member: &MemberId) -> Option<&Name> {
        self.persons.get(member)
    }

    /// The mail address that stands beside the newest name. At first it is the one to which the invitation went, or the one of whoever
    /// opened the account.
    #[must_use]
    pub fn mail(&self, member: &MemberId) -> Option<&Name> {
        self.mails.get(member)
    }

    #[must_use]
    pub fn device(&self, device: &DeviceId) -> Option<&Name> {
        self.devices.get(device)
    }

    #[must_use]
    pub fn group(&self, group: &GroupId) -> Option<&Name> {
        self.groups.get(group)
    }

    /// Since when somebody has his name, who has given it, and what stood there before. `None`: no entry names him, or this device has no key
    /// ([`Names::key`]). The name of the very first device stands beside the entry about the owner.
    #[must_use]
    pub fn naming(&self, about: &About) -> Option<&Naming> {
        self.named_in(*self.newest.get(about)?)
    }

    /// The same for the entry at this place, for the list of what was changed: "Bob Kurz is Bob Lang now".
    #[must_use]
    pub fn named_in(&self, entry: ChainSeq) -> Option<&Naming> {
        self.entries.get(&entry)
    }

    /// Why somebody has no name here although the log says that he has one. `None`: the name is here, or nobody has given him one, or this
    /// device has no key.
    #[must_use]
    pub fn not_shown(&self, about: &About) -> Option<NoNameNow> {
        match self.naming(about)?.now {
            Ok(_) => None,
            Err(why) => Some(why),
        }
    }
}

/// Asks for the key of the names and reads the names in the log. Without a key all names are missing, and the program
/// asks again later: a device of somebody else has to be awake once.
///
/// # Errors
///
/// The question has no answer.
pub async fn read_names(
    client: &Client,
    log: &TeamLog,
    person: &OpensWith,
    now: Stamp,
) -> Result<Names, NotRead> {
    let wraps = client.wrapped_keys(KeysOf::Owner, Epoch::FIRST).await?;
    Ok(Names::read(log, person, &wraps, now))
}

/// The key of the names, and the envelopes for this person that did not give it.
#[derive(Debug, Default)]
pub(super) struct OpenedKey {
    pub(super) key: Option<NamesKey>,
    pub(super) damaged: Vec<Damaged>,
}

/// The key out of what the servers have for this person. It can be sealed to an older key of hers.
pub(super) fn open_key(
    log: &TeamLog,
    person: &OpensWith,
    wraps: &[WrappedKey],
    now: Stamp,
) -> OpenedKey {
    let mut opened = OpenedKey::default();
    let Some(named) = log.at(now).names_key() else {
        return opened;
    };
    let (account, policy) = (log.account(), Policy::strongest().at(now.as_secs()));
    let ids = person.own_ids();
    for secret in person.own_secrets() {
        let Ok(public) = secret.public() else {
            continue;
        };
        let id = KeyId::of_kem(&public);
        let is_for_it = |wrap: &&WrappedKey| wrap.of == KeyOf::Names && wrap.recipient == id;
        for wrap in wraps.iter().filter(is_for_it) {
            let Ok(envelope) = StrongEnvelope::from_bytes(&policy, wrap.envelope.as_bytes()) else {
                continue;
            };
            match open_names_key(&policy, &envelope, &account, &named, secret) {
                Ok(key) => opened.key = Some(key),
                Err(why) => {
                    let by = *envelope.signer();
                    let damaged = Damaged::new(wrap.at(), by, &why, &ids);
                    opened.damaged.extend(damaged);
                }
            }
        }
    }
    opened
}

/// Seals the key of the names to a person. It goes along with the first change of an account, for the person who opens it.
/// Whoever comes in later gets it in the next round ([`keep_names`]) of any device that has it, and sees numbers until then.
/// No guest gets it.
///
/// # Errors
///
/// No random numbers, or `person` has keys that are none.
pub fn names_key_for(
    key: &NamesKey,
    person: &PublicKeys,
    me: &OwnDevice,
    now: Stamp,
    ent: &mut dyn Entropy,
) -> Result<WrappedKey, NoEntry> {
    let columns = person.columns();
    let to = KemPublic {
        suite: columns.suite(),
        bytes: columns.kem_pub().to_vec(),
    };
    wrapped(key, &to, me, now, ent)
}

fn wrapped(
    key: &NamesKey,
    to: &KemPublic,
    me: &OwnDevice,
    now: Stamp,
    ent: &mut dyn Entropy,
) -> Result<WrappedKey, NoEntry> {
    let (device, keys) = (me.id(), me.strong()?);
    let signer = Signer {
        device: &device,
        keys: &keys,
    };
    let policy = Policy::strongest().at(now.as_secs());
    let envelope = wrap_names_key(&policy, key, to, &signer, ent).map_err(NoKeys::from)?;
    Ok(WrappedKey {
        kind: WrapKind::Names,
        epoch: Epoch::FIRST,
        recipient: KeyId::of_kem(to),
        of: KeyOf::Names,
        envelope: Envelope::new(envelope.to_bytes()).ok_or(TooLong)?,
    })
}

impl TeamJustRead<'_> {
    /// Seals the key of the names to people who do not have it. `missing` is what [`Client::missing_keys`] gave, and that
    /// is the word of a server: the key goes only to somebody who is in the account by the log and is no guest.
    ///
    /// # Errors
    ///
    /// See [`NoNewKey`].
    pub fn names_key_for_others(
        &self,
        key: &NamesKey,
        missing: &[MissingWrap],
        ent: &mut dyn Entropy,
    ) -> Result<Vec<NewWraps>, NoNewKey> {
        let keys = self.keys()?;
        let mut wraps = Vec::new();
        for member in keys.receivers_of_names() {
            // Her newest key can be in the hands of a thief, and then she gets this one with her next.
            let Some(to) = keys.public_key(SealsTo::Member(member)) else {
                continue;
            };
            let misses = MissingWrap {
                kind: WrapKind::Names,
                recipient: KeyId::of_kem(&to),
            };
            if missing.contains(&misses) {
                wraps.push(wrapped(key, &to, self.me, self.now, &mut *ent)?);
            }
        }
        in_parts(wraps)
    }
}

/// Seals the key of the names to whoever misses it, for example a colleague who has a new key since she lost her phone, or
/// this person herself. Before that it tells the servers which envelopes gave none. A program calls it when the team log has new entries, and once a day.
///
/// # Errors
///
/// See [`NotKept`].
pub async fn keep_names(
    client: &Client,
    lists: &TeamJustRead<'_>,
    names: &Names,
    ent: &mut (dyn Entropy + Send),
) -> Result<(), NotKept> {
    let told = tell_damaged(client, names.damaged()).await;
    let Some(key) = names.key() else {
        return Ok(told?);
    };
    let missing = match client.missing_keys(KeyOf::Names, Epoch::FIRST).await {
        Ok(missing) => missing.to_check(),
        // The server knows of a newer log, in which this person has no claim to the key.
        Err(NotDone::Refused(_)) => return Ok(told?),
        Err(why) => return Err(why.into()),
    };
    for part in lists.names_key_for_others(key, &missing, ent)? {
        client.add_keys(&part).await?;
    }
    Ok(told?)
}
