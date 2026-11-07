//! The commands s3d leaves for init (REVIEW28 X-AR4-2; ARCH28 RF28 step 3). They were strings:
//! `request_init_with("format-sdb", ..)`, `"umount-azlin-data3"`, `"rescan"`, built with `format!`
//! by four producers and recognised by `starts_with`, `strip_prefix` and `==` in three consumers,
//! agreed by spelling alone. A misspelt request was silently dropped (init removed the file before
//! it looked at it). Here the request is a type: s3d writes [`InitRequest::file_name`] and
//! [`InitRequest::content`], init reads [`InitRequest::parse`], and a name or content init does
//! not know is a [`Refused`] it answers, never silence.
//!
//! The health reader's own requests (`health-<label>`, `selftest-...`) are
//! `s3d::health::HealthRequest`s and not init's main loop's.

use azlin_proto::node_toml::labels::{DataLabel, DiskName};

/// `rescan`: mount the data disks that appeared since boot.
pub const RESCAN: &str = "rescan";
/// `umount-<label>`: unmount a data disk s3d has moved its data away from.
pub const UMOUNT_PREFIX: &str = "umount-";
/// `format-<disk>`: format a blank disk; the content is the label it is to get.
pub const FORMAT_PREFIX: &str = "format-";
/// The longest content init reads of a request.
pub const CONTENT_MAX: u64 = 64;

/// One request of s3d's to init.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InitRequest {
    /// Mount the disks that appeared; `token` (made by s3d, may be empty) comes back in the blank
    /// list that answers the request.
    Rescan { token: String },
    /// Unmount the data disk `label`.
    Umount { label: DataLabel },
    /// Format the blank whole disk `disk` as `label`.
    Format { disk: DiskName, label: DataLabel },
}

/// Why init does not act on a request file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// No request of init's has this name.
    UnknownName(String),
    /// A request of init's, with an argument or content it does not take.
    Malformed(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::UnknownName(name) => write!(f, "{name:?} is no request of init's"),
            Refused::Malformed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Refused {}

impl InitRequest {
    /// The name of the request file.
    pub fn file_name(&self) -> String {
        match self {
            InitRequest::Rescan { .. } => RESCAN.to_string(),
            InitRequest::Umount { label } => format!("{UMOUNT_PREFIX}{label}"),
            InitRequest::Format { disk, .. } => format!("{FORMAT_PREFIX}{disk}"),
        }
    }

    /// What the request file holds.
    pub fn content(&self) -> Vec<u8> {
        match self {
            InitRequest::Rescan { token } => token.clone().into_bytes(),
            InitRequest::Umount { .. } => Vec::new(),
            InitRequest::Format { label, .. } => label.to_string().into_bytes(),
        }
    }

    /// Whether the request file named `name` has content init reads: a rescan's token and a
    /// format's label. The content of the others (and of a name init has no request for) is not
    /// looked at.
    pub fn takes_content(name: &str) -> bool {
        name == RESCAN || name.starts_with(FORMAT_PREFIX)
    }

    /// [`InitRequest::parse`] of a file whose content was read with `content`: a read that failed
    /// (a file over [`CONTENT_MAX`], one that is no regular file) is a refusal for a request that
    /// takes content, never an empty token or label (rule 8: a failed read is not an absent
    /// value).
    pub fn parse_read(
        name: &str,
        content: &std::io::Result<Vec<u8>>,
    ) -> Result<InitRequest, Refused> {
        match content {
            Ok(bytes) => InitRequest::parse(name, bytes),
            Err(e) if InitRequest::takes_content(name) => Err(Refused::Malformed(format!(
                "{name:?}: its content does not read: {e}"
            ))),
            Err(_) => InitRequest::parse(name, &[]),
        }
    }

    /// The request a file named `name` holding `content` stands for. A name init has no request
    /// for, a disk that is not a whole disk's name, a label that is no data label's, a token that
    /// is not made of plain characters are refused.
    pub fn parse(name: &str, content: &[u8]) -> Result<InitRequest, Refused> {
        let text = || {
            std::str::from_utf8(content)
                .map(str::trim)
                .map_err(|_| Refused::Malformed(format!("{name:?}: its content is not text")))
        };
        if name == RESCAN {
            let token = text()?;
            let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
            if token.len() > CONTENT_MAX as usize || !token.chars().all(plain) {
                return Err(Refused::Malformed(format!(
                    "{name:?}: the token is not plain characters of at most {CONTENT_MAX}"
                )));
            }
            return Ok(InitRequest::Rescan {
                token: token.to_string(),
            });
        }
        if let Some(label) = name.strip_prefix(UMOUNT_PREFIX) {
            return DataLabel::parse(label)
                .map(|label| InitRequest::Umount { label })
                .ok_or_else(|| Refused::Malformed(format!("{label:?} is no data disk's label")));
        }
        if let Some(disk) = name.strip_prefix(FORMAT_PREFIX) {
            let disk = DiskName::parse(disk)
                .ok_or_else(|| Refused::Malformed(format!("{disk:?} is no whole disk's name")))?;
            let label = text()?;
            let label = DataLabel::parse(label).ok_or_else(|| {
                Refused::Malformed(format!("{label:?} is no data disk's label to format as"))
            })?;
            return Ok(InitRequest::Format { disk, label });
        }
        Err(Refused::UnknownName(name.to_string()))
    }
}
