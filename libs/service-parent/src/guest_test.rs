use super::*;
use azul_testroom::Room;

fn pairs(of: &[(&str, &str)]) -> Vec<(String, String)> {
    of.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect()
}

/// The words for the line, without the ones that name the file, and the text of the file.
fn given(open: &[(&str, &str)], hidden: &[(&str, &str)]) -> (Vec<String>, Option<String>) {
    let room = Room::new("guest");
    let file = room.join("variables");
    let mut words = words(&pairs(open), &pairs(hidden), &file).unwrap();
    if !file.exists() {
        assert!(!words.contains(&"--env-file".to_string()), "{words:?}");
        return (words, None);
    }
    assert_eq!(words.split_off(words.len() - 2), ["--env-file".to_string(), file.display().to_string()]);
    assert_eq!(fs::read_dir(&*room).unwrap().count(), 1, "the name under which it was written is gone");
    (words, Some(fs::read_to_string(&file).unwrap()))
}

#[test]
fn a_plain_value_stands_on_the_line_and_no_file_is_made() {
    let (words, file) = given(&[("PATH", "/usr/bin:/bin"), ("TITLE", "two words"), ("LINES", "a\nb"), ("X-Y", "1"), ("SUM", "a=b")], &[]);
    assert_eq!(words, ["--env", "PATH=/usr/bin:/bin", "--env", "TITLE=two words", "--env", "LINES=a\nb", "--env", "X-Y=1", "--env", "SUM=a=b"]);
    assert_eq!(file, None);
}

/// Wasmer refuses `--env FOO=` and cuts the blanks at the ends of a word.
#[test]
fn a_value_that_the_line_does_not_carry_goes_into_the_file_as_it_is() {
    let odd = [("EMPTY", ""), ("AFTER", "a "), ("BEFORE", " a"), ("LAST", "a\n"), ("ONLY", " \t"), ("WIDE", "a\u{a0}")];
    let (words, file) = given(&[&odd[..], &[("PLAIN", "a")]].concat(), &[]);
    assert_eq!(words, ["--env", "PLAIN=a"]);
    assert_eq!(file.as_deref(), Some("EMPTY=\"\"\nAFTER=\"a \"\nBEFORE=\" a\"\nLAST=\"a\\n\"\nONLY=\" \t\"\nWIDE=\"a\u{a0}\"\n"));
}

#[test]
fn a_secret_is_no_word_of_the_line() {
    let (words, file) = given(&[("NAME", "ada")], &[("KEY", "s3cret")]);
    assert_eq!((words, file.as_deref()), (vec!["--env".to_string(), "NAME=ada".to_string()], Some("KEY=\"s3cret\"\n")));
}

/// The engine reads the file as a shell reads such a file: a sign that means something there stands behind a backslash.
#[test]
fn a_value_cannot_add_a_variable_or_read_another_one() {
    assert_eq!(quoted("plain-1_2 #'"), "plain-1_2 #'");
    assert_eq!(quoted("a\"b\\c$d\ne"), "a\\\"b\\\\c\\$d\\ne");
    let (_, file) = given(&[], &[("A", "x\"\nLD_PRELOAD=\"/tmp/x"), ("B", "${A}")]);
    assert_eq!(file.as_deref(), Some("A=\"x\\\"\\nLD_PRELOAD=\\\"/tmp/x\"\nB=\"\\${A}\"\n"));
}

/// The engine lets the line win over the file, so an earlier value must not stay there.
#[test]
fn the_last_one_of_a_name_counts() {
    assert_eq!(given(&[("A", "1"), ("A", "")], &[]), (vec![], Some("A=\"\"\n".to_string())));
    assert_eq!(given(&[("A", ""), ("A", "2")], &[]), (vec!["--env".to_string(), "A=2".to_string()], None));
    assert_eq!(given(&[("A", "2")], &[("A", "old")]), (vec!["--env".to_string(), "A=2".to_string()], None));
}

/// One name that the engine cannot read in the file would make it refuse the whole file.
#[test]
fn a_name_that_the_file_does_not_take_is_an_error_that_names_it() {
    let room = Room::new("guest");
    let file = room.join("variables");
    for name in ["X-Y", "", " A", "1A", "A B", "Ä", "A=B", "A\nB"] {
        let said = words(&pairs(&[("GOOD", ""), (name, "")]), &[], &file).unwrap_err();
        assert!(matches!(&said, NotGiven::Name(named) if named == name), "{said:?}");
        assert!(said.to_string().contains(&format!("{name:?}")), "{said}");
    }
    assert!(!file.exists(), "a half set of variables was written");
}

#[test]
fn the_file_is_closed_and_written_again_only_for_other_values() {
    let room = Room::new("guest");
    let file = room.join("variables");
    let give = |value: &str| words(&[], &pairs(&[("A", value)]), &file).unwrap();
    give("1");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let first = fs::metadata(&file).unwrap();
        assert_eq!(first.mode() & 0o777, 0o400);
        give("1");
        assert_eq!(fs::metadata(&file).unwrap().ino(), first.ino(), "the same file, and not another one with its name");
    }
    // over a file that cannot be written
    give("2");
    assert_eq!(fs::read_to_string(&file).unwrap(), "A=\"2\"\n");
    // what an earlier process has left keeps nobody from a start
    let next = NEXT.load(Ordering::Relaxed);
    for number in next..next + 40 {
        fs::write(file.with_extension(format!("{}-{number}", std::process::id())), "left").unwrap();
    }
    give("3");
    assert_eq!(fs::read_to_string(&file).unwrap(), "A=\"3\"\n");
}

#[test]
fn a_folder_that_is_missing_is_a_fault_of_the_disk() {
    let room = Room::new("guest");
    let file = room.join("not-there/variables");
    assert!(matches!(words(&[], &pairs(&[("A", "1")]), &file), Err(NotGiven::Unwritten(at, _)) if at == file));
    // and with nothing to write it is not needed
    assert_eq!(words(&pairs(&[("A", "1")]), &[], &file).unwrap(), ["--env", "A=1"]);
}
