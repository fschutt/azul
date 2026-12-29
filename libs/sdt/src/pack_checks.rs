//! The checks of `azproxy package` that need the files of the folder next to `sdt.toml` (design section 3, checks 9, 12, 15, 17, 18, 19,
//! 20, 22 and 23, and the checks of the kinds of app that the template files ask for). Each refusal is one sentence that names the file,
//! the key and the way out, and each check that is only a warning goes into the list of warnings that `azproxy package` prints.

use std::{
    borrow::Cow,
    collections::{BTreeSet, HashSet},
    path::Path,
};

use crate::{
    app,
    error::{Result, SdtError},
    hashed::{self, keep, Keep},
    pack_walk::{is_allowed, Walked},
    path::{content_type, is_page, names_file, secret_name, SecretName},
    pattern::{expand, Pattern},
    sitemeta::{Hashed, Kind, Rewrite, SiteMeta, Source},
    sitemeta_run::{MountSource, Program},
    source::{read_plain_file, read_plain_prefix},
};

/// The most bytes of a file that are read for the scans of its content.
pub const SCAN_BYTES: u64 = 1024 * 1024;
/// The most warnings of one kind that are listed one by one.
pub const WARNINGS_LISTED: usize = 20;

/// The paths of the site, as a set to ask.
#[derive(Debug)]
pub struct Tree {
    paths: Vec<String>,
    set: HashSet<String>,
    dirs: HashSet<String>,
}

impl Tree {
    /// The tree of the files the walk found (sorted by path).
    #[must_use]
    pub fn new(files: &[Walked]) -> Tree {
        let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
        let set: HashSet<String> = paths.iter().cloned().collect();
        let mut dirs: HashSet<String> = HashSet::new();
        for path in &paths {
            let mut dir = crate::path::folder(path);
            while !dir.is_empty() {
                if !dirs.insert(dir.to_string()) {
                    break;
                }
                dir = crate::path::folder(dir);
            }
        }
        Tree { paths, set, dirs }
    }

    #[must_use]
    pub fn files(&self) -> &[String] {
        &self.paths
    }

    /// Whether `path` (`/a/b.html`) is a file of the site.
    #[must_use]
    pub fn has_file(&self, path: &str) -> bool {
        self.set.contains(path)
    }

    /// Whether `dir` (`/a/b`, or the empty text for the root) holds a file somewhere below it.
    #[must_use]
    pub fn has_dir(&self, dir: &str) -> bool {
        let dir = dir.trim_end_matches('/');
        if dir.is_empty() {
            return !self.paths.is_empty();
        }
        self.dirs.contains(dir)
    }

    /// Whether one of the files directly in `dir` ends in `.php`.
    #[must_use]
    pub fn dir_has_php(&self, dir: &str) -> bool {
        let dir = dir.trim_end_matches('/');
        self.paths.iter().any(|path| path.ends_with(".php") && crate::path::folder(path) == dir)
    }

    /// Whether `dir` holds one of the index files `names`.
    #[must_use]
    pub fn dir_has_index(&self, dir: &str, names: &[String]) -> bool {
        let dir = dir.trim_end_matches('/');
        names.iter().any(|name| self.has_file(&format!("{dir}/{name}")))
    }
}

/// What the checks read.
pub struct Ctx<'a> {
    pub meta: &'a SiteMeta,
    pub tree: &'a Tree,
    pub files: &'a [Walked],
    /// `.` or the folder inside FOLDER that holds the site.
    pub root: &'a str,
    /// The absolute path of that folder, for the check that no file holds it.
    pub root_abs: &'a str,
    pub allow: &'a [String],
}

impl Ctx<'_> {
    /// A path of the site as the person knows it: from the folder they gave (`dist/index.html`).
    #[must_use]
    pub fn shown(&self, path: &str) -> String {
        let rest = path.trim_start_matches('/');
        if self.root == "." {
            rest.to_string()
        } else {
            format!("{}/{rest}", self.root)
        }
    }
}

fn refuse(code: &'static str, detail: impl Into<String>) -> SdtError {
    SdtError::input(code, detail)
}

/// Checks 9, 15, 18, 19 and 20, and the checks of the kinds of app: what the site must hold.
///
/// # Errors
///
/// `sdt-pack-index`, `sdt-pack-file`, `sdt-pack-tree`: one sentence with the file, the key and the way out.
pub fn check_site(ctx: &Ctx<'_>) -> Result<()> {
    check_pages(ctx)?;
    match ctx.meta.site.kind {
        Kind::Static => check_static(ctx),
        Kind::Wasix => check_wasix(ctx),
        Kind::ClientRun => check_client(ctx),
    }
}

fn check_pages(ctx: &Ctx<'_>) -> Result<()> {
    let routes = &ctx.meta.routes;
    let pages = [
        ("not_found", Some(&routes.not_found).filter(|path| path.as_str() != "/404.html")),
        ("error_403", routes.error_403.as_ref()),
        ("error_500", routes.error_500.as_ref()),
        ("error_503", routes.error_503.as_ref()),
    ];
    if routes.in_folder(&routes.not_found) {
        return Err(refuse("sdt-pack-file", format!("sdt.toml [routes] not_found: {} lies in the folder of the files for the browser, and an address without a file goes to the app: leave not_found out", ctx.shown(&routes.not_found))));
    }
    for (key, path) in pages {
        if let Some(path) = path {
            if !ctx.tree.has_file(path) {
                return Err(refuse("sdt-pack-file", format!("sdt.toml [routes] {key}: {path} is not in the folder (it would be {}): add the file, or change {key}", ctx.shown(path))));
            }
        }
    }
    Ok(())
}

fn index_folders(ctx: &Ctx<'_>) -> Vec<String> {
    let names = &ctx.meta.routes.index;
    let mut found: BTreeSet<(usize, String)> = BTreeSet::new();
    for path in ctx.tree.files() {
        let name = path.rsplit('/').next().unwrap_or(path);
        if names.iter().any(|index| index == name) {
            let dir = crate::path::folder(path).to_string();
            found.insert((dir.matches('/').count(), dir));
        }
    }
    found.into_iter().take(3).map(|(_, dir)| ctx.shown(&dir)).collect()
}

fn root_label(ctx: &Ctx<'_>) -> String {
    if ctx.root == "." {
        "the folder".to_string()
    } else {
        format!("root {:?}", ctx.root)
    }
}

fn check_static(ctx: &Ctx<'_>) -> Result<()> {
    let meta = ctx.meta;
    let names = &meta.routes.index;
    let sends_root_away = meta.redirects.iter().any(|rule| rule.from == "/") || meta.rewrites.iter().any(|rule| rule.from == "/");
    if !ctx.tree.dir_has_index("", names) && !sends_root_away {
        let first = names.first().map_or("index.html", String::as_str);
        let near = index_folders(ctx);
        let tail = if near.is_empty() {
            "and no folder under it has one: build the site first, then package again".to_string()
        } else {
            format!("the folders that have one: {} (set root to it)", near.join(", "))
        };
        return Err(refuse("sdt-pack-index", format!("{} has no {first}; {tail}", root_label(ctx))));
    }
    for (at, rule) in meta.rewrites.iter().enumerate() {
        match target_of(ctx, rule) {
            Target::There | Target::ByRequest => {}
            Target::Missing => {
                // Rules for the same paths are a choice: the proxy takes the first whose target is there, so one that is there is enough (a
                // build writes /index.csr.html or not, by its settings).
                let choice = meta.rewrites.iter().any(|other| other.from == rule.from && other.only_if_missing == rule.only_if_missing && target_of(ctx, other) == Target::There);
                if !choice {
                    return Err(refuse("sdt-pack-file", format!("sdt.toml [[rewrite]] {}: the target {} is not in the folder (it would be {}): add the file, or change to", at + 1, rule.to, ctx.shown(&rule.to))));
                }
            }
        }
    }
    if let Some(health) = &meta.health {
        if !resolves(ctx, &health.path) {
            return Err(refuse("sdt-pack-file", format!("sdt.toml [health] path: {} names no file and no route of this site: write the path of a page that exists", health.path)));
        }
    }
    Ok(())
}

/// What the folder says about the target of a rewrite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    There,
    Missing,
    /// It has a star or a `:name`, so each request names another file.
    ByRequest,
}

fn target_of(ctx: &Ctx<'_>, rule: &Rewrite) -> Target {
    if rule.to.contains(['*', ':']) {
        Target::ByRequest
    } else if is_there(ctx, &rule.to) {
        Target::There
    } else {
        Target::Missing
    }
}

/// Whether `path` is a file of the site or a folder with an index.
fn is_there(ctx: &Ctx<'_>, path: &str) -> bool {
    ctx.tree.has_file(path) || ctx.tree.dir_has_index(path, &ctx.meta.routes.index)
}

/// The addresses of the files of the site.
fn addresses<'a>(ctx: &'a Ctx<'a>) -> impl Iterator<Item = Cow<'a, str>> + 'a {
    ctx.tree.files().iter().map(|path| ctx.meta.routes.address_of(path))
}

/// Whether a request for `path` finds something: a file, the index of a folder, a redirect, or a rewrite whose target is there.
fn resolves(ctx: &Ctx<'_>, path: &str) -> bool {
    let meta = ctx.meta;
    if is_there(ctx, path) {
        return true;
    }
    let captures = |from: &str| Pattern::parse(from).ok().and_then(|pattern| pattern.matches(path));
    let is_file = names_file(path, &meta.types);
    let answers = |rule: &Rewrite, to: &str| {
        // The star of `*.html` holds the first slash of the path as well: `/*` is `//about` then, and the proxy reads that as `/about`.
        let to = format!("/{}", to.trim_start_matches('/'));
        // The name of a file that is not there never gets a page; a folder answers with its index, which is one.
        let page = !ctx.tree.has_file(&to) || is_page(&type_of(meta, &to));
        is_there(ctx, &to) && !(rule.only_if_missing && is_file && page)
    };
    if meta.redirects.iter().any(|rule| captures(&rule.from).is_some()) || meta.rewrites.iter().any(|rule| captures(&rule.from).is_some_and(|found| answers(rule, &expand(&rule.to, &found)))) {
        return true;
    }
    meta.routes.statics.iter().any(|route| matches!(route.from, Source::Mount(_)) && path.starts_with(&route.prefix))
}

fn tree_arg(guest: &str, workdir: &str, arg: &str, is_dir_arg: bool) -> Option<String> {
    let guest = guest.trim_end_matches('/');
    let full = if is_dir_arg && !arg.starts_with('/') { format!("{}/{arg}", workdir.trim_end_matches('/')) } else { arg.to_string() };
    if full == guest {
        return Some(String::new());
    }
    full.strip_prefix(&format!("{guest}/")).map(|rest| format!("/{}", rest.trim_end_matches('/')))
}

/// The program of a site is no file of a folder that the proxy gives to everybody.
fn code_outside(ctx: &Ctx<'_>, label: &str, path: &str) -> Result<()> {
    if ctx.tree.has_file(path) && ctx.meta.routes.in_folder(path) {
        return Err(refuse(
            "sdt-pack-file",
            format!("sdt.toml {label}: {} lies in a folder that [routes] static gives to everybody: name the folder with the files for the browser only (example: from = \"folder:build/client\")", ctx.shown(path)),
        ));
    }
    Ok(())
}

/// The code that the word `path` of a command leads to: a script, a script without its ending, or the start of a folder of scripts. Of PHP nothing is
/// asked, because the proxy never gives a file of it.
fn code_at(ctx: &Ctx<'_>, path: &str) -> Option<String> {
    static ENDINGS: [&str; 7] = [".js", ".mjs", ".cjs", ".ts", ".mts", ".cts", ".py"];
    static STARTS: [&str; 5] = ["/index.js", "/index.mjs", "/index.cjs", "/package.json", "/__main__.py"];
    if ctx.tree.has_file(path) {
        return ENDINGS.iter().any(|ending| path.ends_with(ending)).then(|| path.to_string());
    }
    ENDINGS.iter().chain(&STARTS).map(|rest| format!("{path}{rest}")).find(|path| ctx.tree.has_file(path))
}

/// The program that a command starts lies in no folder for everybody, nor does what a flag loads before it (`node --import ./trace.mjs build`). The
/// words behind the program are its own, and data.
fn check_program(ctx: &Ctx<'_>, guest: &str, workdir: &str, label: &str, command: &[String]) -> Result<()> {
    static LOADS: [&str; 4] = ["-r", "--require", "--import", "--experimental-loader"];
    for (at, word) in command.iter().enumerate().skip(1) {
        let Some(code) = tree_arg(guest, workdir, word.trim_start_matches("./"), true).and_then(|inside| code_at(ctx, &inside)) else { continue };
        code_outside(ctx, label, &code)?;
        if !LOADS.contains(&command[at - 1].as_str()) {
            break;
        }
    }
    Ok(())
}

fn check_wasix(ctx: &Ctx<'_>) -> Result<()> {
    let meta = ctx.meta;
    let Some(run) = &meta.run else {
        return Err(refuse("sdt-toml-kind", "sdt.toml: kind = \"wasix\" needs a [run] table with a command (example: azproxy template init php)"));
    };
    if let Program::Module(module) = &run.program {
        let path = module.strip_prefix("files").unwrap_or(module);
        code_outside(ctx, "[run] module", path)?;
        if !ctx.tree.has_file(path) {
            return Err(refuse("sdt-pack-file", format!("sdt.toml [run] module: {module} is not in the folder (it would be {}): add the program, or change module", ctx.shown(path))));
        }
    }
    check_apps(ctx)?;
    let guest = run.mounts.iter().find(|mount| mount.source == MountSource::Tree).map(|mount| mount.guest.clone());
    let docroot = guest.as_deref().and_then(|guest| {
        run.command.iter().position(|word| word == "-t").and_then(|at| run.command.get(at + 1)).and_then(|dir| tree_arg(guest, &run.workdir, dir, true))
    });
    if let Some(guest) = &guest {
        let mut commands: Vec<(String, &Vec<String>)> = vec![("[run] command".to_string(), &run.command)];
        commands.extend(run.jobs.iter().map(|job| (format!("[[run.job]] {} command", job.name), &job.command)));
        commands.extend(run.setup.iter().map(|setup| ("[run.setup] command".to_string(), &setup.command)));
        for (label, command) in commands {
            check_program(ctx, guest, &run.workdir, &label, command)?;
            for word in command.iter().skip(1) {
                if let Some(inside) = tree_arg(guest, &run.workdir, word, false) {
                    if !inside.is_empty() && !ctx.tree.has_file(&inside) && !ctx.tree.has_dir(&inside) {
                        return Err(refuse(
                            "sdt-pack-file",
                            format!("sdt.toml {label}: {word} is not in the folder (the tree is mounted at {guest}, so it would be {}): add the file, or write the path of one that exists", ctx.shown(&inside)),
                        ));
                    }
                }
            }
        }
    }
    if let Some(dir) = &docroot {
        if !ctx.tree.dir_has_php(dir) {
            return Err(refuse("sdt-pack-file", format!("sdt.toml [run] command: the folder after -t ({}) holds no .php file: put the app into {} first", if dir.is_empty() { "/" } else { dir }, ctx.shown(dir))));
        }
    }
    for route in &meta.routes.statics {
        if let Source::Folder(folder) = &route.from {
            let inside = format!("/{folder}");
            if !ctx.tree.has_dir(&inside) {
                return Err(refuse(
                    "sdt-pack-file",
                    format!("sdt.toml [routes] static {}: folder:{folder} is not in the folder (it would be {}): build the site first, or write the name of a folder that is there", route.prefix, ctx.shown(&inside)),
                ));
            }
        }
        if let Source::Mount(name) = &route.from {
            let known = run.mounts.iter().any(|mount| matches!(&mount.source, MountSource::Persist { name: kept, .. } if kept == name));
            if !known {
                return Err(refuse("sdt-pack-file", format!("sdt.toml [routes] static {}: mount:{name} names no persist mount: add [[run.mount]] with persist = \"{name}\"", route.prefix)));
            }
            if let Some(file) = ctx.tree.files().iter().find(|path| meta.routes.address_of(path).starts_with(&route.prefix)) {
                // The folder of the prefix in the package: `/public/uploads/` for `/uploads/`, when the files of `public` stand at `/`.
                let address = meta.routes.address_of(file);
                let inside = file.strip_suffix(&address[route.prefix.len()..]).unwrap_or(file);
                return Err(refuse(
                    "sdt-pack-tree",
                    format!("{} lives in the mount {name}, and the folder holds {}: leave {} out with [package] exclude = [\"{inside}*\"]", route.prefix.trim_end_matches('/'), ctx.shown(file), ctx.shown(inside.trim_end_matches('/'))),
                ));
            }
        }
    }
    if let Some(path) = ctx.tree.files().iter().find(|path| path.ends_with(".sqlite") || path.ends_with(".sqlite3")) {
        return Err(refuse("sdt-pack-tree", format!("{} is a database file: a database lives in a persist mount, so leave it out with [package] exclude = [\"*.sqlite\"]", ctx.shown(path))));
    }
    if let (Some(health), Some(dir)) = (&meta.health, &docroot) {
        let last = health.path.rsplit('/').next().unwrap_or("");
        if last.contains('.') {
            let inside = format!("{}{}", dir.trim_end_matches('/'), health.path);
            if !ctx.tree.has_file(&inside) {
                return Err(refuse("sdt-pack-file", format!("sdt.toml [health] path: {} is not in the folder (it would be {}): add the file, or change path", health.path, ctx.shown(&inside))));
            }
        }
    }
    Ok(())
}

static WP_VERSION: &str = "/wp-includes/version.php";

/// The checks that go with the apps the templates make: WordPress (a `wp-config.php`) and Laravel (an `artisan`).
fn check_apps(ctx: &Ctx<'_>) -> Result<()> {
    let tree = ctx.tree;
    if tree.has_file("/wp-config.php") && !tree.has_file(WP_VERSION) {
        return Err(refuse("sdt-pack-file", format!("{} is not in the folder, and {} is: unpack the WordPress release into the folder (the Next lines of azproxy template init wordpress give the download and its checksum)", ctx.shown(WP_VERSION), ctx.shown("/wp-config.php"))));
    }
    if tree.has_file("/artisan") && !tree.has_file("/vendor/autoload.php") {
        let place = if ctx.root == "." { "the folder".to_string() } else { ctx.root.to_string() };
        return Err(refuse("sdt-pack-file", format!("{} is not in the folder: run composer install --no-dev --optimize-autoloader in {place}", ctx.shown("/vendor/autoload.php"))));
    }
    Ok(())
}

fn check_client(ctx: &Ctx<'_>) -> Result<()> {
    let Some(declared) = &ctx.meta.client else {
        return Err(refuse("sdt-toml-kind", "sdt.toml: kind = \"client-run\" needs a [client.app] table with a shell (example: azproxy template init az-app)"));
    };
    if let Some(app) = &declared.app {
        if !ctx.tree.has_file(&app.shell) {
            return Err(refuse("sdt-pack-file", format!("sdt.toml [client.app] shell: {} is not in the folder (it would be {}): add the page, or change shell", app.shell, ctx.shown(&app.shell))));
        }
    }
    for runtime in &declared.runtimes {
        if !ctx.tree.has_file(&runtime.src) {
            return Err(refuse("sdt-pack-file", format!("sdt.toml [[client.runtimes]] {}: src {} is not in the folder (it would be {}): add the file, or change src", runtime.id, runtime.src, ctx.shown(&runtime.src))));
        }
        if runtime.src.to_ascii_lowercase().ends_with(".wasm") {
            let kind = type_of(ctx.meta, &runtime.src);
            if kind != "application/wasm" {
                return Err(refuse("sdt-pack-file", format!("sdt.toml [types]: {} is served as {kind} and a .wasm file is application/wasm: remove the entry for wasm from [types]", runtime.src)));
            }
        }
    }
    app::check_words(declared).map_err(|why| refuse("sdt-pack-file", format!("sdt.toml [client]: {why}")))
}

/// The media type of a path: `[types]` of `sdt.toml` first, then the table of the program.
#[must_use]
pub fn type_of(meta: &SiteMeta, path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    if let Some((stem, extension)) = name.rsplit_once('.') {
        if !stem.is_empty() {
            let extension = extension.to_ascii_lowercase();
            if let Some((_, kind)) = meta.types.iter().find(|(known, _)| *known == extension) {
                return kind.clone();
            }
        }
    }
    content_type(path).to_string()
}

/// A page is never kept for a year, also when the site lists it: a list that names pages is refused, and of a folder that holds pages beside
/// its hashed files the pages are asked for again.
fn check_listed(ctx: &Ctx<'_>, warnings: &mut Vec<String>) -> Result<()> {
    let Hashed::Patterns(patterns) = &ctx.meta.optimize.hashed_names else { return Ok(()) };
    for text in patterns {
        let Ok(pattern) = Pattern::parse(text) else { continue };
        let hits: Vec<Cow<'_, str>> = addresses(ctx).filter(|path| pattern.matches(path).is_some()).collect();
        let pages: Vec<&Cow<'_, str>> = hits.iter().filter(|path| hashed::is_page(path)).collect();
        let Some(first) = pages.first() else { continue };
        if pages.len() == hits.len() {
            return Err(refuse(
                "sdt-pack-cache",
                format!("sdt.toml [optimize] hashed_names: {text} names pages ({first}), and a page changes under its address, so a visitor would keep the old one for a year: take {text} off the list"),
            ));
        }
        warnings.push(format!("sdt.toml [optimize] hashed_names: {text} also hits {} pages ({first} is the first): a page is asked for again at each visit", pages.len()));
    }
    Ok(())
}

/// Checks 17 and 23: what a cache rule says about the files it hits.
///
/// # Errors
///
/// `sdt-pack-cache` for an `immutable` rule over a file whose name does not change with its content, and for a pattern of `hashed_names`
/// that names pages.
pub fn check_cache(ctx: &Ctx<'_>) -> Result<Vec<String>> {
    let meta = ctx.meta;
    let mut warnings = Vec::new();
    check_listed(ctx, &mut warnings)?;
    for (at, rule) in meta.caches.iter().enumerate() {
        let Ok(pattern) = Pattern::parse(&rule.pattern) else { continue };
        let hits: Vec<Cow<'_, str>> = addresses(ctx).filter(|path| pattern.matches(path).is_some()).collect();
        let label = format!("sdt.toml [[cache]] {}", at + 1);
        if hits.is_empty() {
            if meta.site.kind != Kind::Wasix {
                warnings.push(format!("{label}: the pattern {} matches no file of the folder", rule.pattern));
            }
            continue;
        }
        let plain: Vec<&Cow<'_, str>> = hits.iter().filter(|path| !keep(path, &meta.optimize.hashed_names).for_a_year()).collect();
        if rule.immutable {
            if let Some(path) = plain.first() {
                let kept = keep(path, &meta.optimize.hashed_names);
                let way = match kept {
                    Keep::Ask(hashed::Why::Page) => "let the pattern hit no page, or use ttl = \"0\" with revalidate = true",
                    Keep::Ask(hashed::Why::ReadByName | hashed::Why::Worker | hashed::Why::NoHash | hashed::Why::NotListed | hashed::Why::Off) | Keep::Hash(_) | Keep::Listed => {
                        "use ttl = \"0\" with revalidate = true, or list the folder of hashed files in [optimize] hashed_names = [\"/assets/*\"]"
                    }
                };
                return Err(refuse("sdt-pack-cache", format!("{label}: immutable is for files whose name changes with their content, and {path} {}: {way}", kept.text())));
            }
        } else if rule.ttl > 86_400 && !plain.is_empty() {
            warnings.push(format!(
                "{label}: {} files that {} hits keep their name when their content changes ({} is the first), and a visitor may see an old copy for up to {}",
                plain.len(),
                rule.pattern,
                plain[0],
                seconds_text(rule.ttl)
            ));
        }
    }
    Ok(warnings)
}

/// The rules that name a file by its path in the package although a prefix gives its folder another address: they match nothing. One that is there to
/// close an address is refused, for its owner believes that it is closed; the others are warnings.
pub fn check_addresses(ctx: &Ctx<'_>) -> Result<Vec<String>> {
    let meta = ctx.meta;
    let sentence = |label: &str, rule: &str| format!("sdt.toml {label}: {rule} is a path of the package, and its files have the address {}: write that", meta.routes.address_of(rule));
    let closing = meta.routes.deny.iter().map(|rule| ("[routes] deny", rule)).chain(meta.routes.preview_only.iter().map(|rule| ("[routes] preview_only", rule)));
    for (label, rule) in closing {
        if meta.routes.in_folder(rule) {
            return Err(refuse("sdt-pack-file", sentence(label, rule)));
        }
    }
    let mut rules: Vec<(&str, &str)> = Vec::new();
    rules.extend(meta.rewrites.iter().map(|rule| ("[[rewrite]] to", rule.to.as_str())));
    rules.extend(meta.headers.iter().map(|rule| ("[[header]] match", rule.pattern.as_str())));
    rules.extend(meta.caches.iter().map(|rule| ("[[cache]] match", rule.pattern.as_str())));
    if let Hashed::Patterns(patterns) = &meta.optimize.hashed_names {
        rules.extend(patterns.iter().map(|pattern| ("[optimize] hashed_names", pattern.as_str())));
    }
    Ok(rules.into_iter().filter(|(_, rule)| meta.routes.in_folder(rule)).map(|(label, rule)| sentence(label, rule)).collect())
}

/// A length of time as `sdt.toml` writes it: `30d`, `12h`, `90s`.
fn seconds_text(seconds: u64) -> String {
    if seconds % 86_400 == 0 {
        format!("{}d", seconds / 86_400)
    } else if seconds % 3600 == 0 {
        format!("{}h", seconds / 3600)
    } else if seconds % 60 == 0 {
        format!("{}m", seconds / 60)
    } else {
        format!("{seconds}s")
    }
}

/// What the scan of the content of the files found.
#[derive(Debug, Default)]
pub struct Scan {
    pub warnings: Vec<String>,
    /// The files that look like secrets and that the owner did not name.
    pub suspects: Vec<Suspect>,
}

/// A file that looks like a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suspect {
    /// The path of the site, starting with `/`.
    pub path: String,
    pub shown: String,
    /// The rule that its name matches, or the line on which a private key begins.
    pub why: Why,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    Name(SecretName),
    Key(u32),
}

impl Suspect {
    /// Whether it is a file that no library brings (`.env`, `id_rsa`, `.git/`): one word for all does not let it in.
    #[must_use]
    pub fn is_own(&self) -> bool {
        matches!(self.why, Why::Name(name) if !name.comes_with_libraries())
    }

    /// The file with the reason, for a list.
    #[must_use]
    pub fn text(&self) -> String {
        match self.why {
            Why::Name(name) => format!("{} (it matches {})", self.shown, name.pattern()),
            Why::Key(line) => format!("{} (a private key on line {line})", self.shown),
        }
    }
}

/// The most files that a refusal lists: as many as package.allow takes, so --allow-found writes none that was not named.
const SUSPECTS_LISTED: usize = 256;

/// Refuses a site with files that look like secrets: all of them at once, with the ways out.
///
/// # Errors
///
/// `sdt-secret-name` when a name says so, `sdt-pack-secret-content` when all of them hold a private key.
pub fn refuse_suspects(suspects: &[Suspect]) -> Result<()> {
    let Some(first) = suspects.first() else { return Ok(()) };
    let has_name = suspects.iter().any(|one| matches!(one.why, Why::Name(_)));
    let detail = if suspects.len() == 1 {
        let (shown, path) = (&first.shown, &first.path);
        match first.why {
            Why::Name(name) => format!("{shown} looks like a secret (it matches {}): leave it out with [package] exclude = [\"{path}\"], or put it in on purpose with allow = [\"{path}\"] in [package] (or --allow {path})", name.pattern()),
            Why::Key(line) => format!("{shown} line {line}: holds a private key; keep the key outside the folder, leave the file out with [package] exclude, or put it in on purpose with allow = [\"{path}\"] in [package]"),
        }
    } else {
        let listed: Vec<String> = suspects.iter().take(SUSPECTS_LISTED).map(Suspect::text).collect();
        let more = if suspects.len() > SUSPECTS_LISTED { format!(" and {} more", suspects.len() - SUSPECTS_LISTED) } else { String::new() };
        let own: Vec<&str> = suspects.iter().filter(|one| one.is_own()).map(|one| one.shown.as_str()).take(SUSPECTS_LISTED).collect();
        let but = if own.is_empty() { String::new() } else { format!(", but for {}: each of these needs --allow PATH", own.join(", ")) };
        format!("{} files look like secrets: {}{more}. Leave them out with [package] exclude, or look at them and put them in on purpose with --allow-found, which writes them into [package] allow{but}", suspects.len(), listed.join(", "))
    };
    Err(SdtError { kind: if has_name { crate::error::Kind::SecretName } else { crate::error::Kind::Input }, code: if has_name { "sdt-secret-name" } else { "sdt-pack-secret-content" }, rule: 0, detail })
}

const WP_SECRET_KEYS: [&str; 9] = ["DB_PASSWORD", "AUTH_KEY", "SECURE_AUTH_KEY", "LOGGED_IN_KEY", "NONCE_KEY", "AUTH_SALT", "SECURE_AUTH_SALT", "LOGGED_IN_SALT", "NONCE_SALT"];

fn line_of(bytes: &[u8], at: usize) -> usize {
    bytes[..at.min(bytes.len())].iter().filter(|byte| **byte == b'\n').count() + 1
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() || from > hay.len() - needle.len() {
        return None;
    }
    hay[from..].windows(needle.len()).position(|window| window == needle).map(|at| at + from)
}

/// The words that every private key has, but for the ones of PuTTY.
const KEY_WORDS: &[u8] = b"PRIVATE KEY";
const PUTTY_WORDS: &[u8] = b"PuTTY-User-Key-File-";

/// The line on which a private key begins. The marker of one in a comment or in the code of a library is no key.
fn private_key_line(bytes: &[u8]) -> Option<u32> {
    // Such a file begins with these words. A library that writes them has them further down.
    let text = bytes.trim_ascii_start();
    if text.starts_with(PUTTY_WORDS) {
        return u32::try_from(line_of(bytes, bytes.len() - text.len())).ok();
    }
    find(bytes, KEY_WORDS, 0)?;
    let found = azlin_keyfind::scan(bytes, &azlin_keyfind::Limits { max_hits: 1_024, ..azlin_keyfind::Limits::default() });
    // With more markers than that nobody looked at the rest.
    found.hits.iter().find(|hit| hit.has_body).or(found.hits.last().filter(|_| found.truncated)).map(|hit| hit.line)
}

/// Whether a file that has the name of an SSH key is none: it is text, and nowhere in it is anything that stands in the forms a key is kept in.
fn is_no_key(bytes: &[u8]) -> bool {
    // The words of a key, the same two as base64 ("-----BEGI", "PuTTY-Use"), the form in which keys are given to a CI, the body of a key of OpenSSH
    // without its first line ("openssh-key-v"), and a key of age.
    let words = [KEY_WORDS, PUTTY_WORDS, b"LS0tLS1CRUdJ", b"UHVUVFktVXNl", b"b3BlbnNzaC1rZXktd", b"AGE-SECRET-KEY-"];
    let is_text = !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok();
    // The bodies of the other keys without their first line: RSA and DSA, EC, Ed25519.
    let begins = [&b"MII"[..], b"MIG", b"MIH", b"MHcCAQ", b"MHQCAQ", b"MC4CAQ"];
    let text = bytes.trim_ascii_start();
    is_text && !begins.iter().any(|begin| text.starts_with(begin)) && words.iter().all(|word| find(bytes, word, 0).is_none())
}

/// Whether a `.pem` holds certificates or public keys and nothing that is private.
fn is_public_pem(bytes: &[u8]) -> bool {
    find(bytes, b"PRIVATE", 0).is_none() && [&b"-----BEGIN CERTIFICATE-----"[..], b"-----BEGIN PUBLIC KEY-----"].iter().any(|marker| find(bytes, marker, 0).is_some())
}

/// Why a file looks like a secret. Its name says how closely to look, and what it holds decides; `content` is `None` for a file that is too large to
/// be read, which is judged by its name.
pub(crate) fn why_suspect(path: &str, content: Option<&[u8]>) -> Option<Why> {
    let name = secret_name(path);
    let Some(bytes) = content else { return name.map(Why::Name) };
    match name {
        // The list of authorities that a library brings.
        Some(SecretName::Pem) if is_public_pem(bytes) => None,
        // The public half of a key, or a part of a program that has such a name.
        Some(SecretName::SshKey | SecretName::KeyFile) if is_no_key(bytes) => None,
        // Keynote writes a talk as a zip.
        Some(SecretName::KeyFile) if bytes.starts_with(b"PK\x03\x04") => None,
        Some(name) => Some(Why::Name(name)),
        None => private_key_line(bytes).map(Why::Key),
    }
}

/// The name of a key that `wp-config.php` sets to a text written in the file, and the line.
pub(crate) fn wp_literal(bytes: &[u8]) -> Option<(&'static str, usize)> {
    let text = String::from_utf8_lossy(bytes);
    for (number, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        let Some(after) = trimmed.strip_prefix("define") else { continue };
        let Some(after) = after.trim_start().strip_prefix('(') else { continue };
        let after = after.trim_start();
        let Some(quote) = after.chars().next().filter(|c| *c == '\'' || *c == '"') else { continue };
        let rest = &after[1..];
        let Some(end) = rest.find(quote) else { continue };
        let Some(name) = WP_SECRET_KEYS.iter().copied().find(|key| *key == &rest[..end]) else { continue };
        let Some(value) = rest[end + 1..].trim_start().strip_prefix(',') else { continue };
        let value = value.trim_start();
        if let Some(opening) = value.chars().next().filter(|c| *c == '\'' || *c == '"') {
            let inner = &value[1..];
            if inner.find(opening).is_some_and(|close| close > 0) {
                return Some((name, number + 1));
            }
        }
    }
    None
}

/// Whether the first bytes are those of a program of this computer's kind that a guest cannot load.
fn native_program(head: &[u8]) -> Option<&'static str> {
    match head {
        [0x7f, b'E', b'L', b'F', ..] => Some("an ELF program"),
        [0xcf | 0xce, 0xfa, 0xed, 0xfe, ..] | [0xfe, 0xed, 0xfa, 0xce | 0xcf, ..] => Some("a Mach-O program"),
        [b'M', b'Z', ..] if head.len() >= 64 => {
            let at = u32::from_le_bytes([head[60], head[61], head[62], head[63]]) as usize;
            head.get(at..at + 4).filter(|sig| *sig == b"PE\0\0").map(|_| "a Windows program")
        }
        _ => None,
    }
}

fn relative_target(page_dir: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = page_dir.split('/').filter(|part| !part.is_empty()).collect();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    let slash = if target.ends_with('/') { "/" } else { "" };
    Some(format!("/{}{slash}", parts.join("/")))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            if let Some(value) = std::str::from_utf8(&bytes[at + 1..at + 3]).ok().and_then(|digits| u8::from_str_radix(digits, 16).ok()) {
                out.push(value);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// The internal links of an HTML text: (line, target) for each `href`, `src` and `action` attribute whose value is a path of this site.
fn html_links(bytes: &[u8], page_dir: &str) -> Vec<(usize, String)> {
    let lower: Vec<u8> = bytes.iter().map(u8::to_ascii_lowercase).collect();
    let mut found = Vec::new();
    let attributes: [&[u8]; 3] = [b"href=", b"src=", b"action="];
    for attribute in attributes {
        let mut from = 0;
        while let Some(at) = find(&lower, attribute, from) {
            from = at + attribute.len();
            let boundary = at == 0 || !(lower[at - 1].is_ascii_alphanumeric() || lower[at - 1] == b'-' || lower[at - 1] == b'_');
            let Some(quote) = bytes.get(from).copied().filter(|byte| *byte == b'"' || *byte == b'\'') else { continue };
            if !boundary {
                continue;
            }
            let Some(end) = bytes[from + 1..].iter().position(|byte| *byte == quote) else { continue };
            let value = String::from_utf8_lossy(&bytes[from + 1..from + 1 + end]).trim().to_string();
            let target = value.split(['#', '?']).next().unwrap_or("").to_string();
            if target.is_empty() || target.starts_with("//") || target.contains(':') || target.contains("{{") || target.contains("<%") || target.contains("${") || target.contains('<') {
                continue;
            }
            let decoded = percent_decode(&target);
            let resolved = if decoded.starts_with('/') { Some(decoded) } else { relative_target(page_dir, &decoded) };
            if let Some(path) = resolved {
                found.push((line_of(bytes, at), path));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// Checks 12 and 22 and the warning for programs a guest cannot load: reads each file once (the first bytes of a big file only).
///
/// # Errors
///
/// `sdt-pack-secret-content` for a key of `wp-config.php` that holds a text written in the file;
/// `sdt-pack-file` for a file of `bootstrap/cache` that holds the path of this computer; `sdt-input-changed` and `sdt-io` for a file that
/// cannot be read as the walk saw it.
pub fn scan(ctx: &Ctx<'_>) -> Result<Scan> {
    let meta = ctx.meta;
    let wasix = meta.site.kind == Kind::Wasix;
    let mut scan = Scan::default();
    let mut programs = 0usize;
    let mut links: Vec<String> = Vec::new();
    let mut more_links = 0usize;
    for file in ctx.files {
        let allowed = is_allowed(&file.path, ctx.allow);
        let shown = ctx.shown(&file.path);
        let mut look = |content: Option<&[u8]>| {
            if allowed {
                return;
            }
            if let Some(why) = why_suspect(&file.path, content) {
                scan.suspects.push(Suspect { path: file.path.clone(), shown: shown.clone(), why });
            }
        };
        if file.len > SCAN_BYTES {
            look(None);
            if wasix {
                let head = read_plain_prefix(&file.disk, Some(file.len), 4096)?;
                if let Some(what) = native_program(&head) {
                    programs += 1;
                    if programs <= WARNINGS_LISTED {
                        scan.warnings.push(format!("{shown} is {what}: a guest cannot load native code, so the app cannot use it"));
                    }
                }
            }
            continue;
        }
        let bytes = read_plain_file(&file.disk, Some(file.len), SCAN_BYTES)?;
        look(Some(&bytes));
        if file.path.rsplit('/').next() == Some("wp-config.php") && !allowed {
            if let Some((name, line)) = wp_literal(&bytes) {
                return Err(refuse("sdt-pack-secret-content", format!("{shown} line {line}: {name} holds a value; read it from the environment instead: getenv('{name}')")));
            }
        }
        if wasix {
            if let Some(what) = native_program(&bytes[..bytes.len().min(4096)]) {
                programs += 1;
                if programs <= WARNINGS_LISTED {
                    scan.warnings.push(format!("{shown} is {what}: a guest cannot load native code, so the app cannot use it"));
                }
            }
            if file.path.starts_with("/bootstrap/cache/") && file.path.ends_with(".php") && !ctx.root_abs.is_empty() && find(&bytes, ctx.root_abs.as_bytes(), 0).is_some() {
                return Err(refuse("sdt-pack-file", format!("{shown} holds {}, a path of this computer: run php artisan config:clear (and route:clear, view:clear), then package again", ctx.root_abs)));
            }
        } else if file.path.ends_with(".html") || file.path.ends_with(".htm") {
            for (line, target) in html_links(&bytes, crate::path::folder(&file.path)) {
                // The scripts and pages under /_azl/ (the sign-in, the client of the database) come from the proxy.
                if target.starts_with("/_azl/") || resolves(ctx, &target) {
                    continue;
                }
                if links.len() < WARNINGS_LISTED {
                    links.push(format!("{shown} line {line}: {target} is not in the folder"));
                } else {
                    more_links += 1;
                }
            }
        }
    }
    scan.warnings.append(&mut links);
    if wasix && ctx.tree.has_file("/wp-config.php") && !ctx.tree.has_file("/wp-content/db.php") {
        scan.warnings.push("this WordPress needs a MySQL or MariaDB database: azproxy relay bind --site HOST, or \"Bind site\" in AzWorkspace. Only with the plugin SQLite Database Integration it lives on a database in a file".to_string());
    }
    if more_links > 0 {
        scan.warnings.push(format!("{more_links} more links of HTML files point to files that are not in the folder"));
    }
    if programs > WARNINGS_LISTED {
        scan.warnings.push(format!("{} more files are native programs", programs - WARNINGS_LISTED));
    }
    Ok(scan)
}

/// Whether `path` names a regular folder the packager may use as the site root.
///
/// # Errors
///
/// `sdt-pack-root` when it is no folder or it is a link.
pub fn check_root_dir(folder: &Path, root: &str) -> Result<std::path::PathBuf> {
    let dir = if root == "." { folder.to_path_buf() } else { folder.join(root) };
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() => Ok(dir),
        Ok(meta) if meta.file_type().is_symlink() => Err(refuse("sdt-pack-root", format!("root {root:?} is a link: write the folder it points to, or copy the files into {root}"))),
        Ok(_) => Err(refuse("sdt-pack-root", format!("root {root:?} is a file, not a folder: root names the folder that holds the site"))),
        Err(_) => {
            let near: Vec<String> = std::fs::read_dir(folder)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| !name.starts_with('.'))
                .take(5)
                .collect();
            let hint = if near.is_empty() { "build the site first, then package again".to_string() } else { format!("the folders here are {}", near.join(", ")) };
            Err(refuse("sdt-pack-root", format!("root {root:?} does not exist in {}: {hint}", folder.display())))
        }
    }
}

#[cfg(test)]
#[path = "pack_checks_test.rs"]
mod tests;
