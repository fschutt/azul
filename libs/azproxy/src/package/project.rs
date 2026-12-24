//! The folder of a project that has no `azproxy.json`: what it is, and the `azproxy.json` that is written for it.
//!
//! `azproxy deploy`, `azproxy package` and a job with a deploy key call [`ready`]. The window of AzWorkspace asks [`look`] and hands over what
//! the person chose as `--framework` and `--output`. Nothing of the project is run: its pages have to be finished.

use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{
    framework::{ids, Framework},
    limits::Limits as SdtLimits,
    sitefile,
    sitefill::{self, ProjectFacts},
    sitemeta::{Kind as SiteKind, SiteMeta},
    sitemeta_run::Setup,
    templates::{self, Template},
};
use azul_crypto::Rng;

use super::{
    detect::{self, Framework as Kind},
    hostfiles::{self, HostFile, MAX_FILE_BYTES},
    installs,
    recognise::{named, recognise, Project, Recognised},
    walk::{self, under, walk, Tree, WalkLimits, HARD_WALK, LOOK_WALK},
};
use crate::{
    args::Parsed,
    packager::{failure, rewrite, site_of, SETUP_FILE},
};

/// The program version that an `azproxy.json` is checked against.
const PROGRAM_VERSION: &str = env!("CARGO_PKG_VERSION");
/// The page tree of a finished folder: every file counts.
const PAGES_WALK: WalkLimits = HARD_WALK;

/// Files at the top of a repository that belong to its making. They are no pages when the repository itself is the finished folder.
static NOT_PAGES: [&str; 20] = [
    "README.md",
    "README",
    "LICENSE",
    "LICENSE.md",
    "LICENSE.txt",
    "CHANGELOG.md",
    "Makefile",
    "Dockerfile",
    "bun.lock",
    "bun.lockb",
    "netlify.toml",
    "node_modules",
    "npm-shrinkwrap.json",
    "package-lock.json",
    "package.json",
    "pnpm-lock.yaml",
    "vercel.json",
    "wrangler.json",
    "wrangler.toml",
    "yarn.lock",
];

/// What a folder is, seen from outside.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Look {
    /// Its `azproxy.json` says everything.
    HasSiteFile,
    /// A PHP site; this is its name.
    Php(String),
    Web(Recognised),
}

/// What the person says about the folder. What is not said is read from its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted<'a> {
    /// The command, for the sentences.
    pub verb: &'static str,
    pub host: Option<&'a str>,
    pub framework: Option<Framework>,
    /// The folder of the finished pages, from the named folder; `.` is that folder itself.
    pub output: Option<String>,
}

impl<'a> Wanted<'a> {
    /// Reads `--framework` and `--output`.
    ///
    /// # Errors
    ///
    /// A usage failure for a framework that is not known and for a folder that lies outside of the named one.
    pub fn of(parsed: &'a Parsed, verb: &'static str, host: Option<&'a str>) -> Result<Wanted<'a>, Failure> {
        let framework = match parsed.value("framework") {
            Some(word) => Some(Framework::of_id(word).ok_or_else(|| Failure::usage(format!("{verb}: there is no framework {word:?}. The names: {}", ids().join(", "))))?),
            None => None,
        };
        let output = match parsed.value("output") {
            Some(text) => Some(inside(text).ok_or_else(|| Failure::usage(format!("{verb}: --output {text:?} is no folder inside the project: write it from there, for example --output dist")))?),
            None => None,
        };
        Ok(Wanted { verb, host, framework, output })
    }

    /// The flag that was given and goes with the folder of a project only.
    #[must_use]
    pub fn flag(&self) -> Option<&'static str> {
        match (&self.framework, &self.output) {
            (Some(_), _) => Some("framework"),
            (None, Some(_)) => Some("output"),
            (None, None) => None,
        }
    }
}

/// `text` as a folder below the named one, without `./` and a slash at the end; `None` when it leads out of it.
fn inside(text: &str) -> Option<String> {
    let text = if cfg!(windows) { text.replace('\\', "/") } else { text.to_string() };
    if text.starts_with('/') || text.trim().is_empty() || text.contains(':') || text.chars().any(char::is_control) {
        return None;
    }
    walk::join("", &text).map(shown_folder)
}

fn shown_folder(path: String) -> String {
    if path.is_empty() {
        ".".to_string()
    } else {
        path
    }
}

pub(super) fn refused(code: &'static str, text: String) -> Failure {
    Failure::new(exit::REFUSED, code, text)
}

pub(super) fn tree_of(folder: &Path, limits: WalkLimits) -> Result<Tree, Failure> {
    walk(folder, limits).map_err(|error| Failure::io(&folder.display().to_string(), &error))
}

pub(super) fn look_in(tree: &Tree) -> Look {
    let kind = detect::kind(tree).framework;
    match kind {
        Kind::Packaged => Look::HasSiteFile,
        Kind::Web(found) => Look::Web(found),
        Kind::WordPress | Kind::Laravel { .. } | Kind::Symfony | Kind::Drupal { .. } | Kind::Joomla { .. } | Kind::PhpBb { .. } | Kind::ComposerApp | Kind::RawPhp => Look::Php(kind.name()),
    }
}

/// What the folder is. It reads names and a few settings files, no page and no code.
///
/// # Errors
///
/// An IO failure (74) for a folder that cannot be read.
pub fn look(folder: &Path) -> Result<Look, Failure> {
    if sitefile::present(folder) {
        return Ok(Look::HasSiteFile);
    }
    Ok(look_in(&tree_of(folder, LOOK_WALK)?))
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// Which project, and where its pages lie
// ---------------------------------------------------------------------------------------------------------------------------------------

/// The project that is meant: the one that was recognised, or the one that the person names.
pub(super) fn chosen(tree: &Tree, shown: &str, found: Recognised, wanted: &Wanted<'_>) -> Result<Project, Failure> {
    let list = match (found, wanted.framework) {
        (Recognised::Known(project), _) => vec![project],
        (Recognised::Several(projects), _) => projects,
        (Recognised::None(_), Some(framework)) => return Ok(named(tree, framework)),
        (Recognised::None(why), None) => {
            return Err(refused("project-unknown", format!("what makes the pages of {shown} is not known: {}. Name it and the folder of the finished pages: --framework NAME --output DIR (the names: {})", why.text(), ids().join(", "))));
        }
    };
    let mut fit: Vec<&Project> = list.iter().filter(|project| wanted.framework.is_none_or(|framework| framework == project.framework)).collect();
    if fit.len() > 1 {
        if let Some(output) = &wanted.output {
            fit.retain(|project| project.output.folder() == Some(output.as_str()) || (!project.folder.is_empty() && output.starts_with(&format!("{}/", project.folder))));
        }
    }
    match (fit.as_slice(), wanted.framework) {
        ([one], _) => Ok((*one).clone()),
        ([], Some(framework)) => Ok(named(tree, framework)),
        ([] | [_, _, ..], _) => {
            let choices: Vec<String> = list.iter().map(|project| format!("{} (--framework {}{})", project.text(), project.framework.id(), project.output.folder().map_or_else(String::new, |folder| format!(" --output {folder}")))).collect();
            Err(refused("project-several", format!("{shown} has more than one site. Name the one that is meant: {}", choices.join(", "))))
        }
    }
}

/// Whether the finished pages of `framework` lie in the folder `place` of the project.
#[must_use]
pub fn is_finished(folder: &Path, place: &str, framework: Framework) -> bool {
    framework.start_pages().iter().any(|name| folder.join(place).join(name).is_file())
}

/// A website whose finished pages are not there yet, and what makes them.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct NotBuilt {
    /// The folder of the finished pages, from the folder of the project.
    pub place: String,
    pub by: ToBuild,
}

/// What a person types in the folder of the project.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum ToBuild {
    /// The packages are there, or it needs none.
    One(String),
    /// The packages come first.
    Two { install: String, build: String },
    /// Its files do not say it.
    Unsaid,
}

impl NotBuilt {
    fn of(folder: &Path, place: &str) -> NotBuilt {
        NotBuilt { place: place.to_string(), by: to_build(folder, place) }
    }

    /// The end of a sentence of azproxy.
    fn text(&self) -> String {
        match &self.by {
            ToBuild::One(build) => format!("run {build} there, then try again"),
            ToBuild::Two { install, build } => format!("run {install} and then {build} there, then try again"),
            ToBuild::Unsaid => "make its pages with its own tool, then try again".to_string(),
        }
    }
}

/// What makes the pages of the project in `folder`, whose finished pages have to lie in `place`.
fn to_build(folder: &Path, place: &str) -> ToBuild {
    // drop: a folder that cannot be read has no commands either, and the reader of its azproxy.json says what is wrong with it
    let Ok(tree) = tree_of(folder, LOOK_WALK) else { return ToBuild::Unsaid };
    let Recognised::Known(project) = recognise(&tree) else { return ToBuild::Unsaid };
    let has_sources_apart = project.framework == Framework::Sphinx;
    if !project.folder.is_empty() && !has_sources_apart {
        return ToBuild::Unsaid;
    }
    let sources = if project.folder.is_empty() { "." } else { project.folder.as_str() };
    let Some(build) = project.framework.build_line_to(project.script, sources, place) else { return ToBuild::Unsaid };
    // drop: a project whose packages cannot be read is built by a person who knows how, and the command says what is missing
    let install = installs::read(folder, "", project.framework).ok().and_then(|needs| needs.installs.line());
    match install {
        Some(install) if !folder.join("node_modules").is_dir() => ToBuild::Two { install, build },
        Some(_) | None => ToBuild::One(build),
    }
}

/// The website of a folder with an `azproxy.json` whose finished pages nobody made yet; `None` when their folder has files in it, and for a site that
/// runs on the server or whose pages lie in the folder itself.
///
/// # Errors
///
/// The error of a file that is no `azproxy.json`.
pub fn not_built(folder: &Path, limits: &SdtLimits) -> Result<Option<NotBuilt>, Failure> {
    let meta = site_of(folder, limits)?.meta;
    let Some(place) = walk::join("", &meta.package.root).filter(|place| !place.is_empty() && meta.site.kind == SiteKind::Static) else { return Ok(None) };
    let has_files = fs::read_dir(folder.join(&place)).is_ok_and(|mut entries| entries.next().is_some());
    Ok((!has_files).then(|| NotBuilt::of(folder, &place)))
}

/// What makes the pages of a project without an `azproxy.json`, whose finished pages have to lie in `place`.
pub fn how_to_build(folder: &Path, place: &str) -> NotBuilt {
    NotBuilt::of(folder, place)
}

/// The folder of the finished pages, whether they are there or not.
pub(super) fn place_of(shown: &str, project: &Project, wanted: &Wanted<'_>) -> Result<String, Failure> {
    let said = wanted.output.clone().or_else(|| project.output.folder().map(str::to_string));
    said.ok_or_else(|| refused("project-output", format!("{shown} is {}, and its files do not say where the finished pages lie. Name the folder: --output DIR", project.text())))
}

/// The folder of the finished pages, which are there.
fn finished(folder: &Path, shown: &str, project: &Project, wanted: &Wanted<'_>) -> Result<String, Failure> {
    let name = project.text();
    let place = place_of(shown, project, wanted)?;
    if is_finished(folder, &place, project.framework) {
        return Ok(place);
    }
    let build = match project.framework.build_line(project.script) {
        Some(line) if project.folder.is_empty() => format!("Build the site first ({line}), or name"),
        Some(line) => format!("Build the site first ({line} in {}), or name", project.folder),
        None => "Name".to_string(),
    };
    Err(refused("project-not-built", format!("{shown} is {name}, and {place} has no {}. {build} the folder of the finished pages: --output DIR", project.framework.start_pages().join(" or "))))
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// The files of the finished folder
// ---------------------------------------------------------------------------------------------------------------------------------------

/// What lies in the project for another host and does not go into the package.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Aside {
    /// Code that the other host runs.
    Code(String),
    /// A settings file with rules for addresses or headers.
    Settings(String),
}

impl Aside {
    fn text(&self) -> String {
        match self {
            Aside::Code(path) => format!("{path} is code that runs at another host. It is not in the package and does not run here"),
            Aside::Settings(path) => format!("{path} has rules for addresses or headers. They are not used: write them into azproxy.json"),
        }
    }
}

/// What lies in the folder of the project for another host. `place` is the finished folder.
fn asides(tree: &Tree, project: &Project, place: &str) -> Vec<Aside> {
    let mut found = Vec::new();
    let worker = if place == "." { "_worker.js".to_string() } else { format!("{place}/_worker.js") };
    if tree.root.join(&worker).exists() {
        found.push(Aside::Code(worker));
    }
    for name in ["functions", "netlify/functions"] {
        let path = under(&project.folder, name);
        if is_code(tree, &path) {
            found.push(Aside::Code(path));
        }
    }
    let rules: [(&str, &[&str]); 2] = [("netlify.toml", &["[[redirects]]", "[[headers]]"]), ("vercel.json", &["\"redirects\"", "\"rewrites\"", "\"headers\""])];
    for (name, marks) in rules {
        let path = under(&project.folder, name);
        let text = tree.has(&path).then(|| tree.read(&path)).flatten().map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        if text.is_some_and(|text| marks.iter().any(|mark| text.contains(mark))) {
            found.push(Aside::Settings(path));
        }
    }
    found
}

/// Whether the folder holds scripts and no page: the functions of a host, and not the chapter "functions" of a handbook.
fn is_code(tree: &Tree, dir: &str) -> bool {
    let start = format!("{dir}/");
    let ends = |endings: &[&str]| tree.starting(&start).any(|file| endings.iter().any(|ending| file.path.ends_with(ending)));
    ends(&[".js", ".ts", ".mjs", ".mts", ".tsx", ".jsx"]) && !ends(&[".html", ".htm"])
}

/// What the two files of rules say, and what of the folder is no page.
struct HostFiles {
    redirects: Option<String>,
    headers: Option<String>,
    /// The HTML files, from the top of the finished folder with a slash.
    pages: Vec<String>,
    exclude: Vec<String>,
    /// More than one file of a name: which one the tool takes is not known.
    several: Vec<Aside>,
}

/// Reads them from the finished folder.
fn of_the_finished(tree: &Tree, place: &str) -> Result<HostFiles, Failure> {
    let dir = tree.root.join(place);
    let pages = tree_of(&dir, PAGES_WALK)?.files.into_iter().filter(|file| is_page(&file.path)).map(|file| format!("/{}", file.path)).collect();
    Ok(HostFiles { redirects: host_file(&dir, HostFile::Redirects)?, headers: host_file(&dir, HostFile::Headers)?, pages, exclude: left_out(tree, place)?, several: Vec::new() })
}

/// Reads them from the folder that the tool copies as it is (`public`, `static`): the project is not built yet.
fn of_the_sources(tree: &Tree, project: &Project, place: &str) -> Result<HostFiles, Failure> {
    let mut found = HostFiles { redirects: None, headers: None, pages: Vec::new(), exclude: Vec::new(), several: Vec::new() };
    let below = |path: &str, dir: &str| dir.is_empty() || dir == "." || path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'));
    for file in [HostFile::Redirects, HostFile::Headers] {
        let of_the_name = |path: &str| path.rsplit('/').next() == Some(file.name()) && below(path, &project.folder) && (place == "." || !below(path, place));
        let paths: Vec<&str> = tree.files.iter().map(|walked| walked.path.as_str()).filter(|path| of_the_name(path)).collect();
        if !paths.is_empty() {
            found.exclude.push(format!("/{}", file.name()));
        }
        let [path] = paths.as_slice() else {
            found.several.extend(paths.iter().map(|path| Aside::Settings((*path).to_string())));
            continue;
        };
        let dir = walk::parent(path);
        let start = if dir.is_empty() { String::new() } else { format!("{dir}/") };
        found.pages.extend(tree.starting(&start).filter(|walked| is_page(&walked.path)).map(|walked| format!("/{}", &walked.path[start.len()..])));
        let text = host_file(&tree.root.join(dir), file)?;
        match file {
            HostFile::Redirects => found.redirects = text,
            HostFile::Headers => found.headers = text,
        }
    }
    found.pages.sort();
    found.pages.dedup();
    found.exclude.sort();
    Ok(found)
}

fn is_page(path: &str) -> bool {
    path.ends_with(".html") || path.ends_with(".htm")
}

/// What of the finished folder is no page.
fn left_out(tree: &Tree, place: &str) -> Result<Vec<String>, Failure> {
    let dir = tree.root.join(place);
    let mut names: Vec<String> = Vec::new();
    for item in fs::read_dir(&dir).map_err(|error| Failure::io(&dir.display().to_string(), &error))? {
        let item = item.map_err(|error| Failure::io(&dir.display().to_string(), &error))?;
        // A name that is not UTF-8 is refused by the packager, with its folder.
        let Ok(name) = item.file_name().into_string() else { continue };
        let of_a_host = ["_redirects", "_headers", "_routes.json", "_worker.js"].contains(&name.as_str());
        let of_the_making = place == "." && (NOT_PAGES.contains(&name.as_str()) || (name.starts_with('.') && name != ".well-known") || (name == "functions" && is_code(tree, &name)));
        // A star or a colon would make another pattern of the name.
        if (of_a_host || of_the_making) && !name.contains(['*', ':']) {
            names.push(format!("/{name}"));
        }
    }
    names.sort();
    Ok(names)
}

/// The text of `_redirects` or `_headers`; `None` when the folder has none.
fn host_file(dir: &Path, file: HostFile) -> Result<Option<String>, Failure> {
    let path = dir.join(file.name());
    let failed = |error: io::Error| Failure::io(&path.display().to_string(), &error);
    match fs::metadata(&path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(failed(error)),
    }
    let mut bytes = Vec::new();
    // One byte more than the reader takes, so that it says what is left out.
    fs::File::open(&path).map_err(failed)?.take(MAX_FILE_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(failed)?;
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// How many rules the template has: they count toward the most that a site can have.
fn rules_of(template: &Template) -> Result<usize, Failure> {
    let Some(file) = template.files.iter().find(|file| file.path == sitefile::FILE) else { return Ok(0) };
    let site = sitefile::parse(&templates::fill(file.text, "site", "site"), PROGRAM_VERSION).map_err(|error| failure(&error))?;
    Ok(site.meta.redirects.len() + site.meta.rewrites.len())
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// The azproxy.json
// ---------------------------------------------------------------------------------------------------------------------------------------

/// Whether the `azproxy.json` of the folder names no address but the example of its template.
///
/// # Errors
///
/// The error of a file that is no `azproxy.json`.
pub fn is_unnamed(folder: &Path, limits: &SdtLimits) -> Result<bool, Failure> {
    let hosts = site_of(folder, limits)?.meta.site.hosts;
    Ok(!hosts.is_empty() && hosts.iter().all(|host| templates::is_example(host)))
}

/// The site gets the address of `--site` when it has none but the example of its template.
fn give_host(folder: &Path, wanted: &Wanted<'_>, limits: &SdtLimits, err: &mut dyn Write) -> Result<(), Failure> {
    let Some(host) = wanted.host.filter(|host| !templates::is_example(host)) else { return Ok(()) };
    if !is_unnamed(folder, limits)? {
        return Ok(());
    }
    if !crate::store::valid_site_name(host) {
        return Err(no_host_name(host));
    }
    rewrite(folder, limits, err, |base| sitefill::hosted(base, host, PROGRAM_VERSION))?;
    let _ = writeln!(err, "azproxy: site.hosts of {} is {host} now, it was the example of the template", folder.join(sitefile::FILE).display());
    Ok(())
}

/// The site of the folder is the one at `host` from now on, whatever address its `azproxy.json` had. The file stays as it is when it names that
/// host already.
///
/// # Errors
///
/// (64) for a `host` that is no host name, the error of a file that is no `azproxy.json`, (74) for one that cannot be written.
pub fn set_host(folder: &Path, host: &str, limits: &SdtLimits) -> Result<(), Failure> {
    if !crate::store::valid_site_name(host) {
        return Err(no_host_name(host));
    }
    if site_of(folder, limits)?.meta.site.hosts.iter().any(|named| named == host) {
        return Ok(());
    }
    // drop: the notes of the writer are about a file of before, which a folder of today does not have
    rewrite(folder, limits, &mut io::sink(), |base| sitefill::hosted(base, host, PROGRAM_VERSION))
}

/// What the `azproxy.json` of a folder says to whoever makes a page for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Says {
    /// Its first address; `None` while it has only the example of its template.
    pub host: Option<String>,
    /// A WordPress that is set up once, on the servers: what its `setup.json` says already.
    pub setup: Option<SetupValues>,
}

/// The values of a setup that a person looks at before it runs. Empty: the folder does not say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupValues {
    pub title: String,
    pub language: String,
}

/// The largest `setup.json` that is read.
const MAX_SETUP: u64 = 64 * 1024;

/// Reads what the folder says.
///
/// # Errors
///
/// The error of a file that is no `azproxy.json`.
pub fn says(folder: &Path, limits: &SdtLimits) -> Result<Says, Failure> {
    let meta = site_of(folder, limits)?.meta;
    let is_wordpress = folder.join(&meta.package.root).join("wp-login.php").is_file();
    let has_setup = meta.run.as_ref().is_some_and(|run| run.setup.is_some());
    let host = named_hosts(&meta).next();
    Ok(Says { host, setup: (is_wordpress && has_setup).then(|| values_of(folder)) })
}

/// The addresses that `site.hosts` names, without the example of the template.
fn named_hosts(meta: &SiteMeta) -> impl Iterator<Item = String> + '_ {
    meta.site.hosts.iter().filter(|host| !templates::is_example(host)).cloned()
}

/// The addresses of the site in `folder`; none while it has only the example of its template.
///
/// # Errors
///
/// The error of a file that is no `azproxy.json`.
pub fn hosts(folder: &Path, limits: &SdtLimits) -> Result<Vec<String>, Failure> {
    Ok(named_hosts(&site_of(folder, limits)?.meta).collect())
}

/// The `setup.json` of `folder`; `None` when it has none.
///
/// # Errors
///
/// (74) for a file that cannot be read, is no plain file or is larger than 64 KB.
pub fn setup_text(folder: &Path) -> Result<Option<Vec<u8>>, Failure> {
    let path = folder.join(SETUP_FILE);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Ok(_) | Err(_) => azlin_sdt::source::read_plain_file(&path, None, MAX_SETUP).map(Some).map_err(|error| failure(&error)),
    }
}

/// The setup step of the site in `folder`; `None` when it has none.
///
/// # Errors
///
/// The error of a file that is no `azproxy.json`.
pub fn setup_step(folder: &Path, limits: &SdtLimits) -> Result<Option<Setup>, Failure> {
    Ok(site_of(folder, limits)?.meta.run.and_then(|run| run.setup))
}

/// The values in the `setup.json` of `folder`. A file that is missing or broken says nothing: the person types them.
fn values_of(folder: &Path) -> SetupValues {
    let bytes = setup_text(folder).ok().flatten().unwrap_or_default();
    // drop: the form shows the empty fields, the person fills them in, and the site is made of what is typed
    let values: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let text = |key: &str| values.get(key).and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
    SetupValues { title: text("title"), language: text("language") }
}

fn no_host_name(host: &str) -> Failure {
    Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)"))
}

/// A folder whose `azproxy.json` is there: it decides, and a folder that the person names has to be the one in it.
pub(super) fn has_site_file(folder: &Path, wanted: &Wanted<'_>, limits: &SdtLimits, err: &mut dyn Write) -> Result<(), Failure> {
    let site = site_of(folder, limits)?;
    let root = walk::join("", &site.meta.package.root).map(shown_folder);
    if let Some(output) = wanted.output.as_ref().filter(|output| root.as_ref() != Some(*output)) {
        return Err(refused("project-output", format!("{}: the folder of the pages is {} in azproxy.json, and --output says {output}: change package.root there", folder.display(), site.meta.package.root)));
    }
    for file in [HostFile::Redirects, HostFile::Headers] {
        let path = under(root.as_deref().filter(|root| *root != ".").unwrap_or_default(), file.name());
        if folder.join(&path).is_file() {
            let _ = writeln!(err, "azproxy: {path} is not read: the rules of the site are in azproxy.json");
        }
    }
    Ok(())
}

/// Makes the folder ready to be packaged: one without an `azproxy.json` gets it, made of the template of its framework and of the rules in its
/// `_redirects` and `_headers`. One that was made of a template and has no address yet gets the wanted one. `err` says what was recognised, and each line of the two files that has no equal here.
///
/// # Errors
///
/// A refusal (2) for a folder that is not recognised, holds several sites, is not built or is a PHP site; a usage failure (64) without a host; an
/// IO failure (74).
pub fn ready(folder: &Path, wanted: &Wanted<'_>, limits: &SdtLimits, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<(), Failure> {
    let shown = folder.display().to_string();
    if sitefile::present(folder) {
        has_site_file(folder, wanted, limits, err)?;
        if let Some(not) = not_built(folder, limits)? {
            return Err(refused("project-not-built", format!("{shown} is not built yet, its azproxy.json says that the pages lie in {}: {}", not.place, not.text())));
        }
        return give_host(folder, wanted, limits, err);
    }
    let tree = tree_of(folder, LOOK_WALK)?;
    let found = match look_in(&tree) {
        Look::HasSiteFile => return has_site_file(folder, wanted, limits, err),
        Look::Php(name) => {
            return Err(refused("project-php", format!("{shown} is {name} and has no azproxy.json: azproxy package {shown} FILE.sdt --site HOST makes the file of a PHP site, and azproxy deploy FILE.sdt puts it on the servers")));
        }
        Look::Web(found) => found,
    };
    let project = chosen(&tree, &shown, found, wanted)?;
    let host = new_host(&shown, &project, wanted)?;
    let place = finished(folder, &shown, &project, wanted)?;
    write_file(&tree, &project, host, &place, rng, err)
}

/// The host of a project whose `azproxy.json` is about to be written; a framework that has no template is refused before it.
pub(super) fn new_host<'a>(shown: &str, project: &Project, wanted: &Wanted<'a>) -> Result<&'a str, Failure> {
    let name = project.text();
    template_of(shown, project)?;
    let host = wanted.host.ok_or_else(|| Failure::usage(format!("{}: {shown} is {name} and has no azproxy.json: name the host of the site with --site HOST, and azproxy writes one", wanted.verb)))?;
    if !crate::store::valid_site_name(host) {
        return Err(no_host_name(host));
    }
    Ok(host)
}

fn template_of(shown: &str, project: &Project) -> Result<&'static Template, Failure> {
    project.framework.template().ok_or_else(|| refused("project-no-template", format!("{shown} is {}, and azproxy cannot serve it as it is yet. A folder of finished pages goes with --framework static --output DIR", project.text())))
}

/// Writes the `azproxy.json` of a project whose pages lie in `place`, or will once it is built.
pub(super) fn write_file(tree: &Tree, project: &Project, host: &str, place: &str, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<(), Failure> {
    let folder = tree.root.as_path();
    let template = template_of(&folder.display().to_string(), project)?;
    let mut files = if is_finished(folder, place, project.framework) { of_the_finished(tree, place)? } else { of_the_sources(tree, project, place)? };
    // the history of the project and its workflow are no pages, also when they come after this file
    if place == "." {
        files.exclude.extend(["/.git", "/.github"].map(str::to_string));
        files.exclude.sort();
        files.exclude.dedup();
    }
    let rules = hostfiles::read(files.redirects.as_deref(), files.headers.as_deref(), host, &files.pages, rules_of(template)?);
    let facts = ProjectFacts { name: host, host, root: place, exclude: &files.exclude, not_found: rules.not_found.as_deref(), redirects: &rules.redirects, rewrites: &rules.rewrites, headers: &rules.headers };
    let text = sitefill::of_project(template, &facts, PROGRAM_VERSION).map_err(|error| failure(&error))?;
    let path = sitefile::keep(folder, &text, rng).map_err(|error| failure(&error))?;
    let _ = writeln!(err, "azproxy: {} is new: {}, the pages are in {place}", path.display(), project.text());
    for left in &rules.left {
        let _ = writeln!(err, "azproxy: {}", left.text());
    }
    for aside in files.several.iter().chain(&asides(tree, project, place)) {
        let _ = writeln!(err, "azproxy: {}", aside.text());
    }
    Ok(())
}

#[cfg(test)]
#[path = "project_test.rs"]
mod tests;
