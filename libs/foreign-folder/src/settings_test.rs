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
    let named = |bytes: usize| Settings::read(&format!("[core]\n[url \"{0}\"]\n[{0}]\n", "n".repeat(bytes))).map(|_| ());
    assert_eq!(named(LONGEST_NAME), Ok(()));
    assert_eq!(named(LONGEST_NAME + 1), Err(Fault { line: 2, what: Wrong::LongName }));
    let many = |count: usize| Settings::read(&format!("[core]\n{}", "a\n".repeat(count))).map(|all| all.0.len());
    assert_eq!(many(MOST_SETTINGS), Ok(MOST_SETTINGS));
    assert_eq!(many(MOST_SETTINGS + 1).unwrap_err().what, Wrong::TooMany);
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

/// With a copy for each line these 200 KB of text are 400 MB in memory.
#[test]
fn what_stands_above_many_settings_is_kept_once_and_written_once() {
    let name = "n".repeat(4_000);
    let text = format!("[submodule \"{name}\"]\n{}", "a\n".repeat(100_000));
    let read = Settings::read(&text).unwrap();
    let mut put = Settings::default();
    for _ in 0..100_000 {
        put.put("submodule", Some(&name), "a", "true");
    }
    for settings in [read, put] {
        assert_eq!(settings.0.len(), 100_000);
        let part = |one: &Setting| one.part.clone().unwrap().0;
        let first = &settings.0[0];
        assert!(settings.0.iter().all(|one| Arc::ptr_eq(&one.section.0, &first.section.0) && Arc::ptr_eq(&part(one), &part(first))));
        assert_eq!(settings.written().len(), "[submodule \"\"]\n".len() + 4_000 + 100_000 * "\ta = \"true\"\n".len());
    }
}

/// A setting that is left out does not take the line above it along.
#[test]
fn each_setting_is_written_below_its_own_name() {
    let mut settings = Settings::default();
    for (part, name) in [(Some("a"), "x"), (Some("a"), "y"), (Some("b"), "no name"), (Some("b"), "z"), (None, "z"), (Some("a"), "x")] {
        settings.put("s", part, name, "1");
    }
    assert_eq!(settings.written(), "[s \"a\"]\n\tx = \"1\"\n\ty = \"1\"\n[s \"b\"]\n\tz = \"1\"\n[s]\n\tz = \"1\"\n[s \"a\"]\n\tx = \"1\"\n");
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
    let values: Vec<(&str, Vec<&str>)> = settings.by_part("remote").into_iter().map(|(part, all)| (part, all.into_iter().filter_map(|one| one.value.as_deref()).collect())).collect();
    assert_eq!(values, [("b", vec!["1", "3"]), ("a", vec!["2"])]);
    assert_eq!(settings.last("remote", Some("b"), "url"), Some("3"));
    assert_eq!(settings.all("remote", Some("b"), "url").len(), 2);
}
