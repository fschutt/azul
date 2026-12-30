use super::*;

#[test]
fn a_step_gets_the_paths_of_its_box_and_no_folder_of_the_person() {
    let pair = |name: &str, value: &str| (name.to_string(), value.to_string());
    let names = [pair("/Users/me/.azci/places/a--b/main", "/b/job-1/files"), pair("/Users/me/.azci/jobs/x/tmp", "/b/job-1/home/temp")];
    let given = [
        pair("PATH", "/opt/homebrew/bin"),
        pair("HOME", "/Users/me"),
        pair("CARGO_MAKEFLAGS", "--jobserver-auth=fifo:/Users/me/pool"),
        pair("SSL_CERT_FILE", "/Users/me/roots.pem"),
        pair("CURL_CA_BUNDLE", "/b/job-1/seen/trusted.pem"),
        pair("GIT_CONFIG_GLOBAL", "/b/job-1/seen/gitconfig"),
        pair("GH_CONFIG_DIR", "/b/job-1/seen/gh"),
        pair("GITHUB_WORKSPACE", "/Users/me/.azci/places/a--b/main"),
        pair("RUNNER_TEMP", "/Users/me/.azci/jobs/x/tmp"),
    ];
    let all = in_the_box(&given, &names, Path::new("/b/job-1/seen"), Path::new("/b/job-1/home")).unwrap();
    let value = |name: &str| all.get(name).and_then(|value| value.to_str());
    assert!(all.iter().all(|(_, value)| value.to_str().is_some_and(|value| !value.contains("/Users/me") && !value.contains("homebrew"))), "{all:?}");
    for (name, expected) in [("CURL_CA_BUNDLE", "/b/job-1/seen/trusted.pem"), ("GIT_CONFIG_SYSTEM", "/b/job-1/seen/gitconfig"), ("GIT_CONFIG_NOSYSTEM", "0"), ("GH_CONFIG_DIR", "/b/job-1/home/gh"), ("GITHUB_WORKSPACE", "/b/job-1/files"), ("RUNNER_TEMP", "/b/job-1/home/temp")] {
        assert_eq!(value(name), Some(expected), "{name}");
    }
    assert_eq!(all.iter().count(), 6);
}

#[test]
fn the_door_is_one_port_of_this_machine() {
    assert_eq!(port_of("127.0.0.1:8123").ok(), Some(8123));
    assert!(port_of("somewhere").is_err() && port_of("127.0.0.1:99999").is_err());
}
