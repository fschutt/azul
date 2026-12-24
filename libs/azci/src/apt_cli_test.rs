use super::*;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

fn install(text: &str) -> Install {
    match read("apt-get", &words(text)) {
        Ok(Asked::Install(install)) => install,
        other => panic!("{text}: {other:?}"),
    }
}

fn names(install: &Install) -> Vec<&str> {
    install.wanted.iter().map(|wanted| wanted.name.as_str()).collect()
}

#[test]
fn the_packages_of_an_install_are_read_past_every_kind_of_flag() {
    for text in [
        "install -y curl jq",
        "-qq install --no-install-recommends curl jq",
        "install -yqq -o Dpkg::Options::=--force-confold curl jq",
        "install -oAcquire::Retries=3 curl --allow-downgrades jq",
        "-q=2 --option APT::Get::Assume-Yes=true install curl jq",
        "install 'curl' \"jq\"",
    ] {
        let found = install(text);
        assert_eq!(names(&found), ["curl", "jq"], "{text}");
        assert!(found.open.is_empty() && found.refused.is_empty(), "{text}: {found:?}");
    }
}

#[test]
fn a_version_stays_and_a_name_that_the_script_makes_up_is_named_as_open() {
    let found = install("install libx11-dev=2:1.8* zlib1g-dev:native $MORE `cat list` g++");
    assert_eq!(found.wanted[0], Wanted { name: "libx11-dev".to_string(), version: Some("2:1.8*".to_string()) });
    assert_eq!(names(&found), ["libx11-dev", "zlib1g-dev", "g++"]);
    // both halves of the text in backquotes
    assert_eq!(found.open, ["$MORE", "`cat", "list`"]);
    assert!(found.refused.is_empty(), "{found:?}");
}

#[test]
fn a_word_that_is_no_package_of_the_image_is_refused_with_its_reason() {
    for (word, part) in [
        ("./tool.deb", "none of them runs in WebAssembly"),
        ("/tmp/tool.deb", "none of them runs in WebAssembly"),
        ("curl/noble-backports", "the release noble-backports"),
        ("libc6:arm64", "the architecture arm64"),
        ("a;b", "not the name of a package"),
        ("curl=", "not the name of a package"),
        ("curl=1;x", "not the name of a package"),
        ("+x", "not the name of a package"),
    ] {
        let found = install(&format!("install {word} jq"));
        assert_eq!(names(&found), ["jq"], "{word}");
        assert!(found.refused.len() == 1 && found.refused[0].contains(part), "{word}: {:?}", found.refused);
    }
}

#[test]
fn what_would_leave_a_job_without_its_package_is_no_success() {
    for (name, text, part) in [
        ("apt-get", "install --dry-run curl", "installs nothing"),
        ("apt-get", "install -ys curl", "installs nothing"),
        ("apt-get", "install -d curl", "installs nothing"),
        ("apt-get", "install -t noble-backports curl", "another release"),
        ("apt-get", "install --frobnicate curl", "--frobnicate is not a flag"),
        ("apt-get", "install curl -o", "-o needs a value"),
        ("apt-get", "source curl", "takes the source"),
        ("apt-get", "frobnicate", "is not one of the commands"),
        ("apt-cache", "policy curl", "asks for the package lists"),
        ("dpkg", "-i tool.deb", "none of them runs in WebAssembly"),
        ("dpkg", "--force-all -i tool.deb", "none of them runs in WebAssembly"),
        ("dpkg", "--add-architecture i386", "another architecture"),
        ("dpkg", "--frobnicate", "is not one of the commands"),
    ] {
        let why = read(name, &words(text)).expect_err(text);
        assert!(why.contains(part), "{name} {text}: {why}");
    }
}

#[test]
fn what_changes_nothing_or_asks_for_what_is_installed_goes_on() {
    for (name, text) in [
        ("apt-get", "update"),
        ("apt-get", "update -o Acquire::Retries=3"),
        ("apt-get", "-y upgrade"),
        ("apt-get", "clean"),
        ("apt-get", "purge -y snapd"),
        ("apt-get", "--version"),
        ("dpkg", "-s curl"),
        ("dpkg", "-l"),
        ("dpkg", "--print-architecture"),
        ("dpkg-query", "-W -f=${Version} curl"),
        ("dpkg-query", "--show curl"),
    ] {
        assert_eq!(read(name, &words(text)), Ok(Asked::Nothing), "{name} {text}");
    }
}

#[test]
fn a_command_of_too_many_packages_is_refused() {
    let text = |count: usize| format!("install {}", "a ".repeat(count));
    assert_eq!(install(&text(MOST_PACKAGES)).wanted.len(), MOST_PACKAGES);
    assert!(read("apt-get", &words(&text(MOST_PACKAGES + 1))).is_err());
}
