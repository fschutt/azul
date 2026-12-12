//! A pairing starts only with random bytes from the operating system. A source that gives none makes no
//! secret, no key and no offer; nothing is made from a weaker source in its place.

use crate::host::{CompanionHost, HostConfig};
use crate::limits::MAX_PAIRED_PHONES;
use crate::mock::MockNet;
use crate::pairing::{new_secret, Entropy, EntropyError, OsEntropy, SeededEntropy};
use crate::store::{load_identity, MemoryStore, Stored};

/// A source that gives no random bytes, as a system without a working random source would.
struct Dry;

impl Entropy for Dry {
    fn fill(&mut self, _buf: &mut [u8]) -> Result<(), EntropyError> {
        Err(EntropyError)
    }
}

fn config() -> HostConfig {
    HostConfig { mac_name: "Studio Mac".into(), app_version: "0.1.0".into(), max_phones: MAX_PAIRED_PHONES }
}

#[test]
fn a_source_with_no_random_bytes_makes_no_secret() {
    assert_eq!(new_secret(&mut Dry), Err(EntropyError));
    assert!(EntropyError.to_string().contains("random bytes"));
}

#[test]
fn the_operating_systems_source_fills_a_buffer_of_any_length_and_a_buffer_of_none() {
    let mut os = OsEntropy;
    assert!(os.fill(&mut []).is_ok());
    for len in [1usize, 16, 32, 1000, 70_000] {
        let mut buf = vec![0u8; len];
        assert!(os.fill(&mut buf).is_ok(), "{len} bytes");
        if len >= 16 {
            assert!(buf.iter().any(|b| *b != 0), "{len} bytes, all zero");
        }
    }
}

#[test]
fn a_phone_without_random_bytes_makes_no_key_and_keeps_nothing() {
    let store = MemoryStore::new();
    let mut writer = store.clone();
    assert_eq!(load_identity(&mut writer, &mut Dry), Err(EntropyError));
    assert_eq!(store.peek(), Stored::default());
    assert_eq!(store.saves(), 0, "no key was written");
}

#[test]
fn a_phone_that_has_its_key_needs_no_random_bytes() {
    let store = MemoryStore::new();
    let mut writer = store.clone();
    let (key, _) = load_identity(&mut writer, &mut SeededEntropy(5)).expect("a key");
    let (again, said) = load_identity(&mut writer, &mut Dry).expect("the kept key");
    assert_eq!(again, key);
    assert!(said.is_empty(), "{said:?}");
}

#[test]
fn a_host_without_random_bytes_opens_no_pairing_window_and_says_so() {
    let net = MockNet::new();
    let mut host = CompanionHost::new(net.endpoint("mac"), config(), Box::new(Dry));
    let _ = host.poll(0);
    assert!(!host.ticket().is_empty());
    assert!(!host.entropy_failed());
    assert_eq!(host.begin_pairing(1), None);
    assert!(host.entropy_failed());
    assert!(!host.pairing_open(1));
}

#[test]
fn a_host_that_has_random_bytes_again_opens_a_window() {
    // The flag is the last try's: a source that works clears it.
    let net = MockNet::new();
    let mut host = CompanionHost::new(net.endpoint("mac"), config(), Box::new(SeededEntropy(9)));
    let _ = host.poll(0);
    assert!(host.begin_pairing(1).is_some());
    assert!(!host.entropy_failed());
    assert!(host.pairing_open(1));
}
