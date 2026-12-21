//! The file that PHP runs before each script of a packaged site (`auto_prepend_file`, `azrun-start.php`): it gives the framework its
//! variables and folders, and brings back what PHP 8 took from old code (`compat/azl-compat.php`), when the site needs it.

use super::frameworks::Platform;

/// What the start file does.
#[derive(Clone, Debug, Default)]
pub struct Start {
    /// Variables copied from the environment to `$_SERVER`.
    pub server_vars: Vec<String>,
    /// PHP lines of the framework.
    pub lines: String,
    /// Folders made when they are not there.
    pub folders: Vec<String>,
    /// The prepend file of the old server, run last.
    pub then: Option<String>,
}

impl Start {
    #[must_use]
    pub fn of(platform: Option<&Platform>) -> Start {
        let own = |items: &[&str]| items.iter().map(|item| (*item).to_string()).collect();
        platform.map_or_else(Start::default, |platform| Start { server_vars: own(platform.server_vars), lines: platform.start.to_string(), folders: own(platform.folders), then: None })
    }

    /// Whether there is anything to do besides the prepend file of the old server.
    #[must_use]
    pub fn is_needed(&self) -> bool {
        !self.server_vars.is_empty() || !self.lines.is_empty() || !self.folders.is_empty()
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
    if let Some(path) = &start.then {
        out.push_str(&format!("require {};\n", php_string(path)));
    }
    out
}

#[cfg(test)]
#[path = "compat_test.rs"]
mod tests;
