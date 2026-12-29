use super::*;

/// An event as Windows Server 2025 wrote it, with fewer fields.
fn event(threat: &str, path: &str) -> String {
    format!(
        "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><EventID>1116</EventID></System><EventData><Data Name='Threat ID'>2147731250</Data><Data Name='Threat Name'>{threat}</Data><Data Name='Process Name'>C:\\Windows\\System32\\cmd.exe</Data><Data Name='Path'>{path}</Data><Data Name='Origin ID'>1</Data></EventData></Event>"
    )
}

const JOB: &str = r"C:\ProgramData\Azlin\azci\jobs\j24-pzsh-z4c";

fn stopped(file: &str, threat: &str) -> Stopped {
    Stopped { file: file.to_string(), threat: threat.to_string() }
}

#[test]
fn a_file_of_the_job_is_named_with_its_threat() {
    let said = event("Trojan:Win32/Bearfoos.A!ml", r"file:_C:\other\x.exe; file:_C:\ProgramData\Azlin\azci\jobs\j24-pzsh-z4c\work\x.exe");
    assert_eq!(read(&said, JOB), [stopped(r"work\x.exe", "Trojan:Win32/Bearfoos.A!ml")]);
    assert_eq!(read(&said, &format!("{}\\", JOB.to_uppercase())).len(), 1);
}

#[test]
fn a_process_of_the_job_is_named_by_its_program() {
    let path = r"behavior:_process: C:\ProgramData\Azlin\azci\jobs\j24-pzsh-z4c\work\x.exe, pid:1176:335023664076665; process:_pid:1176,ProcessStart:134429698686286063";
    assert_eq!(read(&event("Behavior:Win32/Bitsauteur.AM", path), JOB), [stopped(r"work\x.exe", "Behavior:Win32/Bitsauteur.AM")]);
}

#[test]
fn what_belongs_to_others_is_not_told() {
    for path in [r"file:_C:\ProgramData\Azlin\azci\jobs\j24-pzsh-z4cd\work\x.exe", r"file:_C:\ProgramData\Azlin\azci\jobs\other\work\x.exe", "", "file:_", "\u{e4}; \u{f6}:_\u{fc}"] {
        assert_eq!(read(&event("T", path), JOB), [], "{path}");
    }
    for broken in ["", "<Event>", "<Data Name='Threat Name'>x", "<Data Name='Path'>file:_C:\\x</Data>"] {
        assert_eq!(read(broken, JOB), []);
    }
}

#[test]
fn a_name_cannot_write_on_the_terminal() {
    let said = read(&event("a &amp;lt; b", &format!("file:_{JOB}\\work\\\u{1b}[2Jx{}.exe", "y".repeat(500))), JOB);
    assert_eq!(said[0].threat, "a &lt; b");
    assert!(said[0].file.starts_with(r"work\?[2Jx") && said[0].file.chars().count() == LONGEST);
}

#[test]
fn many_files_are_one_sentence() {
    let all: Vec<Stopped> = (0..5).map(|n| stopped(&format!("{n}.exe"), "T")).collect();
    assert_eq!(sentence(&all[..1]).unwrap(), "Defender stopped 0.exe (T)");
    assert_eq!(sentence(&all).unwrap(), "Defender stopped 0.exe (T), 1.exe (T), 2.exe (T), 2 more");
    assert_eq!(sentence(&[]), None);
}

#[test]
fn two_errors_of_windows_come_from_a_virus_scanner() {
    assert!(held_back(r"C:\x\a.part: Operation did not complete (os error 225)") && held_back("x (os error 226)"));
    assert!(!held_back("x (os error 22)") && !held_back("225"));
}

/// The event log can be read, and for a folder that does not exist it has no entry.
#[test]
fn the_event_log_is_read() {
    events(3_600_000).unwrap();
    let at = At::Job(Path::new(r"C:\nobody\has\this"));
    assert_eq!(Since::now().said(at), None);
    assert_eq!(Since::now().instead_of("no room".to_string(), at), "no room");
}
