//! What a task is called: `WEB-123`, and the link that opens it.
//!
//! The number of a task never changes and is never used again. Two teams can both have a project WEB, so a link names the project by its
//! id as well, and it carries a short tag of the task itself: should a number ever have been given twice (see [`crate::book`]), the link still
//! leads to the task that it was copied from.

use std::fmt;

use serde::{Deserialize, Serialize};

/// The highest number of a task.
pub const MAX_NUMBER: u64 = 999_999_999;
/// The longest key of a project.
pub const MAX_KEY: usize = 10;
/// What the links of AzTasks begin with.
pub const LINK: &str = "azlin://tasks/";

/// Random numbers, from the caller: ids are drawn from it.
pub trait Dice {
    /// 64 random bits.
    fn roll(&mut self) -> u64;
}

/// An id that is written as hexadecimal digits.
macro_rules! hex_id {
    ($(#[$doc:meta])* $name:ident, $of:ty, $digits:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(pub $of);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!("{:0", $digits, "x}"), self.0)
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> String {
                id.to_string()
            }
        }

        impl TryFrom<String> for $name {
            type Error = BadId;

            fn try_from(text: String) -> Result<Self, BadId> {
                Self::read(&text)
            }
        }

        impl $name {
            /// Reads what `Display` writes.
            ///
            /// # Errors
            ///
            /// The text has another length, or something else than the digits 0 to 9 and a to f.
            pub fn read(text: &str) -> Result<Self, BadId> {
                let is_digit = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
                if text.len() != $digits || !text.bytes().all(is_digit) {
                    return Err(BadId);
                }
                <$of>::from_str_radix(text, 16).map($name).map_err(|_| BadId)
            }
        }
    };
}

/// A text that is no id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadId;

impl fmt::Display for BadId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not an id")
    }
}

impl std::error::Error for BadId {}

hex_id!(
    /// A task, a sprint, a comment: 128 random bits. The task keeps it for life, whatever its number is.
    Uid,
    u128,
    32
);
hex_id!(
    /// A project: 64 random bits.
    ProjectId,
    u64,
    16
);
hex_id!(
    /// One device in one project, as the changes name it. A device that finds itself in another place (a backup, a copy) draws a new one.
    DeviceTag,
    u64,
    16
);
hex_id!(
    /// The first eight digits of a [`Uid`], in a link.
    Tag,
    u32,
    8
);

impl Uid {
    /// A new one.
    pub fn draw(dice: &mut dyn Dice) -> Uid {
        Uid((u128::from(dice.roll()) << 64) | u128::from(dice.roll()))
    }

    /// Its tag.
    #[must_use]
    pub fn tag(self) -> Tag {
        Tag(u32::try_from(self.0 >> 96).unwrap_or(u32::MAX))
    }
}

impl ProjectId {
    /// A new one.
    pub fn draw(dice: &mut dyn Dice) -> ProjectId {
        ProjectId(dice.roll())
    }
}

impl DeviceTag {
    /// A new one.
    pub fn draw(dice: &mut dyn Dice) -> DeviceTag {
        DeviceTag(dice.roll())
    }
}

/// The key of a project: `WEB`. Two to ten letters, digits and `_`, a letter first, as Jira has them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Key(String);

/// Why a text is no key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadKey {
    /// Fewer than two characters.
    TooShort,
    /// More than [`MAX_KEY`].
    TooLong,
    /// It does not begin with a letter.
    NoLetterFirst,
    /// Something else than letters, digits and `_`.
    OtherCharacter,
}

impl fmt::Display for BadKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BadKey::TooShort => "a key has two characters at least",
            BadKey::TooLong => "a key has ten characters at most",
            BadKey::NoLetterFirst => "a key begins with a letter",
            BadKey::OtherCharacter => "a key has only letters, digits and _",
        })
    }
}

impl std::error::Error for BadKey {}

impl Key {
    /// Reads a key, in small letters too.
    ///
    /// # Errors
    ///
    /// The text is no key.
    pub fn read(text: &str) -> Result<Key, BadKey> {
        let text = text.trim().to_ascii_uppercase();
        if !text.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') {
            return Err(BadKey::OtherCharacter);
        }
        match (text.len(), text.bytes().next()) {
            (0 | 1, _) => Err(BadKey::TooShort),
            (n, _) if n > MAX_KEY => Err(BadKey::TooLong),
            (_, Some(first)) if first.is_ascii_uppercase() => Ok(Key(text)),
            _ => Err(BadKey::NoLetterFirst),
        }
    }

    /// The key as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A key for a project called `name` that none of `taken` has: the first letters of its words, or of the one word it has.
    /// `None` when the name has no letters that a key can have.
    #[must_use]
    pub fn suggest(name: &str, taken: &[Key]) -> Option<Key> {
        let words: Vec<String> = name
            .split(|c: char| !c.is_alphanumeric())
            .map(|word| word.chars().filter_map(plain).collect::<String>())
            .filter(|word: &String| !word.is_empty())
            .collect();
        let stem: String = match words.as_slice() {
            [] => return None,
            [word] => word.chars().take(4).collect(),
            many => many.iter().filter_map(|word| word.chars().next()).take(4).collect(),
        };
        let stem = if stem.len() < 2 { format!("{stem}{stem}") } else { stem };
        let free = |key: &Key| !taken.contains(key);
        let first = Key::read(&stem).ok()?;
        if free(&first) {
            return Some(first);
        }
        (2..1000u32).filter_map(|n| Key::read(&format!("{stem}{n}")).ok()).find(free)
    }
}

/// A letter as a key has it: `ä` is `A`. `None` for what a key cannot have.
fn plain(c: char) -> Option<char> {
    match c {
        'ä' | 'Ä' | 'á' | 'à' | 'â' | 'å' | 'Á' | 'À' | 'Â' | 'Å' => Some('A'),
        'ö' | 'Ö' | 'ó' | 'ò' | 'ô' | 'ø' | 'Ó' | 'Ò' | 'Ô' | 'Ø' => Some('O'),
        'ü' | 'Ü' | 'ú' | 'ù' | 'û' | 'Ú' | 'Ù' | 'Û' => Some('U'),
        'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => Some('E'),
        'ß' => Some('S'),
        c if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase()),
        _ => None,
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<Key> for String {
    fn from(key: Key) -> String {
        key.0
    }
}

impl TryFrom<String> for Key {
    type Error = BadKey;

    fn try_from(text: String) -> Result<Key, BadKey> {
        Key::read(&text)
    }
}

/// The id of a task as people say it: `WEB-123`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Address {
    /// The key of the project.
    pub key: Key,
    /// The number in it, from 1.
    pub number: u64,
}

impl Address {
    /// Reads `WEB-123`, `web-123` and `WEB 123`.
    ///
    /// # Errors
    ///
    /// The text is no id of a task.
    pub fn read(text: &str) -> Result<Address, BadId> {
        let text = text.trim();
        let (key, number) = text.rsplit_once(['-', ' ']).ok_or(BadId)?;
        if number.is_empty() || number.len() > 12 || !number.bytes().all(|b| b.is_ascii_digit()) {
            return Err(BadId);
        }
        let key = Key::read(key).map_err(|_| BadId)?;
        let number: u64 = number.parse().map_err(|_| BadId)?;
        if number == 0 || number > MAX_NUMBER {
            return Err(BadId);
        }
        Ok(Address { key, number })
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.key, self.number)
    }
}

impl From<Address> for String {
    fn from(address: Address) -> String {
        address.to_string()
    }
}

impl TryFrom<String> for Address {
    type Error = BadId;

    fn try_from(text: String) -> Result<Address, BadId> {
        Address::read(&text)
    }
}

/// A task in any project: where it is, and what it is called there.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Far {
    /// The project.
    pub project: ProjectId,
    /// The id in it.
    pub address: Address,
}

/// A link to a task: `azlin://tasks/<project>/WEB-123?t=<tag>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Where the task was when the link was copied.
    pub to: Far,
    /// Which task it is. A link that somebody typed has none.
    pub tag: Option<Tag>,
}

impl fmt::Display for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{LINK}{}/{}", self.to.project, self.to.address)?;
        match self.tag {
            Some(tag) => write!(f, "?t={tag}"),
            None => Ok(()),
        }
    }
}

impl Link {
    /// Reads a link.
    ///
    /// # Errors
    ///
    /// The text is no link to a task.
    pub fn read(text: &str) -> Result<Link, BadId> {
        let rest = text.trim().strip_prefix(LINK).ok_or(BadId)?;
        let (path, query) = rest.split_once('?').map_or((rest, None), |(path, query)| (path, Some(query)));
        let (project, address) = path.trim_end_matches('/').split_once('/').ok_or(BadId)?;
        let tag = query.and_then(|query| query.split('&').find_map(|part| part.strip_prefix("t="))).map(Tag::read).transpose()?;
        Ok(Link { to: Far { project: ProjectId::read(project)?, address: Address::read(address)? }, tag })
    }
}

#[cfg(test)]
#[path = "ids_test.rs"]
mod tests;
