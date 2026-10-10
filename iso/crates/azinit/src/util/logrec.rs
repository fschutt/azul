//! One line of a node's log ring (init/ring.rs) as it is stored on the node and in Turso's
//! `node_logs` (NDJSON: `{"s","t","k","src","l","m"}`). Here, not in `init`, because `azctl node logs`
//! reads it on any host (REVIEW-INIT-2026-10.md I6).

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Kernel,
    Init,
    S3d,
    Logship,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Kernel => "kernel",
            Source::Init => "init",
            Source::S3d => "s3d",
            Source::Logship => "logship",
        }
    }
    pub fn parse(s: &str) -> Option<Source> {
        match s {
            "kernel" => Some(Source::Kernel),
            "init" => Some(Source::Init),
            "s3d" => Some(Source::S3d),
            "logship" => Some(Source::Logship),
            _ => None,
        }
    }
}

/// One line of the ring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// 1, 2, ... within the boot (the boot key, see `mod.rs`).
    pub seq: u64,
    /// The wall clock in milliseconds (before SNTP: the RTC's).
    pub at_ms: i64,
    /// Microseconds since the kernel started (the kernel's own stamp for its lines).
    pub boot_us: u64,
    pub source: Source,
    pub level: Level,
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
