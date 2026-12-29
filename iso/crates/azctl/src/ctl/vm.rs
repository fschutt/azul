//! The VM mode of the local environment (§10, §16.1): one QEMU per node booting the built kernel with
//! `node.toml` in fw_cfg, data disks from `data-blank.img.zst`, and slirp user networking with the
//! same host ports as process mode (`900n` S3, `1700n` cluster, `910n` admin). The guest reaches the
//! host (sqld, the other nodes' forwards, the fault proxy) at `10.0.2.2`.

use std::path::{Path, PathBuf};
use std::process::Command;

use azlin_proto::profile::{image_line, Arch};

use crate::localcfg::{self, Missing, OnDisk, Tool};

pub const SLIRP_HOST: &str = "10.0.2.2";

/// The machine a VM is: one of the virtual hardware profiles (`qemu-arm64-v80-virtio`,
/// `qemu-x86-v1-virtio`), or for `test kernel` any profile, the T640's too. It boots the generic
/// image of its arch, as a real server of that arch would, with its profile's console on the
/// command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The profile's slug.
    pub slug: &'static str,
    pub arch: Arch,
    /// The profile's boot arguments (its console), the boot loader's part of the command line.
    pub boot_args: String,
}

impl Target {
    /// The profiles a VM can be: those of QEMU, which vm.rs's command line builds.
    pub fn names() -> Vec<&'static str> {
        super::profiles::slugs()
            .into_iter()
            .filter(|s| s.starts_with("qemu-"))
            .collect()
    }

    pub fn parse(s: &str) -> anyhow::Result<Target> {
        let slug = Target::names()
            .into_iter()
            .find(|n| *n == s)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "{s} is not a VM profile (the VM profiles: {})",
                    Target::names().join(", ")
                )
            })?;
        let p = super::profiles::get(slug)?;
        Ok(Target {
            slug,
            arch: p.arch,
            boot_args: p.boot_args,
        })
    }

    /// Any checked-in profile booted in QEMU (`test kernel --profile t640-x86-v4-xfs12disk`): the
    /// image of its arch with the profile's consoles, so the kernel a server boots is tried with
    /// the console it writes to.
    pub fn for_profile(s: &str) -> anyhow::Result<Target> {
        let slug = super::profiles::slugs()
            .into_iter()
            .find(|n| *n == s)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "unknown profile {s} (the profiles: {})",
                    super::profiles::slugs().join(", ")
                )
            })?;
        let p = super::profiles::get(slug)?;
        Ok(Target {
            slug,
            arch: p.arch,
            boot_args: p.boot_args,
        })
    }

    /// The serial port (0 for COM1, 1 for COM2) the profile's last serial console is: the one the
    /// kernel's /dev/console is, and so the VM's console log.
    pub fn console_port(&self) -> usize {
        self.boot_args
            .split_whitespace()
            .filter_map(|a| a.strip_prefix("console=ttyS"))
            .filter_map(|r| r.split(',').next()?.parse::<usize>().ok())
            .next_back()
            .unwrap_or(0)
    }

    /// Every VM profile.
    pub fn all() -> Vec<Target> {
        Target::names()
            .into_iter()
            .filter_map(|n| Target::parse(n).ok())
            .collect()
    }

    pub fn name(&self) -> &'static str {
        self.slug
    }

    /// The VM profile a start takes: the one asked for (`--profile`), else the local settings'
    /// (`setting`), else this machine's own arch.
    ///
    /// # Errors
    /// A name that is no VM profile.
    pub fn chosen(asked: Option<&str>, setting: Option<&str>) -> anyhow::Result<Target> {
        match asked.or(setting) {
            Some(name) => Target::parse(name),
            None => Ok(Target::native()),
        }
    }

    /// The VM profile of this machine's own arch (what `dev up --vms` picks by default).
    pub fn native() -> Target {
        let arch = Arch::of_this_build().unwrap_or(Arch::X86);
        Target::all()
            .into_iter()
            .find(|t| t.arch == arch)
            .unwrap_or_else(|| Target {
                slug: "qemu-x86-v1-virtio",
                arch: Arch::X86,
                boot_args: "console=ttyS0,115200".into(),
            })
    }

    /// The generic image line of this VM's arch (`generic-arm64-v80`).
    pub fn image_slug(&self) -> String {
        image_line(self.arch, self.arch.baseline())
    }

    /// The kernel this VM boots: the local settings' image (a built image's folder or its kernel
    /// file), else the built image of this VM's line in the checkout (`localcfg::discover`).
    ///
    /// # Errors
    /// The chosen image is gone, or none is chosen and none of this line is built
    /// (`not_configured`).
    pub fn kernel(&self) -> anyhow::Result<PathBuf> {
        if let Some(chosen) = super::localrun::settings().paths.vm_image {
            return localcfg::kernel_of(&chosen, &OnDisk).ok_or_else(|| {
                super::localrun::missing(&Missing::SettingGone(Tool::VmImage, chosen.clone()))
            });
        }
        let line = self.image_slug();
        localcfg::discover(Tool::VmImage, &super::localrun::places(), &OnDisk)
            .into_iter()
            .find(|c| c.found && c.path.file_name().is_some_and(|n| n == line.as_str()))
            .map(|c| c.path.join("kernel"))
            .ok_or_else(|| super::localrun::missing(&Missing::NotFound(Tool::VmImage)))
    }

    /// The command line QEMU hands the kernel: the profile's console, then what the boot loader
    /// of a real server passes (limine.conf), slot A.
    pub fn cmdline(&self) -> String {
        format!(
            "{} panic=10 loglevel=5 init=/init azlin.slot=a",
            self.boot_args
        )
    }

    pub fn qemu(&self) -> &'static str {
        self.qemu_tool().program().unwrap_or("qemu")
    }

    /// The setting that names QEMU for this VM's arch.
    pub fn qemu_tool(&self) -> Tool {
        match self.arch {
            Arch::Arm64 => Tool::QemuArm,
            Arch::X86 => Tool::QemuX86,
        }
    }

    /// QEMU for this VM's arch: the local settings', else the first found (`localcfg::discover`).
    ///
    /// # Errors
    /// None chosen and none found, or the chosen one gone (`not_configured`).
    pub fn qemu_path(&self) -> anyhow::Result<PathBuf> {
        super::localrun::path(self.qemu_tool())
    }
}

/// `kvm` on Linux with /dev/kvm, `hvf` on macOS for the native target, else `tcg`.
#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 B the same result slower: /dev/kvm not seen means the VM runs under TCG instead of KVM"
)]
pub fn accel(t: &Target) -> &'static str {
    let native = Arch::of_this_build() == Some(t.arch);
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
    // a disk that is there keeps its data: one that cannot be looked at is not "not made yet", and the
    // blank image would be unpacked over it (ARCH30-3)
    if super::look::entry(dest)? {
        return Ok(());
    }
    let out = super::localrun::path(Tool::VmDisks)?;
    let src = out.join(if index == 0 {
        "data-blank.img.zst".to_string()
    } else {
        format!("data-blank{index}.img.zst")
    });
    anyhow::ensure!(
        super::look::present(&src)?,
        "missing {}: `azctl build --images` (Linux) or download the CI artifact",
        src.display()
    );
    unpack_zst(&src, dest).map_err(|e| anyhow::anyhow!("unpacking {}: {e}", src.display()))?;
    Ok(())
}

/// Decompresses the zstd file `src` into `dest`, sparse: a block of zeros becomes a hole (a blank
/// disk is gigabytes of them), as `zstd -d --sparse` writes it. The disk appears under its name
/// only once it is whole; a broken image leaves nothing. Its length.
///
/// # Errors
/// `src` does not open or is no zstd stream; `dest` cannot be written.
pub fn unpack_zst(src: &Path, dest: &Path) -> anyhow::Result<u64> {
    let part = dest.with_extension("part");
    let r = unpack_into(src, &part);
    match r {
        Ok(len) => {
            std::fs::rename(&part, dest)?;
            Ok(len)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

fn unpack_into(src: &Path, to: &Path) -> anyhow::Result<u64> {
    use std::io::{Read, Seek, SeekFrom, Write};
    const BLOCK: usize = 64 * 1024;
    let input = std::fs::File::open(src)?;
    let mut dec = zstd::stream::read::Decoder::new(input)?;
    let mut out = std::fs::File::create(to)?;
    let mut buf = vec![0u8; BLOCK];
    let mut len: u64 = 0;
    loop {
        // a whole block, or what is left at the end (a read may bring less)
        let mut n = 0;
        while n < BLOCK {
            let k = dec.read(&mut buf[n..])?;
            if k == 0 {
                break;
            }
            n += k;
        }
        if n == 0 {
            break;
        }
        let block = &buf[..n];
        if block.iter().all(|b| *b == 0) {
            out.seek(SeekFrom::Current(i64::try_from(n)?))?;
        } else {
            out.write_all(block)?;
        }
        len += u64::try_from(n)?;
        if n < BLOCK {
            break;
        }
    }
    // the file ends where the data ends, a hole at its end too
    out.set_len(len)?;
    out.sync_all()?;
    Ok(len)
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
        // in doubt the drill's rules apply: QEMU then fails loudly at an unreadable rules file, where a plain
        // image would run a drill that injects nothing
        let file = if !matches!(azinit::util::present::present(&rules), Ok(false)) {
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
/// crash, a drill's) keeps what came before it. It is the serial port the profile's kernel writes
/// its console to ([`Target::console_port`]): COM1, or COM2 on the T640 (iDRAC's
/// serial-over-LAN), whose COM1 stays empty.
fn console_args(target: &Target, dir: &Path) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    for _ in 0..target.console_port() {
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
    let mut c = crate::ctx::command(spec.target.qemu_path()?);
    match spec.target.arch {
        Arch::Arm64 => {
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
        Arch::X86 => {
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
    c.args(["-append", &spec.target.cmdline()]);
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
pub fn monitor(sock: &Path, cmd: &str) -> std::io::Result<()> {
    hmp(sock, cmd).map(|_| ())
}

/// One command on a VM's QEMU monitor (HMP over its unix socket) and its answer: the lines QEMU
/// printed, without the prompt and the echo ([`hmp_answer`]). An answer QEMU gives in words when
/// it refuses (`Duplicate ID ...`) is still an `Ok`: [`hmp_error`] tells it apart.
#[cfg(not(unix))]
pub fn hmp(_sock: &Path, _cmd: &str) -> std::io::Result<String> {
    Err(std::io::Error::other(
        "the QEMU monitor socket needs a Unix host",
    ))
}

#[cfg(unix)]
pub fn hmp(sock: &Path, cmd: &str) -> std::io::Result<String> {
    use std::io::{ErrorKind, Read, Write};
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};
    const PROMPT: &[u8] = b"(qemu)";
    let has_prompt = |b: &[u8]| b.windows(PROMPT.len()).any(|w| w == PROMPT);
    let ends_with_prompt = |b: &[u8]| {
        let end = b
            .iter()
            .rposition(|c| !c.is_ascii_whitespace())
            .map_or(0, |i| i + 1);
        b[..end].ends_with(PROMPT)
    };
    // a read that timed out is the monitor being quiet, not an error
    let quiet = |e: &std::io::Error| {
        matches!(
            e.kind(),
            ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
        )
    };
    let mut s = UnixStream::connect(sock)?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    s.set_read_timeout(Some(Duration::from_millis(250)))?;
    let mut buf = [0u8; 4096];
    // the banner ends with the first prompt: QEMU parses lines as they come, and one sent before
    // it, or a hang-up right after it, can be lost
    let mut banner = Vec::new();
    let started = Instant::now();
    while !has_prompt(&banner) && started.elapsed() < Duration::from_secs(3) {
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => banner.extend_from_slice(&buf[..n]),
            Err(e) if quiet(&e) => {}
            Err(e) => return Err(e),
        }
    }
    s.write_all(format!("{cmd}\n").as_bytes())?;
    // the echo, the answer, then the next prompt
    let mut answer = Vec::new();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(5) {
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                answer.extend_from_slice(&buf[..n]);
                if ends_with_prompt(&answer) {
                    break;
                }
            }
            Err(e) if quiet(&e) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(hmp_answer(&String::from_utf8_lossy(&answer), cmd))
}

/// What QEMU answered to `cmd`: its lines without the carriage returns, the terminal escapes of
/// its line editor, the prompts and the echo of the command.
pub fn hmp_answer(raw: &str, cmd: &str) -> String {
    let text = strip_escapes(&raw.replace('\r', ""));
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("(qemu)") && !l.contains(cmd))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The refusal in an HMP answer, if it is one: HMP answers its errors in words (as
/// local/drills/hmp.py reads them).
pub fn hmp_error(answer: &str) -> Option<String> {
    let lower = answer.to_ascii_lowercase();
    const REFUSALS: [&str; 7] = [
        "error",
        "not found",
        "failed",
        "unknown command",
        "duplicate",
        "could not",
        "invalid",
    ];
    REFUSALS
        .iter()
        .any(|w| lower.contains(w))
        .then(|| answer.trim().to_string())
}

/// `s` without ANSI escape sequences (`ESC [ ... <final byte>`, or ESC and one character).
fn strip_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.next() == Some('[') {
            // parameters up to the final byte, which is @ to ~
            for f in chars.by_ref() {
                if ('@'..='~').contains(&f) {
                    break;
                }
            }
        }
    }
    out
}

pub fn qemu_available(t: &Target) -> bool {
    qemu_ready(t).is_ok()
}

/// QEMU for `t` is there and runs: it answers `--version` within 20 seconds.
///
/// # Errors
/// It is not there (`not_configured`), or it does not run.
pub fn qemu_ready(t: &Target) -> anyhow::Result<()> {
    let q = t.qemu_path()?;
    let limit = azlin_run_program::Time::AtMost(std::time::Duration::from_secs(20));
    let qemu = azlin_run_program::Program::named(&q);
    let system = &[azlin_run_program::SYSTEM];
    let ran = crate::ctx::program(qemu, ["--version"], system, limit).run()?;
    anyhow::ensure!(ran.went_well(), "{} {}", q.display(), ran.end);
    Ok(())
}

#[cfg(test)]
#[path = "vm_zst_tests.rs"]
mod zst_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// The Dell T640 (stage 0's server) boots the x86 image with its own consoles: iDRAC's VGA and
    /// its serial-over-LAN (COM2), which is last, so /dev/console; `test kernel` takes it as any
    /// profile, `dev up --vms` only the QEMU ones.
    #[test]
    fn the_t640_boots_the_x86_image_with_its_console_on_com2() {
        let t = Target::for_profile("t640-x86-v4-xfs12disk").expect("a profile");
        assert_eq!(
            (t.arch, t.image_slug().as_str()),
            (Arch::X86, "generic-x86-v1")
        );
        assert_eq!(t.qemu(), "qemu-system-x86_64");
        assert_eq!(t.console_port(), 1);
        let line = t.cmdline();
        let last = line.split_whitespace().rfind(|a| a.starts_with("console="));
        assert_eq!(last, Some("console=ttyS1,115200"), "{line}");
        assert_eq!(
            Target::parse("qemu-x86-v1-virtio").unwrap().console_port(),
            0
        );
        assert!(Target::for_profile("t641-x86-disk").is_err());
    }

    /// CPU vulnerability mitigations stay on for every VM (microcode ships with the image): no
    /// kernel command line, built-in or written by the image scripts, turns them off.
    #[test]
    fn no_target_boots_with_cpu_mitigations_off() {
        for t in Target::all() {
            assert!(!t.cmdline().contains("mitigations=off"), "{}", t.name());
        }
        let image = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../image");
        for f in ["build.sh", "mkdisk.sh", "mkiso.sh", "limine.conf"] {
            let text = std::fs::read_to_string(image.join(f)).expect(f);
            assert!(!text.contains("mitigations=off"), "image/{f}");
        }
    }

    /// The help never offers a profile the code refuses: every `--profile` lists exactly the
    /// checked-in profiles, `site create` needs one, the VM profiles are the QEMU ones, and the
    /// retired target names parse nowhere.
    #[test]
    fn every_profile_the_help_names_parses_and_no_other_does() {
        use clap::{CommandFactory, Parser};
        let cli = crate::ctl::Cli::command();
        for path in [
            &["site", "create"][..],
            &["site", "set"],
            &["node", "provision"],
            &["node", "move"],
            &["node", "set-site"],
            &["node", "add"],
            &["server", "add"],
        ] {
            let mut c = &cli;
            for p in path {
                c = c.find_subcommand(p).unwrap_or_else(|| panic!("{path:?}"));
            }
            let arg = c
                .get_arguments()
                .find(|a| a.get_id() == "profile")
                .unwrap_or_else(|| panic!("{path:?} has --profile"));
            let shown: Vec<String> = arg
                .get_possible_values()
                .iter()
                .map(|v| v.get_name().to_string())
                .collect();
            assert_eq!(shown, crate::ctl::profiles::slugs(), "{path:?}");
            assert!(
                c.get_arguments().all(|a| a.get_id() != "target"),
                "{path:?} still has --target"
            );
        }
        assert_eq!(
            Target::names(),
            ["qemu-arm64-v80-virtio", "qemu-x86-v1-virtio"]
        );
        for n in Target::names() {
            assert_eq!(Target::parse(n).unwrap().name(), n);
        }
        for retired in [
            "sx65",
            "generic-x86",
            "cloud-x86",
            "qemu-arm64",
            "t640-x86-v4-xfs12disk",
        ] {
            assert!(
                Target::parse(retired).is_err(),
                "{retired} is no VM profile"
            );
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
                .chain(["--profile".to_string(), t.to_string()])
                .collect()
        };
        let refs =
            |v: &Vec<String>| -> bool { parse(&v.iter().map(String::as_str).collect::<Vec<_>>()) };
        assert!(!refs(&with("cloud-x86")), "refused at parse time");
        assert!(!parse(&create), "site create needs --profile");
        assert!(refs(&with("t640-x86-v4-xfs12disk")));
        let docs = include_str!("../../../../docs/COMMANDS.md");
        for retired in [
            "sx65",
            "generic-x86 ",
            "--target cloud-x86",
            "--target qemu-arm64",
        ] {
            assert!(!docs.contains(retired), "COMMANDS.md still names {retired}");
        }
    }

    /// A VM's console log goes on over a restart (a crash, a drill's restart) instead of
    /// starting empty, so what led up to it is still there to read.
    #[test]
    fn the_console_log_is_appended_to_over_restarts() {
        let a = console_args(
            &Target::parse("qemu-x86-v1-virtio").unwrap(),
            Path::new("/x"),
        );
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
        let a = console_args(
            &Target::for_profile("t640-x86-v4-xfs12disk").unwrap(),
            Path::new("/x"),
        );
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
