//! One line of a node's log ring (`init/ring.rs`), as it is stored on the node and in Turso's
//! `node_logs` table: NDJSON with the keys `s`, `t`, `k`, `src`, `l` and `m`. It lives here and not
//! in `init`, because `azctl node logs` reads it too, on any host, and `init` builds only on Linux.

/// A line's level, worst first, so the smallest of several levels is the worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warn => "warn",
            Level::Info => "info",
            Level::Debug => "debug",
        }
    }
    pub fn parse(s: &str) -> Option<Level> {
        match s {
            "error" => Some(Level::Error),
            "warn" => Some(Level::Warn),
            "info" => Some(Level::Info),
            "debug" => Some(Level::Debug),
            _ => None,
        }
    }
}

/// Which program wrote a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Kernel,
    Init,
    S3d,
    Logship,
    Door,
    Rows,
    Copy,
    Keys,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Kernel => "kernel",
            Source::Init => "init",
            Source::S3d => "s3d",
            Source::Logship => "logship",
            Source::Door => "door",
            Source::Rows => "rows",
            Source::Copy => "copy",
            Source::Keys => "keys",
        }
    }
    pub fn parse(s: &str) -> Option<Source> {
        match s {
            "kernel" => Some(Source::Kernel),
            "init" => Some(Source::Init),
            "s3d" => Some(Source::S3d),
            "logship" => Some(Source::Logship),
            "door" => Some(Source::Door),
            "rows" => Some(Source::Rows),
            "copy" => Some(Source::Copy),
            "keys" => Some(Source::Keys),
            _ => None,
        }
    }
}

/// One line of the ring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// 1, 2, ... within one boot key (each run of init has its own key). Segments are named by it,
    /// and logship resumes after the highest one Turso has.
    pub seq: u64,
    /// The wall clock in Unix milliseconds. Before SNTP has set the clock, it is what the hardware
    /// clock said.
    pub at_ms: i64,
    /// Microseconds since the kernel started (the kernel's own stamp for its lines).
    pub boot_us: u64,
    /// Which program wrote the line.
    pub source: Source,
    /// The line's level. Over logship's byte budget, only warnings and errors are shipped.
    pub level: Level,
    /// The text, scrubbed, at most 4 KiB plus a ` [cut]` mark.
    pub message: String,
}

impl Record {
    /// `{"s":seq,"t":at_ms,"k":boot_us,"src":"...","l":"...","m":"..."}` (the `node_logs` format).
    pub fn to_json(&self) -> String {
        serde_json::json!({
            "s": self.seq,
            "t": self.at_ms,
            "k": self.boot_us,
            "src": self.source.as_str(),
            "l": self.level.as_str(),
            "m": self.message,
        })
        .to_string()
    }

    pub fn from_json(line: &str) -> Option<Record> {
        let v: serde_json::Value = serde_json::from_str(line).ok()?;
        Some(Record {
            seq: v.get("s")?.as_u64()?,
            at_ms: v.get("t")?.as_i64()?,
            boot_us: v.get("k")?.as_u64()?,
            source: Source::parse(v.get("src")?.as_str()?)?,
            level: Level::parse(v.get("l")?.as_str()?)?,
            message: v.get("m")?.as_str()?.to_string(),
        })
    }
}
