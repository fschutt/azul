use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, ZipWriter};

use super::*;
use crate::package::STANDARD;

fn zip_of(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn refusal(bytes: &[u8]) -> Refusal {
    open(bytes, &STANDARD, None).expect_err("a refusal")
}

#[test]
fn the_three_families_of_packages_open_as_they_are() {
    for (part, family) in [("word/document.xml", Family::Word), ("xl/workbook.xml", Family::Excel), ("ppt/presentation.xml", Family::PowerPoint)] {
        let file = zip_of(&[("[Content_Types].xml", b"<Types/>"), (part, b"<x/>")]);
        let opened = open(&file, &STANDARD, None).unwrap();
        assert_eq!((opened.family, opened.origin), (family, Origin::Package));
        assert_eq!(opened.package, file, "the package is the file itself");
    }
    // Word Online numbers the main part
    let numbered = zip_of(&[("word/document2.xml", b"<x/>")]);
    assert_eq!(open(&numbered, &STANDARD, None).unwrap().family, Family::Word);
}

#[test]
fn a_file_that_is_no_office_file_says_what_it_is_when_it_can() {
    assert_eq!(refusal(b""), Refusal::Empty);
    assert_eq!(refusal(b"just some words"), Refusal::NotAZip);
    assert_eq!(refusal(b"{\\rtf1\\ansi hello}"), Refusal::Unsupported { what: "a Rich Text Format file (.rtf)".to_string() });
    assert_eq!(refusal(b"%PDF-1.7 ..."), Refusal::Unsupported { what: "a PDF file".to_string() });
    assert_eq!(refusal(b"<?xml version=\"1.0\"?><pkg:package xmlns:pkg=\"http://schemas.microsoft.com/office/2006/xmlPackage\"/>"), Refusal::Unsupported { what: "a flat XML Word document".to_string() });
    let odt = zip_of(&[("mimetype", b"application/vnd.oasis.opendocument.text"), ("content.xml", b"<x/>")]);
    if cfg!(feature = "odf") {
        // the text reader is tried and says plainly that this one has no text
        assert!(matches!(refusal(&odt), Refusal::Unreadable(why) if why.contains("no text")), "{:?}", refusal(&odt));
    } else {
        assert_eq!(refusal(&odt), Refusal::Unsupported { what: "an OpenDocument text file (.odt)".to_string() });
    }
    let ods = zip_of(&[("mimetype", b"application/vnd.oasis.opendocument.spreadsheet")]);
    if cfg!(feature = "calamine") {
        // the spreadsheet reader is tried and says plainly that it cannot read this one
        assert!(matches!(refusal(&ods), Refusal::Unreadable(why) if why.contains("OpenDocument")));
    } else {
        assert_eq!(refusal(&ods), Refusal::Unsupported { what: "an OpenDocument spreadsheet (.ods)".to_string() });
    }
    let xlsb = zip_of(&[("xl/workbook.bin", b"x")]);
    if cfg!(feature = "calamine") {
        // the workbook reader is tried first and says that it cannot read this one
        assert!(matches!(refusal(&xlsb), Refusal::Unreadable(_)), "{:?}", refusal(&xlsb));
    } else {
        assert_eq!(refusal(&xlsb), Refusal::Unsupported { what: "an Excel binary workbook (.xlsb)".to_string() });
    }
    let other = zip_of(&[("hello.txt", b"hi")]);
    assert_eq!(refusal(&other), Refusal::Unsupported { what: "a zip archive".to_string() });
}

#[test]
fn a_file_over_the_limit_is_refused_before_anything_reads_it() {
    let limits = Limits { max_file_bytes: 100, ..STANDARD };
    let file = zip_of(&[("word/document.xml", &[b'a'; 5000])]);
    assert!(matches!(open(&file, &limits, None), Err(Refusal::FileTooLarge { .. })));
}

#[test]
fn a_compound_file_that_is_cut_or_damaged_is_a_refusal_never_a_panic() {
    let mut file = OLE_MAGIC.to_vec();
    file.extend_from_slice(&[0u8; 512]);
    assert!(matches!(open(&file, &STANDARD, None), Err(Refusal::Unreadable(_) | Refusal::OleContainer)), "{:?}", open(&file, &STANDARD, None));
    // every prefix of a header, and a flip of each of its bytes
    for len in 0..OLE_MAGIC.len() + 40 {
        let mut part = OLE_MAGIC.to_vec();
        part.resize(len.max(OLE_MAGIC.len()), 0);
        assert!(open(&part[..len.min(part.len())], &STANDARD, None).is_err());
    }
    for at in 8..40 {
        let mut flipped = file.clone();
        flipped[at] ^= 0xFF;
        let answer = open(&flipped, &STANDARD, None);
        assert!(!matches!(answer, Err(Refusal::Unreadable(ref why)) if why.contains("stopped")), "the reader stopped at byte {at}");
    }
}

#[test]
fn a_package_is_still_checked_for_bombs() {
    let limits = Limits { ratio_from_bytes: 1 << 10, max_ratio: 50, ..STANDARD };
    let bomb = zip_of(&[("word/document.xml", &vec![0u8; 4 << 20])]);
    assert!(matches!(open(&bomb, &limits, None), Err(Refusal::Bomb { .. })));
}

#[test]
fn a_zip_that_is_cut_or_damaged_opens_from_its_whole_parts_or_says_so_and_not_that_it_is_no_zip() {
    let file = zip_of(&[("word/document.xml", &[b'a'; 4000])]);
    // the end is missing and the part is whole: a copy stopped early, the file opens from the part
    let cut = &file[..file.len() - 40];
    let opened = open(cut, &STANDARD, None).expect("opens from the part");
    assert_eq!((opened.family, opened.origin), (Family::Word, Origin::Recovered));
    // the end is missing and the part is cut: nothing whole is left, and the refusal says that the end of the file is missing
    let half = &file[..60];
    assert!(matches!(refusal(half), Refusal::Unreadable(why) if why.contains("end of the file")), "{:?}", refusal(half));
    // the end is there and the list of the parts is not right: the parts are read from the start
    let mut damaged = file.clone();
    let at = damaged.windows(4).position(|w| w == [b'P', b'K', 1, 2]).unwrap();
    damaged[at + 2] = 9;
    assert_eq!(open(&damaged, &STANDARD, None).expect("opens from the part").origin, Origin::Recovered);
    // the list and the first part are both damaged: no part is whole, and the refusal says the list is damaged
    damaged[2] = 9;
    assert!(matches!(refusal(&damaged), Refusal::Unreadable(why) if !why.contains("end of the file")), "{:?}", refusal(&damaged));
}

#[test]
fn files_from_before_the_compound_files_are_named() {
    // BIFF3 (Excel 3.0): a record stream, no compound file
    let biff3 = [0x09, 0x02, 0x06, 0x00, 0, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(refusal(&biff3), Refusal::Unsupported { what: "an Excel sheet from before 1995 (Excel 2 to 4)".to_string() });
    let word2 = [0xDB, 0xA5, 0x2D, 0x00, 0x31, 0x40, 0x09, 0x04];
    assert_eq!(refusal(&word2), Refusal::Unsupported { what: "a Word 2.0 document (1991)".to_string() });
}

#[test]
fn a_package_with_backslashes_in_its_names_opens_as_a_package_of_its_kind() {
    let file = zip_of(&[("[content_types].xml", b"<Types/>"), ("xl\\workbook.xml", b"<x/>")]);
    let opened = open(&file, &STANDARD, None).unwrap();
    assert_eq!((opened.family, opened.origin), (Family::Excel, Origin::Renamed));
    assert!(opened.info.has("xl/workbook.xml"));
}

#[cfg(feature = "calamine")]
#[test]
fn a_big_old_workbook_is_refused_before_it_is_read() {
    let file = zip_of(&[("xl/workbook.bin", b"x")]);
    let limits = Limits { max_legacy_sheet_bytes: 10, ..STANDARD };
    assert!(matches!(open(&file, &limits, None), Err(Refusal::FileTooLarge { max: 10, .. })), "{:?}", open(&file, &limits, None));
}

/// One directory entry of a compound file: its name, kind (1 storage, 2 stream, 5 root), left and right sibling, child, first sector, size.
#[cfg(feature = "crypto")]
type Entry<'a> = (&'a str, u8, u32, u32, u32, u32, u32);

/// A compound file of version 3 with one sector of allocation table, one of directory and `chains` of data sectors `(first, count)`.
#[cfg(feature = "crypto")]
fn compound(entries: &[Entry<'_>], chains: &[(u32, u32)]) -> Vec<u8> {
    const END: u32 = 0xFFFF_FFFE;
    const FREE: u32 = 0xFFFF_FFFF;
    let mut file = vec![0u8; 512];
    file[..8].copy_from_slice(&OLE_MAGIC);
    file[24..26].copy_from_slice(&0x3Eu16.to_le_bytes());
    file[26..28].copy_from_slice(&3u16.to_le_bytes());
    file[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
    file[30..32].copy_from_slice(&9u16.to_le_bytes());
    file[32..34].copy_from_slice(&6u16.to_le_bytes());
    file[44..48].copy_from_slice(&1u32.to_le_bytes());
    file[48..52].copy_from_slice(&1u32.to_le_bytes());
    file[56..60].copy_from_slice(&4096u32.to_le_bytes());
    file[60..64].copy_from_slice(&END.to_le_bytes());
    file[68..72].copy_from_slice(&END.to_le_bytes());
    for i in 0..109usize {
        let value = if i == 0 { 0 } else { FREE };
        file[76 + i * 4..80 + i * 4].copy_from_slice(&value.to_le_bytes());
    }
    let mut table = vec![FREE; 128];
    table[0] = 0xFFFF_FFFD;
    table[1] = END;
    for &(first, count) in chains {
        for k in 0..count {
            table[(first + k) as usize] = if k + 1 == count { END } else { first + k + 1 };
        }
    }
    file.extend(table.iter().flat_map(|v| v.to_le_bytes()));
    let mut directory = vec![0u8; 512];
    for (i, &(name, kind, left, right, child, start, size)) in entries.iter().enumerate() {
        let at = i * 128;
        let units: Vec<u16> = name.encode_utf16().collect();
        for (k, unit) in units.iter().enumerate() {
            directory[at + k * 2..at + k * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        let name_len = if units.is_empty() { 0 } else { (units.len() as u16 + 1) * 2 };
        directory[at + 64..at + 66].copy_from_slice(&name_len.to_le_bytes());
        directory[at + 66] = kind;
        directory[at + 67] = 1;
        for (offset, value) in [(68, left), (72, right), (76, child), (116, start), (120, size)] {
            directory[at + offset..at + offset + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    file.extend(directory);
    let data_sectors = chains.iter().map(|&(_, count)| count).sum::<u32>();
    file.resize(file.len() + data_sectors as usize * 512, 0);
    file
}

#[cfg(feature = "crypto")]
#[test]
fn a_directory_entry_without_a_name_is_a_refusal_before_the_decryption_can_abort_on_it() {
    const NONE: u32 = 0xFFFF_FFFF;
    let chains = [(2, 8), (10, 8)];
    let named = compound(
        &[("Root Entry", 5, NONE, NONE, 1, 0xFFFF_FFFE, 0), ("EncryptionInfo", 2, NONE, 2, NONE, 2, 4096), ("EncryptedPackage", 2, NONE, NONE, NONE, 10, 4096)],
        &chains,
    );
    // a file that is what it says, with a password that is nobody's: the plain "protected" refusal
    assert_eq!(refusal(&named), Refusal::Encrypted, "{:?}", refusal(&named));
    // the same with a third entry that has no name, reachable from the second: the decryption would take two from a length of nothing
    let nameless = compound(
        &[("Root Entry", 5, NONE, NONE, 1, 0xFFFF_FFFE, 0), ("EncryptionInfo", 2, NONE, 2, NONE, 2, 4096), ("EncryptedPackage", 2, NONE, 3, NONE, 10, 4096), ("", 2, NONE, NONE, NONE, 0, 0)],
        &chains,
    );
    assert_eq!(refusal(&nameless), Refusal::Unreadable("the list of its parts is damaged".to_string()));
}

#[cfg(feature = "crypto")]
#[test]
fn a_description_of_the_protection_larger_than_any_real_one_is_refused_before_its_xml_is_read() {
    const NONE: u32 = 0xFFFF_FFFF;
    // 33,000 bytes in 65 sectors, where a real description has one or two kilobytes (its reader's time and memory grow with the size of a tag)
    let chains = [(2, 65), (70, 8)];
    let big = compound(
        &[("Root Entry", 5, NONE, NONE, 1, 0xFFFF_FFFE, 0), ("EncryptionInfo", 2, NONE, 2, NONE, 2, 33_000), ("EncryptedPackage", 2, NONE, NONE, NONE, 70, 4096)],
        &chains,
    );
    assert_eq!(refusal(&big), Refusal::Unreadable("the description of its protection is too large".to_string()));
}

#[cfg(all(feature = "crypto", feature = "legacy"))]
#[test]
fn a_protected_document_with_a_key_longer_than_any_is_a_refusal_and_not_the_end_of_the_program() {
    // Word 97 with RC4 CryptoAPI: the document says it is protected, with 104 bytes about it in the stream 1Table
    let protected = |bits: u32| {
        let mut document = vec![0u8; 4096];
        document[..2].copy_from_slice(&0xA5ECu16.to_le_bytes());
        document[2..4].copy_from_slice(&0x00C1u16.to_le_bytes());
        // protected, and the table is 1Table
        document[10..12].copy_from_slice(&0x0300u16.to_le_bytes());
        document[14..18].copy_from_slice(&104u32.to_le_bytes());
        let mut table = vec![0u8; 4096];
        table[..4].copy_from_slice(&[2, 0, 2, 0]);
        table[8..12].copy_from_slice(&32u32.to_le_bytes());
        table[12 + 16..12 + 20].copy_from_slice(&bits.to_le_bytes());
        crate::cfb_map::cfb_map_test::compound(9, &[("1Table", &table), ("WordDocument", &document)])
    };
    // the key is a piece of a hash of 160 bits
    assert_eq!(refusal(&protected(128)), Refusal::Encrypted);
    assert_eq!(refusal(&protected(168)), Refusal::Unreadable(crate::foreign::STOPPED.to_string()));
}

/// An OpenDocument spreadsheet of one table with one cell; `closed` says whether the table's end tag is there.
#[cfg(feature = "calamine")]
fn ods_of(closed: bool) -> Vec<u8> {
    let ns = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" xmlns:number=\"urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0\"";
    let manifest = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.3\"><manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"application/vnd.oasis.opendocument.spreadsheet\"/><manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/></manifest:manifest>";
    let end = if closed { "</table:table>" } else { "" };
    let content = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><office:document-content {ns} office:version=\"1.3\"><office:body><office:spreadsheet><table:table table:name=\"T\"><table:table-column/><table:table-row><table:table-cell office:value-type=\"string\" office:string-value=\"x\"><text:p>x</text:p></table:table-cell></table:table-row>{end}</office:spreadsheet></office:body></office:document-content>");
    zip_of(&[("mimetype", b"application/vnd.oasis.opendocument.spreadsheet"), ("META-INF/manifest.xml", manifest.as_bytes()), ("content.xml", content.as_bytes())])
}

/// What `open` says, or `None` when it has not said anything after `secs` seconds (a reader that loops is a failure of the test, and the
/// test does not wait for it).
#[cfg(feature = "calamine")]
fn open_in_time(bytes: Vec<u8>, secs: u64) -> Option<Result<Opened, Refusal>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(open(&bytes, &STANDARD, None));
    });
    rx.recv_timeout(std::time::Duration::from_secs(secs)).ok()
}

#[test]
#[cfg(feature = "calamine")]
fn an_open_document_spreadsheet_whose_table_is_never_closed_is_refused_and_does_not_loop() {
    let closed = open_in_time(ods_of(true), 20).expect("a closed table is read in time").expect("a closed table opens");
    assert_eq!((closed.family, closed.origin), (Family::Excel, Origin::Legacy));
    // the reader of the spreadsheet waits for an end tag that is not there and never stops
    let refused = open_in_time(ods_of(false), 10).expect("the reader looped on a table that is never closed").expect_err("a damaged file");
    assert!(matches!(&refused, Refusal::Unreadable(why) if why.contains("content.xml") && why.contains("table:table")), "{refused:?}");
}
