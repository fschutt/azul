use azcloud_kit::devices::Unopened;
use azlin_regbase::DropId;

use super::*;

fn args(line: &[&str]) -> Args {
    let line: Vec<String> = line.iter().map(ToString::to_string).collect();
    Args::parse(&line).unwrap()
}

#[test]
fn a_request_has_an_end_also_when_nobody_names_one() {
    let now = Stamp::from_secs(1_800_000_000);
    let after = |days: u64| Stamp::from_secs(now.as_secs() + days * DAY);
    assert_eq!(until(None, now).unwrap(), after(30));
    assert_eq!(until(Some(1), now).unwrap(), after(1));
    for wrong in [0, DAYS_MOST + 1] {
        let why = until(Some(wrong), now).unwrap_err().to_string();
        assert!(why.contains("Nothing was done"), "{why}");
    }
}

/// `keep` opens the drive and looks after its keys first. The other words need neither.
#[test]
fn only_keep_writes_into_the_drive() {
    assert!(keeps(&args(&["ask", "49c1a0b2", "keep", "all"])));
    for line in [&["ask"][..], &["ask", "keep"], &["ask", "49c1a0b2"], &["ask", "49c1a0b2", "delete", "all"]] {
        assert!(!keeps(&args(line)), "{line:?}");
    }
}

/// A number that two things begin with names none of them: the wrong file would be deleted.
#[test]
fn digits_name_one_thing_or_nothing() {
    let all = || vec![String::from("49c1a0b200"), String::from("49c1a0b211"), String::from("0c3f77a100")];
    let find = |digits: &str| named(all(), String::clone, digits, "file").map_err(|why| why.to_string());
    assert_eq!(find("0C3F77A1").unwrap(), "0c3f77a100");
    assert_eq!(find("49c1a0b21").unwrap(), "49c1a0b211");
    for (digits, why) in [("49c1a0b2", "more than one"), ("0c3f", "first 8 digits"), ("ffffffff", "there is no file")] {
        let said = find(digits).unwrap_err();
        assert!(said.contains(why) && said.contains("Nothing was done"), "{said}");
    }
}

#[test]
fn a_folder_ends_in_a_slash_and_stays_in_the_drive() {
    assert_eq!(folder_in(None).unwrap(), "");
    assert_eq!(folder_in(Some("Party/2026/")).unwrap(), "Party/2026/");
    for wrong in ["a.jpg", "/", "../", "a//b/", "/etc/", "a/.git/"] {
        assert!(folder_in(Some(wrong)).is_err(), "{wrong}");
    }
}

fn sent(incoming: SentAs) -> String {
    let doubt = Some(doubt_of(WhyByHand::TooLate));
    row_text(&DropId::from_bytes([0x0c; 16]), 1_234, Stamp::from_secs(1_800_000_000), &incoming, doubt)
}

/// A name from a stranger cannot begin a second line, which would look like one of ours.
#[test]
fn each_file_has_one_line_with_everything_that_the_person_has_to_know() {
    let name = |text: &str| SharedName::new(text).unwrap();
    let good = sent(SentAs::By(name("IMG 1.jpg")));
    assert!(good.starts_with("0c0c0c0c  ") && good.contains("IMG 1.jpg  (it came after the end of the request)\n"), "{good}");
    let other = sent(SentAs::Instead {
        sent: String::from("invoice<U+202E>fdp.exe"),
        name: name("invoicefdp.exe"),
    });
    assert!(other.contains("invoicefdp.exe  (the sender has called it \"invoice<U+202E>fdp.exe\")"), "{other}");
    let closed = sent(SentAs::Closed(Unopened::NoKey));
    assert!(closed.contains("does not have the key"), "{closed}");
    for line in [good, other, closed] {
        assert_eq!(line.matches('\n').count(), 1, "{line}");
    }
}
