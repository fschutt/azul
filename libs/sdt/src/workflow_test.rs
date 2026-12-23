use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;

fn astro() -> Build {
    Build {
        framework: Framework::Astro,
        script: BuildScript::There,
        folder: String::new(),
        installs: Installs::NpmLocked,
        install_in: String::new(),
        version: ToolVersion::NotStated,
        output: "dist".to_string(),
        branch: "main".to_string(),
    }
}

#[test]
fn a_project_at_the_top_gets_the_whole_file() {
    assert_eq!(
        text(&astro()).unwrap(),
        // azci reads the same file in its tests
        include_str!("../testdata/pages.yml")
    );
}

#[test]
fn a_project_below_installs_where_its_lock_file_lies_and_names_the_version_it_states() {
    let build = Build { framework: Framework::Docusaurus, folder: "apps/docs".to_string(), installs: Installs::Pnpm, version: ToolVersion::Stated("22.9.1".to_string()), output: "apps/docs/build".to_string(), ..astro() };
    let made = text(&build).unwrap();
    assert!(made.contains("      - uses: actions/setup-node@v4\n        with:\n          node-version: \"22.9.1\"\n      - run: pnpm install --frozen-lockfile\n      - run: npm run build\n        working-directory: \"apps/docs\"\n"), "{made}");
    assert!(made.contains("          path: \"apps/docs/build\"\n") && !made.contains("env:"), "{made}");
}

#[test]
fn python_and_ruby_have_their_own_tools_and_finished_pages_have_none() {
    let mkdocs = Build { framework: Framework::MkDocs, script: BuildScript::Missing, installs: Installs::PipList("requirements.txt".to_string()), output: "site".to_string(), ..astro() };
    let made = text(&mkdocs).unwrap();
    assert!(made.contains("actions/setup-python@v5\n      - run: pip install -r requirements.txt\n      - run: mkdocs build\n"), "{made}");
    let made = text(&Build { installs: Installs::PipPackage("mkdocs"), ..mkdocs }).unwrap();
    assert!(made.contains("      - run: pip install mkdocs\n"), "{made}");
    let made = text(&Build { framework: Framework::Jekyll, script: BuildScript::Missing, installs: Installs::Bundler, output: "_site".to_string(), ..astro() }).unwrap();
    assert!(made.contains("ruby/setup-ruby@v1\n      - run: bundle install\n      - run: bundle exec jekyll build\n"), "{made}");
    let made = text(&Build { framework: Framework::StaticHtml, script: BuildScript::Missing, installs: Installs::Nothing, output: String::new(), ..astro() }).unwrap();
    assert!(made.contains("path: \".\"") && !made.contains("run: ") && !made.contains("setup-"), "{made}");
}

#[test]
fn sphinx_writes_into_the_folder_that_is_handed_over() {
    let sphinx = |output: &str| Build { framework: Framework::Sphinx, script: BuildScript::Missing, folder: "docs/source".to_string(), installs: Installs::PipPackage("sphinx"), output: output.to_string(), ..astro() };
    assert!(text(&sphinx("docs/build/html")).unwrap().contains("- run: sphinx-build -b html . ../build/html\n        working-directory: \"docs/source\"\n"));
    assert!(text(&sphinx("docs/source/_build/html")).unwrap().contains("- run: sphinx-build -b html . _build/html\n"));
    assert!(matches!(text(&sphinx("elsewhere")), Err(Cannot::Name(name)) if name == "elsewhere"));
}

#[test]
fn what_has_no_program_no_command_or_a_name_that_yaml_reads_gets_no_file() {
    for (framework, program) in [(Framework::Hugo, "hugo"), (Framework::Zola, "zola"), (Framework::Blazor, "dotnet")] {
        assert!(matches!(text(&Build { framework, ..astro() }), Err(Cannot::NoTool { program: named, .. }) if named == program));
    }
    for row in &crate::framework::ROWS {
        let needs_none = matches!(row.build, crate::framework::Build::Nothing);
        assert_eq!(runs(row.framework) == Runs::Nothing, needs_none, "{}", row.name);
    }
    assert!(matches!(text(&Build { framework: Framework::Hono, script: BuildScript::Missing, ..astro() }), Err(Cannot::NoCommand(Framework::Hono))));
    for name in ["a\"b", "a\\b", "${{ secrets.KEY }}", "a\nb", "release/*", ""] {
        assert!(matches!(text(&Build { branch: name.to_string(), ..astro() }), Err(Cannot::Name(_))), "{name:?}");
    }
    for folder in ["a\"\n      - run: x", "a$b"] {
        assert!(matches!(text(&Build { folder: folder.to_string(), ..astro() }), Err(Cannot::Name(_))), "{folder:?}");
        assert!(matches!(text(&Build { output: folder.to_string(), ..astro() }), Err(Cannot::Name(_))), "{folder:?}");
    }
    for output in ["a*b", "a:b", "~/x"] {
        assert!(matches!(text(&Build { output: output.to_string(), ..astro() }), Err(Cannot::Name(_))), "{output:?}");
    }
    assert!(matches!(text(&Build { version: ToolVersion::Stated("22\"\n".to_string()), ..astro() }), Err(Cannot::Name(_))));
    assert_eq!(text(&Build { version: ToolVersion::NotRead { file: ".nvmrc".to_string() }, ..astro() }).unwrap(), text(&astro()).unwrap());
}

#[test]
fn the_repository_is_found_from_a_folder_in_it_and_from_a_second_checkout() {
    let dir = TempDir::new("sdt-workflow");
    let top = dir.path().canonicalize().unwrap();
    let docs = top.join("one/apps/docs");
    fs::create_dir_all(&docs).unwrap();
    assert!(matches!(repository(&top.join("nowhere")), Err(Cannot::Disk { .. })));
    fs::create_dir_all(top.join("one/.git/worktrees/two")).unwrap();
    fs::write(top.join("one/.git/HEAD"), "ref: refs/heads/feature/pages\n").unwrap();
    assert_eq!(repository(&docs).unwrap(), Repository { top: top.join("one"), below: "apps/docs".to_string(), branch: "feature/pages".to_string() });
    assert_eq!(repository(&top.join("one")).unwrap().below, "");
    fs::create_dir_all(top.join("two")).unwrap();
    fs::write(top.join("two/.git"), format!("gitdir: {}\n", top.join("one/.git/worktrees/two").display())).unwrap();
    fs::write(top.join("one/.git/worktrees/two/HEAD"), "ref: refs/heads/second\n").unwrap();
    assert_eq!(repository(&top.join("two")).unwrap().branch, "second");
    fs::write(top.join("one/.git/HEAD"), "ref: refs/heads/.invalid\n").unwrap();
    assert!(matches!(repository(&docs), Err(Cannot::BranchNotRead)));
    fs::write(top.join("one/.git/HEAD"), "1f2e3d4c5b6a79881f2e3d4c5b6a79881f2e3d4c\n").unwrap();
    assert!(matches!(repository(&docs), Err(Cannot::NoBranch)));
}

#[test]
fn the_file_is_written_once_and_never_over_one_that_is_there() {
    let dir = TempDir::new("sdt-workflow");
    let path = write(dir.path(), &astro(), &mut OsRng).unwrap();
    assert_eq!(path, dir.path().join(PATH));
    assert_eq!(fs::read_to_string(&path).unwrap(), text(&astro()).unwrap());
    fs::write(&path, "mine").unwrap();
    assert!(matches!(write(dir.path(), &astro(), &mut OsRng), Err(Cannot::IsThere(at)) if at == path));
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1, "no half file is left");
}

#[cfg(unix)]
#[test]
fn a_link_on_the_way_is_not_followed() {
    let dir = TempDir::new("sdt-workflow");
    let (top, other) = (dir.path().join("top"), dir.path().join("other"));
    for folder in [&top, &other] {
        fs::create_dir_all(folder).unwrap();
    }
    std::os::unix::fs::symlink(&other, top.join(".github")).unwrap();
    assert!(matches!(write(&top, &astro(), &mut OsRng), Err(Cannot::Disk { path, .. }) if path == top.join(".github")));
    assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
}
