use super::*;

const SECRET: &str = "pass 'word\" $x; äöü";

fn job(new: Option<&str>) -> Job {
    Job::new("& { irm 'https://example.com/x.ps1' | iex }", new.map(|new| Zeroizing::new(new.to_string())), 90).unwrap()
}

/// Takes a file apart as the script does it: the part that runs, and the values after the mark.
fn parts(file: &[u8]) -> (String, Vec<(String, String)>) {
    let text = std::str::from_utf8(file).unwrap();
    let (script, data) = text.split_once(MARK).unwrap();
    let rows = data.lines().filter_map(|row| row.split_once('=')).map(|(name, value)| (name.to_string(), value.to_string())).collect();
    (script.to_string(), rows)
}

#[test]
fn the_typed_line_fits_into_run() {
    let line = typed_line();
    // the box takes 259 characters
    assert!(line.len() <= 259 && line.is_ascii(), "{} characters", line.len());
    assert!(line.contains(MARK), "it runs the part before the data");
    assert_eq!(line.matches('"').count(), 2, "the text for PowerShell is one argument");
}

#[test]
fn the_script_has_the_mark_nowhere() {
    assert!(!SETUP.contains(MARK), "the starting line cuts the file at the first mark");
    assert!(SETUP.is_ascii(), "a script in another code page reads the same");
    assert!(SETUP.ends_with('\n'));
    let (script, _) = parts(&job(Some(SECRET)).file(true));
    assert_eq!(script, SETUP);
}

#[test]
fn the_values_are_base64_and_nothing_in_them_can_end_a_line() {
    let file = job(Some(SECRET)).file(true);
    let (_, rows) = parts(&file);
    let names: Vec<&str> = rows.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["start", "line", "seconds", "new"]);
    for (name, value) in &rows {
        assert!(value.bytes().all(|sign| sign.is_ascii_alphanumeric() || b"+/=".contains(&sign)), "{name}");
    }
    assert_eq!(rows[0].1, base64(START.as_bytes()));
    assert_eq!(rows[2].1, "OTA=");
    assert_eq!(rows[3].1, base64(SECRET.as_bytes()));
}

#[test]
fn the_password_is_gone_from_the_second_file() {
    let with = job(Some(SECRET));
    assert!(with.has_new_password());
    let (_, rows) = parts(&with.file(false));
    assert!(rows.iter().all(|(name, _)| name != "new"));
    assert!(!job(None).has_new_password());
    assert_eq!(*job(None).file(true), *with.file(false));
}

#[test]
fn base64_is_the_usual_one() {
    for (text, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
        assert_eq!(base64(text.as_bytes()), coded);
    }
    assert_eq!(base64(&[0xfb, 0xff, 0xfe]), "+//+");
}

#[test]
fn a_job_that_the_server_could_not_take_is_none() {
    for line in ["", "   ", "a\nb", "a\rb", "a\0b", &"x".repeat(4097)] {
        assert_eq!(Job::new(line, None, 1).err(), Some(NoJob::Line), "{line:?}");
    }
    for new in ["", "a\nb", "a\0", &"x".repeat(128)] {
        assert_eq!(Job::new("x", Some(Zeroizing::new(new.to_string())), 1).err(), Some(NoJob::Password));
    }
    assert!(Job::new(&"x".repeat(4096), Some(Zeroizing::new("ä".repeat(127))), 1).is_ok());
}

#[test]
fn the_debug_text_has_no_password() {
    let text = format!("{:?}", job(Some(SECRET)));
    assert!(!text.contains("word") && text.contains("(a new one)"), "{text}");
}

/// The script and its reader are two files: each line that one writes is one that the other knows.
#[test]
fn the_reader_knows_each_line_of_the_script() {
    let lines = [
        ("AZ-RDP=started", Said::Started), ("AZ-RDP=asking", Said::Asking), ("AZ-RDP=refused", Said::Refused), ("AZ-RDP=not-admin", Said::NotAdmin), ("AZ-NEW=done", Said::NewPasswordDone),
        ("AZ-NEW=refused", Said::NewPasswordRefused), ("AZ-RDP=running", Said::Running), ("AZ-RDP=late", Said::Late), ("AZ-RDP=broken", Said::Broken),
    ];
    for (line, said) in &lines {
        assert_eq!(Said::of(line), *said);
        assert!(SETUP.contains(&format!("Write-Answer '{line}'")), "{line}");
    }
    let written = SETUP.matches("Write-Answer 'AZ-").count();
    assert_eq!(written, lines.len(), "a line that is written and not read");
    assert!(SETUP.contains("'AZ-RDP=end ' + $child.ExitCode"));
}

#[test]
fn the_end_carries_a_number_of_windows() {
    assert_eq!(Said::of("AZ-RDP=end 0"), Said::End(0));
    assert_eq!(Said::of("AZ-RDP=end 101\r"), Said::End(101));
    // Windows ends a program that broke down with such numbers
    assert_eq!(Said::of("AZ-RDP=end -1073741819"), Said::End(-1_073_741_819));
    for line in ["AZ-RDP=end", "AZ-RDP=end x", "AZ-RDP=end 99999999999", "AZ-RDP=end 1 2", "az-rdp=started", "AZ-RDP=started ", "", "|x"] {
        assert_eq!(Said::of(line), Said::Unknown, "{line:?}");
    }
}

#[test]
fn a_text_of_the_server_cannot_move_the_cursor_or_turn_the_line() {
    assert_eq!(Said::of("| \u{1b}[2Jred\u{7}\t\u{202e}txt.exe\u{200b}"), Said::Text("[2Jredtxt.exe".to_string()));
    assert_eq!(Said::of("| AZ-RDP=end 0"), Said::Text("AZ-RDP=end 0".to_string()), "what the line prints is never a word of the script");
    let Said::Text(long) = Said::of(&format!("| {}", "ä".repeat(5000))) else { panic!("a text") };
    assert_eq!(long.chars().count(), MOST_TEXT);
}

#[test]
fn a_line_counts_when_its_end_is_there() {
    let mut reader = Reader::default();
    assert_eq!(reader.next(b""), None);
    assert_eq!(reader.next(b"AZ-RDP=sta"), None);
    assert_eq!(reader.next(b"AZ-RDP=started\n| a"), Some(Said::Started));
    assert_eq!(reader.next(b"AZ-RDP=started\n| a"), None);
    let whole = b"AZ-RDP=started\n| a\n| \xff\n";
    assert_eq!(reader.next(whole), Some(Said::Text("a".to_string())));
    assert_eq!(reader.next(whole), Some(Said::Text("\u{fffd}".to_string())));
    assert_eq!(reader.next(whole), None);
    // a server that makes the file shorter again
    assert_eq!(reader.next(b"x"), None);
}
