//! WordPress on the database of the relay, without a change of its files. PHP reads one more file before each script
//! (`auto_prepend_file`): it defines `DB_HOST`, `DB_NAME`, `DB_USER` and `DB_PASSWORD` before `wp-config.php` does, and a constant that is
//! defined keeps its value. `DB_ENGINE = mysql` tells the SQLite plugin, where a site has it, to step aside. The file stands beside the
//! secrets of the app, so it is written new at each start and is part of no version.
//!
//! Every app gets `AZL_DB_HOST`, `AZL_DB_NAME`, `AZL_DB_USER` and the secret `AZL_DB_PASSWORD`, whatever it is written in; this module is
//! for the one that is known.
//!
//! [`tuned`] gives every PHP app what a server needs. PHP keeps the files that it compiled in a cache of fixed size, and when that is full it
//! compiles the rest again at each page (a shop with 21 plugins needs 180 MB for 5,900 files, PHP takes 128 by itself). The engine takes the
//! whole cache at the start, used or not, so it begins with 128 MB and grows only when it is full: the file of the database says so in the
//! answer to the health check ([`FULL_HEADER`]), [`grow`] writes down the next size for the version, and the app starts again with it.
//! `open_basedir` goes when its list lets PHP into every folder that the sandbox shows the app, the secrets too: it forbids nothing then, and
//! PHP keeps no resolved path as long as it is set. A narrower list stays as it is.

use std::{fs, path::Path};

use azlin_sdt::sitemeta_run::MountSource;

use crate::{engine::Engine, plan::Plan};

/// The name of the file in the folder of the secrets.
pub static PREPEND_FILE: &str = "azl-prepend.php";
/// The folder of the secrets as the guest sees it.
static GUEST_SECRETS: &str = "/run/secrets";
/// The health check of the runner has this header. No request of a visitor has it: the headers of the runner stay behind.
pub static PROBE_HEADER: &str = "X-Azrun-Probe";
/// The answer to a health check has this header with the value `full` when the cache of compiled files has no room.
pub static FULL_HEADER: &str = "X-Azrun-Cache";
/// The file in the folder of a version with the MiB of its cache of compiled files.
static CACHE_FILE: &str = "php-cache";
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

/// The file for this version; `None` for an app that is not WordPress.
#[must_use]
pub fn prepend_for(plan: &Plan) -> Option<String> {
    if plan.relay.is_none() || !runs_php(plan) || !is_wordpress(&plan.tree) {
        return None;
    }
    let chain = settings(plan).prepend.filter(|path| !path.contains(['\'', '\\'])).map_or_else(String::new, |path| format!("require '{path}';\n"));
    Some(format!("{TEXT}{chain}"))
}

static TEXT: &str = r"<?php
// Written by the app runner for this start. The database of the site is behind the relay of the proxy: these values stand before the ones
// of wp-config.php, and a constant that is defined keeps its value.
(static function (): void {
    $password = @file_get_contents('/run/secrets/AZL_DB_PASSWORD');
    $values = [
        'DB_ENGINE' => 'mysql',
        'DB_HOST' => (string) getenv('AZL_DB_HOST'),
        'DB_NAME' => (string) getenv('AZL_DB_NAME'),
        // A page that is made for everybody gets the kept answers of the relay, and a request that has a name there the ones that were asked for it.
        'DB_USER' => (string) getenv('AZL_DB_USER') . (($_SERVER['HTTP_X_AZPROXY_EVERYBODY'] ?? '') === '1' ? '.e' : (preg_match('/^[0-9a-f]{20}$/D', $_SERVER['HTTP_X_AZPROXY_AHEAD'] ?? '') === 1 ? '.' . $_SERVER['HTTP_X_AZPROXY_AHEAD'] : '')),
        'DB_PASSWORD' => $password === false ? (string) getenv('AZL_DB_PASSWORD') : trim($password),
    ];
    foreach ($values as $name => $value) {
        defined($name) || define($name, $value);
    }
    if (isset($_SERVER['HTTP_X_AZRUN_PROBE']) && function_exists('opcache_get_status') && ($cache = @opcache_get_status(false))) {
        if ($cache['cache_full'] || $cache['opcache_statistics']['num_cached_keys'] >= $cache['opcache_statistics']['max_cached_keys']) {
            header('X-Azrun-Cache: full');
        }
    }
    // wp-config.php defines the same names again, and PHP warns about each at every request. Every other message goes its usual way.
    set_error_handler(static function (int $level, string $text): bool {
        return preg_match('/^Constant DB_(ENGINE|HOST|NAME|USER|PASSWORD) already defined/', $text) === 1;
    }, E_WARNING | E_NOTICE);
})();
";

/// What the settings file of the command (`-c FILE`) says that matters here.
#[derive(Debug, Default, PartialEq, Eq)]
struct Settings {
    prepend: Option<String>,
    basedir: Option<String>,
    /// The settings of the cache of compiled files that the file names.
    cache: Vec<String>,
}

fn settings(plan: &Plan) -> Settings {
    let words = &plan.run.command;
    let Some(guest) = words.iter().position(|word| word == "-c").and_then(|at| words.get(at + 1)) else { return Settings::default() };
    // The path is one of the guest: the folder of the version is mounted somewhere in it.
    let Some(inside) = plan.run.mounts.iter().filter(|mount| matches!(mount.source, MountSource::Tree)).find_map(|mount| Path::new(guest).strip_prefix(&mount.guest).ok()) else { return Settings::default() };
    if inside.components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
        return Settings::default();
    }
    let path = plan.tree.join(inside);
    match fs::metadata(&path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_INI => read_settings(&fs::read_to_string(&path).unwrap_or_default()),
        _ => Settings::default(),
    }
}

/// The last value of each setting, as PHP takes it.
fn read_settings(text: &str) -> Settings {
    let mut found = Settings::default();
    for line in text.lines() {
        let Some((name, value)) = line.split(';').next().and_then(|line| line.split_once('=')) else { continue };
        let value = Some(value.trim().trim_matches('"').to_string()).filter(|value| !value.is_empty());
        match name.trim() {
            "auto_prepend_file" => found.prepend = value.filter(|value| value != "none"),
            "open_basedir" => found.basedir = value,
            name if name.starts_with("opcache.") => found.cache.push(name.to_string()),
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
    let mut own = vec!["-d".to_string(), format!("auto_prepend_file={GUEST_SECRETS}/{PREPEND_FILE}")];
    if let Some(basedir) = settings(plan).basedir.filter(|dirs| !covers(dirs, GUEST_SECRETS)) {
        own.extend(["-d".to_string(), format!("open_basedir={basedir}:{GUEST_SECRETS}")]);
    }
    words.splice(1..1, own);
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

/// The MiB of the cache of compiled files of this version now.
fn cache_mb(plan: &Plan, run_dir: &Path) -> u64 {
    let written = fs::read_to_string(run_dir.join(CACHE_FILE)).ok().and_then(|text| text.trim().parse().ok());
    written.unwrap_or(CACHE_MB.0).clamp(CACHE_MB.0, most_cache(plan))
}

/// Writes down the next size of the cache of compiled files, for the next start of the version. `None` when it is as large as it may be, when
/// the version says the size itself, or when the size cannot be written.
#[must_use]
pub fn grow(plan: &Plan, run_dir: &Path) -> Option<u64> {
    let now = cache_mb(plan, run_dir);
    let next = (now * 2).min(most_cache(plan));
    if next <= now || settings(plan).cache.iter().any(|name| name == "opcache.memory_consumption") {
        return None;
    }
    fs::write(run_dir.join(CACHE_FILE), next.to_string()).ok()?;
    Some(next)
}

/// The words of a command of PHP with the settings of a server, where the settings file of the version does not name them. `serves` is false
/// for a job: it runs each file once.
#[must_use]
pub fn tuned(mut words: Vec<String>, plan: &Plan, run_dir: &Path, serves: bool) -> Vec<String> {
    if words.first().is_none_or(|word| word != "php") {
        return words;
    }
    let found = settings(plan);
    // What the command itself says stands after these words, and PHP takes the last one.
    let mut own = Vec::new();
    if found.basedir.as_ref().is_some_and(|dirs| covers_all(dirs, plan)) {
        own.push("open_basedir=".to_string());
    }
    if serves {
        let cache = cache_mb(plan, run_dir);
        let wanted = [("opcache.memory_consumption", cache), ("opcache.interned_strings_buffer", cache * 3 / 16), ("opcache.max_accelerated_files", 20_000)];
        own.extend(wanted.iter().filter(|(name, _)| !found.cache.iter().any(|named| named == name)).map(|(name, value)| format!("{name}={value}")));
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
