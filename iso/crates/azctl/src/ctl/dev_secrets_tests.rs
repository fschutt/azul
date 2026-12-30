//! The secrets of one environment after another in the same folder.

use super::super::{keychain, statedir::StateDir};
use super::*;

/// One program starts an environment, wipes it and starts the next one in the same folder. The next one gets no
/// signing key of the first: `dev up` refused its own new root key as "the file of another cluster".
#[test]
fn a_new_environment_finds_no_signing_key_of_the_one_before() {
    let io = crate::ctx::Io::new(std::io::sink(), std::io::sink());
    let (_run, _entered) = crate::ctx::begin(io);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("state");
    let name = format!("{DEV_ENV}/map-key");

    secrets_of_a_new_environment(&dir);
    keychain::set(&name, "the first one").unwrap();
    // read once, as the signature of a map does: from now on the key is in memory too
    let first = keychain::read(&name);
    assert!(matches!(&first, keychain::Read::Found(key) if key == "the first one"));
    StateDir::at(&dir).wipeable().unwrap().wipe().unwrap();

    secrets_of_a_new_environment(&dir);
    assert!(matches!(keychain::read(&name), keychain::Read::Absent));
}
