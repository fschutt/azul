//! The recovery code of 256 bits and its wrap (key file version 2), and the reading of the code of
//! 128 bits and its wrap (version 1) (crypto audit 2026-12-09, row CRYPTO-14). Every key in this
//! file is a test key: made here, thrown away, used nowhere.

use super::*;

const DRIVE: &str = "d_recovery_v2";

/// 32 bytes counting up from `from`.
fn counting(from: u8) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = from.wrapping_add(i as u8);
    }
    out
}

fn drive_key(from: u8) -> DriveKey {
    DriveKey::from_bytes(counting(from))
}

fn cheap() -> RecoveryKdf {
    RecoveryKdf::with_cost(64, 1, 1).unwrap()
}

/// The number of symbols in a text, and the number of hyphen-separated groups.
fn shape(text: &str) -> (usize, Vec<usize>) {
    let groups: Vec<usize> = text.split('-').map(str::len).collect();
    (groups.iter().sum(), groups)
}

// ---- the code ----------------------------------------------------------------------------------

#[test]
fn a_new_code_has_256_bits_and_52_symbols_in_13_groups_of_four() {
    let code = RecoveryCode::generate().unwrap();
    assert_eq!(code.as_bytes().len(), 32);
    assert!(!code.is_classic());
    let text = code.to_text();
    let (symbols, groups) = shape(&text);
    assert_eq!(symbols, 52);
    assert_eq!(groups, vec![4; 13]);
    assert!(text.chars().all(|c| c == '-' || CROCKFORD.contains(&(c as u8))));
}

#[test]
fn two_new_codes_differ() {
    let a = RecoveryCode::generate().unwrap();
    let b = RecoveryCode::generate().unwrap();
    assert_ne!(a.as_bytes(), b.as_bytes());
}

#[test]
fn a_new_code_is_typed_back_in_any_case_with_any_separators() {
    let code = RecoveryCode::from_strong_bytes(counting(3));
    let text = code.to_text();
    let typed = text.replace('-', " ").to_lowercase();
    let back = RecoveryCode::parse(&typed).expect("a typed code");
    assert_eq!(back.as_bytes(), code.as_bytes());
    let run: String = text.chars().filter(|c| *c != '-').collect();
    assert_eq!(RecoveryCode::parse(&run).unwrap().as_bytes(), code.as_bytes());
    // `O` reads as 0, `I` and `L` as 1.
    let letters = text.replace('0', "o").replace('1', "l");
    assert_eq!(RecoveryCode::parse(&letters).unwrap().as_bytes(), code.as_bytes());
}

#[test]
fn a_text_of_other_than_26_or_52_symbols_is_no_code() {
    let strong = RecoveryCode::from_strong_bytes(counting(9)).to_text();
    let run: String = strong.chars().filter(|c| *c != '-').collect();
    assert!(RecoveryCode::parse("").is_none());
    assert!(RecoveryCode::parse(&run[..51]).is_none(), "51 symbols");
    assert!(RecoveryCode::parse(&format!("{run}0")).is_none(), "53 symbols");
    assert!(RecoveryCode::parse(&run[..27]).is_none(), "27 symbols");
    assert!(RecoveryCode::parse(&"0".repeat(10_000)).is_none(), "a long text is cut off");
    // `U` is no symbol.
    let mut bad = run.clone();
    bad.replace_range(5..6, "U");
    assert!(RecoveryCode::parse(&bad).is_none());
}

#[test]
fn the_four_padding_bits_of_a_new_code_must_be_zero() {
    let strong = RecoveryCode::from_strong_bytes(counting(1)).to_text();
    let mut run: Vec<char> = strong.chars().filter(|c| *c != '-').collect();
    let last = run.pop().unwrap();
    let value = CROCKFORD.iter().position(|&a| char::from(a) == last).unwrap();
    assert_eq!(value & 0b1111, 0, "the made text has zero padding");
    run.push('1');
    let text: String = run.into_iter().collect();
    assert!(RecoveryCode::parse(&text).is_none(), "a last symbol that sets a padding bit");
}

#[test]
fn a_classic_code_still_reads_and_is_flagged() {
    let code = RecoveryCode::from_bytes([0x5A; 16]);
    assert!(code.is_classic());
    assert_eq!(code.as_bytes(), &[0x5A; 16]);
    let text = code.to_text();
    let (symbols, groups) = shape(&text);
    assert_eq!(symbols, 26);
    assert_eq!(groups, vec![5, 5, 5, 5, 6]);
    let back = RecoveryCode::parse(&text.replace('-', " ").to_lowercase()).unwrap();
    assert!(back.is_classic());
    assert_eq!(back.as_bytes(), code.as_bytes());
}

#[test]
fn from_slice_takes_16_or_32_bytes_and_nothing_else() {
    assert!(RecoveryCode::from_slice(&[1u8; 16]).unwrap().is_classic());
    assert!(!RecoveryCode::from_slice(&[1u8; 32]).unwrap().is_classic());
    for len in [0usize, 1, 15, 17, 24, 31, 33, 48] {
        assert!(RecoveryCode::from_slice(&vec![1u8; len]).is_none(), "{len} bytes");
    }
}

#[test]
fn a_code_prints_no_byte() {
    let text = format!("{:?}", RecoveryCode::from_strong_bytes(counting(0)));
    assert_eq!(text, "RecoveryCode(***)");
}

// ---- the wrap ----------------------------------------------------------------------------------

#[test]
fn a_new_code_gives_a_wrap_of_file_version_2_that_opens_with_it() {
    let key = drive_key(40);
    let code = RecoveryCode::generate().unwrap();
    let wrap = RecoveryWrap::seal(&key, DRIVE, &code, cheap()).unwrap();
    assert_eq!(wrap.kind, RecoveryWrapKind::Strong);
    assert!(!wrap.rotate());
    let file: serde_json::Value = serde_json::from_slice(&wrap.to_bytes()).unwrap();
    assert_eq!(file["version"], 2);
    assert_eq!(file["kind"], "recovery");
    let read = RecoveryWrap::parse(&wrap.to_bytes()).unwrap();
    assert_eq!(read, wrap);
    assert_eq!(read.open(DRIVE, &code).unwrap().id(), key.id());
}

#[test]
fn another_code_or_another_drive_opens_a_new_wrap_to_nothing() {
    let key = drive_key(41);
    let code = RecoveryCode::generate().unwrap();
    let wrap = RecoveryWrap::seal(&key, DRIVE, &code, cheap()).unwrap();
    let other = RecoveryCode::generate().unwrap();
    assert!(matches!(wrap.open(DRIVE, &other), Err(CryptoError::WrongKey)));
    assert!(matches!(wrap.open("d_other", &code), Err(CryptoError::WrongKey)));
}

#[test]
fn a_code_of_128_bits_does_not_open_a_wrap_of_256_bits_and_the_other_way_round() {
    let key = drive_key(42);
    let strong = RecoveryCode::from_strong_bytes(counting(60));
    let classic = RecoveryCode::from_bytes([0x33; 16]);
    let new = RecoveryWrap::seal(&key, DRIVE, &strong, cheap()).unwrap();
    let old = RecoveryWrap::seal(&key, DRIVE, &classic, cheap()).unwrap();
    assert!(matches!(new.open(DRIVE, &classic), Err(CryptoError::WrongKey)));
    assert!(matches!(old.open(DRIVE, &strong), Err(CryptoError::WrongKey)));
    assert_eq!(new.open(DRIVE, &strong).unwrap().id(), key.id());
    assert_eq!(old.open(DRIVE, &classic).unwrap().id(), key.id());
}

#[test]
fn a_wrap_of_a_classic_code_is_file_version_1_and_says_rotate() {
    let key = drive_key(43);
    let code = RecoveryCode::from_bytes([0x44; 16]);
    let wrap = RecoveryWrap::seal(&key, DRIVE, &code, cheap()).unwrap();
    assert_eq!(wrap.kind, RecoveryWrapKind::Classic);
    assert!(wrap.rotate());
    let file: serde_json::Value = serde_json::from_slice(&wrap.to_bytes()).unwrap();
    assert_eq!(file["version"], 1);
    let read = RecoveryWrap::parse(&wrap.to_bytes()).unwrap();
    assert!(read.rotate());
    assert_eq!(read.open(DRIVE, &code).unwrap().id(), key.id());
}

#[test]
fn the_version_of_a_wrap_is_bound_into_it() {
    // A wrap of a new code, relabelled as version 1, opens to nothing: the version picks the
    // derivation context and the associated data.
    let key = drive_key(44);
    let code = RecoveryCode::from_strong_bytes(counting(80));
    let wrap = RecoveryWrap::seal(&key, DRIVE, &code, cheap()).unwrap();
    let mut file: serde_json::Value = serde_json::from_slice(&wrap.to_bytes()).unwrap();
    file["version"] = serde_json::json!(1);
    let relabelled = RecoveryWrap::parse(&serde_json::to_vec(&file).unwrap()).unwrap();
    assert!(relabelled.rotate());
    // It is read as a wrap of a classic code, so no code of 256 bits opens it.
    assert!(matches!(relabelled.open(DRIVE, &code), Err(CryptoError::WrongKey)));
}

#[test]
fn a_recovery_file_of_another_version_is_refused() {
    let key = drive_key(45);
    let code = RecoveryCode::from_strong_bytes(counting(90));
    let wrap = RecoveryWrap::seal(&key, DRIVE, &code, cheap()).unwrap();
    let mut file: serde_json::Value = serde_json::from_slice(&wrap.to_bytes()).unwrap();
    for version in [0u32, 3, 4, 99] {
        file["version"] = serde_json::json!(version);
        let error = RecoveryWrap::parse(&serde_json::to_vec(&file).unwrap()).unwrap_err();
        assert!(matches!(error, CryptoError::Unsupported(_)), "version {version}: {error:?}");
    }
}

#[test]
fn the_cost_of_a_new_wrap_is_stored_in_it_and_bound_to_it() {
    let key = drive_key(46);
    let code = RecoveryCode::from_strong_bytes(counting(100));
    let wrap = RecoveryWrap::seal(&key, DRIVE, &code, cheap()).unwrap();
    let file: serde_json::Value = serde_json::from_slice(&wrap.to_bytes()).unwrap();
    assert_eq!(file["kdf"]["algorithm"], "argon2id");
    assert_eq!(file["kdf"]["memory_kib"], 64);
    assert_eq!(file["kdf"]["iterations"], 1);
    assert_eq!(file["kdf"]["parallelism"], 1);
    // A lowered cost is another key: the wrap does not open.
    let mut cheaper = wrap.clone();
    cheaper.kdf.memory_kib = 32;
    assert!(matches!(cheaper.open(DRIVE, &code), Err(CryptoError::WrongKey)));
}

#[test]
fn a_cost_over_the_maxima_is_refused_before_any_memory_is_taken() {
    let key = drive_key(47);
    let code = RecoveryCode::from_strong_bytes(counting(110));
    let wrap = RecoveryWrap::seal(&key, DRIVE, &code, cheap()).unwrap();
    let mut file: serde_json::Value = serde_json::from_slice(&wrap.to_bytes()).unwrap();
    file["kdf"]["memory_kib"] = serde_json::json!(4u64 * 1024 * 1024);
    let error = RecoveryWrap::parse(&serde_json::to_vec(&file).unwrap()).unwrap_err();
    assert!(matches!(error, CryptoError::Unsupported(_)), "{error:?}");
}

#[test]
fn the_default_cost_is_the_floor_of_a_new_slot_in_the_cost_registry() {
    let floor = Policy::strongest().limits.min_new_kdf_memory_kib;
    assert_eq!(RecoveryKdf::DEFAULT_MEMORY_KIB, floor);
}
