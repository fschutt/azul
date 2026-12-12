//! What the database jobs ask for, without a thread: the tables the sidebar counts for who is
//! signed in. No window.

use super::*;
use crate::fixtures_test::erp;

#[test]
fn an_administrator_has_the_tables_of_every_listed_page_counted_once() {
    let _words = crate::l10n::in_english();
    let s = erp();
    let tables = count_tables(&s);
    assert!(tables.len() > 20, "{} tables", tables.len());
    assert!(tables.iter().any(|t| t == "users"));
    let mut sorted = tables.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted, tables, "each table once, in order");
    assert!(tables.iter().all(|t| !t.contains(' ') && !t.is_empty()), "{tables:?}");
}

#[test]
fn nobody_signed_in_counts_nothing_and_a_narrow_role_counts_less() {
    let _words = crate::l10n::in_english();
    let mut s = erp();
    let all = count_tables(&s);
    let permissions = s.state.catalog.all_permissions();
    s.access.session = Some(azul_erp_glue::ctx::Session::new(
        "usr-test",
        "warehouse",
        crate::auth::seed_permissions("warehouse", &permissions),
        0,
    ));
    let some = count_tables(&s);
    assert!(!some.is_empty() && some.len() < all.len(), "{} of {}", some.len(), all.len());
    assert!(some.iter().all(|t| all.contains(t)));
    s.access.sign_out();
    assert!(count_tables(&s).is_empty());
}

#[test]
fn the_set_up_offers_the_language_of_the_system() {
    let _words = crate::l10n::in_english();
    assert_eq!(default_language(), "en");
}

#[test]
fn a_list_is_idle_until_it_is_asked_for() {
    let page = GenericPage::default();
    assert!(page.page.is_empty());
    assert!(matches!(page.status, ListStatus::Idle));
}
