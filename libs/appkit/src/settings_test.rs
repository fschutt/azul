//! The settings of a person are not written over by the defaults when their file could not be read.

use std::path::PathBuf;

use azul_storage::{testing::TempDir, ByteRange, Drive, ListPage, ListRequest, LocalDrive, ObjectInfo};

use super::*;

const KEY: &str = "sheets/settings.json";

struct Folder {
    root: TempDir,
    drive: LocalDrive,
}

impl Folder {
    fn new(name: &str) -> Self {
        let root = TempDir::new(name);
        std::fs::create_dir_all(root.path().join("sheets")).unwrap();
        Self { drive: LocalDrive::new(root.path()), root }
    }

    /// The files of the app's folder with what is in them.
    fn files(&self) -> BTreeMap<String, Vec<u8>> {
        std::fs::read_dir(self.root.path().join("sheets"))
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| entry.path().is_file())
            .map(|entry| (entry.file_name().to_string_lossy().into_owned(), std::fs::read(entry.path()).unwrap()))
            .collect()
    }

    /// The person changes a setting: what the kit writes, when it may.
    fn change(&self, mut settings: AppSettings, found: &Found) -> Gate {
        settings.set("grouping", "true");
        let outbox = Outbox::to(found);
        outbox.put(settings.to_json().into_bytes());
        if *outbox.gate() == Gate::Open {
            outbox.send(|bytes| self.drive.put(KEY, &bytes)).unwrap().unwrap();
        }
        outbox.gate().clone()
    }
}

#[test]
fn a_damaged_file_is_kept_beside_before_a_change_is_written() {
    // cut off by a crash, a value of another type, no text at all
    for damaged in [&br#"{"theme": "flora", "values": {"signature": "Anna Ber"#[..], br#"{"values": {"signature": "Anna", "size": 3}}"#, b"\xff\xfe\x00"] {
        let folder = Folder::new("damaged");
        std::fs::write(folder.root.path().join(KEY), damaged).unwrap();
        let (settings, found) = load(&folder.drive, KEY);
        assert_eq!(settings, AppSettings::default());
        let Found::KeptBeside { name, .. } = &found else { panic!("{found:?}") };
        assert_eq!(folder.files(), BTreeMap::from([(name.clone(), damaged.to_vec())]), "it was moved, whole");
        assert_eq!(folder.change(settings, &found), Gate::Open);
        assert_eq!(folder.files().get(name).map(Vec::as_slice), Some(damaged), "and stays there after a change");
        assert_eq!(load(&folder.drive, KEY).1, Found::Whole, "the next start reads the new file");
    }
}

/// A disk that does not give a file for now: another program holds it, or the network is gone.
struct Busy(LocalDrive);

impl Drive for Busy {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.0.list(request)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        Err(DriveError::Io(format!("{key}: in use")))
    }
    fn get_range(&self, key: &str, _range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.get(key)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        self.0.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.0.delete(key)
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.0.head(key)
    }
    fn local_path(&self, key: &str) -> Option<PathBuf> {
        self.0.local_path(key)
    }
}

/// The file is in order, and only the disk did not give it: the next start reads it again.
#[test]
fn a_file_that_the_disk_did_not_give_is_not_written() {
    let folder = Folder::new("not-read");
    let mine = br#"{"values": {"signature": "Anna"}}"#;
    std::fs::write(folder.root.path().join(KEY), mine).unwrap();
    let (settings, found) = load(&Busy(LocalDrive::new(folder.root.path())), KEY);
    assert!(matches!(found, Found::NotRead { .. }), "{found:?}");
    assert!(matches!(folder.change(settings, &found), Gate::Closed(_)));
    assert_eq!(folder.files(), BTreeMap::from([(String::from("settings.json"), mine.to_vec())]));
    assert_eq!(load(&folder.drive, KEY).0.get("signature"), Some("Anna"));
}

#[test]
fn a_file_that_was_read_is_written() {
    let folder = Folder::new("read");
    let (settings, found) = load(&folder.drive, KEY);
    assert_eq!(found, Found::New);
    assert_eq!(folder.change(settings, &found), Gate::Open);
    std::fs::write(folder.root.path().join(KEY), br#"{"theme": "neon", "values": {"signature": "Anna"}}"#).unwrap();
    let (settings, found) = load(&folder.drive, KEY);
    assert!(matches!(found, Found::Partly { .. }), "{found:?}");
    assert_eq!(folder.change(settings, &found), Gate::Open);
    assert_eq!(load(&folder.drive, KEY).0.get("signature"), Some("Anna"));
    assert_eq!(folder.files().len(), 1, "nothing is put beside");
}

/// A newer version wrote the file, and the person went back to this one: a change of another setting takes nothing of it away.
#[test]
fn what_a_newer_version_wrote_is_still_there_after_a_save() {
    let folder = Folder::new("newer");
    let newer = br#"{"theme": "neon", "mode": "sepia", "values": {"signature": "Anna"}, "window": {"w": 3, "at": [1, 2]}}"#;
    std::fs::write(folder.root.path().join(KEY), newer).unwrap();
    let on_disk = || -> Value { serde_json::from_slice(&folder.files()["settings.json"]).unwrap() };

    let (settings, found) = load(&folder.drive, KEY);
    assert_eq!((settings.theme, settings.mode), (Theme::default(), ModePref::default()));
    folder.change(settings, &found);
    let mut expected: Value = serde_json::from_slice(newer).unwrap();
    expected["values"]["grouping"] = "true".into();
    assert_eq!(on_disk(), expected);

    // What the person chooses here counts, also when it is the default that stood in. The other word stays.
    let (mut settings, found) = load(&folder.drive, KEY);
    settings.choose(Choice::Theme(Theme::default()));
    folder.change(settings, &found);
    expected["theme"] = Theme::default().name().into();
    assert_eq!(on_disk(), expected);
}

/// The settings page was opened, a theme was tried, and Cancel puts the page's settings back.
#[test]
fn cancel_brings_the_theme_of_a_newer_version_back() {
    let (mut settings, _) = AppSettings::parse(r#"{"theme": "neon"}"#);
    let before = settings.clone();
    settings.choose(Choice::Theme(Theme::Flat));
    assert!(!settings.to_json().contains("neon"));
    settings = before;
    assert!(settings.to_json().contains("neon"));
}
