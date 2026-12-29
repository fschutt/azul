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
use azlin_proto::scrub::visible;

use super::{
    content::{content, Ends, END},
    system::System,
};
use crate::{Array, Content, Disk, DiskId, Holds, Identity, Kind, Partition, Place, Seen, Use};

/// No attribute of a device is longer.
const ATTRIBUTE_MOST: u64 = 64 << 10;
/// `/sys` counts in these, also for a disk with longer sectors.
pub const SECTOR: u64 = 512;
/// How deep one device can lie on another: an encrypted volume of a volume group on a RAID has three.
const DEEPEST: usize = 8;

/// The machine as the kernel shows it. A test brings folders of its own.
pub struct Machine<'a> {
    pub system: &'a dyn System,
    /// `/` on a server.
    pub top: &'a Path,
}

/// A disk with the way to it. The name counts for this moment only.
pub struct Found {
    pub disk: Disk,
    /// `sda`
    pub name: String,
    /// `8:0`, the numbers of the device.
    pub device: String,
    /// The length of its sectors, in bytes.
    pub sectors: Read<u64>,
    /// The RAID arrays on it, by the names that they have at this moment.
    pub arrays: BTreeMap<String, Array>,
}

/// What uses a disk, collected from all that lies on it.
#[derive(Default)]
struct Used {
    by: BTreeSet<Use>,
    arrays: BTreeMap<String, Array>,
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
fn attribute(path: &Path) -> Read<String> {
    text_of(path, ATTRIBUTE_MOST).and_then(|text| match text.trim() {
        "" => Read::NotThere,
        text => Read::Known(visible(text)),
    })
}

fn number(path: &Path) -> Read<u64> {
    attribute(path).and_then(|text| {
        text.parse()
            .map_or(Read::NotKnown(Why::Unreadable), Read::Known)
    })
}

/// The names in a folder of the kernel, sorted.
fn names(folder: &Path) -> Read<Vec<String>> {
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
    azlin_known::bytes_of(path, ATTRIBUTE_MOST).and_then(|bytes| {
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
            Some(text) => Read::Known(visible(text)),
            None => Read::NotKnown(Why::Unreadable),
        }
    })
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

/// The serial number of a disk, or what stands for it. `None` when it has none of its own, and only its place is left.
fn own_identity(of: &Path) -> Option<Identity> {
    let numbers = [
        attribute(&of.join("serial")),
        attribute(&of.join("device/serial")),
        page(&of.join("device/vpd_pg80")),
    ];
    for number in numbers {
        match number {
            Read::Known(number) => return Some(Identity::Serial(number)),
            Read::NotThere => {}
            // the disk may have one, and then its place alone would tell the person less than there is to know
            Read::NotKnown(_) => return Some(Identity::NotRead),
        }
    }
    let ids = [
        attribute(&of.join("wwid")),
        attribute(&of.join("device/wwid")),
    ];
    // the kernel answers with an error for a disk that has none
    ids.into_iter().find_map(known).map(Identity::WorldWide)
}

/// The name of a partition stands in a list of `KEY=value` lines.
fn partition_name(folder: &Path) -> Option<String> {
    match text_of(&folder.join("uevent"), ATTRIBUTE_MOST) {
        Read::Known(text) => Some(
            text.lines()
                .find_map(|line| line.strip_prefix("PARTNAME="))
                .map(visible)
                .unwrap_or_default(),
        ),
        Read::NotThere | Read::NotKnown(_) => None,
    }
}

/// What uses which device of the kernel, by its numbers.
struct Users {
    of: BTreeMap<String, BTreeSet<Use>>,
}

fn known<T>(read: Read<T>) -> Option<T> {
    match read {
        Read::Known(value) => Some(value),
        Read::NotThere | Read::NotKnown(_) => None,
    }
}

impl Machine<'_> {
    fn at(&self, path: &str) -> PathBuf {
        self.top.join(path.trim_start_matches('/'))
    }

    /// The id that the kernel drew when this system started.
    pub fn start(&self) -> Read<String> {
        attribute(&self.at("proc/sys/kernel/random/boot_id"))
    }

    /// Where a disk is plugged in. `None` when the kernel does not say it.
    fn place(&self, of: &Path) -> Option<Place> {
        let top = fs::canonicalize(self.at("sys")).ok()?;
        let bus = fs::canonicalize(of.join("device")).ok()?;
        Some(Place {
            bus: visible(bus.strip_prefix(top).ok()?.to_str()?),
            start: known(self.start())?,
            count: known(number(&of.join("diskseq"))).map_or(Seen::NotKnown, Seen::Known),
        })
    }

    fn identity(&self, of: &Path) -> Identity {
        own_identity(of)
            .or_else(|| self.place(of).map(Identity::Place))
            .unwrap_or(Identity::NotRead)
    }

    fn block(&self, name: &str) -> PathBuf {
        self.at("sys/block").join(name)
    }

    /// The numbers of the device behind `/dev/sda3` or `/dev/mapper/root`.
    fn device_of(&self, path: &str) -> Option<String> {
        let name = fs::canonicalize(self.at(path))
            .ok()?
            .file_name()?
            .to_str()?
            .to_string();
        known(attribute(
            &self.at("sys/class/block").join(name).join("dev"),
        ))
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
                    Some(device) => device,
                    // a file system without a disk, for example one in the memory
                    None => continue,
                }
            } else {
                numbers.to_string()
            };
            let used = users.of.entry(device).or_default();
            used.insert(Use::Mounted { at: visible(at) });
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
            if let Some(device) = path
                .starts_with("/dev/")
                .then(|| self.device_of(path))
                .flatten()
            {
                users.of.entry(device).or_default().insert(Use::Swap);
            }
        }
        Some(users)
    }

    /// The disks that a RAID lies on, by their names, for each part of it.
    fn disks_below(&self, name: &str) -> Option<BTreeSet<String>> {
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
            disks.insert(disk);
        }
        Some(disks)
    }

    /// The RAID with this name, for example `md127`. `id` stands on the part of it that lies on our disk.
    fn array(&self, name: &str, id: &str) -> Option<Array> {
        let mut disks: Vec<Identity> = self
            .disks_below(name)?
            .iter()
            .map(|disk| self.identity(&self.block(disk)))
            .collect();
        disks.sort();
        Some(Array {
            id: id.to_string(),
            disks,
        })
    }

    /// Goes from one device to all that lie on it, and collects what uses them. `holds` is what this program found on the device itself.
    fn uses(
        &self,
        users: &Users,
        folder: &Path,
        holds: &Content,
        deep: usize,
        into: &mut Used,
    ) -> Option<()> {
        if deep > DEEPEST {
            return None;
        }
        into.by.extend(
            users
                .of
                .get(&known(attribute(&folder.join("dev")))?)
                .into_iter()
                .flatten()
                .cloned(),
        );
        let above = match names(&folder.join("holders")) {
            Read::Known(above) => above,
            Read::NotThere => Vec::new(),
            Read::NotKnown(_) => return None,
        };
        for name in above {
            let device = self.block(&name);
            let is_raid = known(names(&device))?.iter().any(|name| name == "md");
            into.by.insert(match holds {
                Content::FileSystem {
                    kind: Kind::Raid,
                    id,
                    ..
                } if is_raid => {
                    let array = self.array(&name, id)?;
                    into.arrays.insert(name.clone(), array.clone());
                    Use::Array(array)
                }
                Content::FileSystem { .. } | Content::Blank | Content::Other | Content::NotRead => {
                    Use::PartOf {
                        device: visible(&name),
                    }
                }
            });
            self.uses(users, &device, &Content::Other, deep + 1, into)?;
        }
        Some(())
    }

    /// One disk. `file` is the open disk. `None` when it is no disk that an image can go to, for example a DVD drive.
    fn describe(
        &self,
        name: &str,
        file: &io::Result<File>,
        users: Option<&Users>,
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
            // a reader without a card
            return None;
        }
        let bytes = sectors.saturating_mul(SECTOR);
        let holds = |start, bytes| {
            file.as_ref()
                .map_or(Content::NotRead, |file| look(file, start, bytes))
        };
        let mut partitions = Vec::new();
        // the folder of a partition has the name of the disk with a number behind it
        for part in folders.iter().filter(|part| part.starts_with(name)) {
            let part = folder.join(part);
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
                part,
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
        let used = users.and_then(|users| {
            let mut used = Used::default();
            self.uses(users, &folder, &whole, 0, &mut used)?;
            for (part, partition) in &partitions {
                self.uses(users, part, &partition.holds, 0, &mut used)?;
            }
            Some(used)
        });
        let (used, arrays) = used.map_or((Seen::NotKnown, BTreeMap::new()), |used| {
            (Seen::Known(used.by.into_iter().collect()), used.arrays)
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
        let model =
            known(attribute(&folder.join("device/model"))).map_or(Seen::NotKnown, Seen::Known);
        Some(Read::Known(Found {
            disk: Disk {
                id: DiskId {
                    identity: self.identity(&folder),
                    bytes,
                    table: file
                        .as_ref()
                        .map_or(Seen::NotKnown, |file| table(file, bytes)),
                    holds,
                },
                model,
                used,
            },
            name: name.to_string(),
            device,
            sectors: number(&folder.join("queue/logical_block_size")),
            arrays,
        }))
    }

    fn path(&self, name: &str) -> PathBuf {
        self.at("dev").join(name)
    }

    /// Ends the RAID with this name.
    ///
    /// # Errors
    ///
    /// The kernel refused it: it is mounted, or used in another way.
    pub fn end_array(&self, name: &str) -> io::Result<()> {
        self.system
            .end_array(&self.block(name).join("md/array_state"))
    }

    /// All disks. [`Read::NotKnown`] when one of them could not be read: a list with a disk missing would mislead the person.
    pub fn list(&self) -> Read<Vec<Found>> {
        let users = self.users();
        names(&self.at("sys/block")).and_then(|names| {
            let mut disks = Vec::new();
            for name in names {
                // one that does not open is still in the list, and its content is not known
                match self.describe(&name, &self.system.open(&self.path(&name)), users.as_ref()) {
                    Some(Read::Known(found)) => disks.push(found),
                    None => {}
                    Some(Read::NotThere) => return Read::NotKnown(Why::NoAnswer),
                    Some(Read::NotKnown(why)) => return Read::NotKnown(why),
                }
            }
            Read::Known(disks)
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
        let found = match self.describe(name, &again, self.users().as_ref()) {
            // another disk has the name now, or the open file is none of the disks
            Some(Read::Known(found)) if found.device != device => Read::NotThere,
            Some(found) => found,
            None => Read::NotThere,
        };
        Ok((file, found))
    }
}

#[cfg(test)]
#[path = "disks_test.rs"]
mod disks_test;
