//! The file that PHP reads before each script (`auto_prepend_file`), without a change of the files of an app. It stands beside the secrets of the
//! app, so it is written new at each start and is part of no version. An app that has a start file of its own keeps it: this one runs it last, once
//! for each request, before a script and before the router of the app ([`crate::phprouter`]).
//!
//! Every app gets `AZL_DB_HOST`, `AZL_DB_NAME`, `AZL_DB_USER` and the secret `AZL_DB_PASSWORD`, whatever it is written in. The relay knows a
//! request by the user that its connection signs in with, and gives it the answers that were asked ahead for it or that are kept for everybody
//! ([`END`]): the file gives the variables with the user this name for the request that runs. An app that takes the user from one of them needs
//! nothing else.
//!
//! WordPress has its database in constants and not in variables. For it the file defines `DB_HOST`, `DB_NAME`, `DB_USER` and `DB_PASSWORD` before
//! `wp-config.php` does, and a constant that is defined keeps its value. `DB_ENGINE = mysql` tells the SQLite plugin, where a site has it, to step
//! aside. The same file leads `wp_mail` to the mail door, and says at the pages for updates that an update is a new version.
//!
//! [`tuned`] gives every PHP app what a server needs. PHP keeps the files that it compiled in a cache of fixed size, and when that is full it
//! compiles the rest again at each page (a shop with 21 plugins needs 180 MB for 5,900 files, PHP takes 128 by itself). The engine takes the
//! whole cache at the start, used or not, so it begins with 128 MB and grows only when it is full: the file of the database says so in the
//! answer to the health check ([`FULL_HEADER`]), [`grow`] writes down the next size for the version, and the app starts again with it.
//! `open_basedir` goes when its list lets PHP into every folder that the sandbox shows the app, the secrets too: then it only repeats the
//! border of the sandbox, and PHP keeps no resolved path as long as it is set. A narrower list stays as it is, and so does all that a settings
//! file says which the runner cannot read.

use std::{fs, path::Path};

use azlin_sdt::sitemeta_run::MountSource;

use crate::{
    engine::{Engine, DB_USER_ENV, URL_NAME, USER_NAMES},
    outside::AUTHORITIES_FILE,
    phprouter::{self, Front},
    plan::Plan,
};

/// The name of the file in the folder of the secrets.
pub static PREPEND_FILE: &str = "azl-prepend.php";
/// The folder of the secrets as the guest sees it.
pub(crate) static GUEST_SECRETS: &str = "/run/secrets";
/// The health check of the runner has this header. A visitor who sends it learns nothing: the answer of the app loses the headers of the runner.
pub static PROBE_HEADER: &str = "X-Azrun-Probe";
/// The answer to a health check has this header with the value `full` when the cache of compiled files has no room.
pub static FULL_HEADER: &str = "X-Azrun-Cache";
/// The file in the folder of a version with the MiB of its cache of compiled files.
static CACHE_FILE: &str = "php-cache";
/// The setting of PHP for the size of that cache.
static CACHE_SIZE: &str = "opcache.memory_consumption";
/// The settings of PHP for the file of certificate authorities, one for its curl and one for its streams.
static AUTHORITIES: [&str; 2] = ["curl.cainfo", "openssl.cafile"];
/// The MiB that PHP takes by itself for its cache of compiled files, and the most that it gets.
const CACHE_MB: (u64, u64) = (128, 512);
/// The most bytes read of a settings file of PHP.
const MAX_INI: u64 = 256 * 1024;

/// Whether the version holds WordPress: in its root, or one folder down.
#[must_use]
pub fn is_wordpress(tree: &Path) -> bool {
    let here = |dir: &Path| dir.join("wp-load.php").is_file() && dir.join("wp-includes/version.php").is_file();
    here(tree) || fs::read_dir(tree).into_iter().flatten().flatten().take(200).any(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()) && here(&entry.path()))
}

/// Whether the program of the version is PHP.
fn runs_php(plan: &Plan) -> bool {
    plan.run.command.first().is_some_and(|word| word == "php")
}

/// Whether the plugins and themes are the ones of the version: no folder of them is one that the site keeps, where WordPress could write.
fn has_fixed_program(plan: &Plan) -> bool {
    let kept = |guest: &str| ["wp-content", "plugins", "themes"].iter().any(|name| Path::new(guest).ends_with(name));
    !plan.run.mounts.iter().any(|mount| matches!(mount.source, MountSource::Persist { .. }) && kept(&mount.guest))
}

/// The folder of the PHP sessions as the guest sees it, for an app with workers: the next request of a visitor may go to another one.
pub static SESSIONS: &str = "/run/sessions";

/// Whether several processes of this version may work at the same moment. WordPress on the database of the relay keeps nothing in a file that
/// two of them write, and each of them finds the PHP sessions of the others; the engine has no file locks, so an app on a SQLite file has one
/// process, and any other app has the one it was made for.
#[must_use]
pub fn may_have_workers(plan: &Plan) -> bool {
    // A WordPress without a relay has lines of the runner as well, for its mail.
    plan.relay.is_some()
        && lines(plan) == Lines::WordPress
        && match settings(&plan.run.command, plan).map(|found| found.sessions(plan)) {
            Some(Sessions::InTheirFolder | Sessions::WhereTheVersionSays) => true,
            Some(Sessions::OfEachProcess) | None => false,
        }
}

/// Where the PHP sessions of an app are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sessions {
    /// In [`SESSIONS`].
    InTheirFolder,
    WhereTheVersionSays,
    /// Each process keeps its own: the version does not let PHP into [`SESSIONS`].
    OfEachProcess,
}

/// What the runner itself says in the start file of a version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lines {
    /// Nothing: it is no PHP, or nothing of it goes through the runner, or nobody can read here which start file it has.
    Absent,
    /// The name of the request, for the relay.
    Name,
    /// All of a WordPress: its database, its mail, its updates.
    WordPress,
}

pub(crate) fn lines(plan: &Plan) -> Lines {
    if !runs_php(plan) {
        return Lines::Absent;
    }
    if is_wordpress(&plan.tree) {
        return if plan.relay.is_some() || plan.outside.is_some() { Lines::WordPress } else { Lines::Absent };
    }
    let has_a_name = |user: &str| !user.is_empty() && user.bytes().all(|byte| byte.is_ascii_alphanumeric());
    // `PHPRC` and `PHP_INI_SCAN_DIR` name more settings files, and what nobody can read here may name a start file of the app. A start file without a
    // whole path is found from the folder of each script, and in one with a `$` PHP fills in a variable. A list of folders without the one of the
    // secrets is there for a reason. Such an app stays as it is, and each of its questions is asked when it asks it.
    let has_others = plan.run.env.iter().any(|(name, _)| name == "PHPRC" || name == "PHP_INI_SCAN_DIR");
    let is_open = |found: &Settings| found.basedir.as_ref().is_none_or(|dirs| covers(dirs, GUEST_SECRETS)) && found.prepend.as_ref().is_none_or(|path| path.starts_with('/') && !path.contains('$'));
    if !has_others && plan.relay.as_ref().is_some_and(|relay| has_a_name(&relay.user)) && settings(&plan.run.command, plan).as_ref().is_some_and(is_open) {
        Lines::Name
    } else {
        Lines::Absent
    }
}

/// The start file for this version: the lines of the runner, then the start file of the app. `None` for an app that has no such lines and
/// whose own start file runs without the runner.
#[must_use]
pub fn prepend_for(plan: &Plan) -> Option<String> {
    let own = settings(&plan.run.command, plan).unwrap_or_default().prepend;
    let mut text = ONCE.to_string();
    match lines(plan) {
        Lines::WordPress => {
            text.push_str(PROBE);
            text.push_str(CONSTANTS);
            let has_hosts = plan.outside.as_ref().is_some_and(|outside| outside.hosts.is_some());
            let database = plan.relay.is_some().then(|| DATABASE.replace("END_OF_THE_USER", &format!("({END}) ?: ({END_FOR_EVERYBODY})")));
            let parts = [database.as_deref(), plan.outside.is_some().then_some(MAIL), has_hosts.then_some(HOSTS), has_fixed_program(plan).then_some(PROGRAM)];
            for part in parts.into_iter().flatten() {
                text.push_str(part.trim_start_matches("<?php\n"));
            }
        }
        Lines::Name => {
            text.push_str(PROBE);
            let user = plan.relay.as_ref().map_or("", |relay| relay.user.as_str());
            let names: Vec<String> = [DB_USER_ENV].into_iter().chain(USER_NAMES).chain([URL_NAME]).map(|name| format!("'{name}'")).collect();
            text.push_str(&NAME.replace("THE_USER_OF_THE_RELAY", user).replace("END_OF_THE_USER", END).replace("NAMES_WITH_THE_USER", &names.join(", ")));
        }
        Lines::Absent => match (&own, phprouter::front(plan)) {
            (Some(_), Front::Stands { .. }) => {}
            (Some(_), Front::Unneeded | Front::Missing(_)) | (None, _) => return None,
        },
    }
    if let Some(path) = own {
        text.push_str(&format!("require {};\n", php_string(&path)));
    }
    Some(text)
}

/// The text as a string of PHP.
pub(crate) fn php_string(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Everything below it runs once for each request: PHP reads the start file before a script, some versions before the router too, and the router
/// of the runner reads it as well. A `require` is no part of the file until PHP comes to it, so the functions of an app are there once.
static ONCE: &str = r"<?php
// Written by the app runner for this start.
if (defined('AZL_STARTED')) {
    return;
}
define('AZL_STARTED', true);
";

static MAIL: &str = include_str!("wordpress_mail.php");
static HOSTS: &str = include_str!("wordpress_hosts.php");
static PROGRAM: &str = include_str!("wordpress_program.php");

static PROBE: &str = r"// The health check of the runner asks whether the cache of compiled files is full.
(static function (): void {
    if (isset($_SERVER['HTTP_X_AZRUN_PROBE']) && function_exists('opcache_get_status') && ($cache = @opcache_get_status(false))) {
        if ($cache['cache_full']) {
            header('X-Azrun-Cache: full');
        }
    }
})();
";

static CONSTANTS: &str = r"// A constant that is defined here keeps its value: it stands before the one of wp-config.php.
(static function (): void {
    // wp-config.php defines the same names again, and PHP warns about each at every request. Every other message goes its usual way.
    set_error_handler(static function (int $level, string $text): bool {
        return preg_match('/^Constant (DB_(ENGINE|HOST|NAME|USER|PASSWORD)|DISALLOW_FILE_MODS|AUTOMATIC_UPDATER_DISABLED|WP_AUTO_UPDATE_CORE|WP_PROXY_(HOST|PORT|USERNAME|PASSWORD|BYPASS_HOSTS)|WP_HTTP_BLOCK_EXTERNAL|WP_ACCESSIBLE_HOSTS) already defined/', $text) === 1;
    }, E_WARNING | E_NOTICE);
})();
";

/// The end of the user for the request that runs, as PHP says it: the name that the proxy has drawn for this request. The relay knows from it whether
/// kept answers or the ones that were asked ahead are for it, and once the request is over the name says nothing any more.
static END: &str = r"preg_match('/^[0-9a-f]{20}$/D', $_SERVER['HTTP_X_AZPROXY_AHEAD'] ?? '') === 1 ? '.' . $_SERVER['HTTP_X_AZPROXY_AHEAD'] : ''";

/// The end for a page of a WordPress that is made for everybody and has no name, as the one that warms it up. This one is always the same, so no app gets
/// it that may write its settings down.
static END_FOR_EVERYBODY: &str = r"($_SERVER['HTTP_X_AZPROXY_EVERYBODY'] ?? '') === '1' ? '.e' : ''";

/// The variables with the user get the name of the request. PHP gives them their old values when the request ends; here they never keep the name of an
/// earlier one, whatever it does. An app that may not call these functions stays as it is.
static NAME: &str = r"// The relay of the database knows the request by its user.
(static function (): void {
    foreach (['getenv', 'putenv', 'preg_match', 'preg_replace'] as $needed) {
        if (!function_exists($needed)) {
            return;
        }
    }
    $end = END_OF_THE_USER;
    foreach ([NAMES_WITH_THE_USER] as $name) {
        $value = getenv($name);
        $named = $value === false ? null : preg_replace('~^((?:mysql://)?THE_USER_OF_THE_RELAY)(?:\.[0-9a-z]+)?(?=:|$)~D', '${1}' . $end, $value);
        if ($named === null || $named === $value) {
            continue;
        }
        putenv($name . '=' . $named);
        if (isset($_ENV[$name])) {
            $_ENV[$name] = $named;
        }
        if (isset($_SERVER[$name])) {
            $_SERVER[$name] = $named;
        }
    }
})();
";

static DATABASE: &str = r"// The database of the site is behind the relay of the proxy.
(static function (): void {
    $password = @file_get_contents('/run/secrets/AZL_DB_PASSWORD');
    $values = [
        'DB_ENGINE' => 'mysql',
        'DB_HOST' => (string) getenv('AZL_DB_HOST'),
        'DB_NAME' => (string) getenv('AZL_DB_NAME'),
        'DB_USER' => (string) getenv('AZL_DB_USER') . (END_OF_THE_USER),
        'DB_PASSWORD' => $password === false ? (string) getenv('AZL_DB_PASSWORD') : trim($password),
    ];
    foreach ($values as $name => $value) {
        defined($name) || define($name, $value);
    }
    // WordPress tells a visitor that there is a database error, and the log nothing.
    register_shutdown_function(static function (): void {
        $number = http_response_code() === 500 && function_exists('mysqli_connect_errno') ? mysqli_connect_errno() : 0;
        if ($number !== 0) {
            error_log(sprintf('the database cannot be reached: error %d, %s', $number, mysqli_connect_error()));
        }
    });
})();
";

/// What the settings file of a command (`-c FILE`) and its own words (`-d NAME=VALUE`) say that matters here.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Settings {
    pub(crate) prepend: Option<String>,
    basedir: Option<String>,
    /// The settings among the ones of [`of_the_server`] that it names.
    named: Vec<String>,
}

impl Settings {
    /// Takes one more line or word: the last one for a name counts.
    fn take(&mut self, name: &str, value: &str) {
        let (name, value) = (name.trim(), value.trim().trim_matches('"'));
        let said = Some(value.to_string()).filter(|value| !value.is_empty());
        match name {
            "auto_prepend_file" => self.prepend = said.filter(|value| value != "none"),
            "open_basedir" => self.basedir = said,
            name if of_the_server(name, value) => self.named.push(name.to_string()),
            _ => {}
        }
    }

    fn sessions(&self, plan: &Plan) -> Sessions {
        if self.named.iter().any(|name| name.starts_with("session.")) {
            Sessions::WhereTheVersionSays
        } else if self.basedir.as_ref().is_none_or(|dirs| covers_all(dirs, plan)) {
            Sessions::InTheirFolder
        } else {
            Sessions::OfEachProcess
        }
    }
}

/// The settings of this command. `None` for a settings file that is there for PHP and cannot be read here: nobody knows what it says.
pub(crate) fn settings(words: &[String], plan: &Plan) -> Option<Settings> {
    let mut found = Settings::default();
    if let Some(guest) = words.iter().rposition(|word| word == "-c").map(|at| words.get(at + 1)) {
        // The path is one of the guest: the folder of the version is mounted somewhere in it.
        let guest = Path::new(&plan.run.workdir).join(guest?);
        let inside = plan.run.mounts.iter().filter(|mount| matches!(mount.source, MountSource::Tree)).find_map(|mount| guest.strip_prefix(&mount.guest).ok())?;
        if inside.components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
            return None;
        }
        let path = plan.tree.join(inside);
        if !fs::metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_INI) {
            return None;
        }
        found = read_settings(&String::from_utf8_lossy(&fs::read(&path).ok()?));
    } else if words.iter().any(|word| word.starts_with("-c") || word.starts_with("--php-ini")) {
        return None;
    }
    // `-d NAME=VALUE` and `-dNAME=VALUE` are the same, and PHP takes them after the file.
    let own = words.iter().enumerate().filter_map(|(at, word)| word.strip_prefix("-d").and_then(|rest| if rest.is_empty() { words.get(at + 1).map(String::as_str) } else { Some(rest) }));
    for setting in own {
        let (name, value) = setting.split_once('=').unwrap_or((setting, ""));
        found.take(name, value);
    }
    Some(found)
}

/// Whether the runner has a value of its own for settings of this kind, where the version has none. Sessions in files, as every `php.ini` has
/// them, are not a place yet: the folder is.
fn of_the_server(name: &str, value: &str) -> bool {
    name.starts_with("opcache.") || AUTHORITIES.contains(&name) || name == "session.save_path" || (name == "session.save_handler" && !value.eq_ignore_ascii_case("files"))
}

/// The last value of each setting, as PHP takes it.
fn read_settings(text: &str) -> Settings {
    let mut found = Settings::default();
    // What stands under `[PATH=...]` and `[HOST=...]` is for the requests of a web server, and PHP does not take it on a command line.
    let special = |line: &str| line.trim_start().get(..5).is_some_and(|start| start.eq_ignore_ascii_case("[path") || start.eq_ignore_ascii_case("[host"));
    for line in text.lines().take_while(|line| !special(line)) {
        let Some((name, value)) = line.split(';').next().and_then(|line| line.split_once('=')) else { continue };
        found.take(name, value);
    }
    found
}

/// The words of a command of this version, with the settings that make PHP read the start file, and with the router of the runner where the app
/// has one. A command that is not PHP, and an app that has no such file, stay as they are.
#[must_use]
pub fn with_prepend(mut words: Vec<String>, plan: &Plan, secrets_dir: &Path) -> Vec<String> {
    if words.first().is_none_or(|word| word != "php") || !secrets_dir.join(PREPEND_FILE).is_file() {
        return words;
    }
    let found = settings(&words, plan);
    // The file runs the start file that the command of the server names; a job may name another one.
    let same = found.is_some() && settings(&plan.run.command, plan).map(|server| server.prepend) == found.as_ref().map(|found| found.prepend.clone());
    // Nobody knows what its settings file says. Without a database behind the relay the app runs without this file: its mail is not set up for
    // it, and its pages are there. A job of another app that has other settings keeps its own start file: it has no request that the relay could know.
    if (plan.relay.is_none() && found.is_none()) || (!same && lines(plan) != Lines::WordPress) {
        return words;
    }
    let found = found.unwrap_or_default();
    let end = phprouter::read(&words, &plan.run.workdir).end;
    phprouter::put_front(&mut words, plan);
    // PHP takes the last word for a setting.
    if let Some(basedir) = found.basedir.filter(|dirs| !covers(dirs, GUEST_SECRETS)) {
        // The lines for WordPress read the passwords beside them; the start file of another app needs these two files and no more.
        let opened = match lines(plan) {
            Lines::WordPress => GUEST_SECRETS.to_string(),
            Lines::Name | Lines::Absent => format!("{GUEST_SECRETS}/{PREPEND_FILE}:{GUEST_SECRETS}/{}", phprouter::ROUTER_FILE),
        };
        words.splice(end..end, ["-d".to_string(), format!("open_basedir={basedir}:{opened}")]);
    }
    // A job whose own words name another start file has that one.
    let at = if same { end } else { 1 };
    words.splice(at..at, ["-d".to_string(), format!("auto_prepend_file={GUEST_SECRETS}/{PREPEND_FILE}")]);
    words
}

/// Whether the list of `open_basedir` lets PHP into this folder.
fn covers(dirs: &str, folder: &str) -> bool {
    dirs.split(':').any(|dir| !dir.is_empty() && Path::new(folder).starts_with(dir))
}

/// Whether the list of `open_basedir` lets PHP into every folder that the sandbox shows the app, so that it forbids nothing there.
fn covers_all(dirs: &str, plan: &Plan) -> bool {
    covers(dirs, GUEST_SECRETS) && plan.run.mounts.iter().all(|mount| covers(dirs, &mount.guest))
}

/// The most MiB of the cache of compiled files for this version: a quarter of what the app may hold, and no less than PHP takes by itself.
fn most_cache(plan: &Plan) -> u64 {
    (plan.run.limits.memory_mb / 4).clamp(CACHE_MB.0, CACHE_MB.1)
}

/// The MiB of the cache of compiled files with which this version starts.
#[must_use]
pub fn cache_mb(plan: &Plan, run_dir: &Path) -> u64 {
    let written = fs::read_to_string(run_dir.join(CACHE_FILE)).ok().and_then(|text| text.trim().parse().ok());
    written.unwrap_or(CACHE_MB.0).clamp(CACHE_MB.0, most_cache(plan))
}

/// Writes down the size after `now` of the cache of compiled files, for the next start of the version. `None` when it is as large as it may be,
/// when the version says the size itself, or when the size cannot be written.
#[must_use]
pub fn grow(plan: &Plan, run_dir: &Path, now: u64) -> Option<u64> {
    let next = (now * 2).min(most_cache(plan));
    if next <= now || settings(&plan.run.command, plan).is_none_or(|found| found.named.iter().any(|name| name == CACHE_SIZE)) {
        return None;
    }
    fs::write(run_dir.join(CACHE_FILE), next.to_string()).ok()?;
    Some(next)
}

/// The version failed: its next start begins with the size that PHP takes by itself.
pub fn forget_size(run_dir: &Path) {
    let _ = fs::remove_file(run_dir.join(CACHE_FILE));
}

/// The words of a command of PHP with the settings of a server, where neither its settings file nor its own words name them. `serves` is false
/// for a job: it runs each file once.
#[must_use]
pub fn tuned(mut words: Vec<String>, plan: &Plan, run_dir: &Path, serves: bool) -> Vec<String> {
    if words.first().is_none_or(|word| word != "php") {
        return words;
    }
    let Some(found) = settings(&words, plan) else { return words };
    // What the command itself says stands after these words, and PHP takes the last one.
    let mut own = Vec::new();
    if found.basedir.as_ref().is_some_and(|dirs| covers_all(dirs, plan)) {
        own.push("open_basedir=".to_string());
    }
    let named = |name: &str| found.named.iter().any(|named| named == name);
    if plan.outside.as_ref().is_some_and(|outside| outside.hosts.is_some()) {
        own.extend(AUTHORITIES.into_iter().filter(|name| !named(name)).map(|name| format!("{name}={GUEST_SECRETS}/{AUTHORITIES_FILE}")));
    }
    if serves && may_have_workers(plan) && found.sessions(plan) == Sessions::InTheirFolder {
        own.push(format!("session.save_path={SESSIONS}"));
    }
    if serves {
        // The strings are kept inside the cache: PHP does not start when they do not fit into the size that a version names.
        if !named(CACHE_SIZE) {
            let cache = cache_mb(plan, run_dir);
            own.push(format!("{CACHE_SIZE}={cache}"));
            if !named("opcache.interned_strings_buffer") {
                own.push(format!("opcache.interned_strings_buffer={}", cache * 3 / 16));
            }
        }
        if !named("opcache.max_accelerated_files") {
            own.push("opcache.max_accelerated_files=20000".to_string());
        }
    }
    words.splice(1..1, own.into_iter().flat_map(|setting| ["-d".to_string(), setting]));
    words
}

/// Whether this engine gives the guest the folder of the secrets under [`GUEST_SECRETS`]; a program that runs without a sandbox sees the
/// folders of the machine.
#[must_use]
pub fn has_guest_folder(engine: &Engine) -> bool {
    matches!(engine, Engine::Wasmer { .. })
}

#[cfg(test)]
#[path = "phpwire_test.rs"]
pub(crate) mod tests;
