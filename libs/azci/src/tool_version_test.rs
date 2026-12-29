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
    assert_eq!(refusal(Program::Node, &node("20"), &[ours("22.24.0")]).unwrap(), "node-version 20 is asked, and azci has Node 22.24.0");
    assert_eq!(refusal(Program::Node, &node("20"), &[ours("24.24.0"), ours("22.24.0")]).unwrap(), "node-version 20 is asked, and azci has Node 24.24.0 and Node 22.24.0");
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
    assert!(matches!(Ours::of_tool(Program::Node, package), Ours::Known(version) if version != *package), "node {package}: which Node is it? Write it into OF_PACKAGE");
    assert_eq!(Ours::of_tool(Program::Node, "0.2.5"), ours("24.13.2"));
    assert_eq!(Ours::of_tool(Program::Node, "0.2.5-r2"), ours("24.13.2"), "the second build of one version");
    assert_eq!(Ours::of_tool(Program::Python, "3.13.20"), ours("3.13.15"), "what python --version answers");
    assert_eq!(Ours::of_tool(Program::Node, "24.14.0"), ours("24.14.0"));
    let newer = Ours::of_tool(Program::Node, "0.3.0");
    assert_eq!(newer, Ours::NotKnown { package: "0.3.0".to_string() });
    // what cannot be compared refuses nothing, and the run says it
    let found = fit(Program::Node, &Asked::Stated(vec!["22".to_string()]), &newer);
    assert_eq!((found.clone(), refusal(Program::Node, &found, std::slice::from_ref(&newer))), (Fit::OursNotKnown { asked: "22".to_string() }, None));
    assert!(line(Program::Node, &found, &newer).is_some());
    // we build these two ourselves, and their rows name the version
    for program in [Program::Ruby, Program::Go] {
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

#[cfg(unix)]
#[test]
fn a_version_file_shows_no_file_of_this_machine() {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-tool-link-{}", std::process::id())));
    fs::create_dir_all(dir.join("project")).unwrap();
    fs::write(dir.join("token"), "ghp_abcdefghijklmnop\n").unwrap();
    for link in [".nvmrc", ".python-version", ".ruby-version"] {
        std::os::unix::fs::symlink("../token", dir.join("project").join(link)).unwrap();
    }
    std::os::unix::fs::symlink("..", dir.join("project/up")).unwrap();
    fs::write(dir.join("project/long"), "x".repeat(MOST_VERSION + 1)).unwrap();
    fs::write(dir.join("project/words"), "KEY=\"a b\"\n").unwrap();
    let root = dir.join("project");
    let of = |program: Program, words: &[(&str, &str)]| asked(program, &with(words), Some(&root));
    let mut found = vec![of(Program::Python, &[]), of(Program::Ruby, &[])];
    found.extend([".nvmrc", "up/token", "long", "words"].map(|file| of(Program::Node, &[("node-version-file", file)])));
    for asked in found {
        assert!(matches!(&asked, Asked::FileNotRead { why, .. } if !why.contains("ghp_")), "{asked:?}");
        let have = ours("22.24.0");
        assert_eq!(refusal(Program::Node, &fit(Program::Node, &asked, &have), &[have]), None);
    }
}

#[test]
fn the_names_and_the_early_versions_are_read() {
    assert_eq!(node("lts/jod"), Fit::Same);
    assert_eq!(node("lts/krypton"), Fit::Other { asked: "lts/krypton".to_string() });
    assert_eq!(fit(Program::Go, &Asked::Stated(vec!["1.27rc1".to_string()]), &ours("1.27.5")), Fit::Same);
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-tool-names-{}", std::process::id())));
    fs::create_dir_all(&*dir).unwrap();
    let read = |program: Program, name: &str, text: &str| {
        fs::write(dir.join(name), text).unwrap();
        asked(program, &with(&[(&format!("{}-file", program.input()), name)]), Some(&dir))
    };
    let stated = |text: &str| Asked::Stated(vec![text.to_string()]);
    assert_eq!(read(Program::Go, "go.mod", "module x\ngo 1.23\ntoolchain default\n"), stated("1.23"));
    assert_eq!(read(Program::Go, "go.mod", "module x\ngo 1.23\ntoolchain go1.24.1\n"), stated("1.24.1"));
    assert_eq!(read(Program::Go, ".tool-versions", "golang 1.23.4\n"), stated("1.23.4"));
    assert_eq!(asked(Program::Ruby, &with(&[("ruby-version", "Gemfile")]), Some(&dir)), Asked::FileNotRead { file: "Gemfile".to_string(), why: "it is not in the checkout".to_string() });
    for (text, version) in [("ruby \"~> 3.4\"\n", "~> 3.4"), ("ruby '>= 3.2', '< 4', engine: 'ruby'\n", ">= 3.2 < 4")] {
        fs::write(dir.join("Gemfile"), text).unwrap();
        let asked = asked(Program::Ruby, &with(&[("ruby-version", "Gemfile")]), Some(&dir));
        assert_eq!((asked.clone(), fit(Program::Ruby, &asked, &ours("3.4.13"))), (stated(version), Fit::Same));
    }
    // `default` is the file that the action looks for
    fs::write(dir.join(".ruby-version"), "3.3.1\n").unwrap();
    assert_eq!(asked(Program::Ruby, &with(&[("ruby-version", "default")]), Some(&dir)), stated("3.3.1"));
}

#[test]
fn a_step_of_a_local_action_is_compared_and_one_that_does_not_run_is_not() {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-tool-local-{}", std::process::id())));
    fs::create_dir_all(dir.join(".github/actions/setup")).unwrap();
    fs::write(dir.join(".github/actions/setup/action.yml"), "name: setup\ninputs:\n  node:\n    default: '20'\nruns:\n  using: composite\n  steps:\n    - uses: actions/setup-node@v4\n      with:\n        node-version: ${{ inputs.node }}\n").unwrap();
    let flow = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: ./.github/actions/setup\n      - uses: actions/setup-python@v5\n        if: false\n        with:\n          python-version: '2.7'\n";
    let flow = workflow::read(flow, "w.yml", &Options { root: Some(dir.to_path_buf()), ..Options::default() }).unwrap();
    let plan = crate::job_run::plan(&flow, &flow.jobs[0], crate::export::Unknown::Skip, &dir).unwrap();
    let found = of_plan(&plan, &|program| vec![ours(if program == Program::Node { "22.24.0" } else { "3.13.20" })]);
    assert_eq!(found, [(Program::Node, Fit::Other { asked: "20".to_string() }, ours("22.24.0"))]);
}

#[test]
fn of_several_versions_the_one_that_fits_best_is_taken() {
    let have = [ours("24.24.0"), ours("22.24.0")];
    let taken = |asked: Asked| best(Program::Node, &asked, &have).map(|(fit, ours)| (fit, ours.text(Program::Node))).unwrap();
    let stated = |text: &str| Asked::Stated(vec![text.to_string()]);
    for (asked, fit, version) in [
        (stated("22"), Fit::Same, "Node 22.24.0"),
        (stated("24"), Fit::Same, "Node 24.24.0"),
        (stated("lts/jod"), Fit::Same, "Node 22.24.0"),
        (stated("22.9.1"), Fit::Instead { asked: "22.9.1".to_string() }, "Node 22.24.0"),
        // both fit, and the first is the newest
        (stated(">=20"), Fit::Same, "Node 24.24.0"),
        (Asked::NotStated, Fit::NotStated, "Node 24.24.0"),
        (stated("20"), Fit::Other { asked: "20".to_string() }, "Node 24.24.0"),
    ] {
        assert_eq!(taken(asked), (fit, version.to_string()));
    }
    assert_eq!(best(Program::Go, &Asked::NotStated, &[]), None);
}

#[test]
fn the_start_of_the_run_says_each_version_once() {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-tool-told-{}", std::process::id())));
    fs::create_dir_all(&*dir).unwrap();
    let flow = "jobs:\n  a: &job\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: actions/setup-node@v4\n        with:\n          node-version: 22.9.1\n      - uses: actions/setup-python@v5\n  b: *job\n";
    let flow = workflow::read(flow, "w.yml", &Options::default()).unwrap();
    let have = |program: Program| match program {
        Program::Node => vec![ours("22.24.0")],
        Program::Python => vec![ours("3.13.20")],
        Program::Ruby | Program::Go => Vec::new(),
    };
    let mut told = Told::default();
    let plan = |at: usize| crate::job_run::plan(&flow, &flow.jobs[at], crate::export::Unknown::Skip, &dir).unwrap();
    told.add("a", &of_plan(&plan(0), &have));
    assert_eq!(told.lines().collect::<Vec<_>>(), ["Node 22.24.0 instead of 22.9.1 (job a)", "Python 3.13.20: the project states no version (job a)"]);
    told.add("b", &of_plan(&plan(1), &have));
    assert_eq!(told.lines().next().unwrap(), "Node 22.24.0 instead of 22.9.1 (2 jobs)");
}
