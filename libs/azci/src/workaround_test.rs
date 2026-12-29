use super::*;
use crate::scratch::Scratch;

fn set() -> Set {
    Set::built_in().expect("the built-in workarounds")
}

fn facts() -> Facts {
    Facts::new(None)
}

fn workflow(text: &str) -> Workflow {
    crate::workflow::read(text, "test.yml", &Options::default()).expect("a workflow")
}

fn subject(command: &str) -> Subject {
    let mut words = command.split_whitespace().map(str::to_string);
    Subject { program: words.next().unwrap_or_default(), args: words.collect(), ..Subject::default() }
}

fn entry(text: &str) -> Result<Set, String> {
    Set::parse(text, "test.toml")
}

const GOOD: &str = r#"
format = 1
[[workaround]]
id = "x-flag"
keeps = "approximate"
note = "leaves out the second pass"
until = "tool 2.0.0"
[workaround.when]
programs = ["echo"]
args_all = ["hello"]
[workaround.does]
kind = "add_flag"
flags = ["--fast"]
[workaround.proof]
fixture = "none.yml"
matches = ["hello:0"]
applied = "add --fast"
"#;

#[test]
fn the_built_in_entries_load_and_every_one_has_a_proof() {
    let set = set();
    let ids: Vec<&str> = set.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(
        ids,
        ["apt-from-store", "rustc-wrapper-cache", "rustc-readonly-check", "proc-macro-process", "codegen-units-native-lane", "path-from-store", "cxx-link-line", "open-crate-on-wasi"]
    );
    for entry in &set.entries {
        assert!(!entry.proof.fixture.is_empty() && !entry.proof.matches.is_empty() && !entry.proof.applied.is_empty(), "{}", entry.id);
    }
}

#[test]
fn every_built_in_proof_holds() {
    let failures = prove_all(&set(), None);
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn the_one_that_waits_matches_only_a_rustc_of_another_origin_and_does_nothing() {
    let set = set();
    let entry = set.get("rustc-readonly-check").unwrap();
    assert!(!entry.available);
    assert_eq!(entry.keeps, Keeps::Same);
    // the rustc of the store has the fix: no match
    assert!(matches(entry, &subject("cargo check"), &facts()).is_none());
    assert!(matches(entry, &subject("cargo clippy"), &facts()).is_none());
    let mut other = facts();
    other.tool_origin.insert("rustc".to_string(), "other".to_string());
    let why = matches(entry, &subject("cargo check --workspace"), &other).unwrap();
    assert!(why.iter().any(|w| w.contains("rustc comes from somewhere else than the tool store")), "{why:?}");
    assert!(matches(entry, &subject("cargo build"), &other).is_none());
    // a rustc of no known origin is claimed by neither
    let mut unknown = facts();
    unknown.tool_origin.clear();
    assert!(matches(entry, &subject("cargo check"), &unknown).is_none());
    let applied = apply(entry, &subject("cargo check"));
    assert!(applied.summary.starts_with("not available yet:"), "{}", applied.summary);
    assert!(applied.summary.contains("patches 0011 and 0014"), "{}", applied.summary);
    assert!(applied.command.is_none() && applied.env.is_empty() && applied.tools.is_empty(), "it does nothing");
}

#[test]
fn proc_macros_work_with_the_rustc_of_the_store_and_the_entry_changes_nothing() {
    let set = set();
    assert!(set.get("proc-macro-dl").is_none(), "the entry that said not available yet is gone");
    assert!(set.get("lto-refusal").is_none(), "rustc 1.100.1 of the store builds with LTO");
    let entry = set.get("proc-macro-process").unwrap();
    assert!(entry.available && entry.keeps == Keeps::Same && !entry.to_confirm);
    assert_eq!(entry.does, Does::Nothing);
    let applied = apply(entry, &subject("cargo build"));
    assert_eq!(applied.summary, "no change: works with the store rustc for wasm32 targets; other targets wait for our own rustc build");
    assert!(applied.command.is_none() && applied.env.is_empty() && applied.tools.is_empty());
}

/// The entry that a rustc needed whose LLVM was older than the one of its std (the store had it until rustc 1.100.1). It shows what `lto = "profile"` finds.
const NO_LTO: &str = r#"
format = 1
[[workaround]]
id = "no-lto"
keeps = "approximate"
note = "the binary differs a little"
until_text = "a rustc whose LLVM matches its std is there"
[workaround.when]
programs = ["cargo"]
args_any = ["build", "rustc", "test", "bench", "install"]
tool = "rustc"
tool_origin = "store"
lto = "profile"
[workaround.does]
kind = "set_env"
[workaround.does.env]
"CARGO_PROFILE_{PROFILE}_LTO" = "false"
[workaround.proof]
fixture = "none.yml"
matches = ["prod:0"]
applied = "set CARGO_PROFILE_PROD_RELEASE_LTO=false"
"#;

fn lto_facts() -> Facts {
    let mut facts = facts();
    facts.profile_lto_given = Some(
        [("prod-release", "thin"), ("min-size", "fat"), ("fast", "off"), ("plain", "false")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    );
    facts
}

#[test]
fn an_entry_for_the_lto_of_the_profile_matches_the_rustc_of_the_store() {
    let set = entry(NO_LTO).unwrap();
    let entry = set.get("no-lto").unwrap();
    assert_eq!(entry.keeps, Keeps::Approximate);
    assert!(entry.available && !entry.to_confirm);
    assert!(entry.until_text.is_some());
    let facts = lto_facts();
    let why = matches(entry, &subject("cargo build --profile prod-release -p azul-dll --features=dist"), &facts).unwrap();
    assert!(why.iter().any(|w| w.contains("profile prod-release has lto = thin")), "{why:?}");
    assert!(why.iter().any(|w| w.contains("rustc comes from the tool store")), "{why:?}");
    assert!(matches(entry, &subject("cargo build --profile=min-size"), &facts).is_some());
    for no in ["cargo build", "cargo build --profile fast", "cargo build --profile plain", "cargo build --release", "cargo fmt --check", "cargo check --profile prod-release"] {
        assert!(matches(entry, &subject(no), &facts).is_none(), "{no}");
    }
    // an environment variable cannot drop a flag of the compiler: a -C lto flag is not this entry's business
    for flag in ["cargo rustc -- -C lto", "cargo rustc -- -Clto=thin", "cargo rustc --release -- -C lto=true"] {
        assert!(matches(entry, &subject(flag), &facts).is_none(), "{flag}");
    }
    // only for the rustc of the store: another one is no business of this entry
    let mut other = lto_facts();
    other.tool_origin.insert("rustc".to_string(), "other".to_string());
    assert!(matches(entry, &subject("cargo build --profile prod-release"), &other).is_none());
    other.tool_origin.clear();
    assert!(matches(entry, &subject("cargo build --profile prod-release"), &other).is_none());
    // the variable is named for the profile of the command
    let applied = apply(entry, &subject("cargo build --profile prod-release -p azul-dll"));
    assert_eq!(applied.env, vec![("CARGO_PROFILE_PROD_RELEASE_LTO".to_string(), "false".to_string())]);
    assert_eq!(applied.summary, "set CARGO_PROFILE_PROD_RELEASE_LTO=false");
    assert_eq!(apply(entry, &subject("cargo build --release")).env[0].0, "CARGO_PROFILE_RELEASE_LTO");
    assert_eq!(apply(entry, &subject("cargo build --profile=min-size")).env[0].0, "CARGO_PROFILE_MIN_SIZE_LTO");
}

fn cgu_facts() -> Facts {
    let mut facts = facts();
    facts.profile_cgu_given =
        Some([("prod-release", "1"), ("release", "16"), ("e2e-dll", "256"), ("small", "4")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect());
    facts
}

#[test]
fn the_codegen_units_entry_is_for_the_two_packages_of_the_native_lane_in_a_profile_of_few_units() {
    let set = set();
    let entry = set.get("codegen-units-native-lane").unwrap();
    assert_eq!(entry.keeps, Keeps::Approximate);
    assert!(entry.to_confirm && entry.available);
    assert!(entry.note.contains("5345 MB to 3900 MB") && entry.note.contains("81.5 MB to 84.0 MB"), "{}", entry.note);
    let facts = cgu_facts();
    let why = matches(entry, &subject("cargo build --profile prod-release -p azul-dll --features=dist"), &facts).unwrap();
    assert!(why.iter().any(|w| w.contains("it builds azul-dll")) && why.iter().any(|w| w.contains("codegen-units = 1")), "{why:?}");
    for yes in [
        "cargo build --profile prod-release --package azul-layout",
        "cargo build --profile=prod-release --package=azul-layout",
        "cargo build --profile prod-release -pazul-dll",
        "cargo rustc --profile small -p azul-dll -- -C opt-level=3",
        "cargo install --profile prod-release -p azul-dll",
    ] {
        assert!(matches(entry, &subject(yes), &facts).is_some(), "{yes}");
    }
    for no in [
        "cargo build --profile prod-release -p azul-css",
        "cargo build --profile prod-release",
        "cargo build --release -p azul-dll",
        "cargo build --profile e2e-dll -p azul-dll",
        "cargo build -p azul-dll",
        "cargo test --profile prod-release -p azul-layout",
        "cargo rustc --profile prod-release -- -p azul-dll",
        "make --profile prod-release -p azul-dll build",
    ] {
        assert!(matches(entry, &subject(no), &facts).is_none(), "{no}");
    }
    // a profile that does not say how many units it has is left alone
    assert!(matches(entry, &subject("cargo build --profile unknown -p azul-dll"), &facts).is_none());
    // the flags name the profile of the command, and the command is rewritten, not the manifest
    let applied = apply(entry, &subject("cargo build --profile prod-release -p azul-dll --features=dist"));
    assert_eq!(
        applied.summary,
        "add --config=profile.prod-release.package.azul-layout.codegen-units=16 --config=profile.prod-release.package.azul-dll.codegen-units=16"
    );
    let command = applied.command.unwrap();
    assert!(command.starts_with("cargo build --profile prod-release -p azul-dll --features=dist --config=profile.prod-release.package.azul-layout"), "{command}");
    // flags go in front of `--`
    let applied = apply(entry, &subject("cargo rustc --profile prod-release -p azul-dll -- -C opt-level=3"));
    assert!(applied.command.unwrap().ends_with("codegen-units=16 -- -C opt-level=3"));
}

#[test]
fn the_codegen_units_of_a_profile_follow_inherits_in_the_manifest_of_the_checkout() {
    let dir = Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-workaround-cgu-{}", std::process::id())));
    fs::create_dir_all(&dir).unwrap();
    let manifest = "[profile.release]\ncodegen-units = 16\n[profile.prod]\ninherits = \"release\"\ncodegen-units = 1\n[profile.child]\ninherits = \"prod\"\n\
                    [profile.text]\ncodegen-units = \"many\"\n";
    fs::write(dir.join("Cargo.toml"), manifest).unwrap();
    let facts = Facts::new(Some(dir.to_path_buf()));
    assert_eq!(facts.profile_codegen_units("release"), Some(16));
    assert_eq!(facts.profile_codegen_units("prod"), Some(1));
    assert_eq!(facts.profile_codegen_units("child"), Some(1));
    assert_eq!(facts.profile_codegen_units("bench"), Some(16));
    assert_eq!(facts.profile_codegen_units("text"), None);
    assert_eq!(facts.profile_codegen_units("dev"), None, "the default of cargo is not written in the manifest");
    // the lto of the same profiles still reads as before
    assert_eq!(facts.profile_lto("prod"), None);
    let _ = fs::remove_file(dir.join("Cargo.toml"));
    let _ = fs::remove_dir(&dir);
}

#[test]
fn an_entry_with_codegen_units_or_packages_is_read_and_a_wrong_number_is_refused() {
    let with = |extra: &str| GOOD.replace("args_all = [\"hello\"]", &format!("args_all = [\"hello\"]\n{extra}"));
    let set = entry(&with("package_any = [\"a\", \"b\"]\ncodegen_units_below = 16")).unwrap();
    assert_eq!(set.entries[0].when.package_any, ["a", "b"]);
    assert_eq!(set.entries[0].when.codegen_units_below, Some(16));
    assert_eq!(set.entries[0].looks_for(), "the program is echo, with hello, it builds a or b, the profile has codegen-units below 16");
    for bad in ["codegen_units_below = 0", "codegen_units_below = 1", "codegen_units_below = 300", "codegen_units_below = \"16\""] {
        assert!(entry(&with(bad)).unwrap_err().contains("codegen_units_below"), "{bad}");
    }
}

#[test]
fn an_entry_with_lto_on_also_takes_a_flag_of_the_compiler() {
    let text = GOOD.replace("args_all = [\"hello\"]", "args_all = [\"build\"]\nlto = \"on\"").replace("programs = [\"echo\"]", "programs = [\"cargo\"]");
    let set = entry(&text).unwrap();
    let flagged = &set.entries[0];
    let facts = lto_facts();
    assert!(matches(flagged, &subject("cargo build -- -C lto"), &facts).unwrap().iter().any(|w| w.contains("-C lto")));
    assert!(matches(flagged, &subject("cargo build --profile prod-release"), &facts).is_some());
    assert!(matches(flagged, &subject("cargo build"), &facts).is_none());
    assert!(matches(flagged, &subject("cargo build -- -C lto=off"), &facts).is_none());
    assert_eq!(profile_env_name("prod-release"), "PROD_RELEASE");
    assert_eq!(profile_env_name("a.b"), "A_B");
}

#[test]
fn the_profile_a_cargo_command_builds_with() {
    let of = |command: &str| profile_of(&subject(command).args);
    assert_eq!(of("cargo build"), "dev");
    assert_eq!(of("cargo build --release"), "release");
    assert_eq!(of("cargo build -r"), "release");
    assert_eq!(of("cargo build --profile prod-release"), "prod-release");
    assert_eq!(of("cargo build --profile=prod-release"), "prod-release");
    assert_eq!(of("cargo build --profile \"min-size\""), "min-size");
    assert_eq!(of("cargo +nightly test"), "test");
    assert_eq!(of("cargo bench"), "bench");
    assert_eq!(of("cargo install foo"), "release");
    assert_eq!(of("cargo test --release"), "release");
    assert_eq!(of("cargo rustc -- --release"), "dev", "after -- the words are the compiler's");
}

#[test]
fn the_lto_of_a_profile_follows_inherits_in_the_manifest_of_the_checkout() {
    let dir = Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-workaround-profile-{}", std::process::id())));
    fs::create_dir_all(&dir).unwrap();
    let manifest = "[profile.release]\nlto = \"fat\"\n[profile.dist]\ninherits = \"release\"\n[profile.size]\ninherits = \"dist\"\nlto = false\n\
                    [profile.loop-a]\ninherits = \"loop-b\"\n[profile.loop-b]\ninherits = \"loop-a\"\n";
    fs::write(dir.join("Cargo.toml"), manifest).unwrap();
    let facts = Facts::new(Some(dir.to_path_buf()));
    assert_eq!(facts.profile_lto("release").as_deref(), Some("fat"));
    assert_eq!(facts.profile_lto("dist").as_deref(), Some("fat"));
    assert_eq!(facts.profile_lto("size").as_deref(), Some("false"));
    assert_eq!(facts.profile_lto("bench").as_deref(), Some("fat"), "bench builds as release does");
    assert_eq!(facts.profile_lto("dev"), None);
    assert_eq!(facts.profile_lto("test"), None);
    assert_eq!(facts.profile_lto("loop-a"), None, "profiles that inherit in a circle end");
    assert_eq!(facts.profile_lto("nope"), None);
    let set = entry(NO_LTO).unwrap();
    let entry = set.get("no-lto").unwrap();
    assert!(matches(entry, &subject("cargo build --profile dist"), &facts).is_some());
    assert!(matches(entry, &subject("cargo build --profile size"), &facts).is_none());
    assert!(matches(entry, &subject("cargo bench"), &facts).is_some());
    assert!(matches(entry, &subject("cargo test"), &facts).is_none());
    // a manifest that is not TOML says nothing, and nothing breaks
    fs::write(dir.join("Cargo.toml"), "this is [not toml").unwrap();
    assert_eq!(Facts::new(Some(dir.to_path_buf())).profile_lto("release"), None);
    let _ = fs::remove_file(dir.join("Cargo.toml"));
    let _ = fs::remove_dir(&dir);
    assert_eq!(Facts::new(Some(dir.to_path_buf())).profile_lto("release"), None, "no manifest");
}

#[test]
fn an_entry_is_refused_for_an_origin_a_status_or_an_lto_that_is_not_known() {
    let with = |extra: &str| GOOD.replace("args_all = [\"hello\"]", &format!("args_all = [\"hello\"]\n{extra}"));
    assert!(entry(&with("tool = \"rustc\"\ntool_origin = \"other\"")).is_ok());
    assert!(entry(&with("tool_origin = \"other\"")).unwrap_err().contains("tool_origin needs a tool"));
    assert!(entry(&with("tool = \"rustc\"\ntool_origin = \"mine\"")).unwrap_err().contains("store or other"));
    assert!(entry(&with("lto = \"on\"")).is_ok());
    assert!(entry(&with("lto = \"off\"")).unwrap_err().contains("it is on or profile"));
    assert!(entry(&with("lto = \"profile\"")).is_ok());
    let status = |value: &str| GOOD.replace("keeps = \"approximate\"", &format!("keeps = \"approximate\"\nstatus = \"{value}\""));
    assert!(entry(&status("to confirm")).unwrap().entries[0].to_confirm);
    assert!(!entry(&status("confirmed")).unwrap().entries[0].to_confirm);
    assert!(entry(&status("maybe")).unwrap_err().contains("confirmed or to confirm"));
    let none = GOOD.replace("kind = \"add_flag\"\nflags = [\"--fast\"]", "kind = \"none\"");
    assert_eq!(entry(&none).unwrap().entries[0].does, Does::Nothing);
}

#[test]
fn an_entry_that_is_incomplete_is_refused_with_its_id() {
    for (from, to, word) in [
        ("keeps = \"approximate\"", "keeps = \"maybe\"", "maybe"),
        ("keeps = \"approximate\"\n", "", "keeps"),
        ("id = \"x-flag\"", "id = \"X Flag\"", "not an id"),
        ("kind = \"add_flag\"", "kind = \"explode\"", "explode"),
        ("until = \"tool 2.0.0\"", "until = \"tool\"", "until"),
        ("until = \"tool 2.0.0\"", "until = \"tool x.y\"", "version"),
        ("matches = [\"hello:0\"]", "matches = []", "matches"),
        ("programs = [\"echo\"]\nargs_all = [\"hello\"]", "", "looks for nothing"),
        ("format = 1", "format = 2", "format"),
    ] {
        let text = GOOD.replace(from, to);
        assert_ne!(text, GOOD, "{from}");
        let why = entry(&text).unwrap_err();
        assert!(why.contains(word), "{from} -> {why}");
    }
}

#[test]
fn an_id_twice_is_refused() {
    let doubled = format!("{GOOD}\n{}", GOOD.replace("format = 1\n", ""));
    assert!(entry(&doubled).unwrap_err().contains("twice"));
}

#[test]
fn a_good_entry_is_read() {
    let set = entry(GOOD).unwrap();
    let e = &set.entries[0];
    assert_eq!(e.keeps, Keeps::Approximate);
    assert!(e.available);
    assert_eq!(e.until, Some(("tool".to_string(), "2.0.0".to_string())));
    assert_eq!(e.does, Does::AddFlag { flags: vec!["--fast".to_string()] });
    assert_eq!(e.looks_for(), "the program is echo, with hello");
    assert_eq!(prove(e, None), Ok(()));
}

#[test]
fn a_file_of_entries_replaces_a_built_in_one_with_its_id() {
    let dir = Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-workaround-{}", std::process::id())));
    fs::create_dir_all(&dir).unwrap();
    let text = replacement_file();
    fs::write(dir.join("a.toml"), &text).unwrap();
    fs::write(dir.join("notes.txt"), "not read").unwrap();
    let loaded = Set::load(Some(&dir)).unwrap();
    assert_eq!(loaded.entries.len(), 9);
    assert_eq!(loaded.get("rustc-wrapper-cache").unwrap().keeps, Keeps::Approximate);
    assert_eq!(loaded.sources.len(), 2);
    // a file that cannot be read is an error, not a missing entry
    fs::write(dir.join("b.toml"), "this is not toml [").unwrap();
    assert!(Set::load(Some(&dir)).is_err());
    let _ = fs::remove_file(dir.join("a.toml"));
    let _ = fs::remove_file(dir.join("b.toml"));
    let _ = fs::remove_file(dir.join("notes.txt"));
    let _ = fs::remove_dir(&dir);
}

/// A file with `apt-from-store` as it is, `rustc-wrapper-cache` approximate, and one new entry.
fn replacement_file() -> String {
    let cut = BUILT_IN.find("[[workaround]]\nid = \"rustc-readonly-check\"").unwrap();
    let two = &BUILT_IN[..cut];
    let wrapper_at = two.find("[[workaround]]\nid = \"rustc-wrapper-cache\"").unwrap();
    let changed = format!("{}{}", &two[..wrapper_at], two[wrapper_at..].replacen("keeps = \"same\"", "keeps = \"approximate\"", 1));
    format!("{changed}\n{}", GOOD.replace("format = 1\n", ""))
}

#[test]
fn versions_and_ranges() {
    assert_eq!(parse_version("1.80.1"), Some(vec![1, 80, 1]));
    assert_eq!(parse_version("v2.0-nightly"), Some(vec![2, 0]));
    assert_eq!(parse_version("x"), None);
    assert_eq!(parse_version(""), None);
    let range = Range::parse(">=1.80, <1.103").unwrap();
    assert!(range.holds("1.80.0") && range.holds("1.102.9") && range.holds("1.100"));
    assert!(!range.holds("1.79.9") && !range.holds("1.103") && !range.holds("1.103.0"));
    assert!(!range.holds("nonsense"));
    assert!(Range::parse("=1.0").unwrap().holds("1.0.0"));
    assert!(Range::parse("").is_err() && Range::parse(">=").is_err() && Range::parse("~1.0").is_err());
}

#[test]
fn apt_from_store_wants_every_package_to_be_of_the_store() {
    let set = set();
    let apt = set.get("apt-from-store").unwrap();
    let yes = matches(apt, &subject("apt-get install -y curl jq"), &facts()).unwrap();
    assert!(yes.iter().any(|w| w.contains("in every job: curl, jq")), "{yes:?}");
    assert!(matches(apt, &subject("apt-get install -y curl libssl-dev"), &facts()).is_none());
    assert!(matches(apt, &subject("apt-get install -y curl fonts-dejavu-core"), &facts()).is_none(), "a job gets no files of a package");
    assert!(matches(apt, &subject("apt-get install -y -t noble-backports curl"), &facts()).is_none(), "a package of another release");
    assert!(matches(apt, &subject("apt-get install -y curl $EXTRA"), &facts()).is_none(), "a name made up at run time is not known");
    assert!(matches(apt, &subject("apt-get update"), &facts()).is_none());
    assert!(matches(apt, &subject("apt-get install"), &facts()).is_none(), "no package at all");
    assert!(matches(apt, &subject("/usr/bin/apt install -y tree"), &facts()).is_some(), "the folder of the program is left out");
    assert!(matches(apt, &subject("yum install curl"), &facts()).is_none());
}

#[test]
fn the_wrapper_is_left_out_when_the_step_has_its_own() {
    let set = set();
    let wrapper = set.get("rustc-wrapper-cache").unwrap();
    assert!(matches(wrapper, &subject("cargo build --release"), &facts()).is_some());
    let mut own = subject("cargo build");
    own.env_names.insert("RUSTC_WRAPPER".to_string());
    assert!(matches(wrapper, &own, &facts()).is_none());
    assert!(matches(wrapper, &subject("cargo fmt --check"), &facts()).is_none());
    let applied = apply(wrapper, &subject("cargo test"));
    assert_eq!(applied.env, vec![("AZCI_RUSTC_CACHE".to_string(), "1".to_string()), ("RUSTC_WRAPPER".to_string(), "AzCI".to_string())]);
}

#[test]
fn a_crate_of_the_lock_file_and_a_file_of_the_checkout_are_looked_up() {
    let set = set();
    let macros = set.get("proc-macro-process").unwrap();
    assert!(matches(macros, &subject("cargo build"), &facts()).is_none(), "no lock file: no crate");
    let mut with = Facts::new(None);
    with.lock_given = Some(["serde_derive".to_string()].into());
    assert!(matches(macros, &subject("cargo build"), &with).unwrap().iter().any(|w| w.contains("serde_derive")));

    let dir = Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-workaround-lock-{}", std::process::id())));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("Cargo.lock"), "[[package]]\nname = \"thiserror-impl\"\nversion = \"1.0.0\"\n").unwrap();
    let on_disk = Facts::new(Some(dir.to_path_buf()));
    assert!(matches(macros, &subject("cargo test"), &on_disk).is_some());
    assert!(on_disk.has_file("Cargo.lock") && !on_disk.has_file("nothing.here"));
    assert!(!on_disk.has_file("../Cargo.lock") && !on_disk.has_file("/etc/passwd"), "a path out of the checkout is no file of it");
    let _ = fs::remove_file(dir.join("Cargo.lock"));
    let _ = fs::remove_dir(&dir);
}

#[test]
fn a_tool_in_a_range_and_the_version_that_turns_an_entry_off() {
    let text = GOOD
        .replace("programs = [\"echo\"]\nargs_all = [\"hello\"]", "programs = [\"echo\"]\ntool = \"tool\"\ntool_versions = \">=1.0, <2.0\"")
        .replace("applied = \"add --fast\"", "applied = \"add --fast\"\ntool_versions = { tool = \"1.5.0\" }");
    let set = entry(&text).unwrap();
    let e = &set.entries[0];
    let mut known = Facts::new(None);
    assert!(matches(e, &subject("echo hello"), &known).is_none(), "the version is not known");
    known.tool_versions.insert("tool".to_string(), "1.5.0".to_string());
    assert!(matches(e, &subject("echo hello"), &known).is_some());
    known.tool_versions.insert("tool".to_string(), "2.0.0".to_string());
    assert!(matches(e, &subject("echo hello"), &known).is_none(), "out of the range, and the entry is off from 2.0.0");
    assert!(is_off(e, &known).unwrap().contains("2.0.0"));
    known.tool_versions.insert("tool".to_string(), "1.9.0".to_string());
    assert!(is_off(e, &known).is_none());
    assert_eq!(prove(e, None), Ok(()));
}

#[test]
fn an_action_and_an_error_text_are_matched() {
    let text = GOOD.replace("programs = [\"echo\"]\nargs_all = [\"hello\"]", "action = \"actions/cache\"\nerror = \"no space left\"");
    let set = entry(&text).unwrap();
    let e = &set.entries[0];
    let mut s = Subject { action: Some("actions/cache/restore@v4".to_string()), error: Some("write failed: no space left on device".to_string()), ..Subject::default() };
    assert!(matches(e, &s, &facts()).is_some());
    s.error = Some("other".to_string());
    assert!(matches(e, &s, &facts()).is_none());
    s.error = Some("no space left".to_string());
    s.action = Some("actions/cachet@v1".to_string());
    assert!(matches(e, &s, &facts()).is_none(), "actions/cachet is not below actions/cache");
}

#[test]
fn what_each_kind_does() {
    let rewrite = Does::Rewrite { from: "cargo check".to_string(), to: "cargo check --offline".to_string() };
    let mut e = entry(GOOD).unwrap().entries.remove(0);
    e.does = rewrite;
    let a = apply(&e, &subject("cargo check -p x"));
    assert_eq!(a.command.as_deref(), Some("cargo check --offline -p x"));
    e.does = Does::AddFlag { flags: vec!["--locked".to_string()] };
    let a = apply(&e, &subject("cargo build -- --nocapture"));
    assert_eq!(a.command.as_deref(), Some("cargo build --locked -- --nocapture"), "a flag goes in front of --");
    let again = apply(&e, &subject("cargo build --locked"));
    assert_eq!(again.command.as_deref(), Some("cargo build --locked"), "a flag that is there is not added twice");
    e.does = Does::SetEnv { env: vec![("A".to_string(), "1".to_string())] };
    assert_eq!(apply(&e, &subject("x")).summary, "set A=1");
    e.does = Does::Shim { name: "sudo".to_string() };
    assert_eq!(apply(&e, &subject("x")).summary, "shim sudo");
}

#[test]
fn a_workflow_is_scanned_step_by_step_and_never_written() {
    let text = "name: t\non: push\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: actions/checkout@v4\n      - run: |\n          echo hi\n          cargo build\n          cargo test\n";
    let wf = workflow(text);
    let found = scan(&wf, &set(), &facts());
    assert_eq!(found.len(), 1, "one step uses the wrapper, once: {found:?}");
    assert_eq!((found[0].job.as_str(), found[0].step, found[0].id.as_str()), ("a", 1, "rustc-wrapper-cache"));
    assert!(found[0].available && found[0].keeps == Keeps::Same);
    assert!(found[0].why.iter().any(|w| w.contains("cargo")));
    assert_eq!(wf.file, "test.yml");
}

#[test]
fn env_of_the_workflow_and_the_job_counts_as_set() {
    let text = "name: t\non: push\nenv:\n  RUSTC_WRAPPER: sccache\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: cargo build\n";
    assert!(scan(&workflow(text), &set(), &facts()).is_empty());
    let text = "name: t\non: push\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: RUSTC_WRAPPER=sccache cargo build\n";
    assert!(scan(&workflow(text), &set(), &facts()).is_empty(), "an assignment in front of the command counts");
}

#[test]
fn a_fixture_that_is_not_there_is_an_error_and_so_is_a_wrong_proof() {
    let mut e = entry(GOOD).unwrap().entries.remove(0);
    e.proof.fixture = "missing.yml".to_string();
    assert!(prove(&e, None).is_err());
    e.proof.fixture = "../none.yml".to_string();
    assert!(prove(&e, None).unwrap_err().contains("not a file name"));
    let mut e = entry(GOOD).unwrap().entries.remove(0);
    e.proof.matches = vec!["hello:1".to_string()];
    assert!(prove(&e, None).unwrap_err().contains("matches, and it does not"), "step 1 of the fixture is an action");
}

#[test]
fn the_plan_lists_workarounds_and_steps_without_one() {
    let text = "name: t\non: push\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: cargo check\n      - run: cargo build\n      - run: weird-tool --x\n";
    let wf = workflow(text);
    let mut other = facts();
    other.tool_origin.insert("rustc".to_string(), "other".to_string());
    let found = scan(&wf, &set(), &other);
    let blocked = vec![
        ("a".to_string(), "a".to_string(), Some(0), "cargo".to_string(), "missing".to_string()),
        ("a".to_string(), "a".to_string(), Some(2), "weird-tool".to_string(), "missing".to_string()),
        ("a".to_string(), "a".to_string(), Some(2), "weird-tool".to_string(), "missing".to_string()),
    ];
    let plans = plan(&found, &blocked, &[("a".to_string(), "a".to_string()), ("b".to_string(), "b".to_string())]);
    assert_eq!(plans.len(), 1, "a job with nothing to say is left out");
    let p = &plans[0];
    let ids: Vec<(usize, &str)> = p.used.iter().map(|f| (f.step, f.id.as_str())).collect();
    assert_eq!(ids, [(0, "rustc-readonly-check"), (1, "rustc-wrapper-cache")]);
    // step 0 matches an entry that is not available: still without one; step 2 has none; told once
    assert_eq!(p.without.len(), 2);
    let text = plan_text(&plans);
    assert!(text.contains("step 1: rustc-readonly-check (not available yet)"), "{text}");
    assert!(text.contains("step 2: rustc-wrapper-cache (same)"), "{text}");
    assert!(text.contains("step 3: no workaround for weird-tool (missing)"), "{text}");
    let json = plan_json(&plans);
    assert_eq!(json[0]["used"][1]["id"], "rustc-wrapper-cache");
    assert_eq!(json[0]["without"].as_array().map(Vec::len), Some(2));
}

fn command_subject(command: &str, wrappers: &[&str]) -> Subject {
    Subject { wrappers: wrappers.iter().map(|w| w.to_string()).collect(), ..subject(command) }
}

#[test]
fn a_program_that_starts_other_commands_gets_the_coreutils_of_the_store_and_a_path() {
    let set = set();
    let entry = set.get("path-from-store").unwrap();
    assert!(entry.available && entry.keeps == Keeps::Same);
    for command in ["make all", "which ls", "sh -c \"ls /usr/bin\"", "/usr/bin/make -j4"] {
        assert!(matches(entry, &subject(command), &facts()).is_some(), "{command}");
    }
    for command in ["sh build.sh", "echo hi", "cargo build", "bash -c \"make\""] {
        assert!(matches(entry, &subject(command), &facts()).is_none(), "{command}");
    }
    // `timeout 1 sleep 5` is the command sleep with the wrapper timeout: the wrapper is what starts commands
    let why = matches(entry, &command_subject("sleep 5", &["timeout"]), &facts()).unwrap();
    assert_eq!(why, vec!["the program is timeout".to_string()]);
    assert!(matches(entry, &command_subject("sleep 5", &["nohup"]), &facts()).is_none());
    let applied = apply(entry, &subject("make all"));
    assert_eq!(applied.engine_flags, vec!["--use coreutils".to_string()]);
    assert_eq!(applied.tools, vec!["coreutils".to_string()]);
    assert_eq!(applied.env, vec![("PATH".to_string(), "/bin:/usr/bin:/usr/local/bin".to_string())]);
    assert_eq!(applied.summary, "engine flag --use coreutils, set PATH=/bin:/usr/bin:/usr/local/bin");
    assert!(applied.command.is_none(), "the command is not rewritten");
}

#[test]
fn the_wrappers_of_a_command_are_read_from_the_script() {
    let text = "name: t\non: push\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: timeout 1 sleep 5\n      - run: sudo -n env A=1 make\n      - run: sleep 5\n";
    let found = scan(&workflow(text), &set(), &facts());
    let steps: Vec<(usize, &str)> = found.iter().filter(|f| f.id == "path-from-store").map(|f| (f.step, f.why[0].as_str())).collect();
    assert_eq!(steps, vec![(0, "the program is timeout"), (1, "the program is make")]);
}

#[test]
fn a_cxx_command_that_links_gets_the_c_plus_plus_libraries_and_never_libunwind() {
    let set = set();
    let entry = set.get("cxx-link-line").unwrap();
    assert!(entry.available && entry.keeps == Keeps::Same);
    for command in [
        "clang -std=c++23 -x c++ hello-iostream.cpp -o x.wasm",
        "clang -xc++ hello.txt -o x.wasm",
        "clang hello.cpp -o hello.wasm",
        "clang src/a.cc src/b.cxx -o app",
        "gcc a.C -o app",
        "g++ -O2 main.o util.o -o app",
        "clang++ -fno-exceptions -fno-rtti main.cc -o app",
        "c++ main.o",
    ] {
        assert!(matches(entry, &subject(command), &facts()).is_some(), "{command}");
    }
    for command in [
        "clang -c -x c++ hello.cpp -o hello.o",
        "g++ -S main.cc",
        "clang -E -x c++ a.cpp",
        "clang hello.c -o hello.wasm",
        "clang -x c hello.cpp -o x",
        "clang -xc hello.cpp -o x",
        "cargo build",
        "echo hello.cpp",
    ] {
        assert!(matches(entry, &subject(command), &facts()).is_none(), "{command}");
    }
    let why = matches(entry, &subject("clang -std=c++23 -x c++ a.cpp"), &facts()).unwrap();
    assert_eq!(why.last().unwrap(), "it compiles C++ (-x c++) and links it");
    let applied = apply(entry, &subject("clang -x c++ hello.cpp -o x.wasm"));
    assert_eq!(applied.command.as_deref(), Some("clang -x c++ hello.cpp -o x.wasm -lc++ -lc++abi"));
    assert_eq!(applied.link_args, vec!["-lc++".to_string(), "-lc++abi".to_string()]);
    assert_eq!(applied.summary, "add -lc++ -lc++abi to the link line and never -lunwind");
    let again = apply(entry, &subject("clang -x c++ hello.cpp -lc++ -o x.wasm"));
    assert_eq!(again.link_args, vec!["-lc++abi".to_string()], "a word that is there is not added twice");
    assert!(!applied.command.unwrap().contains("-lunwind"));
}

#[test]
fn an_entry_that_adds_a_word_it_says_it_never_adds_does_not_load() {
    let text = r#"
format = 1
[[workaround]]
id = "bad-link"
keeps = "same"
[workaround.when]
programs = ["clang"]
cxx_link = true
[workaround.does]
kind = "link_args"
args = ["-lc++", "-lunwind"]
never = ["-lunwind"]
[workaround.proof]
fixture = "none.yml"
matches = ["hello:0"]
applied = "x"
"#;
    let error = entry(text).unwrap_err();
    assert!(error.contains("never adds"), "{error}");
    let no_tool = GOOD.replace("kind = \"add_flag\"\nflags = [\"--fast\"]", "kind = \"engine_flag\"\nflags = [\"--use {tool}\"]");
    assert!(entry(&no_tool).unwrap_err().contains("names no tool"));
    let none = GOOD.replace("kind = \"add_flag\"\nflags = [\"--fast\"]", "kind = \"link_args\"");
    assert!(entry(&none).unwrap_err().contains("adds no words"));
}

/// The lines of open 5.4.5 that matter, in the order of the file: the trait with the two methods, then their bodies. The marker
/// `#[cfg(windows)]` with the same lines under it stands in both bodies, and the first is in `status_detached_with_timeout`.
const OPEN_LIB: &str = r#"
#[cfg(target_os = "haiku")]
mod haiku;

pub trait Launcher {
    fn status_detached_with_timeout(&mut self, timeout: Duration) -> io::Result<LauncherStatus>;
    fn spawn_detached(&mut self) -> io::Result<()>;
}

impl Launcher for Command {
    fn status_detached_with_timeout(&mut self, timeout: Duration) -> io::Result<LauncherStatus> {
        self.stdin(Stdio::null());
        #[cfg(unix)]
        unsafe {
            self.pre_exec(|| Ok(()));
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            self.creation_flags(1);
        }

        let mut child = self.spawn()?;
        wait(child, timeout)
    }

    fn spawn_detached(&mut self) -> io::Result<()> {
        self.stdin(Stdio::null());
        #[cfg(unix)]
        {
            self.spawn()?.wait().map(|_| ())
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            self.creation_flags(1);
            self.spawn().map(|_| ())
        }
    }
}

#[cfg(target_os = "haiku")]
use haiku as imp;
"#;

/// What the edits of an entry do to a text. Only the test needs it: nothing in a run applies an edit yet.
fn edited(text: &str, edits: &[SourceEdit]) -> Result<String, String> {
    let mut out = text.to_string();
    for edit in edits {
        match edit {
            SourceEdit::Replace { find, with } => out = out.replace(find.as_str(), with),
            SourceEdit::Insert { after, before, text } => {
                let from = out.find(after.as_str()).ok_or_else(|| format!("{after:?} is not in the text"))?;
                let at = from + out[from..].find(before.as_str()).ok_or_else(|| format!("{before:?} is not after {after:?}"))?;
                out.insert_str(at, text);
            }
        }
    }
    Ok(out)
}

#[test]
fn the_entry_for_the_open_crate_names_its_two_edits_and_waits() {
    let set = set();
    let entry = set.get("open-crate-on-wasi").unwrap();
    assert!(!entry.available, "nothing edits a crate in a run yet");
    assert_eq!(entry.keeps, Keeps::Approximate);
    let Does::EditSource { krate, file, edits } = &entry.does else { panic!("{:?}", entry.does) };
    assert_eq!((krate.as_str(), file.as_str(), edits.len()), ("open", "src/lib.rs", 2));
    assert!(matches!(&edits[0], SourceEdit::Replace { find, with } if find == "target_os = \"haiku\"" && with == "any(target_os = \"haiku\", target_os = \"wasi\")"));
    // the second edit has a place: the signature of the function, never the bare marker
    let SourceEdit::Insert { after, before, text } = &edits[1] else { panic!("{:?}", edits[1]) };
    assert_eq!(after, "fn spawn_detached(&mut self) -> io::Result<()> {");
    assert!(before.starts_with("        #[cfg(windows)]\n"));
    assert!(text.contains("#[cfg(target_os = \"wasi\")]") && text.contains("return Err(io::Error::from(io::ErrorKind::Unsupported));"), "{text}");
    // it matches a cargo build of a program whose lock file has open, and nothing else
    let mut with_open = facts();
    with_open.lock_given = Some(["open".to_string()].into());
    assert!(matches(entry, &subject("cargo build --target wasm32-wasip1"), &with_open).unwrap().iter().any(|w| w.contains("open")));
    assert!(matches(entry, &subject("cargo fmt --check"), &with_open).is_none());
    let mut without = facts();
    without.lock_given = Some(BTreeSet::new());
    assert!(matches(entry, &subject("cargo build"), &without).is_none());
    assert_eq!(prove(entry, None), Ok(()));
}

#[test]
fn the_second_edit_of_open_goes_into_spawn_detached_and_not_before_the_first_marker() {
    let set = set();
    let Does::EditSource { edits, .. } = &set.get("open-crate-on-wasi").unwrap().does else { panic!("not an edit") };
    let text = edited(OPEN_LIB, edits).unwrap();
    let block = "        #[cfg(target_os = \"wasi\")]\n        {\n            return Err(io::Error::from(io::ErrorKind::Unsupported));\n        }\n";
    assert_eq!(text.matches(block).count(), 1, "one block, and in one place");
    // the first edit: every marker of haiku, and no bare one left
    assert!(!text.contains("#[cfg(target_os = \"haiku\")]"));
    assert_eq!(text.matches("any(target_os = \"haiku\", target_os = \"wasi\")").count(), 2);
    // the block stands after the signature of spawn_detached (the one with a body, not the one of the trait) ...
    let body = text.find("fn spawn_detached(&mut self) -> io::Result<()> {").unwrap();
    let placed = text.find(block).unwrap();
    assert!(placed > body, "after the signature of spawn_detached");
    // ... directly in front of the #[cfg(windows)] block of that function ...
    let windows = text[body..].find("        #[cfg(windows)]").unwrap() + body;
    assert_eq!(placed + block.len(), windows);
    // ... and the first marker, in status_detached_with_timeout, is as it was
    let first = text.find("        #[cfg(windows)]").unwrap();
    assert!(first < body, "the first marker belongs to the other function");
    assert_eq!(&text[..body], &edited(OPEN_LIB, &edits[..1]).unwrap()[..body], "nothing before spawn_detached changed but the first edit");
    // an edit at the first marker would have put the block before it
    assert!(!text[..first].contains("return Err(io::Error::from(io::ErrorKind::Unsupported))"));
}

#[test]
fn an_edit_without_a_place_is_refused() {
    let entry = |does: &str| {
        format!(
            "format = 1\n[[workaround]]\nid = \"x-edit\"\nkeeps = \"approximate\"\nnote = \"n\"\n[workaround.when]\nprograms = [\"cargo\"]\n[workaround.does]\nkind = \"edit_source\"\n{does}[workaround.proof]\nfixture = \"none.yml\"\nmatches = [\"hello:0\"]\napplied = \"x\"\n"
        )
    };
    // an insert needs after, before and insert
    let bare = entry("crate = \"open\"\nfile = \"src/lib.rs\"\n[[workaround.does.edit]]\nbefore = \"#[cfg(windows)]\"\ninsert = \"x\"\n");
    assert!(Set::parse(&bare, "t.toml").unwrap_err().contains("`after`, `before` and `insert`"));
    // a file outside the crate
    let outside = entry("crate = \"open\"\nfile = \"../lib.rs\"\n[[workaround.does.edit]]\nreplace = \"a\"\nwith = \"b\"\n");
    assert!(Set::parse(&outside, "t.toml").unwrap_err().contains("not a path inside the crate"));
    // no edits at all
    let none = entry("crate = \"open\"\nfile = \"src/lib.rs\"\n");
    assert!(Set::parse(&none, "t.toml").unwrap_err().contains("has no [[workaround.does.edit]]"));
    let good = entry("crate = \"open\"\nfile = \"src/lib.rs\"\n[[workaround.does.edit]]\nreplace = \"a\"\nwith = \"b\"\n");
    assert!(Set::parse(&good, "t.toml").is_ok(), "{:?}", Set::parse(&good, "t.toml"));
}


#[test]
fn the_variables_of_an_entry_come_sorted_by_name_whatever_order_the_file_has() {
    let text = GOOD.replace(
        "kind = \"add_flag\"\nflags = [\"--fast\"]",
        "kind = \"wrapper\"\n[workaround.does.env]\nRUSTC_WRAPPER = \"AzCI\"\nAZCI_RUSTC_CACHE = \"1\"\nMIDDLE = \"m\"",
    );
    let set = entry(&text).unwrap();
    match &set.entries[0].does {
        Does::Wrapper { env } => {
            let names: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
            assert_eq!(names, ["AZCI_RUSTC_CACHE", "MIDDLE", "RUSTC_WRAPPER"]);
        }
        other => panic!("{other:?}"),
    }
}
