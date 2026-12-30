//! A machine whose disks are files, and whose kernel is a folder with the files that this program reads.

pub mod esp;

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read as _, Seek as _, SeekFrom, Write as _},
    os::unix::fs::{symlink, MetadataExt as _},
    path::{Path, PathBuf},
    rc::Rc,
};

use azlin_known::Read;
use azlin_orders::{testing::Owned, Act, Digest, Ended};
use azlin_proto::{
    image::{sign_image, Artifact, Channel, ImageManifest, FORMAT},
    profile::{Arch, CpuLevel},
    relkey::{fixture, Purpose, ReleaseKey},
};

use self::esp::Esp;
use super::{
    system::{Asked, Source, System},
    Least, Setup, Trust,
};
use crate::{
    Disk, DiskId, Done, Identity, Listed, No, NodeJson, Order, Rest, RestartNo, Seen, Server,
    SignedImage, Use,
};

pub const MIB: u64 = 1 << 20;
/// Long enough for a data partition behind the first GiB. The files have holes, so they take no room.
pub const LONG: u64 = 1100 * MIB;
pub const NODE: &str = "0a0b0c0d-0000-0000-0000-000000000001";
/// What the server of a test needs at least.
pub const LEAST: Least = Least {
    memory: 1 << 30,
    data: 64 * MIB,
};
/// What `ip` prints on a rented server: one address from the network, one from a file, and the ones that no person has to know.
pub const ADDRESSES: &str = "\
1: lo    inet 127.0.0.1/8 scope host lo\\       valid_lft forever preferred_lft forever
2: eth0    inet 203.0.113.7/32 brd 203.0.113.7 scope global dynamic eth0\\       valid_lft 86391sec preferred_lft 86391sec
2: eth0    inet6 2001:db8:7::9/64 scope global temporary dynamic \\       valid_lft 600sec preferred_lft 600sec
2: eth0    inet6 2001:db8:7::1/64 scope global \\       valid_lft forever preferred_lft forever
2: eth0    inet6 fe80::1/64 scope link \\       valid_lft forever preferred_lft forever
";
pub const ROUTES: &str = "default via 172.31.1.1 dev eth0 proto dhcp src 203.0.113.7 metric 100 \n";
pub const ROUTES6: &str =
    "default via fe80::1 dev eth0 proto static metric 1024 onlink pref medium\n";
/// The file with the id of this start of the system.
pub const START: &str = "proc/sys/kernel/random/boot_id";

/// What the test says about the kernel, and what it was asked.
#[derive(Default)]
pub struct Kernel {
    pub top: RefCell<PathBuf>,
    /// Disks and partitions that something uses, although no list says so.
    pub busy: RefCell<BTreeSet<String>>,
    /// The numbers of each file that stands for a disk. They belong to the file and not to its name, as the kernel has it.
    pub numbers: RefCell<BTreeMap<u64, String>>,
    /// The first bytes of a disk after a RAID on it has ended.
    pub notes: RefCell<Option<(PathBuf, Vec<u8>)>>,
    /// Is done right before a disk is opened for writing.
    pub before: RefCell<Option<Box<dyn FnOnce()>>>,
    /// The disk opens, and takes nothing.
    pub is_read_only: Cell<bool>,
    /// After writing, the disk has another byte at this place.
    pub loses: Cell<Option<u64>>,
    /// The names of what does not end.
    pub stays: RefCell<BTreeSet<String>>,
    /// So many times a partition is still in use when the kernel is to read the table again.
    pub held: Cell<usize>,
    /// What `ip` prints: the addresses, the routers for IPv4 and those for IPv6. `None`: the server does not have the program.
    pub ip: RefCell<Option<[String; 3]>>,
    pub no_restart: Cell<bool>,
    pub calls: RefCell<Vec<String>>,
}

impl Kernel {
    fn at(&self, path: &str) -> PathBuf {
        self.top.borrow().join(path)
    }

    /// Notes that this is to end. The kernel refuses it when the test says so.
    fn end(&self, name: &str) -> io::Result<()> {
        self.calls.borrow_mut().push(format!("end {name}"));
        if self.stays.borrow().contains(name) {
            Err(io::ErrorKind::ResourceBusy.into())
        } else {
            Ok(())
        }
    }

    /// Takes a device away that lies on others.
    fn remove(&self, name: &str) -> io::Result<()> {
        let device = self.at("sys/block").join(name);
        for part in fs::read_dir(device.join("slaves"))?.map(Result::unwrap) {
            let part = self.at("sys/class/block").join(part.file_name());
            fs::remove_file(part.join("holders").join(name))?;
        }
        fs::remove_file(self.at("sys/class/block").join(name))?;
        fs::remove_dir_all(device)
    }
}

/// The program and the test share one.
pub struct Shared(pub Rc<Kernel>);

impl System for Shared {
    fn network(&self, what: Asked) -> Read<String> {
        let [addresses, routes, routes6] = match &*self.0.ip.borrow() {
            Some(printed) => printed.clone(),
            None => return Read::NotThere,
        };
        Read::Known(match what {
            Asked::Addresses => addresses,
            Asked::Routes => routes,
            Asked::Routes6 => routes6,
        })
    }

    fn open(&self, disk: &Path) -> io::Result<File> {
        File::open(disk)
    }

    fn open_alone(&self, disk: &Path) -> io::Result<File> {
        if let Some(before) = self.0.before.borrow_mut().take() {
            before();
        }
        let name = disk.file_name().unwrap().to_str().unwrap();
        self.0.calls.borrow_mut().push(format!("open {name}"));
        if self.0.busy.borrow().contains(name) {
            return Err(io::ErrorKind::ResourceBusy.into());
        }
        OpenOptions::new()
            .read(true)
            .write(!self.0.is_read_only.get())
            .open(disk)
    }

    fn is_free(&self, device: &Path) -> io::Result<()> {
        if self
            .0
            .busy
            .borrow()
            .contains(device.file_name().unwrap().to_str().unwrap())
        {
            Err(io::ErrorKind::ResourceBusy.into())
        } else {
            Ok(())
        }
    }

    fn device(&self, disk: &File) -> io::Result<String> {
        let numbers = self.0.numbers.borrow();
        let mine = numbers.get(&disk.metadata()?.ino()).cloned();
        mine.ok_or(io::ErrorKind::InvalidInput.into())
    }

    fn read_from(&self, mut disk: &File, from: Source) -> io::Result<()> {
        if let (Source::Disk, Some(at)) = (from, self.0.loses.take()) {
            disk.seek(SeekFrom::Start(at))?;
            disk.write_all(&[0xa5])?;
        }
        Ok(())
    }

    /// As the kernel: the folders of the partitions follow the table on the disk.
    fn new_partitions(&self, mut disk: &File) -> io::Result<()> {
        if let Some(left) = self.0.held.get().checked_sub(1) {
            self.0.held.set(left);
            return Err(io::ErrorKind::ResourceBusy.into());
        }
        let device = self.device(disk)?;
        let names: Vec<_> = fs::read_dir(self.0.at("sys/block"))?
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        let name = names
            .into_iter()
            .find(|name| {
                fs::read_to_string(self.0.at("sys/block").join(name).join("dev"))
                    .unwrap()
                    .trim()
                    == device
            })
            .unwrap();
        let folder = self.0.at("sys/block").join(&name);
        for entry in fs::read_dir(&folder)?.map(Result::unwrap) {
            if entry.file_name().to_str().unwrap().starts_with(&name) {
                fs::remove_dir_all(entry.path())?;
            }
        }
        let mut table = vec![0; 34 * 512];
        disk.seek(SeekFrom::Start(0))?;
        disk.read_exact(&mut table)?;
        let long =
            |entry: &[u8], at: usize| u64::from_le_bytes(entry[at..at + 8].try_into().unwrap());
        for (index, entry) in table[1024..]
            .chunks_exact(128)
            .enumerate()
            .filter(|(_, entry)| entry[..16] != [0; 16])
        {
            let label: Vec<u16> = entry[56..]
                .chunks_exact(2)
                .map(|two| u16::from_le_bytes([two[0], two[1]]))
                .take_while(|unit| *unit != 0)
                .collect();
            let (start, end) = (long(entry, 32), long(entry, 40));
            partition(
                &self.0.at(""),
                &name,
                index + 1,
                (start, end + 1 - start),
                &String::from_utf16_lossy(&label),
            );
        }
        Ok(())
    }

    fn end_array(&self, state: &Path) -> io::Result<()> {
        let array = state.parent().and_then(Path::parent).unwrap();
        let name = array.file_name().unwrap().to_str().unwrap().to_string();
        self.0.end(&name)?;
        if let Some((disk, bytes)) = self.0.notes.borrow_mut().take() {
            OpenOptions::new()
                .write(true)
                .open(disk)?
                .write_all(&bytes)?;
        }
        self.0.remove(&name)
    }

    fn end_volume(&self, name: &str) -> io::Result<()> {
        self.0.end(name)?;
        for entry in fs::read_dir(self.0.at("sys/block"))?.map(Result::unwrap) {
            let its = entry.path().join("dm/name");
            if its.exists() && fs::read_to_string(its)?.trim() == name {
                return self.0.remove(entry.file_name().to_str().unwrap());
            }
        }
        Err(io::ErrorKind::NotFound.into())
    }

    fn end_swap(&self, device: &Path) -> io::Result<()> {
        let name = device.file_name().unwrap().to_str().unwrap();
        self.0.end(name)?;
        let swaps = self.0.at("proc/swaps");
        let left: Vec<String> = fs::read_to_string(&swaps)?
            .lines()
            .filter(|line| !line.starts_with(&format!("/dev/{name} ")))
            .map(str::to_string)
            .collect();
        fs::write(swaps, left.join("\n") + "\n")
    }

    fn wait(&self) {}

    fn restart(&self) -> Result<(), RestartNo> {
        self.0.calls.borrow_mut().push("restart".into());
        if self.0.no_restart.get() {
            Err(RestartNo::NotStarted)
        } else {
            Ok(())
        }
    }
}

fn file(path: PathBuf, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("{text}\n")).unwrap();
}

/// `place` is where it begins and how long it is, in sectors.
fn partition(top: &Path, disk: &str, number: usize, place: (u64, u64), name: &str) {
    let folder = top
        .join("sys/block")
        .join(disk)
        .join(format!("{disk}{number}"));
    fs::create_dir_all(folder.join("holders")).unwrap();
    let minor = fs::read_to_string(top.join("sys/block").join(disk).join("dev"))
        .unwrap()
        .trim()
        .to_string();
    file(folder.join("partition"), &number.to_string());
    file(folder.join("start"), &place.0.to_string());
    file(folder.join("size"), &place.1.to_string());
    file(folder.join("dev"), &format!("{minor}{number}"));
    file(
        folder.join("uevent"),
        &format!("DEVTYPE=partition\nPARTNAME={name}"),
    );
    let link = top.join("sys/class/block").join(format!("{disk}{number}"));
    if fs::symlink_metadata(&link).is_err() {
        symlink(&folder, link).unwrap();
    }
}

/// A rescue system with an owner.
pub struct Bed {
    /// The disk of the last order for an image, as the app of the person remembers it.
    pub written: RefCell<Identity>,
    pub owned: Owned<Setup>,
    pub kernel: Rc<Kernel>,
    pub key: ReleaseKey,
}

impl Bed {
    pub fn new(name: &str) -> Bed {
        let ((key, public), kernel) = (fixture(Purpose::Test, 1), Rc::new(Kernel::default()));
        let owned = Owned::new(
            name,
            Setup {
                system: Box::new(Shared(Rc::clone(&kernel))),
                top: PathBuf::new(),
                trust: Trust::Trial(vec![public]),
                least: LEAST,
            },
        );
        let top = owned.bed.at("/");
        owned.work.borrow_mut().top = top.clone();
        *kernel.top.borrow_mut() = top.clone();
        for folder in ["dev", "sys/block", "sys/class/block"] {
            fs::create_dir_all(top.join(folder)).unwrap();
        }
        *kernel.ip.borrow_mut() = Some([ADDRESSES, ROUTES, ROUTES6].map(str::to_string));
        let bed = Bed {
            written: RefCell::new(Identity::NotRead),
            owned,
            kernel,
            key,
        };
        bed.write("proc/meminfo", "MemTotal:        3915748 kB\nMemFree: 1 kB");
        bed.write("proc/cpuinfo", "flags\t\t: fpu sse2\nFeatures\t: fp asimd");
        bed.switch(0);
        bed.write(
            "etc/resolv.conf",
            "nameserver 127.0.0.53\nnameserver 9.9.9.9",
        );
        bed.card("eth0", 3, "96:00:03:a1:b2:c3", "virtio-pci");
        bed.mounts(&[]);
        bed.write(START, "691535fe-b8e1-4267-a3d3-4f5b1e62461e");
        bed.write("proc/swaps", "Filename Type Size Used Priority");
        bed
    }

    pub fn at(&self, path: &str) -> PathBuf {
        self.kernel.at(path)
    }

    pub fn write(&self, path: &str, text: &str) {
        file(self.at(path), text);
    }

    /// What is mounted beside the memory that a rescue system stands in.
    pub fn mounts(&self, lines: &[&str]) {
        let memory = "0:25 / / rw - tmpfs tmpfs rw";
        let lines: Vec<String> = [memory]
            .iter()
            .chain(lines)
            .map(|line| format!("36 35 {line}"))
            .collect();
        self.write("proc/self/mountinfo", &lines.join("\n"));
    }

    /// The firmware is of the newer kind, and its switch for signed systems stands at this value.
    pub fn switch(&self, value: u8) {
        self.write(&format!("{SWITCHES}/BootOrder"), "");
        fs::write(self.at(SWITCHES).join(SWITCH), [6, 0, 0, 0, value]).unwrap();
    }

    /// A place on the PCI bus with something in it. `class` is 01 for disks and 02 for a network.
    fn slot(&self, number: u32, class: &str, driver: &str) -> PathBuf {
        let slot = self.at("sys/devices").join(format!("slot-{number}"));
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("class"), format!("0x{class}0000\n")).unwrap();
        symlink("../../bus/pci", slot.join("subsystem")).unwrap();
        symlink(
            format!("../../bus/pci/drivers/{driver}"),
            slot.join("driver"),
        )
        .unwrap();
        slot
    }

    /// Another driver for the device in this place.
    pub fn driver(&self, number: u32, driver: &str) {
        let link = self.at("sys/devices").join(format!("slot-{number}/driver"));
        fs::remove_file(&link).unwrap();
        symlink(format!("../../bus/pci/drivers/{driver}"), link).unwrap();
    }

    pub fn card(&self, name: &str, number: u32, mac: &str, driver: &str) {
        let slot = self.slot(number, "02", driver);
        // as a virtual card has it: another device lies between
        fs::create_dir_all(slot.join("virtio0")).unwrap();
        symlink("../../bus/virtio", slot.join("virtio0/subsystem")).unwrap();
        symlink(
            "../../bus/virtio/drivers/virtio_net",
            slot.join("virtio0/driver"),
        )
        .unwrap();
        let folder = format!("sys/class/net/{name}");
        for (path, text) in [("type", "1"), ("address", mac), ("carrier", "1")] {
            self.write(&format!("{folder}/{path}"), text);
        }
        symlink(slot.join("virtio0"), self.at(&folder).join("device")).unwrap();
    }

    pub fn look(&self, image: SignedImage) -> Server {
        match self.owned.own(Order::LookAtServer { image }) {
            Ended::Done(Done::Server(server)) => server,
            other => panic!("{other:?}"),
        }
    }

    /// A blank disk. `number` is the first one of its device. With an empty `serial` it has none, as a disk of a rented server.
    pub fn disk(&self, name: &str, number: u32, serial: &str, bytes: u64) {
        let file = File::create(self.at("dev").join(name)).unwrap();
        file.set_len(bytes).unwrap();
        self.kernel
            .numbers
            .borrow_mut()
            .insert(file.metadata().unwrap().ino(), format!("{number}:0"));
        let slot = self.slot(number, "01", "ahci");
        fs::create_dir_all(self.at("sys/block").join(name)).unwrap();
        symlink(slot, self.at("sys/block").join(name).join("device")).unwrap();
        for (path, text) in [
            ("dev", format!("{number}:0")),
            ("size", (bytes / 512).to_string()),
            ("serial", serial.to_string()),
            ("diskseq", number.to_string()),
            ("device/model", "QEMU HARDDISK".to_string()),
            ("device/type", "0".to_string()),
            ("queue/logical_block_size", "512".to_string()),
            ("ro", "0".to_string()),
        ] {
            self.write(&format!("sys/block/{name}/{path}"), &text);
        }
        fs::create_dir_all(self.at("sys/block").join(name).join("holders")).unwrap();
        symlink(
            self.at("sys/block").join(name),
            self.at("sys/class/block").join(name),
        )
        .unwrap();
    }

    pub fn partition(&self, disk: &str, number: usize, start: u64, sectors: u64, name: &str) {
        partition(&self.at(""), disk, number, (start, sectors), name);
    }

    /// A RAID over these partitions or disks.
    pub fn array(&self, name: &str, parts: &[&str]) {
        self.write(&format!("sys/block/{name}/md/array_state"), "clean");
        self.above(name, "9:127", parts);
    }

    /// A volume over these partitions, disks or arrays. `device` is the name that the kernel gives it, `dm-0`.
    pub fn volume(&self, device: &str, name: &str, parts: &[&str]) {
        self.write(&format!("sys/block/{device}/dm/name"), name);
        self.write(
            &format!("sys/block/{device}/dm/uuid"),
            &format!("LVM-{name}"),
        );
        self.above(device, &device.replace("dm-", "253:"), parts);
    }

    fn above(&self, name: &str, numbers: &str, parts: &[&str]) {
        self.write(&format!("sys/block/{name}/dev"), numbers);
        fs::create_dir_all(self.at("sys/block").join(name).join("holders")).unwrap();
        symlink(
            self.at("sys/block").join(name),
            self.at("sys/class/block").join(name),
        )
        .unwrap();
        for part in parts {
            let part_at = fs::canonicalize(self.at("sys/class/block").join(part)).unwrap();
            fs::create_dir_all(self.at("sys/block").join(name).join("slaves")).unwrap();
            symlink(
                &part_at,
                self.at("sys/block").join(name).join("slaves").join(part),
            )
            .unwrap();
            symlink(
                self.at("sys/block").join(name),
                part_at.join("holders").join(name),
            )
            .unwrap();
        }
    }

    pub fn bytes(&self, disk: &str, at: u64, length: usize) -> Vec<u8> {
        let mut file = File::open(self.at("dev").join(disk)).unwrap();
        file.seek(SeekFrom::Start(at)).unwrap();
        let mut bytes = vec![0; length];
        file.read_exact(&mut bytes).unwrap();
        bytes
    }

    pub fn put(&self, disk: &str, at: u64, bytes: &[u8]) {
        let mut file = OpenOptions::new()
            .write(true)
            .open(self.at("dev").join(disk))
            .unwrap();
        file.seek(SeekFrom::Start(at)).unwrap();
        file.write_all(bytes).unwrap();
    }

    pub fn listed(&self) -> Vec<Listed> {
        match self.owned.own(Order::ListDisks) {
            Ended::Done(Done::Disks(disks)) => disks,
            other => panic!("{other:?}"),
        }
    }

    pub fn list(&self) -> Vec<Disk> {
        let disk = |listed| match listed {
            Listed::Disk(disk) => disk,
            Listed::NotRead { name } => panic!("{name:?} was not read"),
        };
        self.listed().into_iter().map(disk).collect()
    }

    /// The disk with this serial number, as the person was shown it.
    pub fn id(&self, serial: &str) -> DiskId {
        let is = |disk: &Disk| disk.id.identity == Identity::Serial(serial.into());
        self.list().into_iter().find(is).unwrap().id
    }

    /// The only disk that has no serial number, as the person was shown it.
    pub fn id_without_serial(&self) -> DiskId {
        let is = |disk: &Disk| matches!(disk.id.identity, Identity::Place(_));
        self.list().into_iter().find(is).unwrap().id
    }

    pub fn used(&self, serial: &str) -> Seen<Vec<Use>> {
        let is = |disk: &Disk| disk.id.identity == Identity::Serial(serial.into());
        self.list().into_iter().find(is).unwrap().used
    }

    pub fn signed(&self, packed: &[u8]) -> SignedImage {
        signed(
            &self.key,
            Channel::Dev,
            Arch::of_this_build().unwrap(),
            packed,
        )
    }

    /// The order for the good image, and the file behind it.
    pub fn write_image(&self, disk: &DiskId, rest: Rest) -> Ended<Done, No> {
        let packed = pack(&image());
        self.write_with(disk, rest, self.signed(&packed), &packed)
    }

    pub fn write_with(
        &self,
        disk: &DiskId,
        rest: Rest,
        image: SignedImage,
        packed: &[u8],
    ) -> Ended<Done, No> {
        *self.written.borrow_mut() = disk.identity.clone();
        let order = Order::WriteImage {
            disk: disk.clone(),
            image,
            sha384: Digest::of(packed),
            bytes: packed.len() as u64,
            rest,
        };
        self.send(order, packed)
    }

    /// The order for the settings.
    pub fn settings_for(&self, image: Digest) -> Order {
        Order::FirstSettings {
            image,
            disk: self.written.borrow().clone(),
            node: settings(),
        }
    }

    /// The order for the restart.
    pub fn restart_for(&self, image: Digest) -> Order {
        Order::Restart {
            image,
            disk: self.written.borrow().clone(),
        }
    }

    pub fn send(&self, order: Order, file: &[u8]) -> Ended<Done, No> {
        let bytes = [&self.owned.bytes(&Act::Own(order))[..], file].concat();
        azlin_orders::testing::read(&self.owned.take(&bytes))
    }

    /// Whether nothing on this disk is other than zero, at the places that an image or a table would change.
    pub fn is_untouched(&self, disk: &str, before: &[u8]) {
        assert_eq!(self.bytes(disk, 0, before.len()), before);
        assert!(!self
            .kernel
            .calls
            .borrow()
            .iter()
            .any(|call| call == "restart"));
    }
}

/// The drivers that the image has.
pub const DRIVERS: [&str; 2] = ["ahci", "virtio-pci"];
const SWITCHES: &str = "sys/firmware/efi/efivars";
const SWITCH: &str = "SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c";

/// The list of files of a release with this disk image, signed.
pub fn signed(key: &ReleaseKey, channel: Channel, arch: Arch, packed: &[u8]) -> SignedImage {
    signed_as(key, channel, arch, arch.baseline(), packed)
}

/// The same for processors of this level.
pub fn signed_as(
    key: &ReleaseKey,
    channel: Channel,
    arch: Arch,
    level: CpuLevel,
    packed: &[u8],
) -> SignedImage {
    let list = ImageManifest {
        format: FORMAT.into(),
        image_slug: format!("generic-{}-{}", arch.as_str(), level.as_str()),
        version: "v1.2.0".into(),
        arch: arch.as_str().into(),
        cpu_baseline: level.as_str().into(),
        commit: "c0ffee".into(),
        source_date_epoch: 1,
        inputs: Default::default(),
        channel,
        approvers_min: 1,
        trust: None,
        floor: None,
        min_from: None,
        drivers: DRIVERS.map(str::to_string).to_vec(),
        firmware: vec![],
        profiles: vec![],
        artifacts: vec![Artifact::of("disk", packed)],
    };
    let manifest = list.to_bytes();
    SignedImage {
        signature: sign_image(key, &manifest),
        manifest: String::from_utf8(manifest).unwrap(),
    }
}

pub fn pack(image: &[u8]) -> Vec<u8> {
    zstd::encode_all(image, 3).unwrap()
}

/// The settings of a server. The code is a secret.
pub const CODE: &str = "azlin-join-v1:a-secret-of-this-server";

pub fn settings() -> NodeJson {
    let text = format!(
        r#"{{"v":1,"join_code":"{CODE}","net":[{{"card":"96:00:03:a1:b2:c3","fixed":[{{"addr":"203.0.113.7/24","gw":"203.0.113.1"}}]}}]}}"#
    );
    serde_json::from_str(&text).unwrap()
}

/// An image of 5 MiB: a table with two partitions, the boot partition with its files, and something in each MiB.
pub fn image() -> Vec<u8> {
    let mut image: Vec<u8> = (0..5 * MIB)
        .map(|at| u8::try_from((at / 4096 + at) % 251).unwrap())
        .collect();
    image[..34 * 512].fill(0);
    image[446 + 4] = 0xee;
    image[510..512].copy_from_slice(&[0x55, 0xaa]);
    let mut entries = vec![0; 128 * 128];
    for (at, (start, end, name)) in [(2048_u64, 4095_u64, "BIOSBOOT"), (4096, 10_206, "AZLINESP")]
        .into_iter()
        .enumerate()
    {
        let entry = &mut entries[at * 128..(at + 1) * 128];
        entry[..32].fill(7);
        entry[32..40].copy_from_slice(&start.to_le_bytes());
        entry[40..48].copy_from_slice(&end.to_le_bytes());
        for (letter, unit) in name.encode_utf16().enumerate() {
            entry[56 + 2 * letter..58 + 2 * letter].copy_from_slice(&unit.to_le_bytes());
        }
    }
    let mut head = vec![0; 92];
    head[..8].copy_from_slice(b"EFI PART");
    head[8..16].copy_from_slice(&[0, 0, 1, 0, 92, 0, 0, 0]);
    let sectors = 5 * MIB / 512;
    for (at, value) in [
        (24, 1),
        (32, sectors - 1),
        (40, 34),
        (48, sectors - 34),
        (72, 2),
    ] {
        head[at..at + 8].copy_from_slice(&u64::to_le_bytes(value));
    }
    for (at, value) in [(80, 128), (84, 128), (88, crc32fast::hash(&entries))] {
        head[at..at + 4].copy_from_slice(&u32::to_le_bytes(value));
    }
    let sum = crc32fast::hash(&head);
    head[16..20].copy_from_slice(&sum.to_le_bytes());
    image[512..512 + 92].copy_from_slice(&head);
    image[1024..1024 + entries.len()].copy_from_slice(&entries);
    // the file system is short, and what lies behind its files stays as it was
    let esp = Esp::new().0;
    let used = Esp::at(64);
    image[2 << 20..][..used].copy_from_slice(&esp[..used]);
    image
}

/// The first bytes of an XFS. `id` ends with the last byte of [`NODE`].
pub fn xfs(label: &str) -> Vec<u8> {
    let mut block = vec![0; 512];
    block[..4].copy_from_slice(b"XFSB");
    block[32..36].copy_from_slice(&[0x0a, 0x0b, 0x0c, 0x0d]);
    block[47] = 1;
    block[108..108 + label.len()].copy_from_slice(label.as_bytes());
    block
}

/// The first bytes of a part of a RAID, version 1.2: they stand 4 KiB behind the start.
pub fn raid(name: &str) -> Vec<u8> {
    let mut block = vec![0; 8192];
    block[4096..4100].copy_from_slice(&[0xfc, 0x4e, 0x2b, 0xa9]);
    block[4112..4128].fill(0x11);
    block[4128..4128 + name.len()].copy_from_slice(name.as_bytes());
    block
}
