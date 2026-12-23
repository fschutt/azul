use azul_storage::testing::TempDir;

use super::*;

#[test]
fn every_setting_survives_the_file_at_both_ends_of_its_range() {
    for setting in &SETTINGS {
        for value in [setting.least, setting.most] {
            let mut config = RelayConfig::default();
            change(&mut config, &format!("{}={value}", setting.name)).unwrap();
            let read = RelayConfig::from_toml(&config.to_toml()).unwrap();
            assert_eq!((setting.get)(&read), value, "{}", setting.name);
        }
        let over = change(&mut RelayConfig::default(), &format!("{}={}", setting.name, setting.most + 1)).unwrap_err();
        assert!(over.contains(&setting.most.to_string()), "{over}");
    }
}

/// A better value of a new version has to reach every site whose owner said nothing.
#[test]
fn the_file_has_only_what_the_owner_has_set() {
    let names = |config: &RelayConfig| config.to_toml().lines().map(|line| line.split(" = ").next().unwrap().to_string()).collect::<Vec<_>>();
    let mut config = RelayConfig { address: Some("mysql://u@db.example.org:3306/blog".to_string()), engine: super::super::backend::BackendKind::MySql, ..RelayConfig::default() };
    assert_eq!(names(&config), ["site", "alias", "engine", "mode", "secret_name", "address", "who_may_write"]);
    // The same number as the one of the program today is his word all the same, and it stays through the file.
    let usual = config.pool_max;
    change(&mut config, &format!("pool_max={usual}")).unwrap();
    let config = RelayConfig::from_toml(&config.to_toml()).unwrap();
    assert_eq!((names(&config).split_off(6), config.pool_max), (vec!["pool_max".to_string(), "who_may_write".to_string()], usual));
    let whole = config.to_toml();
    assert!(whole.lines().enumerate().all(|(cut, _)| RelayConfig::from_toml(&whole.lines().take(cut).map(|line| format!("{line}\n")).collect::<String>()).is_err()), "a file that was cut is no other word of the owner");
}

#[test]
fn one_wrong_value_changes_nothing() {
    let dir = TempDir::new("relay-settings");
    let relay = dir.path().join("relay");
    assert!(run(&[], &relay, false).unwrap_err().message.contains("bind"));
    store::save_config(&relay, &RelayConfig::default()).unwrap();
    let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
    for wrong in ["max_running=4 max_running=0", "max_running=4 nothing=1", "max_running=4 row_cap", "max_running=4 secret_columns=a;b", "max_running=4 only_our_writes=1"] {
        assert!(run(&words(wrong), &relay, false).is_err(), "{wrong}");
    }
    assert_eq!(store::load_config(&relay).unwrap().max_running, 8);
    let shown: Json = serde_json::from_str(&run(&words("max_running=4 secret_columns=hash,pin"), &relay, true).unwrap()).unwrap();
    assert_eq!((shown["settings"][0]["value"].as_u64(), shown["settings"][0]["usual"].as_u64(), shown["secret_columns"][1].as_str()), (Some(4), Some(8), Some("pin")));
    assert_eq!(shown["only_our_writes"], false);
    assert!(run(&words("only_our_writes=on"), &relay, false).unwrap().contains("only_our_writes=on"));
    assert!(store::load_config(&relay).unwrap().only_our_writes);
}
