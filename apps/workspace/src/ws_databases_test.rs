//! The databases screen on its own: no window, only the model, the facts of a stand-in world and the commands it answers with.

use azworkspace_core::admin_model::sample;

use super::*;
use crate::screen::Stage;

/// The sample workspace, and its owner as the person who acts.
fn world() -> (Workspace, Stage) {
    let model = sample();
    let owner = model.people.first().map(|p| p.id.clone()).unwrap_or_default();
    (model, Stage::new(&owner))
}

/// A person of the sample who may not look after the servers.
fn member(model: &Workspace) -> String {
    model.people.get(1).map(|p| p.id.clone()).unwrap_or_default()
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
            Cmd::Copy(_) => "copy",
            Cmd::Log(..) => "log",
            Cmd::Notify(_) => "notify",
            Cmd::Unfocus => "unfocus",
            Cmd::Out(Out::Job { .. }) => "job",
        })
        .collect()
}

fn said(cmds: &[Cmd]) -> Option<&str> {
    cmds.iter().find_map(|cmd| match cmd {
        Cmd::Notice(Some(words)) => Some(words.key.as_str()),
        _ => None,
    })
}

fn typed(name: &str, address: &str) -> DatabasesUi {
    let mut st = DatabasesUi::default();
    st.drafts.set(DatabaseField::Name, name);
    st.drafts.set(DatabaseField::Server, address);
    st
}

#[test]
fn a_person_who_may_not_change_the_databases_gets_words_and_no_sheet() {
    let (mut model, mut stage) = world();
    stage.actor = member(&model);
    let mut st = DatabasesUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DatabasesAct::Sheet(DatabaseSheet::Add));
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-databases-not-allowed"));
}

#[test]
fn a_sheet_opens_with_an_empty_form_and_the_cursor_nowhere() {
    let (mut model, stage) = world();
    let mut st = typed("left over", "mysql://left:over@left.example.net/over");
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DatabasesAct::Sheet(DatabaseSheet::Add));
    assert_eq!(shape(&cmds), ["unfocus", "quiet", "job", "open"], "the servers are asked for their websites");
    assert_eq!((&st.drafts, &st.sites, st.advanced), (&DatabasesDrafts::default(), &Sites::Asked, Advanced::Hidden));
    // a second form does not ask while the first answer is on its way
    assert_eq!(shape(&update(&mut st, &mut model, &stage.facts(), None, DatabasesAct::Sheet(DatabaseSheet::Add))), ["unfocus", "quiet", "open"]);
}

#[test]
fn the_form_adds_a_database_saves_and_closes() {
    let (mut model, stage) = world();
    let mut st = typed("Blog", "mysql://blog@db.example.net:3306/blog");
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&DatabaseSheet::Add), DatabasesAct::Add);
    assert_eq!(shape(&cmds), ["save", "close", "quiet"]);
    assert_eq!(model.databases.list.len(), 1);
    assert_eq!(model.databases.list[0].name, "Blog");
    assert_eq!(st, DatabasesUi::default(), "the form is empty for the next one");
}

#[test]
fn a_refusal_stays_in_the_sheet_with_what_was_typed() {
    let (mut model, stage) = world();
    let postgres = "postgres://blog:hunter2@db.example.net/blog";
    let mut st = typed("Blog", postgres);
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&DatabaseSheet::Add), DatabasesAct::Add);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-databases-no-postgres"));
    assert!(model.databases.list.is_empty());
    assert_eq!((st.drafts.get(DatabaseField::Name), st.drafts.get(DatabaseField::Server)), ("Blog", postgres));
    st.clear_secret();
    assert!(st.drafts.get(DatabaseField::Server).is_empty(), "its password does not outlive the form");
}

#[test]
fn enter_adds_only_while_the_form_lies_open() {
    let (mut model, stage) = world();
    let mut st = typed("Blog", "mysql://blog@db.example.net/blog");
    assert!(update(&mut st, &mut model, &stage.facts(), None, DatabasesAct::Enter).is_empty());
    let remove = DatabaseSheet::Remove { id: "db-0".to_string() };
    assert!(update(&mut st, &mut model, &stage.facts(), Some(&remove), DatabasesAct::Enter).is_empty());
    assert!(model.databases.list.is_empty());
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&DatabaseSheet::Add), DatabasesAct::Enter);
    assert_eq!(shape(&cmds), ["save", "close", "quiet"]);
    assert_eq!(model.databases.list.len(), 1);
}

#[test]
fn a_database_is_removed_after_the_question_and_an_unknown_one_is_words() {
    let (mut model, stage) = world();
    let mut st = typed("Blog", "mysql://blog@db.example.net/blog");
    let _added = update(&mut st, &mut model, &stage.facts(), Some(&DatabaseSheet::Add), DatabasesAct::Add);
    let id = model.databases.list[0].id.clone();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DatabasesAct::Sheet(DatabaseSheet::Remove { id: id.clone() }));
    assert_eq!(shape(&cmds), ["unfocus", "quiet", "open"]);
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DatabasesAct::Remove("db-9".to_string()));
    assert_eq!((shape(&cmds), said(&cmds)), (vec!["notice"], Some("azworkspace-model-unknown")));
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DatabasesAct::Remove(id));
    assert_eq!(shape(&cmds), ["quiet", "save", "close"]);
    assert!(model.databases.list.is_empty());
}

#[test]
fn a_sheet_is_left_with_close_and_every_sheet_has_a_name() {
    let (mut model, stage) = world();
    let mut st = DatabasesUi::default();
    assert_eq!(shape(&update(&mut st, &mut model, &stage.facts(), Some(&DatabaseSheet::Add), DatabasesAct::Back)), ["close"]);
    assert_eq!(name(&DatabaseSheet::Add), "database-add");
    assert_eq!(name(&DatabaseSheet::Remove { id: "db-0".to_string() }), "database-remove");
}

#[test]
fn a_typed_text_goes_to_its_own_draft() {
    let mut drafts = DatabasesDrafts::default();
    drafts.set(DatabaseField::Name, "Blog");
    drafts.set(DatabaseField::Server, "db.example.net");
    drafts.set(DatabaseField::User, "blog");
    assert_eq!([DatabaseField::Name, DatabaseField::Server, DatabaseField::Port, DatabaseField::User].map(|field| drafts.get(field)), ["Blog", "db.example.net", "", "blog"]);
    // a whole address in the field of the server fills them all, also the kind and the password
    drafts.set(DatabaseField::Server, "libsql://notes-example.turso.io?authToken=abc");
    assert_eq!((drafts.connection.engine, drafts.get(DatabaseField::Server), drafts.get(DatabaseField::User), drafts.get(DatabaseField::SecretValue)), (Engine::LibSql, "notes-example.turso.io", "", "abc"));
}

fn site(host: &str, need: SiteNeed, kinds: &[Engine]) -> SiteUse {
    SiteUse { host: host.to_string(), need, kinds: SiteKinds::Only(kinds.to_vec()) }
}

#[test]
fn a_website_that_cannot_use_the_kind_is_grey_with_the_reason() {
    let (mut model, stage) = world();
    let mut st = typed("", "libsql://notes-example.turso.io");
    st.sites = Sites::Said(vec![site("shop.example.org", SiteNeed::Writes, &[Engine::MySql]), site("notes.example.org", SiteNeed::Reads, &Engine::OFFERED), site("plain.example.org", SiteNeed::NotSaid, &[])]);
    let held = |st: &DatabasesUi, model: &Workspace, engine: Engine, own: Option<&str>| {
        let lines = st.lines(model, engine, own);
        ["shop.example.org", "notes.example.org", "plain.example.org"].map(|host| lines.iter().find(|line| line.host == host).unwrap().held.as_ref().map(|words| words.key.clone()))
    };
    let (needs, none, taken) = (Some("azworkspace-databases-site-needs".to_string()), Some("azworkspace-databases-site-uses-none".to_string()), Some("azworkspace-databases-site-has-one".to_string()));
    assert_eq!(held(&st, &model, Engine::LibSql, None), [needs, None, none.clone()]);
    assert_eq!(held(&st, &model, Engine::MySql, None), [None, None, none.clone()]);
    // the button says it too, and another kind lets go of a website that cannot use it
    st.drafts.bind_host = "shop.example.org".to_string();
    assert_eq!(said(&update(&mut st, &mut model, &stage.facts(), Some(&DatabaseSheet::Add), DatabasesAct::Add)), Some("azworkspace-databases-site-needs"));
    let _quiet = update(&mut st, &mut model, &stage.facts(), Some(&DatabaseSheet::Add), DatabasesAct::Kind(Engine::MySql));
    assert_eq!(st.host(), "shop.example.org");
    let _quiet = update(&mut st, &mut model, &stage.facts(), Some(&DatabaseSheet::Add), DatabasesAct::Kind(Engine::LibSql));
    assert_eq!((st.host().as_str(), st.drafts.get(DatabaseField::Server)), ("", "notes-example.turso.io"));
    // it gets its name by itself, and what it is connected to is not offered to the next new one
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&DatabaseSheet::Add), DatabasesAct::Add);
    assert_eq!((shape(&cmds), model.databases.list[0].name.as_str()), (vec!["save", "close", "quiet"], "notes-example"));
    let id = model.databases.list[0].id.clone();
    model.bind_site(&ctx(&stage.facts()), &id, "notes.example.org", "main", DbAccess::ReadOnly).unwrap();
    assert_eq!(held(&st, &model, Engine::MySql, None), [None, taken, none.clone()]);
    assert_eq!(held(&st, &model, Engine::MySql, Some("db-9")), [None, None, none], "a website moves from one database to another");
}

#[test]
fn the_template_of_an_app_tells_while_its_servers_say_nothing() {
    let (mut model, _stage) = world();
    let page = model.pages.list.iter_mut().find(|page| page.mode == PageMode::Proxy && valid_site_host(&page.address)).expect("the sample has a website");
    page.app = Some(azworkspace_core::new_site::PageApp { kind: azworkspace_core::new_site::AppKind::WordPress, admin: "ada".to_string() });
    let host = page.address.to_ascii_lowercase();
    let held = |st: &DatabasesUi, engine: Engine| st.lines(&model, engine, None).into_iter().find(|line| line.host == host).unwrap().held;
    let mut st = DatabasesUi::default();
    let why = held(&st, Engine::LibSql).expect("a reason");
    assert_eq!((why.key.as_str(), why.get("what"), why.get("kinds")), ("azworkspace-databases-site-needs", Some("WordPress"), Some("MySQL / MariaDB")));
    assert_eq!(held(&st, Engine::MySql), None);
    // what is on the servers counts more than the template
    st.sites = Sites::Said(vec![site(&host, SiteNeed::Writes, &Engine::OFFERED)]);
    assert_eq!(held(&st, Engine::LibSql), None);
}

#[test]
fn a_change_that_went_through_names_the_network_that_said_nothing() {
    let (mut model, stage) = world();
    let mut st = DatabasesUi::default();
    for (what, all, silent, missed) in [
        (What::Bind, "azworkspace-databases-done-bind", "azworkspace-databases-bind-silent", "azworkspace-databases-bind-partial-silent"),
        (What::SetSecret, "azworkspace-databases-done-secret", "azworkspace-databases-secret-silent", "azworkspace-databases-secret-partial-silent"),
    ] {
        let answer = Answer::new(what, "shop.example.org".to_string(), None);
        let cmds = apply(&mut st, &mut model, &stage.facts(), answer.clone());
        assert_eq!(said(&cmds), Some(all));
        let both = Answer { silent: vec!["old".to_string()], missed: vec!["web2".to_string()], ..answer.clone() };
        assert_eq!(said(&apply(&mut st, &mut model, &stage.facts(), both)), Some(missed));
        let cmds = apply(&mut st, &mut model, &stage.facts(), Answer { silent: vec!["old".to_string()], ..answer });
        assert_eq!(said(&cmds), Some(silent));
        assert!(cmds.iter().any(|cmd| matches!(cmd, Cmd::Notice(Some(words)) if words.to_string().contains("old"))));
    }
    let taken = |missed: &[&str], silent: &[&str]| {
        let names = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
        all_took(DbDelivery { done: names(&["web1"]), missed: names(missed), silent: names(silent) })
    };
    assert_eq!(taken(&[], &["old"]), Ok(vec!["old".to_string()]));
    assert!(matches!(taken(&["web2"], &["old"]), Err(DatabasesError::Refused(words)) if words.key == "azworkspace-databases-missed"));
}
