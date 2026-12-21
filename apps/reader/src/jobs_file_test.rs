//! The file of a book, read back for the copy the user saves.

use azul_storage::{testing::TempDir, LocalDrive};

use super::*;

#[test]
fn a_books_file_is_read_back_exactly_as_it_was_imported() {
    let dir = TempDir::new("read-file");
    let drive = LocalDrive::new(&dir.0);
    let bytes = b"CHAPTER I\n\nHello, reader.".to_vec();
    let (entry, _) = import(&drive, "t1", "hello.txt", &bytes, 7).expect("imported");
    assert_eq!(read_file(&drive, "t1", entry.info.format), Ok(bytes));
}

#[test]
fn a_book_that_is_gone_says_so_instead_of_giving_an_empty_file() {
    let dir = TempDir::new("read-file-gone");
    let drive = LocalDrive::new(&dir.0);
    let answer = read_file(&drive, "nothing", Format::Epub);
    assert!(answer.is_err(), "{answer:?}");
}

#[test]
fn every_format_tells_the_save_dialog_its_mime_type() {
    assert_eq!(Format::Epub.mime(), "application/epub+zip");
    assert_eq!(Format::Text.mime(), "text/plain");
    assert_eq!(Format::Html.mime(), "text/html");
}

#[test]
fn a_file_that_is_in_the_library_is_found_again_with_the_place_in_it() {
    let dir = TempDir::new("same-book");
    let drive = LocalDrive::new(&dir.0);
    let bytes = b"CHAPTER I\n\nHello, reader.".to_vec();
    let (entry, _) = import(&drive, "t1", "hello.txt", &bytes, 7).expect("imported");
    let mut state = entry.state.clone();
    state.progress = 0.5;
    drive.put(&library::state_key("t1"), state_json(&state).as_bytes()).expect("the place");
    let (known, _) = same_book(&drive, &bytes).expect("the same file");
    assert_eq!(known.info.id, "t1");
    assert!((known.state.progress - 0.5).abs() < f32::EPSILON);
    // as long, and another text
    assert!(same_book(&drive, b"CHAPTER I\n\nHullo, reader.").is_none());
    assert!(same_book(&drive, b"").is_none());
}

#[test]
fn a_copy_protected_book_says_so_and_a_book_with_scrambled_fonts_opens() {
    let encrypted = |algorithm: &str, file: &str| {
        let xml = format!(
            "<encryption><EncryptedData><EncryptionMethod Algorithm=\"{algorithm}\"/><CipherData><CipherReference URI=\"{file}\"/></CipherData>\
             </EncryptedData></encryption>"
        );
        epub::parse_book(&Container::from_files([(String::from("META-INF/encryption.xml"), xml.into_bytes())])).err()
    };
    assert_eq!(encrypted("http://www.w3.org/2001/04/xmlenc#aes128-cbc", "OEBPS/ch1.xhtml"), Some(epub::EpubError::Protected));
    // the fonts are no reason: this one only lacks its package
    assert_eq!(encrypted("http://www.idpf.org/2008/embedding", "OEBPS/font.otf"), Some(epub::EpubError::NoPackage));
}
