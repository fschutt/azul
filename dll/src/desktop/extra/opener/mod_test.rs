use super::escaped;

#[test]
fn a_plain_address_stays_as_it_is() {
    for address in [
        "https://a.example/b?c=d&e=%20#f",
        "mailto:a@b.example?subject=x",
        "tel:+49123",
        "https://[::1]:80/",
    ] {
        assert_eq!(escaped(address), address);
    }
}

#[test]
fn other_letters_become_numbers() {
    assert_eq!(
        escaped("https://a.example/\u{fc} \"{x}\"?q=100%"),
        "https://a.example/%C3%BC%20%22%7Bx%7D%22?q=100%25"
    );
}
