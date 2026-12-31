use std::{fs, path::Path};

use super::*;
use crate::tools::Patch;

fn sample() -> Catalogue {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/tools.json.sample");
    Catalogue::from_manifest(&fs::read_to_string(file).unwrap(), "tools.json").unwrap()
}

fn row(name: &str, provenance: Provenance) -> Tool {
    Tool {
        name: name.to_string(),
        version: "1.0".to_string(),
        target: "wasm32-wasix".to_string(),
        bytes: 1,
        provenance,
        variables: Vec::new(),
    }
}

#[test]
fn the_manifest_says_what_is_built_and_what_is_not() {
    let catalogue = sample();
    assert_eq!(catalogue.get("cargo").unwrap().state, State::Built);
    assert_eq!(catalogue.get("python").unwrap().state, State::Built);
    match &catalogue.get("gh").unwrap().state {
        State::NotBuilt(why) => assert!(why.contains("Does not build for WASI"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(catalogue.get("wasmer").unwrap().patches.len(), 5);
    assert!(catalogue.get("python").unwrap().patches.is_empty());
}

#[test]
fn one_entry_can_name_several_tools() {
    let catalogue = sample();
    assert!(matches!(catalogue.get("gdb").unwrap().state, State::NotBuilt(_)));
    assert!(matches!(catalogue.get("lldb").unwrap().state, State::NotBuilt(_)));
    assert!(matches!(catalogue.get("ocaml").unwrap().state, State::NotBuilt(_)));
    assert!(catalogue.get("gdb, lldb").is_none());
}

#[test]
fn a_program_is_found_by_the_tool_that_installs_it() {
    let catalogue = sample();
    assert_eq!(catalogue.tool_of("sort").unwrap().name, "coreutils");
    assert_eq!(catalogue.tool_of("tee").unwrap().name, "coreutils");
    assert_eq!(catalogue.tool_of("python3").unwrap().name, "python");
    assert_eq!(catalogue.tool_of("xargs").unwrap().name, "find");
    assert_eq!(Catalogue::name_for("cmp"), Some("diffutils"));
    assert_eq!(Catalogue::name_for("awk"), Some("gawk"));
    assert_eq!(catalogue.tool_of("gh").unwrap().name, "gh");
    assert!(catalogue.tool_of("no-such-program").is_none());
    assert_eq!(Catalogue::name_for("sha256sum"), Some("coreutils"));
    assert_eq!(Catalogue::name_for("luajit"), Some("luajit-syntax"));
    assert_eq!(Catalogue::name_for("luajit-syntax"), Some("luajit-syntax"));
    assert_eq!(Catalogue::name_for("gpg"), Some("gpg-sign"));
    assert_eq!(Catalogue::name_for("gpg2"), Some("gpg-sign"));
    assert_eq!(Catalogue::name_for("createrepo_c"), Some("createrepo-c"));
    assert_eq!(Catalogue::name_for("createrepo"), Some("createrepo-c"));
    assert_eq!(Catalogue::name_for("perl"), Some("perl"));
    assert_eq!(Catalogue::name_for("cpanm"), Some("perl"));
    for program in ["clippy-driver", "rustfmt", "cargo-clippy", "cargo-fmt"] {
        assert_eq!(Catalogue::name_for(program), Some("rustc"), "{program}");
    }
    assert_eq!(Catalogue::name_for("brew"), None);
}

/// The commands of the packages of the tool store: the packages of the signed list 2026122103, and for a row that we build ourselves its `commands` in
/// tools.json; `null` is a file that is one program.
/// A row can say why one package is no tool, while another one brings its program.
#[test]
fn a_row_without_a_build_hides_no_tool_that_brings_the_program() {
    let list = |tools: &str| Catalogue::from_manifest(&format!("{{\"tools\": [{tools}]}}"), "tools.json").unwrap();
    let (no, built) = (r#"{"name": "flex", "get": "no", "why": "needs a registry"}"#, r#"{"name": "wasix-flex", "get": "build"}"#);
    assert_eq!(list(&format!("{no}, {built}")).tool_of("flex").unwrap().name, "wasix-flex");
    // alone it says why
    assert!(matches!(&list(no).tool_of("flex").unwrap().state, State::NotBuilt(why) if why == "needs a registry"));
}

fn packages() -> BTreeMap<String, Option<Vec<String>>> {
    serde_json::from_str(include_str!("../testdata/tool-commands.json")).unwrap()
}

#[test]
fn a_program_that_a_package_of_the_store_has_is_never_reported_as_missing() {
    // names that no script calls: a second name of the package, its version, its inner programs
    let inner = ["[", "coreutils", "edge", "edge-npm-internal", "edgejs", "clang-16"];
    for (tool, commands) in packages() {
        for command in commands.unwrap_or_default() {
            assert!(command == tool || inner.contains(&command.as_str()) || Catalogue::name_for(&command).is_some(), "{command} of {tool} is not in PROVIDES");
        }
    }
    for (program, tool) in [("strip", "binutils"), ("readelf", "binutils"), ("xmllint", "wasix-libxml2"), ("bc", "wasix-bc"), ("numfmt", "coreutils"), ("cksum", "coreutils"), ("chmod", "wasix-coreutils")] {
        assert_eq!(Catalogue::name_for(program), Some(tool));
    }
}

#[test]
fn a_tool_is_not_said_to_have_a_program_that_its_package_lacks() {
    let packages = packages();
    for (tool, programs) in PROVIDES {
        let Some(Some(commands)) = packages.get(tool) else { continue };
        for program in programs {
            assert!(commands.iter().any(|command| command == program), "{program} is not a command of the package {tool}");
        }
    }
    for absent in ["cc", "gcc", "g++", "bunx", "pip3", "locate"] {
        assert_eq!(Catalogue::name_for(absent), None, "{absent}");
    }
}

#[test]
fn npm_is_the_one_of_node_tools_and_never_the_pnpm_of_the_package_node() {
    let named = |program| Catalogue::name_for(program);
    assert_eq!((named("npm"), named("npx"), named("pnpm"), named("node")), (Some("node-tools"), Some("node-tools"), Some("node"), Some("node")));
    // a script that a job starts with node can call npm too, so neither comes without the other
    assert_eq!((Catalogue::brings("node"), Catalogue::brings("node-tools")), (&["node-tools"][..], &["node"][..]));
}

#[test]
fn the_commands_that_a_row_of_tools_json_names_are_in_the_table() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../azci-tools/tools.json");
    let json: Value = serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
    for row in json["tools"].as_array().unwrap().iter().filter(|row| row["get"] != "no") {
        let name = row["name"].as_str().unwrap();
        for command in row["commands"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            assert!(command == name || Catalogue::name_for(command).is_some(), "{command} of {name} is not in PROVIDES");
        }
    }
}

#[test]
fn the_programs_of_ruby_and_go_come_from_their_tools() {
    let text = r#"{"tools": [{"name": "ruby", "version": "3.4.13", "get": "build"}, {"name": "go", "version": "1.27.5", "get": "build"}]}"#;
    let catalogue = Catalogue::from_manifest(text, "tools.json").unwrap();
    for (program, tool) in [("ruby", "ruby"), ("gem", "ruby"), ("bundle", "ruby"), ("go", "go"), ("gofmt", "go")] {
        assert_eq!(catalogue.tool_of(program).unwrap().name, tool);
        assert_eq!(Catalogue::name_for(program), Some(tool));
    }
}

#[test]
fn a_program_belongs_to_one_tool_only() {
    for (index, (tool, programs)) in PROVIDES.iter().enumerate() {
        for (other, others) in PROVIDES.iter().skip(index + 1) {
            for program in *programs {
                assert!(!others.contains(program), "{program} is in {tool} and {other}");
            }
        }
    }
}

#[test]
fn rows_of_a_store_are_built_and_say_whether_they_are_patched() {
    let patched = Provenance::Patched(vec![Patch { file: "a.patch".to_string(), why: "it hung".to_string(), sha384: String::new() }]);
    let catalogue = Catalogue::from_store(
        &[row("wasmer", patched), row("cargo", Provenance::Original), row("x", Provenance::Unreadable)],
        "the store",
    );
    assert_eq!(catalogue.get("wasmer").unwrap().patches, ["it hung"]);
    assert!(catalogue.get("cargo").unwrap().patches.is_empty());
    assert_eq!(catalogue.get("x").unwrap().patches.len(), 1);
    assert_eq!(catalogue.get("cargo").unwrap().state, State::Built);
}

#[test]
fn a_row_of_a_store_that_adds_a_file_and_has_an_empty_patch_list_is_original() {
    let record = r#"{"base":{"repo":"r","ref":"4.0.0","commit":null},"patches":[],"added":[{"file":"libs/azci-tools/ruby/azci-cwd.rb","sha384":"x","to":"usr/local/lib/azci-cwd.rb","why":"the program starts in PWD"}]}"#;
    let tool = row("ruby", Provenance::parse(Some(record)));
    assert_eq!(tool.provenance, Provenance::Original);
    assert!(tool.warnings().is_empty());
    let catalogue = Catalogue::from_store(&[tool], "the store");
    assert!(catalogue.get("ruby").unwrap().patches.is_empty());
    assert_eq!(catalogue.get("ruby").unwrap().state, State::Built);
}

#[test]
fn the_store_wins_over_the_manifest() {
    let mut catalogue = sample();
    let store = Catalogue::from_store(&[row("gh", Provenance::Original)], "the store");
    catalogue.overlay(store);
    assert_eq!(catalogue.get("gh").unwrap().state, State::Built);
    assert_eq!(catalogue.source, "tools.json and the store");
}

#[test]
fn a_bad_manifest_is_an_error_and_not_a_crash() {
    assert!(Catalogue::from_manifest("not json", "m").unwrap_err().starts_with("m:"));
    assert!(Catalogue::from_manifest("{}", "m").unwrap_err().contains("no list of tools"));
    assert!(Catalogue::from_manifest("{\"tools\": 3}", "m").is_err());
    let big = format!("{{\"tools\": [], \"x\": \"{}\"}}", "a".repeat(LARGEST_MANIFEST));
    assert!(Catalogue::from_manifest(&big, "m").unwrap_err().contains("MiB"));
    // entries that are not tools are skipped
    let odd = Catalogue::from_manifest("{\"tools\": [1, {\"name\": 3}, {\"name\": \"a\"}]}", "m").unwrap();
    assert_eq!(odd.len(), 1);
    assert!(matches!(odd.get("a").unwrap().state, State::NotBuilt(_)));
}

#[test]
fn an_empty_catalogue_is_empty() {
    assert!(Catalogue::default().is_empty());
    assert!(Catalogue::default().tool_of("cargo").is_none());
}
