//! The name of an object of a space ([`ObjectName`]), and the name together with the hash of the
//! bytes that are meant ([`Named`]).

use core::fmt;

use azlin_cbor::Value;
use azlin_content::{PackId, PackName};

use crate::{
    ids::{DropId, RequestId},
    written::{case, case_of, fields, group, parts, NotRead, Written},
};

/// The name of an object of a space's repository, `log/00000000000000a7-3f9c`: one to four parts
/// between slashes, each of lower case letters, digits, `.`, `_` and `-`, and each beginning with a
/// letter or a digit.
///
/// It comes from a stranger, so it can say nothing else: no `..`, no slash at an end, no capital
/// letter that a Mac would take for the small one. It is a key in a database. There is no way from
/// here to a path; a program that keeps such objects as files makes one with
/// `azlin_beneath::Rel::parse`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RepositoryName(String);

/// Why a text is no [`RepositoryName`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoName {
    /// The text is empty or too long.
    #[error("it is empty or has more than 160 bytes")]
    Length,
    /// Too many slashes.
    #[error("it has more than four parts")]
    Parts,
    /// `..`, a slash at an end, a hidden file.
    #[error("a part is empty or does not begin with a small letter or a digit")]
    Begin,
    /// A capital letter, a space, a backslash.
    #[error(
        "it has something else than small letters, digits, `.`, `_` and `-` between its slashes"
    )]
    Sign,
}

impl RepositoryName {
    /// The most bytes of a name.
    pub const MOST: usize = 160;

    /// The most parts between slashes.
    pub const PARTS: usize = 4;

    /// The name that this text is.
    ///
    /// # Errors
    ///
    /// The first rule that the text breaks.
    pub fn parse(text: &str) -> Result<RepositoryName, NoName> {
        if text.is_empty() || text.len() > Self::MOST {
            return Err(NoName::Length);
        }
        let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
        for (at, part) in text.split('/').enumerate() {
            if at >= Self::PARTS {
                return Err(NoName::Parts);
            }
            if !part.bytes().next().is_some_and(plain) {
                return Err(NoName::Begin);
            }
            if !part
                .bytes()
                .all(|byte| plain(byte) || b"._-".contains(&byte))
            {
                return Err(NoName::Sign);
            }
        }
        Ok(RepositoryName(text.to_string()))
    }

    /// The text of the name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RepositoryName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Written for RepositoryName {
    fn to_value(&self) -> Value {
        Value::Text(self.0.clone())
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let text = value.as_text().ok_or(NotRead::OtherKind)?;
        RepositoryName::parse(text).map_err(|_| NotRead::NotAllowed)
    }
}

/// Which object of a space.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObjectName {
    /// A pack with the pieces of files.
    Pack {
        /// Its id, which is made from the hash of its bytes.
        id: PackId,
    },
    /// A part of the repository: an entry of its log, a checkpoint.
    Repository {
        /// Its name.
        name: RepositoryName,
    },
    /// A file that came in through a file request, as its sender sealed it. `request_upload` makes it
    /// and never `pack_commit`.
    Drop {
        /// The file request.
        request: RequestId,
        /// The file.
        drop: DropId,
    },
}

/// The kinds of objects of a space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObjectClass {
    /// Packs.
    Pack,
    /// Parts of the repository.
    Repository,
    /// Files that came in through a file request.
    Drop,
    /// Packs with older records of a conversation. A member who may write in the conversation can make
    /// one, also when he may not write files. Its name is the name of a pack.
    Records,
}

impl ObjectClass {
    /// Every kind.
    pub const ALL: &'static [ObjectClass] = &[
        ObjectClass::Pack,
        ObjectClass::Repository,
        ObjectClass::Drop,
        ObjectClass::Records,
    ];
}

impl Written for ObjectClass {
    fn to_value(&self) -> Value {
        Value::Uint(match self {
            ObjectClass::Pack => 1,
            ObjectClass::Repository => 2,
            ObjectClass::Drop => 3,
            ObjectClass::Records => 4,
        })
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match value.as_uint().ok_or(NotRead::OtherKind)? {
            1 => Ok(ObjectClass::Pack),
            2 => Ok(ObjectClass::Repository),
            3 => Ok(ObjectClass::Drop),
            4 => Ok(ObjectClass::Records),
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl ObjectName {
    /// What kind of object has this name. A pack with records has the name of a pack, so the answer is
    /// [`ObjectClass::Pack`] for it.
    #[must_use]
    pub const fn class(&self) -> ObjectClass {
        match self {
            ObjectName::Pack { .. } => ObjectClass::Pack,
            ObjectName::Repository { .. } => ObjectClass::Repository,
            ObjectName::Drop { .. } => ObjectClass::Drop,
        }
    }
}

impl Written for ObjectName {
    fn to_value(&self) -> Value {
        match self {
            ObjectName::Pack { id } => case(1, [id.to_value()]),
            ObjectName::Repository { name } => case(2, [name.to_value()]),
            ObjectName::Drop { request, drop } => case(3, [request.to_value(), drop.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [id] = parts(rest)?;
                Ok(ObjectName::Pack {
                    id: Written::from_value(id)?,
                })
            }
            (2, rest) => {
                let [name] = parts(rest)?;
                Ok(ObjectName::Repository {
                    name: Written::from_value(name)?,
                })
            }
            (3, rest) => {
                let [request, drop] = parts(rest)?;
                Ok(ObjectName::Drop {
                    request: Written::from_value(request)?,
                    drop: Written::from_value(drop)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

/// An object, and which bytes of it. An order to delete names both: when somebody has written the
/// object again in the meantime, the hash is another one, and the new object stays.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Named {
    /// Which object.
    pub name: ObjectName,
    /// The BLAKE3 hash of its bytes, the one with which it was sent. The first half of it is the id
    /// of a pack.
    pub hash: PackName,
}

impl Written for Named {
    fn to_value(&self) -> Value {
        group([self.name.to_value(), self.hash.to_value()])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [name, hash] = fields(value)?;
        Ok(Named {
            name: Written::from_value(name)?,
            hash: Written::from_value(hash)?,
        })
    }
}
