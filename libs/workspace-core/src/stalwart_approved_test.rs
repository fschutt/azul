use super::*;

const NOW: i64 = 1_797_900_000;

/// A whole list of the version `version`, with our own build as a second one for x86_64.
fn list(version: &str, serial: u64) -> String {
    let mut text = format!("{FIRST_LINE}\nprogram stalwart\nserial {serial}\nissued {}\nversion {version}\ntool v2.0.1\n", NOW - 3600);
    for (triple, digit) in [("x86_64-unknown-linux-musl", "a"), ("aarch64-unknown-linux-musl", "b")] {
        text.push_str(&format!("file server {triple} {} 100 https://github.com/x/{digit}\n", digit.repeat(64)));
        text.push_str(&format!("file tool {triple} {} 10 https://github.com/x/t{digit} https://tools.azlin.io/install/stalwart/t{digit}\n", digit.repeat(64)));
    }
    text.push_str(&format!("file server x86_64-unknown-linux-musl {} 90 https://tools.azlin.io/install/stalwart/own\n", "c".repeat(64)));
    text.push_str("hole GHSA-aaaa-bbbb-cccc high 1.3.0 1.3.3\n");
    text
}

fn parse(text: &str) -> Outcome<Approved> {
    Approved::parse(text, NOW)
}

#[test]
fn a_whole_list_is_read_with_both_builds_in_its_order() {
    let read = parse(&list("v1.3.3", 7)).unwrap();
    assert_eq!((read.serial, read.release.stalwart.as_str(), read.release.cli.as_str()), (7, "v1.3.3", "v2.0.1"));
    let builds = stalwart_files::find_all(&read.files, Program::Server, "v1.3.3", "x86_64-unknown-linux-musl");
    assert_eq!(builds.iter().map(|f| f.sha256.chars().next().unwrap()).collect::<String>(), "ac");
    let tool = stalwart_files::find(&read.files, Program::Tool, "v2.0.1", "x86_64-unknown-linux-musl").unwrap();
    assert_eq!(tool.addresses.len(), 2);
    assert_eq!(read.holes, vec![Hole { advisory: "GHSA-aaaa-bbbb-cccc".to_string(), severity: Severity::Serious, since: version_of("1.3.0"), fixed_in: version_of("1.3.3").unwrap() }]);
    // a word of a later format is left out
    assert_eq!(parse(&format!("{}colour blue\n", list("v1.3.3", 7))).unwrap(), read);
}

#[test]
fn a_list_that_is_not_whole_is_refused() {
    let good = list("v1.3.3", 7);
    for (what, broken) in [
        ("another first line", good.replacen(FIRST_LINE, "azlin-install-manifest 2", 1)),
        ("another program", good.replace("program stalwart", "program azproxy")),
        ("no serial", good.replace("serial 7\n", "")),
        ("serial 0", good.replace("serial 7\n", "serial 0\n")),
        ("two versions", format!("{good}version v1.3.4\n")),
        ("a version that is a path", good.replace("version v1.3.3", "version v1.3.3/../x")),
        ("no version", good.replace("version v1.3.3\n", "")),
        ("a short hash", good.replace(&"a".repeat(64), "abc")),
        ("a plain address", good.replace("https://github.com/x/a", "http://github.com/x/a")),
        ("an address with shell in it", good.replace("https://github.com/x/a", "https://github.com/$(id)")),
        ("a size that is none", good.replace(" 100 ", " x ")),
        ("another program of a file", good.replace("file tool x86_64", "file thing x86_64")),
        ("a hole without a version", good.replace("1.3.0 1.3.3", "1.3.0")),
        ("a CPU is missing", good.replace("file server aarch64-unknown-linux-musl", "file server riscv64-unknown-linux-musl")),
        ("nothing", String::new()),
        ("too long", format!("{good}{}", "x\n".repeat(MAX_BYTES))),
    ] {
        assert!(parse(&broken).is_err(), "{what}");
    }
}

#[test]
fn a_list_that_is_too_old_or_from_the_future_is_refused() {
    let at = |issued: i64| parse(&list("v1.3.3", 7).replace(&format!("issued {}", NOW - 3600), &format!("issued {issued}")));
    assert!(at(NOW - MAX_AGE_DAYS * 86_400).is_ok());
    assert_eq!(at(NOW - (MAX_AGE_DAYS + 1) * 86_400).unwrap_err().key, "azworkspace-upgrade-list-old");
    assert!(at(NOW + AHEAD_SECONDS).is_ok());
    assert_eq!(at(NOW + AHEAD_SECONDS + 1).unwrap_err().key, "azworkspace-upgrade-list-old");
    assert!(at(i64::MIN).is_err());
}

#[test]
fn a_newer_list_wins_and_an_older_one_never_takes_the_app_back() {
    let own = Approved::default();
    assert_eq!(own.clone().with_list(None), own);
    let newer = own.clone().with_list(Some(parse(&list("v1.9.0", 9)).unwrap()));
    assert_eq!((newer.release.stalwart.as_str(), newer.serial), ("v1.9.0", 9));
    // an upgrade that was begun to the version of the build can still be ended
    assert!(stalwart_files::find(&newer.files, Program::Server, &own.release.stalwart, "x86_64-unknown-linux-musl").is_some());
    assert!(newer.holes.len() == own.holes.len() + 1);
    let older = own.clone().with_list(Some(parse(&list("v1.2.0", 9)).unwrap()));
    assert_eq!(older.release, own.release);
    assert_eq!(older.holes.len(), own.holes.len() + 1, "what an older list knows of holes still counts");
}

/// What `libs/azci-tools/stalwart/make-list.sh` wrote on 2026-12-21 (our build in it is a stand-in of a few bytes).
#[test]
fn the_list_the_release_script_writes_is_read() {
    let read = parse(include_str!("../testdata/mail-server.list")).unwrap();
    assert_eq!((read.serial, &read.release), (2_026_122_101, &Release::default()));
    let own = Approved::default();
    for triple in TRIPLES {
        let builds = stalwart_files::find_all(&read.files, Program::Server, &read.release.stalwart, triple);
        assert_eq!(builds.len(), 2, "the project's build, then ours");
        assert_eq!(Some(builds[0]), stalwart_files::find(&own.files, Program::Server, &own.release.stalwart, triple));
        assert!(builds[1].addresses[0].starts_with("https://tools.azlin.io/install/stalwart/stalwart-server-"));
        let tool = stalwart_files::find(&read.files, Program::Tool, &read.release.cli, triple).unwrap();
        assert_eq!(tool.addresses.len(), 2);
    }
}
