//! The bucket of the tools.

use serde_json::json;

use crate::{
    link::DriveLink,
    testdir::TestDir,
    upload::{Opener, S3Opener},
};

const T0: u64 = 1_765_300_000;

fn link_json(endpoint: &str) -> String {
    json!({
        "version": 1, "drive": "d_1234", "endpoint": endpoint, "region": "auto", "bucket": "d-1234", "path_style": true,
        "credentials": { "access_key_id": "AKID1", "secret_access_key": "secret" },
    })
    .to_string()
}

/// While the person's list of blocked authorities cannot be read every connection is refused here: the storage is not down.
#[test]
fn a_list_that_cannot_be_read_has_its_own_code() {
    azlin_trust::testing::follows_the_shared_config(module_path!(), "a_list_that_cannot_be_read_has_its_own_code", || {
        let dir = TestDir::new("upload-trust");
        let open = |endpoint: &str| {
            let link = DriveLink::parse(link_json(endpoint).as_bytes()).unwrap();
            let (credentials, _) = link.credentials(T0).unwrap();
            S3Opener::default().open(&link, credentials, &dir.join("resume")).err()
        };
        assert_eq!(open("http://127.0.0.1:9000"), None, "without TLS nobody has to be believed");
        match open("https://storage.example.org") {
            None => true,
            Some(code) => {
                assert_eq!(code, "trust-unreadable");
                false
            }
        }
    });
}
