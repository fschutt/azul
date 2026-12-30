use super::*;

fn with(pairs: &[(&str, &str)]) -> Vec<String> {
    lines(&|name| pairs.iter().find(|(one, _)| *one == name).map(|(_, value)| value.to_string()), &Settings::default())
}

#[test]
fn a_setting_that_takes_a_lock_or_a_check_away_has_a_line_and_no_other_has() {
    assert_eq!(with(&[("PATH", "/bin"), ("AZCI_HOME", "/srv"), ("AZCI_WASMER", " "), ("AZCI_JOB_MEMORY", "8G"), ("AZCI_CACHE_HELPER_SOCKET", "unix")]), Vec::<String>::new());
    let said = with(&[("AZCI_JOB_MEMORY", "0G"), ("AZCI_POOL_QUORUM", "1"), ("AZCI_WASMER", "/opt/\u{1b}[2Awasmer\nx")]);
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said[0].starts_with("AZCI_JOB_MEMORY=0G: the jobs of this machine have no limit"), "{said:?}");
    assert!(said.iter().all(|line| !line.contains(['\n', '\u{1b}'])), "{said:?}");
}

#[test]
fn the_address_of_a_store_is_not_shown() {
    let said = with(&[("AZCI_TOOLS", "libsql://a.example?authToken=geheim")]);
    assert!(matches!(said.as_slice(), [line] if line.starts_with("AZCI_TOOLS=...") && !line.contains("geheim")), "{said:?}");
}

#[test]
fn the_settings_of_the_file_count_too() {
    let settings = Settings { jobs_engine_lock: Some(engine_lock::Setting::Off), cache_peer_trust: Some("owner".to_string()), ..Settings::default() };
    let said = lines(&|_| None, &settings);
    assert!(said.len() == 2 && said[0].contains("engine_lock") && said[0].contains("the engine") && said[0].contains("copying of their files") && said[1].contains("peer_trust"), "{said:?}");
}

/// Not a name that azci does not read any more.
#[test]
fn every_setting_of_the_list_is_one_of_azci() {
    for (name, _, _) in SETTINGS {
        assert!(crate::step_names::has(name), "{name}");
    }
}
