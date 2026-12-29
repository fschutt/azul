//! What the tests of the client share: a storage, a person with a device, and the program that a
//! device runs on top of the client.
#![allow(dead_code)] // Each test file uses a part of it.

pub mod device;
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
    answer: Duration::from_secs(20),
    wait: Duration::from_millis(40),
    ..Limits::STANDARD
};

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
