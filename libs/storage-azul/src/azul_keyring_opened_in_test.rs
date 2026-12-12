use super::*;

/// A service of this test's own: no other keyring of the process names it.
const SERVICE: &str = "io.azlin.opened-in-test";

#[test]
fn opened_in_gives_an_open_gate_in_the_namespace_of_the_service() {
    let keyrings = AppKeyrings::opened_in(SERVICE, "a command of the person");
    assert!(keyrings.gate().is_open());
    assert_eq!(keyrings.gate().opened_by(), Some("a command of the person"));
    assert_eq!(keyrings.user.inner().namespace().as_str(), SERVICE);
    assert_eq!(keyrings.background.inner().namespace().as_str(), SERVICE);
    assert!(!keyrings.user.inner().is_quiet());
    assert!(keyrings.background.inner().is_quiet());
    assert_eq!(keyrings.gate().refused(), 0);
    assert_eq!(keyrings.gate().admitted(), 0, "building the keyrings asks nothing");
}

#[test]
fn the_keyrings_of_opened_in_read_and_write_without_a_closed_gate_in_the_way() {
    let entry = "azul-storage/tests/opened-in/round-trip";
    let keyrings = AppKeyrings::opened_in(SERVICE, "a command of the person");
    assert_eq!(keyrings.background().get(entry), Ok(None));
    keyrings.user().set(entry, "kept").unwrap();
    assert_eq!(keyrings.background().get(entry).unwrap().as_deref(), Some("kept"));
    keyrings.user().delete(entry).unwrap();
    assert_eq!(keyrings.user().get(entry), Ok(None));
    assert_eq!(keyrings.gate().refused(), 0);
    assert_eq!(keyrings.gate().admitted(), 5);
}

#[test]
fn the_entries_of_opened_in_are_the_services_and_not_the_azlin_ones() {
    let entry = "azul-storage/tests/opened-in/apart";
    let service = AppKeyrings::opened_in(SERVICE, "a command of the person");
    let azlin = AppKeyrings::opened_for("a command of the person");
    service.user().set(entry, "in the service").unwrap();
    assert_eq!(azlin.user().get(entry), Ok(None), "the Azlin namespace does not see it");
    assert_eq!(azlin.user.inner().namespace().as_str(), KeyringNamespace::AZLIN_SHARED);
    let again = AppKeyrings::opened_in(SERVICE, "another command");
    assert_eq!(again.user().get(entry).unwrap().as_deref(), Some("in the service"));
    service.user().delete(entry).unwrap();
    assert_eq!(again.user().get(entry), Ok(None));
}

#[test]
fn a_blank_service_is_the_apps_own_namespace() {
    let keyrings = AppKeyrings::opened_in("  ", "a command of the person");
    assert_eq!(keyrings.user.inner().namespace().as_str(), "");
}

#[test]
fn a_closed_gate_answers_deferred_and_never_reaches_the_entries_of_its_service() {
    let entry = "azul-storage/tests/opened-in/closed";
    let closed = AppKeyrings::closed_in(SERVICE, "a test action");
    assert!(!closed.gate().is_open());
    let background = closed.background();
    assert_eq!(background.get(entry), Err(KeyringError::Deferred));
    assert_eq!(background.set(entry, "x"), Err(KeyringError::Deferred));
    assert_eq!(background.delete(entry), Err(KeyringError::Deferred));
    assert!(!closed.gate().is_open(), "a background keyring opens nothing");
    assert_eq!(closed.gate().refused(), 3);
    assert_eq!(closed.gate().admitted(), 0);
    // The write was turned away before the entries: an open keyring of the same service finds nothing.
    let opened = AppKeyrings::opened_in(SERVICE, "a command of the person");
    assert_eq!(opened.user().get(entry), Ok(None));
}
