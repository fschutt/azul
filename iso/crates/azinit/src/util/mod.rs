//! Small helpers shared by init, s3d and azctl: the clock, logging, DNS, the HTTP transport for
//! Turso's Hrana API, safe file access in directories another user owns, hashing, and the few
//! kernel calls rustix has no wrapper for (Linux only).

pub mod budget;
pub mod deadline_io;
pub mod dns;
pub mod durable;
pub mod exclusive;
pub mod http;
pub mod ioclass;
#[cfg(target_os = "linux")]
pub mod line;
pub mod logging;
pub mod logrec;
pub mod native_sockets;
pub mod panics;
pub mod present;
pub mod safe_fs;
/// The log scrubber, shared with the token server and azctl (it moved to azlin-proto, RF10).
pub use azlin_proto::scrub;
pub mod serve;
pub mod sqlite;
pub mod stamp;
#[cfg(target_os = "linux")]
pub mod sys_raw;
pub mod trust;

use std::sync::atomic::{AtomicI64, Ordering};

/// Seconds added to the wall clock, so chaos tests can skew a node's clock. Set at startup from
/// node.toml's dev settings, and changed at runtime by the `/admin/fault` test hook.
static CLOCK_OFFSET: AtomicI64 = AtomicI64::new(0);

pub fn set_clock_offset(secs: i64) {
    CLOCK_OFFSET.store(secs, Ordering::Relaxed);
}

/// The offset [`now`] adds now: node.toml's, or the last one `/admin/fault` set.
pub fn clock_offset() -> i64 {
    CLOCK_OFFSET.load(Ordering::Relaxed)
}

/// Unix seconds, with the dev clock offset applied.
pub fn now() -> i64 {
    azlin_proto::time::unix_now() + CLOCK_OFFSET.load(Ordering::Relaxed)
}

/// Makes aws-lc-rs the process-wide crypto provider for rustls. Called first thing in `main`.
pub fn install_crypto_provider() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

/// The open files a node process may hold (REVIEW27 R05): the shard store keeps up to 64 volume
/// fds and about 3 index fds per disk, and every S3 connection one; the inherited 1024 ran out at
/// about 150 connections. A client of `azlin/1` has one in the door and one in the store, and one more
/// in each for every question that it asks at this moment.
pub const NOFILE: u64 = 262_144;

/// Raises this process's open-file limit toward `want`: as root (init, before its children start)
/// the hard limit too, else the soft limit up to the hard one. macOS refuses a soft limit above
/// its OPEN_MAX (10240), which is tried next. The soft limit now, or why it stayed.
pub fn raise_nofile(want: u64) -> Result<u64, String> {
    use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};
    let had = getrlimit(Resource::Nofile);
    // None is "unlimited"
    if had.current.is_none_or(|c| c >= want) {
        return Ok(had.current.unwrap_or(u64::MAX));
    }
    // root may raise the hard limit too; an unlimited one stays unlimited
    let maximum = had.maximum.map(|h| h.max(want));
    if setrlimit(
        Resource::Nofile,
        Rlimit {
            current: Some(want),
            maximum,
        },
    )
    .is_ok()
    {
        return Ok(want);
    }
    let soft = had.maximum.map_or(want, |h| h.min(want));
    let mut last = String::new();
    for s in [soft, soft.min(10_240)] {
        if had.current.is_some_and(|c| c >= s) {
            break;
        }
        match setrlimit(
            Resource::Nofile,
            Rlimit {
                current: Some(s),
                maximum: had.maximum,
            },
        ) {
            Ok(()) => return Ok(s),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!(
        "the open-file limit stays at {} ({last})",
        had.current
            .map_or("unlimited".to_string(), |c| c.to_string())
    ))
}

pub fn sha256_hex(data: &[u8]) -> String {
    azlin_proto::hex(&azlin_proto::sha256(data))
}

/// MD5 hex and the streaming hasher, from azlin-proto, so the workspace has a single MD5.
#[cfg(feature = "host")]
pub use azlin_proto::s3req::md5_hex;
pub use azlin_proto::s3req::Md5;

/// Human-readable bytes (`1.5 GiB`).
#[cfg(feature = "host")]
pub fn human_bytes(b: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{b} B")
    } else {
        format!("{v:.1} {}", UNITS.get(i).unwrap_or(&"B"))
    }
}

/// `1h 2m` style durations.
#[cfg(feature = "host")]
pub fn human_secs(s: i64) -> String {
    let s = s.max(0);
    if s < 60 {
        return format!("{s}s");
    }
    if s < 3600 {
        return format!("{}m {}s", s / 60, s % 60);
    }
    if s < 86_400 {
        return format!("{}h {}m", s / 3600, (s % 3600) / 60);
    }
    format!("{}d {}h", s / 86_400, (s % 86_400) / 3600)
}

/// A test that needs what this machine lacks - root and a network namespace, the image's
/// `mkfs.xfs`, the `nft` tool - says so on stderr and passes, unless `require` (an
/// `AZLIN_REQUIRE_*` variable) is set: then the skip is a failure. A skip that is silent and can
/// never be turned into a failure is a test that cannot go red; these ran nowhere, because
/// nothing set the variable and the CI job runs as the runner's user (X-DELTA-NODE-INIT-18).
/// The drill that has the kernel, the tool and the binary sets them.
#[cfg(test)]
pub(crate) fn skipped(test: &str, require: &str, why: &str) {
    assert!(
        std::env::var_os(require).is_none(),
        "{test}: {require} is set and the test cannot run here: {why}"
    );
    eprintln!("{test}: SKIPPED ({why}); set {require}=1 to make this a failure");
}

#[cfg(test)]
mod skip_tests {
    /// X-DELTA-NODE-INIT-18: a skip passes unless its variable is set, and then it fails with the
    /// reason.
    #[test]
    fn x_delta_node_init_18_a_skip_is_a_failure_where_the_run_requires_the_test() {
        const VAR: &str = "AZLIN_REQUIRE_TEST_OF_THE_SKIP";
        assert!(
            std::env::var_os(VAR).is_none(),
            "{VAR} is for this test alone"
        );
        super::skipped("a_test", VAR, "no such thing here");
        // set in this process for a moment; no other test reads it
        std::env::set_var(VAR, "1");
        let failed =
            std::panic::catch_unwind(|| super::skipped("a_test", VAR, "no such thing here"));
        std::env::remove_var(VAR);
        let why = failed.expect_err("a required test that cannot run fails");
        let said = why
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| why.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        assert!(
            said.contains(VAR) && said.contains("no such thing here"),
            "{said}"
        );
    }
}

#[cfg(test)]
mod dependency_tests {
    /// Every crate in the node's graph is code that runs as PID 1 or faces the network, and a
    /// declared crate that nothing uses still brings its own dependencies and their advisories
    /// (jsonwebtoken brought rsa). Each dependency the manifest declares is named in the code.
    #[test]
    fn every_dependency_azinit_declares_is_used() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let manifest: toml::Table =
            toml::from_str(&std::fs::read_to_string(dir.join("Cargo.toml")).unwrap()).unwrap();
        let mut src = String::new();
        let mut stack = vec![dir.join("src")];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    src.push_str(&std::fs::read_to_string(&p).unwrap());
                }
            }
        }
        let deps = manifest["dependencies"].as_table().unwrap();
        let unused: Vec<&String> = deps
            .keys()
            .filter(|name| {
                let ident = name.replace('-', "_");
                !src.contains(&format!("{ident}::")) && !src.contains(&format!("use {ident}"))
            })
            .collect();
        assert!(unused.is_empty(), "declared but never used: {unused:?}");
    }
}
