use super::*;

fn pairs(text: &str) -> Vec<(String, Option<String>)> {
    Settings::read(text).unwrap().0.into_iter().map(|one| (format!("{}|{}|{}", one.section, one.part.as_deref().unwrap_or("-"), one.name), one.value)).collect()
}

#[test]
fn a_file_is_read_as_git_reads_it() {
    let text = "\u{feff}# a line\r\n[Core]\r\n\tBare = false ; why\n  fileMode\n[remote \"a \\\"b\\\\c\"] url = \"x # y\"  z  \n[Branch.Main]\n merge = one \\\n   two\n\tdescription = a\\tb\\nc\\\"\n empty =\n";
    let want = [
        ("core|-|bare", Some("false")),
        ("core|-|filemode", None),
        ("remote|a \"b\\c|url", Some("x # y  z")),
        ("branch|main|merge", Some("one    two")),
        ("branch|main|description", Some("a\tb\nc\"")),
        ("branch|main|empty", Some("")),
    ];
    assert_eq!(pairs(text), want.map(|(name, value)| (name.to_string(), value.map(str::to_string))).to_vec());
}

#[test]
fn what_is_no_settings_file_is_refused_with_its_line() {
    let wrong = |text: &str| Settings::read(text).unwrap_err();
    assert_eq!(wrong("[core]\nurl = \"open\n"), Fault { line: 3, what: Wrong::Value });
    assert_eq!(wrong("[core]\nurl = a\\q\n").what, Wrong::Value);
    assert_eq!(wrong("name = 1\n"), Fault { line: 1, what: Wrong::Name });
    assert_eq!(wrong("[]\n").what, Wrong::Section);
    assert_eq!(wrong("[remote \"a\"\n").what, Wrong::Section);
    assert_eq!(wrong("[core]\n9 = 1\n").what, Wrong::Name);
    assert_eq!(wrong("[core]\na b\n").what, Wrong::Name);
}

#[test]
fn what_is_written_is_read_as_the_same() {
    let mut settings = Settings::default();
    settings.put("remote", Some("a\"b\\ c"), "url", "https://host/a b#c;d\"\\\n\te ");
    settings.put("core", None, "bare", "false");
    settings.put("credential", Some("https://host"), "helper", "");
    assert_eq!(Settings::read(&settings.written()).unwrap(), settings);
    // no text of a value makes another setting
    let mut planted = Settings::default();
    planted.put("remote", Some("o\n[core]"), "url", "x");
    planted.put("remote", Some("o"), "url\n[core]\n\tfsmonitor", "x");
    planted.put("remote", Some("o\"]\t[core"), "url", "x\"\n[core]\n\tfsmonitor = evil");
    let read = Settings::read(&planted.written()).unwrap();
    assert_eq!(read.0.len(), 1);
    assert_eq!(read.last("core", None, "fsmonitor"), None);
}

#[test]
fn what_git_prints_is_read_with_points_in_the_middle() {
    let settings = Settings::listed("core.bare\nfalse\0credential.https://git.host.helper\nstore\0url.git@host:.insteadOf\ngh:\0core.filemode\0http.extraheader\na: b\nc\0");
    assert_eq!(settings.last("credential", Some("https://git.host"), "helper"), Some("store"));
    assert_eq!(settings.last("url", Some("git@host:"), "insteadof"), Some("gh:"));
    assert_eq!(settings.last("http", None, "extraheader"), Some("a: b\nc"));
    assert_eq!(settings.is_on("core", None, "filemode"), Some(true));
    assert_eq!(settings.is_on("core", None, "bare"), Some(false));
    assert_eq!(settings.is_on("core", None, "other"), None);
}

#[test]
fn the_later_one_counts_and_parts_are_named_once() {
    let settings = Settings::read("[remote \"b\"]\nurl = 1\n[remote \"a\"]\nurl = 2\n[remote \"b\"]\nurl = 3\n").unwrap();
    assert_eq!(settings.parts("remote"), ["b", "a"]);
    assert_eq!(settings.last("remote", Some("b"), "url"), Some("3"));
    assert_eq!(settings.all("remote", Some("b"), "url").len(), 2);
}
