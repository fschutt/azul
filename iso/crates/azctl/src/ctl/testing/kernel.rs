//! `azctl test kernel [--profile all]` (§16.2): boot every VM profile's image in QEMU with a throwaway
//! `node.toml` in fw_cfg and one blank data disk, wait for `/health` on the admin port (init mounted the
//! disk, configured DHCP and started s3d), check the image size and the built config against the
//! fragments, then press the power button (`system_powerdown`) and expect a clean exit.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::super::build::out_dir;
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

/// Every option of the image's merged fragments (common, the arch's platform, every profile of the
/// arch: `profiles::merged_fragment`, which refuses an option set two ways) as the built
/// `.config` (`out/images/<image>/kernel.config`) has it: `=n` options not built in, every other
/// one present.
pub fn check_config(target: &Target) -> Result<String, String> {
    let built = std::fs::read_to_string(
        out_dir()
            .map_err(|e| e.to_string())?
            .join("images")
            .join(target.image_slug())
            .join("kernel.config"),
    )
    .map_err(|e| {
        format!(
            "no built config for {}: {e} (build.sh writes out/images/<image>/kernel.config)",
            target.image_slug()
        )
    })?;
    let arch = target.arch;
    let slugs: Vec<String> = crate::ctl::profiles::of_arch(arch)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|p| p.slug)
        .collect();
    let refs: Vec<&str> = slugs.iter().map(String::as_str).collect();
    let merged = crate::ctl::profiles::merged_fragment(arch, &refs).map_err(|e| e.to_string())?;
    let mut missing = Vec::new();
    let mut checked = 0;
    for (key, val) in crate::ctl::profiles::options(&merged) {
        checked += 1;
        if val == "n" {
            if built
                .lines()
                .any(|l| l == format!("CONFIG_{key}=y") || l == format!("CONFIG_{key}=m"))
            {
                missing.push(format!("CONFIG_{key}={val} (built =y)"));
            }
        } else if !built
            .lines()
            .any(|l| l.starts_with(&format!("CONFIG_{key}=")))
        {
            missing.push(format!("CONFIG_{key}={val}"));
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

/// The kernel settings init could not make, from the console: init logs `sysctl <key>: <why>` as a
/// warning for every key the kernel refuses (`init::sysctls`), and a key whose kernel option is
/// missing (`net.ipv4.tcp_syncookies` without `CONFIG_SYN_COOKIES`) is such a line at every boot
/// (REVIEW28 B7-13: nothing noticed the image had no SYN cookies). Also `sysctl read-back
/// <setting>: reads <v>, was set to <w>`: init reads back the per-interface settings it wrote
/// (redirects off on each interface, router advertisements off on a static IPv6 one), because a
/// write the kernel accepts can still reach nothing (X-DELTA-NODE-INIT-23; `init::readback`).
pub fn sysctl_warnings(console: &str) -> Vec<String> {
    console
        .lines()
        .filter_map(|l| {
            let at = l.find("azlin-init: WARN sysctl ")?;
            Some(l.get(at + "azlin-init: WARN ".len()..)?.trim().to_string())
        })
        .collect()
}

fn throwaway_node_toml(dir: &std::path::Path) -> anyhow::Result<(PathBuf, String)> {
    let admin_token = azlin_proto::b64url(&azlin_proto::random_vec(24));
    let toml = azlin_proto::node_toml::NodeToml {
        node_id: 1,
        seed: azlin_proto::keys::Seed::generate(),
        control_token: Default::default(),
        control_url: None,
        admin_token_sha256: Some(azinit::util::sha256_hex(admin_token.as_bytes())),
        admin_token_set_at: None,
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
        log_level: Default::default(),
        native: None,
        logs: None,
    };
    let p = dir.join("node.toml");
    super::super::config::write_private(&p, toml.to_toml().as_bytes())?;
    Ok((p, admin_token))
}

pub async fn boot_test(target: Target, keep: bool) -> Suite {
    let mut suite = Suite::new(&format!("kernel/{}", target.name()));
    // under the located state folder, a full path: with none found there is nothing to remove or
    // make (REVIEW28 X-AR4-22: it removed `./kernel-test`)
    let state = match super::super::statedir::StateDir::locate() {
        Ok(s) => s,
        Err(e) => {
            suite
                .run("state dir", || async { Err(format!("{e:#}")) })
                .await;
            return suite;
        }
    };
    let dir = state.path().join("kernel-test").join(target.name());
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        suite
            .run_text("state dir", || async { Err(e.to_string()) })
            .await;
        return suite;
    }
    let kernel = match target.kernel() {
        Ok(k) => k,
        Err(e) => {
            suite
                .run_text("kernel present", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let size = std::fs::metadata(&kernel).map(|m| m.len()).unwrap_or(0);
    suite
        .run_text("image size under 15 MB", || async {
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
        .run_text(
            "config as specified (fragments vs the built .config)",
            || async { check_config(&target) },
        )
        .await;
    if !vm::qemu_available(&target) {
        suite
            .run_text("qemu available", || async {
                Err(format!("{} not found", target.qemu()))
            })
            .await;
        return suite;
    }
    let (node_toml, admin_token) = match throwaway_node_toml(&dir) {
        Ok(x) => x,
        Err(e) => {
            suite
                .run_text("node.toml", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let disk = dir.join("disk0.img");
    if let Err(e) = vm::prepare_disk(0, &disk) {
        suite
            .run_text("data disk", || async { Err(e.to_string()) })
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
                .run_text("qemu command", || async { Err(e.to_string()) })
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
                .run_text("qemu start", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    // the admin port speaks TLS with the node's key, the throwaway node.toml's seed
    let admin = std::fs::read_to_string(&spec.node_toml)
        .map_err(|e| e.to_string())
        .and_then(|t| azlin_proto::node_toml::NodeToml::parse(&t).map_err(|e| e.to_string()))
        .map(|t| t.seed.identity().verifying_key().to_bytes())
        .and_then(|key| {
            crate::ctl::ops::AdminEndpoint::for_key(format!("https://127.0.0.1:{ADMIN_PORT}"), key)
        });
    let http = match admin {
        Ok(ep) => ep,
        Err(e) => {
            let _ = child.kill();
            suite
                .run_text("the admin port's TLS client", || async { Err(e.clone()) })
                .await;
            return suite;
        }
    };
    let timeout = Duration::from_secs(if accel == "tcg" { 900 } else { 120 });
    let mut booted = None;
    while started.elapsed() < timeout {
        if let Ok(Some(st)) = child.try_wait() {
            suite
                .run_text("boots to /health", || async {
                    Err(format!(
                        "qemu exited early: {st}; see {}",
                        dir.join("console.log").display()
                    ))
                })
                .await;
            return suite;
        }
        if http
            .get("/health")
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
        .run_text(&format!("boots to /health ({accel})"), || async {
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
            .run_text(
                "init mounted the data disk and configured DHCP (admin status)",
                || async {
                    let r = http
                        .get("/admin/status")
                        .bearer_auth(&admin_token)
                        .send()
                        .await
                        .map_err(|e| e.to_string())?;
                    // the node's own type, never a Value read by field name (ARCH27 RF1)
                    let v: azlin_proto::admin_doc::NodeAdminStatus =
                        r.json().await.map_err(|e| format!("/admin/status: {e}"))?;
                    let disks = v.disks.len();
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
            .run_text(
                "init made every kernel setting (no sysctl warning on the console)",
                || async {
                    let refused = sysctl_warnings(&console());
                    expect(
                        refused.is_empty(),
                        if refused.is_empty() {
                            "the kernel took every setting".to_string()
                        } else {
                            format!(
                                "the kernel refused {}: {}",
                                refused.len(),
                                refused.join("; ")
                            )
                        },
                    )
                },
            )
            .await;
        suite
            .run_text("the power button shuts the VM down cleanly", || async {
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
    use super::sysctl_warnings;

    /// REVIEW28 B7-13: a key the kernel does not have is a warning line on the console; the boot
    /// test reads them. Other warnings and a sysctl in an info line are not it.
    #[test]
    fn the_boot_test_finds_the_settings_the_kernel_refused() {
        let console = "\
[    0.9] Run /init as init process\r\n\
azlin-init: mounted /dev/vda\r\n\
azlin-init: WARN sysctl net.ipv4.tcp_syncookies: No such file or directory (os error 2)\r\n\
azlin-init: WARN no azlin-data* filesystem found\r\n\
azlin-init: sysctl net.core.default_qdisc set\r\n\
[    1.2] azlin-init: WARN sysctl kernel.poweroff_cmd: Permission denied (os error 13)\r\n";
        assert_eq!(
            sysctl_warnings(console),
            [
                "sysctl net.ipv4.tcp_syncookies: No such file or directory (os error 2)",
                "sysctl kernel.poweroff_cmd: Permission denied (os error 13)"
            ]
        );
        assert!(sysctl_warnings("azlin-init: ready: 1 data dir(s)").is_empty());
    }

    /// X-DELTA-NODE-INIT-23: a per-interface setting init read back as something else (a write the
    /// kernel accepted and did nothing with) is a `sysctl read-back` warning in init's own words, and
    /// the boot test finds it like a refused write.
    #[test]
    fn x_delta_node_init_23_the_boot_test_finds_a_setting_that_read_back_as_something_else() {
        let console = "\
azlin-init: WARN sysctl read-back net.ipv6.conf.eth0.accept_redirects: reads \"1\", was set to \"0\"\r\n\
azlin-init: WARN sysctl read-back net.ipv4.conf.eth0.accept_redirects: does not read (No such file or directory (os error 2))\r\n";
        let found = sysctl_warnings(console);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].starts_with("sysctl read-back net.ipv6.conf.eth0.accept_redirects"));
    }
}
