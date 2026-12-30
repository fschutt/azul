//! What may be deleted from the storage.

use std::fmt;

use azlin_content::pack::pack_id;
use azlin_seams::SpaceId;
use azlin_sync_node::{Order, SignedRecord, What};
use azlin_wire::{
    ids::{Named, ObjectName},
    limits::NAMES_MOST,
};

use crate::{head::Base, stored::Stored};

/// What became of the content of the objects that go.
#[derive(Clone, Copy, Debug)]
pub enum Instead<'a> {
    /// No file and no older state that the space keeps needs anything of them.
    NothingWasNeeded,
    /// What was still needed was written again, into these packs.
    WrittenAgain(&'a [Stored]),
}

/// Objects that nobody needs any more, as a device has worked it out. [`Client::delete`] takes nothing
/// else, together with the signed order for just these ([`Unneeded::ordered`]).
///
/// It is made from the head that this device has accepted, or from the files that it has taken out of a file
/// request, and never from a list of the storage. A list can lack a pack, and then the device would take the
/// files in it for gone:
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
        if base.entry().is_none() {
            return Err(StillNeeded::NoHead);
        }
        Unneeded::of(base.space(), objects, instead)
    }

    /// Files that came in through a file request and lie there. They need no head: such a file is in no state of the space. `instead` are the
    /// packs into which this device has taken their content, or [`Instead::NothingWasNeeded`] when a person throws them away.
    ///
    /// Example: a mail lies in the request of a mailbox. The device writes it into the mailbox, waits until that pack is [`Stored`], and
    /// only then has the file of the request deleted.
    ///
    /// # Errors
    ///
    /// Nothing is deleted then: as for [`Unneeded::after`], or one of the objects is no file of a request.
    pub fn taken_in(
        space: SpaceId,
        objects: Vec<Named>,
        instead: Instead<'_>,
    ) -> Result<Unneeded, StillNeeded> {
        let is_other = |object: &&Named| match object.name {
            ObjectName::Drop { .. } => false,
            ObjectName::Pack { .. } | ObjectName::Repository { .. } => true,
        };
        if let Some(object) = objects.iter().find(is_other) {
            return Err(StillNeeded::NoFileOfARequest {
                name: object.name.clone(),
            });
        }
        Unneeded::of(space, objects, instead)
    }

    fn of(
        space: SpaceId,
        mut objects: Vec<Named>,
        instead: Instead<'_>,
    ) -> Result<Unneeded, StillNeeded> {
        // In the order of a signed order: by their names, each one once.
        objects.sort();
        objects.dedup();
        if objects.is_empty() || objects.len() > NAMES_MOST as usize {
            return Err(StillNeeded::Count {
                count: objects.len(),
            });
        }
        // One name with two hashes. The object has one of them, and nobody knows here which.
        if let Some([_, object]) = objects
            .array_windows::<2>()
            .find(|[one, next]| one.name == next.name)
        {
            return Err(StillNeeded::OtherHash {
                name: object.name.clone(),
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
                let goes_too =
                    |pack: &Stored| objects.iter().any(|object| object.name == *pack.name());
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

    /// In the order of their names.
    #[must_use]
    pub fn objects(&self) -> &[Named] {
        &self.objects
    }

    /// What the person signs to have them deleted: a record of the log of orders with this in it.
    #[must_use]
    pub fn order(&self) -> Order {
        Order::Delete {
            names: self.objects.clone(),
        }
    }

    /// Puts the signed order beside them. It has to name the same objects with the same hashes, and no other: what stands in the log
    /// later is what was deleted.
    ///
    /// # Errors
    ///
    /// The order is about something else.
    pub fn ordered(self, order: SignedRecord) -> Result<DeleteOrder, OtherOrder> {
        let text = order.text();
        if text.space == self.space && text.what == What::Order(self.order()) {
            Ok(DeleteOrder {
                unneeded: self,
                order,
            })
        } else {
            Err(OtherOrder)
        }
    }
}

/// Objects that nobody needs any more, and the signed order that says who has them deleted. [`Unneeded::ordered`] makes it.
///
/// ```compile_fail,E0451
/// // Nobody writes it by hand.
/// use azlin_client::{DeleteOrder, Unneeded};
/// fn by_hand(unneeded: Unneeded, order: azlin_sync_node::SignedRecord) -> DeleteOrder {
///     DeleteOrder { unneeded, order }
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteOrder {
    unneeded: Unneeded,
    order: SignedRecord,
}

impl DeleteOrder {
    #[must_use]
    pub const fn unneeded(&self) -> &Unneeded {
        &self.unneeded
    }

    /// The record as it goes to the storage.
    #[must_use]
    pub const fn record(&self) -> &SignedRecord {
        &self.order
    }
}

/// The signed order names other objects, or another space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the signed order is not about these objects")]
pub struct OtherOrder;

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
    /// Only a file of a request goes without a head.
    NoFileOfARequest { name: ObjectName },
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
            StillNeeded::NoFileOfARequest { name } => {
                write!(out, "{name:?} is no file of a request")
            }
        }
    }
}

impl std::error::Error for StillNeeded {}
