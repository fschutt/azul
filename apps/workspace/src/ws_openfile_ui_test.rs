use azworkspace_core::{fleet::FleetBackend, fleet_fake::FakeFleet, page_file::PageSource, pages::{PageMode, PagesCtx}, pages_backend::PagesBackend};

use super::*;
use crate::{has_id, screen::Stage, ws_fleet::FleetUi};

fn app() -> RefAny {
    RefAny::new(0u8)
}

fn model() -> Workspace {
    let mut model = Workspace::made_by("me");
    let limits = azworkspace_core::limits::Limits::default();
    let c = PagesCtx { actor: "account:me", today: 1, limits: &limits };
    model.take_over(&c, None, &FakeFleet::new().import("/x").unwrap(), 1).unwrap();
    let id = model.add_page(&c, "Site", "site.sdt", PageMode::Proxy).unwrap().id;
    model.pages.list.iter_mut().find(|p| p.id == id).unwrap().source = Some(PageSource { path: "/a/site.sdt".to_string(), ..PageSource::default() });
    model
}

#[test]
fn the_sheet_has_the_facts_the_needs_and_every_server() {
    let _words = crate::l10n::in_english();
    let stage = Stage::new("account:me");
    let model = model();
    let file = azworkspace_core::pages_backend_fake::FakePages::new(1).read_file("/a/wordpress.sdt").unwrap();
    let st = FileUi { file: Some(file), network: Some(model.networks.list[0].id.clone()), ..FileUi::default() };
    let (_, dom) = sheet(&st, &model, &FleetUi::default(), &stage.facts(), &app());
    for id in ["workspace-file-path", "workspace-file-version", "workspace-file-publisher", "workspace-file-size", "workspace-file-runner", "workspace-file-database", "workspace-file-server-0", "workspace-file-server-1", "workspace-file-push"] {
        assert!(has_id(&dom, id), "{id}");
    }
}

#[test]
fn the_card_says_when_the_file_changed_and_when_it_is_gone() {
    let _words = crate::l10n::in_english();
    let stage = Stage::new("account:me");
    let model = model();
    let page = &model.pages.list[0];
    let shown = |disk: OnDisk| {
        let st = FileUi { disk: [(page.id.clone(), disk)].into(), ..FileUi::default() };
        pieces::column("", part(&st, &model, &stage.facts(), &app(), page))
    };
    assert!(has_id(&shown(OnDisk::Changed), "workspace-page-file-again"));
    assert!(has_id(&shown(OnDisk::Gone), "workspace-page-file-find"));
    assert!(!has_id(&shown(OnDisk::Same), "workspace-page-file-again"));
}

#[test]
fn a_publisher_is_four_groups_of_four() {
    assert_eq!(publisher_words("4b3b8ada7d365bab9353a7945e0497c5"), "4b3b 8ada 7d36 5bab");
    assert_eq!(publisher_words(""), "");
}
