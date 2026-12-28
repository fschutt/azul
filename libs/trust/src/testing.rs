//! For the tests of the clients: does this client read the section at all? The file is named by the environment, which
//! belongs to the whole process, so such a test runs in a process of its own.

use std::time::Duration;

use azlin_run_program::{Env, Program, Run, Time};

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
        let program = Program::file(std::env::current_exe().expect("this program"));
        let env = Env::WholeOfThePerson { because: "it is this test program again" };
        let ran = Run::new(program, ["--exact", &test, "--nocapture"], env, Time::AtMost(Duration::from_secs(120)))
            .variable(CHILD, expected)
            .variable(CONFIG_VAR, config)
            .run()
            .expect("a second process of the tests");
        assert!(!ran.out.text().contains("running 0 tests"), "{test} is no test of this program");
        assert!(ran.went_well(), "with {config:?} the server was not {expected}: it {}, {}", ran.end, ran.err.text());
    }
    let _ = std::fs::remove_dir_all(&folder);
}
