//! What a file is, before a reader opens it.
//!
//! A person hands an app a file. It may be a package of the current kind (`.docx`, `.xlsm`, `.potx`), an old binary file (`.doc`, `.xls`,
//! `.ppt`), a file protected with a password, or something else. [`open`] looks at the bytes, not at the name. It returns the package
//! the readers take, or the plain reason why there is none.
//!
//! - A package is checked by [`crate::package::open`]. Macro-enabled files and templates have the same layout as their base kind.
//! - An old binary file is read by `office_oxide` and written as the package of the current kind, which the readers then take. Text,
//!   tables and basic formatting survive. Embedded objects, comments and macros do not.
//! - A password-protected file is decrypted when the person gave the password (feature `crypto`). Office's own default passwords are tried
//!   without asking. An old workbook (`.xls`, Excel 5 to 2003) is deciphered record by record (XOR, RC4 and RC4
//!   CryptoAPI) and then read as the plain workbook it was.
//! - A file of another family (OpenDocument, RTF, an Excel binary workbook) is refused with its name.

use crate::package::{self, Kind, Limits, Package, Refusal, OLE_MAGIC};

/// The family of an Office file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Word,
    Excel,
    PowerPoint,
}

impl Family {
    /// The kind of package the family is written as.
    #[must_use]
    pub const fn kind(self) -> Kind {
        match self {
            Self::Word => Kind::Docx,
            Self::Excel => Kind::Xlsx,
            Self::PowerPoint => Kind::Pptx,
        }
    }
}

/// How the package came to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The file is a package of the current kind.
    Package,
    /// The file was protected with a password and is decrypted.
    Decrypted,
    /// The file is an old binary file or an OpenDocument file, written again as a package of the current kind.
    Legacy,
    /// The file is a package whose part names broke a rule of the standard (backslashes, another case, a main part in another place): the
    /// package has the standard names, the file has not.
    Renamed,
    /// The end of the file is missing or its list of parts is damaged: the package is made of the whole parts that are in the file
    /// ([`crate::recover`]). The file is not the package, and a part that was cut off is not in it.
    Recovered,
}

/// An Office file ready for the readers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub family: Family,
    /// The bytes of a package that [`crate::package::open`] accepted.
    pub package: Vec<u8>,
    /// What [`crate::package::open`] found in it (the parts and their real sizes), so no reader counts them again.
    pub info: Package,
    pub origin: Origin,
}

fn family_of(kind: Kind) -> Option<Family> {
    match kind {
        Kind::Docx => Some(Family::Word),
        Kind::Xlsx => Some(Family::Excel),
        Kind::Pptx => Some(Family::PowerPoint),
        Kind::Other => None,
    }
}

/// What a zip is when it is no Office package: the name of the kind, for the sentence.
fn other_zip(package: &Package, bytes: &[u8]) -> Refusal {
    let mimetype = package::read_part(bytes, "mimetype", 1 << 10).map(|m| String::from_utf8_lossy(&m).to_ascii_lowercase()).unwrap_or_default();
    let what = if mimetype.contains("opendocument.text") {
        "an OpenDocument text file (.odt)"
    } else if mimetype.contains("opendocument.spreadsheet") {
        "an OpenDocument spreadsheet (.ods)"
    } else if mimetype.contains("opendocument.presentation") {
        "an OpenDocument presentation (.odp)"
    } else if mimetype.contains("opendocument") {
        "an OpenDocument file"
    } else if package.has("xl/workbook.bin") {
        "an Excel binary workbook (.xlsb)"
    } else if package.count("Index/", ".iwa") > 0 {
        "an Apple Pages, Numbers or Keynote file"
    } else if package.has("META-INF/manifest.xml") || package.has("mimetype") {
        "an OpenDocument file"
    } else {
        "a zip archive"
    };
    Refusal::Unsupported { what: what.to_string() }
}

/// The signature of the record that ends a zip and tells where its list of parts is.
const ZIP_END: [u8; 4] = [b'P', b'K', 5, 6];

/// What a file that is no zip is, when the person would know it by name.
fn not_a_zip(bytes: &[u8]) -> Refusal {
    if bytes.starts_with(b"PK") {
        // a zip that cannot be read: its end is missing (a download or a copy stopped early), or the list of its parts is damaged
        let tail = &bytes[bytes.len().saturating_sub(70_000)..];
        let ended = tail.windows(ZIP_END.len()).any(|w| w == ZIP_END);
        return Refusal::Unreadable(if ended { "the list of its parts is damaged".to_string() } else { "the end of the file is missing: a download or a copy stopped early".to_string() });
    }
    // an Excel sheet from before 1995 is a stream of records, no compound file
    if matches!(bytes, [0x09, 0x00 | 0x02 | 0x04, 0x04 | 0x06, 0x00, ..]) {
        return Refusal::Unsupported { what: "an Excel sheet from before 1995 (Excel 2 to 4)".to_string() };
    }
    // Word 2.0 for Windows
    if bytes.starts_with(&[0xDB, 0xA5, 0x2D, 0x00]) {
        return Refusal::Unsupported { what: "a Word 2.0 document (1991)".to_string() };
    }
    let head: Vec<u8> = bytes.iter().take(512).copied().collect();
    let text = String::from_utf8_lossy(&head);
    let what = if text.starts_with("{\\rtf") {
        Some("a Rich Text Format file (.rtf)")
    } else if text.contains("<pkg:package") || text.contains("urn:schemas-microsoft-com:office:word") || text.contains("<w:wordDocument") {
        Some("a flat XML Word document")
    } else if text.contains("<Workbook") && text.contains("urn:schemas-microsoft-com:office:spreadsheet") {
        Some("an XML spreadsheet 2003 file")
    } else if text.trim_start().to_ascii_lowercase().starts_with("<!doctype html") || text.trim_start().to_ascii_lowercase().starts_with("<html") {
        Some("an HTML page")
    } else if bytes.starts_with(b"%PDF") {
        Some("a PDF file")
    } else {
        None
    };
    match what {
        Some(what) => Refusal::Unsupported { what: what.to_string() },
        None => Refusal::NotAZip,
    }
}

/// The file at `bytes` read from the start, when its list of parts is missing or damaged and the parts that are whole make an Office package.
fn recovered(bytes: &[u8], limits: &Limits) -> Option<Result<Opened, Refusal>> {
    let package = crate::recover::rebuild(bytes, limits.max_entries)?;
    let info = match package::open(&package, limits) {
        Ok(info) => info,
        // a bomb or a part over a limit stays what it is
        Err(refusal @ (Refusal::Bomb { .. } | Refusal::PartTooLarge { .. } | Refusal::TotalTooLarge { .. } | Refusal::TooManyEntries { .. })) => return Some(Err(refusal)),
        Err(_) => return None,
    };
    let family = family_of(info.kind())?;
    Some(Ok(Opened { family, package, info, origin: Origin::Recovered }))
}

/// Opens the file at `bytes` as an Office package of the current kind.
///
/// `password` is what the person typed for a protected file; `None` tries only Office's default passwords.
///
/// # Errors
/// A [`Refusal`] with the plain reason: empty, too big, a bomb, damaged, protected, another family, or no Office file at all.
pub fn open(bytes: &[u8], limits: &Limits, password: Option<&str>) -> Result<Opened, Refusal> {
    if bytes.is_empty() {
        return Err(Refusal::Empty);
    }
    if bytes.len() as u64 > limits.max_file_bytes {
        return Err(Refusal::FileTooLarge { bytes: bytes.len() as u64, max: limits.max_file_bytes });
    }
    if bytes.starts_with(&OLE_MAGIC) {
        return open_ole(bytes, limits, password);
    }
    let package = match package::open(bytes, limits) {
        Ok(package) => package,
        Err(Refusal::NotAZip) => return recovered(bytes, limits).unwrap_or_else(|| Err(not_a_zip(bytes))),
        Err(other) => return Err(other),
    };
    match family_of(package.kind()) {
        Some(family) => Ok(Opened { family, package: bytes.to_vec(), info: package, origin: Origin::Package }),
        None => {
            // names written another way: Office opens such a file, so does this
            if let Some(fixed) = crate::names::fixed(bytes) {
                if let Ok(info) = package::open(&fixed, limits) {
                    if let Some(family) = family_of(info.kind()) {
                        return Ok(Opened { family, package: fixed, info, origin: Origin::Renamed });
                    }
                }
            }
            // an OpenDocument text file or presentation is converted to the package of the family it is
            #[cfg(feature = "odf")]
            {
                if let Some(kind) = crate::odf::kind(bytes) {
                    let made = crate::odf::convert(bytes, kind, limits)?;
                    let info = package::open(&made, limits)?;
                    let family = family_of(info.kind()).ok_or_else(|| Refusal::WrongKind { found: info.kind() })?;
                    return Ok(Opened { family, package: made, info, origin: Origin::Legacy });
                }
            }
            #[cfg(feature = "calamine")]
            {
                if package.has("xl/workbook.bin") || is_ods(bytes) {
                    // the reader of OpenDocument spreadsheets waits for the end tag of a table and never stops at the end of the text
                    if is_ods(bytes) {
                        check_ods(bytes, limits)?;
                    }
                    return from_calamine(bytes, limits).map_err(|r| match r {
                        // calamine's own words ("Cannot detect file format") say nothing to a person
                        Refusal::Unreadable(_) if is_ods(bytes) => Refusal::Unreadable("this OpenDocument spreadsheet could not be read: it may be protected with a password or damaged".to_string()),
                        other => other,
                    });
                }
            }
            Err(other_zip(&package, bytes))
        }
    }
}

/// Whether the zip is an OpenDocument spreadsheet.
#[cfg(feature = "calamine")]
fn is_ods(bytes: &[u8]) -> bool {
    package::read_part(bytes, "mimetype", 1 << 10).is_some_and(|m| String::from_utf8_lossy(&m).contains("opendocument.spreadsheet"))
}

/// The XML parts of an OpenDocument spreadsheet, checked for their shape before calamine reads them: its reader loops without end on a
/// table that is never closed, so a file whose elements do not close is refused here, with the part and the element, and is never given
/// to it.
#[cfg(feature = "calamine")]
fn check_ods(bytes: &[u8], limits: &Limits) -> Result<(), Refusal> {
    for part in ["content.xml", "styles.xml", "meta.xml"] {
        let Some(raw) = package::read_part(bytes, part, limits.max_xml_bytes) else {
            continue;
        };
        crate::xml_lite::balance(&String::from_utf8_lossy(&raw)).map_err(|why| Refusal::Unreadable(format!("the OpenDocument spreadsheet is damaged: {part}: {why}")))?;
    }
    Ok(())
}

/// A spreadsheet that calamine reads (`.xls`, `.xlsb`, `.ods`), as the package the engine reads.
#[cfg(feature = "calamine")]
fn from_calamine(bytes: &[u8], limits: &Limits) -> Result<Opened, Refusal> {
    // the reader keeps every cell in memory: a big old workbook is refused before it is read
    if !is_ods(bytes) && bytes.len() as u64 > limits.max_legacy_sheet_bytes {
        return Err(Refusal::FileTooLarge { bytes: bytes.len() as u64, max: limits.max_legacy_sheet_bytes });
    }
    // the reader reserves memory for the sheet size the file claims: a claim no sheet has is refused before it is believed
    if bytes.starts_with(&OLE_MAGIC) {
        crate::biff_dims::check_xls(bytes, limits)?;
    }
    let made = crate::sheets_import::to_xlsx_within(bytes, limits.max_xml_bytes)?;
    let info = package::open(&made, limits)?;
    Ok(Opened { family: Family::Excel, package: made, info, origin: Origin::Legacy })
}

/// The streams that name a compound file: an encrypted package, or one of the three old formats.
#[cfg(feature = "docx")]
enum Ole {
    Encrypted,
    Old(office_oxide::DocumentFormat),
    /// A presentation of PowerPoint 4.0 (1994), which has no "PowerPoint Document" stream.
    PowerPoint4,
    Unknown,
}

#[cfg(feature = "docx")]
fn sniff_ole(bytes: &[u8]) -> Result<Ole, Refusal> {
    use office_oxide::{cfb::CfbReader, DocumentFormat};
    // a panic is a refusal where the build unwinds; a shipped build aborts, so the reader is only as safe as `open_test` makes it
    std::panic::catch_unwind(|| -> Result<Ole, Refusal> {
        let reader = CfbReader::new(std::io::Cursor::new(bytes)).map_err(|e| Refusal::Unreadable(e.to_string()))?;
        Ok(if reader.has_stream("EncryptionInfo") && reader.has_stream("EncryptedPackage") {
            Ole::Encrypted
        } else if reader.has_stream("WordDocument") {
            Ole::Old(DocumentFormat::Doc)
        } else if reader.has_stream("Workbook") || reader.has_stream("Book") {
            Ole::Old(DocumentFormat::Xls)
        } else if reader.has_stream("PowerPoint Document") {
            Ole::Old(DocumentFormat::Ppt)
        } else if reader.has_stream("PP40") {
            Ole::PowerPoint4
        } else {
            Ole::Unknown
        })
    })
    .map_err(|_| Refusal::Unreadable("the reader stopped on this file".to_string()))?
}

#[cfg(not(feature = "docx"))]
fn open_ole(_bytes: &[u8], _limits: &Limits, _password: Option<&str>) -> Result<Opened, Refusal> {
    Err(Refusal::OleContainer)
}

#[cfg(feature = "docx")]
fn open_ole(bytes: &[u8], limits: &Limits, password: Option<&str>) -> Result<Opened, Refusal> {
    match sniff_ole(bytes)? {
        Ole::Encrypted => decrypt(bytes, limits, password),
        Ole::Old(format) => {
            // a workbook with a password to open is deciphered first: neither reader of workbooks does it
            #[cfg(feature = "crypto")]
            {
                if format == office_oxide::DocumentFormat::Xls {
                    if let Some(opened) = open_protected_workbook(bytes, limits, password)? {
                        return Ok(opened);
                    }
                }
            }
            match convert_old(bytes, format, limits) {
                Err(Refusal::Unreadable(why)) if why.to_ascii_lowercase().contains("encrypt") || why.to_ascii_lowercase().contains("password") => {
                    decrypt(bytes, limits, password)
                }
                other => other,
            }
        }
        Ole::PowerPoint4 => Err(Refusal::Unsupported { what: "a PowerPoint 4.0 presentation (1994)".to_string() }),
        Ole::Unknown => Err(Refusal::OleContainer),
    }
}

/// The passwords Office itself uses when the person set none: a workbook marked read-only, and the fixed one of old Excel files.
#[cfg(feature = "crypto")]
const DEFAULT_PASSWORDS: [&str; 2] = ["", "VelvetSweatshop"];

/// Whether every entry of the file's directory that the decryption reaches has a name. The decryption reads the length of a name and takes
/// two away from it: a name of no length makes it index outside its buffer, and a shipped app aborts on that. The walk is the one the
/// decryption makes: from the root through the children, and from each entry through its two siblings.
#[cfg(feature = "crypto")]
fn directory_is_named(bytes: &[u8]) -> bool {
    use office_oxide::cfb::CfbReader;
    const NONE: u32 = 0xFFFF_FFFF;
    let Ok(reader) = CfbReader::new(std::io::Cursor::new(bytes)) else { return false };
    let entries = reader.entries();
    let mut seen = vec![false; entries.len()];
    // the root is walked through its child alone
    let Some(root) = entries.first() else { return false };
    if root.name.is_empty() {
        return false;
    }
    seen[0] = true;
    let mut next: Vec<u32> = vec![root.child];
    while let Some(at) = next.pop() {
        if at == NONE {
            continue;
        }
        let at = at as usize;
        let Some(entry) = entries.get(at) else { return false };
        if seen[at] || entry.name.is_empty() {
            return false;
        }
        seen[at] = true;
        next.extend([entry.child, entry.left_sibling, entry.right_sibling]);
    }
    true
}

/// A workbook of Excel 5 to 2003 that has a password to open: deciphered with the password of the person (or with the two of Office when
/// there is none) and read as the plain workbook it was. `None` when it has no password to open.
#[cfg(feature = "crypto")]
fn open_protected_workbook(bytes: &[u8], limits: &Limits, password: Option<&str>) -> Result<Option<Opened>, Refusal> {
    use crate::xls_crypt::{unlock_with, Failure};
    match unlock_with(bytes, password) {
        Ok(None) => Ok(None),
        Ok(Some(plain)) => convert_old(&plain, office_oxide::DocumentFormat::Xls, limits).map(Some),
        Err(Failure::NeedsPassword) => Err(if password.is_some() { Refusal::WrongPassword } else { Refusal::Encrypted }),
        Err(Failure::Unsupported(_)) => Err(Refusal::Unsupported { what: "protected with an encryption this app does not know".to_string() }),
        Err(Failure::Damaged(why)) => Err(Refusal::Unreadable(why.to_string())),
    }
}

/// The most bytes the description of a protection (the `EncryptionInfo` stream) may have. A real one is one or two kilobytes. Its reader
/// (quick-xml 0.38, in office-crypto) compares each attribute of a start tag with all the ones before it and keeps a binding for every
/// namespace declaration, so the time and the memory it takes grow with the size of the tag (RUSTSEC-2026-0194 and RUSTSEC-2026-0195,
/// no fixed version of office-crypto yet): the cap bounds both for a file that is not what it says.
#[cfg(feature = "crypto")]
const MAX_ENCRYPTION_INFO_BYTES: usize = 32 * 1024;

#[cfg(feature = "crypto")]
fn decrypt(bytes: &[u8], limits: &Limits, password: Option<&str>) -> Result<Opened, Refusal> {
    if !directory_is_named(bytes) {
        return Err(Refusal::Unreadable("the list of its parts is damaged".to_string()));
    }
    let description = crate::cfb_map::find(bytes, "EncryptionInfo").ok().flatten();
    if description.is_some_and(|stream| stream.len() > MAX_ENCRYPTION_INFO_BYTES) {
        return Err(Refusal::Unreadable("the description of its protection is too large".to_string()));
    }
    let tries: Vec<&str> = match password {
        Some(given) => vec![given],
        None => DEFAULT_PASSWORDS.to_vec(),
    };
    let mut unsupported = false;
    for pass in tries {
        match office_crypto::decrypt_from_bytes(bytes.to_vec(), pass) {
            Ok(plain) => {
                if plain.starts_with(&OLE_MAGIC) {
                    // an old binary file inside the protection: its decrypted compound file is read as one, and never decrypted again
                    return match sniff_ole(&plain)? {
                        Ole::Old(format) => convert_old(&plain, format, limits),
                        _ => Err(Refusal::Unreadable("the file is protected twice".to_string())),
                    };
                }
                match package::open(&plain, limits) {
                    Ok(package) => {
                        return match family_of(package.kind()) {
                            Some(family) => Ok(Opened { family, package: plain, info: package, origin: Origin::Decrypted }),
                            None => Err(other_zip(&package, &plain)),
                        };
                    }
                    // a password that is not the right one can still "decrypt" into noise
                    Err(Refusal::NotAZip) => {}
                    Err(other) => return Err(other),
                }
            }
            // an encryption the reader does not implement (its own words are for programmers)
            Err(office_crypto::DecryptError::Unimplemented(_)) => unsupported = true,
            Err(_) => {}
        }
    }
    match (unsupported, password) {
        (true, _) => Err(Refusal::Unsupported { what: "protected with an encryption this app does not know".to_string() }),
        (false, Some(_)) => Err(Refusal::WrongPassword),
        (false, None) => Err(Refusal::Encrypted),
    }
}

#[cfg(all(feature = "docx", not(feature = "crypto")))]
fn decrypt(_bytes: &[u8], _limits: &Limits, password: Option<&str>) -> Result<Opened, Refusal> {
    Err(if password.is_some() { Refusal::WrongPassword } else { Refusal::Encrypted })
}

/// An old binary file written again as a package of the current kind: `office_oxide` reads it into its tree, and its writer makes the
/// package. The result passes the same checks as any package.
#[cfg(feature = "docx")]
fn convert_old(bytes: &[u8], format: office_oxide::DocumentFormat, limits: &Limits) -> Result<Opened, Refusal> {
    use office_oxide::{create::create_from_ir_to_writer, DocumentFormat, Document as OfficeDocument};
    // a spreadsheet is read by calamine when the feature is on; office_oxide is the second try
    #[cfg(feature = "calamine")]
    {
        if format == DocumentFormat::Xls {
            match from_calamine(bytes, limits) {
                Ok(opened) => return Ok(opened),
                // too big for this reader is too big for the second one as well
                Err(big @ (Refusal::FileTooLarge { .. } | Refusal::SheetTooBig { .. })) => return Err(big),
                Err(_) => {}
            }
        }
    }
    let (target, family) = match format {
        DocumentFormat::Doc => (DocumentFormat::Docx, Family::Word),
        DocumentFormat::Xls => (DocumentFormat::Xlsx, Family::Excel),
        _ => (DocumentFormat::Pptx, Family::PowerPoint),
    };
    let options = crate::docx_read::parse_options();
    let made = std::panic::catch_unwind(|| {
        let opened = OfficeDocument::from_reader_with(std::io::Cursor::new(bytes.to_vec()), format, &options).map_err(|e| e.to_string())?;
        let mut out = std::io::Cursor::new(Vec::new());
        create_from_ir_to_writer(&opened.to_ir(), target, &mut out).map_err(|e| e.to_string())?;
        Ok::<Vec<u8>, String>(out.into_inner())
    })
    .map_err(|_| Refusal::Unreadable("the reader stopped on this file".to_string()))?
    .map_err(Refusal::Unreadable)?;
    let package = package::open(&made, limits)?;
    if package.kind() != family.kind() {
        return Err(Refusal::WrongKind { found: package.kind() });
    }
    Ok(Opened { family, package: made, info: package, origin: Origin::Legacy })
}

#[cfg(test)]
#[path = "open_test.rs"]
mod open_test;
