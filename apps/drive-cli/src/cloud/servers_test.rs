use azcloud_kit::settings::{Flags, OsDirs};
use azlin_client::first::{AccountAddress, AccountNumber, InvitationSecret, InvitedAddress};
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

/// What `--storage LINE` opens with this text on standard input.
fn opens(said: &str, input: &str) -> Result<Opens, String> {
    storage_of(said, input.as_bytes()).map_err(|why| why.to_string())
}

/// Whoever puts the line of `azdrive cloud invite` behind `--storage` would open a second account instead of joining the first.
#[test]
fn the_line_for_a_computer_that_joins_opens_no_new_account() {
    let Opens { storage, kind, voucher } = opens(&storage_line(), "").unwrap();
    assert_eq!((kind, voucher), (AccountKind::Personal, None));
    let joins = AccountAddress { storage, account: AccountNumber::from_bytes([7; 16]) };
    let refused = opens(&joins.to_string(), "").err().unwrap();
    assert!(refused.contains("azdrive cloud join"), "{refused}");
    assert!(opens("azlin://meet/abc", "").is_err());
    assert!(opens("https://example.org", "").is_err());
}

/// `ps` shows the arguments of every program to everybody on the computer. RED when the secret of an invitation is taken from there, and when somebody who
/// was invited for a company opens a private account.
#[test]
fn an_invitation_opens_an_account_from_standard_input_and_never_from_an_argument() {
    let Opens { storage, .. } = opens(&storage_line(), "").unwrap();
    let line = InvitedAddress { storage, secret: InvitationSecret::from_bytes([0x5e; 32]), kind: AccountKind::Business }.to_string();
    let refused = opens(&line, "").err().unwrap();
    assert!(refused.contains("--storage -"), "{refused}");
    assert!(!refused.contains("5e5e"), "the refusal shows the secret: {refused}");
    let taken = opens("-", &format!("{line}\n")).unwrap();
    assert_eq!((taken.kind, taken.voucher), (AccountKind::Business, Some(Voucher::from_bytes([0x5e; 32]))));
    assert!(opens("-", "").is_err(), "no line came");
}

/// The plan of the older drives does not exist on these servers. A flag that does nothing would look as if the drive had that size.
#[test]
fn a_signup_on_servers_refuses_the_flags_that_it_does_not_have() {
    let settings = with_state(Path::new("/nonexistent/azdrive-state"));
    for more in ["--name Anna --tier 100", "--name Anna --operator example"] {
        let refused = signup(&settings, &args(&format!("signup --storage {} --recovery-out ./paper.txt {more}", storage_line())));
        assert!(refused.unwrap_err().to_string().contains("Nothing was done"), "{more}");
    }
    let without_paper = signup(&settings, &args(&format!("signup --storage {} --name Anna", storage_line())));
    assert!(without_paper.unwrap_err().to_string().contains("--recovery-out"));
}

/// Everybody whom Anna lets in would read an empty line in his list, and it cannot be changed later. A name with hidden characters could look like that of
/// somebody else.
#[test]
fn a_signup_needs_the_name_of_the_person_and_guesses_none() {
    let settings = with_state(Path::new("/nonexistent/azdrive-state"));
    let signs_up = |more: &[&str]| {
        let line = storage_line();
        let mut words = vec!["signup", "--storage", &line, "--recovery-out", "./paper.txt"];
        words.extend_from_slice(more);
        let words: Vec<String> = words.into_iter().map(String::from).collect();
        signup(&settings, &Args::parse(&words).unwrap()).unwrap_err().to_string()
    };
    assert!(signs_up(&[]).contains("--name NAME is missing"));
    assert!(signs_up(&["--name", "Anna\u{202e}"]).contains("--name"));
    assert!(signs_up(&["--name", "Anna", "--device-name", " "]).contains("--device-name"));
}

#[test]
fn the_words_count_however_they_are_typed_and_another_word_does_not() {
    let shown = "tamo rida pelo nuka sibo vera";
    assert!(same_words("  Tamo RIDA pelo  nuka sibo vera ", shown));
    assert!(!same_words("tamo rida pelo nuka sibo", shown));
    assert!(!same_words("tamo rida pelo nuka sibo veru", shown));
}

/// Somebody tries the paper only to see whether it works, and all his devices would be out. Whoever writes the new paper over the old one has none that
/// counts when the storage does not answer.
#[test]
fn coming_back_asks_before_it_throws_anybody_out_and_keeps_the_old_paper() {
    let folder = std::env::temp_dir().join(format!("azcloud-paper-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let settings = with_state(&folder.join("state"));
    let old = folder.join("paper.txt");
    std::fs::write(&old, "azlin-paper:1\n").unwrap();
    let old = old.display();
    for flag in ["--paper", "--contacts"] {
        assert!(takes("recover", &settings, &args(&format!("recover {flag} {old}"))).unwrap());
    }

    let says = |line: &str| recover(&settings, &args(line)).err().unwrap().to_string();
    assert!(says("recover").contains("--paper FILE"));
    assert!(says(&format!("recover --paper {old} --contacts {old}")).contains("Nothing was done"));
    assert!(says(&format!("recover --paper {old}")).contains("with --yes it is"));
    // With the yes the text is read, and this one is no whole paper.
    assert!(says(&format!("recover --paper {old} --yes")).contains("paper.txt"));
    let onto_itself = says(&format!("recover --paper {old} --recovery-out {}/./paper.txt", folder.display()));
    assert!(onto_itself.contains("give another file"), "{onto_itself}");
    assert_eq!(std::fs::read(folder.join("paper.txt")).unwrap(), b"azlin-paper:1\n");
    std::fs::remove_dir_all(&folder).unwrap();
}
