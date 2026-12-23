use std::fs;

use super::*;
use crate::{
    catalogue::Catalogue,
    scratch::Scratch,
    workflow::{self, Options},
};

fn with(rows: &[(&str, &str)]) -> BTreeMap<String, String> {
    rows.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
}

fn ours(version: &str) -> Ours {
    Ours::Known(version.to_string())
}

fn node(asked: &str) -> Fit {
    fit(Program::Node, &Asked::Stated(vec![asked.to_string()]), &ours("22.24.0"))
}

#[test]
fn the_same_version_and_a_range_with_it_need_no_word() {
    for asked in ["22", "v22", "22.24", "22.24.0", "22.x", "22.*", "^22.1.0", ">=20", ">= 20 <25", "20 || 22 || 24", "18 - 22", "*", "lts/*", "latest", "~22.24.0", ">=20,<23"] {
        assert_eq!(node(asked), Fit::Same, "{asked}");
    }
}

#[test]
fn another_version_of_the_same_major_is_built_with_the_one_of_azci() {
    for asked in ["22.9.1", "v22.9.1", "22.9.x", "~22.9", ">=22.30", "^22.30.1", "20 || 22.9.1", "<22.10"] {
        assert_eq!(node(asked), Fit::Instead { asked: asked.to_string() }, "{asked}");
    }
    assert_eq!(fit(Program::Python, &Asked::Stated(vec!["3.12".to_string()]), &ours("3.13.20")), Fit::Instead { asked: "3.12".to_string() });
    let python = |asked: &str| fit(Program::Python, &Asked::Stated(vec![asked.to_string()]), &ours("3.13.20"));
    assert_eq!((python("~=3.12"), python(">=3.10,<4")), (Fit::Same, Fit::Same));
    assert_eq!(fit(Program::Go, &Asked::Stated(vec!["1.22".to_string()]), &ours("1.27.5")), Fit::Instead { asked: "1.22".to_string() });
}

#[test]
fn another_major_version_another_program_and_what_is_no_version_are_refused() {
    for asked in ["20", "24.1.0", "^20.1", ">=24", "<22", "18 || 20", "lts/iron", "nightly", "22 ||", "22.9.1 or later", ">="] {
        assert_eq!(node(asked), Fit::Other { asked: asked.to_string() }, "{asked}");
    }
    let ruby = |asked: &str| fit(Program::Ruby, &Asked::Stated(vec![asked.to_string()]), &ours("3.4.13"));
    assert_eq!((ruby("ruby-3.4.13"), ruby("3.4")), (Fit::Same, Fit::Same));
    for asked in ["jruby", "truffleruby", "head", "4.0", "jruby-9.4"] {
        assert_eq!(ruby(asked), Fit::Other { asked: asked.to_string() }, "{asked}");
    }
    assert_eq!(refusal(Program::Node, &node("20"), &ours("22.24.0")).unwrap(), "node-version 20 is asked, and azci has Node 22.24.0");
    // of several versions the worst one decides
    let several = |list: &[&str]| fit(Program::Python, &Asked::Stated(list.iter().map(ToString::to_string).collect()), &ours("3.13.20"));
    assert_eq!(several(&["3.13", "3.12"]), Fit::Instead { asked: "3.12".to_string() });
    assert_eq!(several(&["3.12", "2.7"]), Fit::Other { asked: "2.7".to_string() });
}

#[test]
fn the_number_of_a_package_is_not_taken_for_the_version_of_node() {
    // the store has wasmer/edgejs under the name node: the row of the tool list and the table here go together
    let list = Catalogue::from_manifest(crate::runtime::MANIFEST, "tools.json").unwrap();
    let package = &list.get("node").unwrap().version;
    assert!(matches!(Ours::of_tool(Program::Node, package), Ours::Known(version) if version != *package), "node {package}: which Node is it? Write it into NODE_OF_PACKAGE");
    assert_eq!(Ours::of_tool(Program::Node, "0.2.5"), ours("24.13.2"));
    assert_eq!(Ours::of_tool(Program::Node, "24.14.0"), ours("24.14.0"));
    let newer = Ours::of_tool(Program::Node, "0.3.0");
    assert_eq!(newer, Ours::NotKnown { package: "0.3.0".to_string() });
    // what cannot be compared refuses nothing, and the run says it
    let found = fit(Program::Node, &Asked::Stated(vec!["22".to_string()]), &newer);
    assert_eq!((found.clone(), refusal(Program::Node, &found, &newer)), (Fit::OursNotKnown { asked: "22".to_string() }, None));
    assert!(line(Program::Node, &found, &newer).is_some());
    for program in [Program::Python, Program::Ruby, Program::Go] {
        let version = &list.get(program.tool()).unwrap().version;
        assert_eq!(Ours::of_tool(program, version), ours(version));
    }
}

#[test]
fn a_file_of_the_project_says_the_version() {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-tool-version-{}", std::process::id())));
    fs::create_dir_all(dir.join("web")).unwrap();
    for (name, text) in [("web/.nvmrc", "# ours\nv22.9.1\n"), ("package.json", r#"{"engines": {"node": ">=20"}}"#), ("go.mod", "module x\n\ngo 1.22.3\n"), (".tool-versions", "nodejs 20.1.0\npython 3.12.1\n"), (".ruby-version", "3.4.1\n"), ("pyproject.toml", "x")] {
        fs::write(dir.join(name), text).unwrap();
    }
    let of = |program: Program, file: &str| asked(program, &with(&[(&format!("{}-file", program.input()), file)]), Some(&dir));
    let stated = |text: &str| Asked::Stated(vec![text.to_string()]);
    assert_eq!(of(Program::Node, "web/.nvmrc"), stated("v22.9.1"));
    assert_eq!(of(Program::Node, "package.json"), stated(">=20"));
    assert_eq!(of(Program::Node, ".tool-versions"), stated("20.1.0"));
    assert_eq!(of(Program::Python, ".tool-versions"), stated("3.12.1"));
    assert_eq!(of(Program::Go, "go.mod"), stated("1.22.3"));
    assert_eq!(asked(Program::Ruby, &with(&[("ruby-version", ".ruby-version")]), Some(&dir)), stated("3.4.1"));
    for file in ["pyproject.toml", "missing", "../x"] {
        assert!(matches!(of(Program::Python, file), Asked::FileNotRead { .. }), "{file}");
    }
    assert!(matches!(asked(Program::Node, &with(&[("node-version-file", ".nvmrc")]), None), Asked::FileNotRead { .. }));
    assert_eq!(asked(Program::Node, &with(&[("node-version", "${{ matrix.node }}")]), None), Asked::InTheRun("${{ matrix.node }}".to_string()));
    assert_eq!(asked(Program::Python, &with(&[("python-version", "3.12\n3.13\n")]), None), Asked::Stated(vec!["3.12".to_string(), "3.13".to_string()]));
    assert_eq!(asked(Program::Node, &with(&[("cache", "npm")]), Some(&dir)), Asked::NotStated);
    // the actions of Python and Ruby look for a file themselves
    assert_eq!(asked(Program::Ruby, &with(&[]), Some(&dir)), stated("3.4.1"));
    assert_eq!(asked(Program::Python, &with(&[]), Some(&dir)), Asked::NotStated);
}

#[test]
fn the_start_of_the_run_says_each_version_once() {
    let flow = "jobs:\n  a: &job\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: actions/setup-node@v4\n        with:\n          node-version: 22.9.1\n      - uses: actions/setup-python@v5\n  b: *job\n";
    let flow = workflow::read(flow, "w.yml", &Options::default()).unwrap();
    let have = |program: Program| match program {
        Program::Node => Some(ours("22.24.0")),
        Program::Python => Some(ours("3.13.20")),
        Program::Ruby | Program::Go => None,
    };
    let mut told = Told::default();
    told.add("a", &of_job(&flow.jobs[0], None, &have));
    assert_eq!(told.lines().collect::<Vec<_>>(), ["Node 22.24.0 instead of 22.9.1 (job a)", "Python 3.13.20: the project states no version (job a)"]);
    told.add("b", &of_job(&flow.jobs[1], None, &have));
    assert_eq!(told.lines().next().unwrap(), "Node 22.24.0 instead of 22.9.1 (2 jobs)");
}
