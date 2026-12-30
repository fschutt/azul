#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use super::*;
use crate::scratch::Scratch;

/// A folder of one test, in the target folder of the build (never in the temporary folder of the system).
fn work(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-kvm-{name}-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path)
}

fn wants(script: &str) -> Vec<(String, Want)> {
    needs_in_script(script, 0).into_iter().map(|f| (f.program, f.want)).collect()
}

// ---------------------------------------------------------------------------------------------
// which commands need the device

#[test]
fn qemu_with_a_word_for_kvm_needs_the_device() {
    for line in [
        "qemu-system-x86_64 -enable-kvm -m 2G disk.img",
        "qemu-system-x86_64 --enable-kvm disk.img",
        "qemu-system-aarch64 -accel kvm -M virt",
        "qemu-system-x86_64 -accel=kvm disk.img",
        "qemu-system-x86_64 -accel kvm:tcg disk.img",
        "qemu-system-x86_64 -machine q35,accel=kvm disk.img",
        "qemu-system-x86_64 -M pc,accel=kvm disk.img",
        "qemu-system-x86_64 -cpu host disk.img",
        "qemu-system-x86_64 -cpu host,+vmx disk.img",
        "qemu-system-x86_64 '-enable-kvm' disk.img",
        "qemu-system-x86_64 \"-accel\" 'kvm' disk.img",
        "/usr/bin/qemu-system-riscv64 -enable-kvm disk.img",
    ] {
        let found = needs_in_script(line, 0);
        assert_eq!(found.len(), 1, "{line}: {found:?}");
        assert_eq!(found[0].want, Want::Kvm, "{line}");
        assert!(found[0].replaces && found[0].note.contains(MARK), "{line}: {found:?}");
    }
}

#[test]
fn a_guest_that_starts_from_an_iso_a_disk_or_a_kernel_needs_the_device() {
    for line in [
        "qemu-system-x86_64 -cdrom azci.iso -boot d -m 4G -nographic",
        "qemu-system-x86_64 -m 4G -drive file=install.iso,media=cdrom",
        "qemu-system-x86_64 -m 2G install.iso",
        "qemu-system-x86_64 -m 2G disk.img",
        "qemu-system-x86_64 -hda disk.qcow2",
        "qemu-system-x86_64 -drive file=ubuntu.img,format=raw",
        "qemu-system-x86_64 --cdrom azci.iso",
        "qemu-system-x86_64 -cdrom 'AzCI Server.ISO'",
        "qemu-system-aarch64 -M virt -kernel Image -append console=ttyAMA0",
        "qemu-system-x86_64 -cpu max disk.vmdk",
        "sudo qemu-system-x86_64 -cdrom azci.iso",
        "bash -c 'qemu-system-x86_64 -cdrom azci.iso'",
    ] {
        let found = needs_in_script(line, 0);
        assert_eq!(found.len(), 1, "{line}: {found:?}");
        assert_eq!(found[0].want, Want::Kvm, "{line}");
        assert!(found[0].replaces && found[0].note.contains(MARK) && found[0].note.contains("starts a guest"), "{line}: {found:?}");
    }
}

#[test]
fn a_guest_that_names_the_emulator_and_a_qemu_with_no_guest_need_nothing() {
    for line in [
        "qemu-system-x86_64 -accel tcg -cdrom azci.iso",
        "qemu-system-x86_64 -accel=tcg disk.img",
        "qemu-system-x86_64 -machine q35,accel=tcg -m 2G install.iso",
        "qemu-system-x86_64 --accel tcg,thread=multi -hda disk.qcow2",
        "qemu-system-x86_64 --version",
        "qemu-system-x86_64 -machine help",
        "qemu-system-x86_64 -cpu max -m 2G",
        "qemu-img convert -O qcow2 azci.iso disk.qcow2",
        "xorriso -as mkisofs -o azci.iso tree",
    ] {
        assert_eq!(wants(line), Vec::<(String, Want)>::new(), "{line}");
    }
}

#[test]
fn a_linux_step_is_read_for_the_program_inside_it() {
    for line in [
        "@linux --until-line AZCI-KVM-OK --timeout 120 qemu-system-x86_64 -accel kvm -m 64",
        "@linux qemu-system-x86_64 -cdrom azci.iso -boot d",
        "@linux --timeout 600 qemu-system-x86_64 -m 4G install.iso",
        "@linux qemu-kvm disk.img",
    ] {
        let found = needs_in_script(line, 0);
        assert_eq!(found.len(), 1, "{line}: {found:?}");
        assert_eq!(found[0].want, Want::Kvm, "{line}");
        assert!(found[0].program.starts_with("qemu"), "{line}: {found:?}");
    }
    for line in ["@linux qemu-img create disk.img 1G", "@linux --timeout 5 qemu-system-x86_64 -accel tcg -cdrom azci.iso", "@linux", "@linux --timeout 5"] {
        assert_eq!(wants(line), Vec::<(String, Want)>::new(), "{line}");
    }
}

#[test]
fn qemu_with_no_guest_to_start_and_other_commands_need_nothing() {
    for line in [
        "qemu-system-x86_64 -accel tcg disk.img",
        "qemu-img create -f qcow2 disk.img 1G",
        "qemu-x86_64 ./hello",
        "cargo build --release",
        "ls -l",
        "echo /dev/kvm",
        "test -e /dev/kvm",
        "$QEMU -enable-kvm disk.img",
        "grep accel=kvm README.md",
        "bash script.sh qemu-kvm",
    ] {
        assert_eq!(wants(line), Vec::<(String, Want)>::new(), "{line}");
    }
}

#[test]
fn programs_that_always_start_a_guest_with_kvm_need_the_device() {
    for program in ["qemu-kvm", "kvm", "kvm-ok", "firecracker", "cloud-hypervisor", "crosvm", "virsh", "virt-install"] {
        let found = needs_in_script(&format!("{program} start vm"), 0);
        assert_eq!(found.len(), 1, "{program}: {found:?}");
        assert_eq!((found[0].program.as_str(), found[0].want, found[0].replaces), (program, Want::Kvm, true));
        assert!(found[0].note.starts_with(program) && found[0].note.contains(MARK), "{program}: {}", found[0].note);
    }
}

#[test]
fn wrappers_pipes_and_lists_do_not_hide_the_device() {
    for line in [
        "sudo -E qemu-system-x86_64 -enable-kvm disk.img",
        "timeout 60 qemu-kvm disk.img",
        "env FOO=1 qemu-system-aarch64 -accel kvm disk.img",
        "nohup qemu-system-x86_64 -enable-kvm disk.img &",
        "cd vm && qemu-system-x86_64 -enable-kvm disk.img",
        "echo go | qemu-system-x86_64 -enable-kvm -",
        "true; qemu-kvm x",
        "if true; then qemu-kvm x; fi",
        "OUT=$(qemu-system-x86_64 -enable-kvm -version)",
        "QEMU_AUDIO_DRV=none qemu-kvm x",
    ] {
        let found = wants(line);
        assert!(!found.is_empty() && found.iter().all(|(_, want)| *want == Want::Kvm), "{line}: {found:?}");
    }
}

#[test]
fn a_shell_with_c_is_read_inside_it() {
    for line in [
        "bash -c 'qemu-system-x86_64 -enable-kvm disk.img'",
        "sh -c \"qemu-kvm disk.img\"",
        "bash -lc 'cd vm && qemu-kvm disk.img'",
        "bash -o pipefail -c 'qemu-kvm x'",
        "bash -euo pipefail -c 'qemu-kvm x'",
        "bash -O globstar --rcfile f -c 'qemu-kvm x'",
        "sudo bash -c 'qemu-kvm x'",
        "bash -ec 'true; qemu-kvm x'",
        "dash -c 'qemu-kvm x'",
        "bash -c \"sh -c 'qemu-kvm x'\"",
        "/bin/bash -c 'qemu-kvm x'",
    ] {
        let found = wants(line);
        assert!(!found.is_empty() && found.iter().all(|(program, want)| program.starts_with("qemu") && *want == Want::Kvm), "{line}: {found:?}");
    }
    // a script by its name is the business of the reader of scripts, and a shell without -c has no script text
    assert!(wants("bash run-vm.sh").is_empty());
    assert!(wants("bash -x run-vm.sh").is_empty());
    assert!(wants("bash -c").is_empty());
}

#[test]
fn nested_shells_are_read_eight_levels_deep_and_no_deeper() {
    assert_eq!(DEEPEST_INLINE, 8);
    assert_eq!(needs_in_script("bash -c 'qemu-kvm x'", DEEPEST_INLINE - 1).len(), 1);
    assert!(needs_in_script("bash -c 'qemu-kvm x'", DEEPEST_INLINE).is_empty());
    // three levels by hand
    assert_eq!(wants("bash -c \"sh -c 'dash -c \\\"qemu-kvm x\\\"'\""), [("qemu-kvm".to_string(), Want::Kvm)]);
}

#[test]
fn a_command_that_names_the_device_needs_it_and_is_still_what_it_is() {
    let found = needs_in_script("docker run --device /dev/kvm img", 0);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].program.as_str(), found[0].want, found[0].replaces), ("docker", Want::Kvm, false));
    assert!(found[0].note.contains(MARK));
    assert_eq!(wants("sudo chmod 666 /dev/kvm"), [("chmod".to_string(), Want::Kvm)]);
    assert_eq!(wants("docker run --device '/dev/kvm' img").len(), 1);
}

#[test]
fn programs_of_the_kernel_of_the_host_are_not_kvm() {
    for line in ["qemu-nbd -c /dev/nbd0 disk.img", "losetup -f disk.img", "sudo modprobe nbd", "insmod x.ko", "rmmod x", "nbd-client host 10809 /dev/nbd0"] {
        let found = needs_in_script(line, 0);
        assert_eq!(found.len(), 1, "{line}: {found:?}");
        assert_eq!(found[0].want, Want::Kernel, "{line}");
        assert!(found[0].note.contains("real host") && !found[0].note.contains(MARK), "{line}: {}", found[0].note);
    }
}

#[test]
fn the_sentence_of_a_refusal_names_the_device_and_this_machine() {
    let probe = || Probe {
        device: false,
        opens: None,
        cpu: Some(false),
        hypervisor: Some(true),
        in_group: None,
        usable: false,
        why: "there is no /dev/kvm: this is a guest".to_string(),
    };
    let said = refusal("qemu-system-x86_64 -enable-kvm disk.img", probe).unwrap();
    assert!(said.starts_with("qemu-system-x86_64 needs /dev/kvm: it runs natively on a node with /dev/kvm; it is not run in WebAssembly."), "{said}");
    assert!(said.contains("This machine: there is no /dev/kvm: this is a guest."), "{said}");
    // only a command that needs the device is refused, and the probe is not asked for any other
    assert!(refusal("cargo test -p azul-layout", || panic!("the probe was asked")).is_none());
    assert!(refusal("losetup -f disk.img", || panic!("the probe was asked")).is_none());
    assert!(refusal("qemu-system-x86_64 --version", || panic!("the probe was asked")).is_none());
    assert!(refusal("qemu-system-x86_64 -accel tcg -cdrom azci.iso", || panic!("the probe was asked")).is_none());
    // an iso that the machine starts as a guest is refused with the same sentence
    assert!(refusal("qemu-system-x86_64 -cdrom azci.iso -m 4G", probe).unwrap().starts_with("qemu-system-x86_64 needs /dev/kvm"));
}

// ---------------------------------------------------------------------------------------------
// what a machine says

const CPU_INTEL: &str = "processor\t: 0\nflags\t\t: fpu vme sse vmx lm\n";
const CPU_GUEST: &str = "processor\t: 0\nflags\t\t: fpu sse hypervisor lm\n";
const CPU_PLAIN: &str = "processor\t: 0\nflags\t\t: fpu sse lm\n";
const STATUS: &str = "Name:\tazci\nGid:\t1000\t1000\t1000\t1000\nGroups:\t4 24 1000\n";

fn places(dir: &Path, device: bool, cpu: &str) -> Places {
    let device_path = dir.join("fake-kvm");
    if device {
        fs::write(&device_path, "").unwrap();
    }
    fs::write(dir.join("fake-cpuinfo"), cpu).unwrap();
    fs::write(dir.join("fake-status"), STATUS).unwrap();
    Places { device: device_path, cpuinfo: dir.join("fake-cpuinfo"), status: dir.join("fake-status") }
}

#[test]
fn a_device_that_opens_is_usable() {
    let keep1 = work("probe-usable");
    let probe = probe_at(&places(&keep1, true, CPU_INTEL));
    assert_eq!((probe.device, probe.opens, probe.usable), (true, Some(true), true));
    assert_eq!((probe.cpu, probe.hypervisor), (Some(true), Some(false)));
    assert!(probe.why.contains("opens for reading and writing"), "{}", probe.why);
}

#[test]
fn no_device_says_why_from_the_cpu_flags() {
    let keep2 = work("probe-module");
    let intel = probe_at(&places(&keep2, false, CPU_INTEL));
    assert_eq!((intel.device, intel.opens, intel.usable), (false, None, false));
    assert!(intel.why.contains("module kvm_intel or kvm_amd is not loaded"), "{}", intel.why);
    let keep3 = work("probe-nested");
    let guest = probe_at(&places(&keep3, false, CPU_GUEST));
    assert_eq!((guest.cpu, guest.hypervisor), (Some(false), Some(true)));
    assert!(guest.why.contains("nested virtualisation is off"), "{}", guest.why);
    let keep4 = work("probe-plain");
    let plain = probe_at(&places(&keep4, false, CPU_PLAIN));
    assert!(plain.why.contains("no vmx or svm flag"), "{}", plain.why);
    // another system: no flags to read
    let keep5 = work("probe-other");
    let mut other = places(&keep5, false, CPU_PLAIN);
    other.cpuinfo = keep5.join("there-is-no-such-file");
    let probe = probe_at(&other);
    assert_eq!((probe.cpu, probe.hypervisor), (None, None));
    assert_eq!(probe.why, "there is no /dev/kvm on this machine");
}

#[test]
fn a_device_that_does_not_open_is_not_usable() {
    // a folder is there and does not open for writing, as a device that this user may not open
    let dir = work("probe-folder");
    let mut here = places(&dir, false, CPU_INTEL);
    here.device = dir.join("a-folder");
    fs::create_dir_all(&here.device).unwrap();
    let probe = probe_at(&here);
    assert_eq!((probe.device, probe.opens, probe.usable), (true, Some(false), false));
    assert!(probe.why.starts_with("/dev/kvm is there and"), "{}", probe.why);
}

#[cfg(unix)]
#[test]
fn a_device_without_permission_says_the_group() {
    use std::os::unix::fs::PermissionsExt;
    let dir = work("probe-denied");
    let here = places(&dir, true, CPU_INTEL);
    fs::set_permissions(&here.device, fs::Permissions::from_mode(0o000)).unwrap();
    let probe = probe_at(&here);
    if probe.usable {
        println!("skipped: this user opens a file with no permission at all (root)");
        return;
    }
    assert_eq!((probe.device, probe.opens), (true, Some(false)));
    assert!(probe.why.starts_with("/dev/kvm is there and this user"), "{}", probe.why);
    assert!(probe.in_group.is_some(), "the status file has the groups");
}

#[test]
fn a_node_says_what_it_measured_in_two_lines() {
    let yes = Probe { device: true, opens: Some(true), cpu: Some(true), hypervisor: Some(false), in_group: Some(true), usable: true, why: "ok".to_string() };
    assert_eq!(facts_lines(&yes), "kvm=yes\nkvm_why=ok\n");
    let no = Probe { device: false, opens: None, cpu: None, hypervisor: None, in_group: None, usable: false, why: "there is no /dev/kvm on this machine".to_string() };
    assert_eq!(facts_lines(&no), "kvm=no\nkvm_why=there is no /dev/kvm on this machine\n");
}

// ---------------------------------------------------------------------------------------------
// the sector

/// The sector run by a small model of the eleven instructions it holds: what it writes to which port.
fn run_sector(sector: &[u8; 512]) -> (Vec<u8>, u16) {
    let (mut ip, mut si, mut dx, mut al, mut zero) = (0usize, 0usize, 0u16, 0u8, false);
    let mut out = Vec::new();
    for _ in 0..10_000 {
        match sector[ip] {
            0xFA => ip += 1,
            0x31 if sector[ip + 1] == 0xC0 => ip += 2,
            0x8E if sector[ip + 1] == 0xD8 => ip += 2,
            0xBA => {
                dx = u16::from_le_bytes([sector[ip + 1], sector[ip + 2]]);
                ip += 3;
            }
            0xBE => {
                si = usize::from(u16::from_le_bytes([sector[ip + 1], sector[ip + 2]])) - 0x7C00;
                ip += 3;
            }
            0xAC => {
                al = sector[si];
                si += 1;
                ip += 1;
            }
            0x08 if sector[ip + 1] == 0xC0 => {
                zero = al == 0;
                ip += 2;
            }
            0x74 => {
                let rel = isize::from(sector[ip + 1] as i8);
                ip = if zero { (ip as isize + 2 + rel) as usize } else { ip + 2 };
            }
            0xEE => {
                out.push(al);
                ip += 1;
            }
            0xEB => {
                let rel = isize::from(sector[ip + 1] as i8);
                ip = (ip as isize + 2 + rel) as usize;
            }
            0xF4 => return (out, dx),
            other => panic!("the byte {other:#x} at {ip:#x} is not in the listing"),
        }
    }
    panic!("the sector does not halt")
}

#[test]
fn the_boot_sector_is_512_bytes_with_the_signature_and_the_marker() {
    assert_eq!(BOOT_SECTOR.len(), 512);
    assert_eq!(&BOOT_SECTOR[510..], &[0x55u8, 0xAA][..]);
    assert_eq!(&BOOT_SECTOR[..CODE.len()], &CODE[..]);
    let text = &BOOT_SECTOR[CODE.len()..CODE.len() + TEXT.len()];
    assert_eq!(text, b"AZCI-KVM-OK\n\0");
    assert_eq!(&text[..MARKER.len()], MARKER.as_bytes());
    // `mov si` points at the text, which stands right behind the code
    assert_eq!(usize::from(u16::from_le_bytes([CODE[9], CODE[10]])), 0x7C00 + CODE.len());
    assert!(BOOT_SECTOR[CODE.len() + TEXT.len()..510].iter().all(|b| *b == 0));
}

#[test]
fn the_boot_sector_writes_the_marker_to_the_first_serial_port_and_halts() {
    let (out, port) = run_sector(&BOOT_SECTOR);
    assert_eq!(port, 0x3F8);
    assert_eq!(out, b"AZCI-KVM-OK\n");
}

#[test]
fn the_boot_sector_boots_under_tcg_when_qemu_is_installed() {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let Some(qemu) = find_on_path(QEMU, &path) else {
        leave_out(Needs::Qemu, &format!("{QEMU} is not on PATH"));
        return;
    };
    let (boot, _) = boot_in_folder(&work("tcg"), &qemu, &path, "tcg", Duration::from_secs(30), false);
    match boot {
        Boot::Booted { ms } => println!("boot sector under TCG: {MARKER} after {ms} ms (measured, {})", qemu.display()),
        other => panic!("boot sector under TCG: {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// the self-test with a stand-in for qemu

#[cfg(unix)]
mod stand_in {
    use super::*;

    /// The words of qemu that no flag of azci changes, as they are written.
    pub const FIXED: [&str; 13] =
        ["-accel", "kvm", "-machine", "pc", "-m", "16", "-display", "none", "-monitor", "none", "-no-reboot", "-serial", "-drive"];

    /// What every stand-in does first: it finds the files of the test from its words.
    const START: &str = r##"
for a in "$@"; do case "$a" in file:*) serial="${a#file:}";; esac; done
dir="${serial%/*}"
echo $$ > "$dir/pid"
ps -o pgid= -p $$ > "$dir/pgid"
for a in "$@"; do case "$a" in *kvm-test*) ;; *) echo "$a" >> "${dir%/*}/words.txt";; esac; done
"##;

    /// A folder with a program called qemu-system-x86_64 that runs `body`; the answer is the PATH for the test.
    pub fn program(dir: &Path, body: &str) -> OsString {
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let file = bin.join(QEMU);
        crate::scratch::write_exe(&file, &format!("#!/bin/sh\n{START}{body}\n")).unwrap();
        OsString::from(format!("{}:/usr/bin:/bin", bin.display()))
    }

    /// Whether a process runs (a zombie does not).
    pub fn alive(pid: &str) -> bool {
        let out = std::process::Command::new("ps").args(["-o", "stat=", "-p", pid]).stdin(Stdio::null()).stderr(Stdio::null()).output().unwrap();
        let state = String::from_utf8_lossy(&out.stdout).trim().to_string();
        !state.is_empty() && !state.starts_with('Z')
    }

    pub fn gone(pid: &str) -> bool {
        for _ in 0..120 {
            if !alive(pid) {
                return true;
            }
            thread::sleep(Duration::from_millis(25));
        }
        false
    }

    pub fn fake(dir: &Path, device: bool) -> Places {
        places(dir, device, CPU_INTEL)
    }

    /// The self-test again when the program was busy for the moment it was written (a fork of another test holds the file open).
    pub fn run(root: &Path, path: &OsStr, here: &Places, keep: bool, limit: Duration) -> Report {
        for _ in 0..5 {
            let report = self_test(root, path, here, keep, limit);
            match &report.boot {
                Boot::Failed(why) if why.contains("busy") => thread::sleep(Duration::from_millis(100)),
                _ => return report,
            }
        }
        self_test(root, path, here, keep, limit)
    }

    /// The folders of the test that are still there.
    pub fn leftovers(root: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(root.join("kvm-test"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

#[cfg(unix)]
const BOOTS: &str = "echo AZCI-KVM-OK > \"$serial\"\nsleep 30\n";

#[cfg(unix)]
#[test]
fn a_guest_that_writes_the_marker_has_booted_and_its_files_are_removed() {
    let root = work("booted");
    let path = stand_in::program(&root, BOOTS);
    let report = stand_in::run(&root, &path, &stand_in::fake(&root, true), false, Duration::from_secs(10));
    assert!(matches!(report.boot, Boot::Booted { .. }), "{:?}", report.boot);
    assert_eq!(report.code(), 0);
    assert!(report.probe.usable);
    assert!(report.qemu.as_ref().is_some_and(|q| q.ends_with(QEMU)));
    assert_eq!(report.kept, None);
    assert_eq!(stand_in::leftovers(&root), Vec::<String>::new(), "the folder of the test is removed again");
    // the words are the fixed words and the two files, and the same every time
    let words = fs::read_to_string(root.join("kvm-test/words.txt")).unwrap();
    let seen: Vec<&str> = words.lines().collect();
    assert_eq!(seen, stand_in::FIXED, "only the words that hold no folder are written down");
    let text = report.text();
    assert!(text.contains("boot with KVM: AZCI-KVM-OK after "), "{text}");
    assert!(text.contains("every line was measured on this machine just now"), "{text}");
}

#[cfg(unix)]
#[test]
fn no_flag_of_azci_reaches_the_words_of_qemu() {
    let root = work("fixed-words");
    let path = stand_in::program(&root, BOOTS);
    let here = stand_in::fake(&root, true);
    let first = stand_in::run(&root, &path, &here, false, Duration::from_secs(10));
    let second = stand_in::run(&root, &path, &here, true, Duration::from_secs(10));
    assert!(matches!(first.boot, Boot::Booted { .. }) && matches!(second.boot, Boot::Booted { .. }), "{:?} {:?}", first.boot, second.boot);
    let words = fs::read_to_string(root.join("kvm-test/words.txt")).unwrap();
    let seen: Vec<&str> = words.lines().collect();
    let twice: Vec<&str> = stand_in::FIXED.iter().chain(stand_in::FIXED.iter()).copied().collect();
    assert_eq!(seen, twice);
    // the words with a file in them are the ones of guest_argv
    let kept = second.kept.clone().unwrap();
    let argv = guest_argv("kvm", &kept.join("serial.txt"), &kept.join("boot.img"));
    assert_eq!(argv.len(), 15);
    assert_eq!(argv[12], OsString::from(format!("file:{}", kept.join("serial.txt").display())));
    assert_eq!(argv[13], OsString::from("-drive"));
    assert_eq!(argv[14], OsString::from(format!("format=raw,file={}", kept.join("boot.img").display())));
    assert_eq!(fs::read(kept.join("boot.img")).unwrap(), BOOT_SECTOR.to_vec());
}

#[cfg(unix)]
#[test]
fn the_guest_runs_in_a_group_of_its_own_and_the_group_is_ended_with_it() {
    let root = work("group");
    let path = stand_in::program(&root, "sleep 30 &\necho $! >> \"$dir/pid\"\necho AZCI-KVM-OK > \"$serial\"\nwait\n");
    let report = stand_in::run(&root, &path, &stand_in::fake(&root, true), true, Duration::from_secs(10));
    assert!(matches!(report.boot, Boot::Booted { .. }), "{:?}", report.boot);
    let kept = report.kept.unwrap();
    let pids: Vec<String> = fs::read_to_string(kept.join("pid")).unwrap().lines().map(str::to_string).collect();
    assert_eq!(pids.len(), 2, "the guest and what it started: {pids:?}");
    let group = fs::read_to_string(kept.join("pgid")).unwrap().trim().to_string();
    assert_eq!(group, pids[0], "the guest leads a group of its own");
    let mine = std::process::Command::new("ps").args(["-o", "pgid=", "-p", &std::process::id().to_string()]).output().unwrap();
    assert_ne!(String::from_utf8_lossy(&mine.stdout).trim(), group, "it is not the group of azci");
    assert!(stand_in::gone(&pids[0]) && stand_in::gone(&pids[1]), "both processes are ended: {pids:?}");
}

#[cfg(unix)]
#[test]
fn a_guest_that_says_nothing_is_ended_when_the_time_is_up() {
    let root = work("hang");
    let path = stand_in::program(&root, "sleep 30 &\necho $! >> \"$dir/pid\"\nwait\n");
    let began = Instant::now();
    // long enough for a busy host to start both processes
    let report = stand_in::run(&root, &path, &stand_in::fake(&root, true), true, Duration::from_secs(4));
    assert_eq!(report.boot, Boot::Failed("no marker in 4 s".to_string()));
    assert_eq!(report.code(), 1);
    assert!(began.elapsed() < Duration::from_secs(20), "{:?}", began.elapsed());
    let pids: Vec<String> = fs::read_to_string(report.kept.unwrap().join("pid")).unwrap().lines().map(str::to_string).collect();
    assert_eq!(pids.len(), 2, "{pids:?}");
    assert!(stand_in::gone(&pids[0]) && stand_in::gone(&pids[1]), "the teardown ended both: {pids:?}");
}

#[cfg(unix)]
#[test]
fn a_qemu_that_refuses_kvm_gives_its_first_line_cleaned_and_cut() {
    let root = work("refuses");
    let path = stand_in::program(&root, "echo 'qemu-system-x86_64: -accel kvm: Could not access KVM kernel module: No such file or directory' >&2\necho 'second line' >&2\nexit 1\n");
    let report = stand_in::run(&root, &path, &stand_in::fake(&root, true), false, Duration::from_secs(10));
    let Boot::Failed(why) = &report.boot else { panic!("{:?}", report.boot) };
    assert!(why.starts_with("qemu ended with "), "{why}");
    assert!(why.ends_with("qemu-system-x86_64: -accel kvm: Could not access KVM kernel module: No such file or directory"), "{why}");
    assert!(!why.contains("second line"), "{why}");
    assert_eq!(report.code(), 1);
    assert_eq!(stand_in::leftovers(&root), Vec::<String>::new());

    let keep6 = work("refuses-long");
    let path = stand_in::program(&keep6, "printf 'bad\\033[31mcolour %0300d\\n' 0 >&2\nexit 1\n");
    let keep7 = work("refuses-long");
    let report = stand_in::run(&keep7, &path, &stand_in::fake(&keep7, true), false, Duration::from_secs(10));
    let Boot::Failed(why) = &report.boot else { panic!("{:?}", report.boot) };
    let line = why.rsplit_once(": ").unwrap().1;
    assert!(!line.contains('\u{1b}') && line.starts_with("bad[31mcolour 000"), "{why:?}");
    assert!(line.len() <= MOST_LINE, "{} bytes", line.len());
}

#[cfg(unix)]
#[test]
fn a_qemu_that_is_not_there_or_a_machine_without_the_device_is_not_run() {
    let root = work("not-run");
    let path = stand_in::program(&root, BOOTS);
    let here = stand_in::fake(&root, true);
    let missing = self_test(&root, OsStr::new("/there/is/no/such/folder"), &here, false, Duration::from_secs(1));
    assert_eq!(missing.boot, Boot::NotRun("qemu-system-x86_64 not found: apt install qemu-system-x86".to_string()));
    assert_eq!((missing.qemu.clone(), missing.code()), (None, 1));
    // the probe is still measured
    assert!(missing.probe.usable);
    // a file that is no program is not found either
    let plain = work("not-run-plain");
    fs::write(plain.join(QEMU), "x").unwrap();
    assert_eq!(find_on_path(QEMU, plain.as_os_str()), None);

    let keep8 = work("not-run-nodev");
    let no_device = self_test(&root, &path, &stand_in::fake(&keep8, false), false, Duration::from_secs(1));
    assert_eq!(no_device.boot, Boot::NotRun("no /dev/kvm on this machine".to_string()));
    assert!(no_device.text().contains("boot with KVM: not run: no /dev/kvm on this machine"), "{}", no_device.text());
    assert!(!root.join("kvm-test").exists(), "no guest was started, so there is no folder");
}

#[cfg(unix)]
#[test]
fn a_comma_in_the_folder_of_the_store_is_refused_before_a_guest_starts() {
    let root = work("comma,here");
    let path = stand_in::program(&root, BOOTS);
    let report = self_test(&root, &path, &stand_in::fake(&root, true), false, Duration::from_secs(1));
    let Boot::Failed(why) = &report.boot else { panic!("{:?}", report.boot) };
    assert!(why.contains("comma") && why.contains("AZCI_HOME"), "{why}");
    assert!(!root.join("kvm-test").exists());
}

#[cfg(unix)]
#[test]
fn the_report_is_a_json_document_with_what_was_measured() {
    let root = work("json");
    let path = stand_in::program(&root, BOOTS);
    let report = stand_in::run(&root, &path, &stand_in::fake(&root, true), false, Duration::from_secs(10));
    let text = report.json();
    assert!(text.starts_with("{\n  \"") && text.ends_with("\n}"), "{text}");
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["measured"], true);
    assert_eq!((value["device"].clone(), value["opens"].clone(), value["usable"].clone()), (json!(true), json!(true), json!(true)));
    assert_eq!(value["cpu_vmx_or_svm"], true);
    assert_eq!(value["boot"]["state"], "booted");
    assert!(value["boot"]["ms"].is_u64(), "{text}");
    assert!(value["qemu"].as_str().is_some_and(|q| q.ends_with(QEMU)), "{text}");
    let none = self_test(&root, OsStr::new("/there/is/none"), &stand_in::fake(&root, true), false, Duration::from_secs(1)).json();
    let value: serde_json::Value = serde_json::from_str(&none).unwrap();
    assert_eq!((value["boot"]["state"].as_str(), value["boot"]["ms"].is_null(), value["qemu"].is_null()), (Some("not-run"), true, true));
}

// ---------------------------------------------------------------------------------------------
// what a test leaves behind

#[cfg(target_os = "linux")]
#[test]
fn the_leftovers_of_an_azci_that_is_gone_are_removed_and_nothing_else() {
    let root = work("sweep");
    let base = root.join("kvm-test");
    let gone = base.join("99999999-0");
    fs::create_dir_all(&gone).unwrap();
    for file in ["boot.img", "serial.txt", "stderr.txt"] {
        fs::write(gone.join(file), "x").unwrap();
    }
    fs::write(gone.join("owner"), "azci 99999999\n").unwrap();
    let live = base.join("1-1");
    fs::create_dir_all(&live).unwrap();
    fs::write(live.join("owner"), format!("azci {}\n", std::process::id())).unwrap();
    let foreign = base.join("notes");
    fs::create_dir_all(&foreign).unwrap();
    fs::write(foreign.join("file"), "x").unwrap();
    let lines = sweep(&root);
    assert_eq!(lines, ["removed the leftovers 99999999-0 of a test whose azci is gone"]);
    assert!(!gone.exists());
    assert!(live.join("owner").exists(), "the test of a running azci stays");
    assert!(foreign.join("file").exists(), "a folder that is not a test stays");
}

/// Waits until the command line of a process shows `needle`. `spawn` returns when the exec has replaced the memory of the child, a moment
/// before the kernel fills in its command line, and a read in that moment gives an empty text. The test waits for the text that the
/// sweep judges.
#[cfg(target_os = "linux")]
fn shows_in_command_line(pid: u32, needle: &str) {
    let began = Instant::now();
    loop {
        let line = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        if String::from_utf8_lossy(&line).contains(needle) {
            return;
        }
        assert!(began.elapsed() < Duration::from_secs(30), "after {:?} the command line of process {pid} reads {:?} while {needle:?} was awaited", began.elapsed(), String::from_utf8_lossy(&line));
        thread::yield_now();
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_guest_left_by_a_killed_azci_is_ended_only_when_its_command_line_is_the_one_of_the_test() {
    use std::os::unix::process::CommandExt;
    let root = work("sweep-guest");
    let folder = root.join("kvm-test/99999998-0");
    fs::create_dir_all(&folder).unwrap();
    let boot = folder.join("boot.img");
    fs::write(&boot, BOOT_SECTOR).unwrap();
    // a guest whose command line has the file of the test in it
    let mut guest = std::process::Command::new("sh").arg("-c").arg("sleep 30 & wait").arg(&boot).process_group(0).spawn().unwrap();
    shows_in_command_line(guest.id(), &boot.to_string_lossy());
    fs::write(folder.join("owner"), format!("azci 99999998\nqemu {}\n", guest.id())).unwrap();
    let lines = sweep(&root);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("and ended its guest"), "{lines:?}");
    let status = guest.wait().unwrap();
    assert!(!status.success(), "{status}");
    assert!(!folder.exists());

    // a process of another command line that has the number: left alone
    let other = root.join("kvm-test/99999997-0");
    fs::create_dir_all(&other).unwrap();
    let mut bystander = std::process::Command::new("sleep").arg("30").process_group(0).spawn().unwrap();
    shows_in_command_line(bystander.id(), "sleep");
    fs::write(other.join("owner"), format!("azci 99999997\nqemu {}\n", bystander.id())).unwrap();
    let lines = sweep(&root);
    assert_eq!(lines, ["removed the leftovers 99999997-0 of a test whose azci is gone"]);
    assert!(bystander.try_wait().unwrap().is_none(), "the process of another program is not ended");
    bystander.kill().unwrap();
    let _ = bystander.wait();
}

// ---------------------------------------------------------------------------------------------
// the commands

#[test]
fn setup_and_teardown_print_fixed_lines_and_azci_runs_none() {
    assert!(setup_text("azci-node").contains("useradd --system --create-home --home-dir /var/lib/azci-node --shell /usr/sbin/nologin --groups kvm azci-node\nchmod 700 /var/lib/azci-node"));
    assert!(teardown_text("bob").ends_with("userdel --remove bob"));
    for good in ["azci-node", "_x", "a", "a1_b-c"] {
        assert!(valid_user(good), "{good}");
    }
    let long = "a".repeat(33);
    for bad in ["", "Root", "1a", "a b", "a;b", "$(x)", "-r", long.as_str()] {
        assert!(!valid_user(bad), "{bad}");
    }
    let kept = work("verbs");
    let store = Store { root: kept.to_path_buf() };
    let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(command(&store, &args(&["setup", "--print"])).unwrap(), 0);
    assert_eq!(command(&store, &args(&["teardown", "--print", "--user", "bob"])).unwrap(), 0);
    assert!(command(&store, &args(&["setup"])).unwrap_err().contains("azci never runs these lines"));
    assert!(command(&store, &args(&["setup", "--print", "--user", "a b"])).is_err());
    assert!(command(&store, &args(&["setup", "--print", "--user"])).is_err());
    assert!(command(&store, &args(&["test", "--accel", "tcg"])).is_err(), "no flag chooses the accelerator");
    assert!(command(&store, &args(&["bogus"])).is_err());
    assert!(command(&store, &[]).is_err());
}

#[test]
fn this_file_starts_one_program_and_never_a_command_with_privileges() {
    let text = include_str!("kvm.rs");
    let code = text.split("#[cfg(test)]").next().unwrap();
    assert_eq!(code.matches("Command::new(").count(), 1, "qemu");
    assert_eq!(code.matches("sudo").count(), 0);
    assert_eq!(code.matches("useradd").count(), 1, "only in the line that is printed");
    assert_eq!(code.matches("userdel").count(), 1, "only in the line that is printed");
    assert_eq!(code.matches("temp_dir").count() + code.matches("\"/tmp").count(), 0, "the files are in the store");
    // the accelerator is a word of the code: the only call that starts the guest passes the one of the test
    assert_eq!(code.matches("\"kvm\", limit, keep").count(), 1);
}

#[test]
fn a_step_line_that_starts_a_guest_wants_the_device_and_the_facts_say_yes_or_no() {
    assert!(wants_device("@linux qemu-system-x86_64 -cdrom azci.iso"));
    assert!(wants_device("qemu-system-x86_64 -enable-kvm disk.img"));
    assert!(!wants_device("@linux qemu-img info disk.img"));
    assert!(!wants_device("echo hello"));
    assert!(yes_in_facts("cores=8\nkvm=yes\nkvm_why=/dev/kvm opens\n"));
    assert!(!yes_in_facts("cores=8\nkvm=no\nkvm_why=there is no /dev/kvm\n"));
    assert!(!yes_in_facts("cores=8\n"));
}

