//! What the owner's app can tell the rescue system of a new storage server to do.
//!
//! A rescue system is a small Linux that the provider starts from the network, so that the disks of the server are free. The app copies this program
//! there, and gives it orders from this closed list. No order holds a command, a path or the name of a device: a disk is named by what it is.
//!
//! ```text
//! LookAtServer { image }           what the server is, and everything that stands against this image on it
//! ListDisks                        what each disk is, what it holds, and what uses it
//! ClearDisk { disk, .. }           only when an old disk is to be used again
//! (the person picks a disk)
//! WriteImage { disk, image, .. }   checks everything, writes the signed image, reads it back, makes the partition table
//! FirstSettings { image, disk, .. } gives the server its settings
//! Restart { image, disk }          only after the image was found on the disk as it should be, with its settings
//! ```
//!
//! Names, labels and numbers that the server read somewhere are [`Shown`]. An earlier tenant can have written them, so the app shows them behind the size
//! and the place of a disk and never as its own words: `EMPTY, SAFE TO ERASE` can be the name of a partition.
//!
//! A disk that changed between the list and a later order is not touched: the order names all that the person was shown, and one difference is a refusal.
//! Many rented servers have disks without a serial number. Such a disk is named by the place where it is plugged in, and that counts only until the
//! next start of the rescue system.
//!
//! The disk that the running system stands on is always refused. That system goes on writing to its disk, so nobody could say after the comparison that
//! the image is still whole. Many rented servers have one disk, so a person who begins from the normal system gets this refusal, with the way out: start
//! the rescue system first.
//!
//! The work behind the orders is in `server`, which runs on the server only.

#![deny(unsafe_code)]

#[cfg(unix)]
pub mod server;

use std::{collections::BTreeSet, net::IpAddr};

use azlin_orders::{Attached, Digest, Does, OrderSet, Release, Role};
pub use azlin_orders::{Seen, Shown};
pub use azlin_proto::node_json::{Address, Mac, NodeJson};
use serde::{Deserialize, Serialize};

/// The least memory that a node works with. Servers that are sold with 4 GB have a little less than 4 GiB, and this is below all of them.
pub const MEMORY_LEAST: u64 = 3 << 30;
/// The least room for data behind the image. A disk of 10 GB, the shortest one that is rented, has it.
pub const DATA_LEAST: u64 = 8 << 30;

/// The orders of this program. The ones that every program has are in [`azlin_orders::frame`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Order {
    /// What the server is, and everything that stands against this image on it, all at once. It comes first, before the large file of the image is sent.
    /// Nothing is changed.
    LookAtServer { image: SignedImage },
    /// Which disks there are. Nothing is changed. To find out whether somebody has a disk that no list names, the program opens each free disk and
    /// partition for itself for a moment. On a server at work another program that wants the same one at that moment can be refused once.
    ListDisks,
    /// Makes a disk blank that was used before. These places become zeros: the first GiB, where a node keeps its settings and its keys, the last MiB, and
    /// the first and the last MiB of each partition. The rest stays readable for somebody who looks for it, so the app never says that a disk was erased.
    ClearDisk {
        /// As [`Order::ListDisks`] gave it.
        disk: DiskId,
        old_node: OldNode,
        /// What uses the disk and ends with this order: exactly what [`Disk::used`] gave, and nothing when it is free. A rescue system often starts what
        /// it finds of an old system by itself: a RAID, a volume, memory that is moved to the disk (swap). Something that is mounted does not end with an
        /// order.
        stop: Vec<Use>,
    },
    /// Writes the image to a disk. The file `disk.img.zst` of the release follows the order; `sha384` and `bytes` are those of that file.
    WriteImage {
        /// As [`Order::ListDisks`] gave it.
        disk: DiskId,
        image: SignedImage,
        sha384: Digest,
        bytes: u64,
        rest: Rest,
    },
    /// Writes the settings of this server into the image on the disk. `image` and `disk` are those of the order that wrote it. When another computer of the
    /// owner wrote the same image to a second disk after that, the settings would go there otherwise. They hold a secret, so no answer repeats them.
    FirstSettings {
        image: Digest,
        disk: Identity,
        node: NodeJson,
    },
    /// Starts the server again, and with it the image. `image` and `disk` are those of the order that wrote it.
    Restart { image: Digest, disk: Identity },
}

/// The list of files of a release (`manifest.json`) and its signature (`manifest.sig`), byte for byte as the release has them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedImage {
    pub manifest: String,
    pub signature: String,
}

/// What the part of the disk behind the image is for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Rest {
    /// Nothing.
    Unused,
    /// A new partition for data. It begins blank, and the node formats it at its first start.
    Fresh,
    /// The data partition of this node, which lies there already: the file system with this id. Not one byte of it is written.
    Keep { id: Shown },
}

/// Whether the data of an old storage node on the disk may go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OldNode {
    /// There is none, as far as the person knows. When there is one, the order is refused.
    None,
    MayGo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Done {
    Server(Server),
    Disks(Vec<Listed>),
    /// It is blank now.
    Cleared(DiskId),
    /// The image is on the disk. It was read back from there and is the signed one.
    Written {
        /// Its length on the disk.
        bytes: u64,
        /// The other disks on which something can start. The firmware of the server may take one of them instead, until it is cleared. When the settings
        /// of a try before went to one of them, they are still there, and [`Order::ClearDisk`] takes them away.
        others: Vec<Identity>,
    },
    /// The settings are on the disk, and were read back.
    Settings,
    /// The server starts again in a moment.
    Restarts,
}

/// What the server is. Everything here is only read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    /// The id of this start of the rescue system. When it is another one after [`Order::Restart`], the rescue system came back instead of the image: at
    /// some providers a person has to switch it off first.
    pub start: Seen<Shown>,
    pub firmware: Seen<Firmware>,
    /// In bytes.
    pub memory: Seen<u64>,
    pub cards: Seen<Vec<Card>>,
    /// The servers for names that the rescue system asks.
    pub dns: Seen<Vec<IpAddr>>,
    /// All that stands against the image here. The heavy ones are first.
    pub problems: Vec<Problem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Firmware {
    Bios,
    Uefi(SecureBoot),
}

/// Whether the firmware starts only what a maker of systems has signed for it. The image is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SecureBoot {
    On,
    Off,
    /// The firmware has such a switch, and it could not be read.
    NotKnown,
}

/// A network card. One that is only a program, for example a bridge, is not in the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Card {
    pub mac: Mac,
    /// Its name in the rescue system, for example `enp1s0`. The node may call it something else, so its settings name the number.
    pub name: Shown,
    pub cable: Seen<Cable>,
    /// Its addresses for the world, without those that every card makes for itself. When cards work together, each has the addresses of all.
    pub addresses: Seen<Vec<Held>>,
    /// The routers behind it.
    pub routers: Seen<Vec<IpAddr>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Cable {
    Connected,
    NotConnected,
}

/// An address that a card has now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Held {
    pub address: Address,
    pub by: GivenBy,
}

/// Where an address comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GivenBy {
    /// The network, for a time (DHCP).
    Network,
    /// A file of the rescue system. It is a fixed one.
    File,
}

/// Something that stands against the image on this server.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Problem {
    Image(ImageNo),
    /// The firmware would refuse the image. It can be switched off in the settings of the firmware, or at the provider.
    SecureBoot,
    /// Less than [`MEMORY_LEAST`].
    Memory {
        bytes: u64,
    },
    /// No disk takes the image.
    NoDisk,
    /// The image fits only disks that the running system stands on, or that it uses in a way that no order ends ([`Use::ends`]). The way out is that of
    /// [`No::RunningSystem`].
    OnlyRunningSystem,
    /// The image drives none of the network cards.
    NoCard,
    /// The image does not go to this disk. Another one may take it.
    Disk {
        disk: Identity,
        why: Unfit,
    },
    /// This disk could not be read. `name` is the one of the rescue system.
    DiskNotRead {
        name: Shown,
    },
    /// The disk is too short for data. The image alone may fit.
    NoRoomForData {
        disk: Identity,
    },
    /// Something on this disk can start, and the firmware may take it instead of the image.
    OtherSystem {
        disk: Identity,
    },
    /// The image has no driver for this card. Another one may work.
    Card {
        mac: Mac,
        driver: Shown,
    },
    /// No card has an address for the world, so a person has to know the settings.
    NoAddress,
    /// This part of the server could not be read.
    NotKnown(Part),
}

/// How much a [`Problem`] counts. The heavy one comes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Weight {
    /// The image never works on this server as it is. [`Order::WriteImage`] is refused.
    Stops,
    /// The person has to know it before saying yes.
    Say,
}

impl Problem {
    #[must_use]
    pub fn weight(&self) -> Weight {
        match self {
            Problem::Image(_)
            | Problem::SecureBoot
            | Problem::Memory { .. }
            | Problem::NoDisk
            | Problem::OnlyRunningSystem
            | Problem::NoCard => Weight::Stops,
            Problem::Disk { .. }
            | Problem::DiskNotRead { .. }
            | Problem::NoRoomForData { .. }
            | Problem::OtherSystem { .. }
            | Problem::Card { .. }
            | Problem::NoAddress
            | Problem::NotKnown(_) => Weight::Say,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Part {
    Start,
    Firmware,
    SecureBoot,
    Memory,
    Processor,
    Cards,
    Addresses,
    Disks,
}

/// One entry of the list of disks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Listed {
    Disk(Disk),
    /// There is a disk with this name, and the kernel does not say what it is. No order can name it.
    NotRead {
        name: Shown,
    },
}

/// One disk of the server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Disk {
    pub id: DiskId,
    /// For the person: `SAMSUNG MZVL2512HCJQ`.
    pub model: Seen<Shown>,
    /// Empty when nothing uses it.
    pub used: Seen<Vec<Use>>,
    /// Why no image goes to this disk, whatever the person says. Empty when one does.
    pub unfit: BTreeSet<Unfit>,
    pub room: Room,
    pub starts: Seen<Starts>,
}

/// Why no image can go to a disk.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unfit {
    /// Its sectors are longer than the 512 bytes that the image is made for.
    LongSectors { bytes: u64 },
    /// It takes no writing.
    ReadOnly,
    /// The kernel does not say one of the two.
    NotKnown,
    /// The image has no driver for the way to this disk. Only [`Order::LookAtServer`] and [`Order::WriteImage`] know the image, so only they say it.
    NoDriver { driver: Shown },
}

/// What a disk is long enough for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Room {
    ImageAndData,
    /// The part behind the image would be shorter than [`DATA_LEAST`]. The data of the node then needs another disk.
    ImageOnly,
}

/// Whether a server could start from a disk as it is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Starts {
    /// There is a program in its first sector, or a file system of the kind that a firmware reads.
    Perhaps,
    Nothing,
}

/// What a disk is. An order for a disk repeats all of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiskId {
    pub identity: Identity,
    pub bytes: u64,
    /// Over the first and the last 34 sectors, where a partition table and its copy lie.
    pub table: Seen<Digest>,
    pub holds: Holds,
    /// What a storage node left on it. A person who sets a server up again reads here which data can stay.
    pub node: Seen<Vec<NodePart>>,
}

/// Something of a storage node on a disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum NodePart {
    /// Its data, at the place that an image leaves alone. [`Rest::Keep`] with this `id` keeps it.
    ///
    /// It is found without the partition table too. Example: a person sets a server up again and keeps the data, and the power goes while the image is
    /// written. The disk has no table then, [`DiskId::holds`] says that it is blank, and the data is still here.
    Data { label: Shown, id: Shown },
    /// Its index, or data at another place. No image goes to a disk that has it: [`Order::ClearDisk`] comes first.
    Elsewhere {
        /// Where it begins, in bytes from the start of the disk.
        start: u64,
        label: Shown,
        id: Shown,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Identity {
    /// The serial number that its maker gave it.
    Serial(Shown),
    /// It has no serial number, and this id that is the only one in the world (WWID).
    WorldWide(Shown),
    /// It has neither, as most disks of rented virtual servers.
    Place(Place),
    /// It may have a number, and reading it ended with an error. The disk may be broken.
    Unread(Place),
    /// It has a number, and another disk of this server has the same one, as some cheap adapters do it. The place tells them apart.
    Shared { number: Shown, place: Place },
    /// The kernel says neither its number nor its place. No order can name this disk.
    NotRead,
}

impl Identity {
    /// The place, when it is a part of what the disk is named by.
    #[must_use]
    pub fn place(&self) -> Option<&Place> {
        match self {
            Identity::Place(place) | Identity::Unread(place) | Identity::Shared { place, .. } => {
                Some(place)
            }
            Identity::Serial(_) | Identity::WorldWide(_) | Identity::NotRead => None,
        }
    }
}

/// What a person has to read about the name of a disk before saying yes to an order that writes to it. The app shows the size and the place with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caution<'a> {
    /// It has a number that no other disk of the server has.
    None,
    /// "This disk has no serial number."
    NoNumber(&'a Place),
    /// "The serial number of this disk could not be read. The disk may be broken." The person may still choose it.
    NumberNotRead(&'a Place),
    /// "These disks have the same serial number." All of them are here, also the one that is asked about, so that the person sees that there are two.
    SameNumber(Vec<&'a DiskId>),
    /// No order takes this disk, so there is nothing to ask.
    NoOrder,
}

impl DiskId {
    /// `all` is the list that the disk is from.
    #[must_use]
    pub fn caution<'a>(&'a self, all: &'a [Listed]) -> Caution<'a> {
        match &self.identity {
            Identity::Serial(_) | Identity::WorldWide(_) => Caution::None,
            Identity::Place(place) => Caution::NoNumber(place),
            Identity::Unread(place) => Caution::NumberNotRead(place),
            Identity::Shared { number, .. } => Caution::SameNumber(
                all.iter()
                    .filter_map(|listed| match listed {
                        Listed::Disk(disk) => Some(&disk.id),
                        Listed::NotRead { .. } => None,
                    })
                    .filter(|id| matches!(&id.identity, Identity::Shared { number: other, .. } if other == number))
                    .collect(),
            ),
            Identity::NotRead => Caution::NoOrder,
        }
    }
}

/// Where a disk is plugged in.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    /// The way to it as the kernel names it, for example `devices/pci0000:00/0000:00:10.0/virtio1`.
    pub bus: Shown,
    /// The id of this start of the rescue system. After another start the disk of another machine can be at the same place.
    pub start: Shown,
    /// The kernel counts every disk that appears, so a disk that was pulled out and one that was put in have different numbers. Kernels before 5.15 do
    /// not count.
    pub count: Seen<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Holds {
    Partitions(Vec<Partition>),
    /// The kernel sees no partitions on it. A file system can also lie on the whole disk.
    Whole(Content),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Partition {
    pub number: u32,
    /// Where it begins, in bytes from the start of the disk.
    pub start: u64,
    pub bytes: u64,
    /// Its name in the partition table. Empty when it has none.
    pub name: Shown,
    pub holds: Content,
}

/// What the first and the last MiB of a disk or a partition look like.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Content {
    /// Its start and its end are empty. Nobody looked at what lies between them, so the app does not say that nothing is on the disk.
    Blank,
    /// `label` is empty when it has none.
    FileSystem { kind: Kind, label: Shown, id: Shown },
    /// Something that this program does not know.
    Other,
    /// The disk did not give it. No order that writes takes a disk with this in it.
    NotRead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Xfs,
    /// ext2, ext3 or ext4.
    Ext,
    Btrfs,
    Fat,
    Swap,
    /// Encrypted.
    Luks,
    /// A part of a volume group.
    Lvm,
    /// A part of a RAID.
    Raid,
}

/// A RAID array that runs.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Array {
    /// The id that is written on each of its parts. It is the `id` of a [`Content::FileSystem`] of the kind [`Kind::Raid`].
    pub id: Shown,
    /// The disks that it lies on, sorted. All of them lose the array when it ends.
    pub disks: Vec<Identity>,
}

/// A volume that runs: a part of a volume group (LVM), or the open side of an encrypted disk.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Volume {
    /// `vg0-root`
    pub name: Shown,
    /// The id that the kernel has for it. Empty when it has none.
    pub id: Shown,
    /// The disks that it lies on, sorted.
    pub disks: Vec<Identity>,
}

/// What uses a disk now.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Use {
    /// The running system stands on it. A rescue system stands in the memory, and then no disk has this.
    System,
    Mounted {
        at: Shown,
    },
    /// The memory of the running system is moved to it when it gets full. `device` is the name of the part of the disk, for example `sda2`.
    Swap {
        device: Shown,
    },
    Array(Array),
    Volume(Volume),
    /// Another device of the kernel is built on it, and this program does not know the kind. It has to end in another way.
    PartOf {
        device: Shown,
    },
    /// Something has the disk for itself, and the kernel does not say what: a ZFS pool, or the second disk of a file system that lies on several. No order
    /// ends it. On a server that runs its normal system the way out is that of [`No::RunningSystem`].
    NotNamed,
}

/// Whether [`Order::ClearDisk`] can end something that uses a disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UseEnds {
    WithAnOrder,
    /// Only the system that uses the disk can end it.
    Never,
}

impl Use {
    #[must_use]
    pub fn ends(&self) -> UseEnds {
        match self {
            Use::Swap { .. } | Use::Array(_) | Use::Volume(_) => UseEnds::WithAnOrder,
            Use::System | Use::Mounted { .. } | Use::PartOf { .. } | Use::NotNamed => {
                UseEnds::Never
            }
        }
    }
}

/// Why an order was not carried out. Without [`No::Unusable`], nothing was written to any disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum No {
    /// The disks of the server could not be read.
    NotListed,
    /// The order names a disk of which something could not be read: its place, its partition table or what is on it.
    NotRead,
    /// No disk of the server has this identity.
    NoSuchDisk,
    /// More than one has it.
    TwoDisks,
    /// The order names a disk by its place, and the rescue system was started again since the list was made.
    OtherStart,
    /// The image does not work on this server. All reasons that stop it are here.
    Server(Vec<Problem>),
    /// No image can go to this disk.
    Unfit(BTreeSet<Unfit>),
    /// The disk has another size, or holds something else than the person was shown.
    Changed {
        now: DiskId,
    },
    /// The running system stands on this disk, so it is the system that the server was rented with and not a rescue system. The way out, for the person:
    /// "Start the rescue system of your provider first, then set the server up again."
    RunningSystem,
    InUse(Vec<Use>),
    /// What uses the disk could not be found out.
    UseNotKnown,
    /// The order names something else to end than what uses the disk, or not all of it.
    OtherUses(Vec<Use>),
    /// This did not end. The disk was not written to, and what was named before this one has ended.
    StillUsed(Use),
    /// The disk could not be opened.
    NotOpened,
    Image(ImageNo),
    Rest(RestNo),
    /// There is something of a storage node on the disk, and the order does not say what is to become of it. All of it is here, with the id of the data that
    /// can stay.
    HasOldNode(Vec<NodePart>),
    /// The server gives no random numbers.
    NoRandom,
    /// The program cannot write into its own folder.
    NoNote,
    /// Writing began and did not end well. The disk does not start a server now, and what was on it is gone. The order can be given again.
    Unusable(Unusable),
    /// No image was written since this rescue system started, or the last try did not end well.
    NothingWritten,
    /// The last order that wrote an image was about another image or another disk.
    OtherImage,
    Settings(SettingsNo),
    Restart(RestartNo),
}

/// What is wrong with the image. All of this is found out before the disk is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImageNo {
    /// This build of the program holds no key of the release.
    NoKey,
    /// Its list of files is not signed by the release.
    NotSigned,
    /// The signature is good, and the list cannot be read.
    ListUnreadable,
    /// It is a test image, or a test key signed it.
    ForTests,
    /// It is made for another processor.
    OtherProcessor,
    /// It is made for newer processors of this kind.
    OlderProcessor,
    /// The list has no image of a disk.
    NoDiskImage,
    /// The file that followed the order is not the one in the signed list.
    OtherFile,
    /// The file could not be read again.
    FileUnreadable,
    /// It does not unpack.
    DoesNotUnpack,
    /// Unpacked it is longer than the disk.
    LongerThanDisk,
    /// What it unpacks to is no image of a disk with a partition table.
    NoTable,
    /// It has no place for the settings of a server: its boot partition does not have the file for them, or not in its full length.
    NoPlaceForSettings,
}

/// Why the part behind the image cannot be what the order says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestNo {
    /// Behind the image there would be less than [`DATA_LEAST`].
    NoRoom,
    /// The data partition with this id is not there, or not where it belongs.
    NotThere,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unusable {
    /// The disk did not take all of it.
    NotWritten,
    /// It could not be read back.
    NotReadBack,
    /// What was read back is something else than what was written.
    Differs,
    /// The image is on it, and the partition table is not.
    NoTable,
    /// All is on the disk, and the program could not note it down, so it does not start the server.
    NotNoted,
}

/// Why the settings cannot be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SettingsNo {
    /// `node.json` would be longer than 4096 bytes.
    TooLong,
    /// The disk could not be read.
    NotRead,
    /// The image on the disk has no room for them: its boot partition does not have the file, or not in its full length.
    NoPlace,
    /// They name a network card that this server does not have. They are perhaps those of another server, and with them this one would never come to the
    /// network.
    NoSuchCard { card: Mac },
    /// The network cards of the server could not be read, so nobody can say whether they are the ones that the settings name.
    CardsNotRead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestartNo {
    /// The server would start without its settings. [`Order::FirstSettings`] comes first.
    NoSettings,
    /// Neither the services of the rescue system nor its kernel took the order.
    NotStarted,
}

impl OrderSet for Order {
    const NAME: &'static str = "azlin-node-setup";
    const VERSION: u32 = 1;
    const RELEASE: Release = Release::read(env!("CARGO_PKG_VERSION")).unwrap();
    type Done = Done;
    type No = No;

    fn word(&self) -> &'static str {
        match self {
            Order::LookAtServer { .. } => "look-at-server",
            Order::ListDisks => "list-disks",
            Order::ClearDisk { .. } => "clear-disk",
            Order::WriteImage { .. } => "write-image",
            Order::FirstSettings { .. } => "first-settings",
            Order::Restart { .. } => "restart",
        }
    }

    fn least(&self) -> Role {
        match self {
            // read
            Order::LookAtServer { .. } | Order::ListDisks => Role::Admin,
            // what the disk held is gone for everybody
            Order::ClearDisk { .. } => Role::Owner,
            // the image is the whole system of the server from now on
            Order::WriteImage { .. } => Role::Owner,
            // they say whose node it becomes, and hold its secret
            Order::FirstSettings { .. } => Role::Owner,
            // the server becomes that node, and the program here is gone with the rescue system
            Order::Restart { .. } => Role::Owner,
        }
    }

    fn does(&self) -> Does {
        match self {
            Order::LookAtServer { .. } | Order::ListDisks => Does::Looks,
            Order::ClearDisk { .. }
            | Order::WriteImage { .. }
            | Order::FirstSettings { .. }
            | Order::Restart { .. } => Does::Changes,
        }
    }

    fn attached(&self) -> Attached {
        match self {
            Order::WriteImage { sha384, bytes, .. } => Attached::File {
                sha384: *sha384,
                bytes: *bytes,
            },
            Order::LookAtServer { .. }
            | Order::ListDisks
            | Order::ClearDisk { .. }
            | Order::FirstSettings { .. }
            | Order::Restart { .. } => Attached::Nothing,
        }
    }
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
