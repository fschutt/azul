use std::fs;

use super::*;
use crate::job::{Spec, Store};
use crate::mesh::net::scratch;

#[cfg(unix)]
#[test]
fn a_link_in_the_work_folder_is_named_in_the_log_and_its_target_stays_out_of_the_out_folder() {
    let keep1 = scratch("remote-copy-store");
    let store = Store::open_at(keep1.join("store")).unwrap();
    let job = store.create(&Spec::default()).unwrap();
    let kept = scratch("remote-copy-secret");
    let secret = kept.join("key");
    fs::write(&secret, "the bytes of a file of this machine").unwrap();
    fs::write(job.work().join("result.txt"), "the output").unwrap();
    std::os::unix::fs::symlink(&secret, job.work().join("door")).unwrap();
    let out = scratch("remote-copy-out");
    copy_out(&job, &out, &["result.txt".to_string(), "door".to_string()]);
    assert_eq!(fs::read_to_string(out.join("result.txt")).unwrap(), "the output");
    assert!(fs::symlink_metadata(out.join("door")).is_err(), "the link and the bytes behind it stay out of the out folder");
    let log = fs::read_to_string(job.log_path()).unwrap();
    assert!(log.contains("door: a link stays in the work folder"), "{log}");
}

#[test]
fn a_file_that_is_gone_from_the_work_folder_is_named_in_the_log() {
    let keep2 = scratch("remote-gone-store");
    let store = Store::open_at(keep2.join("store")).unwrap();
    let job = store.create(&Spec::default()).unwrap();
    let out = scratch("remote-gone-out");
    copy_out(&job, &out, &["missing.txt".to_string()]);
    let log = fs::read_to_string(job.log_path()).unwrap();
    assert!(log.contains("missing.txt:"), "{log}");
    assert!(!out.join("missing.txt").exists());
}
