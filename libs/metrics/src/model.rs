//! What is measured: a series is a name and labels, a point is a time and a value.
//!
//! Three kinds. A gauge is a level (the disk is 87 percent full). A counter only grows (bytes sent
//! so far) and is shown as a rate. A state is a problem indicator: 0 is fine, 1 is "look at it", 2
//! is broken, so the worst of many is the biggest. Every state series is named for the problem
//! (`server.unit.failed`, `mail.port.closed`), so that zero is always good.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::limits::Limits;

/// Seconds since 1970.
pub type Time = u64;

/// How far a time from another machine may be ahead of our own clock, in seconds. Clocks differ by a few seconds, and a look takes a while.
pub const AHEAD_MAX: Time = 5 * 60;

/// What a series measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Kind {
    /// A level that goes up and down.
    Gauge,
    /// A total that only grows; a smaller value means it started again.
    Counter,
    /// A problem indicator: 0 fine, 1 look at it, 2 broken.
    State,
}

impl Kind {
    /// The byte the ring file keeps.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Kind::Gauge => 0,
            Kind::Counter => 1,
            Kind::State => 2,
        }
    }

    /// The kind of a byte of the ring file.
    #[must_use]
    pub const fn from_code(code: u8) -> Option<Kind> {
        match code {
            0 => Some(Kind::Gauge),
            1 => Some(Kind::Counter),
            2 => Some(Kind::State),
            _ => None,
        }
    }

    /// The letter a dump line carries.
    #[must_use]
    pub const fn letter(self) -> &'static str {
        match self {
            Kind::Gauge => "g",
            Kind::Counter => "c",
            Kind::State => "s",
        }
    }

    /// The kind of a letter of a dump line.
    #[must_use]
    pub fn from_letter(letter: &str) -> Option<Kind> {
        match letter {
            "g" => Some(Kind::Gauge),
            "c" => Some(Kind::Counter),
            "s" => Some(Kind::State),
            _ => None,
        }
    }
}

/// What a number is a number of. The panels write it after the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Unit {
    None,
    Percent,
    Bytes,
    BytesPerSecond,
    Seconds,
    Milliseconds,
    Days,
    Count,
    /// A load average or another plain ratio.
    Ratio,
}

impl Unit {
    /// The suffix written after a value (with its space): `" %"`, `" B"`. The panels scale bytes and
    /// seconds themselves, so these are the base units.
    #[must_use]
    pub const fn suffix(self) -> &'static str {
        match self {
            Unit::None | Unit::Count | Unit::Ratio => "",
            Unit::Percent => " %",
            Unit::Bytes => " B",
            Unit::BytesPerSecond => " B/s",
            Unit::Seconds => " s",
            Unit::Milliseconds => " ms",
            Unit::Days => " d",
        }
    }

    /// A value written the way a panel shows it, in the units a person reads: bytes scaled to KiB
    /// to TiB, seconds to minutes, hours and days. The text has no locale: a point is the decimal
    /// mark, as in a file name or a command.
    #[must_use]
    pub fn format(self, v: f64) -> String {
        let plain = |v: f64| {
            if (v - v.round()).abs() < 0.005 {
                format!("{}", v.round() as i64)
            } else if v.abs() < 100.0 {
                format!("{v:.2}")
            } else {
                format!("{v:.0}")
            }
        };
        let scaled = |v: f64, steps: &[(f64, &str)]| {
            let (divisor, name) = steps.iter().rev().find(|(d, _)| v.abs() >= *d).copied().unwrap_or(steps[0]);
            let x = v / divisor;
            if x.abs() >= 100.0 || (x - x.round()).abs() < 0.05 {
                format!("{x:.0} {name}")
            } else {
                format!("{x:.1} {name}")
            }
        };
        match self {
            Unit::None | Unit::Count | Unit::Ratio => plain(v),
            Unit::Percent => {
                if v.abs() >= 10.0 {
                    format!("{v:.0} %")
                } else {
                    format!("{v:.1} %")
                }
            }
            Unit::Bytes => scaled(v, &[(1.0, "B"), (1024.0, "KiB"), (1_048_576.0, "MiB"), (1_073_741_824.0, "GiB"), (1_099_511_627_776.0, "TiB")]),
            Unit::BytesPerSecond => scaled(v, &[(1.0, "B/s"), (1024.0, "KiB/s"), (1_048_576.0, "MiB/s"), (1_073_741_824.0, "GiB/s")]),
            Unit::Seconds => scaled(v, &[(1.0, "s"), (60.0, "min"), (3600.0, "h"), (86_400.0, "d")]),
            Unit::Milliseconds => {
                if v.abs() >= 1000.0 {
                    format!("{:.1} s", v / 1000.0)
                } else {
                    format!("{v:.0} ms")
                }
            }
            Unit::Days => format!("{v:.0} d"),
        }
    }
}

/// Why something was refused or cut. The codes are stable: the app owns the words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The name of a metric is empty, too long or has a character that is not `a-z 0-9 . _ -`.
    NameInvalid,
    /// The name of a label is not `a-z 0-9 _` or is too long.
    LabelKeyInvalid,
    /// The value of a label is longer than the cap, or holds a control character.
    LabelTooLong { max: usize },
    /// More labels than the cap.
    TooManyLabels { max: usize },
    /// The store holds the most series it may.
    TooManySeries { max: usize },
    /// The value is not a finite number.
    NotFinite,
    /// An answer was cut to this many lines.
    TooManyLines { max: usize },
    /// A line of an answer was cut to this many points (the step was raised).
    TooManyPoints { max: usize },
    /// The file is bigger than the cap and was not read.
    FileTooBig { max: usize },
    /// The file is damaged; it was put aside. The text says where.
    FileBroken(&'static str),
    /// The end of the file was damaged (a write that did not finish) and was cut off.
    FileTail,
    /// The file was written by a newer version.
    FileNewer(u8),
    /// A line of a dump could not be read and was left out.
    LineSkipped,
    /// The time of a line is later than our own clock by more than [`AHEAD_MAX`], so the line was left out.
    InFuture,
    /// The disk said no.
    Io(String),
}

impl Refusal {
    /// A stable short code.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::NameInvalid => "name-invalid",
            Refusal::LabelKeyInvalid => "label-key-invalid",
            Refusal::LabelTooLong { .. } => "label-too-long",
            Refusal::TooManyLabels { .. } => "too-many-labels",
            Refusal::TooManySeries { .. } => "too-many-series",
            Refusal::NotFinite => "not-finite",
            Refusal::TooManyLines { .. } => "too-many-lines",
            Refusal::TooManyPoints { .. } => "too-many-points",
            Refusal::FileTooBig { .. } => "file-too-big",
            Refusal::FileBroken(_) => "file-broken",
            Refusal::FileTail => "file-tail",
            Refusal::FileNewer(_) => "file-newer",
            Refusal::LineSkipped => "line-skipped",
            Refusal::InFuture => "in-future",
            Refusal::Io(_) => "io",
        }
    }

    /// The cap that was hit, when there is one.
    #[must_use]
    pub fn max(&self) -> Option<usize> {
        match self {
            Refusal::LabelTooLong { max }
            | Refusal::TooManyLabels { max }
            | Refusal::TooManySeries { max }
            | Refusal::TooManyLines { max }
            | Refusal::TooManyPoints { max }
            | Refusal::FileTooBig { max } => Some(*max),
            _ => None,
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.max() {
            Some(max) => write!(f, "{} (at most {max})", self.code()),
            None => write!(f, "{}", self.code()),
        }
    }
}

impl std::error::Error for Refusal {}

/// A metric's name and labels. The labels are sorted by name, so two keys with the same labels in
/// another order are equal.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Key {
    pub name: String,
    pub labels: Vec<(String, String)>,
}

fn name_ok(name: &str, max: usize) -> bool {
    !name.is_empty() && name.len() <= max && name.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-'))
}

fn label_key_ok(key: &str, max: usize) -> bool {
    !key.is_empty() && key.len() <= max && key.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'))
}

impl Key {
    /// A key, checked against the caps.
    ///
    /// # Errors
    ///
    /// The name or a label name is not valid, a value is too long or holds a control character, or
    /// there are too many labels.
    pub fn new(name: &str, labels: &[(&str, &str)], limits: &Limits) -> Result<Key, Refusal> {
        if !name_ok(name, limits.name_bytes) {
            return Err(Refusal::NameInvalid);
        }
        if labels.len() > limits.labels {
            return Err(Refusal::TooManyLabels { max: limits.labels });
        }
        let mut sorted: Vec<(String, String)> = Vec::with_capacity(labels.len());
        for (key, value) in labels {
            if !label_key_ok(key, limits.label_key_bytes) {
                return Err(Refusal::LabelKeyInvalid);
            }
            if value.len() > limits.label_bytes || value.chars().any(char::is_control) {
                return Err(Refusal::LabelTooLong { max: limits.label_bytes });
            }
            sorted.push(((*key).to_string(), (*value).to_string()));
        }
        sorted.sort();
        sorted.dedup_by(|a, b| a.0 == b.0);
        Ok(Key { name: name.to_string(), labels: sorted })
    }

    /// This key with one more label (a label with the same name is replaced).
    ///
    /// # Errors
    ///
    /// As [`Key::new`].
    pub fn with_label(&self, key: &str, value: &str, limits: &Limits) -> Result<Key, Refusal> {
        let mut labels: Vec<(&str, &str)> = self.labels.iter().filter(|(k, _)| k != key).map(|(k, v)| (k.as_str(), v.as_str())).collect();
        labels.push((key, value));
        Key::new(&self.name, &labels, limits)
    }

    /// The value of a label.
    #[must_use]
    pub fn label(&self, key: &str) -> Option<&str> {
        self.labels.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// This key with only the labels named in `keep`.
    #[must_use]
    pub fn project(&self, keep: &[String]) -> Key {
        Key { name: self.name.clone(), labels: self.labels.iter().filter(|(k, _)| keep.contains(k)).cloned().collect() }
    }

    /// The key as text: `server.disk.used.pct{mount="/"}`.
    #[must_use]
    pub fn text(&self) -> String {
        if self.labels.is_empty() {
            return self.name.clone();
        }
        let inside: Vec<String> = self.labels.iter().map(|(k, v)| format!("{k}=\"{v}\"")).collect();
        format!("{}{{{}}}", self.name, inside.join(","))
    }
}

/// One measurement: which series, what kind, and the value. The time is the caller's, because a
/// whole look at a machine shares one.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub key: Key,
    pub kind: Kind,
    pub value: f64,
}

impl Sample {
    /// A sample of the metric `name` with these labels.
    ///
    /// # Errors
    ///
    /// The key is refused ([`Key::new`]), or the value is not finite.
    pub fn new(name: &str, labels: &[(&str, &str)], kind: Kind, value: f64, limits: &Limits) -> Result<Sample, Refusal> {
        if !value.is_finite() {
            return Err(Refusal::NotFinite);
        }
        Ok(Sample { key: Key::new(name, labels, limits)?, kind, value })
    }
}

/// What is known of one metric name: its kind and its unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub name: &'static str,
    pub kind: Kind,
    pub unit: Unit,
}

/// Every metric the Workspace measures, with its kind and unit. The words of a metric are the key
/// `azworkspace-metric-<name with every dot and underscore as a hyphen>`.
pub static CATALOG: &[Info] = &[
    Info { name: "server.cpu.pct", kind: Kind::Gauge, unit: Unit::Percent },
    Info { name: "server.load.1m", kind: Kind::Gauge, unit: Unit::Ratio },
    Info { name: "server.load.5m", kind: Kind::Gauge, unit: Unit::Ratio },
    Info { name: "server.load.15m", kind: Kind::Gauge, unit: Unit::Ratio },
    Info { name: "server.mem.used.pct", kind: Kind::Gauge, unit: Unit::Percent },
    Info { name: "server.mem.avail.bytes", kind: Kind::Gauge, unit: Unit::Bytes },
    Info { name: "server.swap.used.pct", kind: Kind::Gauge, unit: Unit::Percent },
    Info { name: "server.disk.used.pct", kind: Kind::Gauge, unit: Unit::Percent },
    Info { name: "server.disk.inodes.pct", kind: Kind::Gauge, unit: Unit::Percent },
    Info { name: "server.net.rx.bytes", kind: Kind::Counter, unit: Unit::Bytes },
    Info { name: "server.net.tx.bytes", kind: Kind::Counter, unit: Unit::Bytes },
    Info { name: "server.uptime.seconds", kind: Kind::Gauge, unit: Unit::Seconds },
    Info { name: "server.reboot.needed", kind: Kind::State, unit: Unit::None },
    Info { name: "server.units.failed", kind: Kind::Gauge, unit: Unit::Count },
    Info { name: "server.unit.failed", kind: Kind::State, unit: Unit::None },
    Info { name: "server.journal.errors", kind: Kind::Gauge, unit: Unit::Count },
    Info { name: "server.reach.ms", kind: Kind::Gauge, unit: Unit::Milliseconds },
    Info { name: "server.reach.down", kind: Kind::State, unit: Unit::None },
    Info { name: "mail.queue.length", kind: Kind::Gauge, unit: Unit::Count },
    Info { name: "mail.port.closed", kind: Kind::State, unit: Unit::None },
    Info { name: "mail.cert.days", kind: Kind::Gauge, unit: Unit::Days },
    Info { name: "mail.dns.drift", kind: Kind::State, unit: Unit::None },
    Info { name: "mail.delivered.count", kind: Kind::Counter, unit: Unit::Count },
    Info { name: "mail.failed.count", kind: Kind::Gauge, unit: Unit::Count },
    Info { name: "mail.rep.rdns.failed", kind: Kind::State, unit: Unit::None },
    Info { name: "mail.rep.listed.count", kind: Kind::Gauge, unit: Unit::Count },
    Info { name: "mail.rep.bounce.percent", kind: Kind::Gauge, unit: Unit::Percent },
    Info { name: "mail.rep.dmarc.pass.percent", kind: Kind::Gauge, unit: Unit::Percent },
    Info { name: "drive.spool.bytes", kind: Kind::Gauge, unit: Unit::Bytes },
    Info { name: "drive.spool.files", kind: Kind::Gauge, unit: Unit::Count },
    Info { name: "drive.unsynced.oldest.seconds", kind: Kind::Gauge, unit: Unit::Seconds },
    Info { name: "drive.ack.age.seconds", kind: Kind::Gauge, unit: Unit::Seconds },
    Info { name: "drive.storage.down", kind: Kind::State, unit: Unit::None },
    Info { name: "drive.failed.files", kind: Kind::Gauge, unit: Unit::Count },
    Info { name: "domain.records.drift", kind: Kind::State, unit: Unit::None },
    Info { name: "domain.records.missing", kind: Kind::Gauge, unit: Unit::Count },
    Info { name: "domain.expiry.days", kind: Kind::Gauge, unit: Unit::Days },
    Info { name: "domain.dns.ms", kind: Kind::Gauge, unit: Unit::Milliseconds },
    Info { name: "pages.down", kind: Kind::State, unit: Unit::None },
    Info { name: "pages.cert.days", kind: Kind::Gauge, unit: Unit::Days },
    Info { name: "pages.requests.minute", kind: Kind::Gauge, unit: Unit::Count },
    Info { name: "pages.response.ms", kind: Kind::Gauge, unit: Unit::Milliseconds },
    Info { name: "runner.offline", kind: Kind::State, unit: Unit::None },
    Info { name: "runner.queue.length", kind: Kind::Gauge, unit: Unit::Count },
    Info { name: "runner.job.seconds", kind: Kind::Gauge, unit: Unit::Seconds },
    Info { name: "runner.job.failed.day", kind: Kind::Gauge, unit: Unit::Count },
    Info { name: "watch.alert", kind: Kind::State, unit: Unit::None },
    Info { name: "watch.silent", kind: Kind::State, unit: Unit::None },
    Info { name: "storage.used.bytes", kind: Kind::Gauge, unit: Unit::Bytes },
    Info { name: "storage.plan.bytes", kind: Kind::Gauge, unit: Unit::Bytes },
    Info { name: "storage.used.pct", kind: Kind::Gauge, unit: Unit::Percent },
    Info { name: "storage.bill.days", kind: Kind::Gauge, unit: Unit::Days },
    Info { name: "workspace.members.count", kind: Kind::Gauge, unit: Unit::Count },
    Info { name: "workspace.servers.count", kind: Kind::Gauge, unit: Unit::Count },
    Info { name: "workspace.domains.count", kind: Kind::Gauge, unit: Unit::Count },
];

/// What is known of the metric `name`.
#[must_use]
pub fn info(name: &str) -> Option<&'static Info> {
    CATALOG.iter().find(|i| i.name == name)
}

/// The unit of the metric `name` ([`Unit::None`] for a name that is not in the catalog).
#[must_use]
pub fn unit_of(name: &str) -> Unit {
    info(name).map_or(Unit::None, |i| i.unit)
}

/// The key of the words of the metric `name`.
#[must_use]
pub fn words_key(name: &str) -> String {
    let tail: String = name.chars().map(|c| if matches!(c, '.' | '_') { '-' } else { c }).collect();
    format!("azworkspace-metric-{tail}")
}
