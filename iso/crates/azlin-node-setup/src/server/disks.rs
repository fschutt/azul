//! Which disks the machine has, what they hold, and what uses them. Everything here only reads.
//!
//! The kernel says it in `/sys/block`, `/proc/self/mountinfo` and `/proc/swaps`. A disk is found by the numbers of its device, and never by a name:
//! `sda` is another disk after the next start.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read as _, Seek as _, SeekFrom},
    path::{Path, PathBuf},
};

use azlin_known::{text_of, Read, Why};
use azlin_orders::Digest;
use azlin_proto::node_toml::labels::{DataLabel, DATA_START_SECTOR, META};

use super::{
    content::{content, Ends, END},
    system::System,
    Least,
};
use crate::{
    Array, Content, Disk, DiskId, Holds, Identity, Kind, NodePart, Partition, Place, Room, Seen,
    Shown, Starts, Unfit, Use, Volume,
};

/// No attribute of a device is longer.
const ATTRIBUTE_MOST: u64 = 64 << 10;
/// `/sys` counts in these, also for a disk with longer sectors.
pub const SECTOR: u64 = 512;
/// Where a storage node has its data, in bytes from the start of the disk. Before it lie the system, the settings and the keys.
pub const DATA_START: u64 = DATA_START_SECTOR * SECTOR;
/// How deep one device can lie on another: an encrypted volume of a volume group on a RAID has three.
const DEEPEST: usize = 8;

/// Whether the kernel names somebody that uses a device.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Named {
    Somebody,
    Nobody,
}

/// The machine as the kernel shows it. A test brings folders of its own.
pub struct Machine<'a> {
    pub system: &'a dyn System,
    /// `/` on a server.
    pub top: &'a Path,
    pub least: Least,
}

/// A disk with the way to it. The name counts for this moment only.
pub struct Found {
    pub disk: Disk,
    /// `sda`
    pub name: String,
    /// `8:0`, the numbers of the device.
    pub device: String,
    /// What uses it and can be ended, in the order in which that works: what lies on something else goes first.
    pub ends: Vec<(End, Use)>,
}

/// One entry of the list.
pub enum Item {
    Found(Box<Found>),
    /// The kernel names it, and does not say what it is.
    NotRead(Shown),
}

/// Who has the disk while this program looks at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holder {
    /// Perhaps somebody. The kernel is asked.
    Unknown,
    /// This program opened it for itself, so nobody else has it, and the kernel would say so to everybody who asks.
    ThisProgram,
}

/// How something that uses a disk is ended. Each has the name that the kernel has for it at this moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// `sda2`
    Swap(String),
    /// `md127`
    Array(String),
    /// `vg0-root`
    Volume(String),
}

/// What uses a disk, collected from all that lies on it.
#[derive(Default)]
struct Used {
    by: BTreeSet<Use>,
    ends: Vec<(End, Use)>,
}

impl Used {
    /// The same RAID can lie on two partitions of a disk.
    fn ends(&mut self, how: End, by: &Use) {
        if !self.ends.iter().any(|(_, other)| other == by) {
            self.ends.push((how, by.clone()));
        }
    }

    fn add(&mut self, other: Used) {
        self.by.extend(other.by);
        for (how, by) in other.ends {
            self.ends(how, &by);
        }
    }
}

/// Something that gives its bytes from any place: an open disk, or an image that is still packed.
pub trait Bytes {
    /// Exactly `length` bytes from `at`.
    ///
    /// # Errors
    ///
    /// It ends before, or could not be read.
    fn bytes_at(&self, at: u64, length: u64) -> io::Result<Vec<u8>>;
}

impl Bytes for File {
    fn bytes_at(&self, at: u64, length: u64) -> io::Result<Vec<u8>> {
        read_at(self, at, length)
    }
}

/// Reads `length` bytes from `at`.
pub fn read_at(mut file: &File, at: u64, length: u64) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(at))?;
    let mut bytes = Vec::new();
    file.take(length).read_to_end(&mut bytes)?;
    if bytes.len() as u64 == length {
        Ok(bytes)
    } else {
        Err(io::ErrorKind::UnexpectedEof.into())
    }
}

/// What lies on the disk from `start`, `bytes` long.
pub fn look(file: &File, start: u64, bytes: u64) -> Content {
    let end = bytes.min(END);
    match (
        read_at(file, start, end),
        read_at(file, start + (bytes - end), end),
    ) {
        (Ok(first), Ok(last)) => content(&Ends { first, last, bytes }),
        (Err(_), _) | (_, Err(_)) => Content::NotRead,
    }
}

/// A line of a file of the kernel, without the space around it. An empty one says nothing.
pub fn attribute(path: &Path) -> Read<String> {
    text_of(path, ATTRIBUTE_MOST).and_then(|text| match text.trim() {
        "" => Read::NotThere,
        text => Read::Known(text.to_string()),
    })
}

pub fn number(path: &Path) -> Read<u64> {
    attribute(path).and_then(|text| {
        text.parse()
            .map_or(Read::NotKnown(Why::Unreadable), Read::Known)
    })
}

/// The names in a folder of the kernel, sorted.
pub fn names(folder: &Path) -> Read<Vec<String>> {
    let read = || -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(folder)? {
            // the kernel names no device with other letters than these
            names.push(
                entry?
                    .file_name()
                    .into_string()
                    .map_err(|_| io::ErrorKind::InvalidData)?,
            );
        }
        names.sort();
        Ok(names)
    };
    match read() {
        Ok(names) => Read::Known(names),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Read::NotThere,
        Err(error) => Read::NotKnown(Why::Failed(error.kind())),
    }
}

/// The page that a SCSI or SATA disk answers with: four bytes, whose last two are the length, then the serial number.
fn page(path: &Path) -> Read<String> {
    let bytes = match azlin_known::bytes_of(path, ATTRIBUTE_MOST) {
        // the answer of the kernel for a disk that has no such page
        Read::NotKnown(Why::Failed(io::ErrorKind::InvalidInput)) => return Read::NotThere,
        bytes => bytes,
    };
    bytes.and_then(|bytes| {
        let text = bytes.get(4..).map(|rest| {
            let length = bytes.get(2..4).map_or(0, |two| {
                two.iter()
                    .fold(0, |sum, byte| (sum << 8) | usize::from(*byte))
            });
            String::from_utf8_lossy(rest.get(..length).unwrap_or(rest)).into_owned()
        });
        match text
            .as_deref()
            .map(|text| text.trim_matches(|letter: char| letter.is_whitespace() || letter == '\0'))
        {
            Some("") => Read::NotThere,
            Some(text) => Read::Known(text.to_string()),
            None => Read::NotKnown(Why::Unreadable),
        }
    })
}

/// Whether a server could start from the disk. The first sector of a PC has a program and ends with two certain bytes. A firmware of the newer kind
/// reads a FAT file system instead.
fn starts(file: &File, holds: &Holds) -> Seen<Starts> {
    let contents: Vec<&Content> = match holds {
        Holds::Whole(content) => vec![content],
        Holds::Partitions(partitions) => partitions.iter().map(|part| &part.holds).collect(),
    };
    let is_fat = |content: &&Content| {
        matches!(
            content,
            Content::FileSystem {
                kind: Kind::Fat,
                ..
            }
        )
    };
    let Ok(first) = read_at(file, 0, SECTOR) else {
        return Seen::NotKnown;
    };
    let has_program = first.ends_with(&[0x55, 0xaa]) && first[..440].iter().any(|byte| *byte != 0);
    if has_program || contents.iter().any(is_fat) {
        Seen::Known(Starts::Perhaps)
    } else if contents.contains(&&Content::NotRead) {
        Seen::NotKnown
    } else {
        Seen::Known(Starts::Nothing)
    }
}

/// What the kernel says about a disk itself that keeps every image away.
fn unfit(of: &Path) -> BTreeSet<Unfit> {
    let sectors = match number(&of.join("queue/logical_block_size")) {
        Read::Known(SECTOR) => None,
        Read::Known(bytes) => Some(Unfit::LongSectors { bytes }),
        Read::NotThere | Read::NotKnown(_) => Some(Unfit::NotKnown),
    };
    let read_only = match number(&of.join("ro")) {
        Read::Known(0) => None,
        Read::Known(_) => Some(Unfit::ReadOnly),
        Read::NotThere | Read::NotKnown(_) => Some(Unfit::NotKnown),
    };
    sectors.into_iter().chain(read_only).collect()
}

/// What the partition table and its copy lie in, at each end of a disk.
const TABLE: u64 = 34 * SECTOR;

/// The digest over both places of the partition table.
fn table(file: &File, bytes: u64) -> Seen<Digest> {
    let read = || -> io::Result<Vec<u8>> {
        let last = bytes
            .checked_sub(TABLE)
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        Ok([read_at(file, 0, TABLE)?, read_at(file, last, TABLE)?].concat())
    };
    read().map_or(Seen::NotKnown, |both| Seen::Known(Digest::of(&both)))
}

/// The same for a blank disk.
pub fn blank_table() -> Seen<Digest> {
    let both = usize::try_from(2 * TABLE).unwrap_or(0);
    Seen::Known(Digest::of(&vec![0; both]))
}

/// What a storage node left on a disk. `file` is the open disk, and `bytes` its length.
fn node_parts(file: &io::Result<File>, bytes: u64, holds: &Holds) -> Seen<Vec<NodePart>> {
    let mut places: Vec<(u64, Content)> = match holds {
        Holds::Whole(content) => vec![(0, content.clone())],
        Holds::Partitions(partitions) => partitions
            .iter()
            .map(|partition| (partition.start, partition.holds.clone()))
            .collect(),
    };
    // a run that was cut leaves the data there without a table that names it
    if bytes > DATA_START && !places.iter().any(|(start, _)| *start == DATA_START) {
        let content = file.as_ref().map_or(Content::NotRead, |file| {
            look(file, DATA_START, bytes - DATA_START)
        });
        places.push((DATA_START, content));
    }
    let mut parts = Vec::new();
    for (start, content) in places {
        let (kind, label, id) = match content {
            Content::FileSystem { kind, label, id } => (kind, label, id),
            Content::Blank | Content::Other => continue,
            Content::NotRead => return Seen::NotKnown,
        };
        let is_data = DataLabel::parse(label.as_str()).is_some();
        if is_data && kind == Kind::Xfs && start == DATA_START {
            parts.push(NodePart::Data { label, id });
        } else if is_data || label.as_str() == META {
            parts.push(NodePart::Elsewhere { start, label, id });
        }
    }
    Seen::Known(parts)
}

/// The number of a disk.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Own {
    Serial(String),
    WorldWide(String),
    None,
    /// The disk may have one: reading it ended with an error.
    NotRead,
}

fn own_number(of: &Path) -> Own {
    let numbers = [
        attribute(&of.join("serial")),
        attribute(&of.join("device/serial")),
        page(&of.join("device/vpd_pg80")),
    ];
    for number in numbers {
        match number {
            Read::Known(number) => return Own::Serial(number),
            Read::NotThere => {}
            Read::NotKnown(_) => return Own::NotRead,
        }
    }
    let ids = [
        attribute(&of.join("wwid")),
        attribute(&of.join("device/wwid")),
    ];
    // the kernel answers with an error for a disk that has none
    ids.into_iter()
        .find_map(known)
        .map_or(Own::None, Own::WorldWide)
}

/// The name of a partition stands in a list of `KEY=value` lines.
fn partition_name(folder: &Path) -> Option<Shown> {
    match text_of(&folder.join("uevent"), ATTRIBUTE_MOST) {
        Read::Known(text) => Some(
            text.lines()
                .find_map(|line| line.strip_prefix("PARTNAME="))
                .unwrap_or_default()
                .into(),
        ),
        Read::NotThere | Read::NotKnown(_) => None,
    }
}

/// What uses which device of the kernel, by its numbers.
struct Users {
    of: BTreeMap<String, BTreeSet<Use>>,
}

/// What one has to know of the whole machine to say something about one disk.
struct Around {
    /// `None` when the kernel does not say it.
    users: Option<Users>,
    /// The numbers that more than one disk has.
    shared: BTreeSet<Own>,
}

pub fn known<T>(read: Read<T>) -> Option<T> {
    match read {
        Read::Known(value) => Some(value),
        Read::NotThere | Read::NotKnown(_) => None,
    }
}

impl Machine<'_> {
    pub fn at(&self, path: &str) -> PathBuf {
        self.top.join(path.trim_start_matches('/'))
    }

    /// The id that the kernel drew when this system started.
    pub fn start(&self) -> Read<Shown> {
        attribute(&self.at("proc/sys/kernel/random/boot_id")).map(Shown::from)
    }

    /// Where a disk is plugged in. `None` when the kernel does not say it.
    fn place(&self, of: &Path) -> Option<Place> {
        let top = fs::canonicalize(self.at("sys")).ok()?;
        let bus = fs::canonicalize(of.join("device")).ok()?;
        Some(Place {
            bus: bus.strip_prefix(top).ok()?.to_str()?.into(),
            start: known(self.start())?,
            count: known(number(&of.join("diskseq"))).map_or(Seen::NotKnown, Seen::Known),
        })
    }

    /// What a disk is, by its own number when no other disk has it, and by its place otherwise.
    fn identity(&self, of: &Path, shared: &BTreeSet<Own>) -> Identity {
        let own = own_number(of);
        let is_shared = shared.contains(&own);
        let place = self.place(of);
        let identity = match own {
            Own::Serial(number) if !is_shared => Some(Identity::Serial(number.into())),
            Own::WorldWide(number) if !is_shared => Some(Identity::WorldWide(number.into())),
            Own::Serial(number) | Own::WorldWide(number) => place.map(|place| Identity::Shared {
                number: number.into(),
                place,
            }),
            Own::None => place.map(Identity::Place),
            Own::NotRead => place.map(Identity::Unread),
        };
        identity.unwrap_or(Identity::NotRead)
    }

    /// The numbers that more than one disk has.
    fn shared(&self, disks: &[String]) -> BTreeSet<Own> {
        let (mut once, mut shared) = (BTreeSet::new(), BTreeSet::new());
        let folders = disks.iter().map(|name| self.block(name));
        // a RAID has no number of its own, and what is written on it says nothing about a disk
        for folder in folders.filter(|folder| folder.join("device").exists()) {
            match own_number(&folder) {
                own @ (Own::Serial(_) | Own::WorldWide(_)) => {
                    if !once.insert(own.clone()) {
                        shared.insert(own);
                    }
                }
                Own::None | Own::NotRead => {}
            }
        }
        shared
    }

    fn around(&self) -> Read<(Vec<String>, Around)> {
        names(&self.at("sys/block")).map(|mut names| {
            // an NVMe disk that can have two ways to it is there once more for each way, with the same number. Those entries only belong to the kernel
            names.retain(|name| {
                known(attribute(&self.block(name).join("hidden"))).as_deref() != Some("1")
            });
            let around = Around {
                users: self.users(),
                shared: self.shared(&names),
            };
            (names, around)
        })
    }

    fn block(&self, name: &str) -> PathBuf {
        self.at("sys/block").join(name)
    }

    /// The name and the numbers of the device behind `/dev/sda3` or `/dev/mapper/root`.
    fn device_of(&self, path: &str) -> Option<(String, String)> {
        let name = fs::canonicalize(self.at(path))
            .ok()?
            .file_name()?
            .to_str()?
            .to_string();
        let numbers = known(attribute(
            &self.at("sys/class/block").join(&name).join("dev"),
        ))?;
        Some((name, numbers))
    }

    /// What is mounted, and what the memory is moved to. `None` when the kernel does not say it.
    fn users(&self) -> Option<Users> {
        let mut users = Users {
            of: BTreeMap::new(),
        };
        let mounts = known(text_of(&self.at("proc/self/mountinfo"), 16 << 20))?;
        for line in mounts.lines() {
            // `36 35 8:2 / /home rw,noatime shared:1 - ext4 /dev/sda2 rw`: the part behind the dash begins at another place each time
            let mut words = line.split(' ');
            let (numbers, at) = (words.nth(2)?, words.nth(1)?);
            let source = line
                .split_once(" - ")
                .and_then(|(_, behind)| behind.split(' ').nth(1))?;
            // btrfs shows a number of its own, which is no device
            let device = if numbers.starts_with("0:") {
                match source
                    .starts_with("/dev/")
                    .then(|| self.device_of(source))
                    .flatten()
                {
                    Some((_, device)) => device,
                    // one in the memory, or one that does not say here which disks it has. [`Machine::ask`] finds out about those
                    None => continue,
                }
            } else {
                numbers.to_string()
            };
            let used = users.of.entry(device).or_default();
            used.insert(Use::Mounted { at: at.into() });
            if at == "/" {
                used.insert(Use::System);
            }
        }
        let swaps = match text_of(&self.at("proc/swaps"), 1 << 20) {
            Read::Known(text) => text,
            // a kernel that is built without it
            Read::NotThere => String::new(),
            Read::NotKnown(_) => return None,
        };
        for line in swaps.lines().skip(1) {
            let path = line.split_whitespace().next()?;
            // a file on a disk is not a device, and its disk is mounted anyway
            if let Some((name, device)) = path
                .starts_with("/dev/")
                .then(|| self.device_of(path))
                .flatten()
            {
                let swap = Use::Swap {
                    device: name.into(),
                };
                users.of.entry(device).or_default().insert(swap);
            }
        }
        Some(users)
    }

    /// The disks that a RAID or a volume lies on, by their names.
    fn disks_below(&self, name: &str, deep: usize) -> Option<BTreeSet<String>> {
        if deep > DEEPEST {
            return None;
        }
        let mut disks = BTreeSet::new();
        for part in known(names(&self.block(name).join("slaves")))? {
            let folder = fs::canonicalize(self.at("sys/class/block").join(&part)).ok()?;
            // a partition is a folder in the folder of its disk
            let is_partition = known(names(&folder))?
                .iter()
                .any(|name| name == "partition");
            let disk = if is_partition {
                folder.parent()?.file_name()?.to_str()?.to_string()
            } else {
                part
            };
            // a volume can lie on a RAID, which lies on disks
            match names(&self.block(&disk).join("slaves")) {
                Read::Known(below) if !below.is_empty() => {
                    disks.extend(self.disks_below(&disk, deep + 1)?);
                }
                Read::Known(_) | Read::NotThere => {
                    disks.insert(disk);
                }
                Read::NotKnown(_) => return None,
            }
        }
        Some(disks)
    }

    fn identities_below(&self, name: &str, shared: &BTreeSet<Own>) -> Option<Vec<Identity>> {
        let mut disks: Vec<Identity> = self
            .disks_below(name, 0)?
            .iter()
            .map(|disk| self.identity(&self.block(disk), shared))
            .collect();
        disks.sort();
        Some(disks)
    }

    /// The device `name` that lies on something with the content `holds`: what it is, and how it is ended.
    fn above(
        &self,
        name: &str,
        holds: &Content,
        shared: &BTreeSet<Own>,
    ) -> Option<(Use, Option<End>)> {
        let device = self.block(name);
        let folders = known(names(&device))?;
        let has = |folder: &str| folders.iter().any(|name| name == folder);
        match holds {
            Content::FileSystem {
                kind: Kind::Raid,
                id,
                ..
            } if has("md") => {
                let array = Array {
                    // it stands on the part of it that lies on our disk
                    id: id.clone(),
                    disks: self.identities_below(name, shared)?,
                };
                Some((Use::Array(array), Some(End::Array(name.to_string()))))
            }
            Content::FileSystem { .. } | Content::Blank | Content::Other | Content::NotRead
                if has("dm") =>
            {
                let own = known(text_of(&device.join("dm/name"), ATTRIBUTE_MOST))?;
                let volume = Volume {
                    name: known(attribute(&device.join("dm/name")))?.into(),
                    id: match attribute(&device.join("dm/uuid")) {
                        Read::Known(id) => id.into(),
                        Read::NotThere => "".into(),
                        Read::NotKnown(_) => return None,
                    },
                    disks: self.identities_below(name, shared)?,
                };
                let end = End::Volume(own.trim_end_matches('\n').to_string());
                Some((Use::Volume(volume), Some(end)))
            }
            Content::FileSystem { .. } | Content::Blank | Content::Other | Content::NotRead => {
                let device = name.into();
                Some((Use::PartOf { device }, None))
            }
        }
    }

    /// Goes from one device to all that lie on it, and collects what uses them. `holds` is what this program found on the device itself. Answers whether
    /// something uses this device.
    fn uses(
        &self,
        (users, shared): (&Users, &BTreeSet<Own>),
        folder: &Path,
        holds: &Content,
        deep: usize,
        into: &mut Used,
    ) -> Option<Named> {
        if deep > DEEPEST {
            return None;
        }
        let device = known(attribute(&folder.join("dev")))?;
        let mut named = Named::Nobody;
        for by in users.of.get(&device).into_iter().flatten() {
            if let Use::Swap { device } = by {
                into.ends(End::Swap(device.clone().into()), by);
            }
            into.by.insert(by.clone());
            named = Named::Somebody;
        }
        let above = match names(&folder.join("holders")) {
            Read::Known(above) => above,
            Read::NotThere => Vec::new(),
            Read::NotKnown(_) => return None,
        };
        for name in above {
            let (by, end) = self.above(&name, holds, shared)?;
            // what lies on it has to end before it does
            let of_it = self.uses(
                (users, shared),
                &self.block(&name),
                &Content::Other,
                deep + 1,
                into,
            )?;
            match of_it {
                Named::Somebody => {}
                // for example a ZFS pool in an encrypted volume
                Named::Nobody => self.ask(&name, into)?,
            }
            if let Some(end) = end {
                into.ends(end, &by);
            }
            into.by.insert(by);
            named = Named::Somebody;
        }
        Some(named)
    }

    /// Asks the kernel whether something has a device for itself. It is asked about a device that nobody is named for. A ZFS pool says in no file of the kernel which disks
    /// it has, and a btrfs on two disks names only the first one. `None` when the device does not open for another reason.
    fn ask(&self, name: &str, used: &mut Used) -> Option<()> {
        match self.system.is_free(&self.path(name)) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::ResourceBusy => {
                used.by.insert(Use::NotNamed);
            }
            Err(_) => return None,
        }
        Some(())
    }

    /// One disk. `file` is the open disk. `None` when it is no disk that an image can go to, for example a DVD drive.
    fn describe(
        &self,
        name: &str,
        file: &io::Result<File>,
        around: &Around,
        holder: Holder,
    ) -> Option<Read<Found>> {
        let folder = self.block(name);
        let failed = || Some(Read::NotKnown(Why::Unreadable));
        let folders = match names(&folder) {
            Read::Known(folders) => folders,
            // it was pulled out a moment ago
            Read::NotThere => return None,
            Read::NotKnown(why) => return Some(Read::NotKnown(why)),
        };
        // a RAID, a file that is used as a disk, or a part of the memory has no hardware behind it
        if !folders.iter().any(|name| name == "device") {
            return None;
        }
        // a SCSI device that is no disk says so with a number. Other kinds of disks have a word there, or nothing
        if let Read::Known(kind) = attribute(&folder.join("device/type")) {
            if kind.parse::<u8>().is_ok_and(|kind| kind != 0) {
                return None;
            }
        }
        let (Read::Known(sectors), Read::Known(device)) =
            (number(&folder.join("size")), attribute(&folder.join("dev")))
        else {
            return failed();
        };
        if sectors == 0 {
            // a reader without a card. A fixed disk that says so is broken
            return match attribute(&folder.join("removable")) {
                Read::Known(yes) if yes == "1" => None,
                Read::Known(_) | Read::NotThere | Read::NotKnown(_) => failed(),
            };
        }
        let bytes = sectors.saturating_mul(SECTOR);
        let holds = |start, bytes| {
            file.as_ref()
                .map_or(Content::NotRead, |file| look(file, start, bytes))
        };
        let mut partitions = Vec::new();
        // the folder of a partition has the name of the disk with a number behind it
        for device in folders.iter().filter(|part| part.starts_with(name)) {
            let part = folder.join(device);
            let Read::Known(number) = (match self::number(&part.join("partition")) {
                Read::NotThere => continue,
                read => read,
            }) else {
                return failed();
            };
            let (Read::Known(start), Read::Known(length), Some(name), Ok(number)) = (
                self::number(&part.join("start")),
                self::number(&part.join("size")),
                partition_name(&part),
                u32::try_from(number),
            ) else {
                return failed();
            };
            let (start, bytes) = (start.saturating_mul(SECTOR), length.saturating_mul(SECTOR));
            partitions.push((
                (device, part),
                Partition {
                    number,
                    start,
                    bytes,
                    name,
                    holds: holds(start, bytes),
                },
            ));
        }
        partitions.sort_by_key(|(_, partition)| partition.number);
        let whole = holds(0, bytes);
        let used = around.users.as_ref().and_then(|users| {
            let (mut used, of) = (Used::default(), (users, &around.shared));
            self.uses(of, &folder, &whole, 0, &mut used)?;
            // who has the whole disk has its partitions too, and the kernel then says of each that it is taken
            let asks = holder == Holder::Unknown && used.by.is_empty();
            for ((device, part), partition) in &partitions {
                let mut its = Used::default();
                self.uses(of, part, &partition.holds, 0, &mut its)?;
                if asks && its.by.is_empty() {
                    self.ask(device, &mut its)?;
                }
                used.add(its);
            }
            if asks && used.by.is_empty() {
                self.ask(name, &mut used)?;
            }
            Some(used)
        });
        let (used, ends) = used.map_or((Seen::NotKnown, Vec::new()), |used| {
            (Seen::Known(used.by.into_iter().collect()), used.ends)
        });
        let holds = if partitions.is_empty() {
            Holds::Whole(whole)
        } else {
            Holds::Partitions(
                partitions
                    .into_iter()
                    .map(|(_, partition)| partition)
                    .collect(),
            )
        };
        let model = known(attribute(&folder.join("device/model")))
            .map_or(Seen::NotKnown, |model| Seen::Known(model.into()));
        let starts = file
            .as_ref()
            .map_or(Seen::NotKnown, |file| starts(file, &holds));
        let room = match bytes.checked_sub(DATA_START) {
            Some(rest) if rest >= self.least.data => Room::ImageAndData,
            Some(_) | None => Room::ImageOnly,
        };
        Some(Read::Known(Found {
            disk: Disk {
                id: DiskId {
                    identity: self.identity(&folder, &around.shared),
                    bytes,
                    table: file
                        .as_ref()
                        .map_or(Seen::NotKnown, |file| table(file, bytes)),
                    node: node_parts(file, bytes, &holds),
                    holds,
                },
                model,
                used,
                unfit: unfit(&folder),
                room,
                starts,
            },
            name: name.to_string(),
            device,
            ends,
        }))
    }

    /// Where the device lies. The kernel writes `!` for a `/` in a name, as in `cciss!c0d0`.
    fn path(&self, name: &str) -> PathBuf {
        self.at("dev").join(name.replace('!', "/"))
    }

    /// The folder of the kernel about a disk of the list.
    pub fn folder(&self, name: &str) -> PathBuf {
        self.block(name)
    }

    /// Ends something that uses a disk. Nothing is written to the disk itself, except what a RAID notes there about its end.
    ///
    /// # Errors
    ///
    /// The kernel refused it, for example because something on it is mounted.
    pub fn end(&self, what: &End) -> io::Result<()> {
        match what {
            End::Swap(name) => self.system.end_swap(&self.path(name)),
            End::Array(name) => self
                .system
                .end_array(&self.block(name).join("md/array_state")),
            End::Volume(name) => self.system.end_volume(name),
        }
    }

    /// All disks. One that could not be read is in the list too: without it, the list would mislead the person.
    pub fn list(&self) -> Read<Vec<Item>> {
        self.around().map(|(names, around)| {
            names
                .into_iter()
                .filter_map(|name| {
                    // one that does not open is still a disk of the list, and its content is not known
                    let file = self.system.open(&self.path(&name));
                    self.describe(&name, &file, &around, Holder::Unknown)
                        .map(|found| match found {
                            Read::Known(found) => Item::Found(Box::new(found)),
                            Read::NotThere | Read::NotKnown(_) => {
                                Item::NotRead(name.as_str().into())
                            }
                        })
                })
                .collect()
        })
    }

    /// Opens a disk of the list for writing, for this program alone, and looks at it once more through the open file.
    ///
    /// # Errors
    ///
    /// The kernel refused it. With [`io::ErrorKind::ResourceBusy`] the disk or a part of it is in use.
    pub fn open_alone(&self, name: &str) -> io::Result<(File, Read<Found>)> {
        let file = self.system.open_alone(&self.path(name))?;
        let device = self.system.device(&file)?;
        let again = file.try_clone();
        let found = self.around().and_then(|(_, around)| {
            match self.describe(name, &again, &around, Holder::ThisProgram) {
                // another disk has the name now, or the open file is none of the disks
                Some(Read::Known(found)) if found.device != device => Read::NotThere,
                Some(found) => found,
                None => Read::NotThere,
            }
        });
        Ok((file, found))
    }
}

#[cfg(test)]
#[path = "disks_test.rs"]
mod disks_test;
