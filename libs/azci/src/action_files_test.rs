use super::*;
use crate::scratch::Scratch;

fn scratch(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-action-files-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path)
}

fn pair(name: &str, value: &str) -> (String, String) {
    (name.to_string(), value.to_string())
}

#[test]
fn a_file_of_outputs_is_read_with_values_of_several_lines() {
    let text = "a=1\n\nb=x=y\nlong<<END\none=1\n\ntwo\nEND\nempty=\nwith space=z\r\nurl=https://x/?a<<b\n";
    assert_eq!(
        pairs(text).unwrap(),
        [pair("a", "1"), pair("b", "x=y"), pair("long", "one=1\n\ntwo"), pair("empty", ""), pair("with space", "z"), pair("url", "https://x/?a<<b")]
    );
    assert_eq!(pairs("").unwrap(), []);
    assert_eq!(pairs("none<<E\nE\n").unwrap(), [pair("none", "")]);
}

#[test]
fn a_line_that_is_not_understood_is_an_error() {
    for (text, says) in [("just words\n", "is not NAME=value"), ("=x\n", "has no name"), ("a<<END\nx\n", "has no end"), ("<<END\nEND\n", "NAME<<MARK"), ("a<<\n\n", "NAME<<MARK")] {
        let why = pairs(text).unwrap_err();
        assert!(why.contains(says), "{text:?}: {why}");
    }
    let many: String = (0..=MOST_NAMES).map(|n| format!("n{n}=1\n")).collect();
    assert!(pairs(&many).unwrap_err().contains("more than"));
}

#[test]
fn a_file_is_taken_once() {
    let work = scratch("take");
    fs::write(work.join(OUTPUT), "a=1\n").unwrap();
    assert_eq!(take(&work, OUTPUT).unwrap(), "a=1\n");
    assert_eq!(take(&work, OUTPUT).unwrap(), "");
    assert!(!work.join(OUTPUT).exists());
}

#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_a_file_is_not_followed() {
    let work = scratch("link");
    let outside = scratch("outside");
    fs::write(outside.join("key"), "KEY=private\n").unwrap();
    std::os::unix::fs::symlink(outside.join("key"), work.join(ENV)).unwrap();
    assert!(take(&work, ENV).unwrap_err().contains("is a link"));
    // a folder on the way that is a link is one too
    std::os::unix::fs::symlink(&*outside, work.join(".azci-job")).unwrap();
    assert!(take(&work, STATE).unwrap_err().contains("is a link"));
    assert!(folder_is_ours(&work).unwrap_err().contains("in the place"));
    assert_eq!(fs::read_to_string(outside.join("key")).unwrap(), "KEY=private\n");
}

#[test]
fn a_file_over_the_limit_is_refused_and_gone() {
    let work = scratch("large");
    fs::File::create(work.join(OUTPUT)).unwrap().set_len(MOST_BYTES + 1).unwrap();
    assert!(take(&work, OUTPUT).unwrap_err().contains("larger than 16 MiB"));
    assert_eq!(take(&work, OUTPUT).unwrap(), "");
}

#[test]
fn the_older_commands_are_read_from_a_line() {
    let mut stop = None;
    let mut read = |line: &str| command(line, &mut stop);
    assert_eq!(read("::set-output name=a::1%0A2%25\n"), Some(Said::Output("a".to_string(), "1\n2%".to_string())));
    assert_eq!(read("  ::save-state name=pid::7"), Some(Said::State("pid".to_string(), "7".to_string())));
    assert_eq!(read("::add-path::/work/bin"), Some(Said::Path("/work/bin".to_string())));
    assert_eq!(read("::add-mask::geheim"), Some(Said::Mask("geheim".to_string())));
    assert!(matches!(read("::set-env name=A::b"), Some(Said::Refused(_))));
    assert!(matches!(read("::set-output::b"), Some(Said::Refused(_))));
    for other in ["::error file=a.rs,line=1::broken", "::group::x", "text ::set-output name=a::b", "::", "plain"] {
        assert_eq!(read(other), None, "{other}");
    }
    // between the words nothing is a command
    assert_eq!(read("::stop-commands::word"), None);
    assert_eq!(read("::set-output name=a::1"), None);
    assert_eq!(read("::other::"), None);
    assert_eq!(read("::word::"), None);
    assert!(read("::set-output name=a::1").is_some());
}

#[test]
fn a_log_is_read_for_its_commands() {
    let folder = scratch("log");
    let log = folder.join("log");
    fs::write(&log, b"start\n::set-output name=a::1\n\xff\xfe::set-output name=no::1\n::add-mask::xyz\nend").unwrap();
    assert_eq!(commands_in(&log), [Said::Output("a".to_string(), "1".to_string()), Said::Mask("xyz".to_string())]);
    assert_eq!(commands_in(&folder.join("none")), []);
}

#[cfg(unix)]
#[test]
fn a_file_that_changes_while_it_is_taken_neither_holds_azci_nor_leads_it_out() {
    use crate::step_read::tests::{while_it_changes, OF_THE_PERSON};
    let (work, outside) = (scratch("swap"), scratch("swap-outside"));
    let (at, key) = (work.to_path_buf(), outside.join("file"));
    while_it_changes(&work, &outside, move |turn| {
        assert!(!take(&at, "in/file").is_ok_and(|text| text.contains(OF_THE_PERSON)), "turn {turn}");
        assert!(key.exists(), "turn {turn}: a file out of the job's folder is gone");
    });
}
