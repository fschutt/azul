use azcloud_kit::{
    devices::StorageAddress,
    settings::{Flags, OsDirs},
};
use azlin_client::first::{AccountAddress, AccountNumber};
use azul_appkit_config::azlin_config::AzlinConfig;

use super::*;

/// The line of a storage as an operator gives it: a server, the name of its key and that of the root key.
fn storage_line() -> String {
    format!("azlin://203.0.113.7:12611/{}?map={}", "01".repeat(48), "02".repeat(48))
}

fn args(line: &str) -> Args {
    let words: Vec<String> = line.split_whitespace().map(String::from).collect();
    Args::parse(&words).unwrap()
}

/// The settings of a run with this state folder, and nothing from the environment of the test.
fn with_state(folder: &Path) -> Settings {
    let flags = Flags { state_dir: Some(folder.to_path_buf()), ..Flags::default() };
    Settings::resolve_with(false, &flags, &|_| None, &OsDirs::default(), &|_| (AzlinConfig::default(), None))
}

/// `azdrive cloud join CODE` has to be refused, because `ps` shows it. That refusal stands in the way for the older drives.
#[test]
fn a_join_with_a_code_goes_the_older_way_and_one_without_shows_a_code() {
    let settings = with_state(Path::new("/nonexistent/azdrive-state"));
    for line in ["join dt_f.0.the-secret", "join -", "join --code-file ./code.txt"] {
        assert!(!takes("join", &settings, &args(line)).unwrap(), "{line}");
    }
    assert!(takes("join", &settings, &args("join --out ./shown.json")).unwrap());
}

#[test]
fn without_an_account_on_servers_only_the_line_of_a_storage_begins_one() {
    let settings = with_state(Path::new("/nonexistent/azdrive-state"));
    for line in ["signup --name Photos", "up ./a.txt", "ls", "lockdown --yes"] {
        let command = line.split(' ').next().unwrap();
        assert!(!takes(command, &settings, &args(line)).unwrap(), "{line}");
    }
    assert!(takes("signup", &settings, &args(&format!("signup --storage {}", storage_line()))).unwrap());
}

/// Whoever puts the line of `azdrive cloud invite` behind `--storage` would open a second account instead of joining the first.
#[test]
fn the_line_for_a_computer_that_joins_opens_no_new_account() {
    let storage: StorageAddress = storage_of(&storage_line()).unwrap();
    let joins = AccountAddress { storage, account: AccountNumber::from_bytes([7; 16]) };
    let refused = storage_of(&joins.to_string()).unwrap_err().to_string();
    assert!(refused.contains("azdrive cloud join"), "{refused}");
    assert!(storage_of("azlin://meet/abc").is_err());
    assert!(storage_of("https://example.org").is_err());
}

/// The plan of the older drives does not exist on these servers. A flag that does nothing would look as if the drive had that size.
#[test]
fn a_signup_on_servers_refuses_the_flags_that_it_does_not_have() {
    let settings = with_state(Path::new("/nonexistent/azdrive-state"));
    for more in ["--name Anna", "--tier 100", "--operator example"] {
        let refused = signup(&settings, &args(&format!("signup --storage {} --recovery-out ./paper.txt {more}", storage_line())));
        assert!(refused.unwrap_err().to_string().contains("Nothing was done"), "{more}");
    }
    let without_paper = signup(&settings, &args(&format!("signup --storage {}", storage_line())));
    assert!(without_paper.unwrap_err().to_string().contains("--recovery-out"));
}

#[test]
fn the_words_count_however_they_are_typed_and_another_word_does_not() {
    let shown = "tamo rida pelo nuka sibo vera";
    assert!(same_words("  Tamo RIDA pelo  nuka sibo vera ", shown));
    assert!(!same_words("tamo rida pelo nuka sibo", shown));
    assert!(!same_words("tamo rida pelo nuka sibo veru", shown));
}
