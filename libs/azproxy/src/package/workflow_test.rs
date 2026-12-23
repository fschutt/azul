use azul_storage::testing::TempDir;

use super::*;
use crate::package::walk::tests::fixture;

const HOST: &str = "docs.example.org";
const HEAD: (&str, &str) = (".git/HEAD", "ref: refs/heads/main\n");
const ASTRO: &str = r#"{"scripts": {"build": "astro build"}, "dependencies": {"astro": "^5.1.0"}}"#;

fn run(dir: &TempDir, below: &str, host: Option<&str>) -> Result<(Written, String), (String, String)> {
    let mut err = Vec::new();
    let wanted = Wanted { verb: "workflow write", host, framework: None, output: None };
    match write(&dir.path().join(below), &wanted, &SdtLimits::default(), &mut OsRng, &mut err) {
        Ok(written) => Ok((written, String::from_utf8(err).unwrap())),
        Err(no) => {
            let failure = no.failure();
            Err((failure.code.to_string(), failure.message))
        }
    }
}

fn text(dir: &TempDir, path: &str) -> String {
    fs::read_to_string(dir.path().join(path)).unwrap()
}

#[test]
fn a_project_that_is_not_built_gets_both_files() {
    let dir = fixture(
        "workflow-astro",
        &[HEAD, ("package.json", ASTRO), ("package-lock.json", "{}"), (".nvmrc", "24\n"), ("astro.config.mjs", "x"), ("public/_redirects", "/old /new 301\n"), ("public/_headers", "/*\n  X-Frame-Options: DENY\n")],
    );
    let (written, said) = run(&dir, "", Some(HOST)).unwrap();
    assert_eq!((written.project.as_str(), written.host.as_str()), ("Astro ^5.1.0", HOST));
    assert!(said.contains("azproxy.json is new: Astro ^5.1.0, the pages are in dist"), "{said}");
    let flow = text(&dir, workflow::PATH);
    assert!(flow.contains("node-version: \"24\"\n      - run: npm ci\n      - run: npm run build\n") && flow.contains("path: \"dist\"") && flow.contains("branches: [\"main\"]"), "{flow}");
    let site = site_of(dir.path(), &SdtLimits::default()).unwrap().meta;
    assert_eq!((site.package.root.as_str(), site.package.exclude.as_slice()), ("dist", ["/_headers".to_string(), "/_redirects".to_string()].as_slice()));
    assert_eq!(site.redirects.len(), 1);
}

#[test]
fn a_project_below_the_top_has_its_folders_from_the_top() {
    let dir = fixture("workflow-below", &[HEAD, ("docs/mkdocs.yml", "site_name: x\n"), ("docs/requirements.txt", "mkdocs==1.6.1\n")]);
    run(&dir, "docs", Some(HOST)).unwrap();
    let flow = text(&dir, workflow::PATH);
    assert!(flow.contains("- run: pip install -r requirements.txt\n        working-directory: \"docs\"\n      - run: mkdocs build\n        working-directory: \"docs\"\n"), "{flow}");
    assert!(flow.contains("path: \"docs/site\""), "{flow}");
    assert_eq!(site_of(&dir.path().join("docs"), &SdtLimits::default()).unwrap().meta.package.root, "site");
}

#[test]
fn the_azproxy_json_that_is_there_stays_and_names_the_folder_and_the_host() {
    let dir = fixture("workflow-has-file", &[HEAD, ("package.json", ASTRO), ("astro.config.mjs", "x")]);
    run(&dir, "", Some(HOST)).unwrap();
    fs::remove_file(dir.path().join(workflow::PATH)).unwrap();
    let before = text(&dir, sitefile::FILE).replace("\"dist\"", "\"made\"");
    fs::write(dir.path().join(sitefile::FILE), &before).unwrap();
    let (code, said) = run(&dir, "", Some("other.example.org")).unwrap_err();
    assert!(said.contains("other.example.org is none of them"), "{code}: {said}");
    let (written, _) = run(&dir, "", None).unwrap();
    assert_eq!(written.host, HOST);
    assert!(text(&dir, workflow::PATH).contains("path: \"made\""));
    assert_eq!(text(&dir, sitefile::FILE), before);
}

#[test]
fn a_version_file_without_a_version_is_named_and_finished_pages_do_not_serve_their_workflow() {
    let dir = fixture("workflow-version", &[HEAD, ("package.json", ASTRO), ("astro.config.mjs", "x"), (".nvmrc", "$(id)\n")]);
    let (_, said) = run(&dir, "", Some(HOST)).unwrap();
    assert!(said.contains("azproxy: what stands in .nvmrc is no version") && !text(&dir, workflow::PATH).contains("node-version"), "{said}");
    let dir = fixture("workflow-plain", &[HEAD, ("index.html", "<p>")]);
    run(&dir, "", Some(HOST)).unwrap();
    assert!(dir.path().join(workflow::PATH).is_file());
    assert_eq!(site_of(dir.path(), &SdtLimits::default()).unwrap().meta.package.exclude, ["/.git", "/.github"]);
}

#[test]
fn a_refusal_writes_nothing() {
    let refused = |files: &[(&str, &str)], host: Option<&str>| {
        let dir = fixture("workflow-refused", files);
        let (code, said) = run(&dir, "", host).unwrap_err();
        assert!(!dir.path().join(sitefile::FILE).exists() && !dir.path().join(workflow::PATH).exists(), "{said}");
        (code, said)
    };
    let package = ("package.json", ASTRO);
    let config = ("astro.config.mjs", "x");
    assert_eq!(refused(&[package, config], Some(HOST)).0, "workflow-no-repository");
    assert_eq!(refused(&[(".git/HEAD", "0123456789\n"), package, config], Some(HOST)).0, "workflow-no-repository");
    assert!(refused(&[HEAD, package, config], None).1.contains("--site HOST"));
    assert_eq!(refused(&[HEAD, package, config, ("bun.lock", "{}")], Some(HOST)).0, "workflow-no-tool");
    assert_eq!(refused(&[HEAD, ("hugo.toml", "baseURL = 'x'\n")], Some(HOST)).0, "workflow-no-tool");
    assert_eq!(refused(&[HEAD, ("index.php", "<?php echo 1;")], Some(HOST)).0, "workflow-not-static");
    let dir = fixture("workflow-there", &[HEAD, package, config, (workflow::PATH, "mine")]);
    assert_eq!(run(&dir, "", Some(HOST)).unwrap_err().0, "workflow-there");
    assert!(!dir.path().join(sitefile::FILE).exists());
    assert_eq!(text(&dir, workflow::PATH), "mine");
}
