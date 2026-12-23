//! The sheets of the Pages section on their own: the model, the facts of a stand-in world, and what is drawn from them.

use azworkspace_core::{pages_sample::sample_with_pages, words::Words};

use super::*;
use crate::{has_id, screen::Stage};

fn app() -> RefAny {
    RefAny::new(())
}

/// The sample with pages, and the owner who may change them.
fn world() -> (Workspace, Stage) {
    (sample_with_pages(), Stage::new("anna@example.org"))
}

fn id_of(model: &Workspace, name: &str) -> String {
    model.pages.list.iter().find(|p| p.name == name).map(|p| p.id.clone()).expect("a page")
}

/// The content of a sheet, for the state the form holds.
fn show(st: &PagesUi, model: &Workspace, stage: &Stage, which: &PageSheet) -> (&'static str, Dom) {
    sheet(st, model, &DeployUi::default(), &crate::ws_openfile::FileUi::default(), &crate::ws_connect::ConnectUi::default(), &stage.facts(), &app(), which)
}

#[test]
fn every_sheet_has_a_name_for_the_state_op_and_a_title() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world();
    let id = id_of(&model, "Company site");
    for (which, name_of, title) in [
        (PageSheet::Page { id: id.clone() }, "page", "azworkspace-pages-sheet-page"),
        (PageSheet::Add, "page-add", "azworkspace-pages-sheet-add"),
        (PageSheet::Rename { id: id.clone() }, "page-rename", "azworkspace-pages-sheet-rename"),
        (PageSheet::Address { id: id.clone() }, "page-address", "azworkspace-pages-sheet-address"),
        (PageSheet::Link { id: id.clone() }, "page-link", "azworkspace-pages-sheet-link"),
        (PageSheet::Versions { id: id.clone() }, "page-versions", "azworkspace-pages-sheet-versions"),
        (PageSheet::Remove { id }, "page-remove", "azworkspace-pages-sheet-remove"),
    ] {
        assert_eq!(name(&which), name_of);
        assert_eq!(show(&PagesUi::default(), &model, &stage, &which).0, title);
    }
}

#[test]
fn the_page_sheet_holds_the_card_and_a_close_button() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world();
    let (_, dom) = show(&PagesUi::default(), &model, &stage, &PageSheet::Page { id: id_of(&model, "Company site") });
    assert!(has_id(&dom, "workspace-page-detail"));
    assert!(has_id(&dom, "workspace-sheet-close"));
}

#[test]
fn the_form_of_a_new_page_offers_only_what_serves_a_page() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world();
    let (_, dom) = show(&PagesUi::default(), &model, &stage, &PageSheet::Add);
    for id in ["workspace-page-file", "workspace-page-name", "workspace-page-address-field", "workspace-page-save", "workspace-sheet-cancel"] {
        assert!(has_id(&dom, id), "{id}");
    }
    for id in ["workspace-page-draft-link", "workspace-page-draft-proxy", "workspace-page-link"] {
        assert!(!has_id(&dom, id), "nothing serves a Link page, and one way is no question: {id}");
    }
    // The form of a Link page waits for the page that opens it.
    let st = PagesUi { mode: PageMode::Link, ..PagesUi::default() };
    let (_, dom) = show(&st, &model, &stage, &PageSheet::Add);
    assert!(has_id(&dom, "workspace-page-link") && !has_id(&dom, "workspace-page-address-field"));
}

#[test]
fn the_form_of_a_new_proxy_page_has_an_address_the_machines_and_the_clear_text_sentence() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world();
    let mut st = PagesUi::default();
    st.mode = PageMode::Proxy;
    st.vms = vec![model.pages_vm_servers()[0].id.clone()];
    let (_, dom) = show(&st, &model, &stage, &PageSheet::Add);
    for id in ["workspace-page-address-field", "workspace-page-draft-vm-0", "workspace-page-draft-vm-2", "workspace-page-clear-text", "workspace-page-save"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-page-link"));
    st.vms.clear();
    let (_, dom) = show(&st, &model, &stage, &PageSheet::Add);
    assert!(!has_id(&dom, "workspace-page-clear-text"), "no machine ticked: nothing reads the page");
}

#[test]
fn a_refusal_is_shown_inside_the_form() {
    let _words = crate::l10n::in_english();
    let (model, mut stage) = world();
    stage.notice = Some(Words::new("azworkspace-pages-address-invalid").arg("name", "198.51.100.7"));
    let (_, dom) = show(&PagesUi::default(), &model, &stage, &PageSheet::Add);
    assert!(has_id(&dom, "workspace-sheet-notice"));
}

#[test]
fn the_small_forms_have_their_field_and_their_button() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world();
    let id = id_of(&model, "Company site");
    for (which, ids) in [
        (PageSheet::Rename { id: id.clone() }, vec!["workspace-page-name", "workspace-page-rename-go"]),
        (PageSheet::Address { id: id.clone() }, vec!["workspace-page-address-field", "workspace-page-address-go"]),
        (PageSheet::Link { id: id.clone() }, vec!["workspace-page-link", "workspace-page-link-go"]),
    ] {
        let (_, dom) = show(&PagesUi::default(), &model, &stage, &which);
        for id in ids {
            assert!(has_id(&dom, id), "{id}");
        }
        assert!(has_id(&dom, "workspace-sheet-cancel"));
    }
}

#[test]
fn the_versions_sheet_lists_every_version_newest_first_and_makes_the_others_live() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world();
    let (_, dom) = show(&PagesUi::default(), &model, &stage, &PageSheet::Versions { id: id_of(&model, "Company site") });
    for id in ["workspace-version-row-0", "workspace-version-row-3", "workspace-version-live-1", "workspace-version-live-3", "workspace-sheet-close"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-version-row-4"));
    assert!(!has_id(&dom, "workspace-version-live-0"), "the live version has no button to make it live");
}

#[test]
fn a_page_with_no_version_has_an_empty_versions_sheet_and_a_page_that_is_gone_says_so() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world();
    let (_, dom) = show(&PagesUi::default(), &model, &stage, &PageSheet::Versions { id: id_of(&model, "Handbook") });
    assert!(!has_id(&dom, "workspace-version-row-0"));
    let (_, dom) = show(&PagesUi::default(), &model, &stage, &PageSheet::Versions { id: "pag-gone".to_string() });
    assert!(!has_id(&dom, "workspace-sheet-close"));
}

#[test]
fn the_question_before_a_page_goes_names_it_and_has_a_red_button() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world();
    let (_, dom) = show(&PagesUi::default(), &model, &stage, &PageSheet::Remove { id: id_of(&model, "Press kit") });
    assert!(has_id(&dom, "workspace-page-remove-go"));
    assert!(!has_id(&dom, "workspace-page-remove-list"), "no server of a network has it, so there is only the list");
    assert!(has_id(&dom, "workspace-sheet-cancel"));
}
