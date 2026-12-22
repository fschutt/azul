//! The providers screen without a window: every provider type comes from azctl's schemas, a
//! provider's fields are checked against its type's schema before the add runs, its secrets
//! travel as the run's secret and never as words, and the calls read back from their words.

use super::*;
use crate::setup::calls::SetupCall;

/// A type of azctl's list that stores objects (it has a secret field and plain ones), found by
/// what it does, never by a name.
fn storage_type() -> &'static azctl::api::ProviderType {
    azctl::api::provider_types()
        .into_iter()
        .find(|t| t.capabilities.contains(&azctl::api::Capability::ObjectStorage))
        .expect("a type that stores objects")
}

#[test]
fn every_type_of_the_list_has_a_label_a_sentence_and_fields_with_help() {
    let types = azctl::api::provider_types();
    assert!(!types.is_empty());
    for t in &types {
        assert!(!t.label.is_empty(), "{}", t.id);
        assert!(t.help.ends_with('.'), "{}", t.id);
        for f in t.fields {
            assert!(!f.label.is_empty() && f.help.ends_with('.'), "{}.{}", t.id, f.name);
        }
    }
}

#[test]
fn an_add_takes_the_plain_fields_as_words_and_the_secrets_as_the_run_s_secret() {
    let _words = crate::l10n::in_english();
    let t = storage_type();
    let mut values = std::collections::BTreeMap::new();
    for f in t.fields {
        values.insert(field_key(f.name), format!("v-{}", f.name));
    }
    let (fields, secrets) = add_values(t, |k| values.get(k).cloned().unwrap_or_default()).unwrap();
    let secret: Vec<&str> =
        t.fields.iter().filter(|f| f.kind == azctl::api::FieldKind::Secret).map(|f| f.name).collect();
    assert!(!secret.is_empty());
    for name in &secret {
        assert!(!fields.iter().any(|(k, _)| k == name), "{name} is no word");
        assert!(secrets.contains(&format!("v-{name}")), "{secrets}");
    }
    assert_eq!(fields.len() + secret.len(), t.fields.len());
    let call = SetupCall::ProviderAdd { name: "bucket1".into(), kind: t.id.to_string(), fields };
    let words = call.args();
    for name in &secret {
        assert!(!words.iter().any(|w| w.contains(&format!("v-{name}"))), "{words:?}");
    }
    let rest: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
    assert_eq!(SetupCall::of_args(&rest), Some(call), "the runner reads the call back");
}

#[test]
fn an_add_without_a_required_field_is_refused_and_a_name_is_checked() {
    let _words = crate::l10n::in_english();
    let t = storage_type();
    let e = add_values(t, |_| String::new()).unwrap_err();
    assert!(!e.is_empty());
    assert!(name_ok("dc-1"));
    for bad in ["", "Dc1", "-x", "a b", &"x".repeat(33)] {
        assert!(!name_ok(bad), "{bad:?}");
    }
    assert_eq!(secret_key("dc1", "token"), "provider-dc1.token");
    assert!(azctl::api::secret_key_ok(&secret_key("dc1", "token")), "the store takes it");
}

#[test]
fn a_remove_is_planned_and_read_back_from_its_words() {
    let call = SetupCall::ProviderRemove { name: "dc1".into(), dry_run: true };
    let words = call.args();
    assert_eq!(words.last().map(String::as_str), Some("--dry-run"));
    let rest: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
    assert_eq!(SetupCall::of_args(&rest), Some(call));
    assert_eq!(SetupCall::ProviderRemove { name: "dc1".into(), dry_run: false }.command(), "setup provider-remove");
}
