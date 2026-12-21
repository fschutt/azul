//! `azproxy package <repo>` for a folder without `sdt.toml` (DESIGN 2): detect the site, scan it for secrets (the working tree and
//! the git history), translate `.htaccess`, find the SQL, and write what the packager needs into `<repo>/.azproxy/`:
//!
//! - `report.txt`: what was found, translated, refused (the terminal shows it too);
//! - `sdt.toml` (kept when it is there: the person may edit it) and `sdt.generated.toml` (what this run detected);
//! - `relay/statements.toml` (the manifest: handles, no SQL), `relay/statements.text.toml` (the SQL by id, never packaged),
//!   `relay/migration.md` (every SQL site and the offered rewrite), `relay/mode.toml`;
//! - `build/`: `sdt.toml` and `app/`, the files of the app (rewritten to handles with `--sql handles`), the overlay, `azrun.ini`
//!   and the router. Written only when nothing was refused; `azproxy package <repo> FILE.sdt` then packs it.
//!
//! The files of the repository are read and never run, and never changed: everything goes into `.azproxy/`.

pub mod cleanup;
pub mod compat;
pub mod detect;
pub mod frameworks;
pub mod history;
pub mod htaccess;
pub mod legacy;
pub mod outline;
pub mod phpscan;
pub mod report;
pub mod review;
pub mod rewrite;
pub mod sdtwrite;
pub mod secrets;
pub mod serverside;
pub mod serverside_sets;
pub mod values;
pub mod walk;

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azul_crypto::{rng::OsRng, Rng};

use crate::{
    args::Parsed,
    cli::{say, Env},
    home::Home,
    limits::Limits,
    packager::{file_valid_days, made_text, package_folder, FolderRequest},
    sqlgate::allowlist::{manifest_toml, text_store_toml},
};

use self::{
    compat::Start,
    detect::{Detection, Framework, Refusal},
    htaccess::{Front, Rules},
    legacy::Facts,
    phpscan::{Class, Site},
    review::Review,
    rewrite::Planner,
    secrets::{Class as SecretClass, Finding, ScanLimits},
    walk::{Tree, WalkLimits, OUT_DIR},
};

/// How the build sends its SQL (DESIGN 3A).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SqlMode {
    /// The code sends its SQL as it is (the server mode of P2: the app talks to its database).
    Text,
    /// The literal sites are rewritten to `CALL az_<handle>(...)`; a site put together at run time is refused.
    Handles,
}

impl SqlMode {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            SqlMode::Text => "text",
            SqlMode::Handles => "handles",
        }
    }
}

/// What to package.
#[derive(Clone, Debug)]
pub struct Request<'a> {
    pub repo: &'a Path,
    pub host: &'a str,
    /// Files laid over the repository (a config file that was never committed), by the same paths.
    pub overlay: Option<&'a Path>,
    /// `--secret-ok`: findings that are public by design.
    pub secret_ok: &'a [String],
    pub sql: SqlMode,
    /// The key of the handles of the site (DESIGN 4.0).
    pub site_key: &'a [u8],
    pub walk: WalkLimits,
    pub scan: ScanLimits,
    /// Whether the git history is scanned for secrets.
    pub history: bool,
    /// A private folder (mode 0700) for the replace files of the clean-up; without one, no clean-up commands are made.
    pub private_dir: Option<&'a Path>,
    /// Whether `git-filter-repo` is on this computer (the clean-up names it, or `git filter-branch`).
    pub filter_repo: bool,
    /// `--lenient`: a few built-ins answer as in PHP 7 where PHP 8 stops with a TypeError.
    pub lenient: bool,
    /// `--fix-history`: write the clean-up commands into `.azproxy/fix-history.sh` for review.
    pub fix_history: bool,
}

/// What [`prepare`] found and wrote.
#[derive(Debug)]
pub struct Outcome {
    pub detection: Detection,
    pub rules: Rules,
    /// What was found of old PHP, and what the build changed.
    pub old_php: OldPhp,
    pub secrets: Vec<Finding>,
    pub secret_ok: Vec<String>,
    /// Each SQL site, with its place.
    pub sites: Vec<(String, Site)>,
    pub planner: Planner,
    pub sql: SqlMode,
    pub refusals: Vec<Refusal>,
    pub warnings: Vec<String>,
    pub out_dir: PathBuf,
    /// The folder to pack; written only when nothing was refused.
    pub build_dir: PathBuf,
    /// What the history scan read (its findings are in `secrets`), and how long it took.
    pub history: Option<history::History>,
    pub history_millis: u128,
    /// The clean-up commands of the live secrets.
    pub cleanup: cleanup::Plan,
    /// `.azproxy/fix-history.sh`, when `--fix-history` wrote it.
    pub fix_script: Option<PathBuf>,
}

/// The old code of a site: what its files say of each other, the places to look at, and how often each rewrite was made.
#[derive(Debug, Default)]
pub struct OldPhp {
    /// `false`: the framework or `composer.json` asks for PHP 8, so the code was written for it, and nothing was looked at.
    pub looked_at: bool,
    pub facts: Facts,
    pub review: Review,
    pub counts: legacy::Counts,
    /// The files that the build changed.
    pub changed: usize,
}

/// The marker of a build folder that this program wrote; a build folder without it is never removed.
const BUILD_MARKER: &str = ".azproxy-build";

fn io(path: &Path, error: &std::io::Error) -> Failure {
    Failure::io(&path.display().to_string(), error)
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| io(parent, &error))?;
    }
    fs::write(path, bytes).map_err(|error| io(path, &error))
}

/// The folders of the docroot that hold no PHP file, for `[[routes.static]]`.
fn static_dirs(tree: &Tree, docroot: &str) -> Vec<String> {
    let prefix = if docroot.is_empty() { String::new() } else { format!("{docroot}/") };
    let mut dirs: Vec<String> = Vec::new();
    for file in &tree.files {
        let Some(rest) = file.path.strip_prefix(&prefix) else { continue };
        let Some((dir, _)) = rest.split_once('/') else { continue };
        if !dirs.iter().any(|known| known == dir) && !dir.starts_with('.') && dir != "vendor" && dir != "node_modules" {
            dirs.push(dir.to_string());
        }
    }
    // A folder with PHP under any of its names goes through the app: the proxy would send its source.
    dirs.retain(|dir| !tree.files.iter().any(|file| file.path.starts_with(&format!("{prefix}{dir}/")) && detect::is_php_path(&file.path)));
    dirs
}

/// The secrets of the working tree, the overlay and the history; the history scan with its findings taken out, and its time.
fn scan_secrets(request: &Request<'_>, tree: &Tree, overlay: Option<&Tree>, warnings: &mut Vec<String>) -> (Vec<Finding>, Option<history::History>, u128) {
    let mut found = Vec::new();
    for source in std::iter::once(tree).chain(overlay) {
        for file in &source.files {
            if found.len() >= request.scan.max_findings {
                warnings.push(format!("more than {} secret findings: the rest were not listed", request.scan.max_findings));
                return (found, None, 0);
            }
            match source.read(&file.path) {
                Some(bytes) => found.extend(secrets::scan_file(&file.path, &bytes, request.scan)),
                None => {
                    found.extend(secrets::scan_name(&file.path));
                    warnings.push(format!("{} is larger than the cap of a file ({} bytes) and was not scanned for secrets", file.path, source.max_file_bytes));
                }
            }
        }
    }
    if !request.history {
        return (found, None, 0);
    }
    let started = std::time::Instant::now();
    match history::scan_history(request.repo, request.scan) {
        Ok(mut history) => {
            let millis = started.elapsed().as_millis();
            if history.capped {
                warnings.push("the history is larger than a cap of the scan: see the History line of the report".to_string());
            }
            found.append(&mut history.findings);
            (found, Some(history), millis)
        }
        Err(why) => {
            warnings.push(why);
            (found, None, 0)
        }
    }
}

/// Whether `git-filter-repo` is a program in `PATH` (looked up, not run).
#[must_use]
pub fn filter_repo_installed() -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join("git-filter-repo").is_file()))
}

/// Detects, scans and writes `.azproxy/` (see the module).
///
/// # Errors
///
/// A failure (74) for the disk, (2) for a build folder that this program did not write.
pub fn prepare(request: &Request<'_>) -> Result<Outcome, Failure> {
    let tree = walk::walk(request.repo, request.walk).map_err(|error| io(request.repo, &error))?;
    let overlay = match request.overlay {
        Some(dir) => Some(walk::walk(dir, request.walk).map_err(|error| io(dir, &error))?),
        None => None,
    };
    let overlay_paths: Vec<String> = overlay.iter().flat_map(|laid| laid.files.iter().map(|file| file.path.clone())).collect();
    let mut warnings = Vec::new();
    if tree.capped {
        warnings.push(format!("the repository has more files than the cap of {}: the rest were not looked at", request.walk.capped().max_files));
    }
    for (path, why) in &tree.skipped {
        warnings.push(format!("{path}: left out, {why}"));
    }
    let (mut secrets_found, history_scan, history_millis) = scan_secrets(request, &tree, overlay.as_ref(), &mut warnings);
    let detection = detect::detect(&tree, &overlay_paths);
    let mut refusals = detection.refusals.clone();
    // A file of a package manager (vendor/, node_modules/) is not the site's own: its findings (test keys of a library) are warnings.
    // The same for a name with a word beside it in the framework's own files; a key or a known token is refused there too.
    let served_dir = frameworks::place(&detection, "", false);
    let app_dir = frameworks::place(&detection, "", true);
    let own_code = |finding: &Finding| {
        let inside = finding.path.strip_prefix(&served_dir).unwrap_or(&finding.path);
        secrets::BY_NAME.contains(&finding.kind) && frameworks::own_files(&detection.framework).iter().any(|start| inside.starts_with(start))
    };
    let kept_out = frameworks::env_files_kept_out(&tree, &app_dir, &detection.framework, &secrets_found);
    let third_party = |finding: &Finding| {
        finding.commit.is_none() && (finding.path.starts_with("vendor/") || finding.path.contains("/vendor/") || finding.path.contains("node_modules/") || own_code(finding) || kept_out.contains(&finding.path))
    };
    let stock: Vec<usize> = secrets_found.iter().enumerate().filter(|(_, finding)| finding.class == SecretClass::Live && third_party(finding)).map(|(at, _)| at).collect();
    let vendored = stock.len();
    for at in stock {
        secrets_found[at].class = SecretClass::Listed;
    }
    let live: Vec<&Finding> = secrets_found.iter().filter(|finding| finding.class == SecretClass::Live && !finding.acked(request.secret_ok)).collect();
    if vendored > 0 {
        warnings.push(format!("{vendored} secret-like findings in files of a package manager (vendor/, node_modules/), in the framework's own code or in a .env file that is not packaged: listed in the report, not refused"));
    }
    let mut cleanup_plan = cleanup::Plan::default();
    if !live.is_empty() {
        let in_history = live.iter().any(|finding| finding.commit.is_some());
        let shown: Vec<String> = live.iter().take(8).map(|finding| format!("{} ({})", finding.place(), finding.kind)).collect();
        let mut fix = "rotate each one, move its value to the secret file of the site on the proxy and read it with getenv(NAME) (the report has the commands); or, when one is public by design, mark it with --secret-ok PATH:LINE".to_string();
        if in_history {
            fix.push_str("; a value in the history stays readable to everyone with the repository: rotate it, then rewrite the history (the report has the commands), or mark it with --secret-ok COMMIT:PATH");
        }
        refusals.push(Refusal { code: "pkg-secret", text: format!("{} secrets that look live: {}{}", live.len(), shown.join(", "), if live.len() > 8 { ", ..." } else { "" }), fix });
        if let Some(private_dir) = request.private_dir {
            let no_values = secrets::Values::default();
            let input = cleanup::Input {
                repo: request.repo,
                host: request.host,
                findings: &live,
                values: history_scan.as_ref().map_or(&no_values, |scan| &scan.values),
                filter_repo: request.filter_repo,
                private_dir,
                remote: history::origin_url(request.repo),
            };
            cleanup_plan = cleanup::plan(&input)?;
        }
    }
    let platform = detection.framework.platform();
    let mut rules = Rules { known: platform.map_or(&[], |platform| platform.htaccess_known), ..Rules::default() };
    let mut sites: Vec<(String, Site)> = Vec::new();
    let mut planner = Planner::new(request.site_key, "main");
    let app_prefix = if detection.app_root.is_empty() { String::new() } else { format!("{}/", detection.app_root) };
    let served = format!("{app_prefix}{}", if detection.docroot.is_empty() { String::new() } else { format!("{}/", detection.docroot) });
    if detection.framework.is_php() {
        for file in tree.files.iter().filter(|file| file.path.starts_with(&app_prefix)) {
            let name = file.path.rsplit('/').next().unwrap_or("");
            if name != ".htaccess" && name != "_htaccess" {
                continue;
            }
            let Some(text) = tree.read(&file.path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()) else { continue };
            // The files of a package manager are denied as a whole.
            if file.path.strip_prefix(&served).is_some_and(|inside| inside.starts_with("vendor/")) {
                continue;
            }
            let Some(inside) = file.path.strip_prefix(&served) else {
                warnings.push(format!("{}: outside the served folder, not read", file.path));
                continue;
            };
            let dir = format!("/{}", walk::parent(inside));
            let dir = if dir.ends_with('/') { dir } else { format!("{dir}/") };
            if name == "_htaccess" {
                let mut inactive = Rules::default();
                inactive.read(&file.path, &dir, &text);
                warnings.push(format!("{}: not active on the old server (the name starts with _), so not applied; rename it to .htaccess to apply its {} rules", file.path, inactive.deny.len() + inactive.cache.len() + inactive.fronts.len() + inactive.pages.len() + inactive.redirects.len() + inactive.headers.len()));
                continue;
            }
            let refused = rules.refused.len();
            rules.read(&file.path, &dir, &text);
            if frameworks::own_files(&detection.framework).iter().any(|start| inside.starts_with(start)) {
                // A folder of the framework's own code: its row says what is denied there.
                let own = rules.refused.split_off(refused);
                rules.dropped.extend(own);
            }
        }
        // A note never repeats a word of a line that holds a secret: only its place is shown.
        let secret_places: Vec<String> = secrets_found.iter().filter(|finding| finding.commit.is_none()).map(Finding::place).collect();
        for note in rules.refused.iter_mut().chain(rules.dropped.iter_mut()) {
            if secret_places.contains(&note.place) {
                note.text = "this line holds a secret (see Secrets); it is not shown and not translated".to_string();
            }
        }
        for (dir, script) in frameworks::fronts_in(&tree, &detection) {
            if !rules.fronts.iter().any(|front| front.dir == dir) {
                rules.fronts.push(Front { dir, script, param: None });
            }
        }
        for note in &rules.refused {
            refusals.push(Refusal { code: "pkg-htaccess", text: format!("{}: {}", note.place, note.text), fix: "write the rule in .azproxy/sdt.toml, or remove it from .htaccess".to_string() });
        }
        for relative in &detection.php_files {
            let path = format!("{app_prefix}{relative}");
            let Some(bytes) = tree.read(&path) else { continue };
            let lexed = phpscan::lex(&bytes, true);
            let found = phpscan::sites(&bytes, &lexed);
            planner.add_file(&path, &lexed.tokens, &found);
            sites.extend(found.into_iter().map(|site| (format!("{path}:{}", site.line), site)));
        }
        if request.sql == SqlMode::Handles {
            let dynamic: Vec<&str> = sites.iter().filter(|(_, site)| matches!(site.class, Class::Dynamic { .. } | Class::Builder)).map(|(place, _)| place.as_str()).collect();
            if !dynamic.is_empty() {
                refusals.push(Refusal {
                    code: "pkg-sql-dynamic",
                    text: format!("{} SQL sites are put together at run time: {}", dynamic.len(), dynamic.iter().take(6).copied().collect::<Vec<_>>().join(", ")),
                    fix: "see .azproxy/relay/migration.md for the offered statements; or package with --sql text (the server mode)".to_string(),
                });
            }
            for note in planner.notes.iter().filter(|note| note.code == "pkg-sql-ddl") {
                refusals.push(Refusal { code: "pkg-sql-ddl", text: format!("{}: {}", note.place, note.text), fix: "move it to a migration that runs with the owner's credentials".to_string() });
            }
        }
    } else if detection.framework != Framework::Packaged {
        refusals.push(Refusal {
            code: "pkg-not-php",
            text: format!("the repository is {}: the detection of azproxy package is for PHP sites", detection.framework.name()),
            fix: "start from a template (azproxy template list), and package that folder".to_string(),
        });
    }
    let mut old_php = OldPhp { looked_at: detection.framework.is_php() && !detect::is_for_php_8(&tree, &detection), ..OldPhp::default() };
    if old_php.looked_at {
        // The code of the packages (vendor/) is changed as well, so its classes count; only the site's own code is reviewed.
        let sources = || std::iter::once(&tree).chain(overlay.as_ref()).flat_map(|source| source.files.iter().filter(|file| file.path.starts_with(&app_prefix) && detect::is_php_path(&file.path)).filter_map(|file| Some((file.path.as_str(), source.read(&file.path)?))));
        for (_, bytes) in sources() {
            old_php.facts.add(&bytes);
        }
        let stock = frameworks::own_files(&detection.framework);
        for (path, bytes) in sources() {
            let inside = path.strip_prefix(&served).unwrap_or(path);
            if !inside.starts_with("vendor/") && !inside.contains("/vendor/") && !stock.iter().any(|start| inside.starts_with(start)) {
                old_php.review.file(path, &bytes, &old_php.facts, request.lenient);
            }
        }
    }
    old_php.review.settings(&mut rules);
    let out_dir = request.repo.join(OUT_DIR);
    let build_dir = out_dir.join("build");
    let mut outcome = Outcome {
        detection,
        rules,
        old_php,
        secrets: secrets_found,
        secret_ok: request.secret_ok.to_vec(),
        sites,
        planner,
        sql: request.sql,
        refusals,
        warnings,
        out_dir,
        build_dir,
        history: history_scan,
        history_millis,
        cleanup: cleanup_plan,
        fix_script: None,
    };
    write_out(request, &tree, overlay.as_ref(), &mut outcome)?;
    Ok(outcome)
}

/// Writes `.azproxy/`: the report and the relay files always, the build folder when nothing was refused.
fn write_out(request: &Request<'_>, tree: &Tree, overlay: Option<&Tree>, outcome: &mut Outcome) -> Result<(), Failure> {
    let out_dir = outcome.out_dir.clone();
    let build_dir = outcome.build_dir.clone();
    write(&out_dir.join(".gitignore"), b"# Written by azproxy package: the build and the SQL text stay on this computer.\nbuild/\nrelay/statements.text.toml\nfix-history.sh\n")?;
    if request.fix_history && !outcome.cleanup.script.is_empty() {
        let path = out_dir.join("fix-history.sh");
        perm::write_file(&path, outcome.cleanup.script.as_bytes(), 0o600, true)?;
        outcome.fix_script = Some(path);
    }
    write(&out_dir.join("relay/statements.toml"), manifest_toml(&outcome.planner.entries, false).as_bytes())?;
    write(&out_dir.join("relay/statements.text.toml"), text_store_toml(&outcome.planner.entries).as_bytes())?;
    write(&out_dir.join("relay/mode.toml"), report::mode_toml(outcome.sql).as_bytes())?;
    if build_dir.exists() {
        if !build_dir.join(BUILD_MARKER).is_file() {
            return Err(Failure::new(exit::REFUSED, "pkg-build-folder", format!("{} is there and azproxy did not write it: move it away and package again", build_dir.display())));
        }
        fs::remove_dir_all(&build_dir).map_err(|error| io(&build_dir, &error))?;
    }
    let detection = &outcome.detection;
    let docroot_rel = if detection.docroot.is_empty() { String::new() } else { format!("{}/", detection.docroot) };
    let platform = detection.framework.platform();
    let set_up = frameworks::is_set_up(tree, overlay, detection);
    let router = detection.router.is_none() && sdtwrite::needs_router(&outcome.rules);
    let app_tree_prefix = if detection.app_root.is_empty() { String::new() } else { format!("{}/", detection.app_root) };
    let docroot_tree = format!("{app_tree_prefix}{docroot_rel}");
    let health = if tree.has(&format!("{docroot_tree}index.php")) && platform.is_none() { "/index.php".to_string() } else { "/".to_string() };
    let name = request.repo.file_name().map_or_else(|| request.host.to_string(), |name| name.to_string_lossy().into_owned());
    let spec = sdtwrite::Spec {
        name: &name,
        host: request.host,
        detection,
        rules: &outcome.rules,
        statics: if detection.docroot.is_empty() { static_dirs(tree, detection.app_root.as_str()) } else { Vec::new() },
        health,
        router,
        set_up,
    };
    let generated = sdtwrite::sdt_toml(&spec);
    write(&out_dir.join("sdt.generated.toml"), generated.as_bytes())?;
    let edited = out_dir.join("sdt.toml");
    if !edited.exists() {
        write(&edited, generated.as_bytes())?;
    }
    let mut written = 0usize;
    if outcome.refusals.is_empty() {
        let app_dir = build_dir.join("app");
        write(&build_dir.join(BUILD_MARKER), b"azproxy package\n")?;
        let mut sdt_text = fs::read(&edited).map_err(|error| io(&edited, &error))?;
        let include_relay = outcome.sql == SqlMode::Handles || !outcome.planner.entries.is_empty();
        if include_relay {
            let manifest_bytes = manifest_toml(&outcome.planner.entries, false);
            // Copy only the handle-only manifest into build/; statements.text.toml stays strictly outside build/ and .sdt.
            write(&build_dir.join("statements.toml"), manifest_bytes.as_bytes())?;
            let sdt_str = String::from_utf8_lossy(&sdt_text);
            let has_relay = sdt_str.lines().any(|line| line.trim() == "[relay]");
            if !has_relay {
                sdt_text.extend_from_slice(sdtwrite::relay_toml(outcome.sql).as_bytes());
            }
            sdt_text = sdtwrite::for_relay(&String::from_utf8_lossy(&sdt_text)).into_bytes();
        }
        write(&build_dir.join("sdt.toml"), &sdt_text)?;
        let rewrite = outcome.sql == SqlMode::Handles;
        let made_static = outcome.old_php.facts.made_static();
        let (mut counts, mut changed) = (legacy::Counts::new(), 0usize);
        let plan = legacy::Plan { facts: &outcome.old_php.facts, made_static: &made_static, lenient: request.lenient };
        // The bytes of a PHP file as the build has them; `None` when it is copied as it is.
        let mut modern = |path: &str, bytes: Option<Vec<u8>>, source: &Tree| -> Option<Vec<u8>> {
            if !outcome.old_php.looked_at || !detect::is_php_path(path) {
                return bytes;
            }
            let read = match bytes {
                Some(bytes) => bytes,
                None => source.read(path)?,
            };
            let made = legacy::rewrite(&read, &plan, &mut counts);
            changed += usize::from(made.is_some());
            made
        };
        for file in tree.files.iter().filter(|file| file.path.starts_with(&app_tree_prefix)) {
            let relative = &file.path[app_tree_prefix.len()..];
            let target = app_dir.join(relative);
            let handles = if rewrite && file.path.ends_with(".php") { tree.read(&file.path).and_then(|bytes| outcome.planner.rewrite(&file.path, &bytes)) } else { None };
            let rewritten = modern(&file.path, handles.clone(), tree).or(handles);
            match rewritten {
                Some(bytes) => write(&target, &bytes)?,
                None => {
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent).map_err(|error| io(parent, &error))?;
                    }
                    fs::copy(tree.root.join(&file.path), &target).map_err(|error| io(&target, &error))?;
                }
            }
            written += 1;
        }
        if let Some(overlay) = overlay {
            for file in &overlay.files {
                match file.path.strip_prefix(&app_tree_prefix) {
                    Some(relative) => {
                        let target = app_dir.join(relative);
                        if let Some(parent) = target.parent() {
                            fs::create_dir_all(parent).map_err(|error| io(parent, &error))?;
                        }
                        match modern(&file.path, None, overlay) {
                            Some(bytes) => write(&target, &bytes)?,
                            None => {
                                fs::copy(overlay.root.join(&file.path), &target).map_err(|error| io(&target, &error))?;
                            }
                        }
                        written += 1;
                    }
                    None => outcome.warnings.push(format!("overlay {}: outside the app folder {}, not used", file.path, app_tree_prefix)),
                }
            }
        }
        let used_lenient = counts.contains_key("--lenient");
        (outcome.old_php.counts, outcome.old_php.changed) = (counts, changed);
        if let Some(platform) = platform {
            settle(&app_dir, tree, overlay, &outcome.detection, platform, &mut outcome.warnings)?;
        }
        let mut ini = sdtwrite::ini_text(&outcome.detection, &outcome.rules);
        let mut start = Start::of(platform);
        if outcome.old_php.looked_at {
            start.add_legacy(&outcome.old_php.facts, used_lenient);
        }
        if start.library.is_some() {
            write(&app_dir.join(compat::LIBRARY_NAME), compat::LIBRARY.as_bytes())?;
        }
        if start.is_needed() {
            start.then = take_prepend(&mut ini);
            write(&app_dir.join("azrun-start.php"), compat::start_php(&start).as_bytes())?;
            ini.push_str("auto_prepend_file = /app/azrun-start.php\n");
        }
        if let Some(script) = browser_check_script(&sdt_text) {
            let name = azlin_sdt::browser_check::file_name(&script);
            write(&app_dir.join(format!("{docroot_rel}{name}")), script.as_bytes())?;
            let old = take_prepend(&mut ini);
            let tag = azlin_sdt::browser_check::tag(&script, "/");
            write(&app_dir.join("azrun-prepend.php"), sdtwrite::prepend_php(&tag, old.as_deref()).as_bytes())?;
            ini.push_str("auto_prepend_file = /app/azrun-prepend.php\n");
            outcome.warnings.push(format!("the bars for old browsers and for a busy database are in the HTML of the app: {name} (browser_check = false and busy_banner = false in .azproxy/sdt.toml turn them off)"));
        }
        write(&app_dir.join("azrun.ini"), ini.as_bytes())?;
        if let Some(text) = router.then(|| sdtwrite::router_php(&outcome.rules, platform.map_or(&[], |platform| platform.scripts))).flatten() {
            write(&app_dir.join(format!("{docroot_rel}azrun-router.php")), text.as_bytes())?;
        }
        outcome.warnings.push(format!("the build has {written} files of the app in {}", app_dir.display()));
    }
    write(&out_dir.join("relay/migration.md"), report::migration(outcome).as_bytes())?;
    if outcome.old_php.looked_at {
        write(&out_dir.join("php-review.md"), review::text(&outcome.old_php.review).as_bytes())?;
    }
    write(&out_dir.join("report.txt"), report::text(outcome).as_bytes())?;
    Ok(())
}

/// Takes the line `auto_prepend_file` out of the settings text; its path.
fn take_prepend(ini: &mut String) -> Option<String> {
    let mut old = None;
    let mut kept = String::with_capacity(ini.len());
    for line in ini.lines() {
        match line.strip_prefix("auto_prepend_file = ") {
            Some(path) => old = Some(path.to_string()),
            None => {
                kept.push_str(line);
                kept.push('\n');
            }
        }
    }
    *ini = kept;
    old
}

/// The settings of a framework in the build: the file with the database (written when the site has none), the lines that name the
/// folders outside the app, and the patches of its row.
fn settle(app_dir: &Path, tree: &Tree, overlay: Option<&Tree>, detection: &Detection, platform: &frameworks::Platform, warnings: &mut Vec<String>) -> Result<(), Failure> {
    let served = if detection.docroot.is_empty() { app_dir.to_path_buf() } else { app_dir.join(&detection.docroot) };
    let set_up = frameworks::is_set_up(tree, overlay, detection);
    for settings in platform.settings {
        let base = if settings.in_app { app_dir } else { served.as_path() };
        let path = base.join(settings.path);
        let text = match (set_up, settings.written) {
            (true, _) if path.is_file() => fs::read(&path).map_err(|error| io(&path, &error))?,
            (false, Some(written)) => {
                warnings.push(format!("{}: written into the build, it reads the database from the environment (DB_HOST, DB_NAME, DB_USER in [run.env], the secret DB_PASSWORD)", settings.path));
                written.as_bytes().to_vec()
            }
            _ => continue,
        };
        let text = settings.tail.map_or_else(|| text.clone(), |tail| frameworks::with_tail(&text, tail));
        write(&path, &text)?;
    }
    if let Some(text) = tree.read(&frameworks::place(detection, ".env", true)).or_else(|| tree.read(&frameworks::place(detection, ".env.example", true))) {
        let written = |name: &str| platform.env.iter().chain(platform.database).any(|(known, _)| *known == name) || platform.secrets.contains(&name);
        let names: Vec<String> = frameworks::env_names(&text).into_iter().filter(|name| !written(name)).collect();
        if !names.is_empty() {
            warnings.push(format!(".env is not packaged. The names in it that [run.env] does not have yet: {}", names.join(", ")));
        }
    }
    for patch in platform.patches {
        let path = app_dir.join(patch.path);
        let Ok(text) = fs::read(&path) else { continue };
        match frameworks::patched(&text, patch) {
            Some(text) => write(&path, &text)?,
            None => warnings.push(format!("{}: no line starts with {:?}, so the folder for what the app writes was not set there", patch.path, patch.before)),
        }
    }
    let kept: Vec<&str> = platform.writable.iter().filter(|folder| !folder.moved).map(|folder| folder.path).collect();
    if !kept.is_empty() {
        warnings.push(format!("the app folder is read only: the files in {} are served, and new ones cannot be saved there", kept.join(", ")));
    }
    Ok(())
}

/// The script of the browser check that `sdt.toml` asks for (DESIGN 5.10), `None` when it is off or the text does not read
/// (the packaging of the build names the error).
fn browser_check_script(sdt_text: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(sdt_text).ok()?;
    let options = azlin_sdt::sitemeta::Options { mode: azlin_sdt::sitemeta::Mode::Author, program_version: azlin_sdt::pack::AZPROXY_VERSION.to_string() };
    let meta = azlin_sdt::sitemeta::parse(text, &options, &azlin_sdt::Limits::default()).ok()?;
    let baseline: Vec<&str> = match (&meta.package.browser_baseline, meta.package.browser_check) {
        (_, false) => Vec::new(),
        (Some(names), true) => names.iter().map(String::as_str).collect(),
        (None, true) => azlin_sdt::browser_check::server_baseline(),
    };
    (!baseline.is_empty() || meta.package.busy_banner).then(|| azlin_sdt::browser_check::script_with(&baseline, meta.package.busy_banner))
}

/// The key of the handles of a site: 32 random bytes in `sqlkeys/HOST.key` of the folder of azproxy (mode 0600), made once.
///
/// # Errors
///
/// A failure (74) for the disk, (78) for a key file that is not 32 bytes, (1) when the random source fails.
pub fn site_key(home: &Home, host: &str, rng: &mut dyn Rng) -> Result<Vec<u8>, Failure> {
    fs::create_dir_all(home.dir()).map_err(|error| io(home.dir(), &error))?;
    let dir = home.dir().join("sqlkeys");
    perm::make_private_dir(&dir)?;
    let path = dir.join(format!("{host}.key"));
    if path.exists() {
        let key = perm::read_capped(&path, 64)?;
        if key.len() != 32 {
            return Err(Failure::config("sql-key", format!("{} is not a key of 32 bytes: move it away, and the next package makes a new one (the handles of the site change)", path.display())));
        }
        return Ok(key);
    }
    let mut key = vec![0u8; 32];
    rng.fill(&mut key).map_err(|_| Failure::new(exit::FAILED, "random", "the random source of this computer failed"))?;
    perm::write_file(&path, &key, 0o600, false)?;
    Ok(key)
}

/// `azproxy package REPO [FILE.sdt] --site HOST` for a folder without `sdt.toml`.
///
/// # Errors
///
/// A usage failure (64) for flags that do not fit, a refusal (2) with the first refusal of the report, the failures of
/// [`package_folder`].
pub fn repo_command(parsed: &Parsed, env: &Env, home: &Home, limits: &Limits, (from, to): (&str, Option<&str>), out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let hosts = parsed.values("site");
    let &[host] = hosts.as_slice() else {
        return Err(Failure::usage(format!("package: {from} has no sdt.toml: name the one host it will serve with --site HOST (for example --site pages.example.org), and azproxy detects the site")));
    };
    if !crate::store::valid_site_name(host) {
        return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")));
    }
    let sql = match parsed.value("sql") {
        None | Some("text") => SqlMode::Text,
        Some("handles") => SqlMode::Handles,
        Some(other) => return Err(Failure::usage(format!("--sql {other:?}: the modes are text (the app sends its SQL, the server mode) and handles (the literal SQL is rewritten to the approved statements)"))),
    };
    let overlay = parsed.value("overlay").map(Path::new);
    if let Some(dir) = overlay {
        if !dir.is_dir() {
            return Err(Failure::usage(format!("--overlay {}: not a folder", dir.display())));
        }
    }
    let secret_ok: Vec<String> = parsed.values("secret-ok").iter().map(|ack| (*ack).to_string()).collect();
    let key = site_key(home, host, &mut OsRng)?;
    // The replace files of the clean-up hold the values: a private folder of azproxy on this computer, never the repository.
    let private_dir = home.dir().join("cleanup").join(host);
    let request = Request {
        repo: Path::new(from),
        host,
        overlay,
        secret_ok: &secret_ok,
        sql,
        site_key: &key,
        walk: WalkLimits::default(),
        scan: ScanLimits::default(),
        history: !parsed.has("no-history"),
        private_dir: Some(&private_dir),
        filter_repo: filter_repo_installed(),
        lenient: parsed.has("lenient"),
        fix_history: parsed.has("fix-history"),
    };
    let outcome = prepare(&request)?;
    say(out, &report::text(&outcome))?;
    let report_path = outcome.out_dir.join("report.txt");
    if let Some(first) = outcome.refusals.first() {
        return Err(Failure::new(
            exit::REFUSED,
            first.code,
            format!("{} ({} refused; the report is {}): {}. Way out: {}", from, outcome.refusals.len(), report_path.display(), first.text, first.fix),
        ));
    }
    let Some(to) = to.filter(|_| !parsed.has("dry-run")) else {
        say(out, &format!("Wrote {}. Next: azproxy package {from} FILE.sdt --site {host}\n", outcome.out_dir.display()))?;
        return Ok(exit::OK);
    };
    let version = parsed.value("version").map(|text| text.parse::<u64>().map_err(|_| Failure::usage("--version is a whole number"))).transpose()?;
    let allow: Vec<String> = parsed.values("allow").iter().map(|path| (*path).to_string()).collect();
    let built = package_folder(home, &FolderRequest { folder: &outcome.build_dir, out: Path::new(to), version, allow: &allow, now: env.now, valid_days: file_valid_days(parsed)? }, &limits.sdt, &mut OsRng)?;
    for note in &built.notes {
        let _ = writeln!(err, "azproxy: {note}");
    }
    for warning in &built.made.warnings {
        let _ = writeln!(err, "azproxy: warning: {warning}");
    }
    say(out, &made_text(from, to, &built.made, true))?;
    Ok(exit::OK)
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
