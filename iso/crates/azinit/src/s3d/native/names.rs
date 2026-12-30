//! Where the objects of an account lie in the store, and the way back from there.
//!
//! ```text
//!  bucket  <account, 32 digits>
//!  key     s/<space>/p/<2 digits>/<32 digits>      a pack
//!          s/<space>/.azlin/meta/<name>            a part of the repository
//!          s/<space>/.azlin/drop/<request>/<drop>  a file that came in through a file request
//!          s/<space>/.azlin/head                   the head
//! ```
//!
//! A key is made here and nowhere else, and only out of ids and names that were checked when they were read.
//! No text of a client reaches the store in another way. The head lies beside `meta/` and not in it: no name
//! that a client can write leads there, so nobody replaces a head without saying which one he expects.

use azlin_content::pack::storage_key;
use azlin_content::PackId;
use azlin_regbase::{AccountId, SpaceId};
use azlin_wire::ids::{DropId, ObjectName, RepositoryName, RequestId};
use azlin_wire::verbs::ObjectClass;

use super::account::Writes;

/// The bucket of an account.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Bucket(String);

impl Bucket {
    #[must_use]
    pub fn of(account: &AccountId) -> Bucket {
        Bucket(account.to_string())
    }

    /// The bucket with this name. `None`: it is not one of an account.
    #[must_use]
    pub fn parse(name: &str) -> Option<Bucket> {
        let account: AccountId = name.parse().ok()?;
        Some(Bucket::of(&account))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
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
    pub fn head(account: &AccountId, space: &SpaceId) -> Place {
        Place::head_in(&Bucket::of(account), space)
    }

    #[must_use]
    pub fn head_in(bucket: &Bucket, space: &SpaceId) -> Place {
        Place {
            bucket: bucket.clone(),
            key: format!("s/{space}/.azlin/head"),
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
        ObjectClass::Pack => format!("s/{space}/p/"),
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
            ObjectClass::Pack => {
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

/// What lies at a place of the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lies {
    Head,
    Object(ObjectName),
}

impl Lies {
    #[must_use]
    pub const fn writes(&self) -> Writes {
        match self {
            Lies::Head => Writes::Index,
            Lies::Object(name) => Writes::of(name.class()),
        }
    }
}

/// What lies under a key of a bucket, for whoever has only these two, as the leader of the metadata group.
/// `None`: this protocol puts nothing there. The old door could still have something there: in its buckets the
/// entries begin with `.azlin/meta/`, without a space before it.
#[must_use]
pub fn what_lies_at(bucket: &str, key: &str) -> Option<Lies> {
    let account: AccountId = bucket.parse().ok()?;
    let (space, _) = key.strip_prefix("s/")?.split_once('/')?;
    let space: SpaceId = space.parse().ok()?;
    if Place::head(&account, &space).key() == key {
        return Some(Lies::Head);
    }
    let classes = [
        ObjectClass::Pack,
        ObjectClass::Repository,
        ObjectClass::Drop,
    ];
    let name = classes
        .into_iter()
        .find_map(|class| Shelf::of(&account, &space, class).name(key));
    name.map(Lies::Object)
}

fn sixteen(digits: &str) -> Option<[u8; 16]> {
    azlin_proto::hex_decode(digits)?.try_into().ok()
}

#[cfg(test)]
#[path = "names_test.rs"]
mod tests;
