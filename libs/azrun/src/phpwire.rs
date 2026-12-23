//! What every PHP app gets besides its environment, without a change of its files: one more file that PHP reads before each script
//! (`auto_prepend_file`). It stands beside the secrets of the app, so it is written new at each start and is part of no version.
//!
//! - `mail()` hands its mail to the mail door ([`MAIL`]). PHP would start a program for it, and there is none in the sandbox.
//! - What opens an address of `https` finds the proxy to the hosts that the version may reach ([`HOSTS`]).
//! - The relay of the database knows a request by the user that its connection signs in with, and gives it the answers that were asked ahead for
//!   it or that are kept for everybody ([`END`]): the variables with the user get this name for the request that runs.
//!
//! Then the file reads the one that the version itself names there, which each command says in its words ([`OWN_FIRST`]). This module knows no app by its name. What one app needs besides (a WordPress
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
/// The settings by which the words of a command tell the file of the runner that `mail()` is its own, and which first file the version has. PHP
/// knows them for this file alone.
static OWN_MAIL: &str = "azl.mail";
static OWN_FIRST: &str = "azl.first";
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
                && match settings(&plan.run.command, plan).map(|(found, _)| found.sessions(plan)) {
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
    /// Each process keeps its own: the version does not let PHP into [`SESSIONS`], or names a folder that no other process sees.
    OfEachProcess,
}

/// The file for this version; `None` for an app that is no PHP, and for one that has no way out of its sandbox.
#[must_use]
pub fn prepend_for(plan: &Plan) -> Option<String> {
    if !runs_php(plan) || (plan.relay.is_none() && plan.outside.is_none()) {
        return None;
    }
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
    text.push_str(THEN);
    Some(text)
}

/// What the commands of this version keep the runner from doing for them, for the log of the app: one line for each that has something.
#[must_use]
pub fn left_out(plan: &Plan) -> Vec<String> {
    if prepend_for(plan).is_none() {
        return Vec::new();
    }
    let server = left_out_of(&plan.run.command, plan).map(str::to_string);
    let setup = plan.run.setup.iter().filter_map(|setup| left_out_of(&setup.command, plan).map(|what| format!("the setup: {what}")));
    let jobs = plan.run.jobs.iter().filter_map(|job| left_out_of(&job.command, plan).map(|what| format!("the job {}: {what}", job.name)));
    server.into_iter().chain(setup).chain(jobs).collect()
}

fn left_out_of(command: &[String], plan: &Plan) -> Option<&'static str> {
    command.first().filter(|word| *word == "php")?;
    let found = settings(command, plan).map(|(found, _)| found);
    if found.as_ref().is_some_and(|found| found.code == Code::InTheCommand) {
        return plan.outside.as_ref().map(|_| "the code stands in the command itself (php -r), and PHP reads no first file for it: mail() and the proxy of file_get_contents() are not set up. Code in a file has both");
    }
    let Some(found) = found.filter(Settings::lets_ours_run) else {
        return Some("the settings of PHP cannot be read here (a settings file outside of the version, PHPRC, an option that is not known) or take get_cfg_var out: mail(), the proxy of file_get_contents() and the questions that are asked ahead are not set up");
    };
    if plan.outside.is_none() {
        return None;
    }
    match found.mail() {
        Mail::ThroughTheDoor { .. } => None,
        Mail::TakenOut => Some("disable_functions has mail: this version has no mail()"),
        Mail::Unread => Some("disable_functions cannot be read here: mail() is not set up"),
    }
}

/// The words take `mail` out of PHP and say so ([`OWN_MAIL`]).
static MAIL: &str = include_str!("php_mail.php");
static HOSTS: &str = include_str!("php_hosts.php");

/// The first file of the version comes last, outside of a function: its variables are the ones of the app.
static THEN: &str = r"if ((string) get_cfg_var('azl.first') !== '') {
    require get_cfg_var('azl.first');
}
";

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

/// The end of the user for the request that runs, as PHP says it: the name that the proxy has drawn for this request. The relay knows from it whether
/// kept answers or the ones that were asked ahead are for it, and once the request is over the name says nothing any more.
static END: &str = r"preg_match('/^[0-9a-f]{20}$/D', $_SERVER['HTTP_X_AZPROXY_AHEAD'] ?? '') === 1 ? '.' . $_SERVER['HTTP_X_AZPROXY_AHEAD'] : ''";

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

/// What the settings file of a command (`-c FILE`) and its own words (`-d NAME=VALUE`) say that matters here.
#[derive(Debug, Default, PartialEq, Eq)]
struct Settings {
    prepend: Option<String>,
    basedir: Option<String>,
    /// The functions that the version takes out of PHP.
    disabled: Option<String>,
    /// What keeps the sessions, when that is no folder of files.
    session_handler: Option<String>,
    session_path: Option<String>,
    /// The settings among the ones of [`of_the_server`] that it names.
    named: Vec<String>,
    code: Code,
}

/// Where the code is that a command runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Code {
    #[default]
    InAFile,
    /// `php -r CODE` and its relatives: PHP reads no first file for it.
    InTheCommand,
}

/// What becomes of `mail()` in a version.
#[derive(Debug, PartialEq, Eq)]
enum Mail {
    /// The one of the runner stands in its place: PHP has no second function with a name that it has itself, so its own is taken out with this list.
    ThroughTheDoor { without: String },
    /// The version takes it out itself, and has none.
    TakenOut,
    /// Nobody knows here what the list of the version takes out, and it must not lose any of it.
    Unread,
}

impl Settings {
    /// A later value takes the place of an earlier one, as in PHP.
    fn take(&mut self, name: &str, value: &str) {
        let value = value.trim();
        // A quote that is left in it says that this is not the whole value, or not one text.
        let value = value.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')).unwrap_or(value);
        let value = Some(value.to_string()).filter(|value| !value.is_empty());
        match name.trim() {
            "auto_prepend_file" => self.prepend = value.filter(|value| value != "none"),
            "open_basedir" => self.basedir = value,
            "disable_functions" => self.disabled = value,
            // Sessions in files, as every `php.ini` has them, are not a place yet: the folder is.
            "session.save_handler" => self.session_handler = value.filter(|value| !value.eq_ignore_ascii_case("files")),
            "session.save_path" => self.session_path = value,
            name if of_the_server(name) => self.named.push(name.to_string()),
            _ => {}
        }
    }

    fn sessions(&self, plan: &Plan) -> Sessions {
        // The other folders of the sandbox are the ones of one process.
        // `5;/data/sessions` says how many folders deep the files lie.
        let folder = |path: &str| path.rsplit(';').next().unwrap_or_default().to_string();
        let is_shared = |path: &str| plan.run.mounts.iter().any(|mount| matches!(mount.source, MountSource::Persist { .. }) && Path::new(&folder(path)).starts_with(&mount.guest));
        match (&self.session_handler, &self.session_path) {
            (Some(_), _) => Sessions::WhereTheVersionSays,
            (None, Some(path)) if is_shared(path) => Sessions::WhereTheVersionSays,
            (None, None) if self.basedir.as_ref().is_none_or(|dirs| covers_all(dirs, plan)) => Sessions::InTheirFolder,
            (None, Some(_) | None) => Sessions::OfEachProcess,
        }
    }

    /// The list of the functions that are taken out, in small letters; `None` for one that is made of something else than names.
    fn taken_out(&self) -> Option<Vec<String>> {
        let list = self.disabled.as_deref().unwrap_or_default();
        list.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_, ".contains(&byte)).then(|| list.split([',', ' ']).filter(|name| !name.is_empty()).map(str::to_ascii_lowercase).collect())
    }

    fn mail(&self) -> Mail {
        match self.taken_out() {
            None => Mail::Unread,
            Some(names) if names.iter().any(|name| name == "mail") => Mail::TakenOut,
            Some(mut names) => {
                names.push("mail".to_string());
                Mail::ThroughTheDoor { without: names.join(",") }
            }
        }
    }

    /// Whether PHP can read the file of the runner and this one the first file of the version: a path in a setting is text between quotes. A list
    /// of folders that is made of several such texts is not taken apart here.
    fn lets_ours_run(&self) -> bool {
        self.code == Code::InAFile
            && self.prepend.as_ref().is_none_or(|path| !path.contains(['"', '\\', '$']))
            && self.basedir.as_ref().is_none_or(|dirs| !dirs.contains('"'))
            && self.taken_out().is_none_or(|names| !names.iter().any(|name| name == "get_cfg_var"))
    }
}

/// The settings of this command, and the place in it before which a setting may stand that wins over all of them. `None` when nobody knows here
/// what PHP reads: a settings file that is not one of the version, or an option that is not known.
fn settings(words: &[String], plan: &Plan) -> Option<(Settings, usize)> {
    let options = options(words)?;
    let mut found = Settings::default();
    // With these two PHP reads more files, and what stands in them wins over the file that a command names. Without a value they are nothing.
    let has = |name: &str| plan.run.env.iter().any(|(have, value)| have == name && !value.is_empty());
    match options.file {
        File::Ignored => {}
        File::Usual if has("PHPRC") || has("PHP_INI_SCAN_DIR") => return None,
        File::Usual => {}
        File::At(_) if has("PHP_INI_SCAN_DIR") => return None,
        File::At(guest) | File::OnlyAt(guest) => {
            // The path is one of the guest: the folder of the version is mounted somewhere in it.
            let guest = Path::new(&plan.run.workdir).join(guest);
            let inside = plan.run.mounts.iter().filter(|mount| matches!(mount.source, MountSource::Tree)).find_map(|mount| guest.strip_prefix(&mount.guest).ok())?;
            if inside.components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
                return None;
            }
            let path = plan.tree.join(inside);
            if !fs::metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_INI) {
                return None;
            }
            found = read_settings(&String::from_utf8_lossy(&fs::read(&path).ok()?));
        }
    }
    for (name, value) in &options.settings {
        found.take(name, value);
        if name.trim() == "session.save_path" && found.session_path.is_none() {
            // An empty word of the command wins over the one of the runner: the sessions stay where each process has its own.
            found.session_path = Some(String::new());
        }
    }
    found.code = options.code;
    Some((found, options.end))
}

/// The settings file that a command names.
#[derive(Debug, Default, PartialEq, Eq)]
enum File {
    /// It names none, and the sandbox has none at the places where PHP looks then.
    #[default]
    Usual,
    At(String),
    /// With `-n` too: PHP reads this one and looks nowhere else.
    OnlyAt(String),
    /// `-n` and no name: PHP reads none.
    Ignored,
}

/// What the words of a command say to PHP itself.
#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    file: File,
    /// Each `-d NAME=VALUE`, in their order.
    settings: Vec<(String, String)>,
    code: Code,
    /// The place after the last option: the script, or the end.
    end: usize,
}

/// The options of PHP that take a value, and the ones that stand alone, each with its long name. A command with another one is not read.
static WITH_VALUE: [(char, &str); 11] = [
    ('B', "process-begin"), ('c', "php-ini"), ('d', "define"), ('E', "process-end"), ('F', "process-file"), ('f', "file"), ('R', "process-code"), ('r', "run"), ('S', "server"), ('t', "docroot"),
    ('z', "zend-extension"),
];
static ALONE: [(char, &str); 7] = [('a', "interactive"), ('C', "no-chdir"), ('e', "profile-info"), ('H', "hide-args"), ('l', "syntax-check"), ('n', "no-php-ini"), ('q', "no-header")];

impl Options {
    /// `-n`: the file that a command names is read all the same, whichever of the two stands first.
    fn no_other_file(&mut self) {
        self.file = match std::mem::take(&mut self.file) {
            File::Usual | File::Ignored => File::Ignored,
            File::At(path) | File::OnlyAt(path) => File::OnlyAt(path),
        };
    }

    fn file_is(&mut self, path: String) {
        self.file = match self.file {
            File::Usual | File::At(_) => File::At(path),
            File::Ignored | File::OnlyAt(_) => File::OnlyAt(path),
        };
    }
}

/// Reads the words as PHP does: the first one that is no option is the script, and the ones after it are for the script.
fn options(words: &[String]) -> Option<Options> {
    let mut found = Options { end: 1, ..Options::default() };
    while let Some(word) = words.get(found.end).filter(|word| word.len() > 1 && word.starts_with('-') && *word != "--") {
        found.end += 1;
        // The option that takes a value, and what stands beside it in this word.
        let (letter, beside) = if let Some(long) = word.strip_prefix("--") {
            let (name, value) = long.split_once('=').unwrap_or((long, ""));
            if let Some((letter, _)) = ALONE.iter().find(|(_, known)| *known == name) {
                if *letter == 'n' {
                    found.no_other_file();
                }
                continue;
            }
            (WITH_VALUE.iter().find(|(_, known)| *known == name)?.0, value)
        } else {
            let letters = &word[1..];
            let at = letters.find(|letter| WITH_VALUE.iter().any(|(known, _)| *known == letter));
            let alone = &letters[..at.unwrap_or(letters.len())];
            if !alone.chars().all(|letter| ALONE.iter().any(|(known, _)| *known == letter)) {
                return None;
            }
            if alone.contains('n') {
                found.no_other_file();
            }
            let Some(at) = at else { continue };
            // Each of these letters is one byte.
            let beside = &letters[at + 1..];
            (letters[at..].chars().next()?, beside.strip_prefix('=').unwrap_or(beside))
        };
        let value = if beside.is_empty() {
            found.end += 1;
            words.get(found.end - 1)?.as_str()
        } else {
            beside
        };
        match letter {
            'c' => found.file_is(value.to_string()),
            'r' | 'R' | 'B' | 'E' | 'F' => found.code = Code::InTheCommand,
            'd' => {
                let (name, value) = value.split_once('=').unwrap_or((value, "1"));
                found.settings.push((name.to_string(), value.to_string()));
            }
            _ => {}
        }
    }
    Some(found)
}

/// Whether the runner has a value of its own for settings of this kind, where the version has none.
fn of_the_server(name: &str) -> bool {
    name.starts_with("opcache.") || AUTHORITIES.contains(&name)
}

/// The last value of each setting, as PHP takes it.
fn read_settings(text: &str) -> Settings {
    let mut found = Settings::default();
    // What stands under `[PATH=...]` and `[HOST=...]` is for the requests of a web server, and PHP does not take it on a command line.
    let special = |line: &str| line.trim_start().get(..5).is_some_and(|start| start.eq_ignore_ascii_case("[path") || start.eq_ignore_ascii_case("[host"));
    for line in text.lines().take_while(|line| !special(line)) {
        let Some((name, value)) = line.split_once('=').filter(|(name, _)| !name.contains(';')) else { continue };
        found.take(name, without_remark(value.trim()));
    }
    found
}

/// The value without the remark behind it. A `;` between quotes begins none. What is made of more than one text between quotes stays as it is, with
/// its quotes, so nobody takes a part of it for the whole.
fn without_remark(value: &str) -> &str {
    let Some(rest) = value.strip_prefix('"') else { return value.split(';').next().unwrap_or_default() };
    match rest.split_once('"') {
        Some((text, behind)) if !text.ends_with('\\') && (behind.trim().is_empty() || behind.trim_start().starts_with(';')) => text,
        Some(_) | None => value,
    }
}

/// The words of a command of this version, with the settings that make PHP read the file. A command that is not PHP, and an app that has no
/// such file, stay as they are; so does a command whose settings cannot be read here ([`left_out`]): its pages are there, and that is all.
#[must_use]
pub fn with_prepend(mut words: Vec<String>, plan: &Plan, secrets_dir: &Path) -> Vec<String> {
    if words.first().is_none_or(|word| word != "php") || !secrets_dir.join(PREPEND_FILE).is_file() {
        return words;
    }
    let Some((found, end)) = settings(&words, plan).filter(|(found, _)| found.lets_ours_run()) else { return words };
    let file = format!("{GUEST_SECRETS}/{PREPEND_FILE}");
    let mut own = vec![format!("auto_prepend_file={file}")];
    if let Some(first) = &found.prepend {
        own.push(format!("{OWN_FIRST}=\"{first}\""));
    }
    match found.mail() {
        Mail::ThroughTheDoor { without } if plan.outside.is_some() => own.extend([format!("disable_functions={without}"), format!("{OWN_MAIL}=1")]),
        Mail::ThroughTheDoor { .. } | Mail::TakenOut | Mail::Unread => {}
    }
    // The list of the version gets this one file, which holds no secret, and not the folder of the secrets.
    if let Some(basedir) = found.basedir.filter(|dirs| !covers(dirs, &file)) {
        own.push(format!("open_basedir={basedir}:{file}"));
    }
    // PHP takes the last word of each setting, so they stand after all others.
    words.splice(end..end, own.into_iter().flat_map(|setting| ["-d".to_string(), setting]));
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
    if next <= now || settings(&plan.run.command, plan).is_none_or(|(found, _)| found.named.iter().any(|name| name == CACHE_SIZE)) {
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
    let Some((found, _)) = settings(&words, plan) else { return words };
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
