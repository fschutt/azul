//! The lane model: its file, the class of a cargo command, the crates it compiles, and which of them are over the cap.

use super::*;
use crate::shell;

fn args(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

fn commands(script: &str) -> Vec<Command> {
    shell::commands(script, shell::Shell::Bash)
}

fn names(found: &[OverCap]) -> Vec<String> {
    found.iter().map(|c| format!("{}/{}", c.name, c.class)).collect()
}

const SMALL: &str = r#"
format = 1
[model]
wasm_speed_ratio = 2
wasm_heap_ratio = 1.5
wasm_private_mb = 100
wasm_shared_mb = 50
memory_cap_mb = 1000
native_memory_mb = 8192
cache_hit_share = 0.5
typical_rustc_mb = 100
p90_rustc_mb = 200
p99_rustc_mb = 400
[packages]
big-app = ["big", "mid"]
[[crate]]
name = "big"
build = [900, 50]
test = [2000, 20]
[[crate]]
name = "mid"
build = [500, 10]
"#;

#[test]
fn the_built_in_numbers_are_data_and_load() {
    let lanes = LaneModel::built_in();
    assert_eq!((lanes.speed_milli, lanes.heap_milli, lanes.cap_mb, lanes.native_memory_mb), (3400, 1000, 4096, 16384));
    assert_eq!((lanes.private_mb, lanes.shared_mb), (670, 530));
    assert_eq!((lanes.typical_mb, lanes.p90_mb, lanes.p99_mb), (139, 257, 902));
    assert!((1..=1000).contains(&lanes.cache_milli), "the cache share comes from the measurement: {}", lanes.cache_milli);
    assert!(lanes.native_lane);
    assert!(lanes.source.contains("48931342951"));
    assert!(lanes.line().contains("3.4 times the native time"), "{}", lanes.line());
    assert!(lanes.line().contains("native lane (a node with 16384 MiB"), "{}", lanes.line());
    assert!(lanes.line().contains("670 MiB for each process and 530 MiB for the node"), "{}", lanes.line());
    assert!(lanes.line().contains("percent of the compile seconds"), "{}", lanes.line());
}

#[test]
fn a_file_with_wrong_numbers_says_which() {
    let with = |from: &str, to: &str| SMALL.replace(from, to);
    assert!(LaneModel::parse(SMALL, "s.toml").is_ok());
    for (text, part) in [
        (with("format = 1", "format = 2"), "format is"),
        (with("wasm_speed_ratio = 2", "wasm_speed_ratio = 0"), "between 0.1 and 100"),
        (with("wasm_speed_ratio = 2", "wasm_speed_ratio = 5000"), "between 0.1 and 100"),
        (with("wasm_heap_ratio = 1.5\n", ""), "wasm_heap_ratio is missing"),
        (with("wasm_private_mb = 100\n", ""), "wasm_private_mb is missing"),
        (with("wasm_shared_mb = 50", "wasm_shared_mb = -5"), "number of mebibytes"),
        (with("cache_hit_share = 0.5", "cache_hit_share = 1.5"), "between 0 and 1"),
        (with("cache_hit_share = 0.5", "cache_hit_share = \"half\""), "is not a number"),
        (with("typical_rustc_mb = 100\n", ""), "typical_rustc_mb is missing"),
        (with("memory_cap_mb = 1000", "memory_cap_mb = 3"), "number of mebibytes"),
        (with("[model]", "[nomodel]"), "no [model]"),
        (with("big-app = [\"big\", \"mid\"]", "big-app = [\"big\", \"ghost\"]"), "ghost, which has no [[crate]]"),
        (with("build = [900, 50]", "build = [900]"), "is not [peak MiB, seconds]"),
        (with("name = \"mid\"", "name = \"big\""), "listed twice"),
        (with("name = \"mid\"", "name = \"a b\""), "no valid name"),
    ] {
        let error = LaneModel::parse(&text, "s.toml").unwrap_err();
        assert!(error.contains(part), "{part}: {error}");
    }
    assert!(LaneModel::parse("this is not toml [", "s.toml").is_err());
    assert!(LaneModel::parse(&"#".repeat(2 << 20), "big.toml").unwrap_err().contains("larger than"));
}

#[test]
fn the_ratios_of_the_command_line_win_over_the_file() {
    let lanes = LaneModel::parse(SMALL, "s.toml").unwrap();
    assert_eq!((lanes.speed_milli, lanes.heap_milli, lanes.cache_milli), (2000, 1500, 500));
    let changed = lanes.clone().with_ratios(Some(3.4), None).unwrap();
    assert_eq!((changed.speed_milli, changed.heap_milli), (3400, 1500));
    assert!(lanes.clone().with_ratios(Some(0.0), None).is_err());
    assert!(lanes.clone().with_ratios(None, Some(f64::NAN)).is_err());
    assert_eq!(lanes.clone().with_cache(Some(0.0)).unwrap().cache_milli, 0, "0 turns the cache off");
    assert_eq!(lanes.clone().with_cache(Some(0.825)).unwrap().cache_milli, 825);
    assert_eq!(lanes.clone().with_cache(None).unwrap().cache_milli, 500);
    assert!(lanes.clone().with_cache(Some(1.1)).is_err());
    assert!(lanes.clone().with_cache(Some(-0.1)).is_err());
    assert!(lanes.with_cache(Some(f64::NAN)).is_err());
    assert_eq!(LaneModel::ratio_text(3400), "3.4");
    assert_eq!(LaneModel::ratio_text(1000), "1");
    assert_eq!(LaneModel::ratio_text(2250), "2.25");
}

#[test]
fn the_class_of_a_cargo_command_is_what_it_does_with_the_crates() {
    for (command, class) in [
        ("build", "dev"),
        ("build --release", "build"),
        ("build --profile prod-release -p azul-dll", "build"),
        ("rustc --profile=e2e-dll", "build"),
        ("install foo", "build"),
        ("test", "test"),
        ("test --release", "test"),
        ("check --workspace", "check"),
        ("clippy", "check"),
        ("doc", "check"),
    ] {
        assert_eq!(LaneModel::class_of(&args(command)), class, "{command}");
    }
}

#[test]
fn the_packages_of_a_command_give_the_crates() {
    let lanes = LaneModel::built_in();
    let of = |command: &str| -> Vec<String> { lanes.crates_of(&args(command)).into_iter().map(|(n, _)| n).collect() };
    assert!(of("build -p azul-dll").contains(&"azul_layout".to_string()));
    assert!(of("build --package azul-dll").contains(&"azul".to_string()));
    assert!(of("build --package=azul-dll").contains(&"turso_core".to_string()));
    assert_eq!(of("build -p azul-css"), ["azul_css"]);
    assert_eq!(of("build -p printpdf"), ["printpdf"], "a package without an entry is the crate of its name");
    assert_eq!(of("build -p some-small-thing"), Vec::<String>::new());
    assert!(of("build --workspace").contains(&"azul_doc".to_string()));
    assert!(of("build").contains(&"azul_doc".to_string()), "a command without -p is the workspace");
    assert!(of("build -p azul-css -- -p azul-dll").len() == 1, "after -- the words are not cargo's");
    // the crates a command names itself, and the ones it only needs
    let named = lanes.crates_of(&args("test -p azul-layout"));
    assert!(named.contains(&("azul_layout".to_string(), true)));
    assert!(named.contains(&("azul_core".to_string(), false)));
}

#[test]
fn a_command_without_a_package_is_judged_by_the_packages_of_its_own_repository() {
    let whole = commands("cargo build --release\ncargo test --workspace");
    // the repository that the table was measured in
    let here = LaneModel::of_repository(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    assert_eq!(here.crates_in(&whole), LaneModel::built_in().crates_in(&whole));
    assert!(names(&here.over_cap(&whole)).contains(&"azul_layout/build".to_string()));

    let top = std::env::temp_dir().join(format!("azci-lanes-of-{}", std::process::id()));
    std::fs::create_dir_all(&top).unwrap();
    let with = |lock: Option<&str>| {
        match lock {
            Some(text) => std::fs::write(top.join("Cargo.lock"), text).unwrap(),
            None => assert!(!top.join("Cargo.lock").exists()),
        }
        LaneModel::of_repository(&top)
    };
    let package = |name: &str, source: &str| format!("[[package]]\nname = \"{name}\"\nversion = \"1.0.0\"\n{source}\n");
    let from_the_registry = "source = \"registry+https://github.com/rust-lang/crates.io-index\"\n";
    // `workspace` is a name that a package may have, too
    let shop = package("shop", "") + &package("workspace", "") + &package("azul-dll", from_the_registry);
    for lock in [None, Some("no lock file ["), Some(shop.as_str())] {
        let lanes = with(lock);
        assert_eq!(lanes.crates_in(&whole), [], "{lock:?}");
        // a package that the command names is known by its name
        assert_eq!(names(&lanes.over_cap(&commands("cargo build --release -p azul-dll"))), ["azul/build", "azul_layout/build"]);
    }
    // a repository with one of the measured packages compiles the crates of that one
    let css = with(Some(&package("azul-css", "")));
    assert_eq!(names(&css.crates_in(&commands("cargo build --release"))), ["azul_css/build"]);
    // a lock file that is a link is not read: it may lead to any file of this machine, also to one without an end
    #[cfg(unix)]
    {
        std::fs::rename(top.join("Cargo.lock"), top.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink("elsewhere", top.join("Cargo.lock")).unwrap();
        assert_eq!(LaneModel::of_repository(&top).crates_in(&commands("cargo build --release")), []);
    }
    let _ = std::fs::remove_dir_all(&top);
}

#[test]
fn a_crate_over_the_cap_is_found_by_its_class() {
    let lanes = LaneModel::built_in();
    let found = lanes.over_cap(&commands("cargo build --profile prod-release -p azul-dll --features=dist"));
    assert_eq!(names(&found), ["azul/build", "azul_layout/build"]);
    let by_name: std::collections::BTreeMap<_, _> = found.iter().map(|c| (c.name.as_str(), (c.peak_mb, c.seconds))).collect();
    assert_eq!(by_name.get("azul_layout"), Some(&(5346, 264)));
    assert_eq!(by_name.get("azul"), Some(&(4962, 166)));
    assert_eq!(found.len(), 2, "turso_core with its 2898 MB is under the cap: {found:?}");
    // a check of the wasm target is under it
    assert!(lanes.over_cap(&commands("cargo check -p azul-dll --target wasm32-unknown-unknown")).is_empty());
    // the debug build is over it, and so is the test target; a test also builds the crate as a debug build
    assert_eq!(names(&lanes.over_cap(&commands("cargo build -p azul-dll"))), ["azul/dev", "azul_layout/dev"]);
    let test = lanes.over_cap(&commands("cargo test -p azul-layout --lib"));
    assert_eq!(names(&test), ["azul_layout/test", "azul_layout/dev"]);
    assert!(lanes.over_cap(&commands("cargo test -p azul-core")).is_empty());
    // what is no cargo that compiles is no business of the model
    assert!(lanes.over_cap(&commands("cargo fmt --check\ngit status\necho cargo build -p azul-dll")).is_empty());
    assert!(lanes.over_cap(&[]).is_empty());
    // a crate is told once for a class, however often the job builds it
    let twice = lanes.over_cap(&commands("cargo build --release -p azul-dll\ncargo build --release -p azul-layout"));
    assert_eq!(twice.iter().filter(|c| c.name == "azul_layout").count(), 1);
}

#[test]
fn the_heap_ratio_moves_crates_over_the_cap() {
    let lanes = LaneModel::parse(SMALL, "s.toml").unwrap();
    // 900 MB times 1.5 is 1350: over a cap of 1000. 500 times 1.5 is 750: under it.
    let found = lanes.over_cap(&commands("cargo build --release -p big-app"));
    assert_eq!(names(&found), ["big/build"]);
    assert_eq!((found[0].peak_mb, found[0].seconds), (1350, 50));
    let same = lanes.clone().with_ratios(None, Some(1.0)).unwrap();
    assert!(same.over_cap(&commands("cargo build --release -p big-app")).is_empty(), "900 MB is under 1000");
    let more = lanes.with_ratios(None, Some(2.5)).unwrap();
    assert_eq!(names(&more.over_cap(&commands("cargo build --release -p big-app"))), ["big/build", "mid/build"]);
}

#[test]
fn what_the_wasm_lane_takes_is_the_native_time_times_the_ratio() {
    let lanes = LaneModel::built_in();
    assert_eq!(lanes.wasm_seconds(100), 340);
    assert_eq!(lanes.wasm_seconds(0), 0);
    assert_eq!(lanes.wasm_seconds(736), 2503, "rounded up");
    assert_eq!(lanes.wasm_seconds(u64::MAX), u64::MAX, "a number that does not fit is capped, not wrapped");
}

#[test]
fn the_number_of_rustc_that_fit_on_a_node_counts_the_private_part_each_and_the_shared_part_once() {
    let lanes = LaneModel::built_in();
    // (32768 - 530) / (139 + 670), and on 128 GB (131072 - 530) / 809
    assert_eq!(lanes.rustc_fit(32 << 10, 139), 39);
    assert_eq!(lanes.rustc_fit(128 << 10, 139), 161);
    assert_eq!(lanes.rustc_fit(32 << 10, 257), 34);
    assert_eq!(lanes.rustc_fit(128 << 10, 902), 83);
    // the largest crate of the table, azul_layout's test build of 7828 MB
    assert_eq!(lanes.rustc_fit(32 << 10, 7828), 3);
    assert_eq!(lanes.rustc_fit(128 << 10, 7828), 15);
    assert_eq!(lanes.rustc_fit(100, 139), 0, "a node smaller than the shared part holds none");
    let text = lanes.fit_text(32 << 10);
    assert!(text.starts_with("32 GiB: 39 rustc of 139 MiB (median), 34 of 257 MiB (90th), 20 of 902 MiB (99th), 3 of 7828 MiB"), "{text}");
    assert!(lanes.fit_text(128 << 10).contains("128 GiB: 161 rustc of 139 MiB"));
    // the heap is the native one times the ratio
    let double = lanes.clone().with_ratios(None, Some(2.0)).unwrap();
    assert_eq!(double.rustc_fit(32 << 10, 139), 32238 / (278 + 670));
}

#[test]
fn a_job_holds_its_processes_in_the_memory_of_a_node() {
    let lanes = LaneModel::built_in();
    // four processes at once of the typical heap: 4 * (139 + 670)
    assert_eq!(lanes.job_memory_mb(0, 4), 4 * 809);
    // one of them as big as azul_layout's build: 3 * 809 + (5346 + 670)
    assert_eq!(lanes.job_memory_mb(5346, 4), 3 * 809 + 6016);
    assert_eq!(lanes.job_memory_mb(5346, 1), 6016);
    assert_eq!(lanes.job_memory_mb(5346, 0), 6016, "no process at all is one");
}

#[test]
fn the_crates_of_the_table_and_the_largest_of_them_are_told_for_a_job() {
    let lanes = LaneModel::built_in();
    let commands = commands("cargo build --release -p azul-css");
    assert_eq!(lanes.crates_in(&commands).len(), 1);
    assert_eq!(lanes.largest_mb(&commands), 1175);
    assert!(lanes.over_cap(&commands).is_empty());
    assert_eq!(lanes.largest_mb(&[]), 0);
}

#[test]
fn the_native_lane_has_a_reason_of_the_closed_list() {
    let lanes = LaneModel::built_in();
    assert_eq!(lanes.native_reason, Reason::Memory);
    assert!(lanes.line().contains("the native lane is for one reason: memory"), "{}", lanes.line());
    assert_eq!(Reason::list(), "wasm-lib-fails, graphics, os-sdk, memory, kernel");
    assert_eq!(Reason::parse("os-sdk"), Some(Reason::OsSdk));
    assert_eq!(Reason::parse("speed"), None);
    let with = SMALL.replace("[model]", "[model]\nnative_lane_reason = \"graphics\"");
    assert_eq!(LaneModel::parse(&with, "s.toml").unwrap().native_reason, Reason::Graphics);
    let wrong = SMALL.replace("[model]", "[model]\nnative_lane_reason = \"speed\"");
    assert!(LaneModel::parse(&wrong, "s.toml").unwrap_err().contains("native_lane_reason is not one of wasm-lib-fails"));
}
