use super::*;

#[test]
fn a_refusal_names_the_entry_and_nothing_else() {
    let words = failed("azlin-workspace-page-pag-1");
    assert_eq!(words.key, "azworkspace-key-store-failed");
    assert_eq!(words.args, vec![("name".to_string(), "azlin-workspace-page-pag-1".to_string())]);
}

#[test]
fn the_device_keys_are_a_key_store_that_can_be_asked_through_the_seam() {
    // only the seam is checked here: a test never touches the keyring of the person who runs it
    fn takes(_store: &dyn KeyStore) {}
    takes(&DeviceKeys::new(Asking::Never));
}
