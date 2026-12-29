//! The work behind the orders.

#[cfg(test)]
mod bed;
mod content;
mod disks;
mod image;
pub mod system;
mod table;
mod write;

use std::{
    collections::BTreeSet,
    fs::File,
    io,
    path::{Path, PathBuf},
};

use azlin_known::Read;
use azlin_orders::{
    server::{
        Again, Attachment, Carried, CarriedBy, Content as FileContent, Desk, FileOf, NotAgain,
        Place, Right, Work,
    },
    Digest, Left, OsRng, Zeroizing,
};
use azlin_proto::node_toml::labels::{DataLabel, DATA_START_SECTOR, META};
use serde::{Deserialize, Serialize};

use self::{
    disks::{Found, Machine},
    image::Image,
    system::System,
    table::{Data, NoTable, SECTOR},
};
use crate::{
    Array, Content, DiskId, Done, Holds, Kind, No, OldNode, Order, Rest, RestNo, RestartNo, Seen,
    Serial, SignedImage, Unusable, Use,
};

/// Which image is on the disk, whole and compared. It lies beside the record of the orders, and is gone with the rescue system.
const NOTE: &str = "/var/lib/azlin-setup/written";

/// The program. A test gives it another system, folders of its own and its own key.
pub struct Setup {
    pub system: Box<dyn System>,
    /// `/` on a server.
    pub top: PathBuf,
    /// The keys that sign a release.
    pub keys: Vec<String>,
}

impl Setup {
    /// On the server that this process runs on, with the keys that this build holds.
    #[must_use]
    pub fn here() -> Setup {
        let keys = option_env!("AZLIN_RELEASE_PUBKEY")
            .unwrap_or("")
            .split(',')
            .map(|key| key.trim().to_string())
            .filter(|key| !key.is_empty())
            .collect();
        let keys = if cfg!(feature = "trial") {
            keys
        } else {
            azlin_proto::relkey::release_only(keys)
        };
        Setup {
            system: Box::new(system::Real),
            top: PathBuf::from("/"),
            keys,
        }
    }
}

/// None of the orders waits for a yes, so nothing goes back by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum After {
    Nothing,
}

impl Again for Setup {
    type Again = After;

    fn again(&mut self, what: &After, _place: &Place) -> Result<(), NotAgain> {
        match what {
            After::Nothing => Ok(()),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    image: Digest,
}

/// How an order ends that does not reach its end.
enum Ends {
    /// Before anything was changed.
    No(No),
    /// On the way.
    Stopped(No),
    /// It is done, and nobody can say whether it holds.
    NotSeen,
}

impl From<No> for Ends {
    fn from(no: No) -> Ends {
        Ends::No(no)
    }
}

impl From<Unusable> for Ends {
    fn from(why: Unusable) -> Ends {
        Ends::Stopped(No::Unusable(why))
    }
}

impl From<NoTable> for Ends {
    fn from(why: NoTable) -> Ends {
        Ends::No(match why {
            NoTable::ImageTooLong => No::Image(crate::ImageNo::LongerThanDisk),
            NoTable::NoRoomForData => No::Rest(RestNo::NoRoom),
            NoTable::NoRandom => No::NoRandom,
        })
    }
}

fn carried(done: Result<Done, Ends>) -> CarriedBy<Setup> {
    match done {
        Ok(done) => Carried::Done(done),
        Err(Ends::No(no)) => Carried::No(no),
        Err(Ends::Stopped(why)) => Carried::Stopped {
            why,
            left: Left::Changed,
        },
        Err(Ends::NotSeen) => Carried::NotSeen,
    }
}

/// All that the disk holds, and what could be read of it.
fn contents(holds: &Holds) -> Vec<&Content> {
    match holds {
        Holds::Whole(content) => vec![content],
        Holds::Partitions(partitions) => partitions
            .iter()
            .map(|partition| &partition.holds)
            .collect(),
    }
}

/// An order names a disk only when it has a serial number, and when all of it could be read.
fn is_named(disk: &DiskId) -> Result<(), No> {
    let was_read = contents(&disk.holds)
        .iter()
        .all(|content| **content != Content::NotRead);
    match &disk.serial {
        Serial::Number(_) | Serial::WorldWide(_) if was_read => Ok(()),
        Serial::Number(_) | Serial::WorldWide(_) | Serial::None => Err(No::NotNamed),
    }
}

/// Whether it is the data or the index of a storage node.
fn is_of_a_node(content: &Content) -> bool {
    match content {
        Content::FileSystem {
            kind: _,
            label,
            id: _,
        } => label == META || DataLabel::parse(label).is_some(),
        Content::Blank | Content::Other | Content::NotRead => false,
    }
}

/// Whether nothing uses the disk.
fn is_free(found: &Found) -> Result<(), No> {
    match &found.disk.used {
        Seen::Known(used) if used.is_empty() => Ok(()),
        Seen::Known(used) => Err(No::InUse(used.clone())),
        Seen::NotKnown => Err(No::UseNotKnown),
    }
}

/// What lies where the data partition of a node begins. A run that was cut can leave the data there without a partition table.
fn at_the_data(file: &File, disk: &DiskId) -> Content {
    let start = DATA_START_SECTOR * SECTOR;
    match disk.bytes.checked_sub(start) {
        None | Some(0) => Content::Blank,
        Some(bytes) => disks::look(file, start, bytes),
    }
}

impl Setup {
    fn machine(&self) -> Machine<'_> {
        Machine {
            system: &*self.system,
            top: &self.top,
        }
    }

    /// The disk that an order names, as it is now. All of it has to be as the person was shown.
    fn pick(&self, id: &DiskId) -> Result<Found, No> {
        is_named(id)?;
        let mut same = match self.machine().list() {
            Read::Known(disks) => disks.into_iter().filter(|found| {
                (&found.disk.id.serial, found.disk.id.bytes) == (&id.serial, id.bytes)
            }),
            Read::NotThere | Read::NotKnown(_) => return Err(No::NotListed),
        };
        match (same.next(), same.next()) {
            (None, _) => Err(No::NoSuchDisk),
            (Some(_), Some(_)) => Err(No::TwoDisks),
            (Some(found), None) if found.disk.id != *id => Err(No::Changed { now: found.disk.id }),
            (Some(found), None) => Ok(found),
        }
    }

    /// Opens the disk for this program alone, and looks once more: from here on nobody can put another disk behind the name.
    fn open(&self, id: &DiskId, name: &str) -> Result<(File, Found), No> {
        let (file, again) =
            self.machine()
                .open_alone(name)
                .map_err(|error| match error.kind() {
                    io::ErrorKind::ResourceBusy => No::InUse(Vec::new()),
                    _ => No::NotOpened,
                })?;
        let found = match again {
            Read::Known(found) => found,
            Read::NotThere | Read::NotKnown(_) => return Err(No::NoSuchDisk),
        };
        if found.disk.id != *id {
            return Err(No::Changed { now: found.disk.id });
        }
        is_free(&found)?;
        match found.sectors {
            Read::Known(SECTOR) => Ok((file, found)),
            Read::Known(_) => Err(No::LongSectors),
            Read::NotThere | Read::NotKnown(_) => Err(No::NotOpened),
        }
    }

    /// Ends the arrays that run on the disk. They have to be exactly the ones that the order names, and nothing else may use the disk.
    fn end_arrays(&self, found: &Found, stop: &[Array]) -> Result<(), Ends> {
        let used = match &found.disk.used {
            Seen::Known(used) => used,
            Seen::NotKnown => return Err(No::UseNotKnown.into()),
        };
        if used.iter().any(|by| !matches!(by, Use::Array(_))) {
            return Err(No::InUse(used.clone()).into());
        }
        let (run, named) = (
            found.arrays.values().collect::<BTreeSet<_>>(),
            stop.iter().collect::<BTreeSet<_>>(),
        );
        if run != named {
            return Err(No::OtherArrays(found.arrays.values().cloned().collect()).into());
        }
        for (ended, (name, array)) in found.arrays.iter().enumerate() {
            if self.machine().end_array(name).is_err() {
                let why = No::ArrayRuns(array.clone());
                return Err(if ended == 0 {
                    Ends::No(why)
                } else {
                    Ends::Stopped(why)
                });
            }
        }
        Ok(())
    }

    fn clear(
        &self,
        place: &Place,
        disk: &DiskId,
        old_node: OldNode,
        stop: &[Array],
    ) -> Result<Done, Ends> {
        let found = self.pick(disk)?;
        self.end_arrays(&found, stop)?;
        // an array that has ended does not come back when the disk is refused now
        let refused = |no| {
            if found.arrays.is_empty() {
                Ends::No(no)
            } else {
                Ends::Stopped(no)
            }
        };
        let (file, _) = self.open(disk, &found.name).map_err(refused)?;
        let at_the_data = at_the_data(&file, disk);
        let node_is_there = contents(&disk.holds)
            .into_iter()
            .chain([&at_the_data])
            .any(is_of_a_node);
        match (node_is_there, old_node, &at_the_data) {
            (_, _, Content::NotRead) => return Err(refused(No::NotNamed)),
            (true, OldNode::None, _) => return Err(refused(No::HasOldNode)),
            (true, OldNode::MayGo, _) | (false, OldNode::None | OldNode::MayGo, _) => {}
        }
        forget(place).map_err(refused)?;
        let mut places = match &disk.holds {
            Holds::Whole(_) => Vec::new(),
            Holds::Partitions(partitions) => partitions
                .iter()
                .map(|partition| (partition.start, partition.bytes))
                .collect(),
        };
        if is_of_a_node(&at_the_data) {
            places.push((
                DATA_START_SECTOR * SECTOR,
                disk.bytes - DATA_START_SECTOR * SECTOR,
            ));
        }
        // the table goes last: a run that was cut can be done again with what the list shows then
        write::zeros(&*self.system, &file, &places)?;
        write::zeros(&*self.system, &file, &[(0, disk.bytes)])?;
        self.system
            .new_partitions(&file)
            .map_err(|_| Ends::NotSeen)?;
        drop(file);
        let now = DiskId {
            holds: Holds::Whole(Content::Blank),
            ..disk.clone()
        };
        self.pick(&now).map_err(|_| Ends::NotSeen)?;
        Ok(Done::Cleared(now))
    }

    fn write(
        &self,
        place: &Place,
        id: &DiskId,
        file: &Attachment,
        signed: &SignedImage,
        sha384: Digest,
        rest: &Rest,
    ) -> Result<Done, Ends> {
        let image = Image::check(file, signed, &self.keys, id.bytes).map_err(No::Image)?;
        let found = self.pick(id)?;
        is_free(&found)?;
        let (disk, _) = self.open(id, &found.name)?;
        let data = at_the_data(&disk, id);
        if data == Content::NotRead {
            return Err(No::NotNamed.into());
        }
        // the data partition of the node, which may stay when the order says so, lies at one place only
        let elsewhere = match &id.holds {
            Holds::Whole(content) => is_of_a_node(content),
            Holds::Partitions(partitions) => partitions.iter().any(|partition| {
                partition.start != DATA_START_SECTOR * SECTOR && is_of_a_node(&partition.holds)
            }),
        };
        let to = match (rest, &data) {
            (Rest::Unused | Rest::Fresh, data) if elsewhere || is_of_a_node(data) => {
                return Err(No::HasOldNode.into())
            }
            (Rest::Unused, _) => Data::None,
            (Rest::Fresh, _) => Data::ToTheEnd,
            (Rest::Keep { .. }, _) if elsewhere => return Err(No::HasOldNode.into()),
            (
                Rest::Keep { id },
                Content::FileSystem {
                    kind: Kind::Xfs,
                    label,
                    id: found,
                },
            ) if found == id && DataLabel::parse(label).is_some() => Data::ToTheEnd,
            (Rest::Keep { .. }, _) => return Err(No::Rest(RestNo::NotThere).into()),
        };
        let made = image.table.for_disk(id.bytes, to, &mut OsRng)?;
        // what is kept may not lie under the image either
        if made.data.is_some_and(|(start, _)| image.bytes > start) || image.bytes > made.last_at {
            return Err(No::Image(crate::ImageNo::LongerThanDisk).into());
        }
        forget(place)?;

        write::image(&*self.system, &disk, &image)?;
        let blank = match rest {
            Rest::Fresh => made.data.as_slice(),
            Rest::Unused | Rest::Keep { .. } => &[],
        };
        write::table(&*self.system, &disk, &made, blank)?;
        let note = serde_json::to_vec(&Note { image: sha384 }).map_err(|_| Unusable::NotNoted)?;
        place
            .put(
                Path::new(NOTE),
                &FileContent {
                    bytes: Zeroizing::new(note),
                    mode: 0o600,
                },
            )
            .map_err(|_| Unusable::NotNoted)?;
        // drop: the disk is as it should be. Without this, the list shows the partitions of before until the restart
        let _ = self.system.new_partitions(&disk);
        Ok(Done::Written { bytes: image.bytes })
    }

    fn restart(&self, place: &Place, image: Digest) -> Result<Done, Ends> {
        let written = match place.read(Path::new(NOTE), 4096) {
            Read::Known(note) => serde_json::from_slice::<Note>(&note.bytes)
                .map_err(|_| No::Restart(RestartNo::NothingWritten))?,
            Read::NotThere | Read::NotKnown(_) => {
                return Err(No::Restart(RestartNo::NothingWritten).into())
            }
        };
        if written.image != image {
            return Err(No::Restart(RestartNo::OtherImage).into());
        }
        self.system
            .restart()
            .map(|()| Done::Restarts)
            .map_err(|why| No::Restart(why).into())
    }
}

/// From here on, no restart: the disk is about to change.
fn forget(place: &Place) -> Result<(), No> {
    place.remove(Path::new(NOTE)).map_err(|_| No::NoNote)
}

impl Work for Setup {
    type Orders = Order;
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    /// The image of a release is about 60 MiB. It lies in the memory of the rescue system until it is written.
    const FILE_MOST: u64 = 1 << 30;

    fn rights(order: &Order) -> &'static [Right] {
        match order {
            Order::ListDisks => &[],
            Order::ClearDisk { .. } | Order::WriteImage { .. } => &[Right::Disks],
            Order::Restart { .. } => &[Right::Restart],
        }
    }

    fn carry_out(&mut self, order: Order, desk: &mut Desk<'_, Setup>) -> CarriedBy<Setup> {
        let place = desk.place();
        carried(match order {
            Order::ListDisks => match self.machine().list() {
                Read::Known(disks) => Ok(Done::Disks(
                    disks.into_iter().map(|found| found.disk).collect(),
                )),
                Read::NotThere | Read::NotKnown(_) => Err(No::NotListed.into()),
            },
            Order::ClearDisk {
                disk,
                old_node,
                stop,
            } => self.clear(place, &disk, old_node, &stop),
            Order::WriteImage {
                disk,
                image,
                sha384,
                bytes: _,
                rest,
            } => match desk.file() {
                FileOf::Here(file) => self.write(place, &disk, file, &image, sha384, &rest),
                FileOf::Nothing => Err(No::Image(crate::ImageNo::OtherFile).into()),
            },
            Order::Restart { image } => self.restart(place, image),
        })
    }
}

#[cfg(test)]
#[path = "server_test.rs"]
mod server_test;
