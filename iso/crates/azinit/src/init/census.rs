//! One look at the node's block devices (REVIEW28 X-AR4-27, B7-15; ARCH28 RF33 stage 3). A boot
//! read every device four times - for the ESP, for the data disks, for the metadata SSD and for the
//! blank list - each pass with its own bounded calls, so a hung device cost one stuck call in
//! each and the passes could disagree about what the node holds. Now one pass reads each device
//! once, in one bounded call keyed by the device ([`super::sys::run_bounded`]: a device that hangs
//! costs one thread however often it is looked at), and everything init wants to know comes out of
//! the [`Census`]: the XFS labels (the data disks, the metadata SSD), the FAT labels (the ESPs), the
//! whole disks that are blank and the labels the node carries ([`LabelsAnswer`], for s3d).
//!
//! init reads none of it itself: for each device it starts `azinit disk`, which has no rights and no
//! other file (`disk_program`), and what comes back is checked. The program reads the first sector,
//! and from it both labels (the XFS superblock and the FAT boot sector start there). A device whose
//! first sector is all zero is read at both ends (`labels::BLANK_HEAD` each) to tell whether it is
//! blank; one that holds anything at its start is not read further, so a pass over twelve data
//! disks is twelve reads of 512 bytes.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use azlin_proto::node_toml::labels::{self, DataLabel};
use azlin_proto::units::{NodeClock, UnixSecs};

use super::disk_program::{ask, Holds, Start, Volume};
use super::reconcile::Once;
use super::sys::{self, Bounded};
use super::{disks, parse};
use crate::initwarn;
use crate::s3d::health::{LabelState, LabeledDisk, LabelsAnswer};
use crate::s3d::inventory::FsId;

/// How long one device's read may take.
pub const PROBE_LIMIT: Duration = Duration::from_secs(10);

/// Says what the census found of a device that did not answer, once (and again after ten minutes):
/// a retry - the look for node.toml, a reconciler - takes a census every few seconds, and a device
/// that hangs must not fill the ring with the same line.
fn say_once(text: &str) {
    static SAID: Mutex<Once> = Mutex::new(Once::new());
    let fresh = SAID
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .fresh(text, Instant::now());
    if fresh {
        initwarn!("{text}");
    }
}

/// What the look at one device came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen {
    /// Its first sector was read.
    Read {
        /// The XFS file system that starts there, when there is one.
        xfs: Option<Xfs>,
        /// The FAT volume label, when it holds FAT.
        fat: Option<String>,
        /// Whether a whole disk is blank (both ends zero); none for a partition, and none when the
        /// ends did not read (a disk that does not read is never blank).
        blank: Option<bool>,
    },
    /// The read did not finish within its limit, or an earlier one still hangs.
    Stuck,
    /// The device did not open or did not read (no medium, a device that went away).
    Unreadable,
}

/// An XFS file system, as its first sector describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Xfs {
    pub label: String,
    pub id: FsId,
}

impl From<Volume> for Xfs {
    fn from(Volume { label, id }: Volume) -> Xfs {
        Xfs {
            label,
            id: FsId::new(id),
        }
    }
}

#[cfg(test)]
impl Xfs {
    /// A file system with this label. Another label is another file system.
    pub(crate) fn labelled(label: &str) -> Xfs {
        let mut id = [0; 16];
        for (to, from) in id.iter_mut().zip(label.bytes().rev()) {
            *to = from;
        }
        Xfs {
            label: label.to_string(),
            id: FsId::new(id),
        }
    }
}

/// One block device and what is on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probed {
    /// The kernel name (`sda`, `nvme0n1p3`).
    pub name: String,
    /// Whether it is a whole disk's name ([`parse::whole_disk_name`]).
    pub whole: bool,
    pub seen: Seen,
}

/// What a read of the devices found: the same list everyone asks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Census {
    pub devices: Vec<Probed>,
    /// The devices that did not answer in this look and carried a data label when they last did
    /// ([`Held`]), with their file systems: they hold it still, though this look cannot read it
    /// (X-DELTA-NODE-INIT-13).
    pub silent: Vec<(String, Xfs)>,
}

/// The file system with a data label that each device carried when it last answered. A disk whose read hangs is "unknown"
/// to a look, and a label that only it carried was free in that look: a format handed it to a new
/// disk, and when the old disk answered again the label was on two devices, the mounted one
/// included (X-DELTA-NODE-INIT-13). A device that does not answer keeps the label it had; one that
/// is gone from the look holds nothing (a disk that was pulled and replaced gives its label back).
#[derive(Debug, Default)]
pub struct Held {
    by_device: BTreeMap<String, Xfs>,
}

impl Held {
    /// An empty memory.
    pub const fn new() -> Held {
        Held {
            by_device: BTreeMap::new(),
        }
    }

    /// Takes in a look at `devices`: a device that answered carries what it read (no label: none),
    /// one that did not keeps what it had, one that is not in the look any more holds nothing.
    /// Returns the devices that did not answer and hold a label, with what they hold.
    pub fn note(&mut self, devices: &[Probed]) -> Vec<(String, Xfs)> {
        self.by_device
            .retain(|name, _| devices.iter().any(|d| d.name == *name));
        let mut silent = Vec::new();
        for d in devices {
            match &d.seen {
                Seen::Read { xfs, .. } => match xfs.as_ref().filter(|x| is_data(&x.label)) {
                    Some(xfs) => {
                        self.by_device.insert(d.name.clone(), xfs.clone());
                    }
                    None => {
                        self.by_device.remove(&d.name);
                    }
                },
                Seen::Stuck | Seen::Unreadable => {
                    if let Some(xfs) = self.by_device.get(&d.name) {
                        silent.push((d.name.clone(), xfs.clone()));
                    }
                }
            }
        }
        silent
    }
}

fn is_data(label: &str) -> bool {
    DataLabel::parse(label).is_some()
}

/// What the looks of this boot saw: [`Census::take_saying`] feeds it.
static HELD: Mutex<Held> = Mutex::new(Held::new());

/// What one device's read needs of the machine: the bytes at an offset, and whether a whole disk
/// reads zero at both ends. (A function, not a closure: it runs on a thread of the bounded call.)
pub type Reader = fn(&str, bool) -> Option<Seen>;

/// The real reader: a program of its own for each device. That there is no answer is said, because
/// it can be the fault of the release and not of the disk.
fn read_device(name: &str, whole: bool) -> Option<Seen> {
    match ask::start_of(name) {
        Ok(Start::Read { xfs, fat, holds }) => Some(Seen::Read {
            xfs: xfs.map(Xfs::from),
            fat,
            blank: match holds {
                Holds::Nothing if whole => Some(true),
                Holds::Something if whole => Some(false),
                Holds::Nothing | Holds::Something | Holds::Unknown => None,
            },
        }),
        Ok(Start::Unreadable) => None,
        Err(why) => {
            say_once(&format!("/dev/{name}: {why}"));
            None
        }
    }
}

impl Census {
    /// A look at every block device of the node now.
    pub fn take() -> Census {
        Census::take_of(&disks::block_devices(), read_device, PROBE_LIMIT)
    }

    /// A look at `devices`, each read by `read` within `limit`. A device that does not answer is
    /// [`Seen::Stuck`] (said); its key stays stuck until the read returns, so asking again costs
    /// nothing.
    pub fn take_of(devices: &[String], read: Reader, limit: Duration) -> Census {
        Census::take_saying(devices, read, limit, &mut say_once)
    }

    /// [`Census::take_of`], with what it has to say about a device that does not answer going to
    /// `say` (which decides how often it is said: a retry offers the same text every time).
    pub fn take_saying(
        devices: &[String],
        read: Reader,
        limit: Duration,
        say: &mut dyn FnMut(&str),
    ) -> Census {
        Census::take_remembering(devices, read, limit, say, &HELD)
    }

    /// [`Census::take_saying`], with `held` as the memory of the looks (a test's own).
    fn take_remembering(
        devices: &[String],
        read: Reader,
        limit: Duration,
        say: &mut dyn FnMut(&str),
        held: &Mutex<Held>,
    ) -> Census {
        let mut out = Vec::with_capacity(devices.len());
        for name in devices {
            super::watchdog::alive();
            let whole = parse::whole_disk_name(name);
            let dev = name.clone();
            let seen =
                match sys::run_bounded(&disks::device_key(name), "census", limit, move || {
                    read(&dev, whole)
                }) {
                    Bounded::Done(Some(seen)) => seen,
                    Bounded::Done(None) => Seen::Unreadable,
                    other => {
                        if let Some(said) =
                            other.unanswered(&format!("the read of /dev/{name}"), limit)
                        {
                            say(&format!("{said}; skipped"));
                        }
                        Seen::Stuck
                    }
                };
            out.push(Probed {
                name: name.clone(),
                whole,
                seen,
            });
        }
        let silent = held.lock().unwrap_or_else(|p| p.into_inner()).note(&out);
        Census {
            devices: out,
            silent,
        }
    }

    fn read(&self) -> impl Iterator<Item = (&Probed, Option<&Xfs>, Option<&str>, Option<bool>)> {
        self.devices.iter().filter_map(|d| match &d.seen {
            Seen::Read { xfs, fat, blank } => Some((d, xfs.as_ref(), fat.as_deref(), *blank)),
            Seen::Stuck | Seen::Unreadable => None,
        })
    }

    /// `(device, label)` of every XFS label found, in device order.
    pub fn xfs_labels(&self) -> Vec<(String, String)> {
        self.read()
            .filter_map(|(d, xfs, _, _)| xfs.map(|x| (d.name.clone(), x.label.clone())))
            .collect()
    }

    /// The data labels found on the node, mounted or not, doubled or not (a new disk's label must
    /// be none of them).
    pub fn data_labels(&self) -> Vec<String> {
        self.read()
            .filter_map(|(_, xfs, _, _)| xfs.filter(|x| is_data(&x.label)))
            .map(|x| x.label.clone())
            .collect()
    }

    /// The data labels the node holds: those read now ([`Census::data_labels`]) and those of the
    /// devices that did not answer, which hold theirs still. A new disk's label must be none of
    /// them.
    pub fn held_labels(&self) -> Vec<String> {
        let mut labels = self.data_labels();
        for (_, xfs) in &self.silent {
            if !labels.contains(&xfs.label) {
                labels.push(xfs.label.clone());
            }
        }
        labels
    }

    /// The devices (as `/dev/..` paths) that carry the volume label `label` (the ESP's, copied to
    /// every disk).
    pub fn fat_volumes(&self, label: &str) -> Vec<String> {
        self.read()
            .filter(|(_, _, fat, _)| *fat == Some(label))
            .map(|(d, ..)| format!("/dev/{}", d.name))
            .collect()
    }

    /// The whole disks that read blank.
    pub fn blank_disks(&self) -> Vec<String> {
        self.read()
            .filter(|(d, _, _, blank)| d.whole && *blank == Some(true))
            .map(|(d, ..)| d.name.clone())
            .collect()
    }

    /// The devices that carry the metadata SSD's label.
    pub fn meta_devices(&self) -> Vec<String> {
        self.read()
            .filter(|(_, xfs, _, _)| xfs.is_some_and(|x| x.label == labels::META))
            .map(|(d, ..)| d.name.clone())
            .collect()
    }

    /// The devices whose read hung or failed: what the census cannot say about.
    pub fn unknown(&self) -> Vec<String> {
        self.devices
            .iter()
            .filter(|d| !matches!(d.seen, Seen::Read { .. }))
            .map(|d| d.name.clone())
            .collect()
    }

    /// The labels the node carries as s3d reads them ([`LabelsAnswer`]): each data label with its
    /// device and whether it is mounted (`mounted`: the data disks mounted now; `mounted_devs`: the
    /// devices they are mounted from). The devices that did not answer are listed with the label
    /// they held (a new disk is not given it). A label on one device that is not mounted is
    /// `Unmounted` - a format that was cut off leaves such a disk, with a superblock and no file
    /// system to mount (REVIEW28 B7-15). A label on two devices is `Doubled` for the one that is not
    /// mounted - for both when neither is: the device a disk is mounted from is the disk, and the
    /// other one that carries its label is the extra (X-DELTA-NODE-INIT-13).
    pub fn labels_answer(
        &self,
        mounted: &[String],
        mounted_devs: &[String],
        at: UnixSecs<NodeClock>,
    ) -> LabelsAnswer {
        let found: Vec<(&str, &Xfs)> = self
            .read()
            .filter_map(|(d, xfs, _, _)| Some((d.name.as_str(), xfs?)))
            .filter(|(_, xfs)| is_data(&xfs.label))
            .chain(self.silent.iter().map(|(dev, xfs)| (dev.as_str(), xfs)))
            .collect();
        let disks = found
            .iter()
            .map(|(dev, Xfs { label, id })| {
                let carriers = found.iter().filter(|(_, x)| x.label == *label).count();
                let label_mounted = mounted
                    .iter()
                    .any(|m| m == &format!("{}/{label}", disks::DATA_ROOT));
                let state = if carriers > 1 {
                    if label_mounted && mounted_devs.iter().any(|m| m == dev) {
                        LabelState::Mounted
                    } else {
                        LabelState::Doubled
                    }
                } else if label_mounted {
                    LabelState::Mounted
                } else {
                    LabelState::Unmounted
                };
                LabeledDisk {
                    dev: dev.to_string(),
                    label: label.clone(),
                    id: *id,
                    state,
                }
            })
            .collect();
        LabelsAnswer { at, disks }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(xfs: Option<&str>, fat: Option<&str>, blank: Option<bool>) -> Seen {
        Seen::Read {
            xfs: xfs.map(Xfs::labelled),
            fat: fat.map(String::from),
            blank,
        }
    }

    /// A node of five devices as the census sees them: two data disks, an ESP partition, a blank
    /// whole disk and a device that does not read.
    fn node() -> Census {
        let p = |name: &str, seen| Probed {
            name: name.into(),
            whole: parse::whole_disk_name(name),
            seen,
        };
        Census {
            devices: vec![
                p("sda", read(Some("azlin-data0"), None, Some(false))),
                p("sdb", read(Some("azlin-data1"), None, Some(false))),
                p("sdc", read(None, None, Some(true))),
                p("sdd1", read(None, Some("AZLINESP"), None)),
                p("sde", Seen::Unreadable),
            ],
            silent: Vec::new(),
        }
    }

    #[test]
    fn everything_init_wants_to_know_comes_out_of_one_census() {
        let c = node();
        assert_eq!(
            c.xfs_labels(),
            [
                ("sda".to_string(), "azlin-data0".to_string()),
                ("sdb".to_string(), "azlin-data1".to_string())
            ]
        );
        assert_eq!(c.data_labels(), ["azlin-data0", "azlin-data1"]);
        assert_eq!(c.fat_volumes("AZLINESP"), ["/dev/sdd1"]);
        assert_eq!(c.blank_disks(), ["sdc"]);
        assert_eq!(c.unknown(), ["sde"]);
        assert!(c.meta_devices().is_empty());
        // a device with the metadata SSD's label
        let mut with_meta = node();
        with_meta.devices.push(Probed {
            name: "nvme0n1".into(),
            whole: true,
            seen: read(Some("azlin-meta"), None, Some(false)),
        });
        assert_eq!(with_meta.meta_devices(), ["nvme0n1"]);
        // the metadata SSD's label is no data label
        assert_eq!(with_meta.data_labels(), c.data_labels());
    }

    /// A partition is never "a blank whole disk", whatever it holds, and a whole disk that did not
    /// read at its ends is not blank.
    #[test]
    fn only_a_whole_disk_that_read_blank_at_both_ends_is_blank() {
        let p = |name: &str, blank| Probed {
            name: name.into(),
            whole: parse::whole_disk_name(name),
            seen: read(None, None, blank),
        };
        let c = Census {
            devices: vec![
                p("sdb", Some(true)),
                p("sdb1", Some(true)),
                p("sdc", None),
                p("sdd", Some(false)),
            ],
            silent: Vec::new(),
        };
        assert_eq!(c.blank_disks(), ["sdb"]);
    }

    fn fake_reader(name: &str, _whole: bool) -> Option<Seen> {
        match name {
            "sdb" => {
                // a dying disk: the read sleeps in the kernel
                std::thread::sleep(Duration::from_secs(30));
                None
            }
            "sdc" => None,
            other => Some(read(Some(&format!("azlin-data-{other}")), None, None)),
        }
    }

    /// X-AR4-27: one bounded call per device; a device that never answers is `Stuck` and the others
    /// are read, a device that does not read is `Unreadable`. Asked again, the stuck one costs
    /// nothing (its key is stuck) and no second thread starts.
    #[test]
    fn a_device_that_never_answers_is_stuck_and_the_others_are_read() {
        let devs: Vec<String> = ["sda", "sdb", "sdc", "sdd"]
            .iter()
            .map(|d| d.to_string())
            .collect();
        let began = std::time::Instant::now();
        let c = Census::take_of(&devs, fake_reader, Duration::from_millis(300));
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "{:?}",
            began.elapsed()
        );
        let seen: Vec<&Seen> = c.devices.iter().map(|d| &d.seen).collect();
        assert!(matches!(seen[0], Seen::Read { .. }));
        assert_eq!(*seen[1], Seen::Stuck);
        assert_eq!(*seen[2], Seen::Unreadable);
        assert!(matches!(seen[3], Seen::Read { .. }));
        let again = std::time::Instant::now();
        let c2 = Census::take_of(&devs, fake_reader, Duration::from_secs(10));
        assert!(
            again.elapsed() < Duration::from_secs(2),
            "a stuck key waits"
        );
        assert_eq!(c2.devices[1].seen, Seen::Stuck);
    }

    /// A device that hangs is said with the same words at every census of a retry (the node.toml
    /// look takes one every second while it waits), so `say_once` can keep it to one line: through
    /// the real `take_saying`, the first census says the timeout and the later ones the refusal
    /// ("an earlier call still hangs"), and each of the two texts is the same every time.
    #[test]
    fn a_device_that_hangs_is_said_in_the_same_words_at_every_census() {
        fn hangs(_: &str, _: bool) -> Option<Seen> {
            std::thread::sleep(Duration::from_secs(30));
            None
        }
        let devs = vec!["sdq-said-once".to_string()];
        let mut said: Vec<String> = Vec::new();
        for _ in 0..4 {
            let c = Census::take_saying(&devs, hangs, Duration::from_millis(100), &mut |t| {
                said.push(t.to_string())
            });
            assert_eq!(c.devices[0].seen, Seen::Stuck);
        }
        assert_eq!(said.len(), 4, "one text per census: {said:?}");
        assert!(said[0].contains("did not answer"), "{said:?}");
        assert!(said[1..].iter().all(|t| t == &said[1]), "{said:?}");
        assert!(said[1].contains("still hangs"), "{said:?}");
        // and kept to one line by the dedup of the real sink
        let mut once = Once::new();
        let t0 = Instant::now();
        let lines = said.iter().filter(|t| once.fresh(t, t0)).count();
        assert_eq!(lines, 2, "the timeout once and the refusal once");
    }

    /// X-DELTA-NODE-INIT-13: a disk whose read hangs is `Stuck` in a look, and a label that only it
    /// carried was free in that look. The memory of the looks keeps the label a device had when it
    /// last answered: the look that cannot read the device lists it as silent, the label is held,
    /// and a device that is gone from the look (a disk that was pulled and replaced) holds nothing.
    #[test]
    fn x_delta_node_init_13_a_device_that_stops_answering_keeps_its_label() {
        let probed = |name: &str, seen| Probed {
            name: name.into(),
            whole: true,
            seen,
        };
        let data = |label: &str| read(Some(label), None, Some(false));
        let mut held = Held::new();
        let first = vec![
            probed("sda", data("azlin-data3")),
            probed("sdb", data("azlin-data4")),
        ];
        assert!(held.note(&first).is_empty(), "everything answered");
        // sda hangs: its label is held, and the census says so
        let second = vec![
            probed("sda", Seen::Stuck),
            probed("sdb", data("azlin-data4")),
        ];
        let silent = held.note(&second);
        assert_eq!(silent, [("sda".to_string(), Xfs::labelled("azlin-data3"))]);
        let c = Census {
            devices: second.clone(),
            silent,
        };
        assert_eq!(c.data_labels(), ["azlin-data4"], "read now: only sdb's");
        assert_eq!(c.held_labels(), ["azlin-data4", "azlin-data3"]);
        // and so does a device that did not open
        let third = vec![
            probed("sda", Seen::Unreadable),
            probed("sdb", data("azlin-data4")),
        ];
        assert_eq!(held.note(&third).len(), 1);
        // sda is pulled: it holds nothing, the label is free for a replacement
        let fourth = vec![probed("sdb", data("azlin-data4"))];
        assert!(held.note(&fourth).is_empty());
        let fifth = vec![
            probed("sda", Seen::Stuck),
            probed("sdb", data("azlin-data4")),
        ];
        assert!(
            held.note(&fifth).is_empty(),
            "a device never seen holds no label"
        );
        // a device that answers with no label now holds none
        assert!(held.note(&[probed("sda", data("azlin-data3"))]).is_empty());
        assert!(held
            .note(&[probed("sda", read(None, None, Some(true)))])
            .is_empty());
        assert!(held.note(&[probed("sda", Seen::Stuck)]).is_empty());
    }

    /// X-DELTA-NODE-INIT-13, through the real `take_of`: the first look reads the device and its label,
    /// the second one hangs; the second census lists the device as silent with its label.
    #[test]
    fn x_delta_node_init_13_the_looks_of_a_boot_remember_what_a_device_carried() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static CALLS: AtomicU32 = AtomicU32::new(0);
        fn answers_once(_: &str, _: bool) -> Option<Seen> {
            if CALLS.fetch_add(1, Ordering::SeqCst) == 0 {
                return Some(read(Some("azlin-data9"), None, Some(false)));
            }
            std::thread::sleep(Duration::from_secs(30));
            None
        }
        // (the memory is the test's own: other tests take censuses of other devices at the same time)
        static MEMORY: Mutex<Held> = Mutex::new(Held::new());
        let take = |devs: &[String]| {
            Census::take_remembering(
                devs,
                answers_once,
                Duration::from_millis(300),
                &mut |_| {},
                &MEMORY,
            )
        };
        let devs = vec!["sdz-held-label".to_string()];
        let first = take(&devs);
        assert_eq!(first.data_labels(), ["azlin-data9"]);
        assert!(first.silent.is_empty());
        let second = take(&devs);
        assert_eq!(second.devices[0].seen, Seen::Stuck);
        assert!(second.data_labels().is_empty());
        assert_eq!(
            second.silent,
            [("sdz-held-label".to_string(), Xfs::labelled("azlin-data9"))]
        );
        assert_eq!(second.held_labels(), ["azlin-data9"]);
    }

    /// X-DELTA-NODE-INIT-13: when a label is on two devices, the one the disk is mounted from is the
    /// mounted one and the other is the extra - it was `Doubled` for both, so the mounted disk
    /// read as "init does not mount it". With neither mounted, or the mounted device not known,
    /// both stay `Doubled`; a device that did not answer is listed with the label it held.
    #[test]
    fn x_delta_node_init_13_the_mounted_member_of_a_doubled_pair_is_mounted() {
        let p = |name: &str, label: &str| Probed {
            name: name.into(),
            whole: true,
            seen: read(Some(label), None, Some(false)),
        };
        let c = Census {
            devices: vec![p("sdn", "azlin-data7"), p("sdo", "azlin-data7")],
            silent: vec![("sdq".to_string(), Xfs::labelled("azlin-data8"))],
        };
        let at = UnixSecs::new(1_790_000_000);
        let states = |mounted: &[&str], devs: &[&str]| -> Vec<(String, LabelState)> {
            let mounted: Vec<String> = mounted.iter().map(|m| m.to_string()).collect();
            let devs: Vec<String> = devs.iter().map(|d| d.to_string()).collect();
            c.labels_answer(&mounted, &devs, at)
                .disks
                .into_iter()
                .map(|d| (d.dev, d.state))
                .collect()
        };
        let s = |d: &str, st| (d.to_string(), st);
        assert_eq!(
            states(&["/data/azlin-data7"], &["sdn"]),
            [
                s("sdn", LabelState::Mounted),
                s("sdo", LabelState::Doubled),
                s("sdq", LabelState::Unmounted)
            ]
        );
        assert_eq!(
            states(&[], &[]),
            [
                s("sdn", LabelState::Doubled),
                s("sdo", LabelState::Doubled),
                s("sdq", LabelState::Unmounted)
            ],
            "neither is mounted"
        );
        assert_eq!(
            states(&["/data/azlin-data7"], &[]),
            [
                s("sdn", LabelState::Doubled),
                s("sdo", LabelState::Doubled),
                s("sdq", LabelState::Unmounted)
            ],
            "the device behind the mount is not known"
        );
        // a disk that hung after it was mounted is still the mounted one
        assert_eq!(
            states(&["/data/azlin-data8"], &[])[2],
            s("sdq", LabelState::Mounted)
        );
    }

    /// REVIEW28 B7-15: a disk with a superblock and no file system to mount is listed with its
    /// label, `Unmounted`, so s3d does not offer the label again; two devices with one label are
    /// `Doubled`; a mounted disk is `Mounted`.
    #[test]
    fn the_labels_answer_lists_a_labelled_disk_that_does_not_mount() {
        let p = |name: &str, label: &str| Probed {
            name: name.into(),
            whole: true,
            seen: read(Some(label), None, Some(false)),
        };
        let c = Census {
            devices: vec![
                p("sda", "azlin-data0"),
                p("sdm", "azlin-data5"),
                p("sdn", "azlin-data7"),
                p("sdo", "azlin-data7"),
                p("sdp", "azlin-meta"),
            ],
            silent: Vec::new(),
        };
        let answer = c.labels_answer(
            &["/data/azlin-data0".to_string()],
            &["sda".to_string()],
            UnixSecs::new(1_790_000_000),
        );
        let state = |label: &str| -> Vec<(&str, LabelState)> {
            answer
                .disks
                .iter()
                .filter(|d| d.label == label)
                .map(|d| (d.dev.as_str(), d.state))
                .collect()
        };
        assert_eq!(state("azlin-data0"), [("sda", LabelState::Mounted)]);
        assert_eq!(state("azlin-data5"), [("sdm", LabelState::Unmounted)]);
        assert_eq!(
            state("azlin-data7"),
            [("sdn", LabelState::Doubled), ("sdo", LabelState::Doubled)]
        );
        assert!(
            state("azlin-meta").is_empty(),
            "the metadata SSD is no data disk"
        );
        assert_eq!(answer.disks.len(), 4);
    }
}
