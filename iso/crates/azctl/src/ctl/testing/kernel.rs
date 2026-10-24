//! `azctl test kernel [--target all]` (§16.2): boot every built kernel target in QEMU with a throwaway
//! `node.toml` in fw_cfg and one blank data disk, wait for `/health` on the admin port (init mounted the
//! disk, configured DHCP and started s3d), check the image size and the built config against the
//! fragments, then press the power button (`system_powerdown`) and expect a clean exit.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::super::build::{iso_dir, out_dir};
pub use super::super::vm::Target;
use super::super::vm::{self, VmSpec};
use super::Suite;

const ADMIN_PORT: u16 = 9199;
const IMAGE_LIMIT: u64 = 15 * 1024 * 1024;

fn expect(cond: bool, msg: String) -> Result<String, String> {
    if cond {
        Ok(msg)
    } else {
        Err(msg)
    }
}

/// The options of the target's kernel as build.sh merges its fragments: the common one, then the
/// target's, where a later value of an option replaces an earlier one (as Kconfig takes them).
/// In the order each option first appears.
pub fn merged_options(common: &str, target: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in common.lines().chain(target.lines()) {
        let line = line.trim();
        if !line.starts_with("CONFIG_") {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        match out.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = val.to_string(),
            None => out.push((key.to_string(), val.to_string())),
        }
    }
    out
}

/// Every `CONFIG_X=y` of the fragments must be in the built config (`out/<target>.config`).
pub fn check_config(target: &Target) -> Result<String, String> {
    let iso = iso_dir().map_err(|e| e.to_string())?;
    let built = std::fs::read_to_string(
        out_dir()
            .map_err(|e| e.to_string())?
            .join(format!("{}.config", target.name())),
    )
    .map_err(|e| {
        format!(
            "no built config for {}: {e} (build.sh writes out/<target>.config)",
            target.name()
        )
    })?;
    let read = |frag: &str| {
        std::fs::read_to_string(iso.join("kernel").join(frag)).map_err(|e| format!("{frag}: {e}"))
    };
    let common = read("common.config")?;
    let own = read(&format!("{}.config", target.name()))?;
    let mut missing = Vec::new();
    let mut checked = 0;
    for (key, val) in merged_options(&common, &own) {
        checked += 1;
        if val == "n" {
            if built
                .lines()
                .any(|l| l == format!("{key}=y") || l == format!("{key}=m"))
            {
                missing.push(format!("{key}={val} (built =y)"));
            }
        } else if !built.lines().any(|l| l.starts_with(&format!("{key}="))) {
            missing.push(format!("{key}={val}"));
        }
    }
    expect(
        missing.is_empty(),
        if missing.is_empty() {
            format!("{checked} options as specified")
        } else {
            format!("not as specified: {}", missing.join(", "))
        },
    )
}

fn throwaway_node_toml(dir: &std::path::Path) -> anyhow::Result<(PathBuf, String)> {
    let admin_token = azlin_proto::b64url(&azlin_proto::random_vec(24));
    let toml = azlin_proto::node_toml::NodeToml {
        node_id: 1,
        seed: azlin_proto::keys::Seed::generate(),
        control_token: String::new(),
        control_url: None,
        admin_token_sha256: Some(azinit::util::sha256_hex(admin_token.as_bytes())),
        master_keys: vec![],
        net: vec![azlin_proto::node_toml::Net {
            iface: "eth0".into(),
            dhcp: true,
            ..Default::default()
        }],
        dns: vec![],
        dns_fallback: vec![],
        ntp: vec![],
        ports: Default::default(),
        data_dirs: vec![],
        bind: None,
        dev: Default::default(),
        iroh: Default::default(),
        tls: Default::default(),
        // the kernel test reaches the VM over slirp: the local escape, as in the dev stack
        firewall: azlin_proto::node_toml::Firewall {
            enabled: false,
            ..Default::default()
        },
        vswitch: None,
        map: Default::default(),
        meta: Default::default(),
        offsite: Default::default(),
        memory: Default::default(),
    };
    let p = dir.join("node.toml");
    std::fs::write(&p, toml.to_toml())?;
    Ok((p, admin_token))
}

pub async fn boot_test(target: Target, keep: bool) -> Suite {
    let mut suite = Suite::new(&format!("kernel/{}", target.name()));
    let dir = super::super::dev::state_dir()
        .join("kernel-test")
        .join(target.name());
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        suite
            .run("state dir", || async { Err(e.to_string()) })
            .await;
        return suite;
    }
    let kernel = match target.kernel() {
        Ok(k) => k,
        Err(e) => {
            suite
                .run("kernel present", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let size = std::fs::metadata(&kernel).map(|m| m.len()).unwrap_or(0);
    suite
        .run("image size under 15 MB", || async {
            expect(
                size < IMAGE_LIMIT,
                format!(
                    "{} is {}",
                    kernel.display(),
                    azinit::util::human_bytes(size)
                ),
            )
        })
        .await;
    suite
        .run(
            "config as specified (fragments vs the built .config)",
            || async { check_config(&target) },
        )
        .await;
    if !vm::qemu_available(&target) {
        suite
            .run("qemu available", || async {
                Err(format!("{} not found", target.qemu()))
            })
            .await;
        return suite;
    }
    let (node_toml, admin_token) = match throwaway_node_toml(&dir) {
        Ok(x) => x,
        Err(e) => {
            suite
                .run("node.toml", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let disk = dir.join("disk0.img");
    if let Err(e) = vm::prepare_disk(0, &disk) {
        suite
            .run("data disk", || async { Err(e.to_string()) })
            .await;
        return suite;
    }
    let spec = VmSpec {
        target: target.clone(),
        dir: dir.clone(),
        node_toml,
        disks: vec![disk],
        forwards: vec![(ADMIN_PORT, 9100)],
        memory_mb: 1024,
        cpus: 2,
        monitor: dir.join("monitor.sock"),
        drill_disks: false,
    };
    let mut cmd = match vm::command(&spec) {
        Ok(c) => c,
        Err(e) => {
            suite
                .run("qemu command", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let accel = vm::accel(&target);
    let started = Instant::now();
    let mut child = match cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::from(
            std::fs::File::create(dir.join("qemu.log")).expect("log"),
        ))
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            suite
                .run("qemu start", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let http = super::http_client();
    let timeout = Duration::from_secs(if accel == "tcg" { 900 } else { 120 });
    let mut booted = None;
    while started.elapsed() < timeout {
        if let Ok(Some(st)) = child.try_wait() {
            suite
                .run("boots to /health", || async {
                    Err(format!(
                        "qemu exited early: {st}; see {}",
                        dir.join("console.log").display()
                    ))
                })
                .await;
            return suite;
        }
        if http
            .get(format!("http://127.0.0.1:{ADMIN_PORT}/health"))
            .timeout(Duration::from_secs(2))
            .send()
            .await
            .is_ok()
        {
            booted = Some(started.elapsed());
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let console = || std::fs::read_to_string(dir.join("console.log")).unwrap_or_default();
    suite
        .run(&format!("boots to /health ({accel})"), || async {
            match booted {
                Some(d) => {
                    let secs = d.as_secs_f64();
                    let limit_ok = accel != "kvm" || secs < 3.0;
                    expect(
                        limit_ok,
                        format!(
                            "ready after {secs:.2} s{}",
                            if accel == "kvm" {
                                " (limit 3 s under KVM)"
                            } else {
                                ""
                            }
                        ),
                    )
                }
                None => Err(format!(
                    "no answer within {} s; console tail:\n{}",
                    timeout.as_secs(),
                    console()
                        .lines()
                        .rev()
                        .take(30)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect::<Vec<_>>()
                        .join("\n")
                )),
            }
        })
        .await;
    if booted.is_some() {
        suite
            .run(
                "init mounted the data disk and configured DHCP (admin status)",
                || async {
                    let r = http
                        .get(format!("http://127.0.0.1:{ADMIN_PORT}/admin/status"))
                        .bearer_auth(&admin_token)
                        .send()
                        .await
                        .map_err(|e| e.to_string())?;
                    let v: serde_json::Value = r.json().await.map_err(|e| e.to_string())?;
                    let disks = v["disks"].as_array().map(|a| a.len()).unwrap_or(0);
                    let c = console();
                    let dhcp = c.contains("dhcp ");
                    let mounted = c.contains("mounted /dev/");
                    expect(
                        disks >= 1 && dhcp && mounted,
                        format!("disks {disks}, dhcp {dhcp}, mounted {mounted}"),
                    )
                },
            )
            .await;
        suite
            .run("the power button shuts the VM down cleanly", || async {
                vm::monitor(&spec.monitor, "system_powerdown").map_err(|e| e.to_string())?;
                let deadline = Instant::now() + Duration::from_secs(90);
                loop {
                    if let Ok(Some(st)) = child.try_wait() {
                        let c = console();
                        return expect(
                            c.contains("shutdown requested") && c.contains("unmounted"),
                            format!(
                                "qemu exit {st}; init drained, unmounted: {}",
                                c.contains("unmounted")
                            ),
                        );
                    }
                    if Instant::now() > deadline {
                        let _ = child.kill();
                        return Err("still running 90 s after the power button".into());
                    }
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
            })
            .await;
    }
    let _ = child.kill();
    let _ = child.wait();
    if !keep {
        let _ = std::fs::remove_dir_all(&dir);
    }
    suite
}

#[cfg(test)]
mod tests {
    use super::*;

    /// build.sh hands the kernel the common fragment and then the target's, and the later value
    /// of an option wins: the T640 turns on the USB that the common fragment leaves out. The
    /// check of a built kernel judges it by the merged options, not by each fragment alone.
    #[test]
    fn a_target_s_fragment_overrides_the_common_one() {
        let common = "# x\nCONFIG_USB_SUPPORT=n\nCONFIG_SMP=y\n";
        let target = "CONFIG_USB_SUPPORT=y\nCONFIG_TIGON3=y\n";
        let merged = merged_options(common, target);
        let get = |k: &str| {
            merged
                .iter()
                .filter(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(get("CONFIG_USB_SUPPORT"), ["y"], "once, the target's value");
        assert_eq!(get("CONFIG_SMP"), ["y"]);
        assert_eq!(get("CONFIG_TIGON3"), ["y"]);
    }
}
