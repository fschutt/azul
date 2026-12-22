//! The uploader with the real bucket client (azlin-storage's S3Drive, signed requests) and the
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
    let held = state.lock().unwrap().objects.get(&key).cloned();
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

/// The real client with a key that can only add: a small file in one request, a big one in parts. Nothing is
/// read, nothing unfinished is left, and the acks name the bytes that are in the bucket.
#[test]
fn a_key_that_can_only_add_uploads_small_and_big_files_over_http() {
    let (endpoint, state, _) = serve("d-1234");
    state.lock().unwrap().add_only = true;
    let dir = TestDir::new("loopback-add");
    let paths = Paths {
        link: dir.join("drive.json"),
        spool: dir.join("spool"),
        state: dir.join("state"),
    };
    fs::create_dir_all(&paths.spool).unwrap();
    let link = json!({ "version": 1, "drive": "d_1234", "endpoint": endpoint, "region": "auto", "bucket": "d-1234", "path_style": true,
                       "credentials": { "access_key_id": "ADDKEY", "secret_access_key": "addsecret" } });
    fs::write(&paths.link, link.to_string()).unwrap();
    let files = [("1a".repeat(16), 40_000usize), ("2b".repeat(16), crate::upload::ADD_PART * 2 + 77)];
    for (at, (name, len)) in files.iter().enumerate() {
        let bytes: Vec<u8> = (0..*len).map(|i| (i * 7 + at) as u8).collect();
        fs::write(paths.spool.join(format!("{name}.azx")), bytes).unwrap();
    }
    let mut uploader = Uploader::new(
        paths.clone(),
        Box::new(FixedClock::new(1_765_300_000)),
        Box::new(S3Opener::default()),
    );
    let report = uploader.pass();
    assert_eq!((report.acked, report.errors.len()), (2, 0), "{report:?}");
    let held = state.lock().unwrap();
    for (name, _) in &files {
        let sent = fs::read(paths.spool.join(format!("{name}.azx"))).unwrap();
        assert_eq!(held.objects.get(&object_key(name).unwrap()), Some(&sent));
        let ack = Ack::parse(&fs::read(paths.spool.join(format!("{name}.ack"))).unwrap()).unwrap();
        assert_eq!(ack.sha256, sha256_hex(&sent));
    }
    assert!(held.uploads.is_empty());
    drop(held);
    // the check leaves nothing behind either
    let look = || crate::check::check(&paths, None, 1_765_300_000, Some(&S3Opener::default()));
    let report = look();
    assert_eq!((report.info.last().map(String::as_str), report.exit_code()), (Some("KEY_REACH=drop"), 0), "{report:?}");
    // a bucket whose ETag is no MD5 is refused before the first copy
    state.lock().unwrap().other_etag = true;
    assert_eq!(look().drift, ["etag-unproven"]);
    // a key with every right
    state.lock().unwrap().add_only = false;
    assert_eq!(look().info.last().map(String::as_str), Some("KEY_REACH=wide"));
    let held = state.lock().unwrap();
    assert_eq!((held.objects.len(), held.uploads.len()), (2, 0));
}
