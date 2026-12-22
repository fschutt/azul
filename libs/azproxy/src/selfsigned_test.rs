use azul_crypto::rng::testing::SeqRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::pki;

const NOW: u64 = 1_800_000_000;
const HOST: &str = "new.example.test";

fn site(dir: &TempDir) -> Store {
    Store::new(dir.path().join("state")).ensure_site(HOST).unwrap()
}

fn ensure_with(site: &Store, now: u64, seed: u8) -> Loaded {
    ensure(site, HOST, &Limits::default(), Policy::Hybrid, now, &mut SeqRng::counting(seed, 256)).unwrap()
}

#[test]
fn a_pair_serves_its_host_and_no_other_from_a_day_ago_for_its_lifetime() {
    let pair = make(HOST, NOW, &mut SeqRng::counting(1, 256)).unwrap();
    let limits = Limits::default();
    // The check of any certificate: it can be read, names the host, and its key signs with the key that is in it.
    let loaded = certs::check(&pair, &limits, Policy::Hybrid, NOW, Some(HOST)).unwrap();
    assert_eq!(loaded.facts.names, [HOST]);
    assert_eq!((loaded.facts.not_before, loaded.facts.not_after), (NOW - 86_400, NOW - 86_400 + LIFETIME_DAYS * 86_400));
    assert_eq!((loaded.chain, loaded.facts.serial.len(), loaded.facts.serial[0] & 0xC0), (1, 16, 0x40), "one certificate, a positive serial number");
    assert_eq!(certs::check(&pair, &limits, Policy::Hybrid, NOW, Some("other.example.test")).unwrap_err().code, "certificate-host");
    assert_eq!(certs::check(&pair, &limits, Policy::Hybrid, NOW + LIFETIME_DAYS * 86_400, Some(HOST)).unwrap_err().code, "certificate-expired");
}

#[test]
fn a_long_host_is_in_the_extension_and_a_word_that_is_no_host_is_refused() {
    let long = format!("{}.{}.example.test", "a".repeat(60), "b".repeat(60));
    let pair = make(&long, NOW, &mut SeqRng::counting(1, 256)).unwrap();
    assert_eq!(certs::check(&pair, &Limits::default(), Policy::Hybrid, NOW, Some(&long)).unwrap().facts.names, [long.clone()]);
    let certificate = certificate(&Es256Key::from_secret(&[9u8; 32]).unwrap(), &long, &[0x40; 16], NOW).unwrap();
    let count = |text: &str| certificate.windows(text.len()).filter(|window| *window == text.as_bytes()).count();
    assert_eq!((count("azproxy self-signed"), count(&long)), (2, 1), "a common name has 64 characters at most: the issuer and the subject have another one");
    assert_eq!(make("not a host", NOW, &mut SeqRng::counting(1, 256)).unwrap_err().exit, 64);
    assert_eq!(make(HOST, NOW, &mut SeqRng::new(&[])).unwrap_err().code, "entropy");
    assert_eq!(make(HOST, 2_600_000_000, &mut SeqRng::counting(1, 256)).unwrap_err().code, "self-signed", "a clock past 2049 is a sentence and no panic");
}

#[test]
fn the_pair_of_a_site_is_kept_until_it_nears_its_end_and_a_damaged_file_is_made_again() {
    let dir = TempDir::new("azproxy-selfsigned");
    let site = site(&dir);
    let first = ensure_with(&site, NOW, 1);
    assert_eq!(ensure_with(&site, NOW + 300 * 86_400, 2).leaf_sha256, first.leaf_sha256, "the same pair while it has time left");
    let second = ensure_with(&site, NOW + (LIFETIME_DAYS - RENEW_DAYS) * 86_400, 3);
    assert_ne!(second.leaf_sha256, first.leaf_sha256);
    std::fs::write(file(&site), b"garbage").unwrap();
    assert_ne!(ensure_with(&site, NOW, 4).leaf_sha256, second.leaf_sha256);
    assert!(!site.bundle_file().exists(), "the file of the certificate is never written");
}

#[cfg(unix)]
#[test]
fn the_file_of_the_pair_is_read_by_its_user_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("azproxy-selfsigned");
    let site = site(&dir);
    ensure_with(&site, NOW, 1);
    assert_eq!(std::fs::metadata(file(&site)).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn a_file_with_the_pair_of_another_host_is_not_used() {
    let dir = TempDir::new("azproxy-selfsigned");
    let site = site(&dir);
    let other = pki::make(&["other.example.test"], pki::LONG, 1);
    perm::make_private_dir(&site.tls_dir()).unwrap();
    perm::write_file(&file(&site), &certs::join_bundle(&other.chain_pem, &other.key_pem), 0o600, true).unwrap();
    assert_eq!(ensure_with(&site, NOW, 1).facts.names, [HOST]);
}
