#![cfg(feature = "encryption")]

use super::{super::usage::USAGE, *};

fn argv(s: &str) -> Vec<String> {
    s.split_whitespace().map(String::from).collect()
}

/// The command line's encrypted drives pack their small files, the journal in the state folder's drive
/// index, and the days of old versions are counted. Nothing of them is deleted yet.
#[test]
fn the_drives_pack_small_files_and_count_the_days_of_old_versions() {
    assert!(Args::parse(&argv("packs --grace-days 0")).is_err());
    assert!(USAGE.contains("leaving [--keep | --go-on | --clean]"));
    let dir = std::env::temp_dir().join(format!("azcloud-packs-{}", std::process::id()));
    let state = StateDir::open(&dir).unwrap();
    let provider = index_provider(
        &state,
        "laptop",
        azul_storage::meta::RestoreSource::none("a test has no token server to ask"),
    );
    assert_eq!(
        provider.reclaim_mode("d_1"),
        azul_storage::meta::ReclaimMode::Shadow
    );
    let packing = provider.packing("d_1").expect("small files are packed");
    let journal = packing.journal.expect("a journal beside the drive index");
    assert!(journal.starts_with(dir.join("drive-index")), "{journal:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// X-DELTA-AZDRIVE-SYNC-3 (AZ-M4). The command line keeps a copy of the drive index in its state
/// folder, and left the restore announcement out: a drive the operator restored from its
/// off-site copy was refused as a rollback for good. The provider asks the source it was given,
/// and the account's source gives what its last sign-in recorded. RED not run: the old
/// `index_provider(state, device)` took no source and asked nothing.
#[test]
fn x_delta_azdrive_sync_3_the_command_lines_provider_asks_the_accounts_restore_announcement() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = std::env::temp_dir().join(format!("azcloud-restore-{}", std::process::id()));
    let state = StateDir::open(&dir).unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&asked);
    let provider = index_provider(
        &state,
        "laptop",
        azul_storage::meta::RestoreSource::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            None
        }),
    );
    let bucket: Arc<dyn azul_storage::Drive> = Arc::new(azul_storage::meta::MemoryBucket::new());
    let key = azul_storage::crypto::DriveKey::generate().unwrap();
    provider.open_index("d_restore", bucket, &key).unwrap();
    assert!(
        asked.load(Ordering::SeqCst) > 0,
        "the index asked where the drive's restore stands"
    );
    let notice = azcloud_kit::sync::RestoreNotice {
        epoch: 2,
        ..azcloud_kit::sync::RestoreNotice::default()
    };
    assert_eq!(
        announced_restore(Some(notice.clone())).notice(),
        Some(notice),
        "the account's last announcement"
    );
    assert!(announced_restore(None).is_set(), "a source that has announced nothing");
    assert_eq!(announced_restore(None).notice(), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `azdrive cloud down` of an encrypted drive's file gives back its bytes: a small one (in a
/// pack) as well as a big one (in segments of its own object).
#[test]
fn down_saves_a_packed_file_and_a_segmented_one_of_an_encrypted_drive() {
    use azul_storage::{
        crypto::DriveKey,
        encrypted::{EncryptedDrive, Expect, MemoryIndex},
        local::LocalDrive,
        packing::PackOptions,
    };
    let dir = std::env::temp_dir().join(format!("azcloud-down-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bucket")).unwrap();
    let drive = EncryptedDrive::new(
        LocalDrive::new(dir.join("bucket")),
        DriveKey::generate().unwrap(),
        Arc::new(MemoryIndex::new()),
    )
    .with_packing(PackOptions::default());
    let small: Vec<u8> = (0..64 * 1024).map(|i| (i % 251) as u8).collect();
    let big: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 241) as u8).collect();
    drive.write("e2e/small.bin", &small, Expect::Any).unwrap();
    drive.write("e2e/big.bin", &big, Expect::Any).unwrap();
    for (key, bytes) in [("e2e/small.bin", &small), ("e2e/big.bin", &big)] {
        let file = dir.join(key.replace('/', "-"));
        let written = save_encrypted(&drive, key, &file, false)
            .unwrap_or_else(|e| panic!("azdrive cloud down {key}: {e:#}"));
        assert_eq!(written, bytes.len() as u64, "{key}");
        assert!(std::fs::read(&file).unwrap() == *bytes, "{key}: other bytes");
    }
    assert!(
        save_encrypted(&drive, "e2e/none.bin", &dir.join("none"), false).is_err(),
        "a file the drive does not have"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `cloud down` wrote over whatever had the name: a file changed on this computer was gone.
#[test]
fn a_download_never_goes_over_a_file_unless_it_is_told_to() {
    let dir = std::env::temp_dir().join(format!("azcloud-down-refused-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mine = dir.join("report.pdf");
    std::fs::write(&mine, b"my changes").unwrap();
    let why = refuse_a_file_that_is_there(&mine, false).unwrap_err().to_string();
    assert!(why.contains("--yes"), "{why}");
    refuse_a_file_that_is_there(&mine, true).unwrap();
    refuse_a_file_that_is_there(&dir.join("new.pdf"), false).unwrap();
    assert!(refuse_a_file_that_is_there(&dir, true).is_err(), "a folder is no file");
    // Made by another program while the download ran, after that look.
    let part = dir.join(".report.pdf.azcloud-part");
    std::fs::write(&part, b"the drive's").unwrap();
    let late = put_in_place(&part, &mine, false).unwrap_err();
    assert_eq!(late.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&mine).unwrap(), b"my changes");
    put_in_place(&part, &dir.join("new.pdf"), false).unwrap();
    assert_eq!(std::fs::read(dir.join("new.pdf")).unwrap(), b"the drive's");
    assert!(!part.exists());
    std::fs::write(&part, b"the drive's").unwrap();
    put_in_place(&part, &mine, true).unwrap();
    assert_eq!(std::fs::read(&mine).unwrap(), b"the drive's");
    let _ = std::fs::remove_dir_all(&dir);
}
