//! The VM mode of the local environment (§10, §16.1): one QEMU per node booting the built kernel with
//! `node.toml` in fw_cfg, data disks from `data-blank.img.zst`, and slirp user networking with the
//! same host ports as process mode (`900n` S3, `1700n` cluster, `910n` admin). The guest reaches the
//! host (sqld, the other nodes' forwards, the fault proxy) at `10.0.2.2`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::build::out_dir;

pub const SLIRP_HOST: &str = "10.0.2.2";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    CloudX86,
    Sx65,
    QemuArm64,
}

impl Target {
    pub fn parse(s: &str) -> anyhow::Result<Target> {
        Ok(match s {
            "cloud-x86" => Target::CloudX86,
            "sx65" => Target::Sx65,
            "qemu-arm64" => Target::QemuArm64,
            other => anyhow::bail!("unknown target {other} (cloud-x86, sx65, qemu-arm64)"),
        })
    }
    pub fn name(&self) -> &'static str {
        match self {
            Target::CloudX86 => "cloud-x86",
            Target::Sx65 => "sx65",
            Target::QemuArm64 => "qemu-arm64",
        }
    }
    /// The native target of this machine (what `dev up --vms` picks by default).
    pub fn native() -> Target {
        if std::env::consts::ARCH == "aarch64" {
            Target::QemuArm64
        } else {
            Target::CloudX86
        }
    }
    pub fn kernel(&self) -> anyhow::Result<PathBuf> {
        let out = out_dir()?;
        let p = match self {
            Target::CloudX86 => out.join("cloud-x86.bzImage"),
            Target::Sx65 => out.join("sx65.bzImage"),
            Target::QemuArm64 => out.join("qemu-arm64.Image"),
        };
        anyhow::ensure!(
            p.exists(),
            "missing {}: build it with `azctl build --kernels --target {}` or download the CI artifact",
            p.display(),
            self.name()
        );
        Ok(p)
    }
    pub fn cmdline(&self) -> &'static str {
        match self {
            Target::QemuArm64 => "console=ttyAMA0 panic=10 loglevel=5 init=/init azlin.target=qemu-arm64 azlin.slot=a",
            Target::CloudX86 => "console=ttyS0,115200 panic=10 loglevel=5 init=/init azlin.target=cloud-x86 azlin.slot=a",
            Target::Sx65 => "console=ttyS0,115200 panic=10 loglevel=5 init=/init mitigations=off azlin.target=sx65 azlin.slot=a",
        }
    }
    pub fn qemu(&self) -> &'static str {
        match self {
            Target::QemuArm64 => "qemu-system-aarch64",
            _ => "qemu-system-x86_64",
        }
    }
}

/// `kvm` on Linux with /dev/kvm, `hvf` on macOS for the native target, else `tcg`.
pub fn accel(t: &Target) -> &'static str {
    let native =
        *t == Target::native() || (*t == Target::Sx65 && std::env::consts::ARCH == "x86_64");
    if cfg!(target_os = "linux") && native && Path::new("/dev/kvm").exists() {
        "kvm"
    } else if cfg!(target_os = "macos") && native {
        "hvf"
    } else {
        "tcg"
    }
}

/// Decompresses `data-blank<N>.img.zst` into a sparse disk image for one node.
pub fn prepare_disk(index: u32, dest: &Path) -> anyhow::Result<()> {
    if dest.exists() {
        return Ok(());
    }
    let out = out_dir()?;
    let src = out.join(if index == 0 {
        "data-blank.img.zst".to_string()
    } else {
        format!("data-blank{index}.img.zst")
    });
    anyhow::ensure!(
        src.exists(),
        "missing {}: `azctl build --images` (Linux) or download the CI artifact",
        src.display()
    );
    let st = Command::new("zstd")
        .arg("-d")
        .arg("--sparse")
        .arg("-q")
        .arg("-o")
        .arg(dest)
        .arg(&src)
        .status()?;
    anyhow::ensure!(st.success(), "zstd -d {} failed", src.display());
    Ok(())
}

pub struct VmSpec {
    pub target: Target,
    pub dir: PathBuf,
    pub node_toml: PathBuf,
    pub disks: Vec<PathBuf>,
    /// `(host port, guest port)` forwards.
    pub forwards: Vec<(u16, u16)>,
    pub memory_mb: u32,
    pub cpus: u32,
    pub monitor: PathBuf,
}

/// The QEMU command for a node VM. Serial output goes to `<dir>/console.log`.
pub fn command(spec: &VmSpec) -> anyhow::Result<Command> {
    let kernel = spec.target.kernel()?;
    let mut c = Command::new(spec.target.qemu());
    match spec.target {
        Target::QemuArm64 => {
            c.args(["-M", "virt,gic-version=3"]);
            c.args([
                "-cpu",
                if accel(&spec.target) == "tcg" {
                    "cortex-a72"
                } else {
                    "host"
                },
            ]);
        }
        _ => {
            c.args(["-M", "q35"]);
            c.args([
                "-cpu",
                if accel(&spec.target) == "tcg" {
                    "max"
                } else {
                    "host"
                },
            ]);
        }
    }
    c.args(["-accel", accel(&spec.target)]);
    c.args([
        "-m",
        &spec.memory_mb.to_string(),
        "-smp",
        &spec.cpus.to_string(),
    ]);
    c.args(["-nographic", "-serial"])
        .arg(format!("file:{}", spec.dir.join("console.log").display()));
    c.args(["-monitor"])
        .arg(format!("unix:{},server,nowait", spec.monitor.display()));
    c.arg("-kernel").arg(&kernel);
    c.args(["-append", spec.target.cmdline()]);
    c.arg("-fw_cfg").arg(format!(
        "name=opt/azlin/node.toml,file={}",
        spec.node_toml.display()
    ));
    for d in &spec.disks {
        c.arg("-drive").arg(format!(
            "file={},if=virtio,format=raw,cache=unsafe,discard=unmap",
            d.display()
        ));
    }
    let mut net = String::from("user,id=n0");
    for (h, g) in &spec.forwards {
        net.push_str(&format!(",hostfwd=tcp:127.0.0.1:{h}-:{g}"));
    }
    c.args(["-netdev", &net, "-device", "virtio-net-pci,netdev=n0"]);
    c.args(["-device", "virtio-rng-pci"]);
    c.args(["-device", "i6300esb", "-action", "watchdog=reset"]);
    c.args(["-rtc", "base=utc"]);
    c.args(["-no-user-config", "-nodefaults"]);
    Ok(c)
}

/// Sends one monitor command (`system_powerdown`, `stop`, `cont`, `system_reset`).
#[cfg(not(unix))]
pub fn monitor(_sock: &Path, _cmd: &str) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "the QEMU monitor socket needs a Unix host",
    ))
}

#[cfg(unix)]
pub fn monitor(sock: &Path, cmd: &str) -> std::io::Result<()> {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    let mut s = UnixStream::connect(sock)?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    s.set_read_timeout(Some(Duration::from_millis(500)))?;
    s.write_all(format!("{cmd}\n").as_bytes())?;
    // QEMU parses the line asynchronously: hanging up at once can lose it. Read the banner and the
    // prompt that follows the command until the monitor goes quiet (or 3 s), then close.
    let started = std::time::Instant::now();
    let mut buf = [0u8; 1024];
    let mut seen_prompt = 0;
    while started.elapsed() < Duration::from_secs(3) {
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                seen_prompt += buf[..n].windows(6).filter(|w| w == b"(qemu)").count();
                if seen_prompt >= 2 {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if seen_prompt >= 1 {
                    break;
                }
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub fn qemu_available(t: &Target) -> bool {
    Command::new(t.qemu())
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}
