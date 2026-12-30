//! The work behind the orders.

#[cfg(any(test, feature = "testing"))]
pub mod bed;
mod content;
mod disks;
mod fat;
mod image;
mod look;
mod settings;
pub mod system;
mod table;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(any(test, feature = "trial"))]
pub mod trial;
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
use serde::{Deserialize, Serialize};

use self::{
    content::END,
    disks::{Found, Item, Machine, DATA_START},
    image::Image,
    settings::Settings,
    system::System,
    table::{Data, NoTable},
};
use crate::{
    Content, DiskId, Done, Holds, Identity, Kind, Listed, No, NodeJson, NodePart, OldNode, Order,
    Problem, Rest, RestNo, RestartNo, Seen, SettingsNo, SignedImage, Unfit, Unusable, Use, UseEnds,
    Weight, DATA_LEAST, MEMORY_LEAST,
};

/// Which image is on which disk, whole and compared. It lies beside the record of the orders, and is gone with the rescue system.
const NOTE: &str = "/var/lib/azlin-node-setup/written";
/// The keys of the release, as this build got them: the value of the variable while it was compiled, with commas between the keys.
const KEYS: Option<&str> = option_env!("AZLIN_RELEASE_PUBKEY");
/// How often something is tried that a service of the rescue system can hold for a moment. [`System::wait`] is between, so this is ten seconds.
const TRIES: usize = 40;

/// What a server has to have, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Least {
    pub memory: u64,
    /// Room for data behind the image.
    pub data: u64,
}

/// Whose images are written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trust {
    /// Images of a release, signed by one of these keys. Everything that ships has this one.
    Release(Vec<String>),
    /// Images for tests, signed by one of these test keys. Only the tests and a build for a trial in a virtual machine have this one.
    Trial(Vec<String>),
}

impl Trust {
    fn keys(&self) -> &[String] {
        match self {
            Trust::Release(keys) | Trust::Trial(keys) => keys,
        }
    }
}

/// The program. A test gives it another system, folders of its own and its own key.
pub struct Setup {
    pub system: Box<dyn System>,
    /// `/` on a server.
    pub top: PathBuf,
    pub trust: Trust,
    pub least: Least,
}

impl Setup {
    /// On the server that this process runs on, with the keys that this build holds.
    #[must_use]
    pub fn here() -> Setup {
        Setup {
            system: Box::new(system::Real),
            top: PathBuf::from("/"),
            trust: Trust::Release(azlin_proto::relkey::release_only(keys_of_this_build())),
            least: Least {
                memory: MEMORY_LEAST,
                data: DATA_LEAST,
            },
        }
    }
}

fn keys_of_this_build() -> Vec<String> {
    KEYS.unwrap_or("")
        .split(',')
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
        .collect()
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
    /// The disk that has it.
    disk: Identity,
    bytes: u64,
    settings: Given,
}

/// Whether the image on the disk has the settings of this server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Given {
    NotYet,
    Here,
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

/// What a disk is opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum For {
    Image,
    /// Only zeros go to it, so the length of its sectors does not matter.
    Zeros,
}

/// An order names a disk only when all of it could be read.
fn was_read(disk: &DiskId) -> Result<(), No> {
    let content = contents(&disk.holds)
        .iter()
        .all(|content| **content != Content::NotRead);
    let identity = match &disk.identity {
        Identity::Serial(_)
        | Identity::WorldWide(_)
        | Identity::Place(_)
        | Identity::Unread(_)
        | Identity::Shared { .. } => true,
        Identity::NotRead => false,
    };
    match (&disk.table, &disk.node) {
        (Seen::Known(_), Seen::Known(_)) if identity && content => Ok(()),
        (Seen::Known(_) | Seen::NotKnown, Seen::Known(_) | Seen::NotKnown) => Err(No::NotRead),
    }
}

/// What a storage node left on the disk, as the person was shown it.
fn parts_of(disk: &DiskId) -> Result<&[NodePart], No> {
    match &disk.node {
        Seen::Known(parts) => Ok(parts),
        Seen::NotKnown => Err(No::NotRead),
    }
}

/// The refusal of a disk that something uses.
fn in_use(by: &[Use]) -> No {
    if by.contains(&Use::System) {
        No::RunningSystem
    } else {
        No::InUse(by.to_vec())
    }
}

/// Whether nothing uses the disk.
fn is_free(found: &Found) -> Result<(), No> {
    match &found.disk.used {
        Seen::Known(used) if used.is_empty() => Ok(()),
        Seen::Known(used) => Err(in_use(used)),
        Seen::NotKnown => Err(No::UseNotKnown),
    }
}

impl Setup {
    fn machine(&self) -> Machine<'_> {
        Machine {
            system: &*self.system,
            top: &self.top,
            least: self.least,
        }
    }

    /// Does something again for some seconds when it fails. The services of a rescue system look at each new partition, and hold it while they do.
    fn patiently<T, E>(&self, mut what: impl FnMut() -> Result<T, E>) -> Result<T, E> {
        for _ in 1..TRIES {
            if let Ok(done) = what() {
                return Ok(done);
            }
            self.system.wait();
        }
        what()
    }

    /// The one disk with this identity.
    fn find(&self, identity: &Identity) -> Result<Found, No> {
        if let Some(place) = identity.place() {
            match self.machine().start() {
                Read::Known(start) if start == place.start => {}
                Read::Known(_) => return Err(No::OtherStart),
                Read::NotThere | Read::NotKnown(_) => return Err(No::NotRead),
            }
        }
        let mut same = match self.machine().list() {
            Read::Known(items) => items.into_iter().filter_map(|item| match item {
                Item::Found(found) if found.disk.id.identity == *identity => Some(*found),
                Item::Found(_) | Item::NotRead(_) => None,
            }),
            Read::NotThere | Read::NotKnown(_) => return Err(No::NotListed),
        };
        match (same.next(), same.next()) {
            (None, _) => Err(No::NoSuchDisk),
            (Some(_), Some(_)) => Err(No::TwoDisks),
            (Some(found), None) => Ok(found),
        }
    }

    /// The disk that an order names, as it is now. All of it has to be as the person was shown.
    fn pick(&self, id: &DiskId) -> Result<Found, No> {
        was_read(id)?;
        let found = self.find(&id.identity)?;
        if found.disk.id == *id {
            Ok(found)
        } else {
            Err(No::Changed { now: found.disk.id })
        }
    }

    /// Opens the disk for this program alone, and looks once more: from here on nobody can put another disk behind the name.
    fn open(&self, id: &DiskId, name: &str, what: For) -> Result<File, No> {
        let (file, again) =
            self.machine()
                .open_alone(name)
                .map_err(|error| match error.kind() {
                    io::ErrorKind::ResourceBusy => No::InUse(vec![Use::NotNamed]),
                    _ => No::NotOpened,
                })?;
        let mut found = match again {
            Read::Known(found) => found,
            Read::NotThere | Read::NotKnown(_) => return Err(No::NoSuchDisk),
        };
        if found.disk.id != *id {
            return Err(No::Changed { now: found.disk.id });
        }
        is_free(&found)?;
        found.disk.unfit.retain(|why| match (why, what) {
            (Unfit::LongSectors { .. }, For::Zeros) => false,
            (
                Unfit::LongSectors { .. }
                | Unfit::ReadOnly
                | Unfit::NotKnown
                | Unfit::NoDriver { .. },
                For::Image | For::Zeros,
            ) => true,
        });
        if found.disk.unfit.is_empty() {
            Ok(file)
        } else {
            Err(No::Unfit(found.disk.unfit))
        }
    }

    /// Ends what uses the disk. The order has to name exactly that, and nothing that no order can end may be among it.
    fn end_uses(&self, found: &Found, stop: &[Use]) -> Result<(), Ends> {
        let used = match &found.disk.used {
            Seen::Known(used) => used,
            Seen::NotKnown => return Err(No::UseNotKnown.into()),
        };
        if used.iter().any(|by| by.ends() == UseEnds::Never) {
            return Err(in_use(used).into());
        }
        if used.iter().collect::<BTreeSet<_>>() != stop.iter().collect::<BTreeSet<_>>() {
            return Err(No::OtherUses(used.clone()).into());
        }
        for (ended, (how, by)) in found.ends.iter().enumerate() {
            if self.machine().end(how).is_err() {
                let why = No::StillUsed(by.clone());
                return Err(if ended == 0 {
                    Ends::No(why)
                } else {
                    Ends::Stopped(why)
                });
            }
        }
        Ok(())
    }

    /// The disk as it has to be once what uses it has ended. A RAID on a whole disk notes its end in a block of its own, and that block lies where other
    /// disks have their partition table. So this digest may be another one now, and nothing else.
    fn once_ended(&self, disk: &DiskId, stop: &[Use]) -> Result<DiskId, No> {
        let its_raid = |by: &Use| match (by, &disk.holds) {
            (
                Use::Array(array),
                Holds::Whole(Content::FileSystem {
                    kind: Kind::Raid,
                    id,
                    label: _,
                }),
            ) => array.id == *id,
            (_, Holds::Whole(_) | Holds::Partitions(_)) => false,
        };
        let table = if stop.iter().any(its_raid) {
            self.find(&disk.identity)?.disk.id.table
        } else {
            disk.table.clone()
        };
        Ok(DiskId {
            table,
            ..disk.clone()
        })
    }

    fn clear(
        &self,
        place: &Place,
        disk: &DiskId,
        old_node: OldNode,
        stop: &[Use],
    ) -> Result<Done, Ends> {
        let found = self.pick(disk)?;
        match (parts_of(disk)?, old_node) {
            ([], OldNode::None) | (_, OldNode::MayGo) => {}
            (parts, OldNode::None) => return Err(No::HasOldNode(parts.to_vec()).into()),
        }
        self.end_uses(&found, stop)?;
        // what has ended does not come back when the disk is refused now
        let refused = |no| {
            if found.ends.is_empty() {
                Ends::No(no)
            } else {
                Ends::Stopped(no)
            }
        };
        let opened = if found.ends.is_empty() {
            self.open(disk, &found.name, For::Zeros)
        } else {
            // the kernel can need a moment until the disk is free
            self.once_ended(disk, stop)
                .and_then(|disk| self.patiently(|| self.open(&disk, &found.name, For::Zeros)))
        };
        let file = opened.map_err(refused)?;
        forget(place, &disk.identity).map_err(refused)?;
        let mut places: Vec<(u64, u64)> = match &disk.holds {
            Holds::Whole(_) => Vec::new(),
            Holds::Partitions(partitions) => partitions
                .iter()
                .map(|partition| (partition.start, partition.bytes))
                .collect(),
        };
        // the data of a node can lie there without a partition
        if disk.bytes > DATA_START {
            places.push((DATA_START, disk.bytes - DATA_START));
        }
        // the table goes last: a run that was cut can be done again with what the list shows then
        write::zeros(&*self.system, &file, &places)?;
        write::all_zeros(
            &*self.system,
            &file,
            END.min(disk.bytes),
            DATA_START.min(disk.bytes),
        )?;
        write::zeros(&*self.system, &file, &[(0, disk.bytes)])?;
        self.patiently(|| self.system.new_partitions(&file))
            .map_err(|_| Ends::NotSeen)?;
        drop(file);
        let now = DiskId {
            table: disks::blank_table(),
            holds: Holds::Whole(Content::Blank),
            node: Seen::Known(Vec::new()),
            ..disk.clone()
        };
        self.patiently(|| self.pick(&now))
            .map_err(|_| Ends::NotSeen)?;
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
        let list = image::list(signed, &self.trust).map_err(No::Image)?;
        let problems = self.machine().look(Ok(&list)).problems;
        // the disk that the order names says itself what keeps the image away
        let is_of_the_disks =
            |why: &Problem| matches!(why, Problem::NoDisk | Problem::OnlyRunningSystem);
        let stops: Vec<Problem> = problems
            .iter()
            .filter(|why| why.weight() == Weight::Stops && !is_of_the_disks(why))
            .cloned()
            .collect();
        if !stops.is_empty() {
            return Err(No::Server(stops).into());
        }
        let others = problems
            .into_iter()
            .filter_map(|why| {
                if let Problem::OtherSystem { disk } = why {
                    Some(disk)
                } else {
                    None
                }
            })
            .filter(|disk| *disk != id.identity)
            .collect();
        let found = self.pick(id)?;
        is_free(&found)?;
        if let Some(why) = self.machine().no_driver(&found.name, &list) {
            return Err(No::Unfit(BTreeSet::from([why])).into());
        }
        let to = match (rest, parts_of(id)?) {
            (Rest::Unused, []) => Data::None,
            (Rest::Fresh, []) => Data::Fresh {
                least: self.least.data,
            },
            (Rest::Keep { id: wanted }, [NodePart::Data { id, .. }]) if id == wanted => Data::Kept,
            (Rest::Keep { .. }, [] | [NodePart::Data { .. }]) => {
                return Err(No::Rest(RestNo::NotThere).into())
            }
            (Rest::Unused | Rest::Fresh | Rest::Keep { .. }, parts) => {
                return Err(No::HasOldNode(parts.to_vec()).into())
            }
        };
        let image = Image::check(file, &list, id.bytes).map_err(No::Image)?;
        let disk = self.open(id, &found.name, For::Image)?;
        let made = image.table.for_disk(id.bytes, to, &mut OsRng)?;
        // what is kept may not lie under the image either
        if made.data.is_some_and(|(start, _)| image.bytes > start) || image.bytes > made.last_at {
            return Err(No::Image(crate::ImageNo::LongerThanDisk).into());
        }
        forget(place, &id.identity)?;

        let blank = match rest {
            Rest::Fresh => made.data.as_slice(),
            Rest::Unused | Rest::Keep { .. } => &[],
        };
        let note = Note {
            image: sha384,
            disk: id.identity.clone(),
            bytes: id.bytes,
            settings: Given::NotYet,
        };
        let written = write::image(&*self.system, &disk, &image, &made)
            .and_then(|()| write::table(&*self.system, &disk, &made, blank))
            .and_then(|()| note.put(place).map_err(|_| Unusable::NotNoted));
        // drop: whether the image is good does not depend on it. Without this, the list shows the partitions of before until the restart
        let _ = self.patiently(|| self.system.new_partitions(&disk));
        written?;
        Ok(Done::Written {
            bytes: image.bytes,
            others,
        })
    }

    /// Settings with a card of another server would leave this one without a network, and then nobody could reach it to give it better ones.
    fn has_the_cards(&self, node: &NodeJson) -> Result<(), SettingsNo> {
        node.net
            .iter()
            .try_for_each(|named| match self.machine().card(named.card) {
                Read::Known(_) => Ok(()),
                Read::NotThere => Err(SettingsNo::NoSuchCard { card: named.card }),
                Read::NotKnown(_) => Err(SettingsNo::CardsNotRead),
            })
    }

    fn settings(
        &self,
        place: &Place,
        image: Digest,
        disk: &Identity,
        node: &NodeJson,
    ) -> Result<Done, Ends> {
        let mut note = Note::of(place, image, disk)?;
        let found = self.find(&note.disk)?;
        if found.disk.id.bytes != note.bytes {
            return Err(No::Changed { now: found.disk.id }.into());
        }
        is_free(&found)?;
        self.has_the_cards(node).map_err(No::Settings)?;
        let disk = self.open(&found.disk.id, &found.name, For::Image)?;
        let settings = Settings::find(&disk, node).map_err(No::Settings)?;
        // no restart while only a part of them is on the disk
        note.settings = Given::NotYet;
        note.put(place)?;
        write::settings(&*self.system, &disk, &settings)?;
        note.settings = Given::Here;
        note.put(place).map_err(|_| Unusable::NotNoted)?;
        Ok(Done::Settings)
    }

    fn restart(&self, place: &Place, image: Digest, disk: &Identity) -> Result<Done, Ends> {
        match Note::of(place, image, disk)?.settings {
            Given::NotYet => Err(No::Restart(RestartNo::NoSettings).into()),
            Given::Here => self
                .system
                .restart()
                .map(|()| Done::Restarts)
                .map_err(|why| No::Restart(why).into()),
        }
    }
}

impl Note {
    /// The note about this image on this disk.
    fn of(place: &Place, image: Digest, disk: &Identity) -> Result<Note, No> {
        let note = read_note(place).ok_or(No::NothingWritten)?;
        if note.image == image && note.disk == *disk {
            Ok(note)
        } else {
            Err(No::OtherImage)
        }
    }

    fn put(&self, place: &Place) -> Result<(), No> {
        let note = serde_json::to_vec(self).map_err(|_| No::NoNote)?;
        let content = FileContent {
            bytes: Zeroizing::new(note),
            mode: 0o600,
        };
        place.put(Path::new(NOTE), &content).map_err(|_| No::NoNote)
    }
}

/// From here on, no restart: this disk is about to change. A note about an image on another disk stays, because an old system on a second disk can be
/// cleared away after the image was written.
fn forget(place: &Place, disk: &Identity) -> Result<(), No> {
    match read_note(place) {
        Some(note) if is_other(&note.disk, disk) => Ok(()),
        Some(_) | None => place.remove(Path::new(NOTE)).map_err(|_| No::NoNote),
    }
}

/// Whether both are surely two disks. A number and a place can be two names of one.
fn is_other(one: &Identity, two: &Identity) -> bool {
    match (one, two) {
        (Identity::Serial(one), Identity::Serial(two))
        | (Identity::WorldWide(one), Identity::WorldWide(two)) => one != two,
        (one, two) => match (one.place(), two.place()) {
            (Some(one), Some(two)) => one.start == two.start && one.bus != two.bus,
            (Some(_) | None, _) => false,
        },
    }
}

fn read_note(place: &Place) -> Option<Note> {
    match place.read(Path::new(NOTE), 4096) {
        Read::Known(note) => serde_json::from_slice(&note.bytes).ok(),
        Read::NotThere | Read::NotKnown(_) => None,
    }
}

impl Work for Setup {
    type Orders = Order;
    /// The image of a release is about 60 MiB. It lies in the memory of the rescue system until it is written.
    const FILE_MOST: u64 = 1 << 30;

    fn rights(order: &Order) -> &'static [Right] {
        match order {
            Order::LookAtServer { .. } | Order::ListDisks => &[],
            Order::ClearDisk { .. } | Order::WriteImage { .. } | Order::FirstSettings { .. } => {
                &[Right::Disks]
            }
            Order::Restart { .. } => &[Right::Restart],
        }
    }

    fn carry_out(&mut self, order: Order, desk: &mut Desk<'_, Setup>) -> CarriedBy<Setup> {
        let place = desk.place();
        carried(match order {
            Order::LookAtServer { image } => {
                let list = image::list(&image, &self.trust);
                let list = list.as_ref().map_err(|why| *why);
                Ok(Done::Server(self.machine().look(list)))
            }
            Order::ListDisks => match self.machine().list() {
                Read::Known(items) => Ok(Done::Disks(
                    items
                        .into_iter()
                        .map(|item| match item {
                            Item::Found(found) => Listed::Disk(found.disk),
                            Item::NotRead(name) => Listed::NotRead { name },
                        })
                        .collect(),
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
            Order::FirstSettings { image, disk, node } => self.settings(place, image, &disk, &node),
            Order::Restart { image, disk } => self.restart(place, image, &disk),
        })
    }
}

#[cfg(test)]
#[path = "server_test.rs"]
mod server_test;
