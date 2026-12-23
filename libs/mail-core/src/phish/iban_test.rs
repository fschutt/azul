use super::*;

const KEY: Key = [7; 32];
/// The examples of the register and of Wikipedia: accounts of nobody.
const DE: &str = "DE89370400440532013000";
const GB: &str = "GB82WEST12345698765432";
const AT: &str = "AT611904300234573201";

fn list(numbers: &[&str]) -> Vec<String> {
    numbers.iter().map(|n| (*n).to_string()).collect()
}

#[test]
fn only_right_numbers_are_found_however_they_are_written() {
    assert_eq!(find("IBAN: DE89 3704 0044 0532 0130 00, BIC"), [DE]);
    assert_eq!(find("de89370400440532013000"), [DE]);
    assert_eq!(
        find("DE89-3704-0044-0532-0130-00 or GB82 WEST 1234 5698 7654 32."),
        [DE, GB]
    );
    assert_eq!(
        find("DE89\u{a0}3704\u{a0}0044 0532 0130 00 and again DE89370400440532013000"),
        [DE]
    );
    for wrong in [
        "",
        "DE88 3704 0044 0532 0130 00",
        "DE89 3704 0044 0532 0130",
        "XDE89370400440532013000",
        "ZZ89370400440532013000",
        "DE",
        "ÄÖ89",
        "Ihr Zeichen DE89",
    ] {
        assert_eq!(find(wrong), Vec::<String>::new(), "{wrong}");
    }
    let start = std::time::Instant::now();
    let _ = find(&"DE89 ".repeat(50_000));
    assert!(start.elapsed().as_secs() < 10);
}

#[test]
fn a_new_account_is_noticed_only_when_the_sender_had_another() {
    let mut memory = Memory::default();
    assert_eq!(
        memory.look(&KEY, "a@firm.example", &list(&[DE]), false),
        Accounts::Nothing,
        "the first one"
    );
    assert!(memory.keep(&KEY, "a@firm.example", &list(&[DE])));
    assert!(
        !memory.keep(&KEY, "a@firm.example", &list(&[DE])),
        "nothing new"
    );
    assert_eq!(
        memory.look(&KEY, "A@firm.example ", &list(&[DE]), false),
        Accounts::Nothing
    );
    assert_eq!(
        memory.look(&KEY, "invoices@mail.firm.example", &list(&[GB]), false),
        Accounts::New,
        "the firm is one sender"
    );
    assert_eq!(
        memory.look(&KEY, "a@firm.example", &list(&[GB, DE]), false),
        Accounts::Nothing,
        "a second bank beside the known one"
    );
    assert_eq!(
        memory.look(&KEY, "a@firm.example", &[], false),
        Accounts::Nothing
    );
    assert_eq!(
        memory.look(&KEY, "a@other.example", &list(&[GB]), false),
        Accounts::Nothing
    );
    // at a provider of mailboxes everybody is a sender of their own
    memory.keep(&KEY, "x@gmail.com", &list(&[DE]));
    assert_eq!(
        memory.look(&KEY, "y@gmail.com", &list(&[GB]), false),
        Accounts::Nothing
    );
    assert_eq!(
        memory.look(&KEY, "x@gmail.com", &list(&[GB]), false),
        Accounts::New
    );
}

#[test]
fn a_bank_that_writes_about_many_accounts_is_left_alone() {
    let mut memory = Memory::default();
    let numbers: Vec<String> = (0..MANY).map(|i| format!("number{i}")).collect();
    memory.keep(&KEY, "a@bank.example", &numbers);
    assert_eq!(
        memory.look(&KEY, "a@bank.example", &list(&[AT]), false),
        Accounts::Nothing
    );
    let many: Vec<String> = (0..100).map(|i| format!("n{i}")).collect();
    memory.keep(&KEY, "a@bank.example", &many);
    assert_eq!(
        memory
            .senders
            .values()
            .map(|kept| kept.accounts.len())
            .max(),
        Some(MOST_PER_SENDER)
    );
}

#[test]
fn neither_the_sender_nor_the_number_stands_in_the_file() {
    let mut memory = Memory::default();
    memory.keep(&KEY, "anna@firm.example", &list(&[DE]));
    let json = memory.to_json();
    for part in ["anna", "firm", "example", "DE89", "3704", "0532"] {
        assert!(!json.contains(part), "{part} in {json}");
    }
    assert_eq!(Memory::from_json(json.as_bytes()).unwrap(), memory);
    let other = Memory::from_json(json.as_bytes()).unwrap();
    assert_eq!(
        other.look(&[8; 32], "anna@firm.example", &list(&[GB]), false),
        Accounts::Nothing,
        "another key knows nothing"
    );
    assert!(Memory::from_json(b"[]").is_err() && Memory::from_json(b"").is_err());
}

#[test]
fn a_sender_is_forgotten_with_the_contact() {
    let mut memory = Memory::default();
    memory.keep(&KEY, "anna@firm.example", &list(&[DE]));
    memory.keep(&KEY, "shop@other.example", &list(&[AT]));
    assert!(
        !memory.follow_contacts(&KEY, std::iter::empty()),
        "neither was a contact"
    );
    assert!(memory.follow_contacts(&KEY, ["anna@firm.example"].into_iter()));
    assert!(
        !memory.follow_contacts(&KEY, ["anna@firm.example"].into_iter()),
        "nothing new"
    );
    assert_eq!(
        memory.look(&KEY, "anna@firm.example", &list(&[GB]), false),
        Accounts::New
    );
    assert!(
        memory.follow_contacts(&KEY, std::iter::empty()),
        "the contact is gone"
    );
    assert_eq!(
        memory.look(&KEY, "anna@firm.example", &list(&[GB]), false),
        Accounts::Nothing
    );
    assert_eq!(
        memory.look(&KEY, "shop@other.example", &list(&[GB]), false),
        Accounts::New,
        "a shop that never was one stays"
    );
}

#[test]
fn a_key_goes_into_the_keyring_as_text_and_comes_back() {
    let key = new_key().unwrap();
    assert_ne!(key, new_key().unwrap());
    assert_eq!(key_from_text(&key_text(&key)), Some(key));
    for broken in ["", "00", &"zz".repeat(32), &"é".repeat(32)] {
        assert_eq!(key_from_text(broken), None);
    }
}

#[test]
fn a_new_account_beside_the_old_one_counts_when_the_text_says_so() {
    let mut memory = Memory::default();
    memory.keep(&KEY, "a@firm.example", &list(&[DE]));
    assert_eq!(
        memory.look(&KEY, "a@firm.example", &list(&[DE, GB]), true),
        Accounts::New
    );
    assert_eq!(
        memory.look(&KEY, "a@firm.example", &list(&[DE]), true),
        Accounts::Nothing
    );
}

#[test]
fn a_number_goes_on_in_the_next_line() {
    assert_eq!(find("IBAN: DE89 3704 0044\r\n0532 0130 00"), [DE]);
}
