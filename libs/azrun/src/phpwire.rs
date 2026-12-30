//! What every PHP app gets besides its environment, without a change of its files: one more file that PHP reads first (`auto_prepend_file`), once
//! for each request, before a script and before the router of the app ([`crate::phprouter`]). It stands beside the secrets of the app, so it is
//! written new at each start and is part of no version.
//!
//! - `mail()` and `mb_send_mail()` hand their mail to the mail door ([`MAIL`]). PHP would start a program for it, and there is none in the sandbox.
//! - What opens an address of `https` finds the proxy to the hosts that the version may reach ([`HOSTS`]).
//! - The relay of the database knows a request by the user that its connection signs in with, and gives it the answers that were asked ahead for
//!   it or that are kept for everybody ([`END`]): the variables with the user get this name for the request that runs.
//!
//! Then the file reads the one that the version itself names there, which each command says in its words ([`OWN_FIRST`]). This module knows no
//! app by its name. What one app needs besides (a WordPress has its database in constants and not in variables) is a file of its version that
//! comes from its template, and `run.processes` says whether several of its processes may work at once.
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
    phprouter::{self, Front, Place},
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
/// The settings by which the words of a command tell the file of the runner that `mail()` is its own, and which first file the version has. PHP
/// knows them for this file alone.
static OWN_MAIL: &str = "azl.mail";
/// The functions of PHP that start a program to send a mail, each with the setting that says it was taken out for the one of the runner. The first
/// one is needed for the other.
static SEND: [(&str, &str); 2] = [("mail", OWN_MAIL), ("mb_send_mail", "azl.mb_send_mail")];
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
                    Ok(Sessions::InTheirFolder | Sessions::WhereTheVersionSays) => true,
                    Ok(Sessions::OfEachProcess) | Err(_) => false,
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

/// Whether the runner has lines of its own for the start file of this version: it is PHP and has a way out of its sandbox.
pub(crate) fn has_lines(plan: &Plan) -> bool {
    runs_php(plan) && (plan.relay.is_some() || plan.outside.is_some())
}

/// The start file for this version: the lines of the runner, then the start file of the app. `None` for an app that has no such lines, and
/// whose own start file runs without the runner.
#[must_use]
pub fn prepend_for(plan: &Plan) -> Option<String> {
    let front = phprouter::front(plan);
    let mut text = ONCE.to_string();
    let mut then = THEN.to_string();
    match &front {
        // At an address that is no file PHP names the router there, and the app finds its own.
        Front::Stands { word, .. } => text.push_str(&format!("if (($_SERVER['SCRIPT_FILENAME'] ?? '') === '{GUEST_SECRETS}/{}') {{\n    $_SERVER['SCRIPT_FILENAME'] = {};\n}}\n", phprouter::ROUTER_FILE, phprouter::php_string(word))),
        Front::Unneeded | Front::Missing(_) if has_lines(plan) => {}
        Front::Unneeded | Front::Missing(_) => return None,
    }
    if let (Front::Stands { path, .. }, true) = (&front, starts_from_a_folder(plan)) {
        let folder = Path::new(path).parent().unwrap_or(Path::new("/")).join("");
        text = ONCE_AT_A_ROUTER.to_string() + text.trim_start_matches(ONCE);
        then = THEN_AT_A_ROUTER.replace("FOLDER_OF_THE_ROUTER", &phprouter::php_string(&folder.display().to_string()));
    }
    if has_lines(plan) {
        lines(plan, &mut text);
    }
    text.push_str(&then);
    Some(text)
}

/// Whether PHP finds the start file of the app from the folder of each script, as `start.php`, or whether that is known only when it runs
/// (`${NAME}/start.php`).
fn starts_from_a_folder(plan: &Plan) -> bool {
    settings(&plan.run.command, plan).is_ok_and(|(found, _)| match found.prepend {
        Value::Text(path) | Value::Filled(path) => !path.starts_with('/'),
        Value::Unsaid | Value::Empty | Value::Unread => false,
    })
}

fn lines(plan: &Plan, text: &mut String) {
    text.push_str(HEAD);
    // A name that means something in the pattern is none that the proxy gives.
    if let Some(user) = plan.relay.as_ref().map(|relay| relay.user.as_str()).filter(|user| !user.is_empty() && user.bytes().all(|byte| byte.is_ascii_alphanumeric())) {
        let names: Vec<String> = [DB_USER_ENV].into_iter().chain(USER_NAMES).chain([URL_NAME]).map(|name| format!("'{name}'")).collect();
        text.push_str(&NAME.replace("THE_USER_OF_THE_RELAY", user).replace("END_OF_THE_USER", END).replace("NAMES_WITH_THE_USER", &names.join(", ")));
    }
    let has_hosts = plan.outside.as_ref().is_some_and(|outside| outside.hosts.is_some());
    for part in [plan.relay.is_some().then_some(TROUBLE), plan.outside.is_some().then_some(MAIL), has_hosts.then_some(HOSTS)].into_iter().flatten() {
        text.push_str(part.trim_start_matches("<?php\n"));
    }
}

/// What this command goes without when the start file of the runner does not run for it.
fn without(command: &[String], plan: &Plan) -> Vec<&'static str> {
    let has_hosts = plan.outside.as_ref().is_some_and(|outside| outside.hosts.is_some());
    [
        plan.outside.is_some().then_some("mail()"),
        has_hosts.then_some("the proxy of file_get_contents()"),
        // `tuned` says them in words of the command, and only over settings that it can read.
        (has_hosts && settings(command, plan).is_err()).then_some("the certificate authorities of curl"),
        // A job and the setup answer no request.
        (plan.relay.is_some() && command == plan.run.command).then_some("the answers that are asked ahead"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What the commands of this version keep the runner from doing for them, for the log of the app: one line for each command that has something.
#[must_use]
pub fn left_out(plan: &Plan) -> Vec<String> {
    let mut said = Vec::new();
    match phprouter::front(plan) {
        Front::Missing(why) => {
            let command = &plan.run.command;
            let mut parts = without(command, plan);
            match settings(command, plan) {
                Ok((found, _)) if !found.prepend.has_something() => {}
                Ok(_) => parts.push("its start file (auto_prepend_file) at the addresses that its router answers"),
                Err(_) => parts.push("a start file (auto_prepend_file), if it has one, at the addresses that its router answers"),
            }
            said.push(format!("{}: the app runs without {}", why.text(), parts.join(", ")));
        }
        Front::Unneeded | Front::Stands { .. } => said.extend(left_out_of(&plan.run.command, plan)),
    }
    said.extend(plan.run.setup.iter().filter_map(|setup| left_out_of(&setup.command, plan).map(|what| format!("the setup: {what}"))));
    said.extend(plan.run.jobs.iter().filter_map(|job| left_out_of(&job.command, plan).map(|what| format!("the job {}: {what}", job.name))));
    said
}

fn left_out_of(command: &[String], plan: &Plan) -> Option<String> {
    command.first().filter(|word| *word == "php")?;
    let parts = without(command, plan);
    match readable(command, plan) {
        Ok(_) if plan.outside.is_none() => None,
        Ok((found, _)) => match found.mail() {
            Mail::ThroughTheDoor { .. } => None,
            Mail::TakenOut => Some("disable_functions has mail: this version has no mail()".to_string()),
            Mail::Unread => Some(format!("{}: it runs without mail()", Why::Functions.text())),
        },
        Err(_) if parts.is_empty() => None,
        Err(why) => Some(format!("{}: it runs without {}", why.text(), parts.join(", "))),
    }
}

/// The words take `mail` out of PHP and say so ([`OWN_MAIL`]).
static MAIL: &str = include_str!("php_mail.php");
static HOSTS: &str = include_str!("php_hosts.php");

/// The first file of the version comes last, outside of a function: its variables are the ones of the app.
static THEN: &str = r"if (function_exists('get_cfg_var') && (string) get_cfg_var('azl.first') !== '') {
    require get_cfg_var('azl.first');
}
";

/// Everything below it runs once for each request: PHP reads the start file before a script, some versions before the router too, and the router
/// of the runner reads it as well. A `require` is no part of the file until PHP comes to it, so the functions of an app are there once.
static ONCE: &str = r"<?php
// Written by the app runner for this start.
if (defined('AZL_STARTED')) {
    return;
}
define('AZL_STARTED', true);
";

/// [`ONCE`] for an app with a router and a start file without a whole path (`auto_prepend_file = start.php`). The first reading is the one before
/// the router. The next one is by PHP, which has come to a script and looks for the start file from the folder of that script: a file that ran
/// before the router does not run twice, another one runs now, and where there is none the script does not run, as without the runner.
static ONCE_AT_A_ROUTER: &str = r"<?php
// Written by the app runner for this start.
if (defined('AZL_STARTED')) {
    if (PHP_SAPI === 'cli-server' && (string) get_cfg_var('azl.first') !== '' && strncmp(get_cfg_var('azl.first'), '/', 1) !== 0) {
        require_once get_cfg_var('azl.first');
    }
    return;
}
define('AZL_STARTED', true);
";

/// [`THEN`] for the same app. Before the router the start file beside the router runs, if there is one. The folder that the address names is not
/// asked: a visitor could have put a `start.php` there. A job has no router, and PHP looks for the file as it always does.
static THEN_AT_A_ROUTER: &str = r"if (PHP_SAPI !== 'cli-server' || strncmp((string) get_cfg_var('azl.first'), '/', 1) === 0) {
    if ((string) get_cfg_var('azl.first') !== '') {
        require get_cfg_var('azl.first');
    }
} elseif (is_file(FOLDER_OF_THE_ROUTER . get_cfg_var('azl.first'))) {
    require_once FOLDER_OF_THE_ROUTER . get_cfg_var('azl.first');
}
";

/// An app tells a visitor that there is a database error, and the log nothing.
static TROUBLE: &str = r"// Why a page ended without its database stands in the log of the site.
if (function_exists('register_shutdown_function') && function_exists('http_response_code') && function_exists('error_log')) {
    register_shutdown_function(static function (): void {
        $number = http_response_code() === 500 && function_exists('mysqli_connect_errno') ? mysqli_connect_errno() : 0;
        if ($number !== 0) {
            error_log(sprintf('the database cannot be reached: error %d, %s', $number, mysqli_connect_error()));
        }
    });
}
";

static HEAD: &str = r"(static function (): void {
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

/// What a setting says, as PHP reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Value {
    #[default]
    Unsaid,
    /// The setting is there and has nothing in it.
    Empty,
    Text(String),
    /// One text with variables (`${NAME}`) that PHP fills in when it reads it. Handed on as it stands, it says the same.
    Filled(String),
    /// PHP makes it of several parts, or counts with it: nobody knows here what it says.
    Unread,
}

impl Value {
    fn of(text: &str) -> Value {
        if text.is_empty() {
            Value::Empty
        } else if text.contains('\u{fffd}') {
            // The place of a byte that is none of UTF-8: this is not what stands in the file.
            Value::Unread
        } else {
            Value::Text(text.to_string())
        }
    }

    /// The same for a text in which PHP fills in variables.
    fn with_variables(text: &str) -> Value {
        match Value::of(text) {
            Value::Text(text) if !text.contains("${") => Value::Text(text),
            // `$${` is no variable without quotes and one between them.
            Value::Text(text) if !text.contains("$${") && text.split("${").skip(1).all(|part| part.contains('}')) => Value::Filled(text),
            Value::Text(_) | Value::Filled(_) | Value::Unread => Value::Unread,
            Value::Empty | Value::Unsaid => Value::Empty,
        }
    }

    fn has_something(&self) -> bool {
        match self {
            Value::Unsaid | Value::Empty => false,
            Value::Text(_) | Value::Filled(_) | Value::Unread => true,
        }
    }

    /// The names of the variables in it.
    fn variables(&self) -> impl Iterator<Item = &str> {
        let text = match self {
            Value::Filled(text) => text.as_str(),
            Value::Unsaid | Value::Empty | Value::Text(_) | Value::Unread => "",
        };
        text.split("${").skip(1).filter_map(|part| part.split_once('}')).map(|(name, _)| name)
    }

    /// The text with the values of this environment, when each of its variables is there. `known` are the settings that the version writes itself:
    /// PHP looks for a variable among them first, so such a one is not taken from the environment.
    fn filled_in(&self, env: &[(String, String)], known: &[String]) -> Value {
        let Value::Filled(text) = self else { return self.clone() };
        let mut whole = String::new();
        let mut rest = text.as_str();
        while let Some((before, behind)) = rest.split_once("${") {
            let Some((name, after)) = behind.split_once('}') else { return self.clone() };
            let Some((_, value)) = env.iter().find(|(have, _)| have == name).filter(|(_, value)| !value.contains("${") && !known.iter().any(|own| own == name)) else { return self.clone() };
            whole.push_str(before);
            whole.push_str(value);
            rest = after;
        }
        whole.push_str(rest);
        Value::of(&whole)
    }

    fn is_all_variables(&self) -> bool {
        match self {
            Value::Filled(text) => text.split("${").all(|part| part.split_once('}').map_or(part, |(_, behind)| behind).trim().is_empty()),
            Value::Unsaid | Value::Empty | Value::Text(_) | Value::Unread => false,
        }
    }

    /// What stands behind the `=` in a line of a settings file.
    fn in_a_file(line: &str) -> Value {
        let line = line.trim();
        let is_the_end = |behind: &str| behind.trim_start().is_empty() || behind.trim_start().starts_with(';');
        // Between single quotes nothing is read or filled in. Between double ones PHP reads `\`, and one before the last quote keeps the text open.
        if let Some(rest) = line.strip_prefix('\'') {
            return match rest.split_once('\'') {
                Some((text, behind)) if is_the_end(behind) && !text.contains("${") => Value::of(text),
                Some(_) | None => Value::Unread,
            };
        }
        if let Some(rest) = line.strip_prefix('"') {
            return match rest.split_once('"') {
                Some((text, behind)) if is_the_end(behind) && !text.contains('\\') => Value::with_variables(text),
                Some(_) | None => Value::Unread,
            };
        }
        let text = line.split(';').next().unwrap_or_default().trim_end();
        match text.to_ascii_lowercase().as_str() {
            "none" | "off" | "no" | "false" | "null" => Value::Empty,
            "on" | "yes" | "true" => Value::Text("1".to_string()),
            // Quotes in the middle, and the signs that PHP counts with. A `$` at the end takes the next line with it.
            _ if text.contains(['"', '\'', '&', '|', '^', '~', '!', '(', ')', '=']) || text.ends_with('$') => Value::Unread,
            _ => Value::with_variables(text),
        }
    }

    /// The value of `-d NAME=VALUE`. PHP puts double quotes around one that begins with none and with no letter or digit, as a path does.
    fn in_a_command(value: &str) -> Value {
        match value.chars().next() {
            Some(first) if !first.is_ascii_alphanumeric() && first != '"' && first != '\'' => {
                if value.contains(['"', '\\']) {
                    Value::Unread
                } else {
                    Value::with_variables(value)
                }
            }
            Some(_) | None => Value::in_a_file(value),
        }
    }
}

/// Why the start file of the runner does not run for a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// A word of the command that is not known here, or that has no value.
    Word(String),
    /// The router has a variable in it.
    Router(String),
    /// The settings file is none of the version, or too large.
    File(String),
    /// This variable names more settings files, and what stands in them wins.
    Variable(&'static str),
    /// The path of the start file of the app cannot be handed on.
    StartFile,
    /// The list of folders cannot get one more.
    Folders,
    /// The list of the functions that the version takes out cannot be read.
    Functions,
    /// The start file asks with this function what the command says.
    GetCfgVar,
    /// PHP reads no start file for the code of `php -r`.
    Code,
}

impl Why {
    /// The reason in the log of the site.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Why::Word(word) => format!("the word {word:?} of the command is not known here"),
            Why::Router(word) => format!("the router {word:?} of the command is known only when it starts"),
            Why::File(path) => format!("the settings file {path:?} is none of this version, or cannot be read"),
            Why::Variable(name) => format!("{name} names more settings files"),
            Why::StartFile => "auto_prepend_file is not one plain text".to_string(),
            Why::Folders => "open_basedir is not one plain text".to_string(),
            Why::Functions => "disable_functions is not one plain text".to_string(),
            Why::GetCfgVar => "disable_functions takes get_cfg_var out".to_string(),
            Why::Code => "the code stands in the command itself (php -r), and PHP reads no start file for it".to_string(),
        }
    }
}

/// What the settings file of a command (`-c FILE`) and its own words (`-d NAME=VALUE`) say that matters here.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Settings {
    pub(crate) prepend: Value,
    basedir: Value,
    /// The functions that the version takes out of PHP.
    disabled: Value,
    session_handler: Value,
    session_path: Value,
    /// The settings among the ones of [`of_the_server`] that it names.
    named: Vec<String>,
    /// The names of all settings that were read.
    known: Vec<String>,
    runs: Runs,
}

/// What a command starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Runs {
    #[default]
    AFile,
    /// `php -r CODE` and its relatives: PHP reads no first file for it.
    CodeOfTheCommand,
    /// `php -S ADDRESS`.
    AServer,
}

/// What becomes of `mail()` in a version.
#[derive(Debug, PartialEq, Eq)]
enum Mail {
    /// The one of the runner stands in its place: PHP has no second function with a name that it has itself, so its own is taken out with this list.
    ThroughTheDoor { without: String, ours: Vec<&'static str> },
    /// The version takes it out itself, and has none.
    TakenOut,
    /// Nobody knows here what the list of the version takes out, and it must not lose any of it.
    Unread,
}

impl Settings {
    /// A later value takes the place of an earlier one, as in PHP.
    fn take(&mut self, name: &str, value: Value) {
        let name = name.trim();
        match name {
            "auto_prepend_file" => self.prepend = value,
            "open_basedir" => self.basedir = value,
            "disable_functions" => self.disabled = value,
            "session.save_handler" => self.session_handler = value,
            "session.save_path" => self.session_path = value,
            name if of_the_server(name) => self.named.push(name.to_string()),
            _ => {}
        }
        // `open_basedir = ${base}:/tmp`, and `base` stands again below it: PHP has filled in the value from above, and in a word behind the file it
        // would fill in this one.
        for earlier in [&mut self.prepend, &mut self.basedir, &mut self.disabled] {
            if earlier.variables().any(|variable| variable == name) {
                *earlier = Value::Unread;
            }
        }
        self.known.push(name.to_string());
    }

    fn sessions(&self, plan: &Plan) -> Sessions {
        match &self.session_handler {
            // Sessions in files, as every `php.ini` has them, are not a place yet: the folder is.
            Value::Text(handler) if !handler.eq_ignore_ascii_case("files") => return Sessions::WhereTheVersionSays,
            Value::Filled(_) | Value::Unread => return Sessions::OfEachProcess,
            Value::Text(_) | Value::Empty | Value::Unsaid => {}
        }
        // The other folders of the sandbox are the ones of one process. `5;/data/sessions` says how many folders deep the files lie.
        let folder = |path: &str| path.rsplit(';').next().unwrap_or_default().to_string();
        let is_shared = |path: &str| plan.run.mounts.iter().any(|mount| matches!(mount.source, MountSource::Persist { .. }) && Path::new(&folder(path)).starts_with(&mount.guest));
        let is_open = match &self.basedir {
            Value::Unsaid | Value::Empty => true,
            Value::Text(dirs) => covers_all(dirs, plan),
            Value::Filled(_) | Value::Unread => false,
        };
        match &self.session_path {
            Value::Text(path) if is_shared(path) => Sessions::WhereTheVersionSays,
            Value::Unsaid if is_open => Sessions::InTheirFolder,
            Value::Text(_) | Value::Filled(_) | Value::Unsaid | Value::Empty | Value::Unread => Sessions::OfEachProcess,
        }
    }

    /// The functions that are taken out, in small letters; `None` for a list that nobody can read here, or hand on.
    fn taken_out(&self) -> Option<Vec<String>> {
        match &self.disabled {
            Value::Unsaid | Value::Empty => Some(Vec::new()),
            Value::Text(list) if can_be_quoted(list) => Some(list.split([',', ' ']).filter(|name| !name.is_empty()).map(str::to_ascii_lowercase).collect()),
            Value::Text(_) | Value::Filled(_) | Value::Unread => None,
        }
    }

    fn mail(&self) -> Mail {
        match self.taken_out() {
            None => Mail::Unread,
            Some(names) if names.iter().any(|name| name == "mail") => Mail::TakenOut,
            Some(mut names) => {
                // A function that the version takes out itself stays out.
                let ours: Vec<(&str, &str)> = SEND.into_iter().filter(|(function, _)| !names.iter().any(|name| name == function)).collect();
                names.extend(ours.iter().map(|(function, _)| (*function).to_string()));
                Mail::ThroughTheDoor { without: names.join(","), ours: ours.into_iter().map(|(_, setting)| setting).collect() }
            }
        }
    }

    /// Whether PHP can read the start file of the runner, and this one the start file of the app. What the version says of these settings is handed
    /// on between quotes, alone or in a longer list.
    pub(crate) fn lets_ours_run(&self) -> Result<(), Why> {
        let goes_on = |value: &Value| match value {
            Value::Unsaid | Value::Empty => true,
            Value::Text(text) | Value::Filled(text) => can_be_quoted(text),
            Value::Unread => false,
        };
        if self.runs == Runs::CodeOfTheCommand {
            return Err(Why::Code);
        }
        if !goes_on(&self.prepend) {
            return Err(Why::StartFile);
        }
        // Variables with nothing in them are no limit, and one more folder would make a limit of it that has nothing of the app.
        if !goes_on(&self.basedir) || self.basedir.is_all_variables() {
            return Err(Why::Folders);
        }
        match self.taken_out() {
            Some(names) if names.iter().any(|name| name == "get_cfg_var") => Err(Why::GetCfgVar),
            // The start file of the app would not run where the list has that function, and nobody would say so.
            None if self.prepend.has_something() => Err(Why::Functions),
            Some(_) | None => Ok(()),
        }
    }
}

/// Whether PHP reads this text between double quotes as it stands.
fn can_be_quoted(text: &str) -> bool {
    !text.contains(['"', '\\'])
}

/// The settings of a command over which the runner can lay its own, and the place in it for them.
fn readable(words: &[String], plan: &Plan) -> Result<(Settings, usize), Why> {
    let (found, end) = settings(words, plan)?;
    found.lets_ours_run().map(|()| (found, end))
}

/// The settings of this command, and the place in it before which a setting may stand that wins over all of them. The error says why nobody knows
/// here what PHP reads.
pub(crate) fn settings(words: &[String], plan: &Plan) -> Result<(Settings, usize), Why> {
    let options = options(words)?;
    let mut found = Settings::default();
    // With these two PHP reads more files, and what stands in them wins over the file that a command names. Without a value they are nothing.
    let without = |names: &[&'static str]| names.iter().find(|name| plan.run.env.iter().any(|(have, value)| have == **name && !value.is_empty())).map_or(Ok(()), |name| Err(Why::Variable(*name)));
    match &options.file {
        File::Ignored => {}
        File::Usual => without(&["PHPRC", "PHP_INI_SCAN_DIR"])?,
        File::At(path) => {
            without(&["PHP_INI_SCAN_DIR"])?;
            found = settings_file(path, plan).ok_or_else(|| Why::File(path.clone()))?;
        }
        File::OnlyAt(path) => found = settings_file(path, plan).ok_or_else(|| Why::File(path.clone()))?,
    }
    if found.session_path == Value::Empty {
        // The word of the runner wins over the file, and not over an empty word of the command.
        found.session_path = Value::Unsaid;
    }
    for (name, value) in &options.settings {
        found.take(name, Value::in_a_command(value));
    }
    for value in [&mut found.prepend, &mut found.basedir, &mut found.disabled] {
        *value = value.filled_in(&plan.run.env, &found.known);
    }
    found.runs = options.runs;
    Ok((found, options.end))
}

/// Reads a settings file of the version. The path is one of the guest: the folder of the version is mounted somewhere in it.
fn settings_file(path: &str, plan: &Plan) -> Option<Settings> {
    let guest = Path::new(&plan.run.workdir).join(path);
    let inside = plan.run.mounts.iter().filter(|mount| matches!(mount.source, MountSource::Tree)).find_map(|mount| guest.strip_prefix(&mount.guest).ok())?;
    if inside.components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
        return None;
    }
    let file = plan.tree.join(inside);
    if !fs::metadata(&file).is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_INI) {
        return None;
    }
    Some(read_settings(&String::from_utf8_lossy(&fs::read(&file).ok()?)))
}

/// The settings file that a command names.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) enum File {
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
pub(crate) struct Options {
    file: File,
    /// Each `-d NAME=VALUE`, in their order.
    settings: Vec<(String, String)>,
    pub(crate) runs: Runs,
    /// The place after the last option: the script, or the end.
    pub(crate) end: usize,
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

/// Reads the words as PHP does: the first one that is no option is the script, and the ones after it are for the script. The error is the word
/// that is not known here, or that has no value.
pub(crate) fn options(words: &[String]) -> Result<Options, Why> {
    let mut found = Options { end: 1, ..Options::default() };
    while let Some(word) = words.get(found.end).filter(|word| word.len() > 1 && word.starts_with('-') && *word != "--") {
        found.end += 1;
        let unknown = || Why::Word(word.clone());
        // The option that takes a value, and what stands beside it in this word.
        let (letter, beside) = if let Some(long) = word.strip_prefix("--") {
            let (name, value) = long.split_once('=').unwrap_or((long, ""));
            if let Some((letter, _)) = ALONE.iter().find(|(_, known)| *known == name) {
                if *letter == 'n' {
                    found.no_other_file();
                }
                continue;
            }
            (WITH_VALUE.iter().find(|(_, known)| *known == name).ok_or_else(unknown)?.0, value)
        } else {
            let letters = &word[1..];
            let first = letters.char_indices().find(|(_, letter)| WITH_VALUE.iter().any(|(known, _)| known == letter));
            let alone = &letters[..first.map_or(letters.len(), |(at, _)| at)];
            if !alone.chars().all(|letter| ALONE.iter().any(|(known, _)| *known == letter)) {
                return Err(unknown());
            }
            if alone.contains('n') {
                found.no_other_file();
            }
            let Some((at, letter)) = first else { continue };
            // Each of these letters is one byte.
            let beside = &letters[at + 1..];
            (letter, beside.strip_prefix('=').unwrap_or(beside))
        };
        let value = if beside.is_empty() {
            found.end += 1;
            words.get(found.end - 1).ok_or_else(unknown)?.as_str()
        } else {
            beside
        };
        match letter {
            'c' => found.file_is(value.to_string()),
            'r' | 'R' | 'B' | 'E' | 'F' => found.runs = Runs::CodeOfTheCommand,
            'S' => found.runs = Runs::AServer,
            'd' => {
                let (name, value) = value.split_once('=').unwrap_or((value, "1"));
                found.settings.push((name.to_string(), value.to_string()));
            }
            _ => {}
        }
    }
    Ok(found)
}

/// Whether the runner has a value of its own for settings of this kind, where the version has none.
fn of_the_server(name: &str) -> bool {
    name.starts_with("opcache.") || AUTHORITIES.contains(&name)
}

/// The last value of each setting, as PHP takes it.
fn read_settings(text: &str) -> Settings {
    let mut found = Settings::default();
    // What stands under `[PATH=...]` and `[HOST=...]` is for the requests of a web server, and PHP does not take it on a command line. It never leaves
    // such a part again: the sections after it belong to it, whatever their names are.
    let special = |line: &str| {
        let name = line.trim_start().strip_prefix('[').and_then(|name| name.split(']').next()).unwrap_or_default();
        // PHP takes quotes off the name.
        let name = name.trim_start().strip_prefix(['"', '\'']).map_or(name, |name| name.trim_end().trim_end_matches(['"', '\'']));
        name.len() > 4 && name.get(..4).is_some_and(|start| start.eq_ignore_ascii_case("path") || start.eq_ignore_ascii_case("host"))
    };
    for line in text.lines().take_while(|line| !special(line)) {
        let Some((name, value)) = line.split_once('=').filter(|(name, _)| !name.contains(';')) else { continue };
        found.take(name, Value::in_a_file(value));
    }
    found
}

/// The words of a command of this version, with the settings that make PHP read the start file, and with the router of the runner where the app
/// has one. A command that is not PHP, and an app that has no such file, stay as they are; so does a command whose settings cannot be read here
/// ([`left_out`]): its pages are there, and that is all.
#[must_use]
pub fn with_prepend(mut words: Vec<String>, plan: &Plan, secrets_dir: &Path) -> Vec<String> {
    if words.first().is_none_or(|word| word != "php") || !secrets_dir.join(PREPEND_FILE).is_file() {
        return words;
    }
    let Ok((found, end)) = readable(&words, plan) else { return words };
    let router = match phprouter::place(&words, plan) {
        Place::At(at) => Some(at),
        Place::Unneeded if has_lines(plan) => None,
        // PHP reads the start file of the app by itself, or nobody does: then mail() stays the one of PHP too.
        Place::Unneeded | Place::Left => return words,
    };
    let mut files = vec![format!("{GUEST_SECRETS}/{PREPEND_FILE}")];
    let mut own = vec![format!("auto_prepend_file={}", files[0])];
    if let Some(at) = router {
        files.push(format!("{GUEST_SECRETS}/{}", phprouter::ROUTER_FILE));
        words[at].clone_from(&files[1]);
    }
    if let Value::Text(first) | Value::Filled(first) = &found.prepend {
        own.push(format!("{OWN_FIRST}=\"{first}\""));
    }
    match found.mail() {
        Mail::ThroughTheDoor { without, ours } if plan.outside.is_some() => {
            own.push(format!("disable_functions=\"{without}\""));
            own.extend(ours.into_iter().map(|setting| format!("{setting}=1")));
        }
        Mail::ThroughTheDoor { .. } | Mail::TakenOut | Mail::Unread => {}
    }
    // Where the app reads which of its folders are full.
    if plan.run.mounts.iter().any(|mount| matches!(mount.source, MountSource::Persist { .. })) {
        files.push(crate::notes::GUEST_FULL.to_string());
    }
    // The list of the version gets these places, which hold no secret, and not the folder of the secrets.
    match &found.basedir {
        Value::Text(dirs) if files.iter().all(|file| covers(dirs, file)) => {}
        Value::Text(dirs) | Value::Filled(dirs) => own.push(format!("open_basedir=\"{dirs}:{}\"", files.join(":"))),
        Value::Unsaid | Value::Empty | Value::Unread => {}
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
    if next <= now || !settings(&plan.run.command, plan).is_ok_and(|(found, _)| found.named.iter().all(|name| name != CACHE_SIZE)) {
        return None;
    }
    fs::write(run_dir.join(CACHE_FILE), next.to_string()).ok()?;
    Some(next)
}

/// The version failed: its next start begins with the size that PHP takes by itself.
pub fn forget_size(run_dir: &Path) {
    let _ = fs::remove_file(run_dir.join(CACHE_FILE));
}

/// Settings that send the error messages of PHP to the log of the site instead of the page. Such a message can contain file paths, SQL statements and
/// the values of variables.
static ERRORS_TO_THE_LOG: [&str; 3] = ["display_errors=0", "display_startup_errors=0", "log_errors=1"];

/// The words of a command of PHP with the settings of a server, where neither its settings file nor its own words name them. `serves` is false
/// for a job: it runs each file once, and nobody but the owner reads what it says.
#[must_use]
pub fn tuned(mut words: Vec<String>, plan: &Plan, run_dir: &Path, serves: bool) -> Vec<String> {
    if words.first().is_none_or(|word| word != "php") {
        return words;
    }
    let quiet = ERRORS_TO_THE_LOG.iter().filter(|_| serves).flat_map(|setting| ["-d".to_string(), (*setting).to_string()]);
    let Ok((found, end)) = settings(&words, plan) else {
        // Nobody knows where the settings of this command end; before them they still win over every settings file.
        words.splice(1..1, quiet);
        return words;
    };
    // After its own settings: neither a file nor a word of the version sends errors to visitors.
    words.splice(end..end, quiet);
    // What the command itself says stands after these words, and PHP takes the last one.
    let mut own = Vec::new();
    if matches!(&found.basedir, Value::Text(dirs) if covers_all(dirs, plan)) {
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
