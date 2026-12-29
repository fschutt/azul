use super::*;
use crate::{apt_index::Files, catalogue::State};

/// A store with these tools, each of the version `1.8.2`.
fn store(tools: &[&str]) -> Catalogue {
    let mut out = Catalogue::default();
    for name in tools {
        out.put(crate::catalogue::Entry { name: (*name).to_string(), version: "1.8.2".to_string(), state: State::Built, patches: Vec::new() });
    }
    out
}

fn table(text: &str) -> Table {
    Table::parse(text, "t.toml").unwrap()
}

/// What `look` answers for a package of the table that comes with the program.
fn look(tools: &[&str], package: &str) -> Answer {
    Resolver::new(&Table::builtin(), &store(tools), None).look(package, None)
}

fn programs(answer: &Answer) -> Vec<(&str, &str)> {
    match answer {
        Answer::Got(Got::Given { programs, .. }) => programs.iter().map(|from| (from.program.as_str(), from.tool.as_str())).collect(),
        other => panic!("{other:?}"),
    }
}

fn used(job: &str, package: &str, word: Word) -> PackageUse {
    PackageUse { job: job.to_string(), cell: job.to_string(), step: Some(0), package: package.to_string(), word, recommends: true }
}

#[test]
fn the_table_that_comes_with_the_program_reads() {
    let table = Table::parse(BUILTIN, "apt-packages.toml").unwrap();
    assert!(table.rows.len() > 80, "{} rows", table.rows.len());
    // the rows that a pattern of an earlier row would hide decide for themselves
    for (package, part) in [("clang-format-18", "clang-format"), ("clang-18", "clang-18"), ("gcc-13", "gcc-13"), ("php8.3-cli", "php"), ("postgresql-client-16", "psql")] {
        assert!(look(&[], package).says().contains(part), "{package}: {}", look(&[], package).says());
    }
}

#[test]
fn a_program_comes_from_the_tool_that_has_it() {
    assert_eq!(programs(&look(&["wasix-libxml2"], "libxml2-utils")), [("xmllint", "wasix-libxml2")]);
    assert_eq!(look(&["wasix-libxml2"], "libxml2-utils").says(), "from the tool store: xmllint of wasix-libxml2");
    // a program with another name in the store keeps the one that the script calls
    assert_eq!(programs(&look(&["fd"], "fd-find")), [("fdfind", "fd")]);
    assert!(look(&["zip"], "zip").says().contains("without zipcloak"));
}

#[test]
fn a_package_whose_program_the_store_lacks_is_an_error_with_the_name_of_the_program() {
    assert_eq!(look(&["curl"], "jq"), Answer::Missing(Why::Programs(vec!["jq".to_string()])));
    // one of two is not enough
    assert_eq!(look(&["make"], "ruby"), Answer::Missing(Why::Programs(vec!["ruby".to_string(), "gem".to_string()])));
    assert_eq!(look(&[], "clang-18"), Answer::Missing(Why::Programs(vec!["clang-18".to_string(), "clang++-18".to_string()])));
    // a tool that is planned and not built is none
    let mut planned = store(&[]);
    planned.put(crate::catalogue::Entry { name: "jq".to_string(), version: "1".to_string(), state: State::NotBuilt("later".to_string()), patches: Vec::new() });
    assert_eq!(Resolver::new(&Table::builtin(), &planned, None).look("jq", None), Answer::Missing(Why::Programs(vec!["jq".to_string()])));
}

#[test]
fn a_package_that_stands_for_others_is_there_when_all_of_them_are() {
    let table = table(
        "[[package]]\nmatch = [\"all\"]\nparts = [\"one\", \"gone|two\"]\nwithout = [\"three\"]\n\
         [[package]]\nmatch = [\"one\"]\nprograms = [\"jq\"]\n[[package]]\nmatch = [\"two\"]\nhere = \"it is\"\n\
         [[package]]\nmatch = [\"round\"]\nparts = [\"round\"]\n[[package]]\nmatch = [\"half\"]\nparts = [\"nobody-knows\", \"libx-dev\"]\n[names]\nfiles = [\"lib*-dev\"]\n",
    );
    let (with, without) = (store(&["jq"]), store(&[]));
    let answer = |tools: &Catalogue, name: &str| Resolver::new(&table, tools, None).look(name, None);
    assert_eq!(answer(&without, "all"), Answer::Missing(Why::Part { name: "one".to_string(), why: Box::new(Why::Programs(vec!["jq".to_string()])) }));
    assert_eq!(answer(&without, "all").says(), "it needs one: the tool store has no jq");
    // `gone` has no row and `two` has one: nobody knows whether Ubuntu has `gone`
    assert_eq!(answer(&with, "all"), Answer::NotLooked);
    // what is missing for sure goes before what nobody looked at, and a row that names itself comes to an end
    assert_eq!(answer(&with, "half"), Answer::Missing(Why::Part { name: "libx-dev".to_string(), why: Box::new(Why::Files) }));
    assert_eq!(answer(&with, "round"), Answer::NotLooked);
}

/// What the lists of Ubuntu say of one package.
fn listed(name: &str, role: Role, programs: &[&str], leaves: &[&str]) -> Looked {
    Looked {
        name: name.to_string(),
        role,
        source: String::new(),
        version: String::new(),
        files: Files { programs: programs.iter().map(|one| (*one).to_string()).collect(), ..Files::default() },
        missing: Vec::new(),
        in_store: 0,
        leaves: leaves.iter().map(|leaf| (*leaf).to_string()).collect(),
        closure: 1,
    }
}

#[test]
fn the_lists_of_ubuntu_answer_for_a_package_without_a_row() {
    let lists = DeepSummary {
        packages: vec![
            listed("odd", Role::Store, &["jq"], &[]),
            listed("half", Role::Partial, &["jq", "zzz"], &[]),
            listed("schemas", Role::Data, &[], &[]),
            listed("libx11-6", Role::Library, &[], &[]),
            listed("meta", Role::Meta, &[], &["odd", "schemas"]),
            listed("gone", Role::Unknown, &[], &[]),
            // the table says of it that no job can have it
            listed("gdb", Role::Store, &["jq"], &[]),
        ],
        ..DeepSummary::default()
    };
    let (table, tools) = (Table::builtin(), store(&["jq"]));
    let resolver = Resolver::new(&table, &tools, Some(&lists));
    let answer = |name: &str| resolver.look(name, None);
    assert_eq!(programs(&answer("odd")), [("jq", "jq")]);
    assert_eq!(answer("half"), Answer::Missing(Why::Programs(vec!["zzz".to_string()])));
    assert_eq!((answer("schemas"), answer("libx11-6")), (Answer::Missing(Why::Files), Answer::Missing(Why::Files)));
    assert_eq!(answer("meta"), Answer::Missing(Why::Part { name: "schemas".to_string(), why: Box::new(Why::Files) }));
    assert_eq!(answer("gone"), Answer::Missing(Why::NoPackage));
    assert!(matches!(answer("gdb"), Answer::Missing(Why::Refused(_))));
    assert_eq!(answer("no-such"), Answer::NotLooked);
}

#[test]
fn without_the_lists_a_name_says_only_what_the_rules_of_debian_say() {
    for package in ["fonts-dejavu-core", "libx11-dev", "libgl1-mesa-dev"] {
        assert_eq!(look(&[], package), Answer::Missing(Why::Files), "{package}");
    }
    for package in ["librsvg2-bin", "imagemagick", "mystery"] {
        assert_eq!(look(&[], package), Answer::NotLooked, "{package}");
    }
}

#[test]
fn a_version_that_the_command_names_is_the_one_of_the_store_or_an_error() {
    for (asked, has) in [("8.5.0", "8.5.0"), ("8.5.0-2ubuntu10.6", "8.5.0"), ("1:2.34.1-1ubuntu1", "2.34.1"), ("22.*", "22.24.0"), ("22*", "22.24.0"), ("1.7.*", "1.7"), ("2.4.7+dfsg-1", "2.4.7")] {
        assert!(is_version(asked, has), "{asked} {has}");
    }
    for (asked, has) in [("8.5.0", "8.11.1"), ("8.5", "8.5.0"), ("2.*", "22.24.0"), ("*", "1.0"), ("1:", "1.0"), ("8.5.0", "")] {
        assert!(!is_version(asked, has), "{asked} {has}");
    }
    let (table, tools) = (Table::builtin(), store(&["jq", "curl"]));
    let look = |package: &str, version: &str| Resolver::new(&table, &tools, None).look(package, Some(version));
    assert!(matches!(look("jq", "1.8*"), Answer::Got(_)));
    let other = look("jq", "1.6-2.1ubuntu3");
    assert_eq!(other, Answer::Missing(Why::Version { asked: "1.6-2.1ubuntu3".to_string(), tool: "jq".to_string(), has: "1.8.2".to_string() }));
    // what is missing anyway is missing for its own reason
    assert_eq!(look("libx11-dev", "2:1.8*"), Answer::Missing(Why::Files));
    assert!(matches!(look("tzdata", "2024a"), Answer::Got(Got::Here(_))));
}

#[test]
fn only_what_the_store_will_never_have_needs_a_machine() {
    let files = Why::Files;
    assert!(files.needs_a_machine() && Why::Refused("x".to_string()).needs_a_machine());
    assert!(Why::Part { name: "a".to_string(), why: Box::new(files) }.needs_a_machine());
    for why in [Why::Programs(vec!["x".to_string()]), Why::NoPackage, Why::Word("x".to_string()), Why::Version { asked: "1".to_string(), tool: "x".to_string(), has: "2".to_string() }] {
        assert!(!why.needs_a_machine(), "{why:?}");
    }
}

#[test]
fn a_star_stands_for_any_text() {
    for (pattern, name) in [("fonts-*", "fonts-dejavu-core"), ("lib*-dev", "libx11-dev"), ("lib*-dev", "lib-dev"), ("*", "x"), ("a*b*c", "a1b2c"), ("curl", "curl")] {
        assert!(is_like(pattern, name), "{pattern} {name}");
    }
    for (pattern, name) in [("fonts-*", "font"), ("lib*-dev", "libx11-dev-bin"), ("lib*-dev", "lib-de"), ("a*b*c", "a1c"), ("curl", "curlie")] {
        assert!(!is_like(pattern, name), "{pattern} {name}");
    }
}

#[test]
fn a_table_with_a_mistake_says_which() {
    let row = |text: &str| format!("[[package]]\nmatch = [\"a\"]\n{text}\n");
    for (text, part) in [
        ("x = 1".to_string(), "x is not a table"),
        (String::new(), "no [[package]]"),
        ("[[package".to_string(), "t.toml"),
        (row(""), "package 1 (a): it says 0 things"),
        (row("here = \"x\"\nfiles = true"), "it says 2 things"),
        (row("programs = [\"x\"]\nrefused = \"y\""), "it says 2 things"),
        (row("program = [\"x\"]"), "program is not a key"),
        (row("programs = []"), "programs is not a list of names"),
        (row("programs = [\"x\", 1]"), "programs is not a list of names"),
        (row("programs = \"x\""), "programs is not a list"),
        (row("programs = [\"x\"]\nalias = { y = \"z\" }"), "alias names y"),
        (row("here = \"x\"\nalias = { y = \"z\" }"), "alias without programs"),
        (row("files = false"), "files is true"),
        (row("here = \" \""), "here is not a sentence"),
        ("[[package]]\nhere = \"x\"\n".to_string(), "package 1 (no name): it has no match"),
        (format!("{}{}", row("here = \"x\""), row("here = \"x\"")), "package 2 (a): a has a row already"),
        (format!("{}[names]\nfile = [\"x\"]\n", row("here = \"x\"")), "names has one key"),
    ] {
        let why = Table::parse(&text, "t.toml").expect_err(&text);
        assert!(why.contains(part), "{text}: {why}");
    }
}

#[test]
fn a_job_stands_as_its_worst_package_does() {
    let name = || Word::Name(None);
    let uses = [
        used("a", "curl", name()),
        used("a", "tzdata", name()),
        used("b", "curl", name()),
        used("b", "mystery", name()),
        used("c", "mystery", name()),
        used("c", "xvfb", name()),
        used("d", "$LIST", Word::MadeUp),
        used("e", "-t", Word::Refused("asks for another release".to_string())),
        used("f", "curl", Word::Name(Some("7*".to_string()))),
    ];
    let (table, tools) = (Table::builtin(), store(&["curl"]));
    let summary = Summary::of(&uses, 4, &Resolver::new(&table, &tools, None));
    let group = |job: &str| summary.jobs[job];
    assert_eq!((group("a"), group("b"), group("c")), (Group::Got, Group::Open, Group::Missing));
    assert_eq!((group("d"), group("e"), group("f")), (Group::Open, Group::Missing, Group::Missing));
    // the package of the most jobs first, and one with a version is another one
    assert_eq!((summary.packages[0].package.as_str(), summary.packages[0].jobs.len()), ("curl", 2));
    assert!(summary.packages.iter().any(|row| row.package == "curl=7*" && row.answer.says().contains("curl of the tool store is 1.8.2")));
    let document = summary.json();
    assert_eq!((&document["totals"]["got"], &document["totals"]["open"], &document["totals"]["missing"]), (&json!(1), &json!(2), &json!(3)));
    assert_eq!(document["jobs"][2]["packages"], json!(["mystery", "xvfb"]));
    assert_eq!(Summary::of(&[], 0, &Resolver::new(&table, &tools, None)).json()["jobs"], json!([]));
}
