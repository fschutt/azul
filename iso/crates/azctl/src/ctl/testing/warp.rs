//! `azctl test warp --duration 5m` (§16.5): MinIO's `warp` benchmark against the cluster with
//! ctl-minted credentials; results land in `out/warp/` (the weekly job uploads them). Warp must run
//! without errors, and with `--baseline <file>` its total throughput must reach [`FLOOR`] of the
//! median of the last [`KEEP`] passing runs the file holds (the weekly job keeps it in a cache). A
//! passing run is added to the file; a failing one is not, so a regression fails until it is fixed.
//! A file without runs yet only records.

use super::super::build::{cache_dir, out_dir};
use super::super::dev;
use super::Suite;

/// A run below this share of the baseline fails.
pub const FLOOR: f64 = 0.8;
/// The passing runs a baseline file keeps; the baseline is their median.
pub const KEEP: usize = 5;

/// The run's throughput in MiB/s from warp's output: the cluster total when warp prints one (a
/// mixed run), else its first throughput or average line.
pub fn throughput_mib(text: &str) -> Option<f64> {
    let of = |line: &str| -> Option<f64> {
        let words: Vec<&str> = line.split_whitespace().collect();
        words.windows(2).find_map(|w| {
            let scale = match w.get(1)?.trim_end_matches([',', ')']) {
                "KiB/s" => 1.0 / 1024.0,
                "MiB/s" => 1.0,
                "GiB/s" => 1024.0,
                _ => return None,
            };
            let n: f64 = w.first()?.trim_start_matches('(').parse().ok()?;
            Some(n * scale).filter(|v| v.is_finite() && *v >= 0.0)
        })
    };
    let lines = || text.lines();
    lines()
        .filter(|l| l.contains("Total"))
        .find_map(of)
        .or_else(|| lines().filter(|l| l.contains("Throughput")).find_map(of))
        .or_else(|| lines().filter(|l| l.contains("Average")).find_map(of))
}

/// The `measured` rate against the median of `history` (both MiB/s): below [`FLOOR`] of it is a
/// regression. No history passes (the first run records).
pub fn judge(history: &[f64], measured: f64) -> Result<String, String> {
    let mut h: Vec<f64> = history.iter().copied().filter(|v| v.is_finite()).collect();
    if h.is_empty() {
        return Ok(format!("{measured:.1} MiB/s, no baseline yet"));
    }
    h.sort_by(f64::total_cmp);
    let mid = h.len() / 2;
    let median = if h.len().is_multiple_of(2) {
        (h[mid - 1] + h[mid]) / 2.0
    } else {
        h[mid]
    };
    if measured < median * FLOOR {
        Err(format!(
            "{measured:.1} MiB/s is below {:.0}% of the baseline {median:.1} MiB/s (the median of {} runs)",
            FLOOR * 100.0,
            h.len()
        ))
    } else {
        Ok(format!(
            "{measured:.1} MiB/s against the baseline {median:.1} MiB/s"
        ))
    }
}

/// The baseline file's runs (MiB/s); a missing file has none, an unreadable one is an error.
fn read_baseline(path: &std::path::Path) -> Result<Vec<f64>, String> {
    match std::fs::read(path) {
        Ok(b) => {
            serde_json::from_slice(&b).map_err(|e| format!("baseline {}: {e}", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("baseline {}: {e}", path.display())),
    }
}

/// Checks `text`'s throughput against the baseline file and adds it there when it passes.
fn against_baseline(path: &std::path::Path, text: &str) -> Result<String, String> {
    let now = throughput_mib(text).ok_or("no throughput in MiB/s in warp's output")?;
    let mut history = read_baseline(path)?;
    let verdict = judge(&history, now)?;
    history.push(now);
    let skip = history.len().saturating_sub(KEEP);
    history.drain(..skip);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let json = serde_json::to_vec(&history).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| format!("baseline {}: {e}", path.display()))?;
    Ok(verdict)
}

pub async fn run(duration: &str, mode: &str, baseline: Option<&std::path::Path>) -> Suite {
    let mut suite = Suite::new("warp");
    let bin = cache_dir().join("tools").join("bin").join("warp");
    let bin = if bin.exists() {
        bin
    } else {
        std::path::PathBuf::from("warp")
    };
    let d = match dev::load_dev() {
        Ok(d) => d,
        Err(e) => {
            suite
                .run_text("dev environment", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let creds = match dev::dev_creds(&d, &d.test_bucket, "d_warp", azlin_proto::creds::Perms::Rw) {
        Ok(c) => c,
        Err(e) => {
            suite
                .run_text("credentials", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let out = out_dir().unwrap_or_default().join("warp");
    let _ = std::fs::create_dir_all(&out);
    let host = d.endpoint.trim_start_matches("http://").to_string();
    let name = format!("warp-{mode}-{}", azinit::util::now());
    let r = crate::ctx::command(&bin)
        .args([
            mode,
            "--host",
            &host,
            "--access-key",
            &creds.access_key_id,
            "--secret-key",
            creds.secret_access_key.expose(),
            "--bucket",
            &d.test_bucket,
            "--duration",
            duration,
            "--obj.size",
            "1MiB",
            "--concurrent",
            "16",
            "--noclear",
            "--benchdata",
        ])
        .arg(out.join(&name))
        .env("WARP_SESSION_TOKEN", creds.session_token.expose())
        .output();
    match r {
        Ok(o) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            let _ = std::fs::write(out.join(format!("{name}.txt")), &text);
            let throughput = text
                .lines()
                .find(|l| l.contains("Throughput"))
                .unwrap_or("")
                .trim()
                .to_string();
            let errors = text
                .lines()
                .filter(|l| l.to_ascii_lowercase().contains("error"))
                .count();
            suite
                .run_text(&format!("warp {mode} for {duration}"), || async move {
                    if o.status.success() && errors == 0 {
                        let judged = match baseline {
                            Some(path) => format!("; {}", against_baseline(path, &text)?),
                            None => String::new(),
                        };
                        Ok(format!(
                            "{throughput}{judged} ({})",
                            out.join(format!("{name}.txt")).display()
                        ))
                    } else {
                        Err(format!(
                            "exit {}, {errors} error lines; see {}",
                            o.status,
                            out.join(format!("{name}.txt")).display()
                        ))
                    }
                })
                .await;
        }
        Err(e) => {
            suite
                .run_text("warp binary", || async {
                    Err(format!("{e} (azctl build fetch --only warp)"))
                })
                .await
        }
    }
    suite
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TESTREVIEW27 (warp.rs:80): nothing compared the weekly run's throughput with anything. A
    /// run below 80% of the median of the kept runs fails, at the line exactly; a mixed run is
    /// judged by its cluster total.
    #[test]
    fn warp_throughput_within_baseline() {
        let mixed = "Operation: GET, 45%, Concurrency: 16\n * Throughput: 600.00 MiB/s, 60.00 obj/s\n\nCluster Total: 1.20 GiB/s, 122.88 obj/s over 5m0s.\n";
        assert_eq!(throughput_mib(mixed), Some(1228.8));
        assert_eq!(throughput_mib("Throughput 12.5 MiB/s, 3 obj/s"), Some(12.5));
        assert_eq!(throughput_mib("* Average: 512 KiB/s, 1 obj/s"), Some(0.5));
        assert_eq!(throughput_mib("warp: no requests"), None);

        assert!(judge(&[], 1.0).is_ok(), "the first run records");
        let h = [100.0, 90.0, 1000.0, 110.0, 95.0];
        // median 100: 80 passes, 79.9 fails; the outlier 1000 does not lift the line
        assert!(judge(&h, 80.0).is_ok());
        let e = judge(&h, 79.9).unwrap_err();
        assert!(e.contains("below 80%") && e.contains("100.0"), "{e}");
        assert!(
            judge(&[100.0, 200.0], 119.0).is_err(),
            "even: the mean of the middle two"
        );
        assert!(judge(&[100.0, 200.0], 120.0).is_ok());
    }

    /// The file keeps the last five passing runs and never a failing one; a broken file fails.
    #[test]
    fn a_failing_run_is_not_added_to_the_baseline() {
        let dir = std::env::temp_dir().join(format!("warp-baseline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("mixed.json");
        for v in [100, 101, 102, 103, 104, 105] {
            against_baseline(&path, &format!("Cluster Total: {v} MiB/s")).unwrap();
        }
        assert_eq!(
            read_baseline(&path).unwrap(),
            vec![101.0, 102.0, 103.0, 104.0, 105.0]
        );
        assert!(against_baseline(&path, "Cluster Total: 50 MiB/s").is_err());
        assert_eq!(read_baseline(&path).unwrap().len(), 5);
        assert!(!read_baseline(&path).unwrap().contains(&50.0));
        assert!(against_baseline(&path, "no numbers").is_err());
        std::fs::write(&path, b"not json").unwrap();
        assert!(against_baseline(&path, "Cluster Total: 200 MiB/s").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
