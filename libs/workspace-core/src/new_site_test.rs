use super::*;
use crate::{
    fleet::FleetBackend,
    fleet_fake::FakeFleet,
    limits::Limits,
    pages_backend::PagesBackend,
    pages_backend_fake::{FakePages, SAMPLE_PASSWORD},
};

fn world(limits: &Limits) -> (Workspace, Id) {
    let mut workspace = Workspace::made_by("me");
    let c = PagesCtx { actor: "account:me", today: 1, limits };
    workspace.take_over(&c, None, &FakeFleet::new().import("/x").unwrap(), 1).unwrap();
    let id = workspace.networks.list[0].id.clone();
    (workspace, id)
}

fn form(network: &str) -> NewSite {
    NewSite { files: SiteFiles::Fetched, title: "Mein \"Laden\"".to_string(), address: "Shop.Example.org".to_string(), admin: "ada".to_string(), email: "ada@example.org".to_string(), language: "de_DE_formal".to_string(), network: network.to_string(), data: SiteData::New("mysql://wp@db.example.org/wp".to_string()) }
}

#[test]
fn a_new_site_is_a_plan_and_then_a_page_that_knows_its_admin() {
    let limits = Limits::default();
    let (mut workspace, network) = world(&limits);
    let c = PagesCtx { actor: "account:me", today: 1, limits: &limits };
    let form = form(&network);
    let plan = workspace.plan_new_site(&c, &form).unwrap();
    assert_eq!((plan.host.as_str(), plan.network.as_str(), plan.database.url.as_str()), ("shop.example.org", "mesh", "mysql://wp@db.example.org/wp"));
    assert!(workspace.pages.list.is_empty(), "a plan changes nothing");
    let made = FakePages::new(1).make_site(&plan, &MakeSecrets { database: Secret::new("geheim") }, &|_| {}).unwrap();
    assert_eq!((made.end, made.password, made.domain), (OrderEnd::Done, Secret::new(SAMPLE_PASSWORD), DomainLook::Here));
    let NotedSite { id, database } = workspace.note_new_site(&c, &plan, &form, &made.file, made.binding).unwrap();
    assert!(database == DatabaseNote::Noted && workspace.has_database("shop.example.org"));
    let page = workspace.page(&id).unwrap();
    assert_eq!((page.name.as_str(), page.address.as_str(), page.app.as_ref().unwrap().admin.as_str()), ("Mein \"Laden\"", "shop.example.org", "ada"));
    let saved = serde_json::to_string(&workspace).unwrap();
    assert!(!saved.contains(SAMPLE_PASSWORD), "the workspace keeps no password");
    assert_eq!(workspace.plan_new_site(&c, &form).unwrap_err().key, "azworkspace-pages-address-exists");
    let again = workspace.plan_password(&c, &id, "ada").unwrap();
    assert_eq!(again.args(), ["site", "password", "shop.example.org", "ada", "--network", "mesh", "--json"]);
}

#[test]
fn only_a_site_that_is_set_up_is_open_and_only_one_that_was_there_has_no_new_password() {
    let all = [OrderEnd::Done, OrderEnd::WasThere, OrderEnd::Runs, OrderEnd::Waits(OrderWait::Database), OrderEnd::Waits(OrderWait::Server), OrderEnd::Waits(OrderWait::Answer), OrderEnd::NoAnswer, OrderEnd::NotKnown];
    assert_eq!(all.map(OrderEnd::is_open), [true, true, false, false, false, false, false, false]);
    assert_eq!(all.map(OrderEnd::password_holds), [true, false, true, true, true, true, true, true]);
}

#[test]
fn no_password_is_in_an_argument_or_in_the_values() {
    let limits = Limits::default();
    let (workspace, network) = world(&limits);
    let c = PagesCtx { actor: "account:me", today: 1, limits: &limits };
    let plan = workspace.plan_new_site(&c, &form(&network)).unwrap();
    let value: serde_json::Value = serde_json::from_str(&plan.setup_json()).unwrap();
    assert_eq!((value["title"].as_str(), value["database"].as_str(), value["language"].as_str(), value.get("password")), (Some("Mein \"Laden\""), Some("outside"), Some("de_DE_formal"), None));
    let [secret, bind, check] = plan.database_args();
    assert_eq!(secret, ["set", "--site", "shop.example.org", "--secret", "DB_PASSWORD", "--network", "mesh"]);
    assert!(bind.windows(2).any(|two| two == ["--url", "mysql://wp@db.example.org/wp"]) && check.contains(&"check".to_string()));
    assert_eq!(plan.init_args("/s/shop")[..4], ["template", "init", "wordpress", "/s/shop"]);
    assert!(plan.init_args("/s/shop").ends_with(&["outside".to_string(), "--download".to_string()]));
    assert_eq!(plan.setup_args("/s/setup.json"), ["site", "setup", "shop.example.org", "/s/setup.json", "--json", "--network", "mesh"]);
    assert_eq!(plan.live_args(7), ["deploy", "--percent", "100", "--site", "shop.example.org", "--version", "7", "--setup-later", "--network", "mesh"]);
}

#[test]
fn a_field_that_is_wrong_is_said() {
    let limits = Limits::default();
    let (workspace, network) = world(&limits);
    let c = PagesCtx { actor: "account:me", today: 1, limits: &limits };
    let key = |change: &dyn Fn(&mut NewSite)| {
        let mut one = form(&network);
        change(&mut one);
        workspace.plan_new_site(&c, &one).unwrap_err().key
    };
    assert_eq!(key(&|form| form.address = "no name".to_string()), "azworkspace-pages-address-invalid");
    for name in ["", "ada lovelace", "ada\"", "ädä", "a;b"] {
        assert_eq!(key(&|form| form.admin = name.to_string()), "azworkspace-newsite-admin-invalid", "{name}");
    }
    for mail in ["", "ada", "ada@", "@example.org", "ada@example", "a b@example.org"] {
        assert_eq!(key(&|form| form.email = mail.to_string()), "azworkspace-newsite-email-invalid", "{mail}");
    }
    assert_eq!(key(&|form| form.network = "net-99".to_string()), "azworkspace-file-no-servers");
    assert_eq!(key(&|form| form.data = SiteData::New("libsql://db.example.org".to_string())), "azworkspace-databases-site-needs");
    assert_eq!(key(&|form| form.data = SiteData::New("mysql://wp:geheim@db.example.org/wp".to_string())), "azworkspace-databases-address-secret");
    // somebody whom the workspace does not know, as everywhere
    assert_eq!(workspace.plan_new_site(&PagesCtx { actor: "nobody@example.org", ..c }, &form(&network)).unwrap_err().key, "azworkspace-model-unknown");
}

#[test]
fn a_database_of_the_list_goes_to_one_site() {
    let limits = Limits::default();
    let (mut workspace, network) = world(&limits);
    let c = PagesCtx { actor: "account:me", today: 1, limits: &limits };
    let database = workspace.add_database(&c, "Shop", "mysql://wp@db.example.org/wp").unwrap().id;
    assert_eq!(workspace.free_databases(AppKind::WordPress, "blog.example.org").count(), 1);
    let known = NewSite { data: SiteData::Known(database.clone()), ..form(&network) };
    let plan = workspace.plan_new_site(&c, &known).unwrap();
    assert_eq!(plan.database.url, "mysql://wp@db.example.org/wp");
    assert_eq!(workspace.note_new_site(&c, &plan, &known, &PageFile { path: "/s/shop.example.org.sdt".to_string(), version: 1, ..PageFile::default() }, SiteBinding::OfTheForm).unwrap().database, DatabaseNote::Noted);
    assert!(workspace.has_database("shop.example.org") && workspace.databases.list.len() == 1);
    assert_eq!((workspace.free_databases(AppKind::WordPress, "blog.example.org").count(), workspace.free_databases(AppKind::WordPress, "Shop.example.org ").count()), (0, 1));
    let other = NewSite { address: "blog.example.org".to_string(), ..known };
    assert_eq!(workspace.plan_new_site(&c, &other).unwrap_err().key, "azworkspace-newsite-database-used");
}

#[test]
fn the_name_of_the_admin_comes_from_the_address() {
    for (mail, name) in [("Ada.L@example.org", "ada.l"), ("", "admin"), ("ä@example.org", "admin"), ("a+b@example.org", "ab")] {
        assert_eq!(admin_of(mail), name);
        assert!(read_admin(&admin_of(mail)).is_ok());
    }
}

#[test]
fn a_site_from_a_folder_is_planned_with_it_and_its_first_step_has_its_own_words() {
    let limits = Limits::default();
    let (workspace, network) = world(&limits);
    let c = PagesCtx { actor: "account:me", today: 1, limits: &limits };
    let own = SiteFiles::Folder("/home/ada/shop ".to_string());
    let plan = workspace.plan_new_site(&c, &NewSite { files: own.clone(), ..form(&network) }).unwrap();
    assert_eq!(plan.files, own);
    let words = |files: &SiteFiles| MakeStep::ALL.map(|step| step.words(files).key);
    let (fetched, folder) = (words(&SiteFiles::Fetched), words(&own));
    assert_ne!(fetched[0], folder[0]);
    assert_eq!(fetched[1..], folder[1..]);
}

#[test]
fn the_values_that_the_form_does_not_ask_for_stay_as_the_folder_has_them() {
    let limits = Limits::default();
    let (workspace, network) = world(&limits);
    let c = PagesCtx { actor: "account:me", today: 1, limits: &limits };
    let plan = workspace.plan_new_site(&c, &form(&network)).unwrap();
    let read = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
    let over = read(&plan.setup_json_over(br#"{"title": "Old", "public": false, "plugins": ["a/a.php"]}"#).unwrap());
    let mut wanted = read(&plan.setup_json());
    assert!(wanted["title"] != "Old" && wanted["database"] == "outside");
    wanted["public"] = false.into();
    wanted["plugins"] = serde_json::json!(["a/a.php"]);
    assert_eq!(over, wanted);
    assert_eq!(plan.setup_json_over(b"[1]"), None);
}
