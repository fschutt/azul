use super::*;
use crate::treewalk::{tests::fixture, walk, LOOK_WALK};

fn of(files: &[(&str, &str)]) -> Recognised {
    let dir = fixture("pkg-recognise", files);
    recognise(&walk(dir.path(), LOOK_WALK).unwrap())
}

fn known(files: &[(&str, &str)]) -> Project {
    match of(files) {
        Recognised::Known(project) => project,
        other => panic!("{other:?}"),
    }
}

fn names(found: &Recognised) -> Vec<(Framework, &str)> {
    match found {
        Recognised::Known(project) => vec![(project.framework, project.folder.as_str())],
        Recognised::Several(projects) => projects.iter().map(|project| (project.framework, project.folder.as_str())).collect(),
        Recognised::None(_) => Vec::new(),
    }
}

fn needs(packages: &[&str]) -> String {
    let rows: Vec<String> = packages.iter().map(|name| format!("\"{name}\": \"^1.0.0\"")).collect();
    format!("{{\"scripts\": {{\"build\": \"x\"}}, \"devDependencies\": {{{}}}}}", rows.join(", "))
}

const BLAZOR: &str = "<Project Sdk=\"Microsoft.NET.Sdk.BlazorWebAssembly\"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>";
const ANGULAR: &str = r#"{"projects": {"shop": {"projectType": "application", "architect": {"build": {"builder": "@angular/build:application", "options": {}}}}, "kit": {"projectType": "library"}}}"#;

#[test]
fn each_of_the_27_is_known_by_its_own_files_and_names_its_output_folder() {
    let x = "x";
    let package = |names: &[&str]| ("package.json".to_string(), needs(names));
    let file = |path: &str, text: &str| (path.to_string(), text.to_string());
    let rows: Vec<(Framework, &str, Vec<(String, String)>)> = vec![
        (Framework::Analog, "dist/analog/public", vec![package(&["@analogjs/platform", "@angular/core", "hono"]), file("angular.json", ANGULAR), file("index.html", x)]),
        (Framework::Angular, "dist/shop/browser", vec![package(&["@angular/core"]), file("angular.json", ANGULAR)]),
        (Framework::Astro, "dist", vec![package(&["astro", "react", "vite"]), file("astro.config.mjs", x), file("index.html", x)]),
        (Framework::Blazor, "bin/Release/net10.0/publish/wwwroot", vec![file("Shop.csproj", BLAZOR), file("wwwroot/index.html", x)]),
        (Framework::Docusaurus, "build", vec![package(&["@docusaurus/core", "react"]), file("docusaurus.config.ts", x)]),
        (Framework::Eleventy, "_site", vec![package(&["@11ty/eleventy"]), file("_includes/base.njk", x)]),
        (Framework::Ember, "dist", vec![package(&["ember-source"]), file("ember-cli-build.js", x)]),
        (Framework::Gatsby, "public", vec![package(&["gatsby", "react"]), file("gatsby-config.js", x)]),
        (Framework::Hexo, "public", vec![package(&["hexo"]), file("_config.yml", "title: x"), file("source/_posts/a.md", x), file("_layouts/a", x)]),
        (Framework::Hugo, "public", vec![file("hugo.toml", "baseURL = 'x'"), file("content/a.md", x), file("package.json", "{}")]),
        (Framework::Jekyll, "_site", vec![file("_config.yml", "title: x"), file("_posts/a.md", x), file("index.html", "---\n---\n")]),
        (Framework::MkDocs, "site", vec![file("mkdocs.yml", "site_name: x"), file("docs/index.md", x)]),
        (Framework::NextJs, "out", vec![package(&["next", "react"]), file("src/app/page.tsx", x)]),
        (Framework::Nuxt, ".output/public", vec![package(&["nuxt", "vue"]), file("nuxt.config.ts", x)]),
        (Framework::Pelican, "output", vec![file("pelicanconf.py", "SITENAME = 'x'"), file("content/a.md", x)]),
        (Framework::Preact, "dist", vec![package(&["preact", "vite"]), file("index.html", x)]),
        (Framework::Qwik, "dist", vec![package(&["@builder.io/qwik"])]),
        (Framework::React, "dist", vec![package(&["react", "vite"]), file("index.html", x)]),
        (Framework::Remix, "build/client", vec![package(&["@react-router/dev", "react", "vite"])]),
        (Framework::SolidStart, ".output/public", vec![package(&["@solidjs/start"])]),
        (Framework::Sphinx, "_build/html", vec![file("conf.py", "project = 'x'"), file("index.rst", x)]),
        (Framework::StaticHtml, ".", vec![file("index.html", "<p>")]),
        (Framework::SvelteKit, "build", vec![package(&["@sveltejs/kit", "vite"]), file("svelte.config.js", x)]),
        (Framework::VitePress, ".vitepress/dist", vec![package(&["vitepress"]), file(".vitepress/config.ts", x)]),
        (Framework::Vue, "dist", vec![package(&["vue", "vite"]), file("index.html", x)]),
        (Framework::Zola, "public", vec![file("zola.toml", "base_url = 'x'")]),
    ];
    for (framework, output, files) in &rows {
        let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let found = of(&files);
        assert_eq!(names(&found), [(*framework, "")], "{}", framework.name());
        let Recognised::Known(project) = found else { panic!("{}", framework.name()) };
        assert_eq!(project.output.folder(), Some(*output), "{}", framework.name());
    }
    let hono = known(&[("package.json", &needs(&["hono"]))]);
    assert_eq!((hono.framework, hono.output), (Framework::Hono, Output::Unsaid));
    assert_eq!(rows.len() + 1, crate::framework::ROWS.len());
}

#[test]
fn a_sign_that_fits_two_tools_is_no_answer() {
    assert_eq!(of(&[("_config.yml", "title: x"), ("README.md", "x")]), Recognised::None(Why::NoSign), "Jekyll and Hexo both have one");
    assert_eq!(of(&[("config.toml", "title = 'x'"), ("src/main.rs", "x")]), Recognised::None(Why::NoSign));
    assert_eq!(of(&[("conf.py", "x = 1"), ("index.rst", "x")]), Recognised::None(Why::NoSign));
    assert_eq!(names(&of(&[("config.toml", "base_url = 'x'"), ("content/a.md", "x")])), [(Framework::Zola, "")]);
    assert_eq!(names(&of(&[("config.toml", "baseurl = 'x'"), ("content/a.md", "x")])), [(Framework::Hugo, "")]);
    assert_eq!(names(&of(&[("config.json", "{\n  \"baseURL\": \"x\"\n}"), ("content/a.md", "x")])), [(Framework::Hugo, "")]);
    assert!(names(&of(&[("mkdocs.yml", "site_name: x"), ("zensical.toml", "x")])).is_empty(), "its successor reads the same file");
}

#[test]
fn two_sites_in_one_folder_are_a_choice_and_not_a_guess() {
    let both = needs(&["astro", "@docusaurus/core"]);
    assert_eq!(names(&of(&[("package.json", &both), ("astro.config.mjs", "x"), ("docusaurus.config.js", "x")])), [(Framework::Astro, ""), (Framework::Docusaurus, "")]);
    // An app with its documentation in the same package.json.
    let app = needs(&["vue", "vite", "vitepress"]);
    assert_eq!(names(&of(&[("package.json", &app), ("index.html", "x"), ("docs/.vitepress/config.ts", "x")])), [(Framework::VitePress, ""), (Framework::Vue, "")]);
    // A component library with its documentation has one site.
    let library = known(&[("package.json", &app), ("docs/.vitepress/config.ts", "x")]);
    assert_eq!((library.framework, library.output), (Framework::VitePress, Output::Usual("docs/.vitepress/dist".to_string())));
    assert_eq!(names(&of(&[("index.html", "<p>"), ("handbook/mkdocs.yml", "site_name: x")])), [(Framework::StaticHtml, ""), (Framework::MkDocs, "handbook")]);
    assert_eq!(names(&of(&[("public/index.html", "<p>"), ("docs/index.html", "<p>")])), [(Framework::StaticHtml, "public"), (Framework::StaticHtml, "docs")]);
}

#[test]
fn a_site_below_the_named_folder_is_found_with_its_folder_and_samples_are_not_sites() {
    let project = known(&[("README.md", "x"), ("Cargo.toml", "x"), ("website/package.json", &needs(&["@docusaurus/core"])), ("website/docusaurus.config.js", "x"), ("examples/a/package.json", &needs(&["astro"])), ("examples/a/astro.config.mjs", "x")]);
    assert_eq!((project.framework, project.folder.as_str(), project.output), (Framework::Docusaurus, "website", Output::Usual("website/build".to_string())));
    let sphinx = known(&[("setup.py", "x"), ("docs/source/conf.py", "project = 'x'"), ("docs/source/index.rst", "x"), ("docs/build/html/index.html", "<p>")]);
    assert_eq!((sphinx.framework, sphinx.output), (Framework::Sphinx, Output::Built("docs/build/html".to_string())));
    let work = [("package.json", r#"{"workspaces": ["apps/*"]}"#), ("apps/web/package.json", r#"{"dependencies": {"astro": "^5"}}"#), ("apps/web/astro.config.mjs", "x"), ("apps/docs/package.json", r#"{"dependencies": {"astro": "^5"}}"#), ("apps/docs/astro.config.mjs", "x")];
    assert_eq!(names(&of(&work)), [(Framework::Astro, "apps/docs"), (Framework::Astro, "apps/web")]);
}

#[test]
fn none_says_why() {
    assert_eq!(of(&[]), Recognised::None(Why::Empty));
    assert_eq!(of(&[("package.json", &needs(&["svelte", "vite"])), ("index.html", "x")]), Recognised::None(Why::OtherJavaScript));
    assert_eq!(of(&[("package.json", "{ no json")]), Recognised::None(Why::Unreadable("package.json".to_string())));
    assert_eq!(of(&[("site/package.json", "{ no json")]), Recognised::None(Why::Unreadable("site/package.json".to_string())));
    assert_eq!(of(&[("a/b/page.html", "x")]), Recognised::None(Why::NoStartPage));
    assert_eq!(of(&[("index.html", "---\ntitle: x\n---\n")]), Recognised::None(Why::Template("index.html".to_string())));
    assert_eq!(of(&[("index.html", "<p>{{ page.title }}")]), Recognised::None(Why::Template("index.html".to_string())));
    let dir = fixture("pkg-recognise-cap", &[("a", "x"), ("b", "x"), ("c", "x")]);
    let tree = walk(dir.path(), crate::treewalk::WalkLimits { max_files: 2, ..LOOK_WALK }).unwrap();
    assert_eq!(recognise(&tree), Recognised::None(Why::TooMany));
    // a finished site of many files is one all the same
    let dir = fixture("pkg-recognise-large", &[("index.html", "<h1>Hello</h1>"), ("news/1.html", "x"), ("news/2.html", "x")]);
    let tree = walk(dir.path(), crate::treewalk::WalkLimits { max_files: 2, ..LOOK_WALK }).unwrap();
    assert!(tree.capped);
    assert!(matches!(recognise(&tree), Recognised::Known(site) if (site.framework, site.folder.as_str()) == (Framework::StaticHtml, "")));
}

#[test]
fn the_version_is_the_locked_one_and_else_what_is_asked_for() {
    let version = |files: &[(&str, &str)]| known(files).version;
    let astro = ("package.json", r#"{"dependencies": {"astro": "^5.0.0"}}"#);
    let config = ("astro.config.mjs", "x");
    assert_eq!(version(&[astro, config]), Version::Asked("^5.0.0".to_string()));
    assert_eq!(version(&[astro, config, ("package-lock.json", r#"{"packages": {"node_modules/astro": {"version": "5.1.2"}}}"#)]), Version::Locked("5.1.2".to_string()));
    assert_eq!(version(&[astro, config, ("yarn.lock", "# yarn\n\nastro-x@^1:\n  version \"9.9.9\"\n\nastro@^5.0.0, astro@^5.1.0:\n  version \"5.1.3\"\n")]), Version::Locked("5.1.3".to_string()));
    assert_eq!(version(&[astro, config, ("yarn.lock", "\"astro@npm:^5.0.0\":\n  version: 5.1.4\n  resolution: \"astro@npm:5.1.4\"\n")]), Version::Locked("5.1.4".to_string()));
    assert_eq!(version(&[astro, config, ("pnpm-lock.yaml", "importers:\n  .:\n    dependencies:\n      astro:\n        specifier: ^5.0.0\n        version: 5.1.5(rollup@4.0.0)\n")]), Version::Locked("5.1.5".to_string()));
    // The lock file of a workspace lies at its top.
    let top = [("package-lock.json", r#"{"packages": {"node_modules/astro": {"version": "4.0.0"}, "apps/web/node_modules/astro": {"version": "5.1.6"}}}"#), ("apps/web/package.json", astro.1), ("apps/web/astro.config.mjs", "x")];
    assert_eq!(version(&top), Version::Locked("5.1.6".to_string()));
    assert_eq!(version(&[("Gemfile", "gem \"jekyll\", \"~> 4.4\""), ("_config.yml", "x"), ("Gemfile.lock", "GEM\n  specs:\n    jekyll (4.4.1)\n      addressable\n    jekyll-feed (0.17.0)\n")]), Version::Locked("4.4.1".to_string()));
    let mkdocs = ("mkdocs.yml", "site_name: x");
    assert_eq!(version(&[mkdocs, ("requirements.txt", "mkdocs-material==9.5\nmkdocs==1.6.1  # pinned\n")]), Version::Locked("1.6.1".to_string()));
    assert_eq!(version(&[mkdocs, ("requirements.txt", "mkdocs[i18n]>=1.6\n")]), Version::Asked(">=1.6".to_string()));
    assert_eq!(version(&[mkdocs, ("requirements.txt", "mkdocs\n")]), Version::Unsaid);
    assert_eq!(version(&[mkdocs, ("uv.lock", "[[package]]\nname = \"mkdocs\"\nversion = \"1.6.0\"\n")]), Version::Locked("1.6.0".to_string()));
    assert_eq!(version(&[("hugo.toml", "x"), ("netlify.toml", "[build.environment]\n  HUGO_VERSION = \"0.140.0\"\n")]), Version::Asked("0.140.0".to_string()));
}

#[test]
fn a_folder_with_a_start_page_is_the_built_one() {
    let react = needs(&["react", "react-scripts"]);
    let output = |files: &[(&str, &str)]| known(files).output;
    assert_eq!(output(&[("package.json", &react), ("public/index.html", "x")]), Output::Usual("build".to_string()));
    assert_eq!(output(&[("package.json", &react), ("public/index.html", "x"), ("build/index.html", "x")]), Output::Built("build".to_string()));
    let astro = needs(&["astro"]);
    assert_eq!(output(&[("package.json", &astro), ("astro.config.mjs", "x"), ("dist/server/entry.mjs", "x"), ("dist/client/index.html", "x")]), Output::Built("dist/client".to_string()));
    let old = ANGULAR.replace("@angular/build:application", "@angular-devkit/build-angular:browser").replace("\"options\": {}", "\"options\": {\"outputPath\": \"out/web/\"}");
    assert_eq!(output(&[("package.json", &needs(&["@angular/core"])), ("angular.json", &old)]), Output::Usual("out/web".to_string()));
    let two = r#"{"projects": {"a": {"projectType": "application"}, "b": {"projectType": "application"}}}"#;
    assert_eq!(output(&[("package.json", &needs(&["@angular/core"])), ("angular.json", two)]), Output::Unsaid);
}
