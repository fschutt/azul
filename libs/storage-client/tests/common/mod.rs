//! What the tests of the client share: a storage, a person with a device, and the program that a
//! device runs on top of the client.
#![allow(dead_code)] // Each test file uses a part of it.

pub mod device;
pub mod group;
pub mod person;
pub mod seal;
pub mod storage;

use std::{collections::BTreeMap, path::Path, time::Duration};

use azlin_client::Limits;
use azlin_seams::SpaceId;

pub const SPACE: SpaceId = SpaceId::from_bytes([0x51; 16]);
pub const OTHER_SPACE: SpaceId = SpaceId::from_bytes([0x52; 16]);

/// The limits of an app, with waits that a test can sit through.
pub const LIMITS: Limits = Limits {
    connect: Duration::from_secs(20),
    // On a busy machine a handshake of a debug build can take longer than the 300 ms of an app, and
    // these tests are not about that.
    next: Duration::from_secs(2),
    answer: Duration::from_secs(20),
    wait: Duration::from_millis(40),
    ..Limits::STANDARD
};

/// Changes one bit in the one file of a folder whose name begins so.
pub fn damage(folder: &Path, name: &str) {
    let mut files = bytes_of_folder(folder);
    files.retain(|file, _| file.starts_with(name));
    assert_eq!(files.len(), 1, "one file of the name {name}");
    for (file, mut bytes) in files {
        *bytes.last_mut().expect("something in it") ^= 1;
        std::fs::write(folder.join(file), bytes).expect("the damage");
    }
}

/// Every file of a folder with its bytes. Two of these are the same when no byte is different.
pub fn bytes_of_folder(path: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(path)
        .expect("the folder")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let name = entry.file_name().into_string().expect("a name");
            // On Windows nobody reads the file whose lock somebody holds. It is always empty.
            let bytes = match name.as_str() {
                "lock" => Vec::new(),
                _ => std::fs::read(entry.path()).expect("a file"),
            };
            (name, bytes)
        })
        .collect()
}
