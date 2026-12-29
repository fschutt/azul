//! Server functions: functions of a site that stay on the server and that its pages call as if they were local (DESIGN 3B of the browser
//! PHP). The proxy checks who calls and what is sent; this module runs the function.
//!
//! - [`frame`]: what the runner and a program in a sandbox say to each other, for any language;
//! - [`set`]: the functions of a version, as the proxy announces them;
//! - [`wire`]: one call over the socket of the runner;
//! - [`pool`]: the sandboxes that stand by, one process for one call;
//! - [`direct`]: a sandbox that is none, a program of the machine, for the tests;
//! - [`host`]: the sandboxes of the engine: one process has the engine and the compiled program and splits off a process for each sandbox;
//! - `inside` (feature `sandbox`): that process itself;
//! - [`own`]: the program that a site brings: its own host, its own folder and its limits;
//! - [`turns`]: whose program is compiled now.

pub mod direct;
pub mod doors;
pub mod frame;
#[cfg(test)]
#[path = "guest_test.rs"]
pub(crate) mod guest;
pub mod host;
#[cfg(all(feature = "sandbox", target_os = "linux"))]
pub mod inside;
#[cfg(any(test, all(feature = "sandbox", target_os = "linux")))]
mod kept;
pub mod own;
pub mod pool;
#[cfg(all(feature = "sandbox", target_os = "linux"))]
pub mod readonly;
pub mod set;
pub mod turns;
pub mod wire;

/// The program that speaks the frames for PHP. The guest finds it under [`GUEST_FOLDER`].
pub static PHP_PROGRAM: &str = include_str!("azl-fn.php");
/// The folder of the guest with the runner's own file, which lies in the memory of the sandbox, and the one with the server tree of the site.
pub static GUEST_FOLDER: &str = "/azl";
pub static GUEST_TREE: &str = "/app";

/// The words that start PHP with [`PHP_PROGRAM`]: what the site prints is no part of an answer, and an error is a line of the log.
#[must_use]
pub fn php_words() -> Vec<String> {
    // The cache of compiled files is of no use to a program that serves one call, and it costs 128 MB and two thirds of the start.
    let settings = ["opcache.enable=0", "opcache.enable_cli=0", "display_errors=stderr", "display_startup_errors=1", "log_errors=0", "html_errors=0", "error_reporting=E_ALL", "max_execution_time=0", "implicit_flush=0", "output_buffering=0", "variables_order=EGPCS", "user_ini.filename="];
    let mut words = vec!["-n".to_string()];
    words.extend(settings.iter().flat_map(|setting| ["-d".to_string(), (*setting).to_string()]));
    words.push(format!("{GUEST_FOLDER}/azl-fn.php"));
    words
}
