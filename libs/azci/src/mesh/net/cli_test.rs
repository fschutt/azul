use super::*;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

#[test]
fn values_and_flags_come_out_of_the_arguments() {
    let mut args = words("--name mac --json extra");
    assert_eq!(take_value(&mut args, "--name").unwrap().as_deref(), Some("mac"));
    assert!(take_flag(&mut args, "--json"));
    assert!(!take_flag(&mut args, "--json"));
    assert_eq!(args, words("extra"));
    assert!(take_value(&mut words("--name"), "--name").is_err());
    assert_eq!(take_value(&mut words("x"), "--name").unwrap(), None);
}

fn store(name: &str) -> Store {
    Store { root: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-cli-test-{name}-{}", std::process::id())) }
}

#[test]
fn a_port_is_a_whole_number_from_1024_to_65535() {
    assert_eq!(port_in_range("7477"), Ok(7477));
    assert_eq!(port_in_range("1024"), Ok(1024));
    assert_eq!(port_in_range("65535"), Ok(65535));
    for bad in ["", "80", "1023", "65536", "x", "-1", "7477 ", "0x1d35"] {
        assert!(port_in_range(bad).is_err(), "{bad:?}");
    }
    assert!(port_in_range("80").unwrap_err().contains("from 1024 to 65535"));
    let mut args = words("--port 4000 rest");
    assert_eq!(take_port(&mut args).unwrap(), Some(4000));
    assert_eq!(args, words("rest"));
    assert!(take_port(&mut words("--port 80")).is_err());
    assert_eq!(take_port(&mut words("rest")).unwrap(), None);
}

#[test]
fn the_hidden_word_takes_a_port_only_and_a_network_has_one_verb() {
    let store = store("words");
    let why = command(&store, "__serve", &words("--wat")).unwrap_err();
    assert!(why.contains("takes --port N only"), "{why}");
    let why = command(&store, "network", &words("remove")).unwrap_err();
    assert!(why.contains("usage: azci network remove MACHINE"), "{why}");
    let why = command(&store, "network", &words("wat")).unwrap_err();
    assert!(why.contains("azci network create NAME") && why.contains("not `network wat`"), "{why}");
    let why = command(&store, "network", &words("create a b")).unwrap_err();
    assert!(why.contains("usage: azci network create"), "{why}");
    // asked for JSON, a refusal is JSON too, with exit code 1
    assert_eq!(command(&store, "network", &words("create a b --json")), Ok(1));
}

#[test]
fn set_port_refuses_a_port_of_the_system_and_says_the_usage_for_an_unknown_key() {
    let store = store("set");
    let why = command(&store, "set", &words("port 80")).unwrap_err();
    assert!(why.contains("not a port"), "{why}");
    let why = command(&store, "set", &words("colour red")).unwrap_err();
    assert!(why.contains("usage: azci set KEY VALUE") && why.contains("`azci set --help`"), "{why}");
    let help = crate::help::text_of("set");
    assert!(help.contains("azci set port") && help.contains("azci set disk-max"), "{help}");
}

#[test]
fn a_machine_of_a_view_shows_what_it_answered_about_the_device() {
    let yes = json!({"kvm": true, "kvm_why": "/dev/kvm opens"});
    let vps = json!({"kvm": false, "kvm_why": "there is no /dev/kvm on this machine"});
    let older = json!({"name": "old"});
    assert_eq!(kvm_word(&yes), "kvm yes");
    assert_eq!(kvm_word(&vps), "kvm no (there is no /dev/kvm on this machine)");
    assert!(kvm_word(&older).starts_with("kvm unknown"), "{}", kvm_word(&older));
    assert!(kvm_word(&json!({"kvm": false})).contains("it gave no reason"));
}

#[test]
fn set_writes_the_keys_of_the_storage_and_of_the_logs_and_refuses_a_value_out_of_range() {
    let store = store("set-logs");
    for line in [
        "storage-location drive:ci-logs",
        "storage-when-full fail",
        "logs-passed-minutes 30",
        "logs-failed-days 14",
        "logs-stream failed",
        "logs-stream-kinds builder,runner",
        "logs-important warning,deprecated",
        "logs-shorten 500",
    ] {
        assert_eq!(command(&store, "set", &words(line)), Ok(0), "{line}");
    }
    let read = settings::load(&store);
    assert_eq!(read.storage_location.as_deref(), Some("drive:ci-logs"));
    assert_eq!(read.storage_when_full, Some(settings::WhenFull::Fail));
    assert_eq!((read.logs_passed_minutes, read.logs_failed_days, read.logs_shorten), (Some(30), Some(14), Some(500)));
    assert_eq!(read.logs_stream, Some(settings::Stream::Failed));
    assert_eq!(read.logs_stream_kinds, Some(vec!["builder".to_string(), "runner".to_string()]));
    assert_eq!(read.logs_important, vec!["warning", "deprecated"]);
    // what status shows in JSON is what is in use
    let kept = storage_json(&store);
    assert_eq!(kept["storage"], json!({"location": "drive:ci-logs", "when_full": "fail"}));
    assert_eq!(kept["logs"], json!({"passed_minutes": 30, "failed_days": 14, "stream": "failed", "stream_kinds": ["builder", "runner"], "important": ["error", "FAILED", "panicked", "warning", "deprecated"], "shorten": 500}));
    // off takes the location and the added words away
    assert_eq!(command(&store, "set", &words("storage-location off")), Ok(0));
    assert_eq!(command(&store, "set", &words("logs-important off")), Ok(0));
    assert_eq!(command(&store, "set", &words("logs-stream none --json")), Ok(0));
    let read = settings::load(&store);
    assert_eq!((read.storage_location, read.logs_stream), (None, Some(settings::Stream::None)));
    assert!(read.logs_important.is_empty());
    assert_eq!(storage_json(&store)["logs"]["important"], json!(["error", "FAILED", "panicked"]), "the three built-in words stay");
    for (line, said) in [
        ("storage-location ci-logs", "a storage location is drive:FOLDER, the whole path of a folder, or `off`"),
        ("storage-when-full drop", "storage-when-full is evict or fail"),
        ("logs-passed-minutes 0", "logs-passed-minutes is a whole number from 1 to 5256000"),
        ("logs-failed-days 3651", "logs-failed-days is a whole number from 1 to 3650"),
        ("logs-failed-days soon", "logs-failed-days is a whole number from 1 to 3650"),
        ("logs-stream some", "logs-stream is all, failed or none"),
        ("logs-stream-kinds runner,tester", "logs-stream-kinds is a list of generator, builder, runner and publisher"),
        ("logs-important a\\b", "logs-important is a list of at most 32 words"),
        ("logs-shorten 1000001", "logs-shorten is a whole number from 0 to 1000000"),
    ] {
        let why = command(&store, "set", &words(line)).unwrap_err();
        assert!(why.contains(said), "{line}: {why}");
    }
    assert_eq!(settings::load(&store).logs_failed_days, Some(14), "a refused value leaves the file as it was");
    let help = crate::help::text_of("set");
    assert!(help.contains("azci set storage-location LOCATION") && help.contains("azci set logs-shorten N"), "{help}");
}

/// `azci mesh serve` on a machine that lost the name of its network: the owner key that is here is the one of the list, and none is made.
#[test]
fn no_network_is_founded_beside_the_files_of_one_that_lost_its_name() {
    let keep = crate::mesh::net::scratch("cli-found-beside");
    let home = Home::at(keep.to_path_buf());
    let identity = keys::load_or_create(&home).unwrap();
    let _ = found_here(&home, &identity, "pc").unwrap();
    std::fs::remove_file(home.network_file()).unwrap();
    for with_key in [true, false] {
        if !with_key {
            std::fs::remove_file(home.owner_key_file()).unwrap();
        }
        let why = found_here(&home, &identity, "pc").map(|_| ()).unwrap_err();
        assert!(why.contains("azci join") && !why.contains("move the file away"), "{why}");
        assert_eq!(home.owner_key_file().exists(), with_key);
    }
}

/// The window drew one request with its code. Before the person pressed the button another machine asked under the same name.
#[test]
fn a_button_decides_about_the_request_whose_code_stands_beside_it() {
    let keep = crate::mesh::net::scratch("cli-exchanged");
    let home = Home::at(keep.to_path_buf());
    std::fs::create_dir_all(home.requests_dir()).unwrap();
    let ask_as_laptop = |code: &str| {
        let request = json!({"v": 1, "handle": "laptop", "name": "laptop", "code": code, "expires": now_s() + 600});
        std::fs::write(home.requests_dir().join("laptop.json"), serde_json::to_vec(&request).unwrap()).unwrap();
    };
    let decision = || azlin_mesh_requests::Requests::of_mesh(&home.dir).take_decision("laptop");
    ask_as_laptop("123 456");
    assert_eq!(open_requests(&home).len(), 1);
    let drawn = "123 456";

    // act
    ask_as_laptop("654 321");
    let why = decide_in(&home, "laptop", "accept", drawn).unwrap_err();
    assert!(why.contains("another code"), "{why}");
    assert!(decision().is_none(), "no decision is written about the second machine");

    decide_in(&home, "laptop", "accept", "654 321").unwrap();
    let (verb, _, code) = decision().unwrap();
    assert_eq!((verb, code.as_str()), ("accept", "654321"));
}
