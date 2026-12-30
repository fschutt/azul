use azworkspace_core::{
    fleet::FleetBackend,
    fleet_fake::FakeFleet,
    new_site::{AppKind, DomainLook, MakeStep, OrderEnd, OrderWait, PageApp},
    pages::{PageMode, PagesCtx},
    stalwart_plan::Secret,
};

use super::*;
use crate::{has_id, screen::Stage, ws_newsite::{Made, Ordered}};

fn app() -> RefAny {
    RefAny::new(0u8)
}

fn model() -> Workspace {
    let mut model = Workspace::made_by("me");
    let limits = azworkspace_core::limits::Limits::default();
    let c = PagesCtx { actor: "account:me", today: 1, limits: &limits };
    model.take_over(&c, None, &FakeFleet::new().import("/x").unwrap(), 1).unwrap();
    model.add_database(&c, "Shop", "mysql://wp@db.example.org/wp").unwrap();
    let id = model.add_page(&c, "Site", "site.sdt", PageMode::Proxy).unwrap().id;
    let page = model.pages.list.iter_mut().find(|p| p.id == id).unwrap();
    (page.address, page.app) = ("shop.example.org".to_string(), Some(PageApp { kind: AppKind::WordPress, admin: "ada".to_string() }));
    model
}

#[test]
fn a_new_website_is_asked_first_where_it_comes_from() {
    let _words = crate::l10n::in_english();
    let (stage, model) = (Stage::new("account:me"), model());
    let first = sheet(&NewUi::default(), &model, &stage.facts(), &app(), &NewSheet::From).1;
    for id in ["workspace-newsite-open", "workspace-page-open-file", "workspace-page-add", "workspace-sheet-cancel"] {
        assert!(has_id(&first, id), "{id}");
    }
}

#[test]
fn the_form_is_one_page_with_the_databases_that_are_free() {
    let _words = crate::l10n::in_english();
    let (stage, model) = (Stage::new("account:me"), model());
    let network = Some(model.networks.list[0].id.clone());
    let shown = |st: NewUi| sheet(&st, &model, &stage.facts(), &app(), &NewSheet::Form).1;
    let plain = shown(NewUi { network: network.clone(), ..NewUi::default() });
    for id in ["workspace-newsite-title", "workspace-newsite-address", "workspace-newsite-admin", "workspace-newsite-email", "workspace-newsite-language-0", "workspace-newsite-data-0", "workspace-newsite-db-address", "workspace-newsite-db-password", "workspace-newsite-make"] {
        assert!(has_id(&plain, id), "{id}");
    }
    assert!(!has_id(&plain, "workspace-newsite-data-1") && !has_id(&plain, "workspace-newsite-step-0"));
    let known = shown(NewUi { network: network.clone(), data: Some(Pick::Known(model.databases.list[0].id.clone())), ..NewUi::default() });
    assert!(!has_id(&known, "workspace-newsite-db-address") && has_id(&known, "workspace-newsite-db-password"), "its address is known, and its password is not kept");
    let open = shown(NewUi { network: network.clone(), data: Some(Pick::New), steps: vec![MakeStep::Files, MakeStep::Servers], at: Some(MakeStep::Servers), making: true, ..NewUi::default() });
    assert!(has_id(&open, "workspace-newsite-step-1"));
    assert!(has_id(&shown(NewUi::default()), "workspace-newsite-no-servers"));
    let of_folder = shown(NewUi { network, folder: Some("/home/ada/laden".to_string()), steps: vec![MakeStep::Files], ..NewUi::default() });
    assert!(has_id(&of_folder, "workspace-newsite-folder") && !has_id(&plain, "workspace-newsite-folder"));
    let words = |dom: &Dom| format!("{dom:?}");
    assert!(words(&of_folder).contains("Package WordPress") && !words(&open).contains("Package WordPress"), "nothing is downloaded for a folder");
}

#[test]
fn the_password_is_shown_with_the_site_and_none_for_one_that_was_there() {
    let _words = crate::l10n::in_english();
    let (stage, model) = (Stage::new("account:me"), model());
    let made_with = |state: Password, password: Option<Secret>, end: OrderEnd, domain: DomainLook| {
        let made = Made { host: "shop.example.org".to_string(), admin: "ada".to_string(), admin_url: "https://shop.example.org/wp-admin/".to_string(), page: Some("wp".to_string()), password, what: Ordered::Site(end, domain) };
        sheet(&NewUi { made: Some(made), password: state, ..NewUi::default() }, &model, &stage.facts(), &app(), &NewSheet::Made).1
    };
    let made = |password: Option<Secret>, end: OrderEnd, domain: DomainLook| made_with(Password::OnTheSheet, password, end, domain);
    let new = made(Some(Secret::new("Kestrel-Lagoon-7")), OrderEnd::Done, DomainLook::Here);
    assert!(has_id(&new, "workspace-newsite-made-password") && has_id(&new, "workspace-newsite-copy") && has_id(&new, "workspace-newsite-open-admin"));
    let old = made(None, OrderEnd::WasThere, DomainLook::NotLooked);
    assert!(!has_id(&old, "workspace-newsite-made-password") && !has_id(&old, "workspace-newsite-copy") && has_id(&old, "workspace-newsite-open-admin"));
    // The password can still become the one of the site, and nobody reaches the admin area yet.
    for end in [OrderEnd::Runs, OrderEnd::Waits(OrderWait::Database), OrderEnd::NoAnswer, OrderEnd::NotKnown] {
        let open = made(Some(Secret::new("Kestrel-Lagoon-7")), end, DomainLook::Here);
        assert!(has_id(&open, "workspace-newsite-made-password") && !has_id(&open, "workspace-newsite-open-admin"), "{end:?}");
    }
    let waits = made(Some(Secret::new("Kestrel-Lagoon-7")), OrderEnd::Done, DomainLook::NotFound);
    assert!(has_id(&waits, "workspace-newsite-domain") && !has_id(&waits, "workspace-newsite-open-admin"));
    let bare = made(Some(Secret::new("Kestrel-Lagoon-7")), OrderEnd::Done, DomainLook::NoCertificate);
    assert!(has_id(&bare, "workspace-newsite-connect") && has_id(&bare, "workspace-newsite-copy") && !has_id(&bare, "workspace-newsite-open-admin"));
    assert!(!has_id(&new, "workspace-newsite-connect"));
    assert!(!has_id(&bare, "workspace-newsite-not-copied"));
    let asked = made_with(Password::Asked, Some(Secret::new("Kestrel-Lagoon-7")), OrderEnd::Done, DomainLook::NoCertificate);
    assert!(has_id(&asked, "workspace-newsite-not-copied") && has_id(&asked, "workspace-newsite-made-password") && has_id(&asked, "workspace-newsite-connect"));
}

#[test]
fn the_card_of_a_site_that_was_made_here_leads_to_its_admin() {
    let _words = crate::l10n::in_english();
    let (stage, model) = (Stage::new("account:me"), model());
    let shown = pieces::column("", part(&model, &stage.facts(), &app(), &model.pages.list[0]));
    assert!(has_id(&shown, "workspace-page-open-admin") && has_id(&shown, "workspace-page-new-password"));
    let mut other = model.pages.list[0].clone();
    other.app = None;
    assert!(part(&model, &stage.facts(), &app(), &other).is_empty());
}
