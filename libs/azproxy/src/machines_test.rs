use azlin_sdt::network::Network;
use azul_storage::testing::TempDir;

use super::*;

fn record(name: &str, login: &str, instance: Option<&str>) -> ProxyRecord {
    ProxyRecord {
        name: name.to_string(),
        login: login.to_string(),
        ssh_port: 22,
        key: "/k".into(),
        bind: "127.0.0.1".to_string(),
        port: if instance.is_some() { 8081 } else { 8080 },
        bridge_public: vec![4; 32], link: crate::fixtures::link(4),
        version: "azproxy_0.1.0".to_string(),
        object: None,
        drive: None,
        publisher: None,
        instance: instance.map(str::to_string),
        peer_port: None, mode: crate::unit::Mode::System,
    }
}

fn home_with(names: &[(&str, &str)]) -> (TempDir, Home) {
    let dir = TempDir::new("azproxy-machines");
    let home = Home::new(dir.path().join("home"));
    for (name, login) in names {
        home.save_record(&record(name, login, None)).unwrap();
    }
    (dir, home)
}

#[test]
fn the_list_has_one_row_for_each_record_with_its_networks_and_a_row_for_a_record_that_is_damaged() {
    let (_dir, home) = home_with(&[("one", "u@one.example.org"), ("two", "u@two.example.org")]);
    assert_eq!(list_text(&list(&home)), "one              u@one.example.org:22  http://one.example.org:8080/  not connected\ntwo              u@two.example.org:22  http://two.example.org:8080/  not connected\nNext: azproxy status\n");
    let mut network = Network::new("main").unwrap();
    network.add("two").unwrap();
    home.save_network(&network).unwrap();
    let machines = list(&home);
    assert_eq!((machines[0].networks.clone(), machines[1].networks.clone()), (Vec::<String>::new(), vec!["main".to_string()]));
    assert!(list_text(&machines).ends_with("not connected  in main\nNext: azproxy status\n"), "{}", list_text(&machines));
    assert_eq!(machines[1].version, "azproxy 0.1.0");
    std::fs::write(home.proxies_dir().join("broken"), "not a record").unwrap();
    let with_broken = list(&home);
    assert_eq!(with_broken.len(), 3);
    assert!(with_broken[0].problem.is_some() && with_broken[0].name == "broken", "{with_broken:?}");
    assert!(list_text(&with_broken).starts_with("broken           unreadable: "), "{}", list_text(&with_broken));
}

#[test]
fn an_empty_list_says_how_to_make_the_first_one_and_the_json_has_the_same_rows() {
    let (_dir, home) = home_with(&[]);
    assert_eq!(list_text(&list(&home)), "no proxies yet\nNext: azproxy install USER@HOST --name web1\n");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&list_json(&[])).unwrap(), serde_json::json!({ "machines": [] }));
    let (_dir, home) = home_with(&[("one", "u@one.example.org")]);
    let json: serde_json::Value = serde_json::from_str(&list_json(&list(&home))).unwrap();
    let row = &json["machines"][0];
    assert_eq!((row["name"].as_str(), row["login"].as_str(), row["ssh_port"].as_u64(), row["address"].as_str()), (Some("one"), Some("u@one.example.org"), Some(22), Some("one.example.org:8080")));
    assert!(row["follows"].is_null() && row["problem"].is_null() && row["networks"].as_array().is_some_and(Vec::is_empty), "{row}");
}

/// `two` is in `shop`, and the file of `shop` is torn. No command that decides by the networks takes `two` for a server that is in none.
#[test]
fn a_network_that_cannot_be_read_is_not_taken_for_one_without_the_server() {
    let (_dir, home) = home_with(&[("one", "u@one.example.org"), ("two", "u@two.example.org")]);
    for name in ["main", "shop"] {
        let mut network = Network::new(name).unwrap();
        network.add("one").unwrap();
        network.add("two").unwrap();
        home.save_network(&network).unwrap();
    }
    assert_eq!(networks_of(&home, "two").unwrap(), ["main", "shop"]);
    let file = home.networks_dir().join("shop");
    std::fs::write(&file, "azproxy-network 1\nepoch 0\nmember one\nmem").unwrap();
    let failure = networks_of(&home, "two").unwrap_err();
    assert_eq!(failure.exit, 78);
    assert!(failure.message.contains(&file.display().to_string()) && failure.message.ends_with("and two may be in it"), "{}", failure.message);
    assert_eq!(networks_shown(&home, "two"), ["main"], "the list of the machines still shows what can be read");
    #[cfg(feature = "install")]
    assert_eq!((check_not_in_network(&home, "two").unwrap_err().exit, leave_own_networks(&home, "two").unwrap_err().exit), (78, 78));
    let words: Vec<String> = ["set", "--site", "a.test", "--proxy", "two"].iter().map(|word| (*word).to_string()).collect();
    let parsed = crate::args::parse(crate::help::find("access").unwrap(), &words).unwrap();
    assert_eq!(crate::visitor::command::site_servers("access", "the same settings", &parsed, &home).unwrap_err().exit, 78, "one server of a network does not get other settings than the rest");
}
