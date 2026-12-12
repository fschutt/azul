//! What is inside an OOXML package, checked before anything reads it.
//!
//! A `.docx`, `.xlsx` or `.pptx` file is a zip of XML parts. A few kilobytes of zip can inflate to gigabytes. It can claim a million
//! entries. Its headers can lie about the size of a part. [`open`] inflates every part into a sink and counts the real bytes. A file
//! over a limit is refused with a [`Refusal`], which the app turns into one plain sentence. The libraries that read the file later have
//! limits of their own. This check comes first.

use std::io::{Cursor, Read};

use zip::{result::ZipError, ZipArchive};

/// The first bytes of an OLE2 compound file: what an encrypted Office file and every old binary `.doc`, `.xls` and `.ppt` is.
pub const OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// The ceilings a package is held to. They fit one person's documents with room.
/// A book of a thousand pages, a workbook of a million cells and a deck of a thousand slides are all below them.
/// A file above them is one nobody typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes of the file itself.
    pub max_file_bytes: u64,
    /// The most entries (parts and folders) in the zip.
    pub max_entries: usize,
    /// The most bytes one part may inflate to.
    pub max_part_bytes: u64,
    /// The most bytes one XML part (`.xml`, `.rels`) may inflate to.
    /// A reader holds the whole tree of a part in memory, 40 to 80 times the size of the text (measured on real files).
    /// This limit keeps a phone alive.
    pub max_xml_bytes: u64,
    /// The most bytes all parts inflate to together.
    pub max_total_bytes: u64,
    /// The most a part may inflate to per stored byte (a bomb is thousands to one; real XML is tens to one).
    pub max_ratio: u64,
    /// The ratio is checked only for parts this large: a small part may repeat itself.
    pub ratio_from_bytes: u64,
    /// The most bytes of an old `.xls` or `.xlsb` file that is read. The reader holds every cell of it in memory, about 70 times the size of
    /// the file (measured on an 18 MiB file that took 1.3 GiB).
    pub max_legacy_sheet_bytes: u64,
}

/// The limits of the apps.
/// File: 64 MiB, the kit's own cap. Entries: 10 000. One part: 128 MiB. One XML part: 24 MiB, as a thousand pages of Word are about 20 MiB of XML.
/// All parts together: 512 MiB. Unpack ratio: 250 to one. An old .xls or .xlsb file: 12 MiB.
pub static STANDARD: Limits = Limits {
    max_file_bytes: 64 << 20,
    max_entries: 10_000,
    max_part_bytes: 128 << 20,
    max_xml_bytes: 24 << 20,
    max_total_bytes: 512 << 20,
    max_ratio: 250,
    ratio_from_bytes: 8 << 20,
    max_legacy_sheet_bytes: 12 << 20,
};

impl Default for Limits {
    fn default() -> Self {
        STANDARD
    }
}

/// Why a file is not opened. Each variant is one sentence of the app; [`Refusal::key`] names it and [`Refusal::args`] fills it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The file is empty.
    Empty,
    /// The file is an OLE2 container that is no Word, Excel or PowerPoint file.
    OleContainer,
    /// The file is protected with a password and none was given.
    Encrypted,
    /// The password does not open the file.
    WrongPassword,
    /// The file is of another family (OpenDocument, RTF, an Excel binary workbook): its name.
    Unsupported { what: String },
    /// The file is no zip archive.
    NotAZip,
    /// The zip is cut off or damaged beyond reading.
    Unreadable(String),
    /// The file is bigger than the limit.
    FileTooLarge { bytes: u64, max: u64 },
    /// The zip has more entries than the limit.
    TooManyEntries { entries: usize, max: usize },
    /// One part inflates to more than the limit.
    PartTooLarge { name: String, max: u64 },
    /// All parts together inflate to more than the limit.
    TotalTooLarge { max: u64 },
    /// One part inflates thousands of times: a zip bomb.
    Bomb { name: String },
    /// The zip is a package of another kind than the one asked for (a workbook given as a document).
    WrongKind { found: Kind },
    /// A sheet of the workbook names a part that the file does not have.
    SheetMissing,
    /// The workbook has more cells than the app holds (counted before any engine reads it).
    TooManyCells { count: u64, max: u64 },
    /// The workbook has more formulas than the app holds.
    TooManyFormulas { count: u64, max: u64 },
    /// An old workbook claims a sheet of `rows` by `columns` cells, more than the `max` cells the reader may make room for. No honest
    /// writer says that: the claim is forged or damaged, and a reader that believed it would allocate until the program dies.
    SheetTooBig { rows: u64, columns: u64, max: u64 },
    /// The formulas of the workbook read so many cells (`reads`, lookups over whole columns counted as the engine reads them) that
    /// calculating it would take longer than any person waits; `max` is what the app calculates.
    TooMuchWork { reads: u64, max: u64 },
}

impl Refusal {
    /// The localization key of the sentence.
    #[must_use]
    pub const fn key(&self) -> &'static str {
        match self {
            Self::Empty => "kit-office-refuse-empty",
            Self::OleContainer => "kit-office-refuse-ole",
            Self::Encrypted => "kit-office-refuse-encrypted",
            Self::WrongPassword => "kit-office-refuse-password",
            Self::Unsupported { .. } => "kit-office-refuse-unsupported",
            Self::NotAZip => "kit-office-refuse-not-zip",
            Self::Unreadable(_) => "kit-office-refuse-unreadable",
            Self::FileTooLarge { .. } => "kit-office-refuse-file-large",
            Self::TooManyEntries { .. } => "kit-office-refuse-entries",
            Self::PartTooLarge { .. } => "kit-office-refuse-part-large",
            Self::TotalTooLarge { .. } => "kit-office-refuse-total-large",
            Self::Bomb { .. } => "kit-office-refuse-bomb",
            Self::WrongKind { .. } => "kit-office-refuse-wrong-kind",
            Self::SheetMissing => "kit-office-refuse-sheet-missing",
            Self::TooManyCells { .. } => "kit-office-refuse-cells",
            Self::TooManyFormulas { .. } => "kit-office-refuse-formulas",
            Self::SheetTooBig { .. } => "kit-office-refuse-sheet-size",
            Self::TooMuchWork { .. } => "kit-office-refuse-work",
        }
    }

    /// The values the sentence names, by argument name (sizes in MiB, counts as they are).
    #[must_use]
    pub fn args(&self) -> Vec<(&'static str, String)> {
        let mib = |n: u64| (n >> 20).max(1).to_string();
        // a count of cell reads as millions, rounded up: "3,460 million" is a sentence, "3460000000" is not
        let million = |n: u64| n.div_ceil(1_000_000).to_string();
        match self {
            Self::Unreadable(why) => vec![("why", why.clone())],
            Self::FileTooLarge { bytes, max } => vec![("size", mib(*bytes)), ("max", mib(*max))],
            Self::TooManyEntries { entries, max } => vec![("count", entries.to_string()), ("max", max.to_string())],
            Self::PartTooLarge { name, max } => vec![("part", name.clone()), ("max", mib(*max))],
            Self::TotalTooLarge { max } => vec![("max", mib(*max))],
            Self::Bomb { name } => vec![("part", name.clone())],
            Self::WrongKind { found } => vec![("found", found.name().to_string())],
            Self::TooManyCells { count, max } | Self::TooManyFormulas { count, max } => vec![("count", count.to_string()), ("max", max.to_string())],
            Self::SheetTooBig { rows, columns, max } => vec![("rows", rows.to_string()), ("columns", columns.to_string()), ("max", max.to_string())],
            Self::TooMuchWork { reads, max } => vec![("reads", million(*reads)), ("max", million(*max))],
            Self::Unsupported { what } => vec![("what", what.clone())],
            Self::Empty | Self::OleContainer | Self::Encrypted | Self::WrongPassword | Self::NotAZip | Self::SheetMissing => Vec::new(),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let args: Vec<String> = self.args().into_iter().map(|(k, v)| format!("{k}={v}")).collect();
        write!(f, "{} {}", self.key(), args.join(" "))
    }
}

impl std::error::Error for Refusal {}

/// What kind of Office file a package is, by the part its relationships name as the main one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A Word document (`word/document.xml`).
    Docx,
    /// An Excel workbook (`xl/workbook.xml`).
    Xlsx,
    /// A PowerPoint presentation (`ppt/presentation.xml`).
    Pptx,
    /// A zip of something else.
    Other,
}

impl Kind {
    /// The name the sentences use.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Docx => "Word",
            Self::Xlsx => "Excel",
            Self::Pptx => "PowerPoint",
            Self::Other => "other",
        }
    }
}

/// One part of the package, as it really inflates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The name in the zip (`word/document.xml`).
    pub name: String,
    /// The bytes the part inflates to, counted while inflating (the zip header is not trusted).
    pub bytes: u64,
}

/// A package that passed the limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// Every part, in the zip's order.
    pub entries: Vec<Entry>,
    /// Parts that could not be inflated to their end (a damaged zip member); a reader decides what that costs.
    pub damaged: Vec<String>,
}

pub(crate) fn zip_refusal(e: &ZipError) -> Refusal {
    match e {
        ZipError::InvalidArchive(_) | ZipError::UnsupportedArchive(_) => Refusal::NotAZip,
        ZipError::Io(io) => Refusal::Unreadable(io.to_string()),
        other => Refusal::Unreadable(other.to_string()),
    }
}

/// The most a part of this name may inflate to: an XML part is held to its own, lower limit.
pub(crate) fn part_cap(name: &str, limits: &Limits) -> u64 {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".xml") || lower.ends_with(".rels") {
        limits.max_xml_bytes.min(limits.max_part_bytes)
    } else {
        limits.max_part_bytes
    }
}

/// Opens the package at `bytes` under `limits`: every part is inflated into a sink and counted.
///
/// # Errors
/// A [`Refusal`] when the file is empty, an OLE2 container, no zip, over a limit, or a bomb.
pub fn open(bytes: &[u8], limits: &Limits) -> Result<Package, Refusal> {
    if bytes.is_empty() {
        return Err(Refusal::Empty);
    }
    if bytes.len() as u64 > limits.max_file_bytes {
        return Err(Refusal::FileTooLarge { bytes: bytes.len() as u64, max: limits.max_file_bytes });
    }
    if bytes.starts_with(&OLE_MAGIC) {
        return Err(Refusal::OleContainer);
    }
    if !bytes.starts_with(b"PK") {
        return Err(Refusal::NotAZip);
    }
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| zip_refusal(&e))?;
    if zip.len() > limits.max_entries {
        return Err(Refusal::TooManyEntries { entries: zip.len(), max: limits.max_entries });
    }
    // the names and the declared sizes first: a header that claims more than a part may hold is refused before any inflating
    let mut raw = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        let part = zip.by_index_raw(i).map_err(|e| zip_refusal(&e))?;
        let name = part.name().map_or_else(|_| String::from("?"), |n| n.to_string());
        let cap = part_cap(&name, limits);
        if part.size() > cap {
            return Err(Refusal::PartTooLarge { name, max: cap });
        }
        raw.push((name, part.is_dir()));
    }
    let mut entries = Vec::with_capacity(raw.len());
    let mut damaged = Vec::new();
    let mut total = 0u64;
    let mut buf = vec![0u8; 64 << 10];
    for (i, (name, is_dir)) in raw.into_iter().enumerate() {
        if is_dir {
            continue;
        }
        let Ok(mut part) = zip.by_index(i) else {
            damaged.push(name);
            continue;
        };
        let stored = part.compressed_size().max(1);
        let cap = part_cap(&name, limits);
        let mut inflated = 0u64;
        loop {
            match part.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    inflated += n as u64;
                    total += n as u64;
                    if inflated > cap {
                        return Err(Refusal::PartTooLarge { name, max: cap });
                    }
                    if total > limits.max_total_bytes {
                        return Err(Refusal::TotalTooLarge { max: limits.max_total_bytes });
                    }
                    if inflated >= limits.ratio_from_bytes && inflated / stored > limits.max_ratio {
                        return Err(Refusal::Bomb { name });
                    }
                }
                Err(_) => {
                    damaged.push(name.clone());
                    break;
                }
            }
        }
        entries.push(Entry { name, bytes: inflated });
    }
    Ok(Package { entries, damaged })
}

impl Package {
    /// Whether a part of exactly this name is in the package.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.entries.iter().any(|e| e.name == name)
    }

    /// How many parts are named `<prefix>...<suffix>` (`word/media/`, `""`).
    #[must_use]
    pub fn count(&self, prefix: &str, suffix: &str) -> usize {
        self.entries.iter().filter(|e| e.name.starts_with(prefix) && e.name.ends_with(suffix) && e.name.len() > prefix.len()).count()
    }

    /// The main part of a Word document: `word/document.xml`, or the numbered one that Word Online writes (`word/document2.xml`).
    #[must_use]
    pub fn docx_main(&self) -> Option<&str> {
        if self.has("word/document.xml") {
            return Some("word/document.xml");
        }
        self.entries
            .iter()
            .map(|e| e.name.as_str())
            .filter(|n| n.strip_prefix("word/document").and_then(|rest| rest.strip_suffix(".xml")).is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())))
            .min_by_key(|n| n.len())
    }

    /// The kind of the package: the main part that is there.
    #[must_use]
    pub fn kind(&self) -> Kind {
        if self.docx_main().is_some() {
            Kind::Docx
        } else if self.has("xl/workbook.xml") {
            Kind::Xlsx
        } else if self.has("ppt/presentation.xml") {
            Kind::Pptx
        } else {
            Kind::Other
        }
    }

    /// [`open`] for a package that must be of `kind`.
    ///
    /// # Errors
    /// Every refusal of [`open`], and [`Refusal::WrongKind`] when the package is another kind.
    pub fn expect(self, kind: Kind) -> Result<Self, Refusal> {
        let found = self.kind();
        if found == kind {
            Ok(self)
        } else {
            Err(Refusal::WrongKind { found })
        }
    }
}

/// One part of the package at `bytes`, inflated up to `max` bytes (the part is cut there).
#[must_use]
pub fn read_part(bytes: &[u8], name: &str, max: u64) -> Option<Vec<u8>> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let part = zip.by_name(name).ok()?;
    let mut out = Vec::new();
    part.take(max).read_to_end(&mut out).ok()?;
    Some(out)
}

/// How often `needle` occurs in `haystack` (not overlapping).
#[must_use]
pub fn count_marker(haystack: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() || haystack.len() < needle.len() {
        return 0;
    }
    let mut count = 0;
    let mut at = 0;
    let first = needle[0];
    while at + needle.len() <= haystack.len() {
        match haystack[at..=haystack.len() - needle.len()].iter().position(|&b| b == first) {
            Some(p) => {
                let start = at + p;
                if haystack[start..start + needle.len()] == *needle {
                    count += 1;
                    at = start + needle.len();
                } else {
                    at = start + 1;
                }
            }
            None => break,
        }
    }
    count
}

#[cfg(test)]
#[path = "package_test.rs"]
mod package_test;
