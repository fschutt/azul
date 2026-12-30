//! `cache suggest`: which folders of a workflow are worth a cache, and which are already kept.

use super::*;
use crate::scratch::Scratch;

fn flow(text: &str) -> Workflow {
    workflow::read(text, "test.yml", &workflow::Options::default()).unwrap()
}

fn find<'a>(list: &'a [Suggestion], profile: &str) -> &'a Suggestion {
    list.iter().find(|s| s.profile == profile).unwrap_or_else(|| panic!("no suggestion for {profile}: {list:?}"))
}

/// Without the line, readers take an entry that does not say where it was made: one of a native compile, for example.
#[test]
fn the_text_of_a_pool_list_always_demands_the_lane() {
    let room = azul_testroom::Room::new("pool-list-text");
    let key = room.path().join("machine.pub");
    std::fs::write(&key, cache_trust::Signing::generate().unwrap().public_hex()).unwrap();
    let args = |more: &[&str]| more.iter().map(|word| word.to_string()).chain([key.display().to_string()]).collect::<Vec<_>>();
    let text = text_of_pool_list(&args(&["--serial", "3", "--host", "vps1"])).unwrap();
    assert!(text.lines().any(|line| line == "lane required") && text.contains(" host vps1\n"), "{text}");
    assert!(text_of_pool_list(&args(&[])).unwrap_err().contains("--serial"));
}

const WORKFLOW: &str = r#"
name: t
on: push
jobs:
  web:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
      - run: npm ci
      - run: npm test
  web2:
    runs-on: ubuntu-22.04
    steps:
      - run: npm install --no-audit && npx tsc
  py:
    runs-on: ubuntu-22.04
    steps:
      - run: python3 -m pip install -r requirements.txt
      - run: pytest
  rust:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo build --release
      - run: cargo test -p a
  rust2:
    runs-on: macos-14
    steps:
      - uses: Swatinem/rust-cache@v2
      - run: cargo check
  go:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/setup-go@v5
      - run: go test ./...
  gradle:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/cache@v4
        with:
          path: |
            ~/.gradle/caches
            ~/.gradle/wrapper
          key: gradle-${{ hashFiles('**/*.gradle*') }}
      - run: ./gradlew assembleDebug
  node-cached:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/setup-node@v4
        with:
          node-version: 20
          cache: npm
      - run: npm ci
  none:
    runs-on: ubuntu-22.04
    steps:
      - run: echo hello
      - run: ls -l
"#;

#[test]
fn commands_that_fill_a_folder_are_found_by_their_program_and_first_word() {
    let list = suggest(&flow(WORKFLOW), None);
    let names: Vec<&str> = list.iter().map(|s| s.profile).collect();
    for wanted in ["npm", "pip", "cargo", "go", "gradle"] {
        assert!(names.contains(&wanted), "{wanted} is missing from {names:?}");
    }
    // `echo`, `ls`, `pytest`, `npx` fill no folder of the table
    for not in ["yarn", "pnpm", "maven", "bundler"] {
        assert!(!names.contains(&not), "{not} was not asked for");
    }
    let npm = find(&list, "npm");
    assert_eq!(npm.jobs, vec!["web", "web2", "node-cached"]);
    assert_eq!(npm.steps, 3);
    assert_eq!(npm.dirs, vec!["~/.npm"]);
    assert!(npm.keys.contains(&"package-lock.json".to_string()));
    // `python3 -m pip install` is pip
    assert_eq!(find(&list, "pip").jobs, vec!["py"]);
    assert_eq!(find(&list, "cargo").jobs, vec!["rust", "rust2"]);
    // the most used first
    assert_eq!(list[0].profile, "npm");
}

#[test]
fn a_job_that_already_keeps_the_folder_is_marked() {
    let list = suggest(&flow(WORKFLOW), None);
    assert_eq!(find(&list, "npm").covered, vec!["node-cached"]);
    assert_eq!(find(&list, "cargo").covered, vec!["rust2"]);
    assert_eq!(find(&list, "go").covered, vec!["go"]);
    assert_eq!(find(&list, "gradle").covered, vec!["gradle"]);
    assert!(find(&list, "pip").covered.is_empty());
    assert!(find(&list, "npm").text().contains("already caches it in 1 of them"));
}

#[test]
fn the_key_files_are_looked_for_at_the_top_of_the_checkout() {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-suggest-{}", std::process::id())));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package-lock.json"), "{}").unwrap();
    fs::write(dir.join("requirements-dev.txt"), "").unwrap();
    let list = suggest(&flow(WORKFLOW), Some(&dir));
    let npm = find(&list, "npm");
    assert!(npm.checkout);
    assert_eq!(npm.found_keys, vec!["package-lock.json"]);
    // a star matches any text
    assert_eq!(find(&list, "pip").found_keys, vec!["requirements*.txt"]);
    assert!(find(&list, "cargo").found_keys.is_empty());
    assert!(find(&list, "cargo").text().contains("none of them is at the top of the checkout"));
    // without a checkout nothing is claimed
    let alone = suggest(&flow(WORKFLOW), None);
    assert!(!find(&alone, "npm").checkout);
    assert!(find(&alone, "npm").found_keys.is_empty());
}

#[test]
fn a_python_without_the_pip_module_and_other_programs_are_no_suggestion() {
    let text = "name: t\non: push\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: python3 build.py\n      - run: bun run build\n      - run: yarn\n      - run: ./gradlew\n      - run: bundle exec rake\n";
    let list = suggest(&flow(text), None);
    let names: Vec<&str> = list.iter().map(|s| s.profile).collect();
    // `yarn` alone installs, `./gradlew` is gradle, `bundle exec` is not an install, `bun run` is not
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.contains(&"yarn") && names.contains(&"gradle"));
}

#[test]
fn the_text_and_the_json_say_the_same() {
    let list = suggest(&flow(WORKFLOW), None);
    let npm = find(&list, "npm");
    let text = npm.text();
    assert!(text.starts_with("npm: 3 jobs, 3 steps."), "{text}");
    assert!(text.contains("~/.npm") && text.contains("jobs: web, web2, node-cached"), "{text}");
    let json = npm.json();
    assert_eq!(json["profile"], "npm");
    assert_eq!(json["jobs"].as_array().unwrap().len(), 3);
    assert_eq!(json["covered"][0], "node-cached");
}

#[test]
fn program_names_lose_their_path_and_suffix() {
    assert_eq!(program_name("./gradlew"), "gradlew");
    assert_eq!(program_name("C:\\tools\\Npm.CMD"), "npm");
    assert_eq!(program_name("/usr/bin/pip3"), "pip3");
}

#[cfg(unix)]
#[test]
fn a_line_that_sets_a_variable_holds_any_value_as_a_value() {
    assert_eq!(export_line("AZCI_CACHE_DIR", "/home/a/.cache"), "export AZCI_CACHE_DIR=/home/a/.cache");
    for value in ["it's $(exit 9) `exit 9`; exit 9 \"x", "/a b/cache", "", "one\ntwo"] {
        let line = format!("{}\nprintf %s \"$X\"", export_line("X", value));
        let done = std::process::Command::new("sh").args(["-c", &line]).output().unwrap();
        assert!(done.status.success() && String::from_utf8_lossy(&done.stdout) == value, "{line}");
    }
}
