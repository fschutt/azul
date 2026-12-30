//! Feature-closure gate ensuring shipped `azul-dll` (`dist`) excludes test/debug features
//! (`debug-server`, `e2e-scripting`, `e2e-test`, `test-hooks`, `web-e2e-runner`, or dependency
//! `e2e-server*` / `test-hooks`).
//!
//! Parses `[features]` from `Cargo.toml` directly to avoid adding TOML test dependencies to the
//! lockfile, and verifies `test-hooks` forwards through `azul-layout` and `azul-core` (see also
//! `azul-srcgate/tests/keyring_gate.rs` and `azul-core/tests/run_mode_*.rs`).

use std::collections::{BTreeMap, BTreeSet};

/// The features no shipped build may have. `web-e2e-runner` makes any azul binary the web test
/// runner (it spawns node, bun or deno).
const DOORS: [&str; 5] = [
    "test-hooks",
    "debug-server",
    "e2e-scripting",
    "e2e-test",
    "web-e2e-runner",
];

/// A dependency's feature that is the same door: named as `pkg/feature` or `pkg?/feature`.
const DEPENDENCY_DOORS: [&str; 3] = ["e2e-server", "e2e-server-http", "test-hooks"];

/// `line` without its `#` comment (a `#` inside a string stays).
fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    for (at, c) in line.char_indices() {
        match c {
            '"' => in_string = !in_string,
            '#' if !in_string => return &line[..at],
            _ => {}
        }
    }
    line
}

/// The strings of an array body, up to its closing bracket.
fn quoted(body: &str) -> Vec<String> {
    let body = body.split(']').next().unwrap_or_default();
    body.split('"')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, s)| s.to_string())
        .collect()
}

/// `[features]` of a manifest: name -> entries, comments dropped, multi-line arrays joined.
fn parse_features(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut table = BTreeMap::new();
    let mut in_features = false;
    let mut open: Option<(String, String)> = None;
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if let Some((name, body)) = open.as_mut() {
            body.push_str(line);
            body.push(' ');
            if line.contains(']') {
                table.insert(name.clone(), quoted(body));
                open = None;
            }
            continue;
        }
        if line.starts_with('[') {
            in_features = line == "[features]";
            continue;
        }
        if !in_features || line.is_empty() {
            continue;
        }
        let Some((name, rest)) = line.split_once('=') else {
            continue;
        };
        let (name, rest) = (name.trim(), rest.trim());
        let Some(array) = rest.strip_prefix('[') else {
            continue;
        };
        if array.contains(']') {
            table.insert(name.to_string(), quoted(array));
        } else {
            open = Some((name.to_string(), format!("{array} ")));
        }
    }
    table
}

fn dll_features() -> BTreeMap<String, Vec<String>> {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let text = std::fs::read_to_string(&manifest)
        .unwrap_or_else(|e| panic!("read {}: {e}", manifest.display()));
    parse_features(&text)
}

/// Every feature `root` switches on (itself included) and every raw entry along the way
/// (`dep:x`, `pkg/feature`, ...).
fn closure(
    table: &BTreeMap<String, Vec<String>>,
    root: &str,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut features = BTreeSet::new();
    let mut entries = BTreeSet::new();
    let mut todo = vec![root.to_string()];
    while let Some(name) = todo.pop() {
        if !features.insert(name.clone()) {
            continue;
        }
        for entry in table.get(&name).into_iter().flatten() {
            entries.insert(entry.clone());
            if table.contains_key(entry) {
                todo.push(entry.clone());
            }
        }
    }
    (features, entries)
}

/// The doors `root` switches on, in words.
fn doors_in(table: &BTreeMap<String, Vec<String>>, root: &str) -> Vec<String> {
    let (features, entries) = closure(table, root);
    let mut found: Vec<String> = DOORS
        .iter()
        .filter(|door| features.contains(**door))
        .map(|door| format!("feature `{door}`"))
        .collect();
    for entry in entries {
        let Some((_, feature)) = entry.split_once('/') else {
            continue;
        };
        if DEPENDENCY_DOORS.contains(&feature) {
            found.push(format!("`{entry}`"));
        }
    }
    found
}

#[test]
fn the_parse_finds_the_feature_table_it_is_about_to_judge() {
    let table = dll_features();
    assert!(
        table.len() > 40,
        "the dll has dozens of features: {}",
        table.len()
    );
    for must in [
        "dist",
        "build-dll",
        "debug-server",
        "e2e-scripting",
        "test-hooks",
    ] {
        assert!(table.contains_key(must), "no `{must}` in [features]");
    }
    let (dist, entries) = closure(&table, "dist");
    for member in [
        "cabi_export",
        "http",
        "telemetry",
        "db-sqlite",
        "iroh",
        "_internal_deps",
    ] {
        assert!(dist.contains(member), "`dist` lost `{member}`: {dist:?}");
    }
    assert!(
        entries.contains("azul-layout/probe"),
        "a dependency's feature is an entry"
    );

    // The parser on a table with comments, a multi-line array and a `#` inside a string.
    let sample = parse_features(
        "[package]\nname = \"x\"\n[features]\n# a comment\na = []\nb = [\"a\", \"c/d\"] # tail\nc = [\n  \"b\", # why\n  \"e\",\n]\n[dependencies]\nz = [\"nope\"]\n",
    );
    assert_eq!(sample["a"], Vec::<String>::new());
    assert_eq!(sample["b"], vec!["a", "c/d"]);
    assert_eq!(sample["c"], vec!["b", "e"]);
    assert!(!sample.contains_key("z"), "only [features] is read");
}

/// Verify the feature closure of `dist` enables no debug or test-hook doors.
#[test]
fn the_feature_closure_of_dist_holds_no_debug_server_no_e2e_scripting_and_no_test_hooks() {
    let table = dll_features();
    assert!(
        table.contains_key("dist"),
        "there is no `dist`: nothing ships without the doors"
    );
    let doors = doors_in(&table, "dist");
    assert!(doors.is_empty(), "`dist` switches on {doors:?}");
}

/// Verify `default` enables no debug or test-hook features (since `--features dist` without
/// `--no-default-features` includes `default`).
#[test]
fn the_feature_closure_of_the_defaults_holds_no_door() {
    let table = dll_features();
    let default = table.get("default").expect("the dll has a `default`");
    for door in DOORS {
        assert!(
            !default.iter().any(|entry| entry == door),
            "`default` names the door `{door}`: {default:?}"
        );
    }
    let doors = doors_in(&table, "default");
    assert!(doors.is_empty(), "`default` switches on {doors:?}");
    // What ships is the union of what it names and the defaults it did not switch off.
    let mut shipped = closure(&table, "dist").0;
    shipped.extend(closure(&table, "default").0);
    for door in DOORS {
        assert!(
            !shipped.contains(door),
            "`dist` + `default` switch on `{door}`"
        );
    }
}

/// The shipped extension modules are shipped: the wheel and the PHP extension are `dist` too (the
/// E2E builds add `debug-server` by name).
#[test]
fn the_python_and_the_php_extension_are_shipped_and_hold_no_door() {
    let table = dll_features();
    for shipped in ["python-extension", "php-extension"] {
        let doors = doors_in(&table, shipped);
        assert!(doors.is_empty(), "`{shipped}` switches on {doors:?}");
        let (features, _) = closure(&table, shipped);
        assert!(
            features.contains("dist"),
            "`{shipped}` is not built on `dist`"
        );
    }
}

/// `build-dll` is the developers' and the E2E builds' libazul: `dist` plus the two engines,
/// and never the test hooks (those are asked for by name, `build-dll,test-hooks`).
#[test]
fn build_dll_is_dist_plus_the_two_engines_and_nothing_of_the_test_hooks() {
    let table = dll_features();
    let (dist, _) = closure(&table, "dist");
    let (full, _) = closure(&table, "build-dll");
    assert!(
        dist.is_subset(&full),
        "build-dll lost part of dist: {:?}",
        dist.difference(&full)
    );
    let extra: BTreeSet<&str> = full.difference(&dist).map(String::as_str).collect();
    assert!(
        extra.contains("debug-server") && extra.contains("e2e-scripting"),
        "{extra:?}"
    );
    assert!(
        !full.contains("test-hooks"),
        "build-dll must not switch the test hooks on"
    );
    assert!(
        !dist.contains("build-dll"),
        "dist is the base, not a user of build-dll"
    );
}

/// A variable stays open in the library that ships when the code that reads it is not in there (`Why::Feature`). The reason has to be true:
/// the feature exists, and `dist` does not switch it on.
#[test]
fn a_variable_that_is_open_for_the_sake_of_a_feature_names_one_that_never_ships() {
    use azul::dev_switches::{Why, OPEN};
    let table = dll_features();
    let mut shipped = closure(&table, "dist").0;
    shipped.extend(closure(&table, "default").0);
    let mut seen = 0;
    for open in OPEN {
        match open.why {
            Why::Feature(feature) => {
                seen += 1;
                assert!(table.contains_key(feature), "{}: there is no feature `{feature}`", open.name);
                assert!(!shipped.contains(feature), "{}: `{feature}` ships", open.name);
            }
            Why::Choice | Why::Report | Why::HandedOver => {}
        }
    }
    assert!(seen > 10, "{seen}");
}

/// The mutant of the gate: a door written into `dist` is found, directly or through an implication.
#[test]
fn the_gate_sees_a_door_named_in_the_list_or_reached_through_another_feature() {
    let direct =
        parse_features("[features]\ndist = [\"a\", \"debug-server\"]\ndebug-server = []\na = []\n");
    assert_eq!(doors_in(&direct, "dist"), vec!["feature `debug-server`"]);
    let indirect = parse_features(
        "[features]\ndist = [\"a\"]\na = [\"b\"]\nb = [\"test-hooks\"]\ntest-hooks = []\n",
    );
    assert_eq!(doors_in(&indirect, "dist"), vec!["feature `test-hooks`"]);
    let dependency =
        parse_features("[features]\ndist = [\"a\"]\na = [\"azul-layout?/e2e-server-http\"]\n");
    assert_eq!(
        doors_in(&dependency, "dist"),
        vec!["`azul-layout?/e2e-server-http`"]
    );
    let clean = parse_features("[features]\ndist = [\"a\", \"azul-layout/probe\"]\na = []\n");
    assert!(doors_in(&clean, "dist").is_empty());
}

/// Verify `dll`'s `test-hooks` forwards to `azul-core` and `azul-layout` so E2E builds enable
/// test-hook env reading end to end.
#[test]
fn the_dlls_test_hooks_switch_on_the_hooks_of_core_and_layout() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the dll folder has a parent")
        .to_path_buf();
    let read = |folder: &str| {
        let manifest = root.join(folder).join("Cargo.toml");
        let text = std::fs::read_to_string(&manifest)
            .unwrap_or_else(|e| panic!("read {}: {e}", manifest.display()));
        parse_features(&text)
    };
    let dll = dll_features();
    let (_, dll_entries) = closure(&dll, "test-hooks");
    for must in ["azul-core?/test-hooks", "azul-layout?/test-hooks"] {
        assert!(
            dll_entries.contains(must),
            "the dll's `test-hooks` lost `{must}`: {dll_entries:?}"
        );
    }
    let (_, layout_entries) = closure(&read("layout"), "test-hooks");
    assert!(
        layout_entries.contains("azul-core/test-hooks"),
        "layout's `test-hooks` lost core's: {layout_entries:?}"
    );
    let (core_features, _) = closure(&read("core"), "test-hooks");
    assert!(
        core_features.contains("std"),
        "core's `test-hooks` needs `std` (the module is std-only): {core_features:?}"
    );
}

// Shipping build recipes must use `dist`.

/// The shell commands of a file: lines joined at a trailing `\`, comment lines dropped.
fn commands(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if current.is_empty() && line.starts_with('#') {
            continue;
        }
        current.push_str(line.trim_end_matches('\\'));
        current.push(' ');
        if !line.ends_with('\\') {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.trim().is_empty() {
        out.push(current);
    }
    out
}

/// The features a command asks for: `--features a,b`, `--features="a,b"` or `--features=a,b`.
fn features_asked(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    let words: Vec<&str> = command.split_whitespace().collect();
    for (at, word) in words.iter().enumerate() {
        let value = if let Some(rest) = word.strip_prefix("--features=") {
            Some(rest)
        } else if *word == "--features" {
            words.get(at + 1).copied()
        } else {
            None
        };
        if let Some(value) = value {
            out.extend(
                value
                    .trim_matches(|c| c == '"' || c == '\'')
                    .split(',')
                    .map(|f| f.trim().to_string())
                    .filter(|f| !f.is_empty()),
            );
        }
    }
    out
}

/// The profile a command asks for: `--profile x` or `--profile=x`.
fn profile_asked(command: &str) -> Option<&str> {
    let words: Vec<&str> = command.split_whitespace().collect();
    for (at, word) in words.iter().enumerate() {
        if let Some(rest) = word.strip_prefix("--profile=") {
            return Some(rest);
        }
        if *word == "--profile" {
            return words.get(at + 1).copied();
        }
    }
    None
}

/// The profiles whose output ships: `prod-release`, the `pyext` extension, and the
/// rust9x release build. `pyext-e2e` is a test artifact and is not one of them.
fn is_shipping_profile(command: &str) -> bool {
    matches!(profile_asked(command), Some("prod-release" | "pyext"))
        || command.contains("rust9x")
}

/// The features of the mobile libraries: the `MOBILE_FEATURES` of the workflow's `build_mobile` job.
fn mobile_features() -> Vec<String> {
    let workflow = repo_file(".github/workflows/rust.yml");
    let line = workflow
        .lines()
        .find(|l| l.trim_start().starts_with("MOBILE_FEATURES:"))
        .expect("the workflow names MOBILE_FEATURES");
    line.split_once(':')
        .expect("a key and a value")
        .1
        .trim()
        .trim_matches('"')
        .split(',')
        .map(|f| f.trim().to_string())
        .collect()
}

/// What is wrong with a shipping command of azul-dll: it must switch `dist` (or an extension that
/// is built on it) on and no door. The mobile libraries are the one other kind: the lean set
/// `--no-default-features --features "$MOBILE_FEATURES,..."`, which has no `dist` and must have no door.
fn shipping_fault(command: &str, table: &BTreeMap<String, Vec<String>>) -> Option<String> {
    let mut asked = features_asked(command);
    let lean = command.contains("--no-default-features")
        && asked.iter().any(|f| f == "$MOBILE_FEATURES");
    if lean {
        asked.retain(|f| f != "$MOBILE_FEATURES");
        asked.extend(mobile_features());
    }
    let mut on = BTreeSet::new();
    for feature in &asked {
        on.extend(closure(table, feature).0);
    }
    if !lean && !on.contains("dist") {
        return Some(format!("builds without `dist`: {command}"));
    }
    DOORS
        .iter()
        .find(|door| on.contains(**door))
        .map(|door| format!("switches on `{door}` ({asked:?}): {command}"))
}

fn repo_file(path: &str) -> String {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the dll folder has a parent")
        .join(path);
    std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("read {}: {e}", file.display()))
}

/// Debug builds that are published as such, by what names them in the command.
const DEBUG_ARTIFACTS: [&str; 1] = ["target/azuldbg"];

/// Verify release workflow jobs and the AUR `PKGBUILD` build `dist` rather than
/// `build-dll` (which includes `debug-server` and `e2e-scripting`).
#[test]
fn the_recipes_that_ship_libazul_build_dist_and_never_build_dll() {
    let table = dll_features();
    let mut faults = Vec::new();
    let mut seen = 0;
    for command in commands(&repo_file(".github/workflows/rust.yml")) {
        let shipping = command.contains("azul-dll")
            && (command.contains("build") || command.contains(" rustc "))
            && is_shipping_profile(&command);
        if !shipping
            || DEBUG_ARTIFACTS
                .iter()
                .any(|a| command.contains(a) && command.contains("debug-server"))
        {
            continue;
        }
        seen += 1;
        faults.extend(shipping_fault(&command, &table));
    }
    assert!(
        seen >= 5,
        "the scanner found {seen} shipping commands in the workflow"
    );
    for file in ["packaging/aur/PKGBUILD"] {
        let mut here = 0;
        for command in commands(&repo_file(file)) {
            if command.contains("cargo build") && command.contains("azul-dll") {
                here += 1;
                faults.extend(shipping_fault(&command, &table).map(|f| format!("{file}: {f}")));
            }
        }
        assert!(here >= 1, "{file}: no `cargo build -p azul-dll` found");
    }
    assert!(
        faults.is_empty(),
        "shipping recipes that are not `dist`:\n{}",
        faults.join("\n")
    );
}

/// The mutants of the recipe scanner: a release command with `build-dll`, with `dist` and a door
/// by name, and with no `dist` at all are each found; `dist` and the extensions pass.
#[test]
fn the_recipe_scanner_sees_build_dll_a_door_by_name_and_a_missing_dist() {
    let table = dll_features();
    let ok = |c: &str| shipping_fault(c, &table).is_none();
    assert!(ok(
        r#"cargo build --profile prod-release -p azul-dll --features="dist""#
    ));
    assert!(ok(
        "cargo build --release -p azul-dll --lib --features python-extension"
    ));
    assert!(ok(
        "cargo build --release -p azul-dll --features dist,web-transpiler-static"
    ));
    assert!(!ok(
        r#"cargo build --profile prod-release -p azul-dll --features="build-dll""#
    ));    // `cargo rustc` and `cross rustc` build the shipped libraries too, a crate type at a time.
    assert!(ok(
        r#"cargo rustc --profile prod-release -p azul-dll --features="dist" --lib --crate-type staticlib"#
    ));
    assert!(!ok(
        r#"cargo rustc --profile prod-release -p azul-dll --features="build-dll" --lib --crate-type staticlib"#
    ));
    // The mobile libraries: the lean set passes, the lean set with a door does not, and a build that
    // names `$MOBILE_FEATURES` without `--no-default-features` carries the defaults and is not lean.
    assert!(ok(
        r#"cargo build --profile prod-release --target aarch64-apple-ios -p azul-dll --no-default-features --features "$MOBILE_FEATURES""#
    ));
    assert!(!ok(
        r#"cargo build --profile prod-release --target aarch64-apple-ios -p azul-dll --no-default-features --features "$MOBILE_FEATURES,debug-server""#
    ));
    assert!(!ok(
        r#"cargo build --profile prod-release --target aarch64-apple-ios -p azul-dll --features "$MOBILE_FEATURES""#
    ));

    assert!(!ok(
        "cargo build --release -p azul-dll --features dist,debug-server"
    ));
    assert!(!ok(
        "cargo build --release -p azul-dll --features dist,test-hooks"
    ));
    assert!(!ok("cargo build --release -p azul-dll"));
    // Continuation lines are one command; comments are none.
    let joined = commands("# cargo build -p azul-dll --features build-dll\ncargo build \\\n  -p azul-dll \\\n  --features build-dll\n");
    assert_eq!(joined.len(), 1, "{joined:?}");
    assert!(!ok(&joined[0]));
    assert_eq!(
        features_asked(r#"x --features "a,b" --features=c"#),
        vec!["a", "b", "c"]
    );
}

/// The shipping-profile scan reads the profile word, not a substring: the shipped
/// `pyext` extension is a shipping recipe, the `pyext-e2e` test artifact is not.
#[test]
fn the_shipping_profile_is_the_profile_word_not_a_substring() {
    assert!(is_shipping_profile(
        r#"cargo build --profile pyext -p azul-dll --lib --features="python-extension" --target-dir target/pyext"#
    ));
    assert!(is_shipping_profile(
        r#"cargo build --profile=prod-release -p azul-dll --features="dist""#
    ));
    assert!(!is_shipping_profile(
        r#"cargo build --profile pyext-e2e -p azul-dll --lib --features python-extension,debug-server --target-dir target/pyext-e2e"#
    ));
    assert!(!is_shipping_profile(
        r#"cargo build --release -p azul-dll --features build-dll,debug-server"#
    ));
    assert!(is_shipping_profile(
        r#"cargo +rust9x build --release --target i686-rust9x-windows-msvc -p azul-dll"#
    ));
}

// HTTP client is an explicit part of the gate, not a side effect of updater.

/// Verify `_internal_deps` (included in `link-static`, `build-dll`, and `dist`) explicitly
/// enables `azul-layout?/http` so mobile and desktop builds keep HTTPS independent of `updater`.
#[test]
fn the_shared_gate_names_the_http_client_for_the_desktop_and_the_mobile_sets() {
    let table = dll_features();
    for set in ["link-static", "build-dll", "dist"] {
        let (features, entries) = closure(&table, set);
        assert!(
            features.contains("http"),
            "the closure of `{set}` does not name the dll feature `http`: {features:?}"
        );
        assert!(
            entries.contains("azul-layout?/http"),
            "no feature of `{set}` reaches azul-layout's `http`"
        );
    }
}

// Shipped features required by public API behavior.

/// Verify `dist` enables full hyphenation dictionaries (`text_layout_hyphenation_all`) and
/// `icu_chrono` (`IcuDate::now()`), and `icu` enables `icu_chrono`.
#[test]
fn the_feature_closure_of_dist_holds_the_hyphenation_of_every_language_and_the_clock() {
    let table = dll_features();
    let (features, entries) = closure(&table, "dist");
    assert!(
        features.contains("hyphenation-all"),
        "dist does not switch on the dll's `hyphenation-all`: {features:?}"
    );
    assert!(
        entries.contains("azul-layout/text_layout_hyphenation_all"),
        "no feature of dist reaches azul-layout's text_layout_hyphenation_all"
    );
    assert!(
        entries.contains("azul-layout/icu_chrono"),
        "no feature of dist reaches azul-layout's icu_chrono (IcuDate::now())"
    );
    // a build with `icu` has the clock, whatever else it has: the api declares the functions
    let (_, icu_entries) = closure(&table, "icu");
    assert!(icu_entries.contains("azul-layout/icu_chrono"));
}

// Optional features forward to their backing crate features and stay disabled in shipped builds.

/// `[features]` of the manifest of the crate in `dir` (a folder next to the dll's).
fn manifest_features(dir: &str) -> BTreeMap<String, Vec<String>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(dir)
        .join("Cargo.toml");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    parse_features(&text)
}

/// Verify optional format/feature flags (`qoi`, `ff`, `dds`, `exr`, `http-cookies`,
/// `zip-deflate64`, `png-zlib-rs`, `iroh-portmapper`, `db-fts`) forward to their backing
/// crate features and remain disabled in `default` and shipped sets.
#[test]
fn the_named_features_reach_the_crate_features_they_name_and_no_shipped_set_has_them() {
    let dll = dll_features();
    let layout = manifest_features("layout");
    // (the feature, what it reaches in the dll's table, what it reaches in azul-layout's)
    let named: [(&str, &str, Option<&str>); 9] = [
        ("qoi", "azul-layout/qoi", Some("image/qoi")),
        ("ff", "azul-layout/ff", Some("image/ff")),
        ("dds", "azul-layout/dds", Some("image/dds")),
        ("exr", "azul-layout/exr", Some("image/exr")),
        ("http-cookies", "azul-layout/http-cookies", Some("ureq/cookies")),
        ("zip-deflate64", "azul-layout/zip-deflate64", Some("zip/deflate64")),
        ("png-zlib-rs", "azul-layout/png-zlib-rs", Some("png/zlib-rs")),
        ("iroh-portmapper", "iroh?/portmapper", None),
        ("db-fts", "turso?/fts", None),
    ];
    for (feature, in_dll, in_layout) in named {
        let (_, entries) = closure(&dll, feature);
        assert!(
            entries.contains(in_dll),
            "the dll's `{feature}` does not reach `{in_dll}`: {entries:?}"
        );
        if let Some(wanted) = in_layout {
            let (_, entries) = closure(&layout, feature);
            assert!(
                entries.contains(wanted),
                "azul-layout's `{feature}` does not reach `{wanted}`: {entries:?}"
            );
        }
    }
    // off by default: neither the defaults nor a shipped set name one of them
    for set in ["default", "dist", "build-dll", "link-static"] {
        let (features, _) = closure(&dll, set);
        for (feature, _, _) in named {
            assert!(
                !features.contains(feature),
                "`{set}` switches on the named feature `{feature}`"
            );
        }
    }
    let (layout_default, _) = closure(&layout, "default");
    for (feature, _, in_layout) in named {
        assert!(
            in_layout.is_none() || !layout_default.contains(feature),
            "azul-layout's defaults switch on the named feature `{feature}`"
        );
    }
}
