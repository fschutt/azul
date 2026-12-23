//! What every PHP app gets besides its environment, without a change of its files: one more file that PHP reads before each script
//! (`auto_prepend_file`). It stands beside the secrets of the app, so it is written new at each start and is part of no version.
//!
//! - `mail()` hands its mail to the mail door ([`MAIL`]). PHP would start a program for it, and there is none in the sandbox.
//! - What opens an address of `https` finds the proxy to the hosts that the version may reach ([`HOSTS`]).
//! - The relay of the database knows a request by the user that its connection signs in with, and gives it the answers that were asked ahead for
//!   it or that are kept for everybody ([`END`]): the variables with the user get this name for the request that runs.
//!
//! Then the file reads the one that the version itself names there. This module knows no app by its name. What one app needs besides (a WordPress
//! has its database in constants and not in variables) is a file of its version that comes from its template, and `run.processes` says whether
//! several of its processes may work at once.
//!
//! [`tuned`] gives every PHP app what a server needs. PHP keeps the files that it compiled in a cache of fixed size, and when that is full it
//! compiles the rest again at each page (a shop with 21 plugins needs 180 MB for 5,900 files, PHP takes 128 by itself). The engine takes the
//! whole cache at the start, used or not, so it begins with 128 MB and grows only when it is full: the file of the runner says so in the
//! answer to the health check ([`FULL_HEADER`]), [`grow`] writes down the next size for the version, and the app starts again with it.
//! `open_basedir` goes when its list lets PHP into every folder that the sandbox shows the app, the secrets too: then it only repeats the
//! border of the sandbox, and PHP keeps no resolved path as long as it is set. A narrower list stays as it is, and so does all that a settings
//! file says which the runner cannot read.

use std::{fs, path::Path};

use azlin_sdt::sitemeta_run::{MountSource, Processes};

use crate::{
    engine::{Engine, DB_USER_ENV, URL_NAME, USER_NAMES},
    outside::AUTHORITIES_FILE,
    plan::Plan,
};

/// The name of the file in the folder of the secrets.
pub static PREPEND_FILE: &str = "azl-prepend.php";
/// The folder of the secrets as the guest sees it.
static GUEST_SECRETS: &str = "/run/secrets";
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
/// The setting by which the words of a command say that `mail()` is the one of the runner. PHP knows it for this file alone.
static OWN_MAIL: &str = "azl.mail";
/// The most bytes read of a settings file of PHP.
const MAX_INI: u64 = 256 * 1024;

/// Whether the program of the version is PHP.
fn runs_php(plan: &Plan) -> bool {
    plan.run.command.first().is_some_and(|word| word == "php")
}

/// The folder of the PHP sessions as the guest sees it, for an app with workers: the next request of a visitor may go to another one.
pub static SESSIONS: &str = "/run/sessions";

/// Whether several processes of this version may work at the same moment. The version says that nothing is lost when two of them do
/// (`run.processes`), and two things are looked at here: its database is behind the relay, and each process finds the PHP sessions of the
/// others. The engine has no file locks, so an app on a SQLite file, and one that says nothing, has one process.
#[must_use]
pub fn may_have_workers(plan: &Plan) -> bool {
    match plan.run.processes {
        Processes::One => false,
        Processes::Several => {
            plan.relay.is_some()
                && runs_php(plan)
                && match settings(&plan.run.command, plan).map(|found| found.sessions(plan)) {
                    Some(Sessions::InTheirFolder | Sessions::WhereTheVersionSays) => true,
                    Some(Sessions::OfEachProcess) | None => false,
                }
        }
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

/// The file for this version; `None` for an app that is no PHP, for one that has no way out of its sandbox, and for one whose settings nobody can
/// read here: they may name a first file of their own.
#[must_use]
pub fn prepend_for(plan: &Plan) -> Option<String> {
    if !runs_php(plan) || (plan.relay.is_none() && plan.outside.is_none()) {
        return None;
    }
    let found = settings(&plan.run.command, plan)?;
    let mut text = HEAD.to_string();
    // A name that means something in the pattern is none that the proxy gives.
    if let Some(user) = plan.relay.as_ref().map(|relay| relay.user.as_str()).filter(|user| !user.is_empty() && user.bytes().all(|byte| byte.is_ascii_alphanumeric())) {
        let names: Vec<String> = [DB_USER_ENV].into_iter().chain(USER_NAMES).chain([URL_NAME]).map(|name| format!("'{name}'")).collect();
        text.push_str(&NAME.replace("THE_USER_OF_THE_RELAY", user).replace("END_OF_THE_USER", END).replace("NAMES_WITH_THE_USER", &names.join(", ")));
    }
    let has_hosts = plan.outside.as_ref().is_some_and(|outside| outside.hosts.is_some());
    for part in [plan.outside.is_some().then_some(MAIL), has_hosts.then_some(HOSTS)].into_iter().flatten() {
        text.push_str(part.trim_start_matches("<?php\n"));
    }
    if let Some(path) = found.prepend.filter(|path| !path.contains(['\'', '\\'])) {
        text.push_str(&format!("require '{path}';\n"));
    }
    Some(text)
}

/// The words take `mail` out of PHP and say so ([`OWN_MAIL`]): PHP has no second function with a name that it has itself.
static MAIL: &str = include_str!("php_mail.php");
static HOSTS: &str = include_str!("php_hosts.php");

static HEAD: &str = r"<?php
// Written by the app runner for this start.
(static function (): void {
    if (isset($_SERVER['HTTP_X_AZRUN_PROBE']) && function_exists('opcache_get_status') && ($cache = @opcache_get_status(false))) {
        if ($cache['cache_full']) {
            header('X-Azrun-Cache: full');
        }
    }
})();
";

/// The end of the user for the request that runs, as PHP says it: a page that is made for everybody gets the kept answers of the relay, and a request
/// that has a name there the ones that were asked for it.
static END: &str = r"($_SERVER['HTTP_X_AZPROXY_EVERYBODY'] ?? '') === '1' ? '.e' : (preg_match('/^[0-9a-f]{20}$/D', $_SERVER['HTTP_X_AZPROXY_AHEAD'] ?? '') === 1 ? '.' . $_SERVER['HTTP_X_AZPROXY_AHEAD'] : '')";

/// The variables with the user get the name of the request. PHP gives them their old values when the request ends; here they never keep the name of an
/// earlier one, whatever it does.
static NAME: &str = r"// The relay of the database knows the request by its user.
(static function (): void {
    $end = END_OF_THE_USER;
    foreach ([NAMES_WITH_THE_USER] as $name) {
        $value = getenv($name);
        $named = $value === false ? null : preg_replace('~^((?:mysql://)?THE_USER_OF_THE_RELAY)(?:\.[0-9a-z]+)?(?=:|$)~D', '${1}' . $end, $value);
        if ($named === null || $named === $value) {
            continue;
        }
        function_exists('putenv') && putenv($name . '=' . $named);
        if (isset($_ENV[$name])) {
            $_ENV[$name] = $named;
        }
        if (isset($_SERVER[$name])) {
            $_SERVER[$name] = $named;
        }
    }
})();
";

/// What the settings file of a command (`-c FILE`) and its own words (`-d NAME=VALUE`) say that matters here.
#[derive(Debug, Default, PartialEq, Eq)]
struct Settings {
    prepend: Option<String>,
    basedir: Option<String>,
    /// The functions that the settings file takes out of PHP.
    disabled: Option<String>,
    /// The settings among the ones of [`of_the_server`] that it names.
    named: Vec<String>,
}

impl Settings {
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
fn settings(words: &[String], plan: &Plan) -> Option<Settings> {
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
    let own = own_settings(words).map(|(_, setting)| setting);
    found.named.extend(own.map(|setting| setting.split_once('=').unwrap_or((setting, ""))).map(|(name, value)| (name.trim(), value.trim())).filter(|(name, value)| of_the_server(name, value)).map(|(name, _)| name.to_string()));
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
        let value = Some(value.trim().trim_matches('"').to_string()).filter(|value| !value.is_empty());
        match name.trim() {
            "auto_prepend_file" => found.prepend = value.filter(|value| value != "none"),
            "open_basedir" => found.basedir = value,
            "disable_functions" => found.disabled = value,
            name if of_the_server(name, value.as_deref().unwrap_or_default()) => found.named.push(name.to_string()),
            _ => {}
        }
    }
    found
}

/// The words of a command of this version, with the settings that make PHP read the file. A command that is not PHP, and an app that has no
/// such file, stay as they are.
#[must_use]
pub fn with_prepend(mut words: Vec<String>, plan: &Plan, secrets_dir: &Path) -> Vec<String> {
    if words.first().is_none_or(|word| word != "php") || !secrets_dir.join(PREPEND_FILE).is_file() {
        return words;
    }
    // A command with folders or a first file of its own takes the last word of each, and nobody knows what is in a file that cannot be read here.
    // It runs without this file: its pages are there, `mail()` is not set up for it, and its questions are not asked ahead.
    if own_settings(&words).any(|(_, setting)| ["open_basedir=", "auto_prepend_file="].iter().any(|name| setting.starts_with(name))) {
        return words;
    }
    let Some(found) = settings(&words, plan) else { return words };
    let file = format!("{GUEST_SECRETS}/{PREPEND_FILE}");
    let mut own = vec![format!("auto_prepend_file={file}")];
    if plan.outside.is_some() {
        own.extend(without_mail(&mut words, &found));
    }
    // The list of the version gets this one file, which holds no secret, and not the folder of the secrets.
    if let Some(basedir) = found.basedir.filter(|dirs| !covers(dirs, &file)) {
        own.push(format!("open_basedir={basedir}:{file}"));
    }
    words.splice(1..1, own.into_iter().flat_map(|setting| ["-d".to_string(), setting]));
    words
}

/// The settings among the words of a command, each with the place of its word: `-d NAME=...` and `-dNAME=...`.
fn own_settings(words: &[String]) -> impl DoubleEndedIterator<Item = (usize, &str)> {
    words.iter().enumerate().filter_map(move |(at, word)| match word.strip_prefix("-d")? {
        "" => words.get(at + 1).map(|next| (at + 1, next.trim_start())),
        rest => Some((at, rest.trim_start())),
    })
}

/// The settings that take `mail` out of PHP, for the one of the runner to stand in its place. None of what the version takes out itself comes back,
/// and one that takes `mail` out has none.
fn without_mail(words: &mut [String], found: &Settings) -> Vec<String> {
    static NAME: &str = "disable_functions=";
    let last = own_settings(words).rev().find(|(_, setting)| setting.starts_with(NAME)).map(|(at, setting)| (at, setting[NAME.len()..].to_string()));
    let list = last.as_ref().map_or_else(|| found.disabled.clone().unwrap_or_default(), |(_, list)| list.clone());
    let is_plain = list.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_, ".contains(&byte));
    if !is_plain || list.split([',', ' ']).any(|name| name.eq_ignore_ascii_case("mail")) {
        return Vec::new();
    }
    let mark = format!("{OWN_MAIL}=1");
    match last {
        // The last word of a setting counts, so it stands there.
        Some((at, _)) => {
            words[at].push_str(",mail");
            vec![mark]
        }
        None if list.is_empty() => vec![format!("{NAME}mail"), mark],
        None => vec![format!("{NAME}{list},mail"), mark],
    }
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
mod tests;
