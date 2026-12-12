use std::path::Path;

use azdrive_cli::{link::DriveLink, upload::Handle};
use azul_storage::{testing::TempDir, Credentials};

use super::*;

struct FolderHandle(LocalDrive);

impl Handle for FolderHandle {
    fn drive(&self) -> &dyn Drive {
        &self.0
    }
}

/// An opener that opens a folder, and remembers nothing.
struct FolderOpener(std::path::PathBuf);

impl Opener for FolderOpener {
    fn open(&self, _link: &DriveLink, _credentials: Credentials, _resume: &Path) -> Result<Box<dyn Handle>, String> {
        Ok(Box::new(FolderHandle(LocalDrive::without_manifest(&self.0))))
    }
}

fn write_link(store: &Store, text: &str) {
    azdrive_cli::tools::perm::write_file(&store.drive_file(), text.as_bytes(), 0o600, true).unwrap();
}

const LINK: &str = r#"{"version":1,"endpoint":"https://s3.example.org","bucket":"b","credentials":{"access_key_id":"AK","secret_access_key":"SK"}}"#;

#[test]
fn a_folder_place_opens_a_folder_and_a_missing_folder_is_a_config_failure() {
    let dir = TempDir::new("azproxy-drive");
    let store = Store::new(dir.path().join("state"));
    let place = Place { source: Source::Folder(dir.path().to_path_buf()), object: "a.sdt".to_string(), publisher: None };
    let opener = FolderOpener(dir.path().to_path_buf());
    std::fs::write(dir.path().join("a.sdt"), b"x").unwrap();
    let opened = open(&place, &store, 0, &opener).unwrap();
    assert_eq!(opened.drive().head("a.sdt").unwrap().size, 1);
    let missing = Place { source: Source::Folder(dir.path().join("nope")), ..place };
    assert_eq!(open(&missing, &store, 0, &opener).err().unwrap().code, "place-folder");
}

#[test]
fn a_link_place_reads_drive_json_from_the_store_not_the_path_in_the_place() {
    let dir = TempDir::new("azproxy-drive");
    let store = Store::new(dir.path().join("state"));
    store.ensure().unwrap();
    let place = Place { source: Source::Link("/home/owner/drive.json".into()), object: "a.sdt".to_string(), publisher: None };
    let opener = FolderOpener(dir.path().to_path_buf());
    let nothing = open(&place, &store, 0, &opener).err().unwrap();
    assert_eq!(nothing.exit, 2, "{}", nothing.message);
    write_link(&store, LINK);
    assert!(open(&place, &store, 0, &opener).is_ok());
    write_link(&store, &LINK.replace("https://s3.example.org", "http://example.org"));
    assert_eq!(open(&place, &store, 0, &opener).err().unwrap().code, "link-bad:endpoint");
    write_link(&store, &LINK.replace("\"secret_access_key\":\"SK\"", "\"secret_access_key\":\"SK\",\"expire\":5"));
    assert_eq!(open(&place, &store, 100, &opener).err().unwrap().code, "credentials-expired");
}

#[cfg(unix)]
#[test]
fn a_link_that_holds_credentials_must_be_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("azproxy-drive");
    let store = Store::new(dir.path().join("state"));
    store.ensure().unwrap();
    write_link(&store, LINK);
    std::fs::set_permissions(store.drive_file(), std::fs::Permissions::from_mode(0o644)).unwrap();
    let place = Place { source: Source::Link("/x".into()), object: "a.sdt".to_string(), publisher: None };
    let error = open(&place, &store, 0, &FolderOpener(dir.path().to_path_buf())).err().unwrap();
    assert_eq!(error.code, "file-too-open");
}
