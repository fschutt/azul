use super::*;
use crate::shell::{self, Shell};

/// What the files of a made-up checkout are.
struct Place {
    files: Vec<(&'static str, &'static str)>,
    earlier: Vec<(usize, String, Option<Class>)>,
    functions: BTreeSet<String>,
    artifacts: bool,
    checkout: bool,
}

impl Place {
    fn new() -> Place {
        Place { files: Vec::new(), earlier: Vec::new(), functions: BTreeSet::new(), artifacts: false, checkout: true }
    }

    fn judge(&self, line: &str) -> Option<Judgement> {
        let command = shell::commands(line, Shell::Bash).remove(0);
        let path_state = |p: &str| {
            let p = p.trim_start_matches("./");
            match self.files.iter().find(|(name, _)| *name == p) {
                Some((_, text)) if text.starts_with("BINARY") => PathState::Binary,
                Some(_) => PathState::Script,
                None => PathState::Missing,
            }
        };
        let programs_in = |language: &str, p: &str| {
            let p = p.trim_start_matches("./");
            self.files.iter().find(|(name, _)| *name == p).map_or(InScript::NotThere, |(_, text)| in_script(language, text))
        };
        let earlier = |is: &dyn Fn(&str, Option<Class>) -> bool| self.earlier.iter().rev().find(|(_, text, class)| is(text, *class)).map(|(step, text, _)| (*step, text.clone()));
        let cx = Context {
            path_state: &path_state,
            programs_in: &programs_in,
            earlier: &earlier,
            functions: &self.functions,
            artifacts: self.artifacts,
            checkout: self.checkout,
        };
        judge(&command, &cx)
    }
}

fn class_of(line: &str) -> Option<Class> {
    Place::new().judge(line).and_then(|j| j.class)
}

#[test]
fn cargo_builds_runs_and_reports() {
    assert_eq!(class_of("cargo build --release -p azul-dll"), Some(Class::Builder));
    assert_eq!(class_of("cargo +nightly build -Zbuild-std --target x86_64-unknown-linux-gnu"), Some(Class::Builder));
    assert_eq!(class_of("cargo test -p azul-core"), Some(Class::Runner));
    assert_eq!(class_of("cargo test -p azul-core --no-run"), Some(Class::Builder));
    assert_eq!(class_of("cargo check --workspace"), Some(Class::Generator));
    assert_eq!(class_of("cargo clippy -- -D warnings"), Some(Class::Generator));
    assert_eq!(class_of("cargo doc --no-deps"), Some(Class::Generator));
    assert_eq!(class_of("cargo fmt --check"), Some(Class::Generator));
    assert_eq!(class_of("cargo publish -p azul-css"), Some(Class::Publisher));
    assert_eq!(class_of("cargo +nightly miri test --lib"), Some(Class::Runner));
    assert_eq!(class_of("cargo install cargo-deny"), Some(Class::Builder));
    assert_eq!(class_of("cargo ndk -t arm64-v8a build"), Some(Class::Builder));
}

#[test]
fn a_cargo_test_is_marked_maybe_wasm_with_its_crates_and_not_decided() {
    let place = Place::new();
    let j = place.judge("cargo test -p azul-css -p azul-core --lib").unwrap();
    assert!(j.maybe_wasm);
    assert_eq!(j.crates, ["azul-css", "azul-core"]);
    let j = place.judge("cargo test --workspace").unwrap();
    assert_eq!(j.crates, ["workspace"]);
    let j = place.judge("cargo test").unwrap();
    assert_eq!(j.crates, ["(the package of the folder)"]);
    // a program of another kind is not marked
    assert!(!place.judge("pytest tests").unwrap().maybe_wasm);
    assert!(!place.judge("cargo +nightly miri test").unwrap().maybe_wasm);
}

#[test]
fn azul_doc_is_a_generator_and_its_e2e_is_a_runner() {
    let place = Place::new();
    assert_eq!(place.judge("cargo run -r -p azul-doc codegen all").unwrap().class, Some(Class::Generator));
    assert_eq!(place.judge("cargo run -p azul-doc -- e2e e2e").unwrap().class, Some(Class::Runner));
    assert_eq!(place.judge("cargo run -p some-app").unwrap().class, Some(Class::Runner));
    assert_eq!(place.judge("./target/release/azul-doc codegen all").unwrap().class, Some(Class::Generator));
    assert_eq!(place.judge("./target/release/azul-doc e2e e2e").unwrap().class, Some(Class::Runner));
}

#[test]
fn a_path_an_earlier_step_built_is_an_execute_edge() {
    let mut place = Place::new();
    place.earlier.push((1, "cargo build --release -p x".to_string(), Some(Class::Builder)));
    let j = place.judge("./target/release/x --check").unwrap();
    assert_eq!(j.class, Some(Class::Runner));
    assert!(j.why.contains("built by step 2"), "{}", j.why);
    // nothing builds it in this job
    let j = Place::new().judge("./target/release/x").unwrap();
    assert_eq!(j.class, Some(Class::Runner));
    assert!(j.why.contains("no earlier step"), "{}", j.why);
    // a file of an artifact of an earlier job
    let mut place = Place::new();
    place.artifacts = true;
    assert!(place.judge("./dist/app").unwrap().why.contains("artifact"));
}

#[test]
fn a_path_that_nothing_makes_is_unknown_and_a_script_is_read_instead() {
    let j = Place::new().judge("./examples/y/run").unwrap();
    assert_eq!(j.class, None);
    assert!(j.why.contains("not in the checkout"), "{}", j.why);
    let mut place = Place::new();
    place.files.push(("scripts/x.sh", "echo hi"));
    place.files.push(("bin/tool", "BINARY"));
    assert!(place.judge("./scripts/x.sh").is_none());
    assert_eq!(place.judge("./bin/tool").unwrap().class, Some(Class::Runner));
    // something an earlier step wrote
    let mut place = Place::new();
    place.earlier.push((0, "make -C examples/y".to_string(), Some(Class::Builder)));
    let j = place.judge("./examples/y/run").unwrap();
    assert_eq!(j.class, Some(Class::Runner));
    assert!(j.why.contains("written by step 1"), "{}", j.why);
    let mut place = Place::new();
    place.checkout = false;
    assert!(place.judge("./examples/y/run").unwrap().why.contains("checkout is not known"));
}

#[test]
fn known_runners_publishers_and_generators() {
    assert_eq!(class_of("pytest -x tests/"), Some(Class::Runner));
    assert_eq!(class_of("ctest --output-on-failure"), Some(Class::Runner));
    assert_eq!(class_of("xvfb-run -a ./run-tests"), Some(Class::Runner));
    assert_eq!(class_of("go test ./..."), Some(Class::Runner));
    assert_eq!(class_of("go build ./..."), Some(Class::Builder));
    assert_eq!(class_of("make test"), Some(Class::Runner));
    assert_eq!(class_of("make"), Some(Class::Builder));
    assert_eq!(class_of("npm test"), Some(Class::Runner));
    assert_eq!(class_of("npm run build"), Some(Class::Generator));
    assert_eq!(class_of("mvn -B package"), Some(Class::Builder));
    assert_eq!(class_of("mvn -B clean verify"), Some(Class::Runner));
    assert_eq!(class_of("mvn deploy"), Some(Class::Publisher));
    assert_eq!(class_of("xcodebuild test -scheme x"), Some(Class::Runner));
    assert_eq!(class_of("xcrun simctl boot x"), Some(Class::Runner));
    assert_eq!(class_of("xcrun --sdk iphoneos --show-sdk-path"), Some(Class::Generator));
    assert_eq!(class_of("xcrun notarytool submit a.zip"), Some(Class::Publisher));
    assert_eq!(class_of("clang -c a.c"), Some(Class::Builder));
    assert_eq!(class_of("aarch64-linux-gnu-gcc a.c"), Some(Class::Builder));
    assert_eq!(class_of("cp a b"), Some(Class::Generator));
    assert_eq!(class_of("jq . x.json"), Some(Class::Generator));
    assert_eq!(class_of("apt-get install -y libssl-dev"), Some(Class::Generator));
}

#[test]
fn what_is_sent_out_is_a_publisher() {
    assert_eq!(class_of("gh release upload v1 a.zip"), Some(Class::Publisher));
    assert_eq!(class_of("gh release create v1"), Some(Class::Publisher));
    assert_eq!(class_of("gh release download v1"), Some(Class::Generator));
    assert_eq!(class_of("gh run list"), Some(Class::Generator));
    assert_eq!(class_of("gh api repos/a/b/issues -X POST"), Some(Class::Publisher));
    assert_eq!(class_of("gh api repos/a/b/issues"), Some(Class::Generator));
    assert_eq!(class_of("git push origin main"), Some(Class::Publisher));
    assert_eq!(class_of("git fetch --depth=1 origin x"), Some(Class::Generator));
    assert_eq!(class_of("curl -fsSL https://x/y -o y"), Some(Class::Generator));
    assert_eq!(class_of("curl -X PUT -T a.zip https://x/y"), Some(Class::Publisher));
    assert_eq!(class_of("curl --data-binary @a https://x/y"), Some(Class::Publisher));
    assert_eq!(class_of("codesign --sign - app"), Some(Class::Publisher));
    assert_eq!(class_of("codesign --verify app"), Some(Class::Generator));
    assert_eq!(class_of("gpg --detach-sign a"), Some(Class::Publisher));
    assert_eq!(class_of("gpg --import key"), Some(Class::Generator));
    assert_eq!(class_of("twine upload dist/*"), Some(Class::Publisher));
}

#[test]
fn what_cannot_be_said_is_unknown_and_never_guessed() {
    let j = Place::new().judge("frobnicate --now").unwrap();
    assert_eq!(j.class, None);
    assert!(j.why.contains("frobnicate"), "{}", j.why);
    let dynamic = Command { program: "$CC".to_string(), kind: Kind::Dynamic, args: Vec::new(), env: Vec::new(), wrappers: Vec::new() };
    let place = Place::new();
    let path_state = |_: &str| PathState::Missing;
    let programs_in = |_: &str, _: &str| InScript::NotThere;
    let cx = Context {
        path_state: &path_state,
        programs_in: &programs_in,
        earlier: &|_| None,
        functions: &place.functions,
        artifacts: false,
        checkout: true,
    };
    assert_eq!(judge(&dynamic, &cx).unwrap().class, None);
    assert_eq!(class_of("cargo some-odd-subcommand"), None);
    assert_eq!(class_of("npm run deploy-docs"), None);
    assert_eq!(class_of("bash -c 'echo hi'"), None);
}

#[test]
fn a_function_of_the_script_and_a_builtin_have_no_class_of_their_own() {
    let mut place = Place::new();
    place.functions.insert("need_file".to_string());
    assert!(place.judge("need_file target/x").is_none());
    assert!(place.judge("echo hi").is_none());
    assert!(place.judge("cd target").is_none());
}

#[test]
fn a_script_of_the_checkout_that_starts_no_program_is_a_generator() {
    let mut place = Place::new();
    place.files.push(("scripts/gate.py", "import json\nprint(json.dumps({}))\n"));
    place.files.push(("scripts/run.py", "import subprocess\nsubprocess.run(['cargo', 'build'])\n"));
    let j = place.judge("python3 scripts/gate.py --strict").unwrap();
    assert_eq!(j.class, Some(Class::Generator));
    assert!(!j.weak);
    let j = place.judge("python3 scripts/run.py").unwrap();
    assert_eq!(j.class, None);
    assert!(j.why.contains("starts programs"), "{}", j.why);
    let j = place.judge("python3 scripts/missing.py").unwrap();
    assert_eq!(j.class, None);
    assert_eq!(place.judge("python3 -m pytest x").unwrap().class, Some(Class::Runner));
    assert_eq!(place.judge("python3 -c 'print(1)'").unwrap().class, Some(Class::Generator));
    assert_eq!(place.judge("python3 -c 'import os; os.system(\"x\")'").unwrap().class, None);
    // bash with a script is read by the checker
    assert!(place.judge("bash scripts/x.sh").is_none());
    assert!(place.judge("bash -euo pipefail scripts/x.sh").is_none());
}

#[test]
fn actions_are_classed_by_name() {
    assert_eq!(judge_action("actions/checkout").class, Some(Class::Generator));
    assert_eq!(judge_action("actions/cache/restore").class, Some(Class::Generator));
    assert_eq!(judge_action("actions/setup-python").class, Some(Class::Generator));
    assert_eq!(judge_action("actions/deploy-pages").class, Some(Class::Publisher));
    assert_eq!(judge_action("softprops/action-gh-release").class, Some(Class::Publisher));
    assert_eq!(judge_action("reactivecircus/android-emulator-runner").class, Some(Class::Runner));
    assert_eq!(judge_action("somebody/odd-action").class, None);
    assert_eq!(judge_action("somebody/setup-thing").class, Some(Class::Generator));
}

#[test]
fn functions_are_found_by_their_definitions() {
    let found = functions_of("need_file() {\n  test -f \"$1\"\n}\nfunction other {\n  true\n}\nfoo=bar\necho hi\nretry () { :; }\n");
    assert!(found.contains("need_file"));
    assert!(found.contains("other"));
    assert!(found.contains("retry"));
    assert!(!found.contains("echo"));
    assert!(!found.contains("foo"));
}

#[test]
fn the_totals_follow_the_classes() {
    let job = |name: &str, class: Option<Class>, tools_ok: bool, maybe: bool, guest: bool| JobClass {
        job: name.to_string(),
        class,
        reason: String::new(),
        weak: false,
        maybe_wasm: maybe,
        crates: BTreeSet::new(),
        guest_possible: guest,
        os: "linux".to_string(),
        steps: vec![(class, 2)],
        found: BTreeSet::from([class]),
        unknown: Vec::new(),
        tools_ok,
    };
    let jobs = vec![
        job("a", Some(Class::Generator), true, false, false),
        job("b", Some(Class::Generator), false, false, false),
        job("c", Some(Class::Builder), true, false, false),
        job("d", Some(Class::Runner), true, true, false),
        job("e", Some(Class::Runner), true, false, true),
        job("f", Some(Class::Publisher), true, false, false),
        job("g", None, false, false, false),
    ];
    let t = totals(&jobs);
    assert_eq!(t.jobs, [2, 1, 2, 1]);
    assert_eq!(t.unknown_jobs, 1);
    assert_eq!((t.wasm_today, t.generator_needs_tools, t.cross_toolchain), (1, 1, 1));
    assert_eq!((t.runner_maybe_wasm, t.runner_native, t.runner_guest_possible, t.runner_lockdown), (1, 1, 1, 1));
    assert_eq!(t.publisher, 1);
    assert_eq!(t.steps, [4, 2, 4, 2]);
    assert_eq!(t.unknown_steps, 2);
    assert_eq!(t.json()["jobs"]["runner"], 2);
    assert_eq!(t.json()["jobs"]["unknown"], 1);
}

#[test]
fn a_request_to_this_machine_is_no_publication() {
    assert_eq!(class_of("curl -s -X POST http://localhost:8080/ -d '{}'"), Some(Class::Generator));
    assert_eq!(class_of("curl -d x http://127.0.0.1:9/ping"), Some(Class::Generator));
    // a variable URL cannot be told: it counts as sending, and says so
    let j = Place::new().judge("curl -s -d x \"$URL\"").unwrap();
    assert_eq!(j.class, Some(Class::Publisher));
    assert!(j.weak && j.why.contains("variable"), "{j:?}");
}

#[test]
fn cross_is_cargo_in_a_container_and_its_tests_are_not_portable() {
    let build = Place::new().judge("cross rustc --target i686-unknown-linux-gnu -p azul-dll --lib").unwrap();
    assert_eq!(build.class, Some(Class::Builder));
    assert!(build.why.starts_with("cross"), "{}", build.why);
    let test = Place::new().judge("cross test --target aarch64-unknown-linux-gnu -p azul-css").unwrap();
    assert_eq!(test.class, Some(Class::Runner));
    assert!(!test.maybe_wasm);
}

#[test]
fn a_redirection_is_no_program_and_small_tools_are_known() {
    let place = Place::new();
    assert!(judge_redirect(&place));
    for line in ["fc-match sans", "xcode-select -p", "vm_stat", "numfmt --to=iec 1024"] {
        assert_eq!(place.judge(line).and_then(|j| j.class), Some(Class::Generator), "{line}");
    }
    assert_eq!(class_of("npm init -y"), Some(Class::Generator));
}

fn judge_redirect(place: &Place) -> bool {
    let command = Command { program: "2>/dev/null".to_string(), kind: Kind::Program, args: Vec::new(), env: Vec::new(), wrappers: Vec::new() };
    let path_state = |_: &str| PathState::Missing;
    let programs_in = |_: &str, _: &str| InScript::NotThere;
    let cx = Context {
        path_state: &path_state,
        programs_in: &programs_in,
        earlier: &|_| None,
        functions: &place.functions,
        artifacts: false,
        checkout: true,
    };
    judge(&command, &cx).is_none()
}

#[test]
fn an_action_that_publishes_to_a_package_repository_is_a_publisher() {
    assert_eq!(judge_action("KSXGitHub/github-actions-deploy-aur").class, Some(Class::Publisher));
}
