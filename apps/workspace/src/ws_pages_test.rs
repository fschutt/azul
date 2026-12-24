//! The pages screen on its own: no window, only the model, the facts of a stand-in world and the commands it answers with.

use azworkspace_core::{groups::day_of, pages_sample::sample_with_pages};

use super::*;
use crate::screen::Stage;

const LINK: &str = "https://view.example.org/s/9f3a1c#k=2222222222222222222222222222222222222222222222222222222222222222";

/// The sample with pages, and the owner who may change them.
fn world() -> (Workspace, Stage) {
    (sample_with_pages(), Stage::new("anna@example.org"))
}

fn page(model: &Workspace, name: &str) -> String {
    model.pages.list.iter().find(|p| p.name == name).map(|p| p.id.clone()).expect("a page")
}

fn vm(model: &Workspace, name: &str) -> String {
    model.pages_vm_servers().iter().find(|s| s.name == name).map(|s| s.id.clone()).expect("a Pages VM")
}

/// What the commands are, in the order they came.
fn shape(cmds: &[Cmd]) -> Vec<&'static str> {
    cmds.iter()
        .map(|cmd| match cmd {
            Cmd::Open(_) => "open",
            Cmd::Close => "close",
            Cmd::Notice(None) => "quiet",
            Cmd::Notice(Some(_)) => "notice",
            Cmd::Save => "save",
            Cmd::Copy(_) | Cmd::CopySecret(_) => "copy",
            Cmd::Log(..) => "log",
            Cmd::Notify(_) => "notify",
            Cmd::Unfocus => "unfocus",
            Cmd::Out(Out::KeepShare { .. }) => "keep-share",
            Cmd::Out(Out::AddServer(_)) => "add-server",
            Cmd::Out(Out::OpenServer(_)) => "open-server",
            Cmd::Out(Out::Deploy { .. }) => "deploy",
        })
        .collect()
}

/// The key of the words of the first notice.
fn said(cmds: &[Cmd]) -> Option<&str> {
    cmds.iter().find_map(|cmd| match cmd {
        Cmd::Notice(Some(words)) => Some(words.key.as_str()),
        _ => None,
    })
}

/// What the key store is asked for: the page, and whether a part goes in (else what it kept is forgotten).
fn kept(cmds: &[Cmd]) -> Vec<(String, bool)> {
    cmds.iter()
        .filter_map(|cmd| match cmd {
            Cmd::Out(Out::KeepShare { page, part }) => Some((page.clone(), part.is_some())),
            _ => None,
        })
        .collect()
}

/// The texts put on the clipboard.
fn copied(cmds: &[Cmd]) -> Vec<&str> {
    cmds.iter()
        .filter_map(|cmd| match cmd {
            Cmd::Copy(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// Opens a sheet the way a press does (the form is emptied or filled in), and hands the sheet back.
fn open(st: &mut PagesUi, model: &mut Workspace, stage: &Stage, sheet: PageSheet) -> PageSheet {
    let _opened = update(st, model, &stage.facts(), None, PagesAct::Sheet(sheet.clone()));
    sheet
}

// ---- what is open, who acts ----

#[test]
fn the_page_shown_is_the_one_chosen_and_else_the_first() {
    let (mut model, _stage) = world();
    let (first, second) = (page(&model, "Company site"), page(&model, "Documentation"));
    let mut st = PagesUi::default();
    assert_eq!(open_page(&st, &model), Some(first.clone()));
    st.page = Some(second.clone());
    assert_eq!(open_page(&st, &model), Some(second));
    st.page = Some("pag-gone".to_string());
    assert_eq!(open_page(&st, &model), Some(first), "a page that is gone is not shown");
    model.pages.list.clear();
    assert_eq!(open_page(&st, &model), None);
}

#[test]
fn a_press_on_a_page_opens_it_and_on_a_phone_as_a_sheet() {
    let (mut model, mut stage) = world();
    let id = page(&model, "Documentation");
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::OpenPage(id.clone()));
    assert!(cmds.is_empty());
    assert_eq!(st.page, Some(id.clone()));
    stage.phone = true;
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::OpenPage(id.clone()));
    assert!(matches!(cmds.as_slice(), [Cmd::Open(PageSheet::Page { id: shown })] if *shown == id));
}

#[test]
fn a_sheet_leads_back_to_the_page_only_on_a_phone_whose_pages_tab_is_shown() {
    let (model, mut stage) = world();
    let st = PagesUi::default();
    let first = open_page(&st, &model);
    assert!(first.is_some());
    assert_eq!(page_behind(&stage.facts(), &st, &model), None);
    stage.phone = true;
    assert_eq!(page_behind(&stage.facts(), &st, &model), first);
    let mut facts = stage.facts();
    facts.shown = false;
    assert_eq!(page_behind(&facts, &st, &model), None);
}

#[test]
fn the_name_of_a_page_is_its_name_and_a_page_that_is_gone_is_its_id() {
    let (model, _stage) = world();
    let id = page(&model, "Company site");
    assert_eq!(page_name(&model, &id), "Company site");
    assert_eq!(page_name(&model, "pag-gone"), "pag-gone");
}

#[test]
fn a_person_who_may_not_change_the_pages_is_told_by_the_model_and_nothing_changes() {
    let (mut model, mut stage) = world();
    stage.actor = "clara@example.org".to_string();
    let id = page(&model, "Company site");
    let before = model.clone();
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::RemovePage(id));
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-not-allowed"));
    assert_eq!(model, before);
}

// ---- the sheets and the form ----

#[test]
fn a_sheet_opens_with_its_form_empty_or_with_what_it_is_about() {
    let (mut model, stage) = world();
    let mut st = PagesUi::default();
    st.drafts.set(PageField::File, "left over");
    st.drafts.set(PageField::Name, "left over");
    st.drafts.set(PageField::Address, "left over");
    st.mode = PageMode::Proxy;
    st.vms = vec!["vm".to_string()];
    st.networks = vec!["net".to_string()];
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::Sheet(PageSheet::Add));
    assert_eq!(shape(&cmds), ["unfocus", "quiet", "open"]);
    assert!(matches!(cmds.last(), Some(Cmd::Open(PageSheet::Add))));
    assert_eq!(st.drafts, PagesDrafts::default());
    assert_eq!((st.mode, st.vms.len(), st.networks.len()), (PageMode::Proxy, 0, 0));
    let id = page(&model, "Company site");
    open(&mut st, &mut model, &stage, PageSheet::Rename { id: id.clone() });
    assert_eq!(st.drafts.name, "Company site");
    open(&mut st, &mut model, &stage, PageSheet::Address { id });
    assert_eq!((st.drafts.name.as_str(), st.drafts.address.as_str()), ("", "www.example.org"));
}

#[test]
fn opening_a_sheet_lets_go_of_a_link_that_was_typed_before() {
    let (mut model, stage) = world();
    let mut st = PagesUi::default();
    st.drafts.link = LINK.to_string();
    open(&mut st, &mut model, &stage, PageSheet::Add);
    assert!(st.drafts.link.is_empty());
}

#[test]
fn the_form_of_a_new_page_holds_its_mode_and_its_ticks() {
    let (mut model, stage) = world();
    let mut st = PagesUi::default();
    let mut press = |st: &mut PagesUi, act: PagesAct| update(st, &mut model, &stage.facts(), None, act);
    assert!(press(&mut st, PagesAct::DraftMode(PageMode::Proxy)).is_empty());
    assert_eq!(st.mode, PageMode::Proxy);
    press(&mut st, PagesAct::DraftVm("a".to_string()));
    press(&mut st, PagesAct::DraftVm("b".to_string()));
    press(&mut st, PagesAct::DraftVm("a".to_string()));
    assert_eq!(st.vms, vec!["b".to_string()]);
    press(&mut st, PagesAct::DraftNetwork("n".to_string()));
    assert_eq!(st.networks, vec!["n".to_string()]);
    press(&mut st, PagesAct::DraftNetwork("n".to_string()));
    assert!(st.networks.is_empty());
}

#[test]
fn the_texts_of_the_forms_are_read_and_written_by_field_and_a_pasted_link_never_prints() {
    let mut drafts = PagesDrafts::default();
    for (field, text) in [(PageField::File, "Site.sdt"), (PageField::Name, "Site"), (PageField::Address, "www.example.org"), (PageField::Link, LINK)] {
        drafts.set(field, text);
        assert_eq!(drafts.get(field), text);
    }
    let printed = format!("{drafts:?}");
    assert!(printed.contains("Site.sdt"), "{printed}");
    assert!(!printed.contains("2222") && !printed.contains("view.example.org"), "{printed}");
}

// ---- adding a page ----

#[test]
fn a_link_page_is_added_with_its_link_and_the_part_that_opens_it_goes_to_the_key_store() {
    let (mut model, stage) = world();
    let mut st = PagesUi::default();
    let sheet = open(&mut st, &mut model, &stage, PageSheet::Add);
    st.drafts.file = "Report.sdt".to_string();
    st.drafts.link = LINK.to_string();
    st.mode = PageMode::Link;
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::SavePage);
    assert_eq!(shape(&cmds), ["quiet", "save", "keep-share", "close"]);
    let id = page(&model, "Report");
    assert_eq!(st.page, Some(id.clone()));
    let link = model.page(&id).and_then(|p| p.link.clone()).expect("the link");
    assert_eq!((link.tail.as_str(), link.store.as_str()), ("2222", "view.example.org"));
    assert_eq!(kept(&cmds), vec![(id, true)]);
    assert!(st.drafts.link.is_empty() && st.drafts.file.is_empty());
    let saved = serde_json::to_string(&model).expect("saved");
    assert!(!saved.contains("2222222222222222"), "no digit of the key is in the workspace");
}

#[test]
fn a_proxy_page_is_added_with_its_address_and_machines() {
    let (mut model, stage) = world();
    let mut st = PagesUi::default();
    let sheet = open(&mut st, &mut model, &stage, PageSheet::Add);
    st.drafts.file = "Shop.sdt".to_string();
    st.drafts.name = "Shop".to_string();
    update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::DraftMode(PageMode::Proxy));
    st.drafts.address = "shop.example.org".to_string();
    let (first, second) = (vm(&model, "Pages VM 1"), vm(&model, "Pages VM 2"));
    for id in [&first, &second, &second] {
        update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::DraftVm(id.clone()));
    }
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::SavePage);
    let id = page(&model, "Shop");
    let added = model.page(&id).expect("the page");
    assert_eq!((added.address.as_str(), added.vms.clone()), ("shop.example.org", vec![first]));
    assert!(kept(&cmds).is_empty(), "a Proxy page has no link to keep");
    assert!(shape(&cmds).contains(&"save"));
    assert!(matches!(cmds.last(), Some(Cmd::Close)));
    assert!(st.vms.is_empty(), "the form is empty again");
    assert_eq!(st.page, Some(id));
}

#[test]
fn a_page_for_a_folder_has_its_name_and_its_first_version_is_deployed_next() {
    let (mut model, stage) = world();
    let mut st = PagesUi::default();
    let folder = "/home/anna/Company site".to_string();
    let sheet = open(&mut st, &mut model, &stage, PageSheet::AddFor { folder: folder.clone(), address: Some("www.kestrel.test".to_string()) });
    assert_eq!((st.drafts.name.as_str(), st.drafts.address.as_str(), st.mode), ("Company site", "www.kestrel.test", PageMode::Proxy));
    // another page has the name already: it is said, and nothing is added
    let before = model.clone();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::Enter);
    assert_eq!((said(&cmds), &model), (Some("azworkspace-pages-name-exists"), &before));
    st.drafts.name = "Blog".to_string();
    // the deploy that follows needs an address
    st.drafts.address = " ".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::Enter);
    assert_eq!((said(&cmds), &model), (Some("azworkspace-pages-address-empty"), &before));
    st.drafts.address = "blog.example.org".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::Enter);
    let id = page(&model, "Blog");
    assert_eq!(model.page(&id).map(|page| page.address.as_str()), Some("blog.example.org"));
    assert!(shape(&cmds).contains(&"save"));
    assert!(matches!(cmds.last(), Some(Cmd::Out(Out::Deploy { page, folder: from })) if *page == id && *from == folder));
}

#[test]
fn the_file_of_a_page_for_a_folder_is_a_name_that_no_other_page_has() {
    let (mut model, _stage) = world();
    model.pages.list[0].file = "Blog.sdt".to_string();
    model.pages.list[1].file = "blog-2.sdt".to_string();
    assert_eq!(free_file(&model, "blog"), "blog-3.sdt");
    assert_eq!(free_file(&model, "shop"), "shop.sdt");
    assert_eq!(free_file(&model, "..a/b"), "ab.sdt");
    assert_eq!(free_file(&model, ""), "site.sdt");
}

#[test]
fn a_form_that_is_refused_adds_nothing_at_all_and_keeps_what_was_typed() {
    let (mut model, stage) = world();
    let mut st = PagesUi::default();
    let sheet = open(&mut st, &mut model, &stage, PageSheet::Add);
    st.drafts.file = "Shop.sdt".to_string();
    update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::DraftMode(PageMode::Proxy));
    st.drafts.address = "198.51.100.7".to_string();
    let before = model.clone();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::SavePage);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-address-invalid"));
    assert_eq!(model, before, "not even the page itself: the form is all or nothing");
    assert_eq!(st.drafts.file, "Shop.sdt");
}

#[test]
fn a_link_that_is_refused_in_the_form_is_cleared_and_adds_nothing() {
    let (mut model, stage) = world();
    let mut st = PagesUi::default();
    let sheet = open(&mut st, &mut model, &stage, PageSheet::Add);
    st.drafts.file = "Report.sdt".to_string();
    st.drafts.link = "http://view.example.org/s/1".to_string();
    st.mode = PageMode::Link;
    let before = model.clone();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::SavePage);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-link-not-https"));
    assert!(st.drafts.link.is_empty(), "the text of a link does not stay");
    assert_eq!(model, before);
}

#[test]
fn the_form_without_a_file_says_so() {
    let (mut model, stage) = world();
    let mut st = PagesUi::default();
    let sheet = open(&mut st, &mut model, &stage, PageSheet::Add);
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::SavePage);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-file-empty"));
}

#[test]
fn on_a_phone_a_page_that_was_added_is_shown_as_a_sheet() {
    let (mut model, mut stage) = world();
    stage.phone = true;
    let mut st = PagesUi::default();
    let sheet = open(&mut st, &mut model, &stage, PageSheet::Add);
    st.drafts.file = "Report.sdt".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::SavePage);
    let id = page(&model, "Report");
    assert!(matches!(cmds.last(), Some(Cmd::Open(PageSheet::Page { id: shown })) if *shown == id));
}

#[test]
fn a_save_without_its_sheet_does_nothing() {
    let (mut model, stage) = world();
    let before = model.clone();
    let mut st = PagesUi::default();
    st.drafts.file = "Report.sdt".to_string();
    for act in [PagesAct::SavePage, PagesAct::SaveName, PagesAct::SaveAddress, PagesAct::SaveLink, PagesAct::Enter] {
        let cmds = update(&mut st, &mut model, &stage.facts(), None, act);
        assert!(cmds.is_empty());
    }
    assert_eq!(model, before);
}

#[test]
fn enter_in_a_field_presses_the_button_of_the_sheet() {
    let (mut model, stage) = world();
    let mut st = PagesUi::default();
    let sheet = open(&mut st, &mut model, &stage, PageSheet::Add);
    st.drafts.file = "Report.sdt".to_string();
    update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::Enter);
    assert!(model.pages.list.iter().any(|p| p.name == "Report"));
    let id = page(&model, "Company site");
    let sheet = open(&mut st, &mut model, &stage, PageSheet::Rename { id: id.clone() });
    st.drafts.name = "Our site".to_string();
    update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::Enter);
    assert_eq!(page(&model, "Our site"), id);
}

// ---- the name, the address, the link ----

#[test]
fn a_page_is_renamed_and_a_name_that_is_taken_is_refused_inside_the_sheet() {
    let (mut model, stage) = world();
    let id = page(&model, "Company site");
    let mut st = PagesUi::default();
    let sheet = open(&mut st, &mut model, &stage, PageSheet::Rename { id: id.clone() });
    st.drafts.name = "Documentation".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::SaveName);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-name-exists"));
    st.drafts.name = "Our site".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::SaveName);
    assert_eq!(shape(&cmds), ["quiet", "save", "close"]);
    assert_eq!(model.page(&id).map(|p| p.name.as_str()), Some("Our site"));
}

#[test]
fn an_address_is_saved_or_refused_in_the_words_of_the_model() {
    let (mut model, stage) = world();
    let id = page(&model, "Company site");
    let mut st = PagesUi::default();
    let sheet = open(&mut st, &mut model, &stage, PageSheet::Address { id: id.clone() });
    st.drafts.address = "docs.example.org".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::SaveAddress);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-address-exists"));
    st.drafts.address = "Site.Example.org".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::SaveAddress);
    assert_eq!(shape(&cmds), ["quiet", "save", "close"]);
    assert_eq!(model.page(&id).map(|p| p.address.as_str()), Some("site.example.org"));
}

#[test]
fn a_link_is_read_the_part_that_opens_the_page_goes_to_the_key_store_and_the_text_is_cleared() {
    let (mut model, stage) = world();
    let id = page(&model, "Handbook");
    let mut st = PagesUi::default();
    let sheet = open(&mut st, &mut model, &stage, PageSheet::Link { id: id.clone() });
    st.drafts.link = LINK.to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::SaveLink);
    assert_eq!(shape(&cmds), ["quiet", "save", "keep-share", "close"]);
    assert_eq!(kept(&cmds), vec![(id.clone(), true)]);
    assert!(st.drafts.link.is_empty());
    assert!(model.page(&id).is_some_and(|p| p.link.is_some()));
}

#[test]
fn a_link_that_is_refused_is_cleared_too_and_nothing_goes_to_the_key_store() {
    let (mut model, stage) = world();
    let id = page(&model, "Handbook");
    let mut st = PagesUi::default();
    let sheet = open(&mut st, &mut model, &stage, PageSheet::Link { id: id.clone() });
    st.drafts.link = "https://view.example.org/s/1#k=abc".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::SaveLink);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-link-key"));
    assert!(st.drafts.link.is_empty());
    assert!(model.page(&id).is_some_and(|p| p.link.is_none()));
}

#[test]
fn leaving_a_sheet_goes_back_to_the_page_on_a_phone_only_and_lets_go_of_the_typed_link() {
    let (mut model, mut stage) = world();
    let mut st = PagesUi::default();
    st.drafts.link = LINK.to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::Back(Some("pag-1".to_string())));
    assert_eq!(shape(&cmds), ["close"]);
    assert!(st.drafts.link.is_empty());
    stage.phone = true;
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::Back(Some("pag-1".to_string())));
    assert!(matches!(cmds.as_slice(), [Cmd::Open(PageSheet::Page { id })] if id == "pag-1"));
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::Back(None));
    assert_eq!(shape(&cmds), ["close"]);
}

#[test]
fn a_phone_goes_back_to_the_page_after_a_sheet() {
    let (mut model, mut stage) = world();
    stage.phone = true;
    let id = page(&model, "Company site");
    let mut st = PagesUi::default();
    update(&mut st, &mut model, &stage.facts(), None, PagesAct::OpenPage(id.clone()));
    let sheet = open(&mut st, &mut model, &stage, PageSheet::Address { id: id.clone() });
    st.drafts.address = "site.example.org".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), PagesAct::SaveAddress);
    assert!(matches!(cmds.last(), Some(Cmd::Open(PageSheet::Page { id: shown })) if *shown == id));
    let behind = page_behind(&stage.facts(), &st, &model);
    assert_eq!(behind, Some(id.clone()));
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::Back(behind));
    assert!(matches!(cmds.as_slice(), [Cmd::Open(PageSheet::Page { id: shown })] if *shown == id));
}

// ---- the mode, the machines ----

#[test]
fn a_proxy_page_that_becomes_a_link_page_loses_its_address_and_machines_and_says_so() {
    let (mut model, stage) = world();
    let id = page(&model, "Company site");
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::Mode { page: id.clone(), mode: PageMode::Link });
    assert_eq!(shape(&cmds), ["notice", "save"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-mode-cleared-proxy"));
    let changed = model.page(&id).expect("the page");
    assert!(changed.address.is_empty() && changed.vms.is_empty() && changed.mode == PageMode::Link);
    assert!(kept(&cmds).is_empty(), "no link to forget: it had none");
}

#[test]
fn a_link_page_that_becomes_a_proxy_page_has_the_key_store_forget_its_link() {
    let (mut model, stage) = world();
    let id = page(&model, "Product launch");
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::Mode { page: id.clone(), mode: PageMode::Proxy });
    assert_eq!(shape(&cmds), ["notice", "save", "keep-share"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-mode-cleared-link"));
    assert_eq!(kept(&cmds), vec![(id.clone(), false)]);
    assert!(model.page(&id).is_some_and(|p| p.link.is_none()));
}

#[test]
fn a_mode_that_is_refused_forgets_nothing() {
    let (mut model, mut stage) = world();
    stage.actor = "clara@example.org".to_string();
    let id = page(&model, "Product launch");
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::Mode { page: id.clone(), mode: PageMode::Proxy });
    assert_eq!(shape(&cmds), ["notice"]);
    assert!(model.page(&id).is_some_and(|p| p.link.is_some()));
}

#[test]
fn a_switch_puts_a_vm_to_a_page_and_takes_it_away() {
    let (mut model, stage) = world();
    let (id, third) = (page(&model, "Company site"), vm(&model, "Pages VM 3"));
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::Vm { page: id.clone(), vm: third.clone(), on: true });
    assert_eq!(shape(&cmds), ["quiet", "save"]);
    assert!(model.page(&id).is_some_and(|p| p.vms.contains(&third)));
    update(&mut st, &mut model, &stage.facts(), None, PagesAct::Vm { page: id.clone(), vm: third.clone(), on: false });
    assert!(model.page(&id).is_some_and(|p| !p.vms.contains(&third)));
}

#[test]
fn a_link_page_takes_no_vm_and_the_notice_says_so() {
    let (mut model, stage) = world();
    let (id, first) = (page(&model, "Product launch"), vm(&model, "Pages VM 1"));
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::Vm { page: id, vm: first, on: true });
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-vm-needs-proxy"));
}

#[test]
fn the_button_that_adds_a_vm_asks_for_the_form_of_a_server_for_a_pages_vm() {
    let (mut model, stage) = world();
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::AddVm);
    assert_eq!(shape(&cmds), ["add-server"]);
    assert!(matches!(cmds.as_slice(), [Cmd::Out(Out::AddServer(ServerRole::Pages))]));
}

#[test]
fn a_member_cannot_ask_for_the_form_of_a_pages_vm_and_a_full_list_says_so() {
    let (mut model, mut stage) = world();
    let mut st = PagesUi::default();
    stage.actor = "clara@example.org".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::AddVm);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-not-allowed"));
    stage.actor = "anna@example.org".to_string();
    stage.limits.servers = model.servers.len();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::AddVm);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-limit-servers"));
}

#[test]
fn a_vm_is_shown_where_the_servers_are_looked_after() {
    let (mut model, stage) = world();
    let id = vm(&model, "Pages VM 2");
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::OpenVm(id.clone()));
    assert_eq!(shape(&cmds), ["open-server"]);
    assert!(matches!(cmds.as_slice(), [Cmd::Out(Out::OpenServer(shown))] if *shown == id));
}

// ---- the link, pausing, versions, removing ----

#[test]
fn the_link_of_a_page_is_taken_out_and_the_key_store_forgets_it() {
    let (mut model, stage) = world();
    let id = page(&model, "Product launch");
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::ClearLink(id.clone()));
    assert_eq!(shape(&cmds), ["quiet", "save", "keep-share"]);
    assert_eq!(kept(&cmds), vec![(id.clone(), false)]);
    assert!(model.page(&id).is_some_and(|p| p.link.is_none()));
}

#[test]
fn rolling_back_goes_one_version_back_and_the_last_one_says_there_is_no_older() {
    let (mut model, stage) = world();
    let id = page(&model, "Product launch");
    let mut st = PagesUi::default();
    assert_eq!(model.page(&id).and_then(|p| p.live.clone()).as_deref(), Some("v2"));
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::RollBack(id.clone()));
    assert_eq!(shape(&cmds), ["quiet", "save"]);
    assert_eq!(model.page(&id).and_then(|p| p.live.clone()).as_deref(), Some("v1"));
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::RollBack(id));
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-no-older"));
}

#[test]
fn a_version_is_made_live_by_its_label() {
    let (mut model, stage) = world();
    let id = page(&model, "Company site");
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::SetLive { page: id.clone(), label: "v2".to_string() });
    assert_eq!(shape(&cmds), ["quiet", "save"]);
    assert_eq!(model.page(&id).and_then(|p| p.live.clone()).as_deref(), Some("v2"));
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::SetLive { page: id, label: "v9".to_string() });
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-version-unknown"));
}

#[test]
fn a_page_is_removed_the_sheet_closes_and_the_key_store_forgets_its_link() {
    let (mut model, stage) = world();
    let id = page(&model, "Old campaign");
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&PageSheet::Remove { id: id.clone() }), PagesAct::RemovePage(id.clone()));
    assert_eq!(shape(&cmds), ["quiet", "save", "keep-share", "close"]);
    assert_eq!(kept(&cmds), vec![(id.clone(), false)]);
    assert!(model.page(&id).is_none());
}

#[test]
fn the_dns_lines_of_a_proxy_page_are_copied_as_zone_lines() {
    let (mut model, stage) = world();
    let id = page(&model, "Company site");
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::CopyLines(id));
    assert_eq!(shape(&cmds), ["copy"]);
    let text = copied(&cmds)[0];
    assert!(text.contains("www.example.org 300 IN A 198.51.100.31"), "{text}");
    assert!(text.contains("198.51.100.32"));
}

#[test]
fn the_dns_lines_of_a_page_that_has_none_say_why() {
    let (mut model, stage) = world();
    let id = page(&model, "Product launch");
    let mut st = PagesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, PagesAct::CopyLines(id));
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-address-needs-proxy"));
}

// ---- the lines to look at ----

#[test]
fn the_pages_that_need_a_look_are_lines_and_a_paused_page_is_not() {
    let (model, _stage) = world();
    let found = lines(&model, day_of(Stage::NOW));
    let names: Vec<&str> = found.iter().map(|l| l.source.as_str()).collect();
    assert_eq!(names, vec!["Documentation", "Press kit", "Handbook"], "a certificate soon, a VM that does not answer, no link");
    assert!(found.iter().all(|l| matches!(l.place, Place::Page(_))));
    assert_eq!(found.iter().find(|l| l.source == "Press kit").map(|l| l.level), Some(Level::Fail));
}

#[test]
fn a_workspace_without_pages_has_no_page_lines() {
    let (mut model, _stage) = world();
    model.pages.list.clear();
    assert!(lines(&model, day_of(Stage::NOW)).is_empty());
}
