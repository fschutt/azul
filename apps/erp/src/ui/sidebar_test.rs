//! The sidebar's modules, counts and quick access, from the sample register.

use super::*;
use crate::{
    fixtures_test::{empty_erp, erp},
    store::Kind,
    views::generic,
};

/// The group of the assets in the sidebar now.
fn assets(s: &Erp) -> nav::Module {
    modules(s).into_iter().find(|m| m.id == "assets").expect("the assets group shows for an administrator")
}

/// A window with `role` at it, as the seed rules give the role its permissions.
fn as_role(role: &str) -> Erp {
    let mut s = erp();
    let all = s.state.catalog.all_permissions();
    let held = crate::auth::seed_permissions(role, &all);
    s.access.session = Some(azul_erp_glue::ctx::Session::new("usr-test", role, held, 0));
    s
}

#[test]
fn an_administrator_sees_the_16_groups_and_the_83_pages() {
    let _words = crate::l10n::in_english();
    let s = erp();
    let all = modules(&s);
    assert_eq!(all.len(), 16);
    assert_eq!(all.iter().map(|m| m.pages.len()).sum::<usize>(), 83);
    assert!(all.iter().all(|m| !m.title.is_empty() && !m.pages.is_empty()));
    assert!(all.iter().all(|m| m.pages.iter().all(|p| !p.label.is_empty() && !p.id.is_empty())));
}

#[test]
fn the_asset_group_lists_the_pages_of_the_menu_with_their_counts() {
    let _words = crate::l10n::in_english();
    let mut s = erp();
    open_group_of_page(&mut s);
    let module = assets(&s);
    assert_eq!(module.title, "Assets");
    let pages = &module.pages;
    assert!(pages.len() >= 6);
    assert_eq!(pages[0].label, "Register");
    assert_eq!(pages[0].count, Some(s.state.book.count(Kind::Asset)));
    assert_eq!(pages[1].count, Some(s.state.book.count(Kind::Category)));
    assert_eq!(pages[2].count, Some(s.state.book.count(Kind::Location)));
    assert_eq!(pages[3].count, Some(s.state.book.count(Kind::Maintenance)));
    assert_eq!(pages[4].count, Some(s.state.book.count(Kind::Checkout)));
    assert_eq!(pages[5].label, "Reports");
    assert_eq!(pages[5].count, None, "the reports are no list");
    assert!(module.open, "the group of the page the window shows is open");
}

#[test]
fn a_page_of_the_database_counts_what_the_counts_read_say() {
    let _words = crate::l10n::in_english();
    let mut s = erp();
    let (group, page) = {
        let view = s
            .state
            .catalog
            .pages
            .iter()
            .filter_map(|p| p.view.as_deref().and_then(|id| s.state.views.view(id)))
            .find(|v| v.kind == crate::views::ViewKind::Table && v.kind_of_records().is_none() && generic::table_of(&s.state.catalog, v).is_some())
            .expect("a table page of the database");
        let table = generic::table_of(&s.state.catalog, view).unwrap();
        (table, view.id.clone())
    };
    let count_of_page = |s: &Erp| {
        modules(s).iter().flat_map(|m| m.pages.iter()).find(|p| p.id == page).and_then(|p| p.count)
    };
    assert_eq!(count_of_page(&s), None, "not counted yet");
    s.counts.insert(group, 7);
    assert_eq!(count_of_page(&s), Some(7));
}

#[test]
fn the_group_is_on_the_page_the_window_shows() {
    let _words = crate::l10n::in_english();
    let mut s = erp();
    assert_eq!(assets(&s).current, Some(0));
    s.state.open("/assets/locations");
    assert_eq!(assets(&s).current, Some(2));
    s.state.open("/assets/reports");
    assert_eq!(assets(&s).current, Some(5));
    s.state.open("/assets/import");
    assert_eq!(assets(&s).current, Some(0), "the import starts from the register");
    let others = modules(&s).iter().filter(|m| m.id != "assets" && m.current.is_some()).count();
    assert_eq!(others, 0, "one group holds the page");
}

#[test]
fn a_row_opens_its_page_and_a_tag_that_is_none_of_them_opens_nothing() {
    let _words = crate::l10n::in_english();
    let mut s = erp();
    let at = modules(&s).iter().position(|m| m.id == "assets").unwrap();
    assert!(open_page(&mut s, nav::tag(at, 3)));
    assert_eq!(s.state.page, "/assets/maintenance");
    assert!(!open_page(&mut s, nav::tag(at, 99)));
    assert!(!open_page(&mut s, nav::tag(400, 0)));
    assert_eq!(s.state.page, "/assets/maintenance", "nothing changed");
}

#[test]
fn a_page_of_another_group_opens_its_group_and_a_closed_group_stays_closed() {
    let _words = crate::l10n::in_english();
    let mut s = erp();
    open_group_of_page(&mut s);
    assert!(s.open_groups.contains("assets"));
    let at = modules(&s).iter().position(|m| m.id == "assets").unwrap();
    toggle_group(&mut s, at, false);
    assert!(!assets(&s).open, "closed by the person");
    open_group_of_page(&mut s);
    assert!(!assets(&s).open, "the same page keeps it closed");
    s.state.open("/assets/categories");
    open_group_of_page(&mut s);
    assert!(assets(&s).open, "a new page of the group opens it again");
}

#[test]
fn the_filter_keeps_the_pages_with_the_words_and_opens_their_groups() {
    let _words = crate::l10n::in_english();
    let mut s = erp();
    s.filter = "locations".to_string();
    let kept = modules(&s);
    assert!(!kept.is_empty() && kept.len() < 16);
    assert!(kept.iter().all(|m| m.open), "a filter opens what it finds");
    assert!(kept.iter().flat_map(|m| m.pages.iter()).any(|p| p.label == "Locations"));
    assert!(kept.iter().flat_map(|m| m.pages.iter()).all(|p| p.label.to_lowercase().contains("locations")));
    s.filter = "zzzzzz".to_string();
    assert!(modules(&s).is_empty());
    s.filter = "assets".to_string();
    assert_eq!(assets(&s).pages.len(), modules(&erp()).iter().find(|m| m.id == "assets").unwrap().pages.len(), "a group's own words keep all its pages");
}

#[test]
fn each_role_sees_its_own_subset() {
    let _words = crate::l10n::in_english();
    let pages_in = |role: &str, group: &str| -> usize {
        modules(&as_role(role)).iter().filter(|m| m.id == group).map(|m| m.pages.len()).sum()
    };
    let totals = |role: &str| -> (usize, usize) {
        let m = modules(&as_role(role));
        (m.len(), m.iter().map(|g| g.pages.len()).sum())
    };
    assert_eq!(totals("administrator"), (16, 83));
    assert_eq!(totals("viewer"), (16, 83), "the viewer reads everything and writes nothing");
    for role in ["accountant", "sales", "purchasing", "warehouse"] {
        let (groups, pages) = totals(role);
        assert!(pages > 0 && pages < 83, "{role} sees {pages} of the 83 pages");
        assert!(groups > 1 && groups < 16, "{role} sees {groups} of the 16 groups");
    }
    let kept = pages_in("accountant", "assets");
    assert!(kept >= 6, "the accountant holds the asset keys and sees {kept} asset pages");
    for role in ["sales", "purchasing", "warehouse"] {
        assert!(pages_in(role, "assets") < kept, "{role} holds no asset key and sees fewer asset pages than the accountant");
    }
    assert!(pages_in("accountant", "accounting") > 0);
    assert!(pages_in("sales", "sales") > pages_in("warehouse", "sales"), "sales sees more of the sales pages than the warehouse");
    assert!(pages_in("purchasing", "purchasing") > 0);
    assert!(pages_in("warehouse", "inventory") > pages_in("sales", "inventory"));
    assert!(pages_in("warehouse", "logistics") > 0 && pages_in("sales", "logistics") == 0);
    assert_eq!(pages_in("accountant", "manufacturing"), 0);
}

#[test]
fn nobody_signed_in_is_shown_only_the_pages_that_need_nothing() {
    let _words = crate::l10n::in_english();
    let mut s = erp();
    s.access.sign_out();
    let shown: usize = modules(&s).iter().map(|m| m.pages.len()).sum();
    let open_to_all = s.state.catalog.visible_pages(&s.state.views, &std::collections::BTreeSet::new()).len();
    assert_eq!(shown, open_to_all);
    assert!(shown < 83, "the permission keys of the index keep most of the pages back");
}

#[test]
fn the_sample_has_overdue_work_and_an_empty_register_has_none() {
    let _words = crate::l10n::in_english();
    let s = erp();
    let (checkouts, services) = overdue(&s);
    assert!(checkouts >= 1, "the sample has an overdue check-out");
    let _ = services;
    assert_eq!(overdue(&empty_erp()), (0, 0));
}

#[test]
fn the_rail_holds_what_the_page_can_run() {
    let _words = crate::l10n::in_english();
    let mut s = erp();
    let register: Vec<nav::Quick> = nav::quick_plan(quick_input(&s))
        .iter()
        .map(|q| q.quick)
        .collect();
    assert_eq!(
        register,
        [
            nav::Quick::ImportCsv,
            nav::Quick::ExportCsv,
            nav::Quick::New
        ]
    );
    s.state.open("/assets/categories");
    let categories: Vec<nav::Quick> = nav::quick_plan(quick_input(&s))
        .iter()
        .map(|q| q.quick)
        .collect();
    assert_eq!(
        categories,
        [nav::Quick::New],
        "a category list can add and not import"
    );
    s.state.open("/assets/maintenance");
    assert!(
        nav::quick_plan(quick_input(&s)).is_empty(),
        "the log has nothing to run"
    );
    s.state.open("/accounting/assets");
    s.state.open("/accounting/assets/new");
    assert!(s.state.form.is_some());
    assert!(
        nav::quick_plan(quick_input(&s)).is_empty(),
        "a form open over the page: the rail leaves the page's commands alone"
    );
}

#[test]
fn a_quick_button_runs_the_pages_own_action() {
    let _words = crate::l10n::in_english();
    let mut s = erp();
    run_quick(&mut s, nav::Quick::New);
    assert!(s.state.form.is_some(), "New opens the new-asset form");
    s.state.cancel_form();
    run_quick(&mut s, nav::Quick::ImportCsv);
    assert_eq!(s.state.page, crate::app::IMPORT);
    s.state.open("/accounting/assets");
    // the sample's own writes are taken first: what is queued after is the export
    let _ = s.state.queue.take();
    s.state.queue.finish(Vec::new());
    assert_eq!(s.state.queue.pending(), 0);
    run_quick(&mut s, nav::Quick::ExportCsv);
    assert_eq!(s.state.queue.pending(), 1, "the export is queued as a file");
}
