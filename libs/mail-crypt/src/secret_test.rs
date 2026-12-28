use super::*;

#[test]
fn nothing_of_a_secret_is_in_its_debug_text() {
    let bytes = SecretBytes::new(b"hunter2".to_vec());
    let said = format!("{bytes:?} {:?}", Some(&bytes));
    assert!(!said.contains("hunter") && !said.contains("104"), "{said}");
    assert_eq!(bytes.duplicate().expose(), b"hunter2");
}
