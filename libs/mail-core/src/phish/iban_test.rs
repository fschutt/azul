use super::*;

const KEY: Key = [7; 32];
/// The examples of the register and of Wikipedia: accounts of nobody.
const DE: &str = "DE89370400440532013000";
const GB: &str = "GB82WEST12345698765432";
const AT: &str = "AT611904300234573201";

fn list(numbers: &[&str]) -> Vec<String> {
    numbers.iter().map(|n| (*n).to_string()).collect()
}

/// A mail that shows these numbers.
fn shows(numbers: &[&str]) -> Named {
    Named { shown: list(numbers), ..Named::default() }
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
        "1DE89370400440532013000",
        "DE893704004405320130005",
        // a word that ends in the letters of a country, and a number of 20 digits behind it
        "Kunde 89370400440532013000",
        "ZZ89370400440532013000",
        "DE",
        "ÄÖ89",
        "Ihr Zeichen DE89",
    ] {
        assert_eq!(find(wrong), Vec::<String>::new(), "{wrong}");
    }
    // however the groups are divided, and behind a word without a blank
    for text in [
        "IBANDE89370400440532013000",
        "ibande89370400440532013000",
        "KONTODE89 3704 0044 0532 0130 00",
        "KTODE89 3704 0044 0532 0130 00",
        // a tag stands between: a page shows them apart
        "KONTO 1\u{2063}DE89 3704 0044 0532 0130 00\u{2063}7",
        // letters that look like the ones they are not
        "D\u{415}89 3704 0044 0532 0130 00",
        "DE\u{1d7d6}\u{1d7d7} 3704 0044 0532 0130 00",
        // the mark of a footnote, and one of a list
        "DE89 3704 0044 0532 0130 00\u{b9}",
        "\u{2461}DE89 3704 0044 0532 0130 00",
        "DE89 3704\u{b9} 0044 0532 0130 00",
        "Unser Konto: KontoDE89 3704 0044 0532 0130 00",
        "DE89\u{2009}3704\u{2009}0044\u{2003}0532\u{2009}0130\u{2009}00",
        "DE89/3704/0044/0532/0130/00",
        "DE 89 | 3704 | 0044 | 0532 | 0130 | 00",
        "DE89_3704_0044_0532_0130_00",
        "\u{ff24}\u{ff25}\u{ff18}\u{ff19} 3704 0044 0532 0130 00",
    ] {
        assert_eq!(find(text), [DE], "{text}");
    }
    assert_eq!(find("Dubai: AE07 0331 2345 6789 0123 456"), ["AE070331234567890123456"]);
    // the checksum fits, and it is a sentence
    for word in ["at 10", "at 20", "be 16", "is 26", "no 15", "it 27", "se 24"] {
        assert_eq!(find(&format!("{word} percent of the people of this town and then some more words")), Vec::<String>::new());
    }
    // Norway's letters, and the word before a number
    assert_eq!(find("NO 93 8601 1117 947, no9386011117947"), ["NO9386011117947"]);
    for word in ["No. 93 8601 1117 947", "N\u{ba} 93 8601 1117 947", "no 93 8601 1117 947"] {
        assert_eq!(find(word), Vec::<String>::new(), "{word}");
    }
    let start = azul_storage::testing::Worked::new();
    let _ = find(&"DE89 ".repeat(50_000));
    assert!(start.elapsed().as_secs() < 10);
}

/// Greek capitals that look like H, M, N and Y, and whose small letters look like an n, a u, a v and a u: whoever puts one into a number
/// shows it to every reader, and AzMail has to see the new account too.
#[test]
fn a_number_with_a_greek_capital_in_it_is_found() {
    for (text, number) in [
        ("C\u{397}93 0076 2011 6238 5295 7", "CH9300762011623852957"),
        ("\u{39c}T84 \u{39c}ALT 0110 0001 2345 \u{39c}TLC AST0 01S", "MT84MALT011000012345MTLCAST001S"),
        ("\u{39d}L91 AB\u{39d}A 0417 1643 00", "NL91ABNA0417164300"),
        ("\u{3a5}E15 CB\u{3a5}E 0001 0188 6123 4567 8912 34", "YE15CBYE0001018861234567891234"),
    ] {
        assert_eq!(find(text), [number], "{text}");
    }
}

#[test]
fn a_new_account_is_noticed_only_when_the_sender_had_another() {
    let mut memory = Memory::default();
    assert_eq!(memory.look(&KEY, "a@firm.example", &shows(&[DE])), Accounts::First);
    assert!(memory.keep(&KEY, "a@firm.example", &list(&[DE])));
    assert!(!memory.keep(&KEY, "a@firm.example", &list(&[DE])), "nothing new");
    assert_eq!(memory.look(&KEY, "A@firm.example ", &shows(&[DE])), Accounts::Known);
    assert_eq!(memory.look(&KEY, "invoices@mail.firm.example", &shows(&[GB])), Accounts::New, "the firm is one sender");
    assert_eq!(memory.look(&KEY, "a@firm.example", &shows(&[GB, DE])), Accounts::Beside, "a second bank beside the known one");
    assert_eq!(memory.look(&KEY, "a@firm.example", &shows(&[])), Accounts::Nothing);
    assert_eq!(memory.look(&KEY, "a@other.example", &shows(&[GB])), Accounts::First);
    // at a provider of mailboxes everybody is a sender of their own
    memory.keep(&KEY, "x@gmail.com", &list(&[DE]));
    assert_eq!(memory.look(&KEY, "y@gmail.com", &shows(&[GB])), Accounts::First);
    assert_eq!(memory.look(&KEY, "x@gmail.com", &shows(&[GB])), Accounts::New);
}

/// Whoever writes from the broken mailbox of a supplier knows the old number and may put it beside his own.
#[test]
fn the_old_number_beside_a_new_one_hides_nothing() {
    let mut memory = Memory::default();
    memory.keep(&KEY, "a@firm.example", &list(&[DE]));
    let look = |named: &Named| memory.look(&KEY, "a@firm.example", named);
    // the old one where nobody sees it
    assert_eq!(look(&Named { shown: list(&[GB]), hidden: list(&[DE]), ..Named::default() }), Accounts::New);
    // any number where nobody sees it
    assert_eq!(look(&Named { shown: list(&[DE, GB]), hidden: list(&[AT]), ..Named::default() }), Accounts::New);
    assert_eq!(look(&Named { shown: list(&[DE]), hidden: list(&[GB]), ..Named::default() }), Accounts::New);
    // many beside it
    assert_eq!(look(&shows(&[DE, GB, AT, "FR1420041010050500013M02606"])), Accounts::New);
    // only in the mail it quotes
    assert_eq!(look(&Named { quoted: list(&[GB]), ..Named::default() }), Accounts::New);
    assert_eq!(look(&Named { quoted: list(&[DE]), ..Named::default() }), Accounts::Known);
    // in the mail it quotes, beside the known one: "please use the account below"
    assert_eq!(look(&Named { shown: list(&[DE]), quoted: list(&[GB]), ..Named::default() }), Accounts::Beside);
    assert_eq!(look(&Named { quoted: list(&[DE, GB]), ..Named::default() }), Accounts::Beside);
    assert_eq!(look(&Named { shown: list(&[DE]), quoted: list(&[GB]), says_new: true, ..Named::default() }), Accounts::New);
    // nothing new in it
    assert_eq!(look(&Named { shown: list(&[DE]), hidden: list(&[DE]), ..Named::default() }), Accounts::Known);
}

/// The mail of a sender for whom there is no room says that nothing was compared ("not checked yet").
#[test]
fn a_full_memory_says_that_it_keeps_nothing_of_a_new_sender() {
    let mut memory = Memory::default();
    for n in 0..MOST_SENDERS {
        assert_eq!(memory.room_for(&KEY, &format!("a@firm{n}.example")), Room::Free, "{n}");
        memory.keep(&KEY, &format!("a@firm{n}.example"), &list(&[DE]));
    }
    assert_eq!(memory.room_for(&KEY, "a@new.example"), Room::Full);
    assert!(!memory.keep(&KEY, "a@new.example", &list(&[DE])));
    assert_eq!(memory.room_for(&KEY, "a@firm7.example"), Room::Free, "a known one has its place");
}

#[test]
fn a_sender_with_many_accounts_is_compared_too() {
    let mut memory = Memory::default();
    let numbers: Vec<String> = (0..=MANY).map(|i| format!("number{i}")).collect();
    memory.keep(&KEY, "a@bank.example", &numbers);
    assert_eq!(memory.look(&KEY, "a@bank.example", &shows(&[AT])), Accounts::New);
    let many: Vec<String> = (0..MOST_PER_SENDER).map(|i| format!("n{i}")).collect();
    memory.keep(&KEY, "a@bank.example", &many);
    assert_eq!(memory.senders.values().map(|kept| kept.accounts.len()).max(), Some(MOST_PER_SENDER));
    assert_eq!(memory.look(&KEY, "a@bank.example", &shows(&[AT])), Accounts::Beside, "one of so many is no surprise");
    // an answer sticks, however many there are
    assert!(memory.keep(&KEY, "a@bank.example", &list(&[AT])));
    assert_eq!(memory.look(&KEY, "a@bank.example", &shows(&[AT])), Accounts::Known);
    assert_eq!(memory.senders.values().map(|kept| kept.accounts.len()).max(), Some(MOST_PER_SENDER));
}

#[test]
fn neither_the_sender_nor_the_number_stands_in_the_file() {
    let mut memory = Memory::default();
    memory.keep(&KEY, "anna@firm.example", &list(&[DE]));
    let json = serde_json::to_string(&memory).unwrap();
    for part in ["anna", "firm", "example", "DE89", "3704", "0532"] {
        assert!(!json.contains(part), "{part} in {json}");
    }
    let other: Memory = serde_json::from_str(&json).unwrap();
    assert_eq!(other, memory);
    assert_eq!(
        other.look(&[8; 32], "anna@firm.example", &shows(&[GB])),
        Accounts::First,
        "another key knows nothing"
    );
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
        memory.look(&KEY, "anna@firm.example", &shows(&[GB])),
        Accounts::New
    );
    assert!(
        memory.follow_contacts(&KEY, std::iter::empty()),
        "the contact is gone"
    );
    assert_eq!(
        memory.look(&KEY, "anna@firm.example", &shows(&[GB])),
        Accounts::First
    );
    assert_eq!(
        memory.look(&KEY, "shop@other.example", &shows(&[GB])),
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
        memory.look(&KEY, "a@firm.example", &Named { says_new: true, ..shows(&[DE, GB]) }),
        Accounts::New
    );
    assert_eq!(
        memory.look(&KEY, "a@firm.example", &Named { says_new: true, ..shows(&[DE]) }),
        Accounts::Known
    );
}

#[test]
fn a_number_goes_on_in_the_next_line() {
    assert_eq!(find("IBAN: DE89 3704 0044\r\n0532 0130 00"), [DE]);
}

/// An honest mail whose text names an account that its page does not: asked once, and quiet after that. Shown, the account
/// is as new as before.
#[test]
fn what_was_hidden_before_is_new_again_only_where_it_is_seen() {
    let mut memory = Memory::default();
    let beside = Named { shown: list(&[DE]), hidden: list(&[GB]), ..Named::default() };
    memory.keep_beside(&KEY, "a@firm.example", &beside);
    assert!(memory.is_empty(), "nobody is known by what is hidden");
    memory.keep(&KEY, "a@firm.example", &beside.shown);
    assert_eq!(memory.look(&KEY, "a@firm.example", &beside), Accounts::New);
    memory.keep_beside(&KEY, "a@firm.example", &beside);
    assert_eq!(memory.look(&KEY, "a@firm.example", &beside), Accounts::Known);
    assert_eq!(memory.look(&KEY, "a@firm.example", &shows(&[GB])), Accounts::New);
    assert_eq!(memory.look(&KEY, "a@firm.example", &Named { hidden: list(&[AT]), ..beside }), Accounts::New);
}

/// While a mail of a sender without a known account waits for the person, none becomes the first one by itself.
#[test]
fn no_account_is_the_first_one_while_the_person_is_asked() {
    let mut memory = Memory::default();
    memory.await_word(&KEY, "a@firm.example");
    assert_eq!(memory.look(&KEY, "a@firm.example", &shows(&[GB])), Accounts::New);
    assert_eq!(memory.look(&KEY, "a@firm.example", &shows(&[])), Accounts::Nothing);
    assert!(memory.keep(&KEY, "a@firm.example", &list(&[DE])), "the person has answered");
    assert_eq!(memory.look(&KEY, "a@firm.example", &shows(&[DE])), Accounts::Known);
    assert_eq!(memory.look(&KEY, "a@firm.example", &shows(&[GB])), Accounts::New);
}

/// What an old mail quotes is no account of its sender, and no news when the same mail is read again.
#[test]
fn what_is_quoted_again_says_nothing_new() {
    let mut memory = Memory::default();
    memory.keep(&KEY, "a@firm.example", &list(&[DE]));
    let forward = Named { quoted: list(&[GB]), ..Named::default() };
    assert_eq!(memory.look(&KEY, "a@firm.example", &forward), Accounts::New);
    memory.keep_beside(&KEY, "a@firm.example", &forward);
    assert_eq!(memory.look(&KEY, "a@firm.example", &forward), Accounts::Known);
    assert_eq!(memory.look(&KEY, "a@firm.example", &shows(&[GB])), Accounts::New);
    assert_eq!(memory.look(&KEY, "a@firm.example", &Named { hidden: list(&[GB]), ..Named::default() }), Accounts::New);
}

/// A contact that is deleted is forgotten, but not that the person was asked: the next mail would make its account the first.
#[test]
fn a_deleted_contact_leaves_the_question_open() {
    let mut memory = Memory::default();
    memory.keep(&KEY, "a@firm.example", &list(&[DE]));
    memory.follow_contacts(&KEY, ["a@firm.example"].into_iter());
    memory.await_word(&KEY, "a@firm.example");
    assert!(memory.follow_contacts(&KEY, std::iter::empty()));
    assert!(!memory.follow_contacts(&KEY, std::iter::empty()), "once");
    for number in [GB, DE] {
        assert_eq!(memory.look(&KEY, "a@firm.example", &shows(&[number])), Accounts::New, "the known one is forgotten too");
    }
}
