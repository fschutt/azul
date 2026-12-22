//! For the tests of the clients: does this client read the section at all? The file is named by the environment, which
//! belongs to the whole process, so such a test runs in a process of its own.

use std::process::Command;

use crate::CONFIG_VAR;

/// The variable that says to a test that it is the second process, and which one.
const CHILD: &str = "AZLIN_TRUST_TEST";

/// Runs `reaches` (does the client get an answer?) twice, each time in a process of its own: without a config, where it has to
/// say yes, and with one that cannot be read, where it has to say no. A client that does not ask what the person has blocked
/// says yes both times and fails.
///
/// `module` is the `module_path!()` of the calling test and `test` the name of its function.
///
/// # Panics
///
/// The client reached the server under a config nobody can read, or did not reach it without one.
pub fn follows_the_shared_config(module: &str, test: &str, reaches: impl FnOnce() -> bool) {
    if let Ok(expected) = std::env::var(CHILD) {
        let ok = reaches() == (expected == "reached");
        std::process::exit(if ok { 0 } else { 1 });
    }
    // The test program lists a test by its path below the crate.
    let test = module.split_once("::").map_or_else(|| test.to_string(), |(_, below)| format!("{below}::{test}"));
    let folder = std::env::temp_dir().join(format!("azlin-trust-{}-{}", std::process::id(), test.replace(':', "-")));
    std::fs::create_dir_all(&folder).expect("a folder for the config");
    let broken = folder.join("config.json");
    std::fs::write(&broken, "{\"trust\": {\"distrusted_roots\": [\"nowhere.pem\"]}}").expect("the config");
    for (config, expected) in [("off".as_ref(), "reached"), (broken.as_os_str(), "refused")] {
        let run = Command::new(std::env::current_exe().expect("this program"))
            .args(["--exact", &test, "--nocapture"])
            .env(CHILD, expected)
            .env(CONFIG_VAR, config)
            .output()
            .expect("a second process of the tests");
        let said = String::from_utf8_lossy(&run.stderr);
        let listed = String::from_utf8_lossy(&run.stdout);
        assert!(!listed.contains("running 0 tests"), "{test} is no test of this program");
        assert!(run.status.success(), "with {config:?} the server was not {expected}: {said}");
    }
    let _ = std::fs::remove_dir_all(&folder);
}
