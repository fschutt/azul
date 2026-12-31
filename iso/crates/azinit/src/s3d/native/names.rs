//! Where the objects of an account lie in the store, and the way back from there.
//!
//! ```text
//!  bucket  <account, 32 digits>
//!  key     s/<space>/p/<2 digits>/<32 digits>      a pack
//!          s/<space>/.azlin/meta/<name>            a part of the repository
//!          s/<space>/.azlin/drop/<request>/<drop>  a file that came in through a file request
//! ```
//!
//! A key is made here and nowhere else, and only out of ids and names that were checked when they were read.
//! No text of a client reaches the store in another way. The head of a space is no object: it is a row of the
//! registry, beside the list of what it needs.

use azlin_content::pack::storage_key;
use azlin_content::PackId;
use azlin_regbase::{AccountId, SpaceId};
use azlin_wire::ids::{DropId, ObjectName, RepositoryName, RequestId};
use azlin_wire::verbs::ObjectClass;

/// The bucket of an account.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Bucket {
    account: AccountId,
    name: String,
}

impl Bucket {
    #[must_use]
    pub fn of(account: &AccountId) -> Bucket {
        Bucket {
            account: *account,
            name: account.to_string(),
        }
    }

    /// The bucket with this name. `None`: it is not one of an account.
    #[must_use]
    pub fn parse(name: &str) -> Option<Bucket> {
        let account: AccountId = name.parse().ok()?;
        Some(Bucket::of(&account))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub const fn account(&self) -> &AccountId {
        &self.account
    }
}

/// Where one object lies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    bucket: Bucket,
    key: String,
}

impl Place {
    #[must_use]
    pub fn object(account: &AccountId, space: &SpaceId, name: &ObjectName) -> Place {
        Place::object_in(&Bucket::of(account), space, name)
    }

    #[must_use]
    pub fn object_in(bucket: &Bucket, space: &SpaceId, name: &ObjectName) -> Place {
        Place {
            bucket: bucket.clone(),
            key: key_of(space, name),
        }
    }

    #[must_use]
    pub const fn bucket(&self) -> &Bucket {
        &self.bucket
    }

    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }
}

fn key_of(space: &SpaceId, name: &ObjectName) -> String {
    match name {
        ObjectName::Pack { id } => storage_key(space, id),
        ObjectName::Repository { name } => {
            format!("{}{name}", before(space, ObjectClass::Repository))
        }
        ObjectName::Drop { request, drop } => {
            format!("{}{request}/{drop}", before(space, ObjectClass::Drop))
        }
    }
}

/// What the keys of all objects of one kind in a space begin with.
fn before(space: &SpaceId, class: ObjectClass) -> String {
    match class {
        // a pack with the records of a conversation has the name of a pack; its mark says that it is one
        ObjectClass::Pack | ObjectClass::Records => format!("s/{space}/p/"),
        ObjectClass::Repository => format!("s/{space}/.azlin/meta/"),
        ObjectClass::Drop => format!("s/{space}/.azlin/drop/"),
    }
}

/// All objects of one kind in one space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shelf {
    bucket: Bucket,
    space: SpaceId,
    class: ObjectClass,
    prefix: String,
}

impl Shelf {
    #[must_use]
    pub fn of(account: &AccountId, space: &SpaceId, class: ObjectClass) -> Shelf {
        Shelf::in_bucket(&Bucket::of(account), space, class)
    }

    #[must_use]
    pub fn in_bucket(bucket: &Bucket, space: &SpaceId, class: ObjectClass) -> Shelf {
        Shelf {
            bucket: bucket.clone(),
            space: *space,
            class,
            prefix: before(space, class),
        }
    }

    #[must_use]
    pub const fn bucket(&self) -> &Bucket {
        &self.bucket
    }

    #[must_use]
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// The key of an object of this shelf.
    #[must_use]
    pub fn key(&self, name: &ObjectName) -> String {
        key_of(&self.space, name)
    }

    /// The name of the object that lies under `key`. `None`: this protocol did not put it there, for
    /// example because its name has a capital letter.
    #[must_use]
    pub fn name(&self, key: &str) -> Option<ObjectName> {
        let rest = key.strip_prefix(self.prefix.as_str())?;
        let name = match self.class {
            ObjectClass::Pack | ObjectClass::Records => {
                let (_, id) = rest.split_once('/')?;
                let id: PackId = id.parse().ok()?;
                ObjectName::Pack { id }
            }
            ObjectClass::Repository => {
                let name = RepositoryName::parse(rest).ok()?;
                ObjectName::Repository { name }
            }
            ObjectClass::Drop => {
                let (request, drop) = rest.split_once('/')?;
                ObjectName::Drop {
                    request: RequestId::from_bytes(sixteen(request)?),
                    drop: DropId::from_bytes(sixteen(drop)?),
                }
            }
        };
        // one object has one key: `p/00/abab..` is not the place of the pack `abab..`
        (key_of(&self.space, &name) == key).then_some(name)
    }
}

/// An object, for whoever has only its bucket and its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lies {
    pub account: AccountId,
    pub space: SpaceId,
    pub name: ObjectName,
}

/// What lies under a key of a bucket. See [`where_lies`].
#[must_use]
pub fn what_lies_at(bucket: &str, key: &str) -> Option<ObjectName> {
    where_lies(bucket, key).map(|lies| lies.name)
}

/// The object under a key of a bucket, for whoever has only these two, as the leader of the metadata group.
/// `None`: this protocol puts nothing there. The old door could still have something there: in its buckets the
/// entries begin with `.azlin/meta/`, without a space before it.
#[must_use]
pub fn where_lies(bucket: &str, key: &str) -> Option<Lies> {
    let account: AccountId = bucket.parse().ok()?;
    let (space, _) = key.strip_prefix("s/")?.split_once('/')?;
    let space: SpaceId = space.parse().ok()?;
    let classes = [
        ObjectClass::Pack,
        ObjectClass::Repository,
        ObjectClass::Drop,
    ];
    let mut names = classes
        .into_iter()
        .filter_map(|class| Shelf::of(&account, &space, class).name(key));
    let name = names.next()?;
    Some(Lies {
        account,
        space,
        name,
    })
}

fn sixteen(digits: &str) -> Option<[u8; 16]> {
    azlin_proto::hex_decode(digits)?.try_into().ok()
}

#[cfg(test)]
#[path = "names_test.rs"]
mod tests;
