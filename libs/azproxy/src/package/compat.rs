//! The file that PHP runs before each script of a packaged site (`auto_prepend_file`, `azrun-start.php`): it gives the framework its
//! variables and folders, and brings back what PHP 8 took from old code (`compat/azl-compat.php`), when the site needs it.

use super::{
    facts::{Facts, LONG_ARRAYS},
    frameworks::Platform,
    quotes::Escaping,
};

/// The functions that PHP 7 and 8 took, and `azl\lenient` (see the head of the file).
pub static LIBRARY: &str = include_str!("../../compat/azl-compat.php");
/// Its name in the app folder; `/azrun-*` is never served.
pub const LIBRARY_NAME: &str = "azrun-compat.php";

/// What the start file does.
#[derive(Clone, Debug, Default)]
pub struct Start {
    /// Variables copied from the environment to `$_SERVER`.
    pub server_vars: Vec<String>,
    /// PHP lines of the framework.
    pub lines: String,
    /// Folders made when they are not there.
    pub folders: Vec<String>,
    /// The library is read: the functions with its names that the site defines itself.
    pub library: Option<Vec<String>>,
    /// Whether the library escapes what visitors send, as `magic_quotes_gpc` did.
    pub escaping: Escaping,
    /// The variables of PHP 4 that the site reads (`HTTP_GET_VARS`), with what each is now.
    pub long_arrays: Vec<(String, String)>,
    /// The file that the template of the app has for this ([`super::frameworks::of_template`]), by its name in the app folder.
    pub of_template: Option<&'static str>,
    /// The prepend file of the old server, run last.
    pub then: Option<String>,
}

impl Start {
    #[must_use]
    pub fn of(platform: Option<&Platform>) -> Start {
        let own = |items: &[&str]| items.iter().map(|item| (*item).to_string()).collect();
        platform.map_or_else(Start::default, |platform| Start { server_vars: own(platform.server_vars), lines: platform.start.to_string(), folders: own(platform.folders), ..Start::default() })
    }

    /// Adds what the code of the site needs; `lenient`: the build calls `azl\lenient`.
    pub fn add_legacy(&mut self, facts: &Facts, lenient: bool, escaping: &Escaping) {
        self.escaping = escaping.clone();
        if lenient || escaping.is_needed() || !facts.shims.is_empty() {
            self.library = Some(facts.own_shims.iter().cloned().collect());
        }
        self.long_arrays = LONG_ARRAYS.iter().filter(|(old, _)| facts.long_arrays.contains(*old)).map(|(old, new)| ((*old).to_string(), (*new).to_string())).collect();
        if facts.mysqli && !facts.mysqli_throws && !facts.is_php_8 {
            self.lines.push_str("// PHP 8.1 throws on an error of the database; the code of the site looks at the answer.\nextension_loaded('mysqli') && mysqli_report(MYSQLI_REPORT_OFF);\n");
        }
    }

    /// Whether there is anything to do besides the prepend file of the old server.
    #[must_use]
    pub fn is_needed(&self) -> bool {
        !self.server_vars.is_empty() || !self.lines.is_empty() || !self.folders.is_empty() || self.library.is_some() || !self.long_arrays.is_empty() || self.of_template.is_some()
    }
}

/// A text as a PHP string in single quotes.
#[must_use]
pub fn php_string(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn php_list(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| php_string(item)).collect();
    format!("[{}]", quoted.join(", "))
}

/// The text of `azrun-start.php`.
#[must_use]
pub fn start_php(start: &Start) -> String {
    let mut out = String::from("<?php\n// Written by azproxy package: runs before each script of the site.\n");
    if !start.server_vars.is_empty() {
        out.push_str(&format!("foreach ({} as $azName) {{\n    if (!isset($_SERVER[$azName]) && getenv($azName) !== false) {{\n        $_SERVER[$azName] = getenv($azName);\n    }}\n}}\n", php_list(&start.server_vars)));
    }
    if !start.folders.is_empty() {
        out.push_str(&format!("foreach ({} as $azName) {{\n    is_dir($azName) || @mkdir($azName, 0700, true);\n}}\n", php_list(&start.folders)));
    }
    out.push_str(&start.lines);
    if !start.server_vars.is_empty() || !start.folders.is_empty() {
        out.push_str("unset($azName);\n");
    }
    if let Some(own) = &start.library {
        if start.escaping.is_needed() {
            out.push_str("define('AZL_COMPAT_ESCAPES', true);\n");
        }
        out.push_str(&format!("define('AZL_COMPAT_OWN', {});\nrequire __DIR__ . '/{LIBRARY_NAME}';\n", php_list(own)));
    }
    for (old, new) in &start.long_arrays {
        out.push_str(&format!("${old} = &${new};\n"));
    }
    if let Some(name) = start.of_template {
        out.push_str(&format!("require __DIR__ . {};\n", php_string(&format!("/{name}"))));
    }
    if let Some(path) = &start.then {
        out.push_str(&format!("require {};\n", php_string(path)));
    }
    out
}

#[cfg(test)]
#[path = "compat_test.rs"]
mod tests;
