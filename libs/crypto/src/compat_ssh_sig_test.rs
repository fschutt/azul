use crate::compat::{ed25519_from_seed, ssh_mldsa44_ed25519_generate, ssh_mldsa44_ed25519_public, ssh_sig_name, ssh_sig_suite, SSH_MLDSA44_ED25519_PUBLIC_BYTES, SSH_SIG};
use crate::registry::{suite, SUITE_COMPAT_SSH_ED25519, SUITE_COMPAT_SSH_MLDSA44_ED25519, SUITE_STRONG_1024};
use crate::rng::OsRng;

#[test]
fn the_table_names_the_hybrid_first_and_both_ways() {
    assert_eq!(SSH_SIG[0], ("ssh-mldsa44-ed25519", SUITE_COMPAT_SSH_MLDSA44_ED25519));
    assert_eq!(ssh_sig_name(SUITE_COMPAT_SSH_ED25519), Some("ssh-ed25519"));
    assert_eq!(ssh_sig_suite("ssh-mldsa44-ed25519"), Some(SUITE_COMPAT_SSH_MLDSA44_ED25519));
    // the experimental name of OpenSSH 10.4 and 10.5 is no type of ours, nor is a suite of our own
    assert_eq!(ssh_sig_suite("ssh-mldsa44-ed25519@openssh.com"), None);
    assert_eq!(ssh_sig_name(SUITE_STRONG_1024), None);
}

#[test]
fn the_hybrid_suite_is_post_quantum_and_compat_and_ed25519_points_to_it() {
    let hybrid = suite(SUITE_COMPAT_SSH_MLDSA44_ED25519).unwrap();
    assert!(hybrid.compat && hybrid.sig_post_quantum() && !hybrid.can_sign());
    let classical = suite(SUITE_COMPAT_SSH_ED25519).unwrap();
    assert!(classical.compat && !classical.sig_post_quantum());
    assert_eq!(classical.successor, Some(SUITE_COMPAT_SSH_MLDSA44_ED25519));
    assert!(hybrid.strength > classical.strength);
}

#[test]
fn the_public_key_is_mldsa_then_ed25519_and_follows_the_seeds() {
    let mut seeds = [0u8; 64];
    for (i, b) in seeds.iter_mut().enumerate() {
        *b = i as u8;
    }
    let public = ssh_mldsa44_ed25519_public(&seeds);
    assert_eq!(public.len(), SSH_MLDSA44_ED25519_PUBLIC_BYTES);
    let mut ed = [0u8; 32];
    ed.copy_from_slice(&seeds[32..]);
    assert_eq!(&public[1312..], &ed25519_from_seed(&ed).public());
    assert_eq!(public, ssh_mldsa44_ed25519_public(&seeds));
    seeds[0] ^= 1;
    let other = ssh_mldsa44_ed25519_public(&seeds);
    assert_ne!(&other[..1312], &public[..1312]);
    assert_eq!(&other[1312..], &public[1312..]);
}

#[test]
fn a_new_pair_is_its_seeds_public_key() {
    let (seeds, public) = ssh_mldsa44_ed25519_generate(&mut OsRng).unwrap();
    assert_eq!(public, ssh_mldsa44_ed25519_public(&seeds));
    let (again, _) = ssh_mldsa44_ed25519_generate(&mut OsRng).unwrap();
    assert_ne!(*seeds, *again);
}
