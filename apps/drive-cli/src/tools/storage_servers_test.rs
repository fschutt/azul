use super::*;

fn line(rest: &str) -> String {
    format!(
        "azlin://203.0.113.7:12611/{}?map={}{rest}",
        "a1".repeat(48),
        "5c".repeat(48)
    )
}

fn read(words: &[&str]) -> Result<StorageAddress, Failure> {
    let words: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
    address_in(&words)
}

/// A person pastes whatever line she has of her storage. The one with her account in it names the same servers.
#[test]
fn the_line_of_a_storage_and_the_one_of_an_account_name_the_same_servers() {
    let storage = read(&[&line("")]).expect("a storage");
    assert_eq!(
        storage.server(),
        "203.0.113.7:12611".parse().expect("an address")
    );
    let account = line("&account=00112233445566778899aabbccddeeff");
    assert_eq!(read(&[&account]), Ok(storage));
}

#[test]
fn a_line_that_names_no_storage_is_refused_before_anything_is_asked() {
    let (one, cut) = (line(""), line("")[..60].to_string());
    let wrong: [&[&str]; 5] = [
        &[],
        &[&one, &one],
        &["azlin://meet/abc"],
        &["https://example.org"],
        &[&cut],
    ];
    for words in wrong {
        let failure = read(words).expect_err("no storage");
        assert_eq!(
            (failure.exit, failure.code.as_str()),
            (exit::USAGE, "usage"),
            "{words:?}"
        );
    }
}
