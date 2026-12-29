use super::*;

fn elf(kind: u16) -> Vec<u8> {
    let mut bytes = b"\x7fELF\x02\x01\x01".to_vec();
    bytes.resize(16, 0);
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(kind.to_le_bytes());
    bytes.resize(64, 0);
    bytes
}

/// The handler that the package qemu-user-static sets up for ARM64, as Linux shows it.
const QEMU_ARM64: &str = "enabled\ninterpreter /usr/libexec/qemu-binfmt/aarch64-binfmt-P\nflags: POCF\noffset 0\nmagic 7f454c460201010000000000000000000200b700\nmask ffffffffffffff00fffffffffffffffffeffffff\n";
const QEMU_X86: &str = "enabled\ninterpreter /usr/bin/qemu-i386-static\nflags: F\noffset 0\nmagic 7f454c4602010100000000000000000002000300\nmask ffffffffffffff00fffffffffffffffffeffffff\n";
const JAVA: &str = "enabled\ninterpreter /usr/bin/jexec\nflags: \noffset 0\nmagic cafebabe\n";

struct Bed {
    folder: PathBuf,
}

impl Drop for Bed {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

impl Bed {
    /// A checkout with programs for three processors, and the handlers of a machine that would emulate two of them.
    fn new(name: &str) -> Bed {
        let folder = std::env::temp_dir().join(format!("azci-processor-{name}-{}", std::process::id()));
        fs::create_dir_all(folder.join("checkout/tools")).unwrap();
        fs::create_dir_all(folder.join("handlers")).unwrap();
        let bed = Bed { folder };
        for (file, bytes) in [("intel", elf(62)), ("arm", elf(183)), ("small", elf(3)), ("tools/arm", elf(183)), ("text", b"hello".to_vec()), ("run.sh", b"#!/bin/sh\n./arm\n".to_vec())] {
            fs::write(bed.checkout().join(file), bytes).unwrap();
        }
        for (file, text) in [("qemu-aarch64", QEMU_ARM64), ("jexec", JAVA), ("status", "enabled\n"), ("register", "")] {
            fs::write(bed.folder.join("handlers").join(file), text).unwrap();
        }
        bed
    }

    fn checkout(&self) -> PathBuf {
        self.folder.join("checkout")
    }

    fn machine(&self, arch: Arch) -> Machine {
        Machine { system: Os::Linux, arch, handlers: self.folder.join("handlers") }
    }
}

#[test]
fn a_header_says_the_processor() {
    let one = |cpu| Header::Program(vec![cpu]);
    for (kind, cpu) in [(62, Cpu::X64), (3, Cpu::X86), (183, Cpu::Arm64), (40, Cpu::Arm32), (243, Cpu::Other(243))] {
        assert_eq!(Header::of(&elf(kind)), one(cpu));
    }
    // the other order of the bytes, as on s390x
    let mut big = elf(0);
    big[5] = 2;
    big[18..20].copy_from_slice(&22u16.to_be_bytes());
    assert_eq!(Header::of(&big), one(Cpu::Other(22)));
    assert_eq!(Header::of(&[0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0, 0, 1]), one(Cpu::Arm64));
    assert_eq!(Header::of(&[0xcf, 0xfa, 0xed, 0xfe, 7, 0, 0, 1]), one(Cpu::X64));
    // a file of a Mac for both
    let mut both = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 2];
    for kind in [0x0100_0007u32, 0x0100_000c] {
        both.extend(kind.to_be_bytes());
        both.extend([0; 16]);
    }
    assert_eq!(Header::of(&both), Header::Program(vec![Cpu::X64, Cpu::Arm64]));
    assert_eq!(Header::of(&[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 61, 0, 0]), Header::Nothing, "a class of Java");
    let mut windows = b"MZ".to_vec();
    windows.resize(0x3c, 0);
    windows.extend(0x40u32.to_le_bytes());
    windows.extend(b"PE\0\0\x64\xaa");
    assert_eq!(Header::of(&windows), one(Cpu::Arm64));
    assert_eq!(Header::of(b"#! /usr/bin/env bash\n"), Header::Script("/usr/bin/env".into()));
}

#[test]
fn a_header_that_is_cut_or_lies_is_nothing_and_no_panic() {
    for full in [elf(62), vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 9], b"MZ".iter().copied().chain([0xff; 70]).collect(), b"#!relative\n".to_vec(), b"#!".to_vec()] {
        for end in 0..full.len().min(19) {
            assert!(!matches!(Header::of(&full[..end]), Header::Program(cpus) if !cpus.is_empty()), "{end} of {full:?}");
        }
    }
    assert_eq!(Header::of(&[0xff; 100]), Header::Nothing);
}

#[test]
fn a_program_of_another_processor_does_not_start_although_a_handler_would_run_it() {
    let bed = Bed::new("handler");
    let (intel, arm) = (bed.machine(Arch::X64), bed.machine(Arch::Arm64));
    // Linux would hand the program to qemu
    assert!(handlers(&intel.handlers).iter().any(|handler| handler.takes(&elf(183)) && handler.interpreter.contains("aarch64")));
    let at = |name: &str| bed.checkout().join(name);
    let foreign = intel.check(&at("arm")).unwrap_err();
    assert_eq!((foreign.cpu, foreign.here), (Cpu::Arm64, Arch::X64));
    let said = foreign.to_string();
    assert!(said.contains("arm is a program for arm64") && said.contains("this machine is x64"), "{said}");
    assert_eq!(arm.check(&at("intel")).unwrap_err().cpu, Cpu::X64);
    for (machine, own) in [(&intel, "intel"), (&arm, "arm"), (&intel, "text"), (&bed.machine(this_arch()), "run.sh"), (&intel, "nowhere")] {
        assert_eq!(machine.check(&at(own)), Ok(()), "{own}");
    }
    // a pipe that nobody writes to does not hold the look at it
    #[cfg(unix)]
    {
        assert!(std::process::Command::new("mkfifo").arg(at("pipe")).status().unwrap().success());
        assert_eq!(intel.check(&at("pipe")), Ok(()));
    }
    // a script that an emulated program reads
    fs::write(at("script"), format!("#!{}\n", at("arm").display())).unwrap();
    assert_eq!(intel.check(&at("script")).unwrap_err().cpu, Cpu::Arm64);
    // one that names itself ends
    fs::write(at("round"), format!("#!{}\n", at("round").display())).unwrap();
    assert_eq!(intel.check(&at("round")), Ok(()));
}

#[test]
fn a_small_program_runs_by_the_processor_and_not_by_a_handler() {
    let bed = Bed::new("small");
    let (machine, small) = (bed.machine(Arch::X64), bed.checkout().join("small"));
    assert_eq!(machine.check(&small), Ok(()));
    fs::write(machine.handlers.join("qemu-i386"), QEMU_X86).unwrap();
    assert_eq!(machine.check(&small).unwrap_err().cpu, Cpu::X86);
    fs::write(machine.handlers.join("qemu-i386"), QEMU_X86.replace("enabled", "disabled")).unwrap();
    assert_eq!(machine.check(&small), Ok(()), "a handler that is switched off");
    assert_eq!(bed.machine(Arch::Arm64).check(&small).unwrap_err().cpu, Cpu::X86);
    // a Mac with an ARM processor has Rosetta for the large one, and nothing for the small one
    let mac = Machine { system: Os::Mac, ..bed.machine(Arch::X64) };
    assert_eq!(mac.check(&small).unwrap_err().cpu, Cpu::X86);
}

#[test]
fn the_programs_of_a_step_are_looked_at_before_it_starts() {
    let bed = Bed::new("step");
    let machine = bed.machine(Arch::X64);
    let look = |script: &str, below: &str, wanted: &Emulation| machine.check_script(script, &bed.checkout(), Path::new(below), wanted);
    let none = Emulation::default();
    for script in ["./arm --version", "make\nsudo ./arm", "x=1 \"./arm\"", "./intel && tools/arm"] {
        let foreign = look(script, "", &none).unwrap_err();
        assert_eq!(foreign.cpu, Cpu::Arm64, "{script}");
        assert!(!foreign.program.contains("checkout"), "as the step names it: {}", foreign.program);
    }
    assert!(look("./arm", "tools", &none).is_err());
    // one that is not there yet, one outside, and a name on the PATH are for the kernel
    for script in ["./made-later", "../checkout/arm", "arm", "$DIR/arm", "./intel", "cd tools"] {
        assert_eq!(look(script, "", &none), Ok(Runs::Itself), "{script}");
    }
}

#[test]
fn emulation_that_is_written_down_runs_and_is_told() {
    let bed = Bed::new("wanted");
    let machine = bed.machine(Arch::X64);
    let look = |script: &str, wanted: &Emulation| machine.check_script(script, &bed.checkout(), Path::new(""), wanted);
    let by_action = Emulation::of(["actions/checkout", "docker/setup-qemu-action"].into_iter(), &BTreeSet::new());
    let by_file = Emulation::of(std::iter::empty(), &BTreeSet::from([Arch::Arm64]));
    for wanted in [&by_action, &by_file] {
        assert_eq!(look("./arm", wanted), Ok(Runs::Emulated("arm64".to_string())));
        assert!(!wanted.box_is_closed());
    }
    // the file names one processor, and another is still refused
    fs::write(bed.checkout().join("riscv"), elf(243)).unwrap();
    assert!(look("./riscv", &by_file).is_err() && look("./riscv", &by_action).is_ok());
    // a step that starts the emulator itself needs no handler
    let none = Emulation::of(["docker/setup-buildx-action"].into_iter(), &BTreeSet::new());
    for script in ["qemu-aarch64 ./arm", "sudo /usr/bin/qemu-aarch64-static ./arm", "timeout 5 qemu-aarch64 ./arm"] {
        assert!(matches!(look(script, &none), Ok(Runs::Emulated(by)) if by.starts_with("qemu-aarch64")), "{script}");
    }
    assert!(none.box_is_closed());
    for script in ["qemu-img info disk.img", "qemu-system-aarch64 -version", "echo qemu-aarch64"] {
        assert_eq!(look(script, &none), Ok(Runs::Itself), "{script}");
    }
}

#[test]
fn an_older_linux_with_a_handler_makes_no_box() {
    let bed = Bed::new("older");
    let folder = bed.folder.join("handlers");
    let why = closes_by_itself(&folder).unwrap_err();
    assert!(why.contains("aarch64-binfmt-P") && why.contains("6.7") && why.contains("qemu-aarch64"), "{why}");
    fs::write(folder.join("qemu-aarch64"), "disabled\n").unwrap();
    assert_eq!(closes_by_itself(&folder), Ok(()), "a handler for Java is none for programs");
    assert_eq!(closes_by_itself(&bed.folder.join("nowhere")), Ok(()));
}

#[test]
fn a_machine_that_emulates_is_told_how_to_stop_it() {
    let bed = Bed::new("told");
    let folder = bed.folder.join("handlers");
    for (file, magic) in [("python3.13", "2b0e0d0a"), ("llvm-19-runtime.binfmt", "4243")] {
        fs::write(folder.join(file), format!("enabled\ninterpreter /usr/bin/{file}\nflags: \noffset 0\nmagic {magic}\n")).unwrap();
    }
    let names = named_well(handlers(&folder).into_iter().filter(Handler::is_for_programs).map(|handler| handler.name));
    assert_eq!(names, ["qemu-aarch64"], "Java, Python and LLVM are harmless");
    let line = emulates_line(&names).unwrap();
    assert!(line.contains("sudo sh -c") && line.contains("echo -1 > /proc/sys/fs/binfmt_misc/qemu-aarch64"), "{line}");
    assert_eq!(emulates_line(&[]), None);
    // the names come from another machine, and the line runs as root
    let bad = ["a'; rm x; '", "../../etc/passwd", "$(id)", "", ".hidden", "-x", "a b"].map(str::to_string);
    assert_eq!(named_well(bad.into_iter()), Vec::<String>::new());
    assert_eq!(named_well((0..99).map(|at| format!("qemu-{at}"))).len(), 16);
}

#[test]
fn a_handler_that_is_no_text_of_linux_is_none() {
    for text in ["", "enabled\n", "enabled\nmagic 7f4\n", "enabled\nmagic zz\n", "enabled\noffset x\nmagic 7f\n", "enabled\nextension .py\ninterpreter /usr/bin/python3\n"] {
        assert_eq!(Handler::parse("one", text), None, "{text:?}");
    }
    let far = Handler::parse("one", "enabled\ninterpreter /x\noffset 18446744073709551615\nmagic 7f45\n").unwrap();
    assert!(!far.takes(&elf(62)));
}

#[test]
fn the_kernel_refused_a_program_in_the_middle_of_a_step() {
    let bed = Bed::new("middle");
    let machine = bed.machine(Arch::X64);
    let look = |line: &str| machine.refused_in(&["Compiling".to_string(), line.to_string()], &bed.checkout(), Path::new(""));
    for line in ["/home/runner/script.sh: line 3: ./tools/arm: cannot execute binary file: Exec format error", "sh: 1: ./tools/arm: Exec format error"] {
        assert_eq!(look(line).unwrap().program, "./tools/arm", "{line}");
    }
    for line in ["bash: ./text: cannot execute binary file: Exec format error", "bash: ./intel: cannot execute binary file", "all is well"] {
        assert_eq!(look(line), None, "{line}");
    }
}

#[test]
fn the_machines_that_have_the_processor_are_named() {
    let network = |arch| named([("tower", Arch::X64), ("pi", Arch::Arm64), ("rack", Arch::Arm64)].into_iter().map(|(name, arch)| (name.to_string(), arch)), arch);
    assert_eq!(network(Arch::X64), "The machine tower of the network is x64");
    assert_eq!(network(Arch::Arm64), "The machines pi, rack of the network are arm64");
    assert_eq!(named(std::iter::empty(), Arch::Arm64), "No other machine of the network that answers is arm64");
}

#[test]
fn an_azci_for_another_processor_runs_no_job() {
    let other = if this_arch() == Arch::X64 { Arch::Arm64 } else { Arch::X64 };
    let why = itself_on(Some(other)).unwrap_err();
    assert!(why.contains(arch_name(other)) && why.contains(EMULATED), "{why}");
    assert_eq!(itself_on(Some(this_arch())), Ok(()));
    assert_eq!(itself_on(None), Ok(()), "a system that does not say it");
}
