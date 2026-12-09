//! The uploader with the real bucket client (azul-storage's S3Drive, signed requests) and the
//! real HTTP client against a bucket on a loopback port.

use std::fs;

use azlin_drop::handover::{object_key, sha256_hex, Ack};
use serde_json::json;

use crate::{
    s3_stub::serve,
    testdir::TestDir,
    time::FixedClock,
    upload::{Paths, S3Opener, Uploader},
};

#[test]
fn a_file_goes_to_a_bucket_over_http_is_read_back_by_range_and_acked() {
    let (endpoint, state, _) = serve("d-1234");
    let dir = TestDir::new("loopback");
    let paths = Paths {
        link: dir.join("drive.json"),
        spool: dir.join("spool"),
        state: dir.join("state"),
    };
    fs::create_dir_all(&paths.spool).unwrap();
    let link = json!({ "version": 1, "drive": "d_1234", "endpoint": endpoint, "region": "auto", "bucket": "d-1234", "path_style": true,
                       "credentials": { "access_key_id": "LOOPKEY", "secret_access_key": "loopsecret" } });
    fs::write(&paths.link, link.to_string()).unwrap();
    let name = "5a".repeat(16);
    let bytes: Vec<u8> = (0..70_000u32).map(|i| (i * 13) as u8).collect();
    fs::write(paths.spool.join(format!("{name}.azx")), &bytes).unwrap();
    let mut uploader = Uploader::new(
        paths.clone(),
        Box::new(FixedClock::new(1_765_300_000)),
        Box::new(S3Opener::default()),
    );
    let report = uploader.pass();
    assert_eq!(
        (report.acked, report.errors.clone()),
        (1, Vec::<String>::new()),
        "{report:?}"
    );
    let key = object_key(&name).unwrap();
    let held = state
        .lock()
        .unwrap()
        .objects
        .get(&format!("{key}"))
        .cloned();
    assert_eq!(held, Some(bytes.clone()), "the bucket holds the file");
    let ack = Ack::parse(&fs::read(paths.spool.join(format!("{name}.ack"))).unwrap()).unwrap();
    assert_eq!((ack.size, ack.sha256), (70_000, sha256_hex(&bytes)));
    let seen = state.lock().unwrap();
    assert_eq!(
        seen.last_key, "LOOPKEY",
        "the request was signed with the key of the link"
    );
    assert!(
        seen.log.iter().any(|l| l.starts_with("PUT "))
            && seen.log.iter().any(|l| l.starts_with("HEAD "))
            && seen.log.iter().any(|l| l.starts_with("GET ")),
        "{:?}",
        seen.log
    );
}

#[test]
fn a_bucket_that_answers_503_is_down_and_the_next_pass_after_it_recovers_goes_through() {
    let (endpoint, state, _) = serve("d-1");
    let dir = TestDir::new("loopback-down");
    let paths = Paths {
        link: dir.join("drive.json"),
        spool: dir.join("spool"),
        state: dir.join("state"),
    };
    fs::create_dir_all(&paths.spool).unwrap();
    let link = json!({ "version": 1, "endpoint": endpoint, "bucket": "d-1", "credentials": { "access_key_id": "K", "secret_access_key": "s" } });
    fs::write(&paths.link, link.to_string()).unwrap();
    fs::write(
        paths.spool.join(format!("{}.azx", "6b".repeat(16))),
        vec![1u8; 2000],
    )
    .unwrap();
    let mut uploader = Uploader::new(
        paths,
        Box::new(FixedClock::new(1_765_300_000)),
        Box::new(S3Opener::default()),
    );
    state.lock().unwrap().down = true;
    let report = uploader.pass();
    assert!(report.down, "{report:?}");
    state.lock().unwrap().down = false;
    assert_eq!(uploader.pass().acked, 1);
}
