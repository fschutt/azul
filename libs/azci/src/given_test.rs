use std::{fs, path::PathBuf};

use super::*;

/// An environment for a test.
fn of<'a>(all: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |name| all.iter().find(|(there, _)| *there == name).map(|(_, value)| (*value).to_string())
}

fn names(variables: &Variables) -> Vec<String> {
    variables.iter().map(|(name, _)| name.to_string_lossy().into_owned()).collect()
}

fn owned(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

/// Variables of a person that begin like those of a runner or of azci, and others that a job has nothing to do with.
static PLANTED: [&str; 16] = [
    "GITHUB_PAT", "GITHUB_TOKEN", "GITHUB_MINE", "RUNNER_X_KEY", "RUNNER_MINE", "AZCI_MINE", "AZCI_TURSO_TOKEN", "AZCI_CACHE_SIGN_KEY", "AZCI_HOOK_SECRET", "XDG_MINE", "LC_MINE",
    "ACTIONS_RUNTIME_TOKEN", "ANTHROPIC_API_KEY", "SSH_AUTH_SOCK", "HTTPS_PROXY", "DATABASE_URL",
];

#[test]
fn a_step_gets_the_names_of_the_list_and_no_name_that_only_begins_like_one() {
    let known = ["PATH", "HOME", "LANG", "LC_ALL", "TMPDIR", "CI", "GITHUB_REPOSITORY", "GITHUB_ACTOR", "RUNNER_OS", "AZCI_STEP_RUNNING", "RUSTUP_TOOLCHAIN"];
    let all: Vec<(&str, &str)> = known.iter().chain(&PLANTED).map(|name| (*name, "x")).collect();
    let here = all.iter().map(|(name, _)| (*name).to_string()).collect::<Vec<_>>();
    let (variables, left) = to_a_step(&of(&all), &here, None);
    let mut expected = owned(&known);
    expected.sort();
    assert_eq!(names(&variables), expected);
    let mut planted = owned(&PLANTED);
    planted.sort();
    assert_eq!(left, planted);
}

#[test]
fn the_machine_names_more_for_its_steps_and_no_secret() {
    let all = [("AZCI_STEP_KEEP", "CARGO_BUILD_JOBS, GITHUB_MINE,,GITHUB_PAT,MY_TOKEN, NOT_SET"), ("CARGO_BUILD_JOBS", "4"), ("GITHUB_MINE", "x"), ("GITHUB_PAT", "x"), ("MY_TOKEN", "x")];
    let (variables, left) = to_a_step(&of(&all), &owned(&["CARGO_BUILD_JOBS", "GITHUB_MINE", "GITHUB_PAT", "MY_TOKEN"]), None);
    assert_eq!(names(&variables), ["CARGO_BUILD_JOBS", "GITHUB_MINE"]);
    assert_eq!(left, ["GITHUB_PAT", "MY_TOKEN"]);
    let text = left_out_text(&left, all[0].1);
    assert!(text.contains("left out: GITHUB_PAT, MY_TOKEN.") && text.contains("names GITHUB_PAT, MY_TOKEN, which looks like a secret"), "{text}");
    assert!(!left_out_text(&left, "CARGO_BUILD_JOBS").contains("secret"));
    assert!(left_out_text(&vec!["B".to_string(); 10], "").contains("left out: B, B, B, B, B, B, B, B and 2 more."));
}

#[test]
fn an_address_with_a_login_reaches_no_step_unless_the_machine_names_its_variable() {
    let login = "https://me:word@cache.example/a";
    let all = [("AZCI_CACHE_REMOTE", login), ("GITHUB_SERVER_URL", "https://github.com")];
    let (variables, left) = to_a_step(&of(&all), &owned(&["AZCI_CACHE_REMOTE", "GITHUB_SERVER_URL"]), None);
    assert_eq!((names(&variables), left), (owned(&["GITHUB_SERVER_URL"]), owned(&["AZCI_CACHE_REMOTE"])));
    let named = [all[0], ("AZCI_STEP_KEEP", "AZCI_CACHE_REMOTE")];
    assert_eq!(to_a_step(&of(&named), &[], None).0.get("AZCI_CACHE_REMOTE").unwrap(), login);
}

#[test]
fn a_step_gets_the_wrapper_of_rustc_only_when_it_is_this_program() {
    let own = std::env::current_exe().unwrap();
    let gets = |value: &str, own: Option<&Path>| to_a_step(&of(&[("RUSTC_WRAPPER", value)]), &[], own).0.get("RUSTC_WRAPPER").is_some();
    assert!(gets(own.to_str().unwrap(), Some(&own)));
    assert!(!gets(own.to_str().unwrap(), None), "nobody knows the program that runs");
    for value in ["/usr/bin/sccache", "azci-missing-wrapper", ""] {
        assert!(!gets(value, Some(&own)), "{value}");
    }
    #[cfg(unix)]
    {
        let link = std::env::temp_dir().join(format!("azci-given-wrapper-{}", std::process::id()));
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(&own, &link).unwrap();
        assert!(gets(link.to_str().unwrap(), Some(&own)));
        fs::remove_file(link).unwrap();
    }
}

#[test]
fn azci_gets_its_settings_and_no_token_of_the_person() {
    let all: Vec<(&str, &str)> = PLANTED.iter().map(|name| (*name, "x")).chain([("PATH", "/bin"), ("AZCI_NATIVE_NICE", "5"), ("AZCI_STEP_KEEP", "CARGO_BUILD_JOBS,MY_TOKEN"), ("CARGO_BUILD_JOBS", "4"), ("MY_TOKEN", "x")]).collect();
    let variables = to_azci(&of(&all));
    for name in ["PATH", "AZCI_NATIVE_NICE", "AZCI_STEP_KEEP", "CARGO_BUILD_JOBS", "AZCI_TURSO_TOKEN", "AZCI_CACHE_SIGN_KEY", "SSH_AUTH_SOCK", "HTTPS_PROXY", HELPER] {
        assert!(variables.get(name).is_some(), "{name}");
    }
    for name in ["GITHUB_PAT", "GITHUB_TOKEN", "GITHUB_MINE", "RUNNER_X_KEY", "AZCI_MINE", "AZCI_HOOK_SECRET", "ACTIONS_RUNTIME_TOKEN", "ANTHROPIC_API_KEY", "DATABASE_URL", "MY_TOKEN"] {
        assert_eq!(variables.get(name), None, "{name}");
    }
}

#[test]
fn another_program_gets_nothing_of_azci_and_nothing_of_the_job() {
    let all: Vec<(&str, &str)> = PLANTED.iter().chain(&["PATH", "AZCI_HOME", "GITHUB_REPOSITORY"]).map(|name| (*name, "x")).collect();
    assert_eq!(names(&to_a_program(&of(&all))), ["HTTPS_PROXY", "PATH", "SSH_AUTH_SOCK"]);
}

/// Names that azci reads or sets and that no list has, each with its reason.
static ELSEWHERE: &[(&str, &[&str])] = &[
    ("set for one program that is started, by the place that starts it", &[
        "AZCI_BIN", "AZCI_CASE", "AZCI_DIGEST", "AZCI_EVENT", "AZCI_HELPER", "AZCI_JOB", "AZCI_LOG_COMMAND", "AZCI_ROLE", "AZCI_SCRIPT", "AZCI_TAIL", "AZCI_WATCH_EVENT", "AZCI_WATCH_JOB", "AZCI_WORK",
    ]),
    ("read when azci is built", &["AZCI_COMMIT", "AZCI_POOL_LEAST_SERIAL", "AZCI_RELEASE_PUBLIC_KEY"]),
    ("read by a command that a person types, which starts no azci that needs it", &[
        "AZCI_CREDITS_URL", "AZCI_ENGINE_CANDIDATE", "AZCI_ENGINE_PATCHED", "AZCI_ENGINE_STOCK", "AZCI_FROM_TOKEN", "AZCI_MASTER_TOKEN", "AZCI_MASTER_URL", "AZCI_MEMORY", "AZCI_NO_NETWORK",
        "AZCI_REGRESS_DIR", "AZCI_RESUME_RUN", "AZCI_TEST_PERSON", "AZCI_TOOLS_TOKEN", "AZCI_TO_TOKEN",
    ]),
    ("a secret of the watcher, which it keeps", &["AZCI_HOOK_SECRET", "AZCI_STATUS_TOKEN"]),
    ("a word in the text of a job", &["AZCI_CI_ACTION"]),
];

/// The lists do not fall behind the code: a new name of azci has to be put into one of them, or here with a reason.
#[test]
fn every_variable_of_azci_in_the_code_stands_in_a_list() {
    let listed: Vec<&str> = OF_AZCI_IN_A_STEP.iter().chain(OF_AZCI).copied().chain(ELSEWHERE.iter().flat_map(|(_, names)| names.iter().copied())).collect();
    let mut folders = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
    let (mut missing, mut seen) = (Vec::new(), 0);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                folders.push(path);
            } else if name.ends_with(".rs") && !name.ends_with("_test.rs") {
                for word in fs::read_to_string(&path).unwrap().split('"') {
                    let is_name = word.strip_prefix("AZCI_").is_some_and(|rest| !rest.is_empty() && !rest.ends_with('_') && rest.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'));
                    if is_name {
                        seen += 1;
                        if !listed.contains(&word) {
                            missing.push(format!("{word} in {name}"));
                        }
                    }
                }
            }
        }
    }
    assert!(seen > 100, "{seen}");
    missing.sort();
    missing.dedup();
    assert_eq!(missing, Vec::<String>::new());
}
