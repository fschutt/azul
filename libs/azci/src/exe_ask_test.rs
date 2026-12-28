use serde_json::json;

use super::*;
use crate::scratch::Scratch;

fn ask() -> Ask {
    Ask {
        kind: Kind { os: Os::Windows, cpu: Cpu::X86_64 },
        program: "app-tests.exe".to_string(),
        words: vec!["--exact".to_string(), "a \"b\" c\nd".to_string(), String::new()],
        variables: vec![("RUST_BACKTRACE".to_string(), "1".to_string())],
        abilities: vec![Ability::DotNet],
        seconds: 60,
    }
}

fn folder(name: &str) -> Scratch {
    let path = std::env::temp_dir().join(format!("azci-exe-ask-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    Scratch::new(path)
}

#[test]
fn a_question_comes_back_as_it_was_and_is_one_line() {
    let command = ask().to_command();
    assert!(is_ask(&command) && !command.contains('\n'));
    assert_eq!(Ask::parse(&command), Ok(ask()));
}

#[test]
fn a_question_with_anything_odd_is_refused() {
    let with = |change: &dyn Fn(&mut Ask)| {
        let mut one = ask();
        change(&mut one);
        Ask::parse(&one.to_command())
    };
    for program in ["", "../x", "/bin/sh", "a//b", "a\\b", "C:x", "nul", "a/COM1.exe", "x.exe ", "x.exe."] {
        assert!(with(&|a| a.program = program.to_string()).is_err(), "{program:?}");
    }
    for name in ["PATH", "Path", "LD_PRELOAD", "ld_library_path", "AZCI_HOME", "SystemRoot", "GITHUB_TOKEN", "my_secret", "SIGN_KEY", "Db_Password", "1A", "", "A-B", "A=B"] {
        assert!(with(&|a| a.variables = vec![(name.to_string(), "x".to_string())]).is_err(), "{name:?}");
    }
    assert!(with(&|a| a.variables = vec![("KEYBOARD".to_string(), "x".to_string())]).is_ok());
    assert!(with(&|a| a.words = vec!["x".to_string(); MOST_WORDS + 1]).is_err());
    assert!(with(&|a| a.words = vec!["a\0b".to_string()]).is_err());
    assert!(with(&|a| a.seconds = 0).is_err());
    // an ability is one of Windows, named once and known
    assert!(with(&|a| a.abilities.clear()).is_ok());
    assert!(with(&|a| a.abilities.push(Ability::DotNet)).is_err());
    assert!(with(&|a| a.kind.os = Os::Linux).unwrap_err().contains("Windows programs"));
    assert!(Ask::parse(&ask().to_command().replace("dotnet", "everything")).unwrap_err().contains("ability"));
    assert!(with(&|a| a.seconds = MOST_SECONDS + 1).is_err());
    assert!(Ask::parse("@azci-exe {}").is_err());
    assert!(Ask::parse("@azci-exe [[[").is_err());
    let later = ask().to_command().replace("\"v\":1", "\"v\":2");
    assert!(Ask::parse(&later).unwrap_err().contains("version"));
    let other = ask().to_command().replace("windows", "beos");
    assert!(Ask::parse(&other).is_err());
}

#[test]
fn every_reason_comes_back_and_an_unknown_one_stays_a_no() {
    let (win, arm) = (Kind { os: Os::Windows, cpu: Cpu::X86_64 }, Kind { os: Os::Linux, cpu: Cpu::Arm64 });
    let all = [
        No::Off,
        No::Sender,
        No::Wrong { program: win, machine: arm },
        No::OnlyPrograms,
        No::Secrets,
        No::NoWalls("no systemd".to_string()),
        No::List("mode 0644".to_string()),
        No::Question("what".to_string()),
        No::Unknown,
    ];
    for no in all {
        assert_eq!(No::from_json(&no.to_json()), no);
    }
    for odd in [json!({"why": "yes"}), json!({}), json!(null), json!({"why": "wrong", "program": {"os": "windows", "cpu": "mips"}})] {
        assert_eq!(No::from_json(&odd), No::Unknown);
    }
    assert_eq!(No::Wrong { program: win, machine: arm }.to_string(), "the program is for Windows on x86-64, and the machine is Linux on ARM64");
}

fn elf(machine: u16, kind: u16) -> Vec<u8> {
    let mut bytes = b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0".to_vec();
    bytes.extend(kind.to_le_bytes());
    bytes.extend(machine.to_le_bytes());
    bytes.resize(200, 0);
    bytes
}

fn pe(machine: u16, flags: u16, at: u32) -> Vec<u8> {
    let mut bytes = b"MZ".to_vec();
    bytes.resize(0x3c, 0);
    bytes.extend(at.to_le_bytes());
    bytes.resize(at as usize, 0);
    bytes.extend(b"PE\0\0");
    bytes.extend(machine.to_le_bytes());
    bytes.resize(at as usize + 22, 0);
    bytes.extend(flags.to_le_bytes());
    bytes
}

#[test]
fn the_first_bytes_say_for_what_a_program_is() {
    let folder = folder("heads");
    let says = |bytes: &[u8]| {
        let path = folder.join("x");
        std::fs::write(&path, bytes).unwrap();
        Kind::of_file(&path).unwrap()
    };
    let is = |os, cpu| FileSays::Program(Kind { os, cpu });
    assert_eq!(says(&elf(0x3E, 3)), is(Os::Linux, Cpu::X86_64));
    assert_eq!(says(&elf(0xB7, 2)), is(Os::Linux, Cpu::Arm64));
    assert_eq!(says(&elf(0x28, 2)), FileSays::Other);
    assert_eq!(says(&elf(0x3E, 1)), FileSays::Other);
    assert_eq!(says(&pe(0x8664, 0x22, 0x80)), is(Os::Windows, Cpu::X86_64));
    assert_eq!(says(&pe(0xAA64, 0x22, 0x1000)), is(Os::Windows, Cpu::Arm64));
    assert_eq!(says(&pe(0x14c, 0x22, 0x80)), FileSays::Other);
    assert_eq!(says(&pe(0x8664, 0x2022, 0x80)), FileSays::Library);
    // cut off, or pointing past the end
    assert_eq!(says(b"MZ"), FileSays::NoProgram);
    let mut far = pe(0x8664, 0x22, 0x80);
    far[0x3c..0x40].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(says(&far), FileSays::NoProgram);
    assert_eq!(says(&elf(0x3E, 3)[..17]), FileSays::Other);
    for text in [&b""[..], b"#!/bin/sh\necho\n", b"PK\x03\x04"] {
        assert_eq!(says(text), FileSays::NoProgram);
    }
}

#[test]
fn the_program_of_this_test_is_for_this_machine() {
    let me = std::env::current_exe().unwrap();
    assert_eq!(Kind::of_file(&me).unwrap(), FileSays::Program(Kind::here().unwrap()));
}

#[test]
fn a_job_for_one_windows_server_does_not_fit_another() {
    assert_eq!(fits_windows("windows-2022", Some(20348)), Fits::Yes);
    assert_eq!(fits_windows("windows-2022", Some(26100)), Fits::Other { is: "windows-2025".to_string() });
    assert_eq!(fits_windows("windows-latest", Some(26100)), Fits::Yes);
    assert_eq!(fits_windows("windows-2025", Some(26200)), Fits::Other { is: "Windows build 26200".to_string() });
    for (label, build) in [("windows-2022", None), ("windows-3000", Some(26100)), ("ubuntu-24.04", Some(26100))] {
        assert_eq!(fits_windows(label, build), Fits::NotKnown, "{label}");
    }
}
