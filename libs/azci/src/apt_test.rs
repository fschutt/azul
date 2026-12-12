use super::*;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(String::from).collect()
}

#[test]
fn the_table_that_comes_with_the_program_reads() {
    let table = Table::builtin();
    assert!(table.len() > 60, "{} entries", table.len());
    assert_eq!(table.lookup("libv4l-dev").0, Class::Native);
    assert_eq!(table.lookup("libgl1-mesa-dev").0, Class::Native);
    assert_eq!(table.lookup("libx11-dev").0, Class::Native);
    assert_eq!(table.lookup("fonts-dejavu-core").0, Class::Data);
    assert_eq!(table.lookup("ca-certificates").0, Class::Data);
    assert_eq!(table.lookup("curl").0, Class::Tool);
    assert_eq!(table.lookup("python3").0, Class::Tool);
    assert_eq!(table.lookup("clang").0, Class::Toolchain);
    assert_eq!(table.lookup("gcc-aarch64-linux-gnu").0, Class::Toolchain);
    assert_eq!(table.lookup("musl-tools").0, Class::Toolchain);
    assert_eq!(table.lookup("xvfb").0, Class::Native);
    assert_eq!(table.lookup("gdb").0, Class::Native);
    assert_eq!(table.lookup("libxkbcommon-x11-0").0, Class::Native);
    assert_eq!(table.lookup("no-such-package-anywhere").0, Class::Unknown);
}

#[test]
fn a_prefix_ends_with_a_star_and_the_longest_one_wins() {
    let table = Table::parse(
        "packages = [[\"lib*\", \"native\", \"libraries\"], [\"libc6-dev-*\", \"toolchain\"], [\"libc6-dev-i386\", \"data\", \"x\"]]",
        "t.toml",
    )
    .unwrap();
    assert_eq!(table.lookup("libssl").0, Class::Native);
    assert_eq!(table.lookup("libc6-dev-arm64-cross").0, Class::Toolchain);
    assert_eq!(table.lookup("libc6-dev-i386"), (Class::Data, "x".to_string()));
    assert_eq!(table.lookup("zlib").0, Class::Unknown);
}

#[test]
fn a_table_with_a_mistake_says_which() {
    for (text, part) in [
        ("x = 1", "no packages"),
        ("packages = [[\"a\"]]", "entry 1"),
        ("packages = [[\"a\", \"heavy\"]]", "class \"heavy\""),
        ("packages = [", "t.toml"),
    ] {
        let why = Table::parse(text, "t.toml").unwrap_err();
        assert!(why.contains(part), "{why}");
    }
}

#[test]
fn the_packages_of_an_install_are_the_words_that_are_names() {
    let (known, dynamic) = packages_of(&words("-y --no-install-recommends install -qq curl git=1:2.34 libfoo:arm64 bar/jammy -o Dpkg::Options::=--force-confold")).unwrap();
    assert_eq!(known, words("curl git libfoo bar"));
    assert!(dynamic.is_empty());
    let (known, _) = packages_of(&words("-o Acquire::Retries=3 install -y x y")).unwrap();
    assert_eq!(known, words("x y"));
    let (known, dynamic) = packages_of(&words("install -y a $PACKAGES \"${LIST[@]}\" b")).unwrap();
    assert_eq!(known, words("a b"));
    assert_eq!(dynamic.len(), 2);
}

#[test]
fn a_command_that_does_not_install_has_no_packages() {
    assert!(packages_of(&words("update")).is_none());
    assert!(packages_of(&words("-y upgrade")).is_none());
    assert!(packages_of(&words("remove -y curl")).is_none());
    assert!(packages_of(&[]).is_none());
}

#[test]
fn the_groups_of_jobs_follow_the_worst_class() {
    let table = Table::builtin();
    let uses: Vec<PackageUse> = [
        ("a", "curl"),
        ("a", "fonts-dejavu-core"),
        ("b", "clang"),
        ("b", "curl"),
        ("c", "clang"),
        ("c", "xvfb"),
        ("d", "curl"),
        ("d", "mystery"),
    ]
    .iter()
    .map(|(job, package)| PackageUse {
        job: job.to_string(),
        cell: job.to_string(),
        step: Some(0),
        package: package.to_string(),
        dynamic: false,
        recommends: true,
    })
    .collect();
    let blocked: BTreeSet<String> = ["c".to_string()].into_iter().collect();
    let summary = Summary::of(&uses, 4, &blocked, &table);
    let group = |job: &str| summary.jobs.iter().find(|j| j.job == job).unwrap().group();
    assert_eq!(group("a"), Group::Store);
    assert_eq!(group("b"), Group::Toolchain);
    assert_eq!(group("c"), Group::Native);
    assert_eq!(group("d"), Group::Unknown);
    assert_eq!(summary.in_group(Group::Store), 1);
    assert_eq!(summary.store_free(), 1);
    assert_eq!(summary.unknown, vec!["mystery".to_string()]);
    // the most used package first
    assert_eq!(summary.packages[0].package, "curl");
    assert_eq!(summary.packages[0].jobs, 3);
    let text = summary.text();
    assert!(text.contains("not in the table: mystery"), "{text}");
    assert!(text.contains("1 jobs  only data and tools"), "{text}");
}

#[test]
fn no_packages_say_so() {
    let summary = Summary::of(&[], 0, &BTreeSet::new(), &Table::builtin());
    assert_eq!(summary.text(), "no job installs a package with apt");
    assert_eq!(summary.json()["totals"]["jobs"], 0);
}

#[test]
fn recommends_are_left_out_with_the_option() {
    assert!(no_recommends(&words("-y --no-install-recommends install a")));
    assert!(no_recommends(&words("-o APT::Install-Recommends=false install a")));
    assert!(!no_recommends(&words("-y install a")));
}
