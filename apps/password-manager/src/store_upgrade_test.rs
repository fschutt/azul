//! The first unlock of a vault file that an earlier build wrote makes it new: the slot that opened
//! it and the body. The file is the golden file of `azlin-password-core` (version 1 of the container,
//! the sample vault, the password "master", the device "Laptop").

use azul_pim::testing::TempDir;
use azul_storage::{Drive, LocalDrive};
use zeroize::Zeroizing;

use azpasswordcore::{
    container::{Container, Limits, BINDING, BINDING_V1},
    crypto::SecretKey,
    keychain::DeviceSecret,
};

use crate::store::{backup_key, file_key, run, Done, Work};

const SAMPLE_V1: &[u8] = include_bytes!("../../../libs/password-core/golden/sample_v1.azvault");
const ID: &str = "5d0f8d4e-6b8e-4c1e-9a43-1f4c2b7e9a10";
const DEVICE_KEY: &str = "e865e385cb014cae5a0a347cf588583fcd8d23ff13c4f052c67e6a46a45d6728";
const DEVICE_SLOT: &str = "0518414bcbe575ea";

fn drive_with_the_old_file() -> (TempDir, LocalDrive) {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    drive.put(&file_key(ID), SAMPLE_V1).expect("written");
    (dir, drive)
}

fn header_of(drive: &LocalDrive) -> azpasswordcore::container::Header {
    let bytes = drive.get(&file_key(ID)).expect("the file");
    Container::peek(&bytes, &Limits::standard()).expect("a vault file")
}

fn unlock_with_password(drive: &LocalDrive, password: &str) -> Done {
    run(
        drive,
        Work::Unlock {
            key: file_key(ID),
            password: Zeroizing::new(password.to_string()),
        },
    )
}

fn device_secret() -> Zeroizing<String> {
    let bytes: Vec<u8> = (0..DEVICE_KEY.len() / 2)
        .map(|n| u8::from_str_radix(&DEVICE_KEY[2 * n..2 * n + 2], 16).expect("hex"))
        .collect();
    let key = SecretKey::from_bytes(&bytes).expect("32 bytes");
    DeviceSecret::encode(&azpasswordcore::container::DeviceKey {
        slot_id: DEVICE_SLOT.to_string(),
        key,
    })
}

#[test]
fn the_first_unlock_with_the_password_writes_the_file_anew_and_keeps_the_old_one_as_the_backup() {
    let (_dir, drive) = drive_with_the_old_file();
    let Done::Unlocked(opened) = unlock_with_password(&drive, "master") else {
        panic!("not unlocked");
    };
    assert_eq!(opened.vault.items.len(), 3);
    assert!(opened.renewed, "the window tells the user");
    let bytes = drive.get(&file_key(ID)).expect("the file");
    assert_eq!(&bytes[..5], b"AZX\x05\x02", "the layout of this build");
    let header = header_of(&drive);
    assert_eq!(header.body_binding, BINDING);
    assert_eq!(header.password_slot().map(|s| s.binding.as_str()), Some(BINDING));
    // The device slot of the earlier build is the device's to make new.
    assert!(header.device_slots().all(|s| s.binding == BINDING_V1));
    assert_eq!(drive.get(&backup_key(ID)).expect("the backup"), SAMPLE_V1);
    // The state the window keeps is the new file's: a save works on it.
    assert_eq!(opened.file.header, header);
}

#[test]
fn the_second_unlock_has_nothing_to_make_new_and_leaves_the_file_alone() {
    let (_dir, drive) = drive_with_the_old_file();
    assert!(matches!(unlock_with_password(&drive, "master"), Done::Unlocked(_)));
    let written = drive.get(&file_key(ID)).expect("the file");
    let Done::Unlocked(second) = unlock_with_password(&drive, "master") else {
        panic!("not unlocked");
    };
    assert!(!second.renewed, "nothing was made new this time");
    assert_eq!(drive.get(&file_key(ID)).expect("the file"), written);
}

#[test]
fn a_wrong_password_changes_nothing() {
    let (_dir, drive) = drive_with_the_old_file();
    assert!(matches!(unlock_with_password(&drive, "nope"), Done::Failed(_)));
    assert_eq!(drive.get(&file_key(ID)).expect("the file"), SAMPLE_V1);
}

#[test]
fn the_unlock_with_the_device_key_makes_the_device_slot_and_the_body_new() {
    let (_dir, drive) = drive_with_the_old_file();
    let Done::Unlocked(opened) = run(
        &drive,
        Work::UnlockWithDevice {
            key: file_key(ID),
            secret: device_secret(),
        },
    ) else {
        panic!("not unlocked");
    };
    assert_eq!(opened.vault.items.len(), 3);
    let header = header_of(&drive);
    assert_eq!(header.body_binding, BINDING);
    let slot = header.device_slots().next().expect("the device slot");
    assert_eq!((slot.id.as_str(), slot.binding.as_str()), (DEVICE_SLOT, BINDING));
    // The password slot waits for the password; the password still opens the file.
    assert_eq!(header.password_slot().map(|s| s.binding.as_str()), Some(BINDING_V1));
    assert!(matches!(unlock_with_password(&drive, "master"), Done::Unlocked(_)));
    assert_eq!(header_of(&drive).password_slot().map(|s| s.binding.as_str()), Some(BINDING));
}

#[test]
fn the_note_on_the_create_screen_names_the_cost_a_new_vault_gets() {
    use azpasswordcore::crypto::KdfParams;
    assert_eq!(KdfParams::DEFAULT_ITERATIONS, 3);
    let (mib, lanes) = (KdfParams::DEFAULT_MEMORY_KIB / 1024, KdfParams::DEFAULT_PARALLELISM);
    let note = |text: &str| {
        text.lines()
            .find(|l| l.starts_with("azpasswordmanager-create-crypto-note ="))
            .map(str::to_string)
            .unwrap_or_default()
    };
    assert!(note(include_str!("../resources/en.ftl")).contains(&format!("{mib} MiB, 3 passes, {lanes} lanes")));
    assert!(note(include_str!("../resources/de.ftl")).contains(&format!("{mib} MiB, 3 Durchläufe, {lanes} Spuren")));
}
