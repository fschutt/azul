use super::*;

/// Each of these was in the environment of a person and reached the steps of a job, because its name begins like one of the list.
#[test]
fn a_name_that_only_begins_like_one_of_the_list_is_not_in_it() {
    for name in [
        "GITHUB_PAT", "GITHUB_KEY", "GITHUB_", "GITHUB_SHA_KEY", "GITHUB_APP_KEY", "RUNNER_X", "RUNNER_REGISTRATION", "AZCI_X", "AZCI_SOMETHING_KEY", "AZCI_CACHE_SIGN_KEY", "AZCI_CACHE_SIGN_HOME",
        "AZCI_MESH_HOME", "AZCI_MASK_0", "AZCI_TURSO_URL", "XDG_PAT", "LC_PAT", "HOME_KEY", "",
    ] {
        assert!(!has(name), "{name}");
    }
}

#[test]
fn the_names_of_a_runner_and_of_the_system_are_in_the_list() {
    for name in ["GITHUB_SHA", "GITHUB_REF", "GITHUB_ACTION_PATH", "GITHUB_OUTPUT", "GITHUB_ACTOR", "RUNNER_TEMP", "RUNNER_OS", "AZCI_STEP_RUNNING", "AZCI_WASMER", "XDG_RUNTIME_DIR", "LC_ALL", "PATH", "Path", "github_sha"] {
        assert!(has(name), "{name}");
    }
}

/// A step that calls azci takes its tools from the store that the machine has set, and not from the public one.
#[test]
fn the_azci_of_a_step_finds_the_store_of_tools_of_this_machine() {
    for name in ["AZCI_TOOLS", "AZCI_SQLITE", "AZCI_MASTER_URL"] {
        assert!(has(name), "{name}");
    }
}

#[test]
fn no_name_of_the_list_looks_like_a_secret() {
    for name in [OF_THE_SYSTEM, OF_A_BUILD, OF_A_RUNNER, OF_THE_RUN, OF_AZCI].iter().copied().flatten() {
        assert!(!crate::job_run::withheld(name) && !name.ends_with("_KEY") && !name.ends_with("_PAT"), "{name}");
    }
}
