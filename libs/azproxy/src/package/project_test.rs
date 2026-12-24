use azlin_sdt::sitemeta::{Kind as SiteKind, SiteMeta};
use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::package::{recognise::Why, walk::tests::fixture};

const HOST: &str = "docs.example.org";
const PACKAGE: &str = r#"{"scripts": {"build": "astro build"}, "dependencies": {"astro": "^5.1.0"}}"#;

fn wanted(framework: Option<Framework>, output: Option<&str>) -> Wanted<'static> {
    Wanted { verb: "deploy", host: Some(HOST), framework, output: output.map(str::to_string) }
}

/// Runs [`ready`] and gives what it said, or the code and the words of its refusal.
fn run(dir: &TempDir, wanted: &Wanted<'_>) -> Result<String, (String, String)> {
    let mut err = Vec::new();
    match ready(dir.path(), wanted, &SdtLimits::default(), &mut OsRng, &mut err) {
        Ok(()) => Ok(String::from_utf8(err).unwrap()),
        Err(failure) => Err((failure.code.to_string(), failure.message)),
    }
}

fn meta(dir: &TempDir) -> SiteMeta {
    site_of(dir.path(), &SdtLimits::default()).unwrap().meta
}

fn refusal(files: &[(&str, &str)], wanted: &Wanted<'_>) -> (String, String) {
    let dir = fixture("project-refused", files);
    let no = run(&dir, wanted).unwrap_err();
    assert!(!dir.path().join("azproxy.json").exists(), "a refusal writes nothing: {no:?}");
    no
}

#[test]
fn a_built_project_gets_the_file_of_its_framework_with_its_host_folder_and_rules() {
    let dir = fixture(
        "project-astro",
        &[
            ("package.json", PACKAGE),
            ("astro.config.mjs", "x"),
            ("dist/index.html", "<p>"),
            ("dist/404.html", "<p>"),
            ("dist/_redirects", "/old /new 301\n/shop /pay 302 Country=de\n"),
            ("dist/_headers", "/*\n  X-Frame-Options: DENY\n  Cache-Control: public, max-age=31536000, immutable\n/_astro/*\n  Cache-Control: public, max-age=31536000, immutable\n"),
            ("functions/api.ts", "x"),
        ],
    );
    let said = run(&dir, &wanted(None, None)).unwrap();
    let lines: Vec<&str> = said.lines().collect();
    assert!(lines[0].ends_with("azproxy.json is new: Astro ^5.1.0, the pages are in dist"), "{said}");
    assert_eq!(lines[1], "azproxy: _redirects line 2 (/shop) is not used: a rule does not look at the country, the language, the cookies or the role of a visitor");
    assert!(lines[2].starts_with("azproxy: _headers line 3 (Cache-Control) is not used: it would keep the page "), "{said}");
    assert_eq!(lines[3], "azproxy: functions is code that runs at another host. It is not in the package and does not run here");
    assert_eq!(lines.len(), 4, "{said}");
    let site = meta(&dir);
    assert_eq!((site.site.hosts.as_slice(), site.site.kind, site.package.root.as_str()), ([HOST.to_string()].as_slice(), SiteKind::Static, "dist"));
    assert_eq!(site.package.exclude, ["/_headers", "/_redirects"]);
    assert_eq!(site.redirects.iter().map(|rule| (rule.from.as_str(), rule.to.as_str(), rule.status)).collect::<Vec<_>>(), [("/old", "/new", 301)]);
    assert_eq!(site.headers.len(), 2);
    // The file that is there is the one that counts from now on.
    let again = run(&dir, &wanted(None, Some("dist"))).unwrap();
    assert_eq!(again, "azproxy: dist/_redirects is not read: the rules of the site are in azproxy.json\nazproxy: dist/_headers is not read: the rules of the site are in azproxy.json\n");
    let (code, words) = run(&dir, &wanted(None, Some("build"))).unwrap_err();
    assert!(code == "project-output" && words.contains("dist in azproxy.json, and --output says build"), "{words}");
}

#[test]
fn a_repository_of_plain_pages_is_served_without_what_belongs_to_its_making() {
    let files = [("index.html", "<p>"), ("about.html", "<p>"), ("README.md", "x"), (".gitignore", "x"), (".git/HEAD", "x"), (".well-known/security.txt", "x"), ("node_modules/a/index.js", "x"), ("functions/hello.js", "x")];
    let dir = fixture("project-plain", &files);
    let said = run(&dir, &wanted(None, None)).unwrap();
    assert!(said.contains("Static HTML, the pages are in .") && said.contains("functions is code"), "{said}");
    assert_eq!(meta(&dir).package.exclude, ["/.git", "/.github", "/.gitignore", "/README.md", "/functions", "/node_modules"]);
    // A chapter of a handbook is no code.
    let dir = fixture("project-handbook", &[("index.html", "<p>"), ("functions/index.html", "<p>"), ("functions/show.js", "x")]);
    assert!(!run(&dir, &wanted(None, None)).unwrap().contains("functions"));
    assert_eq!(meta(&dir).package.exclude, ["/.git", "/.github"]);
}

#[test]
fn a_site_that_is_not_built_or_not_known_is_refused_with_the_way_out() {
    let (code, words) = refusal(&[("package.json", PACKAGE), ("astro.config.mjs", "x")], &wanted(None, None));
    assert!(code == "project-not-built" && words.contains("Astro ^5.1.0, and dist has no index.html. Build the site first (npm run build), or name the folder"), "{words}");
    let (code, words) = refusal(&[("site/package.json", PACKAGE), ("site/astro.config.mjs", "x")], &wanted(None, None));
    assert!(code == "project-not-built" && words.contains("(npm run build in site)") && words.contains("site/dist has no"), "{words}");
    let (code, words) = refusal(&[("main.rs", "x")], &wanted(None, None));
    assert!(code == "project-unknown" && words.contains("--framework NAME --output DIR") && words.contains("vitepress"), "{words}");
    let (code, words) = refusal(&[("package.json", r#"{"dependencies": {"nuxt": "3"}}"#), ("nuxt.config.ts", "x")], &wanted(None, None));
    assert!(code == "project-no-template" && words.contains("Nuxt 3"), "{words}");
    let (code, words) = refusal(&[("index.php", "<?php"), ("wp-config.php", "<?php"), ("wp-includes/version.php", "<?php")], &wanted(None, None));
    assert!(code == "project-php" && words.contains("azproxy package"), "{words}");
    let (_, words) = refusal(&[("index.html", "<p>")], &Wanted { host: None, ..wanted(None, None) });
    assert!(words.contains("name the host of the site with --site HOST"), "{words}");
    let (_, words) = refusal(&[("index.html", "<p>")], &Wanted { host: Some("Docs Example"), ..wanted(None, None) });
    assert!(words.contains("is not a host name"), "{words}");
}

#[test]
fn the_person_names_one_of_several_sites_or_what_the_files_do_not_say() {
    let two = [("blog/package.json", PACKAGE), ("blog/astro.config.mjs", "x"), ("blog/dist/index.html", "<p>"), ("docs/mkdocs.yml", "site_name: Docs\n"), ("docs/site/index.html", "<p>")];
    let (code, words) = refusal(&two, &wanted(None, None));
    assert!(code == "project-several" && words.contains("Astro ^5.1.0 in blog (--framework astro --output blog/dist)") && words.contains("MkDocs in docs (--framework mkdocs --output docs/site)"), "{words}");
    for choice in [wanted(Some(Framework::MkDocs), None), wanted(None, Some("docs/site"))] {
        let dir = fixture("project-two", &two);
        run(&dir, &choice).unwrap();
        assert_eq!(meta(&dir).package.root, "docs/site");
    }
    // Finished pages of a tool that left no sign: the person says both.
    let dir = fixture("project-named", &[("out/index.html", "<p>")]);
    run(&dir, &wanted(Some(Framework::Hugo), Some("out"))).unwrap();
    assert_eq!(meta(&dir).package.root, "out");
}

#[test]
fn the_flags_are_read_and_a_folder_outside_of_the_project_is_refused() {
    let command = crate::help::find("deploy").unwrap();
    let words = |line: &str| crate::args::parse(command, &line.split(' ').map(str::to_string).collect::<Vec<_>>()).unwrap();
    let parsed = words("docs --framework astro --output ./dist/");
    let read = Wanted::of(&parsed, "deploy", None).unwrap();
    assert_eq!((read.framework, read.output.as_deref(), read.flag()), (Some(Framework::Astro), Some("dist"), Some("framework")));
    assert_eq!(Wanted::of(&words("docs"), "deploy", None).unwrap().flag(), None);
    assert_eq!(Wanted::of(&words("docs --output ."), "deploy", None).unwrap().output.as_deref(), Some("."));
    for line in ["docs --framework jquery", "docs --output ../other", "docs --output /srv/www", "docs --output C:/www"] {
        assert_eq!(Wanted::of(&words(line), "deploy", None).unwrap_err().exit, exit::USAGE, "{line}");
    }
}

#[test]
fn a_look_says_what_a_folder_is_and_writes_nothing() {
    let look_at = |files: &[(&str, &str)]| {
        let dir = fixture("project-look", files);
        let found = look(dir.path()).unwrap();
        assert_eq!(dir.path().join("azproxy.json").exists(), files.iter().any(|(path, _)| *path == "azproxy.json"));
        found
    };
    assert_eq!(look_at(&[("azproxy.json", "{}"), ("index.php", "<?php")]), Look::HasSiteFile);
    assert_eq!(look_at(&[("index.php", "<?php")]), Look::Php("PHP files without a framework".to_string()));
    assert_eq!(look_at(&[]), Look::Web(Recognised::None(Why::Empty)));
    assert!(matches!(look_at(&[("index.html", "<p>")]), Look::Web(Recognised::Known(project)) if project.framework == Framework::StaticHtml));
}

#[test]
fn rules_of_other_settings_files_are_named() {
    let dir = fixture("project-asides", &[("index.html", "<p>"), ("netlify.toml", "[[redirects]]\nfrom = \"/a\"\n"), ("vercel.json", "{\"cleanUrls\": true}")]);
    let said = run(&dir, &wanted(None, None)).unwrap();
    assert!(said.contains("netlify.toml has rules") && !said.contains("vercel.json"), "{said}");
}

/// "New website" of AzDrive and `template init` write an example address. The first deploy knows the real one.
#[test]
fn a_site_with_the_example_address_of_its_template_gets_the_one_it_is_deployed_to() {
    let file = |host: &str| format!("{{\"format\": 3, \"site\": {{\"name\": \"Garden\", \"hosts\": [\"{host}\"], \"kind\": \"static\"}}}}");
    let to = |host: &'static str| Wanted { verb: "deploy", host: Some(host), framework: None, output: None };
    let page = ("index.html", "<h1>x</h1>");
    let dir = fixture("project-host", &[("azproxy.json", &file("garden.example.org")), page]);
    assert!(is_unnamed(dir.path(), &SdtLimits::default()).unwrap());
    assert!(run(&dir, &to("www.garden.test")).unwrap().contains("www.garden.test now"));
    assert_eq!(meta(&dir).site.hosts, ["www.garden.test"]);
    assert!(!is_unnamed(dir.path(), &SdtLimits::default()).unwrap());
    // an address of its own stays, whatever is asked, and so does the example without a wanted one or with another example
    assert_eq!(run(&dir, &to("shop.test")).unwrap(), "");
    assert_eq!(meta(&dir).site.hosts, ["www.garden.test"]);
    let dir = fixture("project-host", &[("azproxy.json", &file("garden.example.org")), page]);
    assert_eq!(run(&dir, &to("other.example.org")).unwrap(), "");
    assert_eq!(run(&dir, &Wanted { host: None, ..to("x") }).unwrap(), "");
    let (code, _) = run(&dir, &to("Not A Host")).unwrap_err();
    assert_eq!((code.as_str(), meta(&dir).site.hosts), ("usage", vec!["garden.example.org".to_string()]));
}

#[test]
fn a_folder_says_its_address_and_the_values_of_a_wordpress() {
    let limits = SdtLimits::default();
    let starter = |id: &str| azlin_sdt::starters::STARTERS.iter().find(|starter| starter.id() == id).unwrap().render("Garden", "en_US");
    let of = |files: Vec<(String, String)>, more: &[(&str, &str)]| {
        let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).chain(more.iter().copied()).collect();
        fixture("project-says", &files)
    };
    let garden = SetupValues { title: "Garden".to_string(), language: "en_US".to_string() };
    let dir = of(starter("wordpress"), &[("app/wp-login.php", "<?php")]);
    assert_eq!(says(dir.path(), &limits).unwrap(), Says { host: None, setup: Some(garden.clone()) });
    assert!(set_host(dir.path(), "Garden Shop", &limits).is_err());
    set_host(dir.path(), "garden.kestrel.test", &limits).unwrap();
    assert_eq!(says(dir.path(), &limits).unwrap(), Says { host: Some("garden.kestrel.test".to_string()), setup: Some(garden) });
    // the address is typed anew, and the one that is there already writes nothing
    set_host(dir.path(), "www.kestrel.test", &limits).unwrap();
    let written = std::fs::read(dir.path().join("azproxy.json")).unwrap();
    set_host(dir.path(), "www.kestrel.test", &limits).unwrap();
    assert_eq!(std::fs::read(dir.path().join("azproxy.json")).unwrap(), written);
    assert_eq!(hosts(dir.path(), &limits).unwrap(), ["www.kestrel.test"]);
    // values that nobody can read are typed by the person
    std::fs::write(dir.path().join("setup.json"), "{").unwrap();
    assert_eq!(says(dir.path(), &limits).unwrap().setup, Some(SetupValues::default()));
    std::fs::write(dir.path().join("setup.json"), vec![b' '; 70_000]).unwrap();
    assert!(setup_text(dir.path()).is_err());
    std::fs::remove_file(dir.path().join("setup.json")).unwrap();
    assert_eq!(setup_text(dir.path()).unwrap(), None);
    let dir = of(starter("react"), &[]);
    assert_eq!(hosts(dir.path(), &limits).unwrap(), Vec::<String>::new());
    assert_eq!(says(dir.path(), &limits).unwrap(), Says::default());
}

#[test]
fn a_website_with_its_file_that_is_not_built_says_what_to_type() {
    const FILE: &str = r#"{"format": 3, "site": {"name": "Docs", "hosts": ["docs.example.org"], "kind": "static"}, "package": {"root": "PLACE"}}"#;
    let limits = SdtLimits::default();
    let ask = |place: &str, files: &[(&str, &str)]| {
        let own = FILE.replace("PLACE", place);
        let mut all = vec![("azproxy.json", own.as_str())];
        // the package alone may be a tool that uses Astro
        if files.contains(&("package.json", PACKAGE)) {
            all.push(("astro.config.mjs", "x"));
        }
        all.extend_from_slice(files);
        let dir = fixture("project-to-build", &all);
        let not = not_built(dir.path(), &limits).unwrap();
        (not, dir)
    };
    let two = |install: &str, build: &str| ToBuild::Two { install: install.to_string(), build: build.to_string() };
    let (not, dir) = ask("dist", &[("package.json", PACKAGE), ("package-lock.json", "{}")]);
    assert_eq!(not, Some(NotBuilt { place: "dist".to_string(), by: two("npm ci", "npm run build") }));
    let (code, words) = run(&dir, &wanted(None, None)).unwrap_err();
    assert!(code == "project-not-built" && words.contains("run npm ci and then npm run build there"), "{words}");
    let (not, _dir) = ask("dist", &[("package.json", PACKAGE), ("package-lock.json", "{}"), ("node_modules/astro/package.json", "{}")]);
    assert_eq!(not.unwrap().by, ToBuild::One("npm run build".to_string()));
    let (not, _dir) = ask("build/html", &[("source/conf.py", "extensions = []\n"), ("source/index.rst", "Docs\n"), ("requirements.txt", "sphinx==8.2.3\n")]);
    assert_eq!(not.unwrap().by, two("pip install -r requirements.txt", "sphinx-build -b html source build/html"), "into the folder that the file names");
    let (not, _dir) = ask("made", &[("notes.txt", "by hand")]);
    assert_eq!(not.unwrap().by, ToBuild::Unsaid);
    for (place, files) in [("dist", [("package.json", PACKAGE), ("dist/index.html", "<h1>Docs</h1>")]), (".", [("package.json", PACKAGE), ("index.html", "<h1>Docs</h1>")])] {
        assert_eq!(ask(place, &files).0, None, "{place}: the pages are there");
    }
}

/// The window names these commands to a person who made the website in AzDrive a minute ago.
#[test]
fn each_new_website_says_the_commands_of_its_readme() {
    let mut looked_at = 0;
    for starter in &azlin_sdt::starters::STARTERS {
        let made = starter.render("Shop", "en-US");
        let files: Vec<(&str, &str)> = made.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let dir = fixture("project-starter", &files);
        let Some(not) = not_built(dir.path(), &SdtLimits::default()).unwrap() else { continue };
        let said = match not.by {
            ToBuild::One(build) => vec![build],
            ToBuild::Two { install, build } => vec![install, build],
            ToBuild::Unsaid => panic!("{}: no command", starter.id()),
        };
        let readme = &made.iter().find(|(path, _)| path == "README.md").expect("a README").1;
        for line in &said {
            assert!(readme.lines().any(|own| own == line), "{}: {line:?} does not stand in its README:\n{readme}", starter.id());
        }
        looked_at += 1;
    }
    assert!(looked_at >= 24, "{looked_at} of the websites have to be built");
}
