use azul_appkit::job::Board;

use super::*;
use crate::testing::{patch, zip_bytes, Bed};

fn paths(bundle: &Bundle) -> Vec<&str> {
    bundle.entries().iter().map(|e| e.path.as_str()).collect()
}

#[test]
fn a_zip_is_a_list_of_entries_and_reads() {
    let bed = Bed::new("zip");
    let zip = bed.zip("a.zip", &[("a/b.txt", b"hello"), ("c.txt", b"")]);
    let mut bundle = bed.open(&[zip]);
    assert_eq!(paths(&bundle), vec!["a/b.txt", "c.txt"]);
    assert_eq!(bundle.read(0, 100).unwrap(), b"hello");
    assert_eq!(bundle.read(1, 100).unwrap(), b"");
    assert_eq!(bundle.read(0, 4), Err(Why::TooLarge { limit_mib: 0 }));
    assert!(bundle.left.is_empty());
}

#[test]
fn a_name_that_leaves_the_archive_is_named_and_not_read() {
    let bed = Bed::new("traversal");
    let zip = bed.zip("evil.zip", &[("XX/XX/etc/cron", b"x"), ("Yabs", b"y"), ("ok.txt", b"z")]);
    assert_eq!(patch(&zip, b"XX/XX/etc/cron", b"../../etc/cron"), 2, "the local and the central name");
    assert_eq!(patch(&zip, b"Yabs", b"/abs"), 2);
    let bundle = bed.open(&[zip]);
    assert_eq!(paths(&bundle), vec!["ok.txt"]);
    let left: Vec<(&str, &Why)> = bundle.left.iter().map(|l| (l.what.as_str(), &l.why)).collect();
    assert_eq!(left, vec![("../../etc/cron", &Why::UnsafeName), ("/abs", &Why::UnsafeName)]);
}

#[test]
fn a_link_in_an_archive_or_a_folder_is_not_followed() {
    let bed = Bed::new("links");
    let path = bed.path("l.zip");
    {
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.add_symlink("secret", "/etc/passwd", zip::write::SimpleFileOptions::default()).unwrap();
        zip.finish().unwrap();
    }
    let bundle = bed.open(&[path]);
    assert!(bundle.entries().is_empty());
    assert_eq!(bundle.left, vec![Left::one("secret", Why::Link)]);
    #[cfg(unix)]
    {
        let dir = bed.path("folder");
        fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink("/etc", dir.join("etc")).unwrap();
        fs::write(dir.join("a.txt"), "a").unwrap();
        let bundle = bed.open(&[dir]);
        assert_eq!(paths(&bundle), vec!["a.txt"]);
        assert_eq!(bundle.left, vec![Left::one("etc", Why::Link)]);
    }
}

#[test]
fn an_archive_that_unpacks_to_far_more_than_it_weighs_is_refused() {
    let bed = Bed::new("bomb");
    let zip = bed.zip("bomb.zip", &[("a.txt", &vec![0u8; 5_000_000])]);
    let weight = fs::metadata(&zip).unwrap().len();
    assert!(weight < 10_000, "{weight}");
    // it reads as long as what it says stays small
    assert_eq!(bed.open(std::slice::from_ref(&zip)).entries().len(), 1);
    // the size it claims becomes 3 GiB
    assert_eq!(patch(&zip, &5_000_000u32.to_le_bytes(), &0xC000_0000u32.to_le_bytes()), 2);
    let bundle = bed.open(&[zip]);
    assert!(bundle.entries().is_empty());
    assert_eq!(bundle.left, vec![Left::one("bomb.zip", Why::Suspicious)]);
}

#[test]
fn an_entry_that_holds_more_than_it_says_fails_while_it_is_read() {
    let bed = Bed::new("liar");
    let zip = bed.zip("liar.zip", &[("a.txt", &vec![7u8; 3_000_000])]);
    assert_eq!(patch(&zip, &3_000_000u32.to_le_bytes(), &1_000u32.to_le_bytes()), 2);
    let mut bundle = bed.open(&[zip]);
    assert_eq!(bundle.entries()[0].size, 1_000);
    assert!(matches!(bundle.read(0, 1 << 20), Err(Why::Unreadable(_))));
    let copied = bundle.with_reader(0, |r| io::copy(r, &mut io::sink())).unwrap();
    assert!(copied.is_err(), "{copied:?}");
}

/// Between the preview and the import the person saves the file anew: neither a cut nor a half of it is taken for the file.
#[test]
fn a_file_that_grew_or_shrank_since_it_was_listed_fails_while_it_is_read() {
    for now in ["short", "the text, and more of it"] {
        let bed = Bed::new("changed");
        let dir = bed.path("folder");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), "the text").unwrap();
        let mut bundle = bed.open(std::slice::from_ref(&dir));
        assert_eq!(bundle.read(0, 1 << 20).unwrap(), b"the text");
        fs::write(dir.join("a.txt"), now).unwrap();
        assert!(matches!(bundle.read(0, 1 << 20), Err(Why::Unreadable(_))), "{now}");
    }
}

#[test]
fn a_locked_entry_is_named() {
    let bed = Bed::new("locked");
    let zip = bed.zip("l.zip", &[("a.txt", b"one"), ("b.txt", b"two")]);
    // bit 0 of the flags says it: at 6 in the entry's own header, at 8 in the archive's list
    let mut bytes = fs::read(&zip).unwrap();
    for (sign, at) in [(b"PK\x03\x04", 6), (b"PK\x01\x02", 8)] {
        let first = bytes.windows(4).position(|w| w == sign).unwrap();
        bytes[first + at] |= 1;
    }
    fs::write(&zip, bytes).unwrap();
    let bundle = bed.open(&[zip]);
    assert_eq!(paths(&bundle), vec!["b.txt"]);
    assert_eq!(bundle.left, vec![Left::one("a.txt", Why::Encrypted)]);
}

#[test]
fn a_wrong_checksum_and_a_cut_archive_are_named() {
    let bed = Bed::new("broken");
    let zip = bed.zip("c.zip", &[("a.txt", b"some text that is long enough to be packed, some text")]);
    let crc = crc32fast::hash(b"some text that is long enough to be packed, some text");
    assert_eq!(patch(&zip, &crc.to_le_bytes(), &(crc ^ 1).to_le_bytes()), 2);
    let mut bundle = bed.open(&[zip]);
    assert!(matches!(bundle.read(0, 1 << 20), Err(Why::Unreadable(_))));

    let whole = zip_bytes(&[("a.txt", b"aaaa"), ("b.txt", b"bbbb")]);
    let cut = bed.path("cut.zip");
    fs::write(&cut, &whole[..whole.len() / 2]).unwrap();
    let none = bed.path("none.zip");
    fs::write(&none, b"this is no zip").unwrap();
    let bundle = bed.open(&[cut, none]);
    assert!(bundle.entries().is_empty());
    assert_eq!(bundle.left.len(), 2);
    assert!(bundle.left.iter().all(|l| matches!(l.why, Why::Unreadable(_))), "{:?}", bundle.left);
}

#[test]
fn entries_that_share_their_bytes_are_refused() {
    let bed = Bed::new("overlap");
    // two entries of the central directory point to one local file: what a small file needs to unpack without end
    let path = bed.path("o.zip");
    {
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("a.txt", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"aaaaaaaaaaaaaaaa").unwrap();
        zip.shallow_copy_file("a.txt", "b.txt").unwrap();
        zip.finish().unwrap();
    }
    let bundle = bed.open(&[path]);
    assert!(bundle.entries().is_empty());
    assert_eq!(bundle.left, vec![Left::one("o.zip", Why::Suspicious)]);
}

#[test]
fn the_parts_beside_a_takeout_are_read_with_it_and_a_missing_one_is_named() {
    let bed = Bed::new("parts");
    let one = bed.zip("dl/takeout-20261219T031600Z-1-001.zip", &[("Takeout/a.txt", b"a")]);
    bed.zip("dl/takeout-20261219T031600Z-1-003.zip", &[("Takeout/c.txt", b"c")]);
    bed.zip("dl/takeout-20250101T000000Z-1-001.zip", &[("Takeout/old.txt", b"o")]);
    let bundle = bed.open(&[one]);
    assert_eq!(paths(&bundle), vec!["Takeout/a.txt", "Takeout/c.txt"]);
    assert_eq!(bundle.left, vec![Left::one("takeout-20261219T031600Z-1-002.zip", Why::PartMissing)]);
}

#[test]
fn an_archive_of_archives_is_opened_one_level_and_no_other_inner_zip() {
    let bed = Bed::new("nested");
    let part = zip_bytes(&[("Page 0123456789abcdef0123456789abcdef.md", b"# Page"), ("inner.zip", &zip_bytes(&[("deep.txt", b"d")]))]);
    let zip = bed.zip("Export.zip", &[("ExportBlock-1-Part-1.zip", &part)]);
    let mut bundle = bed.open(&[zip]);
    assert_eq!(paths(&bundle), vec!["Page 0123456789abcdef0123456789abcdef.md", "inner.zip"]);
    assert_eq!(bundle.read(0, 100).unwrap(), b"# Page");
    // a zip among other files is a file of the person
    let zip = bed.zip("drive.zip", &[("Takeout/Drive/backup.zip", &part), ("Takeout/Drive/a.txt", b"a")]);
    assert_eq!(paths(&bed.open(&[zip])), vec!["Takeout/Drive/backup.zip", "Takeout/Drive/a.txt"]);
}

#[test]
fn other_archives_and_a_file_that_is_gone_are_named() {
    let bed = Bed::new("others");
    let tgz = bed.path("takeout.tgz");
    fs::write(&tgz, b"x").unwrap();
    let bundle = bed.open(&[tgz, bed.path("gone.zip")]);
    assert_eq!(bundle.left[0], Left::one("takeout.tgz", Why::OtherFormat { wanted: ".zip" }));
    assert!(matches!(bundle.left[1].why, Why::Unreadable(_)));
}

#[test]
fn a_stop_ends_the_reading() {
    let bed = Bed::new("stop");
    let zip = bed.zip("a.zip", &[("a.txt", b"a")]);
    let board = Board::default();
    let (id, token) = board.start("kit-job-opening", "a.zip", None);
    assert!(board.cancel(id));
    assert_eq!(Bundle::open_in(&[zip], &Scratch::under(&bed.path("s"), "import"), &token).err(), Some(Stop::Cancelled));
}

#[test]
fn text_of_other_encodings_loses_no_letter() {
    assert_eq!(decode(b"caf\xc3\xa9\r\nx".to_vec()).as_deref(), Some("café\nx"));
    assert_eq!(decode(b"caf\xe9 \x80".to_vec()).as_deref(), Some("café €"));
    assert_eq!(decode(vec![0xFF, 0xFE, b'a', 0, 0xE4, 0]).as_deref(), Some("aä"));
    assert_eq!(decode(vec![1, 0, 2]), None);
}
