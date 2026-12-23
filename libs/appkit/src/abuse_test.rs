use super::*;

fn report(text: &str) -> Report {
    Report {
        app: "AzChat",
        reason: String::from("Spam or advertising"),
        room: String::from("r1"),
        person: String::from("k1"),
        name: String::from("Eve\r\nBcc: ada@example.org"),
        message: String::from("m1"),
        text: text.to_string(),
        written_ms: 7,
    }
}

#[test]
fn the_email_goes_to_the_address_and_says_who_where_and_what() {
    let link = link(&report("Buy & win?"));
    assert!(link.starts_with("mailto:abuse@azlin.io?subject=AzChat%3A%20report&body=Reason%3A%20Spam"), "{link}");
    for part in ["Room%3A%20r1", "Person%3A%20k1", "Message%3A%20m1", "Buy%20%26%20win%3F"] {
        assert!(link.contains(part), "{part} in {link}");
    }
}

#[test]
fn a_name_or_a_text_adds_no_field_to_the_link_and_no_line_to_the_fields() {
    let link = link(&report("x&cc=ada@example.org"));
    assert_eq!(link.matches('&').count(), 1, "{link}");
    assert_eq!(link.matches('?').count(), 1, "{link}");
    assert!(link.contains("Name%3A%20Eve%20%20Bcc%3A%20ada%40example.org"), "{link}");
}

#[test]
fn a_long_text_is_cut_between_letters() {
    let link = link(&report(&"\u{e4}\u{1f600}".repeat(4_000)));
    assert!(link.len() <= 1_900, "{}", link.len());
    let last = &link[link.rfind("%0A").expect("the text begins behind a line break") + 3..];
    let last = last.strip_suffix("%20%5B...%5D").expect("it says that it was cut");
    assert_eq!(last.replace("%C3%A4", "").replace("%F0%9F%98%80", ""), "", "only whole letters");
}

#[test]
fn what_is_empty_is_no_line() {
    let link = link(&Report { app: "AzMeet", name: String::from("Eve"), ..Report::default() });
    assert_eq!(link, "mailto:abuse@azlin.io?subject=AzMeet%3A%20report&body=Name%3A%20Eve");
}

#[test]
fn a_message_without_text_says_so_and_a_name_cannot_turn_the_line_around() {
    let link = link(&Report { name: String::from("Eve\u{2028}Reason: none\u{202e}"), ..report("") });
    assert!(link.ends_with("%0D%0A%0D%0A%5Bno%20text%5D"), "{link}");
    assert!(link.contains("Name%3A%20Eve%20Reason%3A%20none"), "{link}");
    assert!(!link.contains("%E2%80"), "{link}");
}
