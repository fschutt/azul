//! The VM mode of the local environment (§10, §16.1): one QEMU per node booting the built kernel with
//! `node.toml` in fw_cfg, data disks from `data-blank.img.zst`, and slirp user networking with the
//! same host ports as process mode (`900n` S3, `1700n` cluster, `910n` admin). The guest reaches the
//! host (sqld, the other nodes' forwards, the fault proxy) at `10.0.2.2`.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::build::out_dir;

pub const SLIRP_HOST: &str = "10.0.2.2";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    CloudX86,
    /// A Dell PowerEdge T640 (Rack Rental's stage 0 server), or a generic x86_64 server of its
    /// kind: Intel Xeon, an LSI HBA or a PERC in HBA mode, Broadcom or Intel 10 Gbit, iDRAC.
    T640,
    QemuArm64,
}

impl Target {
    /// Every target's name, in one list: the help of every `--target` and [`Target::parse`] read
    /// it, so the help never offers what the code refuses. The one bare-metal target is the
    /// stage-0 server's (`t640`); others come with the hardware profiles of the servers rented.
    pub const NAMES: [&'static str; 3] = ["cloud-x86", "qemu-arm64", "t640"];

    /// Every target, in [`Target::NAMES`]' order: every list of targets (the build, the CVE
    /// check's compiled files, `test kernel`) is this one.
    pub const ALL: [Target; 3] = [Target::CloudX86, Target::QemuArm64, Target::T640];

    /// The arch of the `azinit` the target's kernel embeds.
    pub fn arch(&self) -> &'static str {
        match self {
            Target::QemuArm64 => "aarch64",
            Target::CloudX86 | Target::T640 => "x86_64",
        }
    }

    pub fn parse(s: &str) -> anyhow::Result<Target> {
        Target::ALL
            .into_iter()
            .find(|t| t.name() == s)
            .ok_or_else(|| {
                anyhow::anyhow!("unknown target {s} ({})", Target::NAMES.join(", "))
            })
    }
    pub fn name(&self) -> &'static str {
        match self {
            Target::CloudX86 => "cloud-x86",
            Target::T640 => "t640",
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
            Target::QemuArm64 => out.join("qemu-arm64.Image"),
            other => out.join(format!("{}.bzImage", other.name())),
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
            // iDRAC's virtual console (VGA) and its serial-over-LAN on COM2, which is last: the
            // last console= is /dev/console, where init writes
            Target::T640 => "console=tty0 panic=10 loglevel=5 init=/init azlin.target=t640 console=ttyS1,115200 azlin.slot=a",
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
    let native = *t == Target::native() || t.arch() == std::env::consts::ARCH;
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
    /// The data disks hang off a virtio-scsi controller with fixed ids (`d<i>` drive, `sd<i>`
    /// device), so the drills in `local/drills/` can throttle (`block_set_io_throttle d3 ...`),
    /// pull (`device_del sd3`) and put back a disk through the monitor, and a disk with a
    /// `drill-disk<i>.blkdebug` file in the VM's directory gets QEMU's blkdebug error rules.
    /// Off: plain virtio-blk disks, as the stack always ran.
    pub drill_disks: bool,
}

/// The `-drive` / `-device` arguments of a VM's data disks.
pub fn disk_args(dir: &Path, disks: &[PathBuf], drill: bool) -> Vec<String> {
    let mut out = Vec::new();
    if !drill {
        for d in disks {
            out.push("-drive".into());
            out.push(format!(
                "file={},if=virtio,format=raw,cache=unsafe,discard=unmap",
                d.display()
            ));
        }
        return out;
    }
    out.push("-device".into());
    out.push("virtio-scsi-pci,id=scsi0".into());
    for (i, d) in disks.iter().enumerate() {
        // blkdebug wraps the image when the drill left rules for this disk
        let rules = dir.join(format!("drill-disk{i}.blkdebug"));
        let file = if rules.exists() {
            format!("blkdebug:{}:{}", rules.display(), d.display())
        } else {
            d.display().to_string()
        };
        out.push("-drive".into());
        out.push(format!(
            "if=none,id=d{i},file={file},format=raw,cache=unsafe,discard=unmap"
        ));
        out.push("-device".into());
        out.push(format!(
            "scsi-hd,drive=d{i},id=sd{i},bus=scsi0.0,scsi-id={i},lun=0"
        ));
    }
    out
}

/// Where a node VM's serial console goes: `<dir>/console.log`, appended to, so a restart (a
/// crash, a drill's) keeps what came before it. It is the serial port the target's kernel writes
/// its console to: COM1, or COM2 on the T640 (iDRAC's serial-over-LAN), whose COM1 stays empty.
fn console_args(target: &Target, dir: &Path) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    if *target == Target::T640 {
        a.push("-serial".to_string());
        a.push("null".to_string());
    }
    a.push("-chardev".to_string());
    a.push(format!(
        "file,id=console,path={},append=on",
        dir.join("console.log").display()
    ));
    a.push("-serial".to_string());
    a.push("chardev:console".to_string());
    a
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
    c.arg("-nographic")
        .args(console_args(&spec.target, &spec.dir));
    c.args(["-monitor"])
        .arg(format!("unix:{},server,nowait", spec.monitor.display()));
    c.arg("-kernel").arg(&kernel);
    c.args(["-append", spec.target.cmdline()]);
    c.arg("-fw_cfg").arg(format!(
        "name=opt/azlin/node.toml,file={}",
        spec.node_toml.display()
    ));
    c.args(disk_args(&spec.dir, &spec.disks, spec.drill_disks));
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
    use std::time::Duration;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The Dell T640 (stage 0's server) is an image target of its own: an x86_64 kernel
    /// `t640.bzImage`, its console on iDRAC's serial-over-LAN (COM2) last, and every list of
    /// targets (build, CVE files, `test kernel`) knows it from this one table.
    #[test]
    fn the_t640_is_an_image_target_of_its_own() {
        let t = Target::parse("t640").expect("a target");
        assert_eq!(t.name(), "t640");
        assert_eq!(t.qemu(), "qemu-system-x86_64");
        assert!(t.cmdline().contains("azlin.target=t640"));
        assert!(t.cmdline().ends_with("console=ttyS1,115200 azlin.slot=a"));
        let names: Vec<&str> = Target::ALL.iter().map(|t| t.name()).collect();
        assert_eq!(names, Target::NAMES);
        assert_eq!(Target::parse("t640").unwrap().arch(), "x86_64");
        assert_eq!(Target::parse("qemu-arm64").unwrap().arch(), "aarch64");
    }

    /// CPU vulnerability mitigations stay on for every target (microcode ships with the image):
    /// no kernel command line, built-in or written by the image scripts, turns them off.
    #[test]
    fn no_target_boots_with_cpu_mitigations_off() {
        for t in Target::ALL {
            assert!(!t.cmdline().contains("mitigations=off"), "{}", t.name());
        }
        let image = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../image");
        for f in ["build.sh", "mkdisk.sh", "mkiso.sh", "limine.conf"] {
            let text = std::fs::read_to_string(image.join(f)).expect(f);
            assert!(!text.contains("mitigations=off"), "image/{f}");
        }
    }

    /// The help never offers a target the code refuses, and the code refuses the retired ones
    /// before anything is stored: every `--target` lists exactly [`Target::NAMES`], each parses,
    /// `site create` needs one, and the generated command reference names no other.
    #[test]
    fn every_target_the_help_names_parses_and_no_other_does() {
        use clap::{CommandFactory, Parser};
        let cli = crate::ctl::Cli::command();
        for path in [
            &["site", "create"][..],
            &["site", "set"],
            &["node", "provision"],
            &["node", "move"],
            &["node", "set-site"],
            &["node", "add"],
        ] {
            let mut c = &cli;
            for p in path {
                c = c.find_subcommand(p).unwrap_or_else(|| panic!("{path:?}"));
            }
            let arg = c
                .get_arguments()
                .find(|a| a.get_id() == "target")
                .unwrap_or_else(|| panic!("{path:?} has --target"));
            let shown: Vec<String> = arg
                .get_possible_values()
                .iter()
                .map(|v| v.get_name().to_string())
                .collect();
            assert_eq!(shown, Target::NAMES, "{path:?}");
        }
        for n in Target::NAMES {
            assert_eq!(Target::parse(n).unwrap().name(), n);
        }
        for retired in ["sx65", "generic-x86"] {
            assert!(Target::parse(retired).is_err(), "{retired}");
        }
        let parse = |args: &[&str]| {
            let argv: Vec<String> = std::iter::once("azctl")
                .chain(args.iter().copied())
                .map(String::from)
                .collect();
            crate::ctl::Cli::try_parse_from(argv).is_ok()
        };
        let create = ["site", "create", "--name", "x", "--provider", "own"];
        let with = |t: &str| -> Vec<String> {
            create
                .iter()
                .map(|a| a.to_string())
                .chain(["--target".to_string(), t.to_string()])
                .collect()
        };
        let refs = |v: &Vec<String>| -> bool {
            parse(&v.iter().map(String::as_str).collect::<Vec<_>>())
        };
        assert!(!refs(&with("generic-x86")), "refused at parse time");
        assert!(!parse(&create), "site create needs --target");
        assert!(refs(&with("cloud-x86")));
        let docs = include_str!("../../../../docs/COMMANDS.md");
        for retired in ["sx65", "generic-x86"] {
            assert!(!docs.contains(retired), "COMMANDS.md still names {retired}");
        }
    }

    /// A VM's console log goes on over a restart (a crash, a drill's restart) instead of
    /// starting empty, so what led up to it is still there to read.
    #[test]
    fn the_console_log_is_appended_to_over_restarts() {
        let a = console_args(&Target::CloudX86, Path::new("/x"));
        assert_eq!(
            a,
            [
                "-chardev",
                "file,id=console,path=/x/console.log,append=on",
                "-serial",
                "chardev:console"
            ]
        );
    }

    /// The T640's kernel writes its console to COM2 (iDRAC's serial-over-LAN), so its VM has
    /// COM1 empty and COM2 in the console log, as the server has; with the log on COM1 the boot
    /// test read nothing init said.
    #[test]
    fn the_t640_s_console_log_is_its_second_serial_port() {
        let a = console_args(&Target::T640, Path::new("/x"));
        assert_eq!(
            a,
            [
                "-serial",
                "null",
                "-chardev",
                "file,id=console,path=/x/console.log,append=on",
                "-serial",
                "chardev:console"
            ]
        );
    }

    #[test]
    fn plain_vms_keep_their_virtio_disks() {
        let a = disk_args(
            Path::new("/nowhere"),
            &[PathBuf::from("/x/disk0.img")],
            false,
        );
        assert_eq!(
            a,
            [
                "-drive",
                "file=/x/disk0.img,if=virtio,format=raw,cache=unsafe,discard=unmap"
            ]
        );
    }

    /// The drills name a disk by its index: `d3` for its drive, `sd3` for its device, and its
    /// blkdebug rules file turns on QEMU's error injection for it alone.
    #[test]
    fn drill_disks_hang_off_virtio_scsi_with_the_ids_the_drills_use() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("drill-disk1.blkdebug"), "[inject-error]\n").unwrap();
        let disks = [PathBuf::from("/x/disk0.img"), PathBuf::from("/x/disk1.img")];
        let a = disk_args(dir.path(), &disks, true);
        assert_eq!(&a[..2], ["-device", "virtio-scsi-pci,id=scsi0"]);
        assert!(
            a.contains(
                &"if=none,id=d0,file=/x/disk0.img,format=raw,cache=unsafe,discard=unmap"
                    .to_string()
            ),
            "{a:?}"
        );
        assert!(
            a.contains(&"scsi-hd,drive=d0,id=sd0,bus=scsi0.0,scsi-id=0,lun=0".to_string()),
            "{a:?}"
        );
        let rules = dir.path().join("drill-disk1.blkdebug");
        let want = format!(
            "if=none,id=d1,file=blkdebug:{}:/x/disk1.img,format=raw,cache=unsafe,discard=unmap",
            rules.display()
        );
        assert!(a.contains(&want), "{a:?}");
    }
}
