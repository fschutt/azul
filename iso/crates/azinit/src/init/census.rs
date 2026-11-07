//! One look at the node's block devices (REVIEW28 X-AR4-27, B7-15; ARCH28 RF33 stage 3). A boot
//! read every device four times - for the ESP, for the data disks, for the metadata SSD and for the
//! blank list - each pass with its own bounded calls, so a hung device cost one stuck call in
//! each and the passes could disagree about what the node holds. Now one pass reads each device
//! once, in one bounded call keyed by the device ([`super::sys::run_bounded`]: a device that hangs
//! costs one thread however often it is looked at), and everything init wants to know comes out of
//! the [`Census`]: the XFS labels (the data disks, the metadata SSD), the FAT labels (the ESPs), the
//! whole disks that are blank and the labels the node carries ([`LabelsAnswer`], for s3d).
//!
//! A device's first sector is read, and from it both labels (the XFS superblock and the FAT boot
//! sector start there). A whole disk whose first sector is all zero is read at both ends
//! (`labels::BLANK_HEAD` each) to tell whether it is blank; a disk that holds anything at its start
//! is not read further, so a pass over twelve data disks is twelve reads of 512 bytes.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use azlin_proto::node_toml::labels::{self, DataLabel};
use azlin_proto::units::{NodeClock, UnixSecs};

use super::reconcile::Once;
use super::sys::{self, Bounded};
use super::{disks, parse};
use crate::initwarn;
use crate::s3d::health::{LabelState, LabeledDisk, LabelsAnswer};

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
        /// The XFS label, when it holds XFS.
        xfs: Option<String>,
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
}

/// What one device's read needs of the machine: the bytes at an offset, and whether a whole disk
/// reads zero at both ends. (A function, not a closure: it runs on a thread of the bounded call.)
pub type Reader = fn(&str, bool) -> Option<Seen>;

/// The real reader: the first sector, and for a whole disk with a zero first sector the two ends.
fn read_device(name: &str, whole: bool) -> Option<Seen> {
    let sector = disks::read_at(name, 0, 512)?;
    let blank = whole.then(|| {
        if sector.iter().any(|b| *b != 0) {
            Some(false)
        } else {
            super::format::ends_are_blank(name)
        }
    });
    Some(Seen::Read {
        xfs: parse::xfs_label(&sector),
        fat: parse::fat_label(&sector),
        blank: blank.flatten(),
    })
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
        Census { devices: out }
    }

    fn read(&self) -> impl Iterator<Item = (&Probed, Option<&str>, Option<&str>, Option<bool>)> {
        self.devices.iter().filter_map(|d| match &d.seen {
            Seen::Read { xfs, fat, blank } => Some((d, xfs.as_deref(), fat.as_deref(), *blank)),
            Seen::Stuck | Seen::Unreadable => None,
        })
    }

    /// `(device, label)` of every XFS label found, in device order.
    pub fn xfs_labels(&self) -> Vec<(String, String)> {
        self.read()
            .filter_map(|(d, xfs, _, _)| xfs.map(|l| (d.name.clone(), l.to_string())))
            .collect()
    }

    /// The data labels found on the node, mounted or not, doubled or not (a new disk's label must
    /// be none of them).
    pub fn data_labels(&self) -> Vec<String> {
        self.read()
            .filter_map(|(_, xfs, _, _)| xfs.filter(|l| DataLabel::parse(l).is_some()))
            .map(String::from)
            .collect()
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
            .filter(|(_, xfs, _, _)| *xfs == Some(labels::META))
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
    /// device and whether it is mounted (`mounted`: the data disks mounted now). A label on two
    /// devices is `Doubled`: neither is mounted. A label on one device that is not mounted is
    /// `Unmounted` - a format that was cut off leaves such a disk, with a superblock and no file
    /// system to mount (REVIEW28 B7-15).
    pub fn labels_answer(&self, mounted: &[String], at: UnixSecs<NodeClock>) -> LabelsAnswer {
        let found: Vec<(String, String)> = self
            .xfs_labels()
            .into_iter()
            .filter(|(_, l)| DataLabel::parse(l).is_some())
            .collect();
        let disks = found
            .iter()
            .map(|(dev, label)| {
                let carriers = found.iter().filter(|(_, l)| l == label).count();
                let state = if carriers > 1 {
                    LabelState::Doubled
                } else if mounted
                    .iter()
                    .any(|m| m == &format!("{}/{label}", disks::DATA_ROOT))
                {
                    LabelState::Mounted
                } else {
                    LabelState::Unmounted
                };
                LabeledDisk {
                    dev: dev.clone(),
                    label: label.clone(),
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
            xfs: xfs.map(String::from),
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
        };
        let answer = c.labels_answer(
            &["/data/azlin-data0".to_string()],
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
