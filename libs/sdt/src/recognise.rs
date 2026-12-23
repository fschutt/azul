//! Which framework a folder is made with, read from its files: the packages of `package.json`, the settings files of the tools (`hugo.toml`,
//! `mkdocs.yml`, `_config.yml`, `conf.py`, `zola.toml` ...) and the folders beside them.
//!
//! The answer is [`Recognised`]: one framework with the folder it lies in, several that a person has to choose from, or none, with the
//! reason. A sign that fits two tools is no sign: `_config.yml` alone is neither Jekyll nor Hexo, `config.toml` alone neither Hugo nor Zola.
//!
//! The named folder itself decides when it holds a sign. Only when it holds none, the folders below it are looked at, two deep: a
//! repository often keeps its site in `website/` or `docs/`. Nothing of the project is run.

use serde_json::Value as Json;

use crate::{
    framework::{BuildScript, Framework},
    treewalk::{self, under, Tree},
};

/// The most projects that an answer lists.
const MOST_NAMED: usize = 12;
/// The most folders that are asked.
const MOST_FOLDERS: usize = 4_000;
/// How deep below the named folder a project is looked for.
const DEEPEST: usize = 2;

/// What the files of a folder say.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Recognised {
    /// One framework, and nothing speaks against it.
    Known(Project),
    /// More than one: the person says which.
    Several(Vec<Project>),
    /// No framework that is known, and why.
    None(Why),
}

/// A project that was recognised.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub framework: Framework,
    pub version: Version,
    /// The folder of the project in the named folder; empty for the named folder itself.
    pub folder: String,
    pub output: Output,
    pub script: BuildScript,
}

/// The version of the framework, and how far the files settle it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Version {
    /// The lock file or an exact pin names it.
    Locked(String),
    /// What the project asks for (`^5.0.0`); the installed one can be another.
    Asked(String),
    /// Nothing in the project says it.
    Unsaid,
}

impl Version {
    /// The text of the version, when something says it.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            Version::Locked(text) | Version::Asked(text) => Some(text),
            Version::Unsaid => None,
        }
    }
}

/// Where the finished pages lie, from the named folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    /// The folder is there and has a start page.
    Built(String),
    /// The usual folder of the framework; it is not there yet, or it has no start page.
    Usual(String),
    /// Only the person knows.
    Unsaid,
}

impl Output {
    /// The folder, when one is known.
    #[must_use]
    pub fn folder(&self) -> Option<&str> {
        match self {
            Output::Built(folder) | Output::Usual(folder) => Some(folder),
            Output::Unsaid => None,
        }
    }
}

/// Why no framework was recognised.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// The folder has no file.
    Empty,
    /// There are files, and none of them is a sign.
    NoSign,
    /// A JavaScript project with none of the known frameworks in its `package.json`.
    OtherJavaScript,
    /// Pages in HTML, and no `index.html` at the top or in one of the usual folders.
    NoStartPage,
    /// The start page is a template that a tool still has to fill in.
    Template(String),
    /// This file could not be read, or is not what its name says.
    Unreadable(String),
    /// More files or folders than a look takes: a sign may have been missed.
    TooMany,
}

impl Why {
    /// The words of azproxy, as the end of a sentence.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Why::Empty => "there is no file in it".to_string(),
            Why::NoSign => "none of its files says which tool makes the site".to_string(),
            Why::OtherJavaScript => "its package.json names none of the frameworks that azproxy knows".to_string(),
            Why::NoStartPage => "it has pages and no index.html".to_string(),
            Why::Template(path) => format!("{path} is a template that a tool still has to fill in"),
            Why::Unreadable(path) => format!("{path} cannot be read"),
            Why::TooMany => "it has more files than one look takes".to_string(),
        }
    }
}

impl Project {
    /// The name and the version, and the folder when it is not the named one: `Astro 5.1.0`, `Docusaurus ^3.0.0 in website`.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = self.framework.name().to_string();
        if let Some(version) = self.version.text() {
            text.push(' ');
            text.push_str(version);
        }
        if !self.folder.is_empty() {
            text.push_str(" in ");
            text.push_str(&self.folder);
        }
        text
    }
}

impl Recognised {
    /// What was found, for the report.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Recognised::Known(project) => project.text(),
            Recognised::Several(projects) => format!("more than one site: {}", projects.iter().map(Project::text).collect::<Vec<_>>().join(", ")),
            Recognised::None(why) => format!("no site that azproxy knows: {}", why.text()),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// The signs of package.json
// ---------------------------------------------------------------------------------------------------------------------------------------

/// A framework that `package.json` names.
struct Mark {
    framework: Framework,
    /// One of these packages.
    packages: &'static [&'static str],
    /// And one of these, the tool that builds it. Empty: nothing more.
    tools: &'static [&'static str],
    /// And one of these files or folders beside `package.json` (`x.*` is any ending). Empty: nothing more.
    beside: &'static [&'static str],
}

static MARKS: [Mark; 20] = [
    Mark { framework: Framework::Analog, packages: &["@analogjs/platform"], tools: &[], beside: &[] },
    Mark { framework: Framework::Angular, packages: &["@angular/core"], tools: &[], beside: &["angular.json", "nx.json"] },
    Mark { framework: Framework::Astro, packages: &["astro"], tools: &[], beside: &["astro.config.*", "src/pages"] },
    Mark { framework: Framework::Docusaurus, packages: &["@docusaurus/core"], tools: &[], beside: &["docusaurus.config.*"] },
    Mark { framework: Framework::Eleventy, packages: &["@11ty/eleventy"], tools: &[], beside: &[] },
    Mark { framework: Framework::Ember, packages: &["ember-source"], tools: &[], beside: &["ember-cli-build.*", "app"] },
    Mark { framework: Framework::Gatsby, packages: &["gatsby"], tools: &[], beside: &["gatsby-config.*", "src/pages"] },
    Mark { framework: Framework::Hexo, packages: &["hexo"], tools: &[], beside: &["_config.*", "source"] },
    Mark { framework: Framework::Hono, packages: &["hono"], tools: &[], beside: &[] },
    Mark { framework: Framework::NextJs, packages: &["next"], tools: &[], beside: &["next.config.*", "app", "pages", "src/app", "src/pages"] },
    Mark { framework: Framework::Nuxt, packages: &["nuxt"], tools: &[], beside: &["nuxt.config.*", "app.vue", "app", "pages"] },
    Mark { framework: Framework::Preact, packages: &["preact"], tools: &["vite", "@preact/preset-vite", "preact-cli"], beside: &["index.html", "src/index.*"] },
    Mark { framework: Framework::Qwik, packages: &["@builder.io/qwik", "@qwik.dev/core"], tools: &[], beside: &[] },
    Mark { framework: Framework::React, packages: &["react"], tools: &["vite", "react-scripts"], beside: &["index.html", "public/index.html"] },
    Mark { framework: Framework::Remix, packages: &["@react-router/dev", "@remix-run/dev", "remix"], tools: &[], beside: &[] },
    Mark { framework: Framework::SolidStart, packages: &["@solidjs/start"], tools: &[], beside: &[] },
    Mark { framework: Framework::SvelteKit, packages: &["@sveltejs/kit"], tools: &[], beside: &["svelte.config.*", "vite.config.*", "src/routes"] },
    Mark { framework: Framework::VitePress, packages: &["vitepress"], tools: &[], beside: &[".vitepress", "docs/.vitepress"] },
    Mark { framework: Framework::Vue, packages: &["vue"], tools: &["vite", "@vue/cli-service"], beside: &["index.html", "public/index.html"] },
    // Its npm package has the version of Hugo.
    Mark { framework: Framework::Hugo, packages: &["hugo-extended"], tools: &[], beside: &["hugo.*", "config/_default/hugo.*"] },
];

/// The frameworks that the first one brings along: beside it they are its parts and no site of their own.
static PARTS: [(Framework, &[Framework]); 9] = [
    (Framework::Analog, &[Framework::Angular]),
    (Framework::Astro, &[Framework::React, Framework::Preact, Framework::Vue]),
    (Framework::Docusaurus, &[Framework::React, Framework::Preact]),
    (Framework::Gatsby, &[Framework::React, Framework::Preact]),
    (Framework::NextJs, &[Framework::React, Framework::Preact]),
    (Framework::Nuxt, &[Framework::Vue]),
    (Framework::Preact, &[Framework::React]),
    (Framework::Qwik, &[Framework::React]),
    (Framework::Remix, &[Framework::React]),
];

/// Folders that hold no site of the project: samples, tests and themes.
static NOT_ASKED: [&str; 16] = ["node_modules", "vendor", "example", "examples", "test", "tests", "__tests__", "spec", "e2e", "fixtures", "__fixtures__", "playground", "themes", "theme", "template", "templates"];

/// Folders below the named one where finished pages usually lie.
static PLAIN_FOLDERS: [&str; 12] = ["public", "site", "www", "docs", "dist", "html", "htdocs", "web", "build", "out", "output", "_site"];

/// What `package.json` of a folder is.
enum Package {
    Missing,
    Broken,
    There(Json),
}

fn package_of(tree: &Tree, dir: &str) -> Package {
    let path = under(dir, "package.json");
    if !tree.has(&path) {
        return Package::Missing;
    }
    match tree.read(&path).map(|bytes| serde_json::from_slice::<Json>(&bytes)) {
        Some(Ok(json)) if json.is_object() => Package::There(json),
        Some(_) | None => Package::Broken,
    }
}

/// The version that `package.json` asks for of a package it needs, to run or to build.
fn asked_of<'a>(package: &'a Json, name: &str) -> Option<&'a str> {
    ["dependencies", "devDependencies"].iter().find_map(|key| package.get(key)?.get(name)?.as_str())
}

/// The lists of Python packages of a project, from its folder; the first one that is there counts.
pub static PYTHON_LISTS: [&str; 3] = ["requirements.txt", "requirements-docs.txt", "docs/requirements.txt"];

fn has_build_script(package: &Json) -> BuildScript {
    let script = package.get("scripts").and_then(|scripts| scripts.get("build")).and_then(Json::as_str).is_some_and(|line| !line.trim().is_empty());
    if script {
        BuildScript::There
    } else {
        BuildScript::Missing
    }
}

/// Whether `name` lies in the folder: a file, a folder with files, or `x.*`, a file with any ending.
fn lies_beside(tree: &Tree, dir: &str, name: &str) -> bool {
    let path = under(dir, name);
    if let Some(stem) = path.strip_suffix('*') {
        return tree.starting(stem).any(|file| !file.path[stem.len()..].contains('/'));
    }
    tree.has(&path) || tree.has_dir(&path)
}

fn text_of(tree: &Tree, path: &str) -> Option<String> {
    tree.has(path).then(|| tree.read(path)).flatten().map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// How a tool reads the names of its settings.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Exact,
    Any,
}

/// Whether a line of `text` sets `key` at its start: `key = `, `key: `, or `"key": ` in JSON.
fn sets(text: &str, key: &str, case: Case) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start().strip_prefix('"').unwrap_or(line);
        let Some(found) = line.get(..key.len()) else { return false };
        let same = match case {
            Case::Exact => found == key,
            Case::Any => found.eq_ignore_ascii_case(key),
        };
        same && line[key.len()..].trim_start_matches(['"', ' ', '\t']).starts_with(['=', ':'])
    })
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// One folder
// ---------------------------------------------------------------------------------------------------------------------------------------

/// The frameworks whose signs lie in the folder `dir`.
fn signs_in(tree: &Tree, dir: &str, package: &Package) -> Vec<Framework> {
    let beside = |name: &str| lies_beside(tree, dir, name);
    let mut found = Vec::new();
    if let Package::There(json) = package {
        for mark in &MARKS {
            let named = mark.packages.iter().any(|name| asked_of(json, name).is_some());
            let built = mark.tools.is_empty() || mark.tools.iter().any(|name| asked_of(json, name).is_some());
            if named && built && (mark.beside.is_empty() || mark.beside.iter().any(|name| beside(name))) {
                found.push(mark.framework);
            }
        }
    }
    let mut add = |framework: Framework, is: bool| {
        if is && !found.contains(&framework) {
            found.push(framework);
        }
    };
    add(Framework::Eleventy, beside(".eleventy.js") || beside("eleventy.config.*"));
    add(Framework::Blazor, blazor_project(tree, dir).is_some());
    add(Framework::Pelican, beside("pelicanconf.py"));
    let settings = |names: &[&str]| names.iter().find_map(|name| text_of(tree, &under(dir, name)));
    add(Framework::MkDocs, settings(&["mkdocs.yml", "mkdocs.yaml"]).is_some_and(|text| sets(&text, "site_name", Case::Exact)) && !beside("zensical.toml"));
    let conf = settings(&["conf.py"]).is_some_and(|text| ["extensions", "html_theme", "project"].iter().any(|key| sets(&text, key, Case::Exact)));
    add(Framework::Sphinx, conf && beside("index.*"));
    // Hugo and Zola share the older name of the settings file: the key of the address tells them apart, and only Hugo takes it in any case.
    let config = settings(&["config.toml", "config.yaml", "config.yml", "config.json"]);
    let zola = config.as_ref().is_some_and(|text| sets(text, "base_url", Case::Exact)) && beside("content");
    let hugo = beside("content") && (config.as_ref().is_some_and(|text| sets(text, "baseurl", Case::Any)) || config.is_some() && !zola && (beside("layouts") || beside("themes") || beside("archetypes")));
    add(Framework::Zola, beside("zola.toml") || zola);
    add(Framework::Hugo, ["hugo.toml", "hugo.yaml", "hugo.yml", "hugo.json", "config/_default/hugo.*", "config/_default/config.*"].iter().any(|name| beside(name)) || hugo);
    let gems = settings(&["Gemfile"]).unwrap_or_default();
    let gem = gems.lines().map(str::trim).any(|line| line.strip_prefix("gem ").map(|rest| rest.trim_start().trim_start_matches(['"', '\''])).is_some_and(|rest| rest.starts_with("jekyll") || rest.starts_with("github-pages")));
    let pages = ["_posts", "_layouts", "_includes"].iter().any(|name| beside(name));
    let hexo = matches!(package, Package::There(json) if asked_of(json, "hexo").is_some());
    add(Framework::Jekyll, beside("_config.*") && (gem || pages) && !hexo);
    settle(found)
}

/// Leaves out what is a part of another one, and Hono beside anything: it often answers the API of a site.
fn settle(found: Vec<Framework>) -> Vec<Framework> {
    let is_part = |one: Framework| PARTS.iter().any(|(whole, parts)| found.contains(whole) && parts.contains(&one)) || (one == Framework::Hono && found.len() > 1);
    found.iter().copied().filter(|one| !is_part(*one)).collect()
}

/// The project file of a Blazor app that runs in the browser, and the framework it is built for (`net10.0`).
fn blazor_project(tree: &Tree, dir: &str) -> Option<Option<String>> {
    let start = if dir.is_empty() { String::new() } else { format!("{dir}/") };
    let mut files = tree.starting(&start).filter(|file| treewalk::parent(&file.path) == dir && file.path.ends_with(".csproj"));
    files.find_map(|file| {
        let text = text_of(tree, &file.path)?;
        text.contains("Microsoft.NET.Sdk.BlazorWebAssembly").then(|| text.split_once("<TargetFramework>").and_then(|(_, rest)| rest.split_once("</TargetFramework>")).map(|(name, _)| name.trim().to_string()))
    })
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// The version
// ---------------------------------------------------------------------------------------------------------------------------------------

/// The folders from the project up to the named one: the lock file of a workspace lies at its top.
#[must_use]
pub fn upwards(dir: &str) -> Vec<&str> {
    let mut dirs = vec![dir];
    let mut at = dir;
    while !at.is_empty() {
        at = treewalk::parent(at);
        dirs.push(at);
    }
    dirs
}

fn version_of(tree: &Tree, dir: &str, framework: Framework, package: &Package) -> Version {
    let named = MARKS.iter().filter(|mark| mark.framework == framework).flat_map(|mark| mark.packages).find_map(|name| match package {
        Package::There(json) => asked_of(json, name).map(|asked| (*name, asked)),
        Package::Missing | Package::Broken => None,
    });
    if let Some((name, asked)) = named {
        return upwards(dir).iter().find_map(|at| npm_locked(tree, at, dir, name)).map_or_else(|| Version::Asked(asked.to_string()), Version::Locked);
    }
    let asked = |text: Option<String>| text.map_or(Version::Unsaid, Version::Asked);
    match framework {
        Framework::Jekyll => {
            let gems = |name: &str| text_of(tree, &under(dir, "Gemfile.lock"))?.lines().find_map(|line| line.strip_prefix(&format!("    {name} ("))?.strip_suffix(')').map(str::to_string));
            gems("jekyll").map_or(Version::Unsaid, Version::Locked)
        }
        Framework::MkDocs => python_version(tree, dir, "mkdocs"),
        Framework::Pelican => python_version(tree, dir, "pelican"),
        Framework::Sphinx => python_version(tree, dir, "sphinx"),
        Framework::Hugo => asked(build_variable(tree, dir, "HUGO_VERSION")),
        Framework::Zola => asked(build_variable(tree, dir, "ZOLA_VERSION")),
        Framework::Blazor => asked(blazor_project(tree, dir).flatten()),
        _ => Version::Unsaid,
    }
}

/// The version of an npm package in the lock file of the folder `at`, for the project in `dir`.
fn npm_locked(tree: &Tree, at: &str, dir: &str, name: &str) -> Option<String> {
    if let Some(lock) = tree.has(&under(at, "package-lock.json")).then(|| tree.read(&under(at, "package-lock.json"))).flatten().and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok()) {
        let below = dir.strip_prefix(at).unwrap_or(dir).trim_start_matches('/');
        let own = under(below, &format!("node_modules/{name}"));
        let top = format!("node_modules/{name}");
        let row = lock.get("packages").and_then(|packages| packages.get(&own).or_else(|| packages.get(&top))).or_else(|| lock.get("dependencies").and_then(|all| all.get(name)));
        if let Some(version) = row.and_then(|row| row.get("version")).and_then(Json::as_str) {
            return Some(version.to_string());
        }
    }
    if let Some(text) = text_of(tree, &under(at, "yarn.lock")) {
        // `astro@^5.0.0:` or `"@docusaurus/core@npm:^3.0.0":`, and `version` on a line below it.
        let start = format!("{name}@");
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            if line.starts_with([' ', '#']) || !line.trim_end_matches(':').split(", ").any(|spec| spec.trim_matches('"').starts_with(&start)) {
                continue;
            }
            return lines.by_ref().take_while(|line| line.starts_with(' ')).find_map(|line| line.trim().strip_prefix("version").map(|rest| rest.trim_start_matches(':').trim().trim_matches('"').to_string()));
        }
    }
    let text = text_of(tree, &under(at, "pnpm-lock.yaml"))?;
    let keys = [format!("{name}:"), format!("'{name}':")];
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if keys.iter().any(|key| line.trim() == key) {
            let version = lines.by_ref().take(2).find_map(|line| line.trim().strip_prefix("version:"))?;
            let version = version.trim().trim_matches('\'').split(['(', '_']).next()?;
            return version.starts_with(|c: char| c.is_ascii_digit()).then(|| version.to_string());
        }
    }
    None
}

/// The version of a Python package: a lock file, a pin, else what is asked for.
fn python_version(tree: &Tree, dir: &str, name: &str) -> Version {
    for at in upwards(dir) {
        for lock in ["uv.lock", "poetry.lock"] {
            let Some(text) = text_of(tree, &under(at, lock)) else { continue };
            let row = format!("name = \"{name}\"");
            let mut lines = text.lines().skip_while(|line| *line != row);
            if let Some(version) = lines.nth(1).and_then(|line| line.strip_prefix("version = \"")).and_then(|rest| rest.strip_suffix('"')) {
                return Version::Locked(version.to_string());
            }
        }
        for list in PYTHON_LISTS {
            let Some(text) = text_of(tree, &under(at, list)) else { continue };
            for line in text.lines().map(|line| line.split(['#', ';']).next().unwrap_or_default().trim()) {
                let end = line.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))).unwrap_or(line.len());
                if !line[..end].eq_ignore_ascii_case(name) {
                    continue;
                }
                let rest = line[end..].trim();
                let rest = rest.split_once(']').filter(|_| rest.starts_with('[')).map_or(rest, |(_, after)| after.trim());
                return match rest.strip_prefix("==") {
                    Some(version) if !version.contains(['*', ',']) => Version::Locked(version.trim().to_string()),
                    Some(_) | None if rest.is_empty() => Version::Unsaid,
                    Some(_) | None => Version::Asked(rest.to_string()),
                };
            }
        }
    }
    Version::Unsaid
}

/// A variable of the build in `netlify.toml`: the one place where a Hugo or Zola project writes its version down.
fn build_variable(tree: &Tree, dir: &str, name: &str) -> Option<String> {
    upwards(dir).iter().find_map(|at| {
        let text = text_of(tree, &under(at, "netlify.toml"))?;
        let line = text.lines().map(str::trim).find_map(|line| line.strip_prefix(name)?.trim_start().strip_prefix('='))?;
        let version = line.trim().trim_matches(['"', '\'']);
        (!version.is_empty()).then(|| version.to_string())
    })
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// The output folder
// ---------------------------------------------------------------------------------------------------------------------------------------

/// Where the finished pages lie: the first place of the framework that has a start page, else its usual place.
fn output_of(tree: &Tree, dir: &str, framework: Framework, package: &Package) -> Output {
    let mut places: Vec<String> = Vec::new();
    match framework {
        Framework::Angular => match angular_output(tree, dir) {
            Some(place) => places.push(place),
            None => return Output::Unsaid,
        },
        Framework::Blazor => match blazor_project(tree, dir).flatten() {
            Some(net) => places.push(format!("bin/Release/{net}/publish/wwwroot")),
            None => return Output::Unsaid,
        },
        // Its two older tools write to `build`; Vite writes to `dist`.
        Framework::React | Framework::Preact if matches!(package, Package::There(json) if asked_of(json, "react-scripts").or_else(|| asked_of(json, "preact-cli")).is_some()) => places.push("build".to_string()),
        Framework::VitePress if !tree.has_dir(&under(dir, ".vitepress")) => places.push("docs/.vitepress/dist".to_string()),
        _ => {}
    }
    places.extend(framework.row().outputs.iter().map(|place| (*place).to_string()));
    let mut inside = places.iter().filter_map(|place| treewalk::join(dir, place));
    let shown = |place: String| if place.is_empty() { ".".to_string() } else { place };
    let built = inside.clone().find(|place| framework.start_pages().iter().any(|name| tree.root.join(place).join(name).is_file()));
    match (built, inside.next()) {
        (Some(place), _) => Output::Built(shown(place)),
        (None, Some(place)) => Output::Usual(shown(place)),
        (None, None) => Output::Unsaid,
    }
}

/// The folder that `angular.json` says, when it has one app. A folder with a workspace of Nx says it elsewhere.
fn angular_output(tree: &Tree, dir: &str) -> Option<String> {
    let json: Json = serde_json::from_slice(&tree.has(&under(dir, "angular.json")).then(|| tree.read(&under(dir, "angular.json"))).flatten()?).ok()?;
    let mut apps = json.get("projects")?.as_object()?.iter().filter(|(_, app)| app.get("projectType").and_then(Json::as_str) != Some("library"));
    let (Some((name, app)), None) = (apps.next(), apps.next()) else { return None };
    let build = app.get("architect").or_else(|| app.get("targets"))?.get("build")?;
    let builder = build.get("builder").and_then(Json::as_str).unwrap_or_default();
    let path = build.get("options").and_then(|options| options.get("outputPath"));
    let base = path.and_then(|path| path.as_str().or_else(|| path.get("base")?.as_str())).map_or_else(|| format!("dist/{name}"), |base| base.trim_end_matches('/').to_string());
    // The first builder wrote the pages into the folder itself; the one of today puts the part of the browser beside the one of the server.
    if builder.ends_with(":browser") || builder.ends_with(":browser-esbuild") {
        return Some(base);
    }
    match path.and_then(|path| path.get("browser")).and_then(Json::as_str) {
        Some("") => Some(base),
        Some(browser) => Some(format!("{base}/{browser}")),
        None => Some(format!("{base}/browser")),
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// The whole folder
// ---------------------------------------------------------------------------------------------------------------------------------------

fn project(tree: &Tree, dir: &str, framework: Framework, package: &Package) -> Project {
    let script = match package {
        Package::There(json) => has_build_script(json),
        Package::Missing | Package::Broken => BuildScript::Missing,
    };
    Project { framework, version: version_of(tree, dir, framework, package), folder: dir.to_string(), output: output_of(tree, dir, framework, package), script }
}

/// The project that a person names: the framework is theirs to say, and the files give the version and the folder of the pages.
#[must_use]
pub fn named(tree: &Tree, framework: Framework) -> Project {
    project(tree, "", framework, &package_of(tree, ""))
}

/// The folders below the named one that are asked, by their depth and name; `None` when there are too many.
fn folders_below(tree: &Tree) -> Option<Vec<&str>> {
    let mut dirs: Vec<&str> = Vec::new();
    for file in &tree.files {
        let mut at = treewalk::parent(&file.path);
        while !at.is_empty() {
            if at.matches('/').count() < DEEPEST && !at.split('/').any(|part| NOT_ASKED.contains(&part)) {
                dirs.push(at);
            }
            at = treewalk::parent(at);
        }
    }
    dirs.sort_unstable_by_key(|dir| (dir.matches('/').count(), *dir));
    dirs.dedup();
    (dirs.len() <= MOST_FOLDERS).then_some(dirs)
}

/// Whether a page is still a template: the settings of a page before its text, or a command of a template language in it.
fn is_template(page: &str) -> bool {
    let page = page.trim_start_matches('\u{feff}');
    page.starts_with("---\n") || page.starts_with("---\r\n") || page.starts_with("+++\n") || page.contains("{%") || page.contains("{{")
}

/// A folder of pages without a tool.
fn plain_pages(tree: &Tree, package: &Package) -> Recognised {
    if matches!(package, Package::There(json) if has_build_script(json) == BuildScript::There) {
        return Recognised::None(Why::OtherJavaScript);
    }
    let starts: Vec<&str> = if tree.has("index.html") { vec![""] } else { PLAIN_FOLDERS.iter().copied().filter(|dir| tree.has(&format!("{dir}/index.html"))).collect() };
    let page = |dir: &str| Project { framework: Framework::StaticHtml, version: Version::Unsaid, folder: dir.to_string(), output: Output::Built(if dir.is_empty() { ".".to_string() } else { dir.to_string() }), script: BuildScript::Missing };
    match starts.as_slice() {
        [] if tree.files.iter().any(|file| file.path.ends_with(".html")) => Recognised::None(Why::NoStartPage),
        [] if matches!(package, Package::There(_)) => Recognised::None(Why::OtherJavaScript),
        [] => Recognised::None(Why::NoSign),
        [dir] => {
            let path = under(dir, "index.html");
            match text_of(tree, &path) {
                Some(text) if is_template(&text) => Recognised::None(Why::Template(path)),
                Some(_) => Recognised::Known(page(dir)),
                None => Recognised::None(Why::Unreadable(path)),
            }
        }
        many => Recognised::Several(many.iter().map(|dir| page(dir)).collect()),
    }
}

/// One project is known, more are a choice. The list is not empty.
fn known_or_several(mut found: Vec<Project>) -> Option<Recognised> {
    found.truncate(MOST_NAMED);
    match found.len() {
        0 => None,
        1 => found.pop().map(Recognised::Known),
        _ => Some(Recognised::Several(found)),
    }
}

/// Which framework the folder is made with.
pub fn recognise(tree: &Tree) -> Recognised {
    if tree.files.is_empty() {
        return Recognised::None(Why::Empty);
    }
    let package = package_of(tree, "");
    let here = signs_in(tree, "", &package).into_iter().map(|framework| project(tree, "", framework, &package)).collect();
    if let Some(found) = known_or_several(here) {
        return found;
    }
    if matches!(package, Package::Broken) {
        return Recognised::None(Why::Unreadable("package.json".to_string()));
    }
    if tree.capped {
        // The walk lists the files of the top first: finished pages say so by their index.html. A folder in it may hold a site that was not seen.
        return match plain_pages(tree, &package) {
            Recognised::Known(site) if site.folder.is_empty() => Recognised::Known(site),
            Recognised::Known(_) | Recognised::Several(_) | Recognised::None(_) => Recognised::None(Why::TooMany),
        };
    }
    let Some(dirs) = folders_below(tree) else { return Recognised::None(Why::TooMany) };
    let mut below = Vec::new();
    let mut broken = None;
    for dir in dirs {
        let package = package_of(tree, dir);
        if matches!(package, Package::Broken) {
            broken.get_or_insert_with(|| under(dir, "package.json"));
        }
        below.extend(signs_in(tree, dir, &package).into_iter().map(|framework| project(tree, dir, framework, &package)));
    }
    let pages = plain_pages(tree, &package);
    if below.is_empty() {
        return match (pages, broken) {
            (Recognised::None(_), Some(path)) => Recognised::None(Why::Unreadable(path)),
            (pages, _) => pages,
        };
    }
    // Finished pages at the top beside the documentation of a tool: two sites, and only the person knows which one is meant.
    if let Recognised::Known(top) = pages {
        if top.folder.is_empty() {
            below.insert(0, top);
        }
    }
    known_or_several(below).unwrap_or(Recognised::None(Why::NoSign))
}

#[cfg(test)]
#[path = "recognise_test.rs"]
mod tests;
