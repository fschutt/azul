use super::*;

fn storage() -> String {
    format!("azlin://203.0.113.7:12611/{}?map={}", "a1".repeat(48), "5c".repeat(48))
}

#[test]
fn the_address_of_a_storage_and_of_an_account_come_into_the_page() {
    let storage = storage();
    let account = format!("{storage}&account={}", "7".repeat(32));
    assert_eq!(address_in(&storage), Some(storage.clone()));
    assert_eq!(address_in(&format!(" {account}\n")), Some(account));
}

/// Example: a mail program broke the address after the key. The page shows what came and says that it is not complete.
#[test]
fn half_an_address_comes_into_the_page_too() {
    let storage = storage();
    let half = storage.split('?').next().expect("the part before the root key");
    assert_eq!(address_in(half), Some(half.to_string()));
}

#[test]
fn what_is_for_another_app_is_left_alone() {
    for other in ["azlin://meet/abc#secret", "azlin://join/abc", "https://example.org/", "azlin://example.org/a", ""] {
        assert_eq!(address_in(other), None, "{other}");
    }
}
