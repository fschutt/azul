#![no_main]
//! The S3 front's small rules on arbitrary input: the credential prefix scope, the presigned-link
//! test of the ban, the digest check, the quota sum, the per-client connection key. None panics, and
//! the scope rule is exactly "starts with the granted prefix".
use std::net::{IpAddr, Ipv6Addr};

use arbitrary::Arbitrary;
use azinit::s3d::s3::{auth, digest_mismatch, limits};
use azlin_proto::raft::QuotaCheck;
use libfuzzer_sys::fuzz_target;

#[derive(Arbitrary, Debug)]
struct Input {
    granted: Option<String>,
    key: String,
    query: String,
    sha: Option<String>,
    md5: Option<String>,
    used: u64,
    incoming: u64,
    quota: i64,
    addr: [u8; 16],
}

fuzz_target!(|i: Input| {
    let granted = i.granted.as_deref();
    let inside = granted.map_or(true, |p| i.key.starts_with(p));
    assert_eq!(auth::key_in_scope(granted, &i.key), inside);
    assert_eq!(auth::prefix_in_scope(granted, &i.key), inside);
    let _ = auth::is_presigned(Some(&i.query));
    let _ = digest_mismatch(
        i.sha.as_deref(),
        i.md5.as_deref(),
        "5d41402abc4b2a76b9719d911017c592",
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
    );
    // a quota below zero is no quota: ByteSize has none, and the check leaves room for nothing
    let quota = azlin_proto::units::ByteSize::from_i64(i.quota);
    let refused = QuotaCheck::of_quota(quota).refuses(i.used, i.incoming, 0);
    if i.quota <= 0 && (i.used > 0 || i.incoming > 0) {
        assert!(refused, "a quota of 0 or less has room for nothing");
    }
    let v6 = IpAddr::V6(Ipv6Addr::from(i.addr));
    assert_eq!(
        limits::client_of(limits::client_of(v6)),
        limits::client_of(v6)
    );
});
