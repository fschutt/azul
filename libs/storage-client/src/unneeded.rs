//! What may be deleted from the storage.

use std::fmt;

use azlin_content::{pack::pack_id, PackName};
use azlin_seams::SpaceId;
use azlin_wire::{ids::ObjectName, limits::NAMES_MOST};

use crate::{head::Base, stored::Stored};

/// An object by its name and the hash of its bytes. A name in the repository can stand for other bytes
/// tomorrow, and then the order to delete is not about those.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Named {
    pub name: ObjectName,
    pub hash: PackName,
}

/// What became of the content of the objects that go.
#[derive(Clone, Copy, Debug)]
pub enum Instead<'a> {
    /// No file and no older state that the space keeps needs anything of them.
    NothingWasNeeded,
    /// What was still needed was written again, into these packs.
    WrittenAgain(&'a [Stored]),
}

/// Objects that nobody needs any more, as a device has worked it out. [`Client::delete`] takes nothing
/// else.
///
/// It is made from the head that this device has accepted, and never from a list of the storage. A list
/// can lack a pack, and then the device would take the files in it for gone:
///
/// ```compile_fail,E0308
/// use azlin_client::{Claimed, Client, Page};
/// async fn tidies_up(client: &Client, told: &Claimed<Page>) {
///     let _ = client.delete(told).await;
/// }
/// ```
///
/// Whether they really are free the storage judges once more. It knows which heads and links need an
/// object, also those that came after the head from which this was worked out.
///
/// [`Client::delete`]: crate::Client::delete
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unneeded {
    space: SpaceId,
    objects: Vec<Named>,
}

impl Unneeded {
    /// `base` is the newest head that this device has accepted, and `objects` is what its files do not
    /// need any more, at most 1,000 of them.
    ///
    /// # Errors
    ///
    /// Nothing is deleted then, and the reason is a fault of the caller, or the space has no head: a
    /// device that knows no state of a space cannot know what is not needed there.
    pub fn after(
        base: &Base,
        objects: Vec<Named>,
        instead: Instead<'_>,
    ) -> Result<Unneeded, StillNeeded> {
        let space = base.space();
        if base.entry().is_none() {
            return Err(StillNeeded::NoHead);
        }
        if objects.is_empty() || objects.len() > NAMES_MOST as usize {
            return Err(StillNeeded::Count {
                count: objects.len(),
            });
        }
        let is_another = |object: &&Named| match &object.name {
            ObjectName::Pack { id } => pack_id(&object.hash) != *id,
            ObjectName::Repository { .. } | ObjectName::Drop { .. } => false,
        };
        if let Some(object) = objects.iter().find(is_another) {
            return Err(StillNeeded::OtherHash {
                name: object.name.clone(),
            });
        }
        match instead {
            Instead::NothingWasNeeded => {}
            Instead::WrittenAgain(packs) => {
                if packs.is_empty() || packs.iter().any(|pack| pack.space() != space) {
                    return Err(StillNeeded::NotInThisSpace);
                }
                let goes_too = |pack: &Stored| {
                    let id = pack.pack();
                    let name = ObjectName::Pack { id };
                    objects.iter().any(|object| object.name == name)
                };
                if packs.iter().any(goes_too) {
                    return Err(StillNeeded::TheNewOne);
                }
            }
        }
        Ok(Unneeded { space, objects })
    }

    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    #[must_use]
    pub fn objects(&self) -> &[Named] {
        &self.objects
    }
}

/// Why nothing may be deleted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StillNeeded {
    /// The space has no head, or none that this device has accepted.
    NoHead,
    /// One order names 1 to 1,000 objects.
    Count { count: usize },
    /// The hash belongs to another pack than the name.
    OtherHash { name: ObjectName },
    /// The packs that the content was written into are not in this space, or there is none.
    NotInThisSpace,
    /// A pack that the content was written into would be deleted with the old ones.
    TheNewOne,
}

impl fmt::Display for StillNeeded {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StillNeeded::NoHead => {
                out.write_str("this device knows no state of the space, so nothing is deleted")
            }
            StillNeeded::Count { count } => write!(
                out,
                "one order deletes 1 to {NAMES_MOST} objects, and this one names {count}"
            ),
            StillNeeded::OtherHash { name } => {
                write!(out, "the hash is not the one of {name:?}")
            }
            StillNeeded::NotInThisSpace => {
                out.write_str("the new packs are not stored in this space")
            }
            StillNeeded::TheNewOne => {
                out.write_str("a pack that is needed now would be deleted with the old ones")
            }
        }
    }
}

impl std::error::Error for StillNeeded {}
