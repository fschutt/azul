//! What makes a harness check able to fail (ARCH27 RF11, class K13): a check passes on what it
//! observed, never on an empty observation, and a scenario judges a fault only once the fault
//! proved it acted. Before, checks passed over no samples (I9), no disks (the clean checks), no
//! answering node (I4), and faults that never touched an I/O (a misspelled key, a rule on an
//! idle connection, a kill without a pid file) let their scenarios pass with nothing injected.

use std::time::Duration;

use azlin_proto::admin_doc::DiskFaultState;
use azlin_proto::errors::AzlinError;
use azlin_proto::outcome::Evidence;
use serde::Serialize;

use super::super::dev::DevNode;
use super::dev_helpers as dh;
use super::Reply;

/// The s3d log of a node in process mode: its stdout and stderr, appended across restarts.
fn log_path(n: &DevNode) -> std::path::PathBuf {
    std::path::Path::new(&n.dir).join("s3d.log")
}

/// The lines of `log` that are panics, by the product's own mark
/// ([`azinit::util::logging::PANIC_MARK`]: the one init classifies as an error line).
pub fn panics_in(log: &str) -> Vec<&str> {
    log.lines()
        .filter(|l| l.contains(azinit::util::logging::PANIC_MARK))
        .collect()
}

/// Where each node's s3d log ends now: what a scenario's lines come after. A node with no log yet
/// has none (`None`): all of its log is the scenario's.
pub fn log_ends(nodes: &[DevNode]) -> Vec<(String, Option<u64>)> {
    nodes
        .iter()
        .map(|n| {
            let len = std::fs::metadata(log_path(n)).ok().map(|m| m.len());
            (n.name.clone(), len)
        })
        .collect()
}

/// The most bytes of one node's log a scan reads.
const LOG_SCAN_MAX: u64 = 256 * 1024 * 1024;

/// The panic lines the nodes' logs gained since `ends` ([`log_ends`]), each with its node. A log
/// that cannot be read is an error, never "no panic": a scan that read nothing found nothing.
///
/// # Errors
///
/// A node's log cannot be opened or read.
pub fn panics_since(
    nodes: &[DevNode],
    ends: &[(String, Option<u64>)],
) -> Result<Vec<String>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut found = Vec::new();
    for n in nodes {
        let from = ends
            .iter()
            .find(|(name, _)| *name == n.name)
            .and_then(|(_, end)| *end)
            // collapse-ok: a node with no log at the mark has all of its log in the scenario
            .unwrap_or(0);
        let path = log_path(n);
        let mut f = std::fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        f.seek(SeekFrom::Start(from))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut text = Vec::new();
        f.take(LOG_SCAN_MAX)
            .read_to_end(&mut text)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        found.extend(
            panics_in(&String::from_utf8_lossy(&text))
                .into_iter()
                .map(|l| format!("{}: {}", n.name, truncate_line(l))),
        );
    }
    Ok(found)
}

fn truncate_line(l: &str) -> String {
    l.chars().take(200).collect()
}

/// The check "no node log shows a panic since the scenario began" (REVIEW28 C3-TS11): a node that
/// panicked and was started again by init passed every scenario, its crash in a log nobody read.
/// Evidence of the logs it read; the panic lines it found are the failure.
///
/// # Errors
///
/// A panic was logged, a log cannot be read, or there is no node.
pub fn no_panic_since(
    nodes: &[DevNode],
    ends: &[(String, Option<u64>)],
) -> Result<Evidence, String> {
    let found = panics_since(nodes, ends)?;
    if !found.is_empty() {
        return Err(format!(
            "{} panic(s) in the nodes' logs since the scenario began: {}",
            found.len(),
            found
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(" | ")
        ));
    }
    Evidence::looked(nodes.len(), "node logs", "no line carries a panic")
}

/// The Ok of a check that saw `n` things of `what` (with `detail`); an Err when it saw none: a
/// check that looked at nothing proves nothing.
pub fn seen(n: usize, what: &str, detail: impl std::fmt::Display) -> Result<String, String> {
    if n == 0 {
        Err(format!(
            "nothing observed: no {what} (a check over nothing proves nothing): {detail}"
        ))
    } else {
        Ok(format!("{n} {what}: {detail}"))
    }
}

/// Whether a request ended in a RESET: the connection was reset or closed under it (or its body
/// was cut short). It is the shape a clean refusal takes when the front answers a PUT early and
/// closes a connection whose body it will not read to the end (`s3/linger.rs` reads at most 16 MiB
/// of a refused body), so a scenario may read it as one. A timeout, a refused connection and every
/// other failure are NOT a refusal: nothing was answered, the store's logic may never have run, and
/// a PUT that hung is a defect, not a "clean" no (REVIEW28 X-AR6-39b05f6e-1: every transport error
/// of the paced PUT was read as "the v1 store refused the PUT cleanly"). Sorted by the error's
/// types, never by its text.
pub fn is_reset(e: &anyhow::Error) -> bool {
    use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, UnexpectedEof};
    for cause in e.chain() {
        if let Some(re) = cause.downcast_ref::<reqwest::Error>() {
            if re.is_timeout() || re.is_connect() {
                return false;
            }
        }
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            return matches!(
                io.kind(),
                ConnectionReset | ConnectionAborted | BrokenPipe | UnexpectedEof
            );
        }
    }
    false
}

/// What a refusal says: its status AND its code (ARCH28 RF15 step 3, class K30). "Some error"
/// is not a refusal a check can name: a request that failed for another reason (a typo in the
/// key, a timeout, a node that is down) is `is_err()` and `!= 200` too, and a check that accepts
/// it vouches for a refusal that never happened. There is no variant for "any error".
///
/// No scenario names a refusal this way yet (B30-ORACLES-A and -B replace the accept-all
/// refusals), so the library build has no caller; the tests have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub enum Refusal {
    /// A refusal the contract names: the status and S3 code the contract gives it
    /// (`AzlinError::s3`), and the code itself in `x-azlin-error`. A HEAD's answer has no body to
    /// carry the S3 code, so for it the status and the header decide.
    Azlin(AzlinError),
    /// A plain S3 refusal: its status and the `<Code>` of its XML body (a HEAD has none: name the
    /// contract's code with [`Refusal::Azlin`] instead).
    S3 { status: u16, code: &'static str },
}

/// The evidence that `r` is the refusal `want`: one refusal looked at, with its status and code.
/// Any other answer - a success, another status, another code, an answer without a code - is an
/// `Err` that says what came instead.
///
/// # Errors
///
/// `r` is not the refusal `want` names.
#[cfg_attr(not(test), allow(dead_code))]
pub fn expect_refused(r: &Reply, want: Refusal) -> Result<Evidence, String> {
    let (status, headers, body) = r;
    let xml = String::from_utf8_lossy(body);
    let code = azlin_proto::s3req::parse_error(&xml).code;
    let named = super::header(headers, "x-azlin-error");
    let said = format!(
        "{status} {}{}",
        if code.is_empty() {
            "(no S3 code)"
        } else {
            &code
        },
        named.map_or_else(String::new, |n| format!(", x-azlin-error: {n}"))
    );
    match want {
        Refusal::S3 {
            status: want_status,
            code: want_code,
        } => {
            if *status == want_status && code == want_code {
                Evidence::looked(1, "refusals", format!("refused {want_status} {want_code}"))
            } else {
                Err(format!(
                    "expected the refusal {want_status} {want_code}, got {said}"
                ))
            }
        }
        Refusal::Azlin(e) => {
            let (want_status, want_code) = e.s3();
            let header = named == Some(e.as_str());
            // a body, when there is one, carries the contract's S3 code
            let body_ok = body.is_empty() || code == want_code;
            if *status == want_status && header && body_ok {
                Evidence::looked(
                    1,
                    "refusals",
                    format!("refused {want_status} {} ({want_code})", e.as_str()),
                )
            } else {
                Err(format!(
                    "expected the refusal {} ({want_status} {want_code}), got {said}",
                    e.as_str()
                ))
            }
        }
    }
}

/// Why a check may stay unrun without failing the run (X-AR3-NE2): the closed list. Each names why
/// the scenario cannot run in that environment by design. The call site that skips or holds a
/// scenario names the reason ([`super::Suite::skip_for`], [`super::Suite::pending_for`]); a check
/// that did not run for any other reason fails the run, whatever its sentence says. This was a list
/// of phrases matched with `contains` against the free text of the reason, so a sentence that
/// carried one by chance ("the stage failed before it, which needs Linux") was allowed. The list
/// is pinned by `unrun_golden.txt`: a new reason is a change of that file, and a commit that
/// changes it carries a `Pin-Change:` trailer (AR6 G15, G7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unrun {
    /// A VM run cannot reach into the guest (its files, its process, the host's fake resolver).
    VmMode,
    /// The limit is a Linux kernel feature (prlimit, tmpfs inodes, cgroups).
    NeedsLinux,
    /// The limit is a Unix one.
    UnixOnly,
    /// A stage with one server has no second node to agree with.
    OneNode,
    /// Client-side coding (mode (a), phase P7) is not built.
    ModeA,
    /// A known open bug holds its regression scenario (`OPEN`, iso/docs/REVIEW27-TESTS.md).
    OpenReview27,
}

impl Unrun {
    /// Every reason, in the order of the golden file.
    #[cfg(test)]
    pub const ALL: [Unrun; 6] = [
        Unrun::VmMode,
        Unrun::NeedsLinux,
        Unrun::UnixOnly,
        Unrun::OneNode,
        Unrun::ModeA,
        Unrun::OpenReview27,
    ];

    /// The reason's name, as the golden file and a check's JSON carry it.
    #[cfg(test)]
    pub fn id(self) -> &'static str {
        match self {
            Unrun::VmMode => "vm_mode",
            Unrun::NeedsLinux => "needs_linux",
            Unrun::UnixOnly => "unix_only",
            Unrun::OneNode => "one_node",
            Unrun::ModeA => "mode_a",
            Unrun::OpenReview27 => "open_review27",
        }
    }

    /// Why the scenario may stay unrun there, by design (what a run prints beside it).
    pub fn why(self) -> &'static str {
        match self {
            Unrun::VmMode => "a VM run cannot reach into the guest (its files, its process, the host's fake resolver); the process run covers the scenario",
            Unrun::NeedsLinux => "the limit is a Linux kernel feature (prlimit, tmpfs inodes, cgroups); the Linux chaos round covers the scenario",
            Unrun::UnixOnly => "the limit is a Unix one; the Unix runs cover the scenario",
            Unrun::OneNode => "a stage with one server has no second node to agree with; the stages with more cover it",
            Unrun::ModeA => "client-side coding (mode (a), phase P7) is not built: its scenarios wait for it",
            Unrun::OpenReview27 => "a known open bug holds its regression scenario (iso/docs/REVIEW27-TESTS.md)",
        }
    }

    /// The golden file's text: one line per reason, its id and its words, a tab between.
    #[cfg(test)]
    fn golden() -> String {
        Unrun::ALL
            .iter()
            .map(|u| format!("{}\t{}\n", u.id(), u.why()))
            .collect()
    }
}

/// The disk fault on `label` as the node's `fault_state` reports it; an error when the node does
/// not answer or reports no fault on that disk.
pub async fn disk_fault_state(n: &DevNode, label: &str) -> Result<DiskFaultState, String> {
    let st = dh::node_status(n).await?;
    st.fault_state
        .disks
        .get(label)
        .cloned()
        .ok_or_else(|| format!("{}: no fault set on {label}", n.name))
}

/// Waits until the fault set on each disk of `labels` acted on at least one I/O (its `hits`), at
/// most `limit`: the proof that the scenario injected what it says before it judges what the
/// node did. The load the scenario runs is what drives the I/O.
pub async fn disk_faults_fired(
    n: &DevNode,
    labels: &[String],
    limit: Duration,
) -> Result<String, String> {
    if labels.is_empty() {
        return Err("no disk was given a fault".into());
    }
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        let mut idle = Vec::new();
        let mut fired = Vec::new();
        for label in labels {
            match disk_fault_state(n, label).await {
                Ok(f) if f.hits > 0 => fired.push(format!("{label}: {} hits", f.hits)),
                Ok(_) => idle.push(format!("{label}: no I/O changed yet")),
                Err(e) => idle.push(e),
            }
        }
        if idle.is_empty() {
            return Ok(fired.join(", "));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "the fault never acted within {} s: {}",
                limit.as_secs(),
                idle.join("; ")
            ));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Waits until the fault proxy's rule on each of `ports` acted on a connection or transfer, at
/// most `limit`: the proof that a network fault reached the cluster's traffic.
pub async fn proxy_rules_fired(
    proxy: &dh::Proxy,
    ports: &[u16],
    limit: Duration,
) -> Result<String, String> {
    if ports.is_empty() {
        return Err("no proxied port was given a rule".into());
    }
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        let st = proxy.status().await?;
        let idle: Vec<u16> = ports
            .iter()
            .copied()
            // collapse-ok: a port without a hit entry has not been acted on, which is what 0 hits
            // says: the wait goes on until the deadline and then fails
            .filter(|p| st.hits.get(p).copied().unwrap_or(0) == 0)
            .collect();
        if idle.is_empty() {
            let hits: u64 = ports.iter().filter_map(|p| st.hits.get(p)).sum();
            return Ok(format!("{hits} hits over {} ports", ports.len()));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "the proxy's rule never acted on ports {idle:?} within {} s",
                limit.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// REVIEW28 C3-TS11: the nodes' logs are scanned for panics since the scenario began: a line
    /// the default panic hook wrote after the mark fails the check naming its node; one from before
    /// the mark (an earlier scenario's) and a log without any pass; a log that cannot be read is
    /// an error, never "no panic"; no node at all looked at nothing.
    #[test]
    fn c3_ts11_a_panic_in_a_nodes_log_since_the_scenario_began_fails_the_check() {
        let dir = tempfile::tempdir().unwrap();
        let node = |name: &str| {
            let d = dir.path().join(name);
            std::fs::create_dir_all(&d).unwrap();
            DevNode {
                name: name.into(),
                dir: d.to_string_lossy().to_string(),
                ..DevNode::default()
            }
        };
        let (n1, n2) = (node("n1"), node("n2"));
        let panic = "thread 'tokio-runtime-worker' panicked at src/s3d/mod.rs:10:5:";
        std::fs::write(
            log_path(&n1),
            format!("2026-11-14T00:00:00Z INFO  [n1] up\n{panic}\nboom\n"),
        )
        .unwrap();
        std::fs::write(log_path(&n2), "2026-11-14T00:00:00Z INFO  [n2] up\n").unwrap();
        let nodes = [n1.clone(), n2.clone()];
        // the mark is taken after n1's old panic: an earlier scenario's panic is not this one's
        let ends = log_ends(&nodes);
        assert!(ends.iter().all(|(_, end)| end.is_some()));
        let ok = no_panic_since(&nodes, &ends).expect("nothing new in either log");
        assert_eq!((ok.seen(), ok.of()), (2, "node logs"));
        // a panic after the mark fails, naming the node and carrying the line
        let mut log = std::fs::OpenOptions::new()
            .append(true)
            .open(log_path(&n2))
            .unwrap();
        std::io::Write::write_all(&mut log, format!("{panic}\nthe message\n").as_bytes()).unwrap();
        let err = no_panic_since(&nodes, &ends).unwrap_err();
        assert!(
            err.contains("1 panic(s)") && err.contains("n2:") && err.contains(panic),
            "{err}"
        );
        // a node with no log at the mark has all of its log in the scenario
        let n3 = node("n3");
        let none = log_ends(std::slice::from_ref(&n3));
        assert_eq!(none, vec![("n3".to_string(), None)]);
        std::fs::write(log_path(&n3), format!("{panic}\n")).unwrap();
        assert!(no_panic_since(std::slice::from_ref(&n3), &none).is_err());
        // an unreadable log is an error, no panic found
        let n4 = node("n4");
        let err = no_panic_since(std::slice::from_ref(&n4), &[]).unwrap_err();
        assert!(err.contains("s3d.log"), "{err}");
        // no node: nothing looked at
        assert!(no_panic_since(&[], &[]).is_err());
        // the mark is the product's: a line init calls an error
        assert_eq!(panics_in(&format!("a\n{panic}\nb")), vec![panic]);
    }

    /// REVIEW28 X-AR6-39b05f6e-1: only a RESET reads as a refusal that reached the client as a
    /// reset; a timeout, a refused connection, any other failure or an error with no cause of a
    /// kind is not a refusal. The planted faults: a PUT that hung (a real client timeout against a
    /// listener that never answers), a refused connection, a plain error.
    #[tokio::test]
    async fn x_ar6_39b05f6e_1_a_transport_error_is_not_a_refusal_unless_it_is_a_reset() {
        use std::io::{Error, ErrorKind};
        let io = |kind| anyhow::Error::new(Error::new(kind, "x"));
        for kind in [
            ErrorKind::ConnectionReset,
            ErrorKind::ConnectionAborted,
            ErrorKind::BrokenPipe,
            ErrorKind::UnexpectedEof,
        ] {
            assert!(is_reset(&io(kind)), "{kind:?} is the connection going away");
        }
        for kind in [
            ErrorKind::TimedOut,
            ErrorKind::ConnectionRefused,
            ErrorKind::NotFound,
            ErrorKind::PermissionDenied,
        ] {
            assert!(!is_reset(&io(kind)), "{kind:?} is no refusal");
        }
        // a cause that is a reset, under context
        assert!(is_reset(
            &io(ErrorKind::ConnectionReset).context("PUT chaos/big.bin")
        ));
        assert!(!is_reset(&anyhow::anyhow!("something broke")));
        // a real client timeout: nothing answers
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/k", silent.local_addr().unwrap());
        let held = tokio::spawn(async move {
            let (conn, _) = silent.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
            drop(conn);
        });
        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(200))
            .build()
            .unwrap();
        let hung = client.get(&url).send().await.unwrap_err();
        assert!(hung.is_timeout());
        assert!(
            !is_reset(&anyhow::Error::new(hung)),
            "a hung PUT is not a refusal"
        );
        held.abort();
        // a refused connection: nothing listens on port 1
        let refused = client.get("http://127.0.0.1:1/k").send().await.unwrap_err();
        assert!(
            !is_reset(&anyhow::Error::new(refused)),
            "no connection is no refusal"
        );
    }

    /// ARCH27 RF11: an empty observation fails, any other passes with its count.
    #[test]
    fn rf11_a_check_over_nothing_fails() {
        assert!(seen(0, "samples", "").is_err());
        assert_eq!(seen(2, "samples", "max 3"), Ok("2 samples: max 3".into()));
    }

    fn reply(status: u16, headers: &[(&str, &str)], body: &str) -> Reply {
        (
            status,
            headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            body.as_bytes().to_vec(),
        )
    }

    const DENIED: &str =
        "<Error><Code>AccessDenied</Code><Message>no</Message><RequestId>n1-1</RequestId></Error>";

    /// RF15 step 3 (ARCH28): a refusal is its status AND its code. A success, another status, the
    /// right status with another code, an answer with no code at all, and a transport-level
    /// failure that carries a status nobody sent are not the refusal the check names.
    #[test]
    fn rf15_a_refusal_is_its_status_and_its_code_and_any_error_is_none() {
        let want = Refusal::S3 {
            status: 403,
            code: "AccessDenied",
        };
        let ok = expect_refused(&reply(403, &[], DENIED), want).unwrap();
        assert_eq!((ok.seen(), ok.of()), (1, "refusals"));
        assert_eq!(ok.detail(), "refused 403 AccessDenied");
        for (r, said) in [
            (reply(200, &[], ""), "got 200 (no S3 code)"),
            (reply(404, &[], DENIED), "got 404 AccessDenied"),
            (
                reply(403, &[], "<Error><Code>SlowDown</Code></Error>"),
                "got 403 SlowDown",
            ),
            (reply(403, &[], ""), "got 403 (no S3 code)"),
            (reply(502, &[], "bad gateway"), "got 502 (no S3 code)"),
        ] {
            let err = expect_refused(&r, want).unwrap_err();
            assert!(
                err.starts_with("expected the refusal 403 AccessDenied") && err.ends_with(said),
                "{err}"
            );
        }
    }

    /// The contract's refusals are named by the contract: its status, its S3 code, and the code in
    /// `x-azlin-error`. A HEAD has no body, so the header and the status decide; a body that
    /// carries another S3 code, or a header that names another error, is not the refusal.
    #[test]
    fn rf15_a_contract_refusal_needs_its_status_its_header_and_its_body_code() {
        let e = AzlinError::MapStale;
        let (status, s3) = e.s3();
        let body = format!("<Error><Code>{s3}</Code><Message>m</Message></Error>");
        let named = [("X-Azlin-Error", e.as_str())];
        // with a body, and a HEAD's without one
        let with_body = expect_refused(&reply(status, &named, &body), Refusal::Azlin(e)).unwrap();
        assert_eq!(
            with_body.detail(),
            format!("refused {status} {} ({s3})", e.as_str())
        );
        assert!(expect_refused(&reply(status, &named, ""), Refusal::Azlin(e)).is_ok());
        // the header is missing, or names another error, or the status or the body's code differ
        let other = AzlinError::QuotaExceeded;
        assert_ne!(other.as_str(), e.as_str());
        for r in [
            reply(status, &[], &body),
            reply(status, &[("x-azlin-error", other.as_str())], &body),
            reply(200, &named, &body),
            reply(status, &named, DENIED),
        ] {
            let err = expect_refused(&r, Refusal::Azlin(e)).unwrap_err();
            assert!(
                err.starts_with(&format!("expected the refusal {}", e.as_str())),
                "{err}"
            );
        }
    }

    /// X-AR3-NE2, AR6 G15 (with G7): the reasons a check may stay unrun are this file, which a test
    /// compares with the enum. `UPDATE_PINS=1` writes it; a commit that changes it needs a
    /// `Pin-Change: <why nothing else moved>` trailer (`g7_no_commit_moved_a_pin_without_a_reason`
    /// reads a file named `*golden*.txt` as a pin), so a reason is not added to turn a red into a
    /// pass without a sentence that says why.
    #[test]
    fn rf12_pin_unrun_reasons() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/ctl/testing/unrun_golden.txt");
        azlin_proto::pins::file(&path, &Unrun::golden());
    }

    /// The list is closed and has no twin: every variant is listed once, with an id of its own and
    /// words. (The match makes a new variant a compile error here: list it in `Unrun::ALL`.)
    #[test]
    fn x_ar3_ne2_every_unrun_reason_is_listed_once_with_its_words() {
        fn index(u: Unrun) -> usize {
            match u {
                Unrun::VmMode => 0,
                Unrun::NeedsLinux => 1,
                Unrun::UnixOnly => 2,
                Unrun::OneNode => 3,
                Unrun::ModeA => 4,
                Unrun::OpenReview27 => 5,
            }
        }
        for (at, u) in Unrun::ALL.iter().enumerate() {
            assert_eq!(index(*u), at, "{u:?} is listed at its place");
            assert!(u.why().len() > 20, "{u:?}: words");
            // the id is what a check's JSON carries
            assert_eq!(serde_json::to_value(u).unwrap(), serde_json::json!(u.id()));
        }
        let mut ids: Vec<&str> = Unrun::ALL.iter().map(|u| u.id()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), Unrun::ALL.len(), "an id twice");
    }
}
