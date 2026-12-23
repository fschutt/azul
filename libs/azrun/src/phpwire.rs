//! WordPress on the database of the relay, without a change of its files. PHP reads one more file before each script
//! (`auto_prepend_file`): it defines `DB_HOST`, `DB_NAME`, `DB_USER` and `DB_PASSWORD` before `wp-config.php` does, and a constant that is
//! defined keeps its value. `DB_ENGINE = mysql` tells the SQLite plugin, where a site has it, to step aside. The file stands beside the
//! secrets of the app, so it is written new at each start and is part of no version.
//!
//! Every app gets `AZL_DB_HOST`, `AZL_DB_NAME`, `AZL_DB_USER` and the secret `AZL_DB_PASSWORD`, whatever it is written in; this module is
//! for the one that is known.
//!
//! [`tuned`] gives every PHP app the settings that a server needs, where the settings file of the version does not name them: a cache of
//! compiled files that holds a WordPress with its plugins (a shop with 21 of them needs 180 MB and 5,900 files; when the cache is full, PHP
//! compiles the rest again at each page), and no `open_basedir` that says what the sandbox says already. PHP switches its cache of resolved
//! paths off as soon as `open_basedir` is set, and then it walks the path of each of the 5,000 files of a page at every request.

use std::{fs, path::Path};

use azlin_sdt::sitemeta_run::MountSource;

use crate::{engine::Engine, plan::Plan};

/// The name of the file in the folder of the secrets.
pub static PREPEND_FILE: &str = "azl-prepend.php";
/// The folder of the secrets as the guest sees it.
static GUEST_SECRETS: &str = "/run/secrets";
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
    // A list that covers every folder is taken away by `tuned`.
    if let Some(basedir) = settings(plan).basedir.filter(|dirs| !covers_all(dirs, plan)).filter(|dirs| !names(dirs, GUEST_SECRETS)) {
        own.extend(["-d".to_string(), format!("open_basedir={basedir}:{GUEST_SECRETS}")]);
    }
    words.splice(1..1, own);
    words
}

/// Whether the list of `open_basedir` names this folder itself.
fn names(dirs: &str, folder: &str) -> bool {
    dirs.split(':').any(|dir| dir.trim_end_matches('/') == folder)
}

/// Whether the list of `open_basedir` lets PHP into every folder that the sandbox shows the app, so that it forbids nothing there.
fn covers_all(dirs: &str, plan: &Plan) -> bool {
    plan.run.mounts.iter().all(|mount| dirs.split(':').any(|dir| !dir.is_empty() && Path::new(&mount.guest).starts_with(dir)))
}

/// The MiB of the cache of compiled files for an app that may hold `memory_mb`: a quarter, and no less than PHP takes by itself. The engine takes
/// all of it at the start.
fn cache_mb(memory_mb: u64) -> u64 {
    (memory_mb / 4).clamp(128, 512)
}

/// The words of a command of PHP with the settings of a server, where the settings file of the version does not name them. `serves` is false
/// for a job: it runs each file once, so it needs no larger cache.
#[must_use]
pub fn tuned(mut words: Vec<String>, plan: &Plan, serves: bool) -> Vec<String> {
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
        let cache = cache_mb(plan.run.limits.memory_mb);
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
