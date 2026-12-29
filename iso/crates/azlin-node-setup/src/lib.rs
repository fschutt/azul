//! What the owner's app can tell the rescue system of a new storage server to do.
//!
//! A rescue system is a small Linux that the provider starts from the network, so that the disks of the server are free. The app copies this program
//! there, and gives it orders from this closed list. No order holds a command, a path or the name of a device: a disk is named by what it is.
//!
//! ```text
//! ListDisks                        what each disk is, what it holds, and what uses it
//! ClearDisk { disk, .. }           only when an old disk is to be used again
//! (the person picks a disk)
//! WriteImage { disk, image, .. }   checks everything, writes the signed image, reads it back, makes the partition table
//! FirstSettings { image, .. }      gives the server its settings and says where its messages are shown
//! Restart { image }                only after the image was found on the disk as it should be, with its settings
//! ```
//!
//! A disk that changed between the list and a later order is not touched: the order names all that the person was shown, and one difference is a refusal.
//! Many rented servers have disks without a serial number. Such a disk is named by the place where it is plugged in, and that counts only until the
//! next start of the rescue system.
//!
//! The disk that the running system stands on is always refused. That system goes on writing to its disk, so nobody could say after the comparison that
//! the image is still whole.
//!
//! The work behind the orders is in `server`, which runs on the server only.

#![deny(unsafe_code)]

#[cfg(unix)]
pub mod server;

pub use azlin_orders::Seen;
use azlin_orders::{Attached, Digest, OrderSet};
pub use azlin_proto::node_json::NodeJson;
use serde::{Deserialize, Serialize};

/// The orders of this program. The ones that every program has are in [`azlin_orders::frame`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Order {
    /// Which disks there are. Nothing is changed.
    ListDisks,
    /// Makes a disk blank that was used before: its first and its last MiB become zeros, and those of its partitions too.
    ClearDisk {
        /// As [`Order::ListDisks`] gave it.
        disk: DiskId,
        old_node: OldNode,
        /// The RAID arrays on this disk that end with this order. A rescue system starts the arrays of an old system by itself, and a disk in one is in use.
        /// Each is named as [`Use::Array`] gave it. One that runs and is not named here is a refusal.
        stop: Vec<Array>,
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
    /// Writes the settings of this server into the image on the disk. `image` is the `sha384` of the order that wrote it. The settings hold a secret, so
    /// no answer repeats them. An order that stopped in the middle can leave a boot menu that is not whole: then the image is written again.
    FirstSettings {
        image: Digest,
        node: NodeJson,
        /// Where the kernel shows its messages, one to four. The last one also shows the status line of the node.
        consoles: Vec<Console>,
    },
    /// Starts the server again, and with it the image. `image` is the `sha384` of the order that wrote it.
    Restart { image: Digest },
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
    Keep { id: String },
}

/// A place where somebody can read what the kernel says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Console {
    /// The screen of the server, which most providers also show in the browser.
    Screen,
    Serial {
        port: Port,
        speed: Speed,
    },
}

/// A serial port, counted from 0 to 7.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Port {
    /// `ttyS0`: the ones of a PC, and of most servers.
    Pc(u8),
    /// `ttyAMA0`: those of servers with an ARM processor that have no port of a PC.
    Arm(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Speed {
    Baud9600,
    Baud19200,
    Baud38400,
    Baud57600,
    Baud115200,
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
    Disks(Vec<Disk>),
    /// It is blank now.
    Cleared(DiskId),
    /// The image is on the disk. It was read back from there and is the signed one. `bytes` is its length on the disk.
    Written {
        bytes: u64,
    },
    /// The settings are on the disk, and were read back.
    Settings,
    /// The server starts again in a moment.
    Restarts,
}

/// One disk of the server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Disk {
    pub id: DiskId,
    /// For the person: `SAMSUNG MZVL2512HCJQ`.
    pub model: Seen<String>,
    /// Empty when nothing uses it.
    pub used: Seen<Vec<Use>>,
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
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Identity {
    /// The serial number that its maker gave it.
    Serial(String),
    /// It has no serial number, and this id that is the only one in the world (WWID).
    WorldWide(String),
    /// It has neither, as most disks of rented virtual servers. The person has to be told so before saying yes.
    Place(Place),
    /// It may have a serial number, and the disk or the kernel did not give it. No order can name this disk.
    NotRead,
}

/// Where a disk without a serial number is plugged in.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    /// The way to it as the kernel names it, for example `devices/pci0000:00/0000:00:10.0/virtio1`.
    pub bus: String,
    /// The id of this start of the rescue system. After another start the disk of another machine can be at the same place.
    pub start: String,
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
    pub name: String,
    pub holds: Content,
}

/// What the first and the last MiB of a disk or a partition look like.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Content {
    /// All of it is zeros.
    Blank,
    /// `label` is empty when it has none.
    FileSystem {
        kind: Kind,
        label: String,
        id: String,
    },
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
    pub id: String,
    /// The disks that it lies on, sorted. All of them lose the array when it ends.
    pub disks: Vec<Identity>,
}

/// What uses a disk now.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Use {
    /// The running system stands on it. A rescue system stands in the memory, and then no disk has this.
    System,
    Mounted {
        at: String,
    },
    Swap,
    Array(Array),
    /// Another device of the kernel is built on it, for example a volume (`dm-0`).
    PartOf {
        device: String,
    },
}

/// Why an order was not carried out. Without [`No::Unusable`], nothing was written to any disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum No {
    /// The disks of the server could not be read.
    NotListed,
    /// The order names a disk of which something could not be read: its serial number, its partition table or what is on it.
    NotRead,
    /// No disk of the server has this identity.
    NoSuchDisk,
    /// More than one has it.
    TwoDisks,
    /// The order names a disk by its place, and the rescue system was started again since the list was made.
    OtherStart,
    /// The disk has another size, or holds something else than the person was shown.
    Changed {
        now: DiskId,
    },
    InUse(Vec<Use>),
    /// What uses the disk could not be found out.
    UseNotKnown,
    /// The order names another array than those that run on the disk, or not all of them.
    OtherArrays(Vec<Array>),
    /// The array did not end, for example because something on it is mounted. The disk was not written to, and the arrays named before this one have ended.
    ArrayRuns(Array),
    /// The disk could not be opened.
    NotOpened,
    Image(ImageNo),
    Rest(RestNo),
    /// There is data of a storage node on the disk.
    HasOldNode,
    /// Its sectors are longer than the 512 bytes that the image is made for.
    LongSectors,
    /// The server gives no random numbers.
    NoRandom,
    /// The program cannot write into its own folder.
    NoNote,
    /// Writing began and did not end well. The disk does not start a server now, and what was on it is gone. The order can be given again.
    Unusable(Unusable),
    /// No image was written since this rescue system started, or the last try did not end well.
    NothingWritten,
    /// Another image is on the disk.
    OtherImage,
    Settings(SettingsNo),
    Restart(RestartNo),
}

/// What is wrong with the image. All of this is found out before the disk is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
}

/// Why the part behind the image cannot be what the order says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestNo {
    /// The disk ends too early for a data partition.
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
    /// There is none, there are more than four, one is named twice, or the number of a port is above 7.
    Consoles,
    /// `node.json` would be longer than 4096 bytes.
    TooLong,
    /// The disk could not be read.
    NotRead,
    /// The image on the disk has no room for them: its boot partition does not have the two files, or not in their full length.
    NoPlace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestartNo {
    /// The server would start without its settings. [`Order::FirstSettings`] comes first.
    NoSettings,
    /// The rescue system has no systemd, or it did not take the order.
    NotStarted,
}

impl OrderSet for Order {
    const NAME: &'static str = "azlin-node-setup";
    const VERSION: u32 = 1;
    type Done = Done;
    type No = No;

    fn word(&self) -> &'static str {
        match self {
            Order::ListDisks => "list-disks",
            Order::ClearDisk { .. } => "clear-disk",
            Order::WriteImage { .. } => "write-image",
            Order::FirstSettings { .. } => "first-settings",
            Order::Restart { .. } => "restart",
        }
    }

    fn attached(&self) -> Attached {
        match self {
            Order::WriteImage { sha384, bytes, .. } => Attached::File {
                sha384: *sha384,
                bytes: *bytes,
            },
            Order::ListDisks
            | Order::ClearDisk { .. }
            | Order::FirstSettings { .. }
            | Order::Restart { .. } => Attached::Nothing,
        }
    }
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
