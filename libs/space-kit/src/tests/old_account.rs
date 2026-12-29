//! An account from before the ids and hashes were SHA-384 (testdata/account-v1.pack, made on 22 December 2026 by the library as of 2731f96a9f; the keys in it
//! are of nobody). This version cannot check it, so it opens it for nobody and leaves it as it is.
//!
//! The pack holds what lay on the drive, and the keyring and the state folder of each computer: names and bytes, each with its length in front.

use azul_storage::ops::list_all;

use super::*;

const PACK: &[u8] = include_bytes!("../../testdata/account-v1.pack");
const SERVICE: &str = "folder:old";

/// The computers of the pack, at its drive in `dir`.
fn unpack(dir: &TempDir) -> Vec<Computer> {
    let pcs: Vec<Computer> = ["laptop", "phone", "anna", "ben"]
        .into_iter()
        .map(|name| Computer { service: SERVICE.to_string(), ..Computer::new(dir.path(), name) })
        .collect();
    let pc = |name: &str| pcs.iter().find(|pc| pc.name == name).unwrap();
    let take = |rest: &mut &'static [u8]| {
        let (len, more) = rest.split_first_chunk::<4>().unwrap();
        let (bytes, more) = more.split_at(u32::from_le_bytes(*len) as usize);
        *rest = more;
        bytes
    };
    let mut rest = PACK;
    while !rest.is_empty() {
        let (name, bytes) = (std::str::from_utf8(take(&mut rest)).unwrap(), take(&mut rest));
        let path = match name.split_once('/') {
            Some(("drive", path)) => dir.path().join(path),
            Some(("keys", who)) => {
                pc(who).keyring.set(&crate::service::entry_of(SERVICE), std::str::from_utf8(bytes).unwrap()).unwrap();
                continue;
            }
            Some(("state", rest)) => {
                let (who, path) = rest.split_once('/').unwrap();
                pc(who).state.path().join(path)
            }
            // (The recovery code.)
            _ => continue,
        };
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    pcs
}

/// The owner's laptop, his phone, Anna, Ben who was removed, and a computer that never was in the account.
#[test]
fn an_account_with_the_ids_of_an_older_version_is_opened_for_nobody_and_left_as_it_is() {
    let dir = folder();
    let mut pcs = unpack(&dir);
    pcs.push(Computer::new(dir.path(), "new"));
    let files = || -> Vec<(String, Vec<u8>)> {
        let drive = ServiceFolder::new(dir.path());
        let keys = list_all(&drive, "").unwrap().into_iter().map(|object| object.key);
        keys.map(|key| (key.clone(), Drive::get(&drive, &key).unwrap())).collect()
    };
    let before = files();
    assert!(before.iter().any(|(key, _)| key.starts_with("people/")));
    for pc in &pcs {
        let said = pc.connect().map(drop);
        assert!(matches!(&said, Err(DriveError::Unsupported(why)) if why.contains("an older version of this program made this account")), "{}: {said:?}", pc.name);
    }
    assert!(files() == before, "a file was changed");
}
