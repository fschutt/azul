//! A device that is short of memory is told what the vault needs, and the file is as it was. The cost
//! of a new master-password slot follows what the person chose and what the device has free, and the
//! person is told when it is lowered. The file is the golden file of `azlin-password-core` (the
//! container of the earlier build, the sample vault, the password "master", the device "Laptop").

use azul_appkit::l10n::{set_locale, t_args, Arg};
use azul_pim::testing::TempDir;
use azul_storage::{Drive, LocalDrive};
use zeroize::Zeroizing;

use azpasswordcore::{
    container::{Container, Limits},
    crypto::SecretKey,
    keychain::DeviceSecret,
    memory::FreeMemory,
};

use crate::app::{cost_mib, COST_CHOICES};
use crate::store::{backup_key, file_key, run_with, Budget, Done, Skipped, Work};

const SAMPLE_V1: &[u8] = include_bytes!("../../../libs/password-core/golden/sample_v1.azvault");
const ID: &str = "5d0f8d4e-6b8e-4c1e-9a43-1f4c2b7e9a10";
const DEVICE_KEY: &str = "e865e385cb014cae5a0a347cf588583fcd8d23ff13c4f052c67e6a46a45d6728";
const DEVICE_SLOT: &str = "0518414bcbe575ea";

fn mib(n: u64) -> Option<u64> {
    Some(n * 1024)
}

fn nothing_free() -> Option<u64> {
    Some(0)
}

fn thirty_two_mib() -> Option<u64> {
    mib(32)
}

fn a_hundred_mib() -> Option<u64> {
    mib(100)
}

fn seven_hundred_mib() -> Option<u64> {
    mib(700)
}

fn four_gib() -> Option<u64> {
    mib(4096)
}

/// A device with that reading, and a person who chose `cost_mib`.
fn device(cost_mib: u32, read: fn() -> Option<u64>) -> Budget {
    Budget {
        cost_mib,
        free: FreeMemory::reading(read),
    }
}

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

fn unlock(drive: &LocalDrive, budget: &Budget) -> Done {
    run_with(
        drive,
        Work::Unlock {
            key: file_key(ID),
            password: Zeroizing::new("master".to_string()),
        },
        budget,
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

fn new_vault() -> Work {
    Work::Create {
        vault: crate::vault::Vault::new("Personal", 100),
        password: Zeroizing::new("correct horse battery staple".to_string()),
        kdf: None,
    }
}

#[test]
fn a_device_short_of_memory_is_told_the_need_and_the_file_is_not_touched() {
    let (_dir, drive) = drive_with_the_old_file();
    // The slot of this file asks for 64 KiB, which a device with nothing free cannot give either.
    let need = header_of(&drive).password_kdf().expect("a password slot").memory_kib.div_ceil(1024);
    let Done::Failed(failure) = unlock(&drive, &device(512, nothing_free)) else {
        panic!("a vault was opened on a device with nothing free");
    };
    assert_eq!(failure.memory, Some((need, 0)));
    assert!(!failure.wrong_password && !failure.wrong_key, "it is no wrong password");
    assert!(failure.message.contains("free memory"), "{}", failure.message);
    assert_eq!(drive.get(&file_key(ID)).expect("the file"), SAMPLE_V1);
    assert!(drive.get(&backup_key(ID)).is_err(), "no backup was made");
    // The same file opens when the person has closed other apps and tries again.
    let Done::Unlocked(opened) = unlock(&drive, &device(64, four_gib)) else {
        panic!("the retry did not open the vault");
    };
    assert_eq!(opened.vault.items.len(), 3);
}

#[test]
fn a_renewal_the_device_cannot_afford_leaves_the_vault_open_and_the_file_as_it_was_and_says_why() {
    let (_dir, drive) = drive_with_the_old_file();
    // 100 MiB opens the old slot (it asks for 64 KiB) and is under the floor of a new slot (512 MiB).
    let Done::Unlocked(opened) = unlock(&drive, &device(512, a_hundred_mib)) else {
        panic!("the old slot did not open");
    };
    assert_eq!(opened.vault.items.len(), 3);
    assert!(!opened.renewed);
    assert_eq!(
        opened.skipped,
        Some(Skipped::Memory { need_mib: 512, free_mib: 100 })
    );
    assert_eq!(drive.get(&file_key(ID)).expect("the file"), SAMPLE_V1);
    assert!(drive.get(&backup_key(ID)).is_err(), "nothing was written, so nothing was backed up");
}

#[test]
fn a_renewal_on_a_device_with_less_memory_than_chosen_takes_what_it_can_and_says_so() {
    let (_dir, drive) = drive_with_the_old_file();
    let Done::Unlocked(opened) = unlock(&drive, &device(1024, seven_hundred_mib)) else {
        panic!("not unlocked");
    };
    assert!(opened.renewed);
    let lowered = opened.lowered_to_mib.expect("the person is told");
    assert!((512..=700).contains(&lowered), "{lowered}");
    let header = header_of(&drive);
    assert_eq!(
        header.password_kdf().map(|k| k.memory_kib),
        Some(lowered * 1024),
        "the slot has the memory the window says"
    );
    assert_eq!(drive.get(&backup_key(ID)).expect("the backup"), SAMPLE_V1);
}

#[test]
fn a_renewal_at_the_cost_the_person_chose_says_nothing_of_a_lower_one() {
    let (_dir, drive) = drive_with_the_old_file();
    let Done::Unlocked(opened) = unlock(&drive, &device(64, four_gib)) else {
        panic!("not unlocked");
    };
    assert!(opened.renewed && opened.skipped.is_none() && opened.lowered_to_mib.is_none());
    assert_eq!(header_of(&drive).password_kdf().map(|k| k.memory_kib), Some(64 * 1024));
}

#[test]
fn the_device_key_opens_and_renews_a_vault_without_asking_for_memory() {
    let (_dir, drive) = drive_with_the_old_file();
    let work = Work::UnlockWithDevice {
        key: file_key(ID),
        secret: device_secret(),
    };
    let Done::Unlocked(opened) = run_with(&drive, work, &device(512, nothing_free)) else {
        panic!("the device key did not open the vault");
    };
    assert!(opened.renewed, "its own slot is made new, with no Argon2id");
    assert!(opened.skipped.is_none());
}

#[test]
fn a_new_vault_gets_the_memory_the_person_chose_and_a_device_under_the_floor_makes_none() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let Done::Created(opened) = run_with(&drive, new_vault(), &device(64, a_hundred_mib)) else {
        panic!("no vault was made");
    };
    assert_eq!(opened.lowered_to_mib, None);
    assert_eq!(
        opened.file.header.password_kdf().map(|k| (k.memory_kib, k.iterations, k.parallelism)),
        Some((64 * 1024, 3, 4))
    );
    // The default choice on a device that has 100 MiB free: the need is named.
    let Done::Failed(failure) = run_with(&drive, new_vault(), &device(512, a_hundred_mib)) else {
        panic!("a vault was made on a device with 100 MiB free");
    };
    assert_eq!(failure.memory, Some((512, 100)));
    assert_eq!(failure.what, "create");
}

#[test]
fn a_new_master_password_follows_the_same_rule() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let Done::Created(opened) = run_with(&drive, new_vault(), &device(64, four_gib)) else {
        panic!("no vault was made");
    };
    let change = |budget: &Budget| {
        run_with(
            &drive,
            Work::ChangePassword {
                key: opened.key.clone(),
                state: opened.file.clone(),
                password: Zeroizing::new("another long password".to_string()),
                kdf: None,
            },
            budget,
        )
    };
    let Done::Failed(failure) = change(&device(256, thirty_two_mib)) else {
        panic!("a password was set on a device with 32 MiB free");
    };
    assert_eq!(failure.memory, Some((256, 32)));
    assert!(matches!(
        change(&device(64, a_hundred_mib)),
        Done::PasswordChanged { lowered_to_mib: None, .. }
    ));
}

#[test]
fn the_setting_is_one_of_four_values_and_anything_else_is_the_default() {
    assert_eq!(COST_CHOICES, [512, 256, 128, 64]);
    assert_eq!(cost_mib(None), 512);
    assert_eq!(cost_mib(Some("")), 512);
    assert_eq!(cost_mib(Some("256")), 256);
    assert_eq!(cost_mib(Some(" 128 ")), 128);
    assert_eq!(cost_mib(Some("64")), 64);
    // Not a choice: a hand-edited settings file does not lower the cost by accident.
    for value in ["0", "1", "100", "1024", "99999", "-5", "soon"] {
        assert_eq!(cost_mib(Some(value)), 512, "{value}");
    }
}

#[test]
fn the_sentences_about_memory_are_in_english_and_german() {
    let ask = |key: &str| {
        t_args(
            key,
            &[
                ("need", Arg::from(512u32)),
                ("free", Arg::from(300u64)),
                ("mib", Arg::from(300u32)),
            ],
        )
    };
    let _words = crate::l10n::in_english();
    for key in [
        "azpasswordmanager-needs-memory",
        "azpasswordmanager-vault-not-renewed-memory",
        "azpasswordmanager-cost-lowered",
    ] {
        let english = ask(key);
        assert!(english.contains("MiB") && english.contains("300"), "{english}");
        let _language = set_locale("de-DE");
        let german = ask(key);
        assert!(german.contains("MiB") && german.contains("300"), "{german}");
        assert_ne!(english, german, "{key}");
        let _language = set_locale("en-US");
    }
    // The German is formal.
    let _language = set_locale("de-DE");
    assert!(ask("azpasswordmanager-needs-memory").contains("Schließen Sie"));
    let _language = set_locale("en-US");
}
