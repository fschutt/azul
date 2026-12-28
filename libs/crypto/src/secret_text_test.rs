use super::*;

#[test]
fn nothing_of_it_is_printed() {
    let secret = SecretText::new("Kestrel-7");
    assert_eq!(format!("{secret:?}"), "SecretText(..)");
    assert_eq!(format!("{:?}", SecretText::default()), "SecretText(..)", "nor whether there is one");
}

#[test]
fn a_text_that_is_taken_leaves_its_field_empty() {
    let mut field = String::from("Kestrel-7");
    let secret = SecretText::taken(&mut field);
    assert!(field.is_empty());
    assert!(secret.with(|text| text == "Kestrel-7"));
}

#[test]
fn equality_is_that_of_the_texts() {
    let one = SecretText::new("a");
    assert_eq!(one, one.duplicate());
    assert_ne!(one, SecretText::new("b"));
    assert_ne!(one, SecretText::new("aa"));
    assert_eq!(one, SecretText::new(" a\n").trimmed());
}
