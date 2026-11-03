//! What makes a harness check able to fail (ARCH27 RF11, class K13): a check passes on what it
//! observed, never on an empty observation, and a scenario judges a fault only once the fault
//! proved it acted. Before, checks passed over no samples (I9), no disks (the clean checks), no
//! answering node (I4), and faults that never touched an I/O (a misspelled key, a rule on an
//! idle connection, a kill without a pid file) let their scenarios pass with nothing injected.

use std::time::Duration;

use azlin_proto::admin_doc::DiskFaultState;

use super::super::dev::DevNode;
use super::dev_helpers as dh;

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

/// The reasons a check may stay unrun without failing the run, by a phrase its reason carries:
/// each names why the scenario cannot run in that environment by design. Anything else that did
/// not run fails the run, so a new reason has to be added here, in review.
pub const ALLOWED_UNRUN: &[(&str, &str)] = &[
    (
        "skipped in VM mode",
        "a VM run cannot reach into the guest (its files, its process, the host's fake resolver); the process run covers the scenario",
    ),
    (
        "needs Linux",
        "the limit is a Linux kernel feature (prlimit, tmpfs inodes, cgroups); the Linux chaos round covers the scenario",
    ),
    (
        "on Unix only",
        "the limit is a Unix one; the Unix runs cover the scenario",
    ),
    (
        "one node: nothing to compare",
        "a stage with one server has no second node to agree with; the stages with more cover it",
    ),
    (
        "mode_a (P7 mode (a))",
        "client-side coding (mode (a), phase P7) is not built: its scenarios wait for it",
    ),
    (
        "open REVIEW27 finding",
        "a known open bug holds its regression scenario (iso/docs/REVIEW27-TESTS.md)",
    ),
];

/// Why a check that did not run (its `detail`) is allowed to; None when it is not. A pending
/// scenario that needs several things (`needs a, b`) is allowed only when each of them is: mode
/// (a) and a stage that was not reached is a failure.
pub fn allowed_unrun(detail: &str) -> Option<&'static str> {
    let why = |item: &str| {
        ALLOWED_UNRUN
            .iter()
            .find(|(phrase, _)| item.contains(phrase))
            .map(|(_, why)| *why)
    };
    match detail.split_once("needs ") {
        Some((_, list)) => {
            // each item with its `needs `, which a phrase may carry ("needs Linux": the split
            // took it off, so a Linux-only skip on macOS failed its run; TESTROUND28 fd-cap)
            let mut whys = list.split(", ").map(|item| why(&format!("needs {item}")));
            let first = whys.next().flatten()?;
            whys.all(|w| w.is_some()).then_some(first)
        }
        None => why(detail),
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

    /// ARCH27 RF11: an empty observation fails, any other passes with its count.
    #[test]
    fn rf11_a_check_over_nothing_fails() {
        assert!(seen(0, "samples", "").is_err());
        assert_eq!(seen(2, "samples", "max 3"), Ok("2 samples: max 3".into()));
    }

    /// ARCH27 RF11: a check that did not run fails the run unless its reason is allowed by
    /// design; a stage that was not reached is not such a reason.
    #[test]
    fn rf11_only_a_known_reason_lets_a_check_stay_unrun() {
        let vm = "skipped in VM mode (the files live inside the guest)";
        assert!(allowed_unrun(vm).is_some());
        assert!(allowed_unrun("pending: needs mode_a (P7 mode (a))").is_some());
        assert!(
            allowed_unrun("pending: needs mode_a (P7 mode (a)), gc (P6 garbage)").is_none(),
            "mode (a) and an unbuilt phase"
        );
        assert!(allowed_unrun("pending: open REVIEW27 finding: the R07 fix (x, y)").is_some());
        assert!(allowed_unrun("pending: needs a stage 1' environment (3 servers)").is_none());
        assert!(allowed_unrun("pending: needs gc (P6 garbage)").is_none());
        // the skips of fd-cap, meta-ssd-inodes and memory-pressure on macOS (TESTROUND28)
        for linux in [
            "skipped: prlimit needs Linux (the VM drill covers memory caps)",
            "skipped: an inode limit needs Linux (tmpfs nr_inodes; CI's chaos round runs it)",
            "skipped: a memory cap on a running process needs Linux cgroups (CI's chaos round runs it)",
        ] {
            assert!(allowed_unrun(linux).is_some(), "{linux}");
        }
        assert!(allowed_unrun("skipped").is_none(), "no reason, no pass");
    }
}
