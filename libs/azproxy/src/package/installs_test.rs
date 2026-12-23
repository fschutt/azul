use super::*;
use crate::package::walk::tests::fixture;

fn needs(files: &[(&str, &str)], dir: &str, framework: Framework) -> Result<Needs, Cannot> {
    let top = fixture("installs", files);
    read(top.path(), dir, framework)
}

fn installs(files: &[(&str, &str)], dir: &str, framework: Framework) -> (Installs, String) {
    let needs = needs(files, dir, framework).unwrap();
    (needs.installs, needs.install_in)
}

fn stated(files: &[(&str, &str)], dir: &str, framework: Framework) -> Option<String> {
    match needs(files, dir, framework).unwrap().version {
        ToolVersion::Stated(version) => Some(version),
        ToolVersion::NotStated => None,
        ToolVersion::NotRead { file } => Some(format!("not read: {file}")),
    }
}

#[test]
fn the_lock_file_says_which_program_installs() {
    let with = |lock: &str, text: &str| needs(&[("package.json", "{}"), (lock, text)], "", Framework::Astro).map(|needs| needs.installs);
    assert_eq!(with("package-lock.json", "{}").unwrap(), Installs::NpmLocked);
    assert_eq!(with("pnpm-lock.yaml", "x").unwrap(), Installs::Pnpm);
    assert_eq!(with("yarn.lock", "# yarn lockfile v1\n").unwrap(), Installs::Yarn);
    assert_eq!(with("README.md", "x").unwrap(), Installs::Npm);
    assert!(matches!(with("yarn.lock", "# x\n\n__metadata:\n  version: 8\n"), Err(Cannot::NoInstaller("yarn 2 or later"))));
    assert!(matches!(with("bun.lock", "{}"), Err(Cannot::NoInstaller("bun"))));
    assert!(matches!(needs(&[("eleventy.config.js", "x")], "", Framework::Eleventy), Err(Cannot::NoList { file: "package.json", .. })));
}

#[test]
fn the_mark_of_a_new_yarn_is_found_in_a_large_lock_file() {
    let large = format!("# x\n\n__metadata:\n  version: 8\n{}", "# line\n".repeat(700_000));
    assert!(large.len() as u64 > MAX_BYTES);
    assert!(matches!(needs(&[("package.json", "{}"), ("yarn.lock", &large)], "", Framework::Astro), Err(Cannot::NoInstaller("yarn 2 or later"))));
}

#[cfg(unix)]
#[test]
fn a_link_is_no_file_of_the_project() {
    let dir = fixture("installs-link", &[("token", "ghp_abcdefghijklmnop\n"), ("project/package.json", "{}")]);
    let top = dir.path().join("project");
    std::os::unix::fs::symlink("../token", top.join(".nvmrc")).unwrap();
    std::os::unix::fs::symlink("..", top.join("up")).unwrap();
    assert_eq!(read(&top, "", Framework::Astro).unwrap().version, ToolVersion::NotStated);
    assert!(Files { top: &top }.text("up", "token").is_none() && Files { top: &top }.has("", "package.json"));
}

#[test]
fn two_lock_files_need_the_word_of_the_project() {
    let locks = [("package-lock.json", "{}"), ("yarn.lock", "# x\n")];
    let of = |package: &'static str| needs(&[("package.json", package), locks[0], locks[1]], "", Framework::Astro).map(|needs| needs.installs);
    assert!(matches!(of("{}"), Err(Cannot::SeveralLocks(names)) if names == ["package-lock.json", "yarn.lock"]));
    assert_eq!(of(r#"{"packageManager": "yarn@1.22.22"}"#).unwrap(), Installs::Yarn);
    assert!(matches!(of(r#"{"packageManager": "pnpm@10.0.0"}"#), Err(Cannot::SeveralLocks(_))));
}

#[test]
fn a_lock_file_further_up_counts_only_for_a_workspace() {
    let alone = [("package.json", "{}"), ("package-lock.json", "{}"), ("website/package.json", "{}")];
    assert_eq!(installs(&alone, "website", Framework::Docusaurus), (Installs::Npm, "website".to_string()));
    let npm = [("package.json", r#"{"workspaces": ["website"]}"#), ("package-lock.json", "{}"), ("website/package.json", "{}")];
    assert_eq!(installs(&npm, "website", Framework::Docusaurus), (Installs::NpmLocked, String::new()));
    let pnpm = [("package.json", "{}"), ("pnpm-lock.yaml", "x"), ("pnpm-workspace.yaml", "x"), ("apps/docs/package.json", "{}")];
    assert_eq!(installs(&pnpm, "apps/docs", Framework::VitePress), (Installs::Pnpm, String::new()));
}

#[test]
fn python_takes_the_nearest_list_and_ruby_its_gemfile() {
    let list = [("requirements.txt", "x"), ("docs/conf.py", "x")];
    assert_eq!(installs(&list, "docs", Framework::Sphinx), (Installs::PipList("requirements.txt".to_string()), String::new()));
    assert_eq!(installs(&[("mkdocs.yml", "x"), ("docs/requirements.txt", "x")], "", Framework::MkDocs).0, Installs::PipList("docs/requirements.txt".to_string()));
    assert_eq!(installs(&[("mkdocs.yml", "x")], "", Framework::MkDocs).0, Installs::PipPackage("mkdocs"));
    assert!(matches!(needs(&[("mkdocs.yml", "x"), ("uv.lock", "x")], "", Framework::MkDocs), Err(Cannot::NoInstaller("uv"))));
    assert_eq!(installs(&[("Gemfile", "x"), ("site/_config.yml", "x")], "site", Framework::Jekyll), (Installs::Bundler, String::new()));
    assert!(matches!(needs(&[("_config.yml", "x")], "", Framework::Jekyll), Err(Cannot::NoList { file: "Gemfile", .. })));
    assert!(matches!(needs(&[("hugo.toml", "x")], "", Framework::Hugo), Err(Cannot::NoTool { program: "hugo", .. })));
    assert_eq!(installs(&[("index.html", "x")], "", Framework::StaticHtml).0, Installs::Nothing);
}

#[test]
fn the_nearest_file_says_the_version_and_no_file_says_none() {
    let package = ("package.json", r#"{"engines": {"node": ">=20 <25"}}"#);
    assert_eq!(stated(&[package], "", Framework::Astro).as_deref(), Some(">=20 <25"));
    assert_eq!(stated(&[package, (".nvmrc", "# ours\nv22.9.1\n")], "", Framework::Astro).as_deref(), Some("v22.9.1"));
    assert_eq!(stated(&[("package.json", "{}"), (".tool-versions", "ruby 3.4.1\nnodejs 22.9.1\n")], "", Framework::Astro).as_deref(), Some("22.9.1"));
    assert_eq!(stated(&[(".nvmrc", "22"), ("web/.node-version", "24"), ("web/package.json", "{}")], "web", Framework::Astro).as_deref(), Some("24"));
    assert_eq!(stated(&[("package.json", "{}"), (".nvmrc", "$(id)\n")], "", Framework::Astro).as_deref(), Some("not read: .nvmrc"));
    assert_eq!(stated(&[("web/package.json", "{}"), ("web/.nvmrc", "\n")], "web", Framework::Astro).as_deref(), Some("not read: web/.nvmrc"));
    assert_eq!(stated(&[("package.json", "{}")], "", Framework::Astro), None);
    assert_eq!(stated(&[("mkdocs.yml", "x"), (".python-version", "3.12\n3.11\n")], "", Framework::MkDocs).as_deref(), Some("3.12"));
    assert_eq!(stated(&[("Gemfile", "source 'x'\nruby '3.4.1'\n")], "", Framework::Jekyll).as_deref(), Some("3.4.1"));
}
