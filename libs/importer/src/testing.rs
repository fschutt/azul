//! Export files for the tests, built after the documented formats, and drives in a folder of their own.

use std::{
    fs::File,
    io::Write as _,
    path::{Path, PathBuf},
    sync::Arc,
};

use azul_appkit::job::Token;
use azul_storage::{scratch::Scratch, testing::TempDir, Drive, LocalDrive};
use chrono::{NaiveDate, NaiveDateTime};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use crate::{
    archive::Bundle,
    model::{Found, Kind},
    plan::{plan, Places, Plan},
    sources::{read, Words},
};

/// Now, for the tests: a Saturday.
pub fn now() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 19).and_then(|d| d.and_hms_opt(12, 0, 0)).unwrap()
}

/// A folder with a zip, a data drive, a Documents and a Pictures folder.
pub struct Bed {
    pub dir: TempDir,
    pub places: Places,
}

impl Bed {
    pub fn new(name: &str) -> Bed {
        let dir = TempDir::new(&format!("importer-{name}"));
        let drive = |what: &str| -> Arc<dyn Drive> {
            let path = dir.path().join(what);
            std::fs::create_dir_all(&path).unwrap();
            Arc::new(LocalDrive::new(path))
        };
        let places = Places { data: drive("data"), documents: Some(drive("documents")), pictures: Some(drive("pictures")), shown: crate::plan::Shown::default() };
        Bed { dir, places }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Writes a zip of `(name, bytes)`.
    pub fn zip(&self, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, zip_bytes(files)).unwrap();
        path
    }

    pub fn open(&self, picked: &[PathBuf]) -> Bundle {
        Bundle::open_in(picked, &Scratch::under(&self.path("scratch"), "import"), &Token::free()).unwrap()
    }

    pub fn read(&self, picked: &[PathBuf], kinds: &[Kind]) -> (Bundle, Found) {
        let mut bundle = self.open(picked);
        let found = read(&mut bundle, kinds, &Words::default(), now(), &Token::free()).unwrap();
        (bundle, found)
    }

    pub fn plan(&self, picked: &[PathBuf], kinds: &[Kind]) -> (Bundle, Plan) {
        let (mut bundle, found) = self.read(picked, kinds);
        let plan = plan(found, &mut bundle, kinds, &self.places, &Token::free()).unwrap();
        (bundle, plan)
    }

    /// Every file under `what` ("data", "documents", "pictures"), without the drive's own bookkeeping and the journals.
    pub fn files(&self, what: &str) -> Vec<String> {
        let root = self.path(what);
        let mut out = Vec::new();
        walk(&root, &root, &mut out);
        out.retain(|f| !f.starts_with(".azlin/") && !f.starts_with("imports/"));
        out.sort();
        out
    }

    /// The same with the bytes: to compare a folder before and after.
    pub fn snapshot(&self) -> Vec<(String, Vec<u8>)> {
        ["data", "documents", "pictures"]
            .iter()
            .flat_map(|what| self.files(what).into_iter().map(move |f| (*what, f)))
            .map(|(what, f)| (format!("{what}/{f}"), std::fs::read(self.path(what).join(&f)).unwrap()))
            .collect()
    }

    pub fn text(&self, what: &str, key: &str) -> String {
        std::fs::read_to_string(self.path(what).join(key)).unwrap()
    }
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    for item in std::fs::read_dir(dir).unwrap().flatten() {
        let path = item.path();
        if path.is_dir() {
            walk(root, &path, out);
        } else {
            out.push(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
        }
    }
}

pub fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Replaces `from` by `to` (of one length) everywhere in the file: a name the writer would not write, a size that is a lie.
pub fn patch(path: &Path, from: &[u8], to: &[u8]) -> usize {
    assert_eq!(from.len(), to.len());
    let mut bytes = std::fs::read(path).unwrap();
    let mut count = 0;
    let mut at = 0;
    while at + from.len() <= bytes.len() {
        if &bytes[at..at + from.len()] == from {
            bytes[at..at + from.len()].copy_from_slice(to);
            count += 1;
            at += from.len();
        } else {
            at += 1;
        }
    }
    File::create(path).unwrap().write_all(&bytes).unwrap();
    count
}

/// A Google Takeout of one account in German: folder names are translated, contents are not.
pub fn takeout() -> Vec<(&'static str, Vec<u8>)> {
    let note = br#"{"color":"DEFAULT","isTrashed":false,"isPinned":true,"isArchived":false,"textContent":"Milk\nEggs *fresh*",
        "title":"Shopping","userEditedTimestampUsec":1766000000000000,"createdTimestampUsec":1765000000000000,
        "labels":[{"name":"home stuff"}],"annotations":[{"description":"","source":"WEBLINK","title":"Shop","url":"https://shop.example/a"}],
        "attachments":[{"filePath":"pic1.jpeg","mimetype":"image/jpeg"}]}"#;
    let list = br#"{"color":"DEFAULT","isTrashed":false,"isPinned":false,"isArchived":true,"title":"Packing",
        "userEditedTimestampUsec":1766000001000000,"createdTimestampUsec":1765000001000000,
        "listContent":[{"text":"Socks","isChecked":true},{"text":"Book","isChecked":false}]}"#;
    let trashed = br#"{"color":"DEFAULT","isTrashed":true,"isPinned":false,"isArchived":false,"textContent":"old","title":"Old",
        "userEditedTimestampUsec":1,"createdTimestampUsec":2}"#;
    let tasks = br#"{"kind":"tasks#taskLists","items":[{"kind":"tasks#tasks","id":"L1","title":"Home","items":[
        {"id":"t1","title":"Rent","status":"needsAction","due":"2026-12-24T00:00:00.000Z","notes":"by transfer","created":"2026-12-01T10:00:00.000Z","updated":"2026-12-02T10:00:00.000Z"},
        {"id":"t2","title":"Check the amount","status":"completed","parent":"t1","completed":"2026-12-02T09:00:00.000Z"},
        {"id":"t3","title":"Ask Anna","status":"needsAction","parent":"t1","notes":"her new number"},
        {"id":"t4","title":"Gone","status":"needsAction","deleted":true},
        {"id":"t5","title":"Done","status":"completed","completed":"2026-12-03T09:00:00.000Z"}]}]}"#;
    let info = br#"{"title":"IMG_1.jpg","description":"At the lake","photoTakenTime":{"timestamp":"1700000000","formatted":"x"},
        "geoData":{"latitude":0.0,"longitude":0.0,"altitude":0.0}}"#;
    let plain = br#"{"title":"IMG_2.jpg","description":"","photoTakenTime":{"timestamp":"1700000100"},"geoData":{"latitude":0.0,"longitude":0.0}}"#;
    let album = br#"{"title":"Sommer 2023: am See","description":"","access":"protected","date":{"timestamp":"0"}}"#;
    let card = b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Anna Berg\r\nN:Berg;Anna;;;\r\nEMAIL;TYPE=INTERNET;TYPE=HOME:anna@example.org\r\nTEL;TYPE=CELL:+49 151 0000004\r\nEND:VCARD\r\n";
    let two = b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Anna Berg\r\nN:Berg;Anna;;;\r\nEMAIL;TYPE=INTERNET;TYPE=HOME:anna@example.org\r\nTEL;TYPE=CELL:+49 151 0000004\r\nEND:VCARD\r\nBEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ben Kr\xc3\xbcger\r\nN:Kr\xc3\xbcger;Ben;;;\r\nEND:VCARD\r\n";
    let calendar = b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Familie\r\nBEGIN:VEVENT\r\nUID:e1@google.com\r\nDTSTART:20261224T170000Z\r\nDTEND:20261224T180000Z\r\nSUMMARY:Bescherung\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:e2@google.com\r\nDTSTART;VALUE=DATE:20261231\r\nDTEND;VALUE=DATE:20270101\r\nSUMMARY:Silvester\r\nRRULE:FREQ=YEARLY\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    vec![
        ("Takeout/Archiv_\u{dc}bersicht.html", b"<html></html>".to_vec()),
        ("Takeout/Google Notizen/Shopping.json", note.to_vec()),
        ("Takeout/Google Notizen/Shopping.html", b"<html>Shopping</html>".to_vec()),
        ("Takeout/Google Notizen/pic1.jpg", b"JPEG-one".to_vec()),
        ("Takeout/Google Notizen/Packing.json", list.to_vec()),
        ("Takeout/Google Notizen/Old.json", trashed.to_vec()),
        ("Takeout/Google Notizen/Labels.txt", b"home stuff".to_vec()),
        ("Takeout/Aufgaben/Tasks.json", tasks.to_vec()),
        ("Takeout/Kontakte/Alle Kontakte/Alle Kontakte.vcf", two.to_vec()),
        ("Takeout/Kontakte/Freunde/Freunde.vcf", card.to_vec()),
        ("Takeout/Kalender/Familie.ics", calendar.to_vec()),
        ("Takeout/Google Fotos/Fotos von 2023/IMG_1.jpg", b"picture one".to_vec()),
        ("Takeout/Google Fotos/Fotos von 2023/IMG_1.jpg.supplemental-metadata.json", info.to_vec()),
        ("Takeout/Google Fotos/Fotos von 2023/IMG_2.jpg", b"picture two".to_vec()),
        ("Takeout/Google Fotos/Fotos von 2023/IMG_2.jpg.supplemental-metadata.json", plain.to_vec()),
        ("Takeout/Google Fotos/Sommer 2023_ am See/IMG_1.jpg", b"picture one".to_vec()),
        ("Takeout/Google Fotos/Sommer 2023_ am See/IMG_1.jpg.supplemental-metadata.json", info.to_vec()),
        ("Takeout/Google Fotos/Sommer 2023_ am See/metadata.json", album.to_vec()),
        ("Takeout/Drive/Work/plan.txt", b"plan".to_vec()),
        ("Takeout/Mail/All mail.mbox", b"From x\n".to_vec()),
    ]
}

pub fn borrowed<'a>(files: &'a [(&'a str, Vec<u8>)]) -> Vec<(&'a str, &'a [u8])> {
    files.iter().map(|(n, b)| (*n, b.as_slice())).collect()
}
