//! `azctl test warp --duration 5m` (§16.5): MinIO's `warp` benchmark against the cluster with
//! ctl-minted credentials; results land in `out/warp/` (the weekly job uploads them). A regression is
//! judged by reading the numbers; the check here is that warp ran and reported no errors.

use std::process::Command;

use super::super::build::{cache_dir, out_dir};
use super::super::dev;
use super::Suite;

pub async fn run(duration: &str, mode: &str) -> Suite {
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
                .run("dev environment", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let creds = match dev::dev_creds(&d, &d.test_bucket, "d_warp", azlin_proto::creds::Perms::Rw) {
        Ok(c) => c,
        Err(e) => {
            suite
                .run("credentials", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let out = out_dir().unwrap_or_default().join("warp");
    let _ = std::fs::create_dir_all(&out);
    let host = d.endpoint.trim_start_matches("http://").to_string();
    let name = format!("warp-{mode}-{}", azinit::util::now());
    let r = Command::new(&bin)
        .args([
            mode,
            "--host",
            &host,
            "--access-key",
            &creds.access_key_id,
            "--secret-key",
            &creds.secret_access_key,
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
        .env("WARP_SESSION_TOKEN", &creds.session_token)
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
                .run(&format!("warp {mode} for {duration}"), || async move {
                    if o.status.success() && errors == 0 {
                        Ok(format!(
                            "{throughput} ({})",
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
                .run("warp binary", || async {
                    Err(format!("{e} (azctl build fetch --only warp)"))
                })
                .await
        }
    }
    suite
}
