//! The free memory is asked before an Argon2id run. A device that is short is told the need and
//! nothing is changed. A cost over the caps is refused with the limit named before the memory is
//! asked. The cost of a new slot follows what the person chose and what the device has.

use azul_crypto::pwhash::COST_PHONE;

use crate::container::{Container, Limits};
use crate::crypto::{KdfParams, VaultError};
use crate::file::{self, CreateSpec, Unlock, UpgradeBy};
use crate::memory::FreeMemory;
use crate::testkit::{cheap, create_file, limits, sample_vault, ID, NOW};

/// A whole vault file of the earlier build, password "master".
const SAMPLE_V1: &[u8] = include_bytes!("../golden/sample_v1.azvault");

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

fn three_hundred_mib() -> Option<u64> {
    mib(300)
}

fn seven_hundred_mib() -> Option<u64> {
    mib(700)
}

fn four_gib() -> Option<u64> {
    mib(4096)
}

fn not_said() -> Option<u64> {
    None
}

/// For a test that proves the memory is not asked at all.
fn must_not_be_asked() -> Option<u64> {
    panic!("the free memory was asked before the cost was checked");
}

/// The limits of a device with that reading.
fn on(read: fn() -> Option<u64>) -> Limits {
    Limits {
        free_memory: FreeMemory::reading(read),
        ..limits()
    }
}

/// The bytes of a vault whose password slot asks for `memory_kib` (the slot is not re-sealed: the
/// file is for what happens before a key is derived).
fn asking_for(memory_kib: u32, passes: u32, lanes: u32) -> Vec<u8> {
    let (bytes, _) = create_file("pw", &sample_vault());
    let mut container = Container::parse(&bytes, &limits()).expect("parses");
    let kdf = container.header.slots[0].kdf.as_mut().expect("a password slot");
    kdf.memory_kib = memory_kib;
    kdf.iterations = passes;
    kdf.parallelism = lanes;
    container.to_bytes()
}

fn unlock_with_password(bytes: &[u8], limits: &Limits) -> Result<(), VaultError> {
    file::unlock(bytes, Unlock::Password("pw"), limits).map(|_| ())
}

#[test]
fn a_device_with_less_memory_than_the_slot_asks_for_is_told_the_need_and_nothing_changes() {
    let (bytes, _) = create_file("pw", &sample_vault());
    let before = bytes.clone();
    assert_eq!(
        unlock_with_password(&bytes, &on(nothing_free)),
        Err(VaultError::NotEnoughMemory { need_kib: 64, free_kib: 0 })
    );
    assert_eq!(bytes, before, "the file is not touched");
    // The same file opens when the memory is there, and when the system does not say.
    for limits in [on(four_gib), on(not_said), limits()] {
        assert_eq!(unlock_with_password(&bytes, &limits), Ok(()));
    }
}

#[test]
fn the_sentence_names_what_the_vault_needs_and_what_the_device_has() {
    let bytes = asking_for(512 * 1024, 3, 4);
    let e = unlock_with_password(&bytes, &on(three_hundred_mib)).expect_err("short of memory");
    assert_eq!(
        e,
        VaultError::NotEnoughMemory { need_kib: 512 * 1024, free_kib: 300 * 1024 }
    );
    let said = e.to_string();
    assert!(said.contains("512 MiB") && said.contains("300 MiB"), "{said}");
    assert!(said.contains("nothing was changed"), "{said}");
}

#[test]
fn a_cost_over_the_caps_is_refused_with_the_limit_named_and_the_memory_is_not_asked() {
    let hostile = on(must_not_be_asked);
    // 64 GiB of memory.
    let e = unlock_with_password(&asking_for(64 * 1024 * 1024, 3, 4), &hostile).expect_err("64 GiB");
    assert!(
        matches!(&e, VaultError::Unsupported(m) if m.contains("65536 MiB") && m.contains("1024 MiB")),
        "{e}"
    );
    // The cap itself is allowed to be asked for.
    assert!(matches!(
        unlock_with_password(&asking_for(1024 * 1024, 3, 4), &on(thirty_two_mib)),
        Err(VaultError::NotEnoughMemory { .. })
    ));
    // Too many passes, too many lanes, no pass, no lane, too little memory for the lanes.
    let e = unlock_with_password(&asking_for(64, 70, 1), &hostile).expect_err("70 passes");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("70 passes") && m.contains("64")), "{e}");
    let e = unlock_with_password(&asking_for(64, 3, 99), &hostile).expect_err("99 lanes");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("99 lanes") && m.contains("16")), "{e}");
    let e = unlock_with_password(&asking_for(64, 0, 1), &hostile).expect_err("no pass");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("0 passes")), "{e}");
    let e = unlock_with_password(&asking_for(64, 1, 0), &hostile).expect_err("no lane");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("0 lanes")), "{e}");
    let e = unlock_with_password(&asking_for(16, 1, 4), &hostile).expect_err("16 KiB for 4 lanes");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("8 KiB per lane")), "{e}");
}

#[test]
fn a_new_vault_with_a_cost_over_the_caps_is_refused_before_anything_is_derived() {
    let spec = |kdf| CreateSpec { id: ID, name: "Personal", password: "pw", kdf, now: NOW };
    let two_gib = KdfParams::with_cost(2 * 1024 * 1024, 3, 4).expect("salt");
    let Err(e) = file::create(spec(two_gib), &sample_vault(), &on(must_not_be_asked)) else {
        panic!("a cost of 2 GiB was taken");
    };
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("2048 MiB")), "{e}");
}

#[test]
fn an_old_slot_under_the_floor_still_opens_and_is_flagged_for_a_new_master_password() {
    let (bytes, _) = create_file("pw", &sample_vault());
    let header = Container::peek(&bytes, &limits()).expect("header");
    assert!(header.kdf_is_weak(), "64 KiB and 1 pass is under the floor of a new slot");
    assert_eq!(unlock_with_password(&bytes, &on(four_gib)), Ok(()));
    // The vault file of the earlier build has the same flag.
    let earlier = Container::peek(SAMPLE_V1, &limits()).expect("header");
    assert!(earlier.kdf_is_weak());
}

#[test]
fn a_new_vault_a_new_password_and_a_new_data_key_ask_before_they_derive() {
    let short = on(nothing_free);
    // A new vault.
    let spec = CreateSpec { id: ID, name: "Personal", password: "pw", kdf: cheap(), now: NOW };
    assert!(matches!(
        file::create(spec, &sample_vault(), &short),
        Err(VaultError::NotEnoughMemory { need_kib: 64, free_kib: 0 })
    ));
    // A new master password, and a new data key.
    let (bytes, state) = create_file("pw", &sample_vault());
    assert!(matches!(
        file::change_password(&bytes, &state, "another", cheap(), NOW + 1, &short),
        Err(VaultError::NotEnoughMemory { .. })
    ));
    assert!(matches!(
        file::rekey(&bytes, &state, "another", cheap(), NOW + 1, &short),
        Err(VaultError::NotEnoughMemory { .. })
    ));
    // With the memory they work.
    assert!(file::change_password(&bytes, &state, "another", cheap(), NOW + 1, &on(four_gib)).is_ok());
}

#[test]
fn the_first_unlock_of_an_old_vault_does_not_renew_it_on_a_device_that_is_short_and_leaves_it_as_it_was() {
    // The old slot asks for what the earlier build asked for and opens.
    let (state, _) = file::unlock(SAMPLE_V1, Unlock::Password("master"), &on(four_gib)).expect("opens");
    // The new slot asks for 512 MiB: a device with 300 MiB free is told, and the bytes are not touched.
    let wanted = KdfParams::fresh().expect("salt");
    let Err(e) = file::upgrade(
        SAMPLE_V1,
        &state,
        UpgradeBy::Password("master"),
        wanted,
        NOW + 1,
        &on(three_hundred_mib),
    ) else {
        panic!("the renewal ran on a device that is short of memory");
    };
    assert_eq!(e, VaultError::NotEnoughMemory { need_kib: 512 * 1024, free_kib: 300 * 1024 });
    // The old file still opens.
    assert!(file::unlock(SAMPLE_V1, Unlock::Password("master"), &on(four_gib)).is_ok());
    // A device with the memory (here a cheap cost) renews it.
    let renewed = file::upgrade(SAMPLE_V1, &state, UpgradeBy::Password("master"), cheap(), NOW + 1, &on(four_gib))
        .expect("renews")
        .expect("something to renew");
    assert_eq!(&renewed.0[..5], b"AZX\x05\x02");
}

#[test]
fn a_file_that_is_already_new_asks_for_no_memory_when_it_is_unlocked_again() {
    let (bytes, state) = create_file("pw", &sample_vault());
    let wanted = KdfParams::fresh().expect("salt");
    let renewed = file::upgrade(&bytes, &state, UpgradeBy::Password("pw"), wanted, NOW, &on(must_not_be_asked));
    assert!(renewed.expect("checks").is_none());
}

#[test]
fn the_device_unlock_does_not_ask_for_memory_at_all() {
    let (bytes, state) = create_file("pw", &sample_vault());
    let (bytes, _, device) =
        file::add_device(&bytes, &state, "Pixel", NOW + 1, &limits()).expect("device slot");
    assert!(file::unlock(&bytes, Unlock::Device(&device.key), &on(must_not_be_asked)).is_ok());
}

#[test]
fn a_new_slot_gets_the_default_cost_when_the_device_has_it() {
    for read in [four_gib, not_said] {
        let cost = KdfParams::for_device(512, FreeMemory::reading(read)).expect("a cost");
        let p = &cost.params;
        assert_eq!((p.memory_kib, p.iterations, p.parallelism), (COST_PHONE.memory_kib, 3, 4));
        assert!(!cost.lowered());
    }
    // A person who chose 1 GiB on a device that has it.
    let cost = KdfParams::for_device(1024, FreeMemory::reading(four_gib)).expect("a cost");
    assert_eq!(cost.params.memory_kib, 1024 * 1024);
    // What the app uses when it has no reading.
    assert_eq!(
        KdfParams::for_device(512, FreeMemory::unknown()).expect("a cost").params.memory_kib,
        512 * 1024
    );
}

#[test]
fn a_device_with_less_memory_than_chosen_gets_what_it_can_afford_and_says_so() {
    let cost = KdfParams::for_device(1024, FreeMemory::reading(seven_hundred_mib)).expect("a cost");
    let p = &cost.params;
    assert!(p.memory_kib <= 700 * 1024 && p.memory_kib >= 512 * 1024, "{}", p.memory_kib);
    assert_eq!(p.memory_kib % 32, 0, "a multiple of 8 KiB per lane");
    assert_eq!((p.iterations, p.parallelism), (3, 4));
    assert!(cost.lowered());
    assert_eq!(cost.wanted_kib, 1024 * 1024);
    // A person who chose less than the device has is not lowered.
    let cost = KdfParams::for_device(256, FreeMemory::reading(three_hundred_mib)).expect("a cost");
    assert_eq!(cost.params.memory_kib, 256 * 1024);
    assert!(!cost.lowered());
}

#[test]
fn a_device_under_the_floor_of_a_new_slot_cannot_make_one_and_the_error_names_the_need() {
    let e = KdfParams::for_device(512, FreeMemory::reading(a_hundred_mib)).expect_err("short");
    assert_eq!(
        e,
        VaultError::NotEnoughMemory { need_kib: 512 * 1024, free_kib: 100 * 1024 }
    );
    let e = KdfParams::for_device(512, FreeMemory::reading(three_hundred_mib)).expect_err("short");
    assert_eq!(
        e,
        VaultError::NotEnoughMemory { need_kib: 512 * 1024, free_kib: 300 * 1024 },
        "300 MiB is under the floor of 512 MiB: the default is not lowered below it"
    );
}

#[test]
fn the_person_can_choose_less_than_the_floor_and_it_is_taken_as_it_is_when_the_device_has_it() {
    let cost = KdfParams::for_device(64, FreeMemory::reading(a_hundred_mib)).expect("a cost");
    assert_eq!(cost.params.memory_kib, 64 * 1024);
    assert!(!cost.lowered());
    let cost = KdfParams::for_device(128, FreeMemory::reading(a_hundred_mib));
    assert_eq!(
        cost.expect_err("short"),
        VaultError::NotEnoughMemory { need_kib: 128 * 1024, free_kib: 100 * 1024 }
    );
    let e = KdfParams::for_device(64, FreeMemory::reading(thirty_two_mib)).expect_err("short");
    assert_eq!(e, VaultError::NotEnoughMemory { need_kib: 64 * 1024, free_kib: 32 * 1024 });
}

#[test]
fn a_choice_outside_64_to_1024_mib_is_held_to_it() {
    let low = KdfParams::for_device(0, FreeMemory::unknown()).expect("a cost");
    assert_eq!(low.params.memory_kib, 64 * 1024);
    let high = KdfParams::for_device(u32::MAX / 2048, FreeMemory::unknown()).expect("a cost");
    assert_eq!(high.params.memory_kib, 1024 * 1024);
}

#[test]
fn a_reading_is_a_function_that_is_asked_each_time_and_two_of_the_same_are_equal() {
    assert_eq!(FreeMemory::unknown(), FreeMemory::default());
    assert_eq!(FreeMemory::reading(four_gib), FreeMemory::reading(four_gib));
    assert_ne!(FreeMemory::reading(four_gib), FreeMemory::reading(nothing_free));
    assert_ne!(FreeMemory::reading(four_gib), FreeMemory::unknown());
    assert_eq!(FreeMemory::unknown().free_kib(), None);
    assert_eq!(FreeMemory::reading(three_hundred_mib).free_kib(), Some(300 * 1024));
    assert_eq!(format!("{:?}", FreeMemory::unknown()), "FreeMemory(unknown)");
    // The standard limits know of no reading.
    assert_eq!(Limits::standard().free_memory, FreeMemory::unknown());
    // A reading survives the clamp.
    let clamped = on(four_gib).clamped();
    assert_eq!(clamped.free_memory, FreeMemory::reading(four_gib));
}
