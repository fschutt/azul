//! `azproxy package <repo>` for a folder without `azproxy.json` (DESIGN 2): detect the site, scan it for secrets (the working tree and
//! the git history), translate `.htaccess`, find the SQL, and write what the packager needs into `<repo>/.azproxy/`:
//!
//! - `report.txt`: what was found, translated, refused (the terminal shows it too);
//! - `azproxy.json` (written anew by each run until a person changes it, then kept) and `azproxy.generated.json` (what this run detected);
//! - `relay/statements.toml` (the manifest: handles, no SQL), `relay/statements.text.toml` (the SQL by id, never packaged),
//!   `relay/migration.md` (every SQL site and the offered rewrite), `relay/mode.toml`;
//! - `build/`: `azproxy.json` and `app/`, the files of the app (rewritten to handles with `--sql handles`), the overlay, `azrun.ini`
//!   and the router. Written only when nothing was refused; `azproxy package <repo> FILE.sdt` then packs it.
//!
//! The files of the repository are read and never run, and never changed: everything goes into `.azproxy/`.

pub mod browser;
pub mod charset;
pub mod cleanup;
pub mod closed;
pub mod compat;
pub mod detect;
pub mod facts;
pub mod frameworks;
pub mod functions;
pub mod history;
pub mod hostfiles;
pub mod htaccess;
pub mod installs;
pub mod legacy;
pub mod oldini;
pub mod outline;
pub mod passwords;
pub mod phpscan;
pub mod places;
pub mod project;
pub mod propose;
pub mod quotes;
pub mod report;
pub mod review;
pub mod rewrite;
pub mod sdtwrite;
pub mod secrets;
pub mod serverside;
pub mod serverside_sets;
pub mod sitejson;
pub mod skeleton;
pub mod split;
pub mod startfile;
pub mod values;
pub mod walk;
pub mod workflow;

pub use azlin_sdt::recognise;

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
    packager::{file_valid_days, package_folder, say_made, FolderRequest, PhpRequest, Runtime},
    relay::backend::{BackendKind, ENGINES},
};

use self::{
    compat::Start,
    detect::{Detection, Framework, Refusal},
    facts::Facts,
    htaccess::{Effect, Front, Rules},
    oldini::Place,
    passwords::Password,
    phpscan::{Class, Site},
    quotes::Escaping,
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
    /// `--engine`: the database the code is written for.
    pub engine: BackendKind,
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
    /// `--allow`: files that go into the build although their name is one that stays here (`/wp-content/plugins/x/install.sql`).
    pub allow: &'a [String],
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
    /// Whether the code opens a database.
    pub uses_database: bool,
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
    /// Programs that write keys, for `[package] allow`.
    pub marks_only: Vec<String>,
    /// The clean-up commands of the live secrets.
    pub cleanup: cleanup::Plan,
    /// `.azproxy/fix-history.sh`, when `--fix-history` wrote it.
    pub fix_script: Option<PathBuf>,
    /// Warnings that nobody may miss: what was closed on the old server and is open now.
    pub loud: Vec<String>,
    /// The passwords of each `.htaccess` of the repository that the overlay has a copy of.
    under_overlay: Vec<Password>,
}

/// Whether the code of a site was looked at for what PHP 8 reads in another way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OldCode {
    /// The framework or `composer.json` asks for PHP 8, or the site is not PHP: nothing was looked at, and nothing is changed.
    #[default]
    MadeForPhp8,
    /// The code may be older: its files were read, the places are in the review, and the build changes what PHP 8 does not read.
    LookedAt,
}

/// The old code of a site: what its files say of each other, the places to look at, and how often each rewrite was made.
#[derive(Debug, Default)]
pub struct OldPhp {
    pub code: OldCode,
    pub facts: Facts,
    pub review: Review,
    pub counts: legacy::Counts,
    /// From [`Facts::made_static`].
    pub made_static: std::collections::HashSet<(String, String)>,
    /// Whether the old server escaped what visitors send, and by which line: then the build does it.
    pub escaping: Escaping,
    /// The files that the build changed.
    pub changed: usize,
}

/// The marker of a build folder that this program wrote; a build folder without it is never removed.
pub(super) const BUILD_MARKER: &str = ".azproxy-build";

fn io(path: &Path, error: &std::io::Error) -> Failure {
    Failure::io(&path.display().to_string(), error)
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| io(parent, &error))?;
    }
    fs::write(path, bytes).map_err(|error| io(path, &error))
}

/// The folders of the docroot that the proxy sends itself, for `[[routes.static]]`: without PHP, hidden files or copies of an editor, and
/// without a rule of `.htaccess` for one of their files. Every other folder goes through the router.
fn static_dirs(tree: &Tree, overlay: Option<&Tree>, docroot: &str, rules: &Rules) -> Vec<String> {
    let prefix = if docroot.is_empty() { String::new() } else { format!("{docroot}/") };
    let mut dirs: Vec<String> = Vec::new();
    for file in &tree.files {
        let Some(rest) = file.path.strip_prefix(&prefix) else { continue };
        let Some((dir, _)) = rest.split_once('/') else { continue };
        if !dirs.iter().any(|known| known == dir) && !dir.starts_with('.') && dir != "vendor" && dir != "node_modules" {
            dirs.push(dir.to_string());
        }
    }
    let guarded = |path: &str| {
        let lower = path.to_ascii_lowercase();
        detect::is_php_path(path) || path.contains("/.") || ["~", ".ini", ".bak", ".orig", ".save", ".swp", ".swo"].iter().any(|end| lower.ends_with(end))
    };
    dirs.retain(|dir| {
        let inside = format!("{prefix}{dir}/");
        let files: Vec<&str> = std::iter::once(tree).chain(overlay).flat_map(|source| &source.files).map(|file| file.path.as_str()).filter(|path| path.starts_with(&inside)).collect();
        let names: Vec<&str> = files.iter().filter_map(|path| path.rsplit('/').next()).collect();
        !files.iter().any(|path| guarded(path)) && rules.leaves_alone(&format!("/{dir}/"), &names)
    });
    dirs
}

/// What the `.htaccess` at `path` of the repository asks a password for.
fn passwords_in(tree: &Tree, path: &str, dir: &str) -> Vec<Password> {
    let mut rules = Rules::default();
    if let Some(bytes) = tree.read(path) {
        rules.read(path, dir, &String::from_utf8_lossy(&bytes));
    }
    rules.passwords
}

/// What the scan for secrets gave.
struct Scanned {
    findings: Vec<Finding>,
    /// The history scan with its findings taken out, and its time.
    history: Option<history::History>,
    millis: u128,
    /// Programs with the first line of a private key in a text, and no key.
    marks_only: Vec<String>,
    /// The scan ended at its cap: what comes after was not read, so the site cannot be packaged.
    stopped: bool,
}

/// Whether a file starts like a database of SQLite.
fn is_sqlite(mut open: impl std::io::Read) -> bool {
    let mut start = [0u8; 16];
    open.read_exact(&mut start).is_ok() && &start == b"SQLite format 3\0"
}

/// The secrets of the working tree, the overlay and the history. `stock` says of a finding that it is in code that is not the owner's: it
/// is shown and does not count.
fn scan_secrets(request: &Request<'_>, tree: &Tree, overlay: Option<&Tree>, stock: &dyn Fn(&Finding) -> bool, warnings: &mut Vec<String>) -> Scanned {
    let cap = request.scan.capped().max_findings;
    let mut scanned = Scanned { findings: Vec::new(), history: None, millis: 0, marks_only: Vec::new(), stopped: false };
    let (mut live, mut others) = (0usize, 0usize);
    let (mut databases, mut archives): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    'files: for source in std::iter::once(tree).chain(overlay) {
        for file in &source.files {
            // The build leaves out `*.sqlite` by itself.
            if !file.path.ends_with(".sqlite") && !frameworks::stays_here(&file.path) && source.open(&file.path).is_some_and(|open| is_sqlite(open)) {
                databases.push(&file.path);
            }
            if frameworks::is_archive(&file.path) && !frameworks::stays_here(&file.path) {
                archives.push(&file.path);
            }
            let found = match source.read(&file.path) {
                Some(bytes) => {
                    if secrets::has_marks_only(&file.path, &bytes) {
                        scanned.marks_only.push(file.path.clone());
                    }
                    secrets::scan_file(&file.path, &bytes, request.scan)
                }
                // Too large to be held: read in parts.
                None => source.open(&file.path).and_then(|open| secrets::scan_large(&file.path, open, 4 * 1024 * 1024, request.scan).ok()).unwrap_or_else(|| {
                    warnings.push(format!("{} could not be read for the scan for secrets", file.path));
                    secrets::scan_name(&file.path).into_iter().collect()
                }),
            };
            for mut finding in found {
                if finding.class == SecretClass::Live && stock(&finding) {
                    finding.class = SecretClass::Listed;
                }
                // One that is marked as public is no reason to stop.
                let count = if finding.class == SecretClass::Live && !finding.acked(request.secret_ok) { &mut live } else { &mut others };
                *count += 1;
                if *count <= cap || finding.class == SecretClass::Live {
                    scanned.findings.push(finding);
                }
            }
            if live > cap {
                scanned.stopped = true;
                break 'files;
            }
        }
    }
    if !databases.is_empty() {
        warnings.push(format!("{} SQLite databases are in the build with all their rows, and a visitor can load one unless its folder is closed: {}{}", databases.len(), databases.iter().take(8).copied().collect::<Vec<_>>().join(", "), if databases.len() > 8 { ", ..." } else { "" }));
    }
    if !archives.is_empty() {
        warnings.push(format!("{} archives are in the build, and nobody looked into them for a backup or a password: {}{}", archives.len(), archives.iter().take(8).copied().collect::<Vec<_>>().join(", "), if archives.len() > 8 { ", ..." } else { "" }));
    }
    if others > cap {
        warnings.push(format!("{others} places look like a secret and are none; {cap} of them are listed"));
    }
    if !request.history || scanned.stopped {
        return scanned;
    }
    let started = std::time::Instant::now();
    match history::scan_history(request.repo, request.scan, stock) {
        Ok(mut history) => {
            scanned.millis = started.elapsed().as_millis();
            if history.capped {
                warnings.push("the history is larger than a cap of the scan: see the History line of the report".to_string());
            }
            scanned.stopped = history.stopped;
            scanned.findings.append(&mut history.findings);
            scanned.history = Some(history);
        }
        Err(why) => warnings.push(why),
    }
    scanned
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
        warnings.push({
            let caps = request.walk.capped();
            format!("the repository has more than {} files or more than {} folders: the rest were not looked at", caps.max_files, caps.max_folders)
        });
    }
    for (path, why) in &tree.skipped {
        warnings.push(format!("{path}: left out, {why}"));
    }
    let detection = detect::detect(&tree, &overlay_paths);
    let mut refusals = detection.refusals.clone();
    // The files of a package manager (vendor/, node_modules/) are not the site's own: what is found there (test keys of a library) is
    // shown. The same for a name with a value beside it in a file that the release of the framework has; a key or a known token is refused there too.
    let served_dir = frameworks::place(&detection, "", false);
    let app_dir = frameworks::place(&detection, "", true);
    let packages = package_folders(&tree);
    let stock = |finding: &Finding| {
        // A key with a form of its own is one in a package too; what a package has under a name is its tests and its texts.
        if secrets::is_proven(finding.kind) {
            return false;
        }
        let inside = finding.path.strip_prefix(&served_dir).unwrap_or(&finding.path);
        // The sample of WordPress is filled in on many sites: the scan knows its own words (`secrets::WORDPRESS_SAMPLE`).
        let is_own = |framework: &Framework, inside: &str| frameworks::is_own_file(framework, inside) && !inside.ends_with(secrets::WORDPRESS_SAMPLE);
        packages.iter().any(|dir| finding.path.starts_with(dir)) || finding.path.contains("node_modules/") || secrets::BY_NAME.contains(&finding.kind) && (is_own(&detection.framework, inside) || detection.inner.as_ref().is_some_and(|(dir, framework)| finding.path.strip_prefix(&format!("{dir}/")).is_some_and(|inside| is_own(framework, inside))))
    };
    let Scanned { findings: mut secrets_found, history: history_scan, millis: history_millis, marks_only, stopped } = scan_secrets(request, &tree, overlay.as_ref(), &stock, &mut warnings);
    if stopped {
        refusals.push(Refusal {
            code: "pkg-secret-scan",
            text: format!("more than {} secrets that look live: the scan ended there, and later files were not read", request.scan.capped().max_findings),
            fix: "take out or mark the ones in the report (--secret-ok PATH marks a whole file), and package again".to_string(),
        });
    }
    let kept_out = frameworks::env_files_kept_out(&tree, &app_dir, &detection.framework, &secrets_found);
    let mut vendored = 0usize;
    for finding in &mut secrets_found {
        if finding.class == SecretClass::Live && kept_out.iter().any(|(path, kept)| *path == finding.path && kept.lets_through(finding)) {
            finding.class = SecretClass::Listed;
        }
        vendored += usize::from(finding.class == SecretClass::Listed);
    }
    let live: Vec<&Finding> = secrets_found.iter().filter(|finding| finding.class == SecretClass::Live && !finding.acked(request.secret_ok)).collect();
    if vendored > 0 {
        warnings.push(format!("{vendored} secret-like findings in files of a package manager (vendor/, node_modules/), in the framework's own code, in words of the program or in a .env file that is not packaged: listed in the report, not refused"));
    }
    let mut cleanup_plan = cleanup::Plan::default();
    if !live.is_empty() {
        let in_history = live.iter().any(|finding| finding.commit.is_some());
        let shown: Vec<String> = live.iter().take(8).map(|finding| format!("{} ({})", finding.place(), finding.kind)).collect();
        let mut fix = "rotate each one, move its value to the secret file of the site on the proxy and read it with getenv(NAME) (the report has the commands); or, when one is public by design, mark it with --secret-ok PATH:LINE".to_string();
        if detection.framework.platform().is_some_and(|platform| platform.id == "joomla") && live.iter().any(|finding| finding.path.ends_with("configuration.php")) {
            fix = format!("rotate each one; {}; or, when one is public by design, mark it with --secret-ok PATH:LINE", without_password(&detection.framework));
        }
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
    let rows = || std::iter::once(&detection.framework).chain(detection.inner.iter().map(|(_, framework)| framework)).filter_map(Framework::platform);
    let mut rules = Rules { known: rows().flat_map(|platform| platform.htaccess_known).copied().collect(), ..Rules::default() };
    if let Some(settings) = detection.framework.platform().and_then(|platform| platform.settings.iter().find(|settings| !settings.in_app && settings.written.is_none())).filter(|_| !frameworks::is_set_up(&tree, overlay.as_ref(), &detection)) {
        refusals.push(Refusal {
            code: "pkg-no-settings",
            text: format!("{} is not in the repository (or empty), and the installer of {} cannot write it: the app folder is read only on the proxy", settings.path, detection.framework.name()),
            fix: format!("install the site where it is now, and give its {} with --overlay DIR; {}", settings.path, without_password(&detection.framework)),
        });
    }
    let mut old_php = OldPhp::default();
    let mut sites: Vec<(String, Site)> = Vec::new();
    let mut uses_database = false;
    let mut planner = Planner::new(request.site_key, "main", request.engine);
    let app_prefix = if detection.app_root.is_empty() { String::new() } else { format!("{}/", detection.app_root) };
    let served = format!("{app_prefix}{}", if detection.docroot.is_empty() { String::new() } else { format!("{}/", detection.docroot) });
    let mut under_overlay: Vec<Password> = Vec::new();
    if detection.framework.is_php() {
        // A file of the overlay lies over the one of the repository.
        let laid = |path: &str| overlay.as_ref().filter(|laid| laid.has(path));
        let of_overlay = overlay.iter().flat_map(|laid| laid.files.iter().filter(|file| !tree.has(&file.path)));
        // One that was left out (a link) may close a folder or switch something on, and nobody read it.
        for (path, why) in std::iter::once(&tree).chain(&overlay).flat_map(|source| &source.skipped) {
            let name = path.rsplit('/').next().unwrap_or("");
            if (name == ".htaccess" || oldini::is_name(name)) && Place::of(path, &served) != Place::Elsewhere && !tree.has(path) && laid(path).is_none() {
                refusals.push(Refusal { code: "pkg-settings-unread", text: format!("{path} is {why}: nobody knows what it closes or switches on"), fix: "put the file itself there, or give it with --overlay DIR".to_string() });
            }
        }
        let mut waiting = oldini::Waiting::new();
        // The last file above the served folder that closes everything below it, and the rows of all of them that are for files by name.
        let (mut shut, mut from_above) = (None, Vec::new());
        // What an `.htaccess` of the repository asks a password for that has a copy in the overlay.
        let before = &mut under_overlay;
        for file in tree.files.iter().chain(of_overlay) {
            let name = file.path.rsplit('/').next().unwrap_or("");
            let is_ini = oldini::is_name(name);
            let place = Place::of(&file.path, &served);
            if !is_ini && name != ".htaccess" && name != "_htaccess" || place != Place::Above && !file.path.starts_with(&app_prefix) {
                continue;
            }
            // The files of a package manager are denied as a whole.
            if detection.docroot.is_empty() && file.path.strip_prefix(&served).is_some_and(|inside| inside.starts_with("vendor/")) {
                continue;
            }
            if place == Place::Elsewhere {
                warnings.push(format!("{}: outside the served folder, not read", file.path));
                continue;
            }
            let Some(text) = laid(&file.path).unwrap_or(&tree).read(&file.path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()) else {
                refusals.push(Refusal {
                    code: "pkg-settings-unread",
                    text: format!("{} cannot be read or is too large: nobody knows what it closes or switches on", file.path),
                    fix: "make it a file that this account can read, or take it out".to_string(),
                });
                continue;
            };
            if is_ini {
                oldini::take(&mut rules, &mut waiting, &mut old_php.review, &file.path, place, &text);
                continue;
            }
            let Some(inside) = file.path.strip_prefix(&served) else {
                // Apache read it for the folders below as well.
                let mut above = Rules::default();
                above.read(&file.path, "/", &text);
                let says_nothing = above.quotes.is_empty() && above.starts.is_empty() && above.sign_ins.is_empty() && above.access.is_empty();
                warnings.push(format!("{}: outside the served folder, {}", file.path, if says_nothing || name == "_htaccess" { "not read" } else { "only what it says of who may read, of magic_quotes and of a start file counts" }));
                if name == ".htaccess" {
                    match above.access.iter().rev().find(|row| row.files.is_none()).map(|row| row.effect) {
                        Some(Effect::Deny) => shut = Some(file.path.clone()),
                        Some(Effect::Allow) => shut = None,
                        Some(Effect::NoScripts) | None => {}
                    }
                    from_above.extend(above.access.drain(..).filter(|row| row.files.is_some()));
                    rules.sign_ins.append(&mut above.sign_ins);
                    rules.passwords.append(&mut above.passwords);
                    if laid(&file.path).is_some() {
                        before.extend(passwords_in(&tree, &file.path, "/"));
                    }
                    rules.quotes.append(&mut above.quotes);
                    rules.starts.append(&mut above.starts);
                }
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
            rules.read(&file.path, &dir, &text);
            if laid(&file.path).is_some() {
                before.extend(passwords_in(&tree, &file.path, &dir));
            }
        }
        // Many frameworks close their top folder and open the served one again. Where nobody opens it, the whole site was closed.
        if let Some(path) = shut.filter(|_| !rules.access.iter().any(|row| row.dir == "/" && row.files.is_none() && row.effect == Effect::Allow)) {
            refusals.push(Refusal {
                code: "pkg-closed",
                text: format!("{path} closes the whole site, and no .htaccess of the served folder opens it again"),
                fix: "package with --overlay DIR, a folder beside the repository with a copy of that file without these lines, when everybody may see the site".to_string(),
            });
        }
        from_above.append(&mut rules.access);
        rules.access = from_above;
        rules.finish();
        oldini::settle(&mut rules, waiting, &mut old_php.review);
        let site = startfile::Site { has: &|path| tree.has(path) || overlay.as_ref().is_some_and(|laid| laid.has(path)), app: &app_prefix, served: &served };
        for when in startfile::ALL {
            match startfile::settle(&rules.starts, when, &site) {
                Ok(Some(path)) => rules.ini.push((when.key().to_string(), path)),
                Ok(None) => {}
                Err(refusal) => refusals.push(refusal),
            }
        }
        // A note never repeats a word of a line that holds a secret: only its place is shown.
        let secret_places: Vec<String> = secrets_found.iter().filter(|finding| finding.commit.is_none()).map(Finding::place).collect();
        for note in rules.refused.iter_mut().chain(rules.dropped.iter_mut()) {
            if secret_places.contains(&note.place) {
                note.text = "this line holds a secret (see Secrets); it is not shown and not translated".to_string();
            }
        }
        for (dir, script) in frameworks::fronts_in(&tree, &detection).into_iter().chain(frameworks::fronts_without_rules(&tree, &detection)) {
            if !rules.fronts.iter().any(|front| front.dir == dir) {
                rules.fronts.push(Front { dir, script, param: None });
            }
        }
        // With the front controllers that no .htaccess names: they lead to a closed script as well.
        match passwords::settle(&rules.passwords, &rules.pages, &rules.fronts) {
            Ok(require) => rules.require = require,
            Err(refusal) => refusals.push(refusal),
        }
        for note in &rules.refused {
            refusals.push(Refusal { code: "pkg-htaccess", text: format!("{}: {}", note.place, note.text.replace("sdt.toml", "azproxy.json")), fix: "package with --overlay DIR, a folder beside the repository with a copy of that .htaccess without this line, and write what it did into .azproxy/azproxy.json; the old server must not get the copy".to_string() });
        }
        uses_database = detect::requires_a_database(&tree, &detection.app_root)
            || overlay.as_ref().is_some_and(|laid| laid.files.iter().filter(|file| detect::is_php_code(&file.path)).filter_map(|file| laid.read(&file.path)).any(|bytes| detect::opens_a_database(&bytes, &phpscan::lex(&bytes, true))));
        for relative in &detection.php_files {
            let path = format!("{app_prefix}{relative}");
            let Some(bytes) = tree.read(&path) else { continue };
            let lexed = phpscan::lex(&bytes, true);
            let found = phpscan::sites(&bytes, &lexed);
            uses_database |= !found.is_empty() || detect::opens_a_database(&bytes, &lexed);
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
            text: format!("this is no PHP site ({})", detection.framework.name()),
            fix: "azproxy package FOLDER FILE.sdt --site HOST packages finished pages".to_string(),
        });
    }
    old_php.escaping = Escaping::of(&rules.quotes);
    old_php.review.quotes(&rules.quotes, &old_php.escaping);
    // A site that asks for the escaping has old code, whatever its composer.json says.
    if detection.framework.is_php() && (old_php.escaping.is_needed() || !detect::is_for_php_8(&tree, &detection)) {
        old_php.code = OldCode::LookedAt;
        // The code of the packages (vendor/) is changed as well, so its classes count; only the site's own code is reviewed.
        let sources = || std::iter::once(&tree).chain(overlay.as_ref()).flat_map(|source| source.files.iter().filter(|file| file.path.starts_with(&app_prefix) && detect::is_php_code(&file.path)).map(|file| (file.path.as_str(), source.read(&file.path))));
        let own = |path: &str| {
            let inside = path.strip_prefix(&served).unwrap_or(path);
            !inside.starts_with("vendor/") && !inside.contains("/vendor/") && !frameworks::is_own_file(&detection.framework, inside)
        };
        let mut charsets = charset::Charsets::default();
        let mut unread: Vec<&str> = Vec::new();
        for (path, bytes) in sources() {
            let Some(bytes) = bytes else {
                unread.push(path);
                if old_php.escaping.is_needed() {
                    old_php.review.add("not-escaped", path, 1, "the file is not read");
                }
                continue;
            };
            if old_php.escaping.is_needed() {
                for (line, what) in quotes::unescaped(&bytes) {
                    old_php.review.add("not-escaped", path, line, what);
                }
            }
            old_php.facts.add(&bytes, own(path));
            if own(path) {
                charsets.add(path, &bytes);
            }
        }
        if let Some(set) = charsets.old_set().filter(|_| rules.ini.iter().all(|(key, _)| !key.eq_ignore_ascii_case("default_charset"))) {
            warnings.push(format!("the letters of the site are in {set}, not in UTF-8: default_charset = {set} in the settings of PHP"));
            rules.ini.push(("default_charset".to_string(), set));
        }
        if let (true, Some(path)) = (charsets.is_mixed(), &charsets.first_other) {
            old_php.review.mixed_charsets(path);
        }
        old_php.made_static = old_php.facts.made_static();
        if !unread.is_empty() {
            warnings.push(format!("{} PHP files cannot be read or are too large, so they are in the build as they are, unchanged for PHP 8: {}{}", unread.len(), unread.iter().take(8).copied().collect::<Vec<_>>().join(", "), if unread.len() > 8 { ", ..." } else { "" }));
        }
        for (path, bytes) in sources().filter(|(path, _)| own(path)).filter_map(|(path, bytes)| Some((path, bytes?))) {
            old_php.review.file(path, &bytes, &old_php.facts, &old_php.made_static, request.lenient);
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
        uses_database,
        planner,
        sql: request.sql,
        refusals,
        warnings,
        out_dir,
        build_dir,
        history: history_scan,
        history_millis,
        marks_only,
        cleanup: cleanup_plan,
        fix_script: None,
        loud: Vec::new(),
        under_overlay,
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
    let (manifest, texts) = outcome.planner.halves();
    write(&out_dir.join("relay/statements.toml"), manifest.as_bytes())?;
    write(&out_dir.join("relay/statements.text.toml"), texts.as_bytes())?;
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
    let app_tree_prefix = if detection.app_root.is_empty() { String::new() } else { format!("{}/", detection.app_root) };
    let docroot_tree = format!("{app_tree_prefix}{docroot_rel}");
    let health = if tree.has(&format!("{docroot_tree}index.php")) && platform.is_none() { "/index.php".to_string() } else { "/".to_string() };
    let name = request.repo.file_name().map_or_else(|| request.host.to_string(), |name| name.to_string_lossy().into_owned());
    let spec = sdtwrite::Spec {
        name: &name,
        host: request.host,
        detection,
        rules: &outcome.rules,
        statics: if detection.docroot.is_empty() { static_dirs(tree, overlay, detection.app_root.as_str(), &outcome.rules) } else { Vec::new() },
        health,
        allow: frameworks::allowed_names(tree, detection, &outcome.marks_only),
        set_up,
        uses_database: outcome.uses_database,
    };
    if let Some((dir, _)) = detection.inner.as_ref().filter(|(_, framework)| *framework == Framework::WordPress) {
        outcome.warnings.push(format!("the package has no setup step for the WordPress in {dir}/, and its installer is left out: it needs its wp-config.php and a database that is set up"));
    }
    let generated = sitejson::of_tables(&sdtwrite::sdt_toml(&spec))?;
    let (taken_over, is_kept) = sitejson::write_both(&out_dir, &generated)?;
    outcome.warnings.extend(taken_over);
    if is_kept {
        // A folder that the proxy may send itself: the build has none where only one folder of the app is served, and a person may name them.
        let clean = static_dirs(tree, overlay, docroot_tree.trim_end_matches('/'), &outcome.rules);
        let (refused, notes) = old_settings(&out_dir, &generated, &clean)?;
        outcome.refusals.extend(refused);
        outcome.warnings.extend(notes);
    }
    outcome.loud = passwords::left_open(&outcome.under_overlay, &sitejson::edited(&out_dir)?.meta);
    let mut written = 0usize;
    if outcome.refusals.is_empty() {
        let app_dir = build_dir.join("app");
        write(&build_dir.join(BUILD_MARKER), b"azproxy package\n")?;
        let mut sdt_text = sitejson::edited(&out_dir)?.signed.into_bytes();
        let include_relay = outcome.sql == SqlMode::Handles || !outcome.planner.entries.is_empty();
        if include_relay {
            // Copy only the handle-only manifest into build/; statements.text.toml stays strictly outside build/ and .sdt.
            write(&build_dir.join("statements.toml"), manifest.as_bytes())?;
            let sdt_str = String::from_utf8_lossy(&sdt_text);
            let has_relay = sdt_str.lines().any(|line| line.trim() == "[relay]");
            if !has_relay {
                sdt_text.extend_from_slice(sdtwrite::relay_toml(outcome.sql).as_bytes());
            }
            sdt_text = sdtwrite::for_relay(&String::from_utf8_lossy(&sdt_text)).into_bytes();
        }
        write(&build_dir.join(azlin_sdt::sitefile::FILE), sitejson::of_tables(&String::from_utf8_lossy(&sdt_text))?.as_bytes())?;
        let rewrite = outcome.sql == SqlMode::Handles;
        // Only the release's own files may be dumps: the tables of an installer.
        let asked = |path: &str| path.strip_prefix(&app_tree_prefix).is_some_and(|inside| request.allow.iter().any(|allowed| allowed.trim_start_matches('/') == inside));
        // The documents of a library with a sample key in them: no page needs one, and the packer refuses a file with a key.
        let packages = package_folders(tree);
        let is_document = |path: &str| [".md", ".rst", ".txt", ".markdown"].iter().any(|end| path.to_ascii_lowercase().ends_with(end));
        let samples: Vec<&str> = outcome.secrets.iter().filter(|finding| finding.commit.is_none() && finding.kind.starts_with("private-key") && is_document(&finding.path) && packages.iter().any(|dir| finding.path.starts_with(dir))).map(|finding| finding.path.as_str()).collect();
        let left_out = |path: &str| samples.contains(&path) || frameworks::stays_here(path) && !asked(path) && !path.strip_prefix(&docroot_tree).is_some_and(|inside| frameworks::is_own_file(&detection.framework, inside));
        let mut left: Vec<&str> = tree.files.iter().chain(overlay.into_iter().flat_map(|laid| &laid.files)).map(|file| file.path.as_str()).filter(|path| path.starts_with(&app_tree_prefix) && left_out(path)).collect();
        left.sort_unstable();
        if !left.is_empty() {
            outcome.warnings.push(format!("{} files are not in the build (.env files, copies, dumps, version control, how a person signs in; --allow /PATH takes one in that the site needs): {}{}", left.len(), left.iter().take(8).copied().collect::<Vec<_>>().join(", "), if left.len() > 8 { ", ..." } else { "" }));
        }
        let (mut counts, mut changed) = (legacy::Counts::new(), 0usize);
        let plan = legacy::Plan { facts: &outcome.old_php.facts, made_static: &outcome.old_php.made_static, lenient: request.lenient, escaping: &outcome.old_php.escaping };
        // The bytes of a PHP file as the build has them; `None` when it is copied as it is.
        let mut modern = |path: &str, bytes: Option<Vec<u8>>, source: &Tree| -> Option<Vec<u8>> {
            if outcome.old_php.code == OldCode::MadeForPhp8 || !detect::is_php_code(path) {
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
        for file in tree.files.iter().filter(|file| file.path.starts_with(&app_tree_prefix) && !left_out(&file.path)) {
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
            for file in overlay.files.iter().filter(|file| !left_out(&file.path)) {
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
        if outcome.old_php.code == OldCode::LookedAt {
            start.add_legacy(&outcome.old_php.facts, used_lenient, &outcome.old_php.escaping);
        }
        if let Some((name, text)) = frameworks::of_template(&outcome.detection).first {
            write(&app_dir.join(name), text.as_bytes())?;
            start.of_template = Some(name);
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
            write(&app_dir.join("azrun-prepend.php"), sdtwrite::prepend_php(&tag, "azl-check.", old.as_deref()).as_bytes())?;
            ini.push_str("auto_prepend_file = /app/azrun-prepend.php\n");
            outcome.warnings.push(format!("the bars for old browsers and for a busy database are in the HTML of the app: {name} (\"browser_check\": false and \"busy_banner\": false under package in .azproxy/azproxy.json turn them off)"));
        }
        write(&app_dir.join("azrun.ini"), ini.as_bytes())?;
        let meta = author_part(&sdt_text);
        let (deny, preview_only) = meta.as_ref().map_or((&outcome.rules.deny[..], &[][..]), |meta| (&meta.routes.deny[..], &meta.routes.preview_only[..]));
        let router = sdtwrite::router_php(&outcome.rules, deny, preview_only, platform.map_or(&[], |platform| platform.scripts), &outcome.detection.docroot, &start.escaping);
        write(&app_dir.join(format!("{docroot_rel}{}", sdtwrite::ROUTER_NAME)), router.as_bytes())?;
        write(&app_dir.join(sdtwrite::ROUTE_LIBRARY_NAME), sdtwrite::ROUTE_LIBRARY.as_bytes())?;
        if let Some(ready) = frameworks::setup_of(&outcome.detection) {
            write(&app_dir.join(azlin_sdt::setups::FILE), ready.text.as_bytes())?;
        }
        outcome.warnings.push(format!("the build has {written} files of the app in {}", app_dir.display()));
    }
    write(&out_dir.join("relay/migration.md"), report::migration(outcome).as_bytes())?;
    if outcome.old_php.code == OldCode::LookedAt || !outcome.old_php.review.counts.is_empty() {
        write(&out_dir.join("php-review.md"), review::text(&outcome.old_php.review).as_bytes())?;
    }
    write(&out_dir.join("report.txt"), report::text(outcome).as_bytes())?;
    Ok(())
}

/// What an `azproxy.json` that a person changed has to say before it is packed again: the router has to be asked, and the proxy must not send
/// a folder by itself that has rules or scripts now (`clean` are the ones without). Refusals, and notes for what it does not have.
fn old_settings(out_dir: &Path, generated: &str, clean: &[String]) -> Result<(Vec<Refusal>, Vec<String>), Failure> {
    let kept = sitejson::edited(out_dir)?.meta;
    let mut refused = Vec::new();
    let new = match azlin_sdt::sitefile::parse(generated, azlin_sdt::pack::AZPROXY_VERSION) {
        Ok(site) => site.meta,
        Err(why) => {
            // Nothing to hold the changed file against, so nobody knows whether it opens something.
            refused.push(Refusal { code: "pkg-old-settings", text: format!("the settings that this run made cannot be read: {why}"), fix: "send this line and .azproxy/azproxy.generated.json to the makers of azproxy".to_string() });
            return Ok((refused, Vec::new()));
        }
    };
    let path = out_dir.join(azlin_sdt::sitefile::FILE);
    let text = fs::read_to_string(&path).map_err(|error| io(&path, &error))?;
    let mut refuse = |text: String| refused.push(Refusal { code: "pkg-old-settings", text, fix: format!("take the lines from .azproxy/{}, or delete .azproxy/azproxy.json: the next run writes it anew", sitejson::GENERATED) });
    let line_of = |part: &str| text.lines().position(|line| line.contains(part)).map_or(0, |at| at + 1);
    let asks = |meta: &azlin_sdt::sitemeta::SiteMeta| meta.run.as_ref().is_some_and(|run| run.command.iter().any(|word| word.ends_with(sdtwrite::ROUTER_NAME)));
    if asks(&new) && !asks(&kept) {
        refuse(format!(".azproxy/azproxy.json:{}: the command does not name the router, so no rule of .htaccess is asked", line_of("\"command\"")));
    }
    let is_clean = |prefix: &str| new.routes.statics.iter().any(|other| other.prefix == prefix) || clean.iter().any(|dir| prefix.starts_with(&format!("/{dir}/")));
    for route in kept.routes.statics.iter().filter(|route| route.from == azlin_sdt::sitemeta::Source::Tree && !is_clean(&route.prefix)) {
        refuse(format!(".azproxy/azproxy.json:{}: the proxy sends {} by itself, and the folder has scripts, rules or hidden files now", line_of(&route.prefix), route.prefix));
    }
    let open: Vec<&str> = new.access.iter().flat_map(|access| &access.require).filter(|pattern| !passwords::is_closed(&kept, pattern)).map(String::as_str).collect();
    if !open.is_empty() {
        refuse(format!(".azproxy/azproxy.json:{}: the old server asks for a password at {}, and access does not close it", line_of("\"access\""), open.join(", ")));
    }
    let missing = |what: &str, items: Vec<String>| (!items.is_empty()).then(|| format!(".azproxy/azproxy.json was changed by hand and is kept; the {what} do not have: {}", items.join(", ")));
    let closed = |pattern: &&String| !kept.routes.deny.contains(*pattern) && !kept.routes.preview_only.contains(*pattern);
    let runs = new.run.as_ref().zip(kept.run.as_ref());
    let notes = [
        missing("variables in run.env", runs.iter().flat_map(|(new, kept)| new.env.iter().filter(|(name, _)| !kept.env.iter().any(|(have, _)| have == name))).map(|(name, _)| name.clone()).collect()),
        missing("settings in run", runs.iter().flat_map(|(new, kept)| [("processes", new.processes != kept.processes), ("cookies", new.cookies != kept.cookies)]).filter(|(_, differs)| *differs).map(|(name, _)| name.to_string()).collect()),
        missing("denied paths", new.routes.deny.iter().filter(closed).cloned().collect()),
        missing("paths for a preview only", new.routes.preview_only.iter().filter(closed).cloned().collect()),
        missing("redirects", new.redirects.iter().filter(|rule| !kept.redirects.iter().any(|other| other.from == rule.from)).map(|rule| rule.from.clone()).collect()),
        missing("headers", new.headers.iter().filter(|rule| !kept.headers.contains(rule)).flat_map(|rule| rule.set.iter().map(|(name, _)| format!("{name} for {}", rule.pattern))).collect()),
        missing("error pages", (new.routes.not_found != kept.routes.not_found).then(|| new.routes.not_found.clone()).into_iter().collect()),
    ];
    Ok((refused, notes.into_iter().flatten().collect()))
}

/// The folders of a package manager: `vendor/` with the loader of composer in it. A folder with that name alone is the owner's.
fn package_folders(tree: &Tree) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for file in &tree.files {
        for mark in ["vendor/autoload.php", "vendor/composer/installed.json", "vendor/composer/autoload_real.php"] {
            if let Some(before) = file.path.strip_suffix(mark).filter(|before| before.is_empty() || before.ends_with('/')) {
                // A plugin that gives the packages names of its own keeps them beside it.
                for dir in [format!("{before}vendor/"), format!("{before}vendor_prefixed/")] {
                    if !out.contains(&dir) {
                        out.push(dir);
                    }
                }
            }
        }
    }
    out
}

/// The site file as the packer reads it; `None` when it does not read (the packaging of the build names the error).
fn author_part(sdt_text: &[u8]) -> Option<azlin_sdt::sitemeta::SiteMeta> {
    let options = azlin_sdt::sitemeta::Options { mode: azlin_sdt::sitemeta::Mode::Author, program_version: azlin_sdt::pack::AZPROXY_VERSION.to_string() };
    azlin_sdt::sitemeta::parse(std::str::from_utf8(sdt_text).ok()?, &options, &azlin_sdt::Limits::default()).ok()
}

/// Takes the line `auto_prepend_file` out of the settings text; its path.
fn take_prepend(ini: &mut String) -> Option<String> {
    let mut old = None;
    let mut kept = String::with_capacity(ini.len());
    for line in ini.lines() {
        match line.strip_prefix("auto_prepend_file = ") {
            Some(path) => old = Some(path.to_string()).filter(|path| !path.is_empty()),
            None => {
                kept.push_str(line);
                kept.push('\n');
            }
        }
    }
    *ini = kept;
    old
}

/// How a settings file gets its password without holding it. Joomla's is a class, and a property of a class cannot call `getenv`.
fn without_password(framework: &Framework) -> &'static str {
    if matches!(framework, Framework::Joomla { .. }) {
        "leave $password (and $secret, $smtppass) empty in it and write into class JConfig: public function __construct() { $this->password = (string) getenv('DB_PASSWORD'); }"
    } else {
        "read the password in it with getenv('DB_PASSWORD')"
    }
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
                warnings.push(format!("{}: written into the build, it reads the database from the environment (DB_HOST, DB_NAME, DB_USER in run.env, the secret DB_PASSWORD)", settings.path));
                written.as_bytes().to_vec()
            }
            _ => continue,
        };
        let text = settings.tail.map_or_else(|| text.clone(), |tail| frameworks::with_tail(&text, tail));
        write(&path, &text)?;
    }
    if platform.env.iter().any(|(name, _)| ["MAIL_HOST", "MAILER_DSN"].contains(name)) {
        warnings.push("the app sends its mails through the mail server that you name with azproxy mail set; until then each mail is an error in the app".to_string());
    }
    if let Some(text) = tree.read(&frameworks::place(detection, ".env", true)).or_else(|| tree.read(&frameworks::place(detection, ".env.example", true))) {
        let has = |name: &str| platform.env.iter().chain(platform.database).any(|(known, _)| *known == name) || platform.secrets.contains(&name);
        // The app runner gives an app with this user name the password of the mail door.
        let written = |name: &str| has(name) || (name == "MAIL_PASSWORD" && has("MAIL_USERNAME"));
        let names: Vec<String> = frameworks::env_names(&text).into_iter().filter(|name| !written(name)).collect();
        if !names.is_empty() {
            warnings.push(format!(".env is not packaged. The names in it that run.env of azproxy.json does not have yet: {}", names.join(", ")));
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

/// The script of the browser check that the site file asks for (DESIGN 5.10), `None` when it is off or the text does not read
/// (the packaging of the build names the error).
fn browser_check_script(sdt_text: &[u8]) -> Option<String> {
    let meta = author_part(sdt_text)?;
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

/// `azproxy package REPO [FILE.sdt] --site HOST` for a folder without `azproxy.json`.
///
/// # Errors
///
/// A usage failure (64) for flags that do not fit, a refusal (2) with the first refusal of the report, the failures of
/// [`package_folder`].
pub fn repo_command(parsed: &Parsed, env: &Env, home: &Home, limits: &Limits, (from, to): (&str, Option<&str>), out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let hosts = parsed.values("site");
    let &[host] = hosts.as_slice() else {
        return Err(Failure::usage(format!("package: {from} has no azproxy.json: name the one host it will serve with --site HOST (for example --site pages.example.org), and azproxy detects the site")));
    };
    if !crate::store::valid_site_name(host) {
        return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")));
    }
    let sql = match parsed.value("sql") {
        None | Some("text") => SqlMode::Text,
        // The code would call its statements by handle, and nothing between the app and its database knows a handle.
        Some("handles") => return Err(Failure::usage("--sql handles is not built: the app sends its own SQL to its database (azproxy relay bind), and the pages call approved statements (azproxy relay add)")),
        Some(other) => return Err(Failure::usage(format!("--sql {other:?}: the mode is text (the app sends its SQL)"))),
    };
    let engine = parsed.value("engine").map_or(Some(BackendKind::MySql), |word| BackendKind::from_word(word).filter(|_| ENGINES.contains(&word)));
    let engine = engine.ok_or_else(|| Failure::usage(format!("package: --engine is one of {}", ENGINES.join(", "))))?;
    let overlay = parsed.value("overlay").map(Path::new);
    if let Some(dir) = overlay {
        if !dir.is_dir() {
            return Err(Failure::usage(format!("--overlay {}: not a folder", dir.display())));
        }
    }
    let allow: Vec<String> = parsed.values("allow").iter().map(|path| (*path).to_string()).collect();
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
        engine,
        site_key: &key,
        walk: WalkLimits::default(),
        scan: ScanLimits::default(),
        history: !parsed.has("no-history"),
        private_dir: Some(&private_dir),
        filter_repo: filter_repo_installed(),
        allow: &allow,
        lenient: parsed.has("lenient"),
        fix_history: parsed.has("fix-history"),
    };
    let outcome = prepare(&request)?;
    say(out, &report::text(&outcome))?;
    for line in &outcome.loud {
        // drop: a reader that went away ends no command that is under way, and the report has the line too
        let _ = writeln!(err, "{}", env.red(&format!("azproxy: {line}")));
    }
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
    let built = package_folder(home, &FolderRequest { folder: &outcome.build_dir, out: Path::new(to), version, allow: &allow, now: env.now, valid_days: file_valid_days(parsed)?, php: PhpRequest { runtime: Runtime::of(parsed.value("php-runtime"), home, env), public: &outcome.secret_ok, agreed: parsed.value("public-code") } }, &limits.sdt, &mut OsRng)?;
    for note in &built.notes {
        let _ = writeln!(err, "azproxy: {note}");
    }
    for warning in &built.made.warnings {
        let _ = writeln!(err, "azproxy: warning: {warning}");
    }
    say_made(parsed, out, from, to, &built.made)?;
    Ok(exit::OK)
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
#[cfg(test)]
#[path = "router_test.rs"]
mod router_tests;
