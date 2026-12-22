use azworkspace_core::networks_sample::sample_world;

use super::*;
use crate::{
    has_id,
    screen::Stage,
    ws_site_backend::{SampleSite, SiteBackend},
    ws_site_keys::{apply, run, KeysAnswer, KeysCall},
};

fn world() -> (Workspace, Stage, Site) {
    let model = sample_world().0;
    let owner = model.people.iter().find(|person| person.role == azworkspace_core::admin_model::Role::Owner).unwrap().address();
    let site = crate::ws_site::sites(&model).remove(0);
    (model, Stage::new(&owner), site)
}

fn looked(host: &str, change: impl Fn(&mut Seen)) -> KeysUi {
    let mut st = KeysUi::default();
    let mut seen = SampleSite::new(Stage::NOW, false, None).deploy_keys("main", host).unwrap();
    change(&mut seen);
    let _ = apply(&mut st, host, KeysAnswer { done: None, seen: Ok(seen) });
    st
}

fn page(doms: Vec<Dom>) -> Dom {
    pieces::column("", doms)
}

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(text) = dom.root.node_type.get_text().into_option() {
        out.push(text.as_str().to_string());
    }
    for child in dom.children.as_slice() {
        texts(child, out);
    }
}

fn said_on(dom: &Dom) -> String {
    let mut all = Vec::new();
    texts(dom, &mut all);
    all.join("\n")
}

fn assert_ids(dom: &Dom, present: &[&str], absent: &[&str]) {
    for id in present {
        assert!(has_id(dom, id), "{id} is on the page");
    }
    for id in absent {
        assert!(!has_id(dom, id), "{id} is not on the page");
    }
}

#[test]
fn each_key_is_a_row_with_its_stop_and_an_ended_one_says_so() {
    let _words = crate::l10n::in_english();
    let (model, stage, site) = world();
    let app = RefAny::new(());
    let dom = page(part(&looked(&site.host, |_| {}), &site, &model, &stage.facts(), &app));
    assert_ids(&dom, &["workspace-site-key-new", "workspace-site-key-0", "workspace-site-key-stop-2"], &["workspace-site-keys-missed", "workspace-site-keys-none"]);
    let said = said_on(&dom);
    for text in ["GitHub previews", "Previews", "74 days", "Version 44, 1f2e3d4c5b, 203.0.113.24", "Ended", "Never used"] {
        assert!(said.contains(text), "{text}: {said}");
    }
    let empty = |seen: &mut Seen| {
        seen.keys.clear();
        seen.missed.push("web2".to_string());
    };
    let dom = page(part(&looked(&site.host, empty), &site, &model, &stage.facts(), &app));
    assert_ids(&dom, &["workspace-site-keys-none", "workspace-site-keys-missed"], &["workspace-site-key-0"]);
    assert!(said_on(&dom).contains("web2"));
}

#[test]
fn a_version_that_waits_shows_what_is_new_and_all_of_it_when_a_server_is_silent() {
    let _words = crate::l10n::in_english();
    let (model, stage, site) = world();
    let app = RefAny::new(());
    let rows = |change: &dyn Fn(&mut Seen)| page(waiting(&looked(&site.host, change), &site.host, &model, &stage.facts(), &app));
    let dom = rows(&|_| {});
    assert_ids(&dom, &["workspace-site-waits-0", "workspace-site-let-0", "workspace-site-asks-0"], &[]);
    let said = said_on(&dom);
    assert!(said.contains("v43") && said.contains("api.example.net") && !said.contains("host shop.example.net"), "{said}");
    let said = said_on(&rows(&|seen| seen.missed.push("web2".to_string())));
    assert!(said.contains("host shop.example.net") && said.contains("api.example.net"), "{said}");
    // Nobody says yes to what is not known.
    let dom = rows(&|seen| (seen.waiting[0].new, seen.waiting[0].all) = (Err("they differ".to_string()), Err("they differ".to_string())));
    assert_ids(&dom, &["workspace-site-waits-0"], &["workspace-site-let-0"]);
    assert!(said_on(&dom).contains("they differ"));
    assert_ids(&rows(&|seen| seen.waiting.clear()), &[], &["workspace-site-waits"]);
}

#[test]
fn the_sheet_asks_for_a_repository_only_for_a_store_and_shows_a_key_whole() {
    let _words = crate::l10n::in_english();
    let (_, stage, site) = world();
    let app = RefAny::new(());
    let mut st = KeysUi::default();
    let of = |st: &KeysUi, one: KeySheet| sheet(st, &stage.facts(), &app, one).1;
    assert_ids(&of(&st, KeySheet::New), &["workspace-site-key-repository", "workspace-site-key-secret", "workspace-sheet-cancel", "workspace-site-key-make"], &[]);
    st.form.place = Place::Show;
    assert_ids(&of(&st, KeySheet::New), &["workspace-site-key-name"], &["workspace-site-key-repository", "workspace-site-key-secret"]);
    let backend = SampleSite::new(Stage::NOW, false, None);
    let wish = crate::ws_site_keys::Wish { name: "GitHub".to_string(), may: May::Preview, days: 90 };
    let _ = apply(&mut st, &site.host, run(&backend, None, "main", &site.host, KeysCall::Make { wish, into: None }));
    let dom = of(&st, KeySheet::Shown);
    assert_ids(&dom, &["workspace-site-key-shown", "workspace-site-key-copy", "workspace-sheet-close"], &[]);
    assert!(said_on(&dom).contains(&"5e".repeat(32)));
}
