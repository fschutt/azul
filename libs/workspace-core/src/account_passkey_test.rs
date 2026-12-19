//! The account's key behind a passkey: sealed to one PRF output, opened by that output only.

use azul_crypto::{policy::Policy, rng::testing::SeqRng};

use super::*;
use crate::{
    account::{create, log_in, AccountFile},
    key_store::KeyStore,
};

const NOW: u64 = 1_800_000_000;
const PRF: [u8; PRF_BYTES] = [7; PRF_BYTES];
const SALT: [u8; SALT_BYTES] = [9; SALT_BYTES];

fn rng(seed: u8) -> SeqRng {
    SeqRng::counting(seed, 16_384)
}

fn store(prf: [u8; PRF_BYTES], credential: &[u8], file: Option<&AccountFile>) -> PasskeyKeys {
    PasskeyKeys::for_file(prf, credential.to_vec(), SALT, file, Box::new(rng(3)))
}

#[test]
fn create_seals_the_key_to_the_passkey_and_log_in_opens_it_with_the_same_prf() {
    let keys = store(PRF, b"credential-1", None);
    let made = create(&keys, &Policy::default(), &mut rng(1), NOW).expect("an account");
    let wrap = keys.wrap().expect("sealed by put");
    assert_eq!(wrap.alg, AeadAlg::XChaCha20Poly1305.id().0);
    let file = made.file.clone().with_passkey(wrap);
    // the next visit: the page holds only the file and the passkey's PRF output
    let again = store(PRF, b"credential-1", Some(&file));
    let signed = log_in(&again, Some(&file), &Policy::default(), &mut rng(2), NOW).expect("signed in");
    assert_eq!(signed.key_id, made.key_id);
}

#[test]
fn another_prf_output_or_another_passkey_opens_nothing() {
    let keys = store(PRF, b"credential-1", None);
    let made = create(&keys, &Policy::default(), &mut rng(1), NOW).expect("an account");
    let file = made.file.clone().with_passkey(keys.wrap().expect("sealed"));
    let wrong_prf = store([8; PRF_BYTES], b"credential-1", Some(&file));
    assert_eq!(log_in(&wrong_prf, Some(&file), &Policy::default(), &mut rng(2), NOW).expect_err("refused").key, "azworkspace-login-other-key");
    let other_passkey = store(PRF, b"credential-2", Some(&file));
    assert_eq!(log_in(&other_passkey, Some(&file), &Policy::default(), &mut rng(2), NOW).expect_err("refused").key, "azworkspace-login-no-key");
}

#[test]
fn a_wrap_is_bound_to_its_account_and_its_salt() {
    let text = Secret::from_string("3:AAAA".to_string());
    let wrap = seal(&PRF, b"credential-1", &SALT, "id-a", &text, &mut rng(1)).expect("sealed");
    assert_eq!(open(&PRF, &wrap, "id-a").expect("opened").expose(), "3:AAAA");
    assert_eq!(open(&PRF, &wrap, "id-b").expect_err("other account").key, "azworkspace-login-other-key");
    let mut moved = wrap.clone();
    moved.salt = URL_SAFE_NO_PAD.encode([1u8; SALT_BYTES]);
    assert_eq!(open(&PRF, &moved, "id-a").expect_err("other salt").key, "azworkspace-login-other-key");
    let mut unknown = wrap;
    unknown.alg = 9999;
    let refused = open(&PRF, &unknown, "id-a").expect_err("unknown alg");
    assert_eq!(refused.args, vec![("why".to_string(), "passkey-alg".to_string())]);
}

#[test]
fn a_credential_id_must_be_one_to_1023_bytes() {
    let text = Secret::from_string("3:AAAA".to_string());
    assert!(seal(&PRF, b"", &SALT, "id", &text, &mut rng(1)).is_err());
    assert!(seal(&PRF, &[0u8; MAX_CREDENTIAL_BYTES + 1], &SALT, "id", &text, &mut rng(1)).is_err());
    assert!(seal(&PRF, &[0u8; MAX_CREDENTIAL_BYTES], &SALT, "id", &text, &mut rng(1)).is_ok());
}

#[test]
fn a_file_without_passkeys_is_written_as_before_and_one_with_them_reads_back() {
    let keys = store(PRF, b"credential-1", None);
    let made = create(&keys, &Policy::default(), &mut rng(1), NOW).expect("an account");
    let plain = serde_json::to_string(&made.file).expect("json");
    assert!(!plain.contains("passkeys"), "a computer's file is unchanged: {plain}");
    let file = made.file.with_passkey(keys.wrap().expect("sealed"));
    let back: AccountFile = serde_json::from_str(&serde_json::to_string(&file).expect("json")).expect("read");
    assert_eq!(back, file);
    // the same credential again replaces its wrap
    let replaced = back.with_passkey(keys.wrap().expect("sealed"));
    assert_eq!(replaced.passkeys.len(), 1);
}
