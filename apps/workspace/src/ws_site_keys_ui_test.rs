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
    let owner = model.people.iter().find(|person| person.role == azworkspace_core::admin_model::Role::Owner).unwrap().id.clone();
    let site = crate::ws_site::sites(&model).remove(0);
    (model, Stage::new(&owner), site)
}

fn looked(host: &str, change: impl Fn(&mut Seen)) -> KeysUi {
    let mut st = KeysUi::default();
    let mut seen = SampleSite::new(Stage::NOW, false).deploy_keys("main", host).unwrap();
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
    for text in ["GitHub previews", "Previews", "74 days", "Version 44, 1f2e3d4c5b, 203.0.113.24", "Expired", "Never used"] {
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
fn a_row_says_who_made_the_key_and_a_stopped_one_asks_for_another() {
    let _words = crate::l10n::in_english();
    let (mut model, stage, site) = world();
    let app = RefAny::new(());
    model.people[0].account = Some("ac-here".to_string());
    model.access.left_accounts.push(azworkspace_core::access::model::LeftAccount { account: "ac-gone".to_string(), person: "person-90".to_string(), name: "Ben Example".to_string() });
    model.access.needed_keys.push(NeededKey { host: site.host.clone(), name: "Nightly".to_string(), may: "ask".to_string(), until: Stage::NOW + 20 * 86_400, was: String::new() });
    let made = |seen: &mut Seen| {
        (seen.keys[0].by, seen.keys[1].by, seen.keys[2].by) = ("ac-here".to_string(), "ac-gone".to_string(), "ac-other".to_string());
    };
    let dom = page(part(&looked(&site.host, made), &site, &model, &stage.facts(), &app));
    let said = said_on(&dom);
    for text in [format!("Created by {}", model.people[0].name), "Created by Ben Example, who has left".to_string(), "Created by somebody else".to_string(), "“Nightly” was revoked".to_string()] {
        assert!(said.contains(&text), "{text}: {said}");
    }
    assert_ids(&dom, &["workspace-site-key-renew-0", "workspace-site-key-enough-0"], &[]);
    // Its form has the same name, rights and end, and shows the key.
    let mut st = KeysUi::default();
    let _ = crate::ws_site_keys::update(&mut st, &model, &stage.facts(), 1, KeysAct::Renew(model.access.needed_keys[0].clone()));
    assert_eq!((st.form.name.as_str(), st.form.may, st.form.days, st.form.place), ("Nightly", May::Ask, 20, Place::Show));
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
    let backend = SampleSite::new(Stage::NOW, false);
    let wish = crate::ws_site_keys::Wish { name: "GitHub".to_string(), may: May::Preview, days: 90, by: String::new() };
    let _ = apply(&mut st, &site.host, run(&backend, None, "main", &site.host, KeysCall::Make { wish, into: None }));
    let dom = of(&st, KeySheet::Shown);
    assert_ids(&dom, &["workspace-site-key-shown", "workspace-site-key-copy", "workspace-sheet-close"], &[]);
    assert!(said_on(&dom).contains(&"5e".repeat(32)));
}
