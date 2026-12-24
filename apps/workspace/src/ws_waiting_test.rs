use azul_appkit::azlin_config::UpdatesSection;
use azworkspace_core::{
    account::{self, Account},
    key_store::MemoryKeyStore,
    networks_sample::sample_world,
    words::Words,
};

use super::*;
use crate::ws_login::Step;

/// The window of somebody with two networks of pages, on the Overview, and nothing open.
fn window() -> Manager {
    let mut m = Manager::for_test(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), UpdatesSection::default());
    let (workspace, machines) = sample_world();
    m.ws.workspace = workspace;
    m.ws.services.backends.pages = std::sync::Arc::new(machines);
    m.ws.onboarding_open = false;
    m.ws.open_section(Section::Overview);
    m
}

fn blog() -> Wish {
    Wish::Deploy("/home/anna/blog".to_string())
}

fn password() -> Sheet {
    Sheet::Password { address: "ben@example.org".to_string(), password: "Kestrel-Lagoon-7".to_string(), ended: None }
}

/// The act that an order for `folder` becomes.
fn opens(folder: &str) -> Due {
    Due::Act(Act::Deploy(DeployAct::Folder(folder.to_string())))
}

/// The password is shown once and kept nowhere: no order of another program takes its sheet away.
#[test]
fn an_order_waits_until_the_sheet_is_closed() {
    for wish in [blog(), Wish::Screen("servers".to_string()), Wish::Update("azwriter".to_string())] {
        let mut m = window();
        m.ws.sheet = password();
        add(&mut m.ws, wish);
        for when in [When::Asked, When::Later] {
            assert_eq!(take(&mut m, when), Due::Nothing);
        }
        assert_eq!((&m.ws.sheet, m.ws.section, m.ws.waiting.len()), (&password(), Section::Overview, 1));
        assert!(line(&m.ws).is_some(), "the sheet says what opens next");
        m.ws.close_sheet();
        assert_ne!(take(&mut m, When::Later), Due::Nothing);
        assert!(m.ws.waiting.is_empty() && line(&m.ws).is_none());
    }
}

#[test]
fn the_first_setup_and_an_install_are_not_left_for_an_order() {
    let mut m = window();
    add(&mut m.ws, blog());
    m.ws.onboarding_open = true;
    assert_eq!(take(&mut m, When::Asked), Due::Nothing);
    m.ws.onboarding_open = false;
    m.ws.flows.open(crate::ws_flow::Flow::Apps);
    assert_eq!(take(&mut m, When::Asked), Due::Nothing);
    m.ws.flows.hide();
    assert_eq!(take(&mut m, When::Asked), opens("/home/anna/blog"));
}

/// A mailbox is being made: its password comes with the answer, and its sheet is not laid over a form that has just opened.
#[test]
fn work_that_runs_goes_first_unless_somebody_asked_this_moment() {
    let mut m = window();
    add(&mut m.ws, blog());
    m.ws.running = 1;
    assert_eq!(take(&mut m, When::Later), Due::Nothing);
    assert_eq!(take(&mut m, When::Asked), opens("/home/anna/blog"));
}

#[test]
fn every_order_has_its_turn_and_the_same_one_waits_once() {
    let mut m = window();
    for wish in [blog(), Wish::Window, Wish::Deploy("/home/anna/shop ".to_string()), blog(), Wish::Screen("servers".to_string())] {
        add(&mut m.ws, wish);
    }
    assert_eq!(take(&mut m, When::Asked), opens("/home/anna/blog"));
    // the form of the first is open
    m.ws.sheet = Sheet::Deploy(DeploySheet::Into { folder: "/home/anna/blog".to_string() });
    assert_eq!(take(&mut m, When::Asked), Due::Nothing);
    m.ws.close_sheet();
    assert_eq!(take(&mut m, When::Later), opens("/home/anna/shop "));
    assert_eq!((take(&mut m, When::Later), m.ws.section), (Due::Shown, Section::Servers));
    assert_eq!(take(&mut m, When::Later), Due::Nothing);
    for nr in 0..100 {
        add(&mut m.ws, Wish::Screen(nr.to_string()));
    }
    assert_eq!(m.ws.waiting.len(), MOST);
}

/// "Roll out to 5 %" and "Run" of AzDrive.
#[test]
fn the_other_orders_of_a_folder_open_its_form_and_its_jobs() {
    let mut m = window();
    let folder = "/home/anna/blog".to_string();
    add(&mut m.ws, Wish::RollOut(folder.clone()));
    add(&mut m.ws, Wish::Jobs(folder.clone()));
    let roll_out = Act::Deploy(DeployAct::RollOutFolder(folder.clone()));
    assert_eq!(take(&mut m, When::Asked), Due::Act(roll_out.clone()));
    let jobs = Act::Ci(CiAct::Open(PathBuf::from(&folder)));
    assert_eq!((take(&mut m, When::Asked), m.ws.view()), (Due::Act(jobs.clone()), View::CiJobs));
    // the computer went to sleep meanwhile: each of them comes back
    assert_eq!([order_of(roll_out), order_of(jobs)], [Some(Wish::RollOut(folder.clone())), Some(Wish::Jobs(folder))]);
}

#[test]
fn the_line_names_the_folder_or_the_page() {
    let _words = crate::l10n::in_english();
    let mut m = window();
    for (wish, name) in [(blog(), "blog"), (Wish::Screen("servers".to_string()), "Servers"), (Wish::Update("azwriter".to_string()), "Updates")] {
        m.ws.waiting.clear();
        add(&mut m.ws, wish);
        let shown = format!("{:?}", line(&m.ws).expect("a line"));
        assert!(shown.contains(name), "{shown}");
    }
}

/// An account of this computer that belongs to the person with this number.
fn account_of_person(m: &mut Manager, nr: usize) -> Account {
    let store = MemoryKeyStore::default();
    let (made, _session) = account::create_with_session_now(&store, azul_appkit::update::unix_now(), account::SESSION_MAX_SECONDS).unwrap();
    m.ws.workspace.people[nr].account = Some(made.key_id.clone());
    made
}

fn sign_in(m: &mut Manager, account: &Account) {
    m.ws.login.required = true;
    m.ws.login.file = Some(account.file.clone());
    m.ws.login.step = Step::SignedIn(account.clone());
}

/// The computer slept while an order waited behind a sheet: it is there again for the same person, and for nobody else.
#[test]
fn an_order_outlives_a_sleep_for_the_account_that_sent_it() {
    let mut m = window();
    let (anna, ben) = (account_of_person(&mut m, 0), account_of_person(&mut m, 1));
    // it came before anybody was there, and Anna signs in
    m.ws.login.required = true;
    add(&mut m.ws, blog());
    assert_eq!((take(&mut m, When::Asked), m.ws.waiting.len()), (Due::Nothing, 1));
    sign_in(&mut m, &anna);
    m.ws.sheet = password();
    assert_eq!((take(&mut m, When::Asked), m.ws.waiting.len()), (Due::Nothing, 1));
    // the computer sleeps, and Ben is the next one
    m.ws.login.step = Step::Idle;
    m.ws.close_sheet();
    assert_eq!((take(&mut m, When::Asked), m.ws.waiting.len()), (Due::Nothing, 1));
    sign_in(&mut m, &ben);
    assert_eq!((take(&mut m, When::Asked), m.ws.waiting.len()), (Due::Nothing, 0), "the folder of Anna does not open for Ben");
    // it was taken as the computer went to sleep
    sign_in(&mut m, &anna);
    m.ws.login.step = Step::Idle;
    put_back(&mut m.ws, blog());
    sign_in(&mut m, &anna);
    assert_eq!(take(&mut m, When::Asked), opens("/home/anna/blog"));
}

/// The mailbox answers while the folder is looked at: its password stays, and the folder comes after it.
#[test]
fn a_password_that_came_during_the_look_stays() {
    let (mut m, folder) = (window(), "/home/anna/blog".to_string());
    let effects = ws_actions::reduce(&mut m.ws, Act::Deploy(DeployAct::NewPage(folder.clone())));
    let look = effects.into_iter().find_map(|effect| if let ws_actions::Effect::Job(job) = effect { Some(*job) } else { None }).expect("a look");
    m.ws.sheet = password();
    let answer = crate::ws_jobs::run(look, &m.ws.limits.clone());
    m.ws.one_less();
    let _next = crate::ws_jobs::settle(&mut m.ws, answer);
    assert_eq!((&m.ws.sheet, m.ws.waiting.len()), (&password(), 1));
    m.ws.close_sheet();
    assert_eq!(take(&mut m, When::Later), opens(&folder));
}

/// Pressed twice in AzDrive: one form.
#[test]
fn a_folder_whose_form_is_open_does_not_wait_too() {
    let mut m = window();
    let folder = "/home/anna/blog".to_string();
    m.ws.deploy_ui.new_page = Some(folder.clone());
    add(&mut m.ws, blog());
    m.ws.deploy_ui.new_page = None;
    for sheet in [Sheet::Deploy(DeploySheet::Into { folder: folder.clone() }), Sheet::Pages(PageSheet::AddFor { folder, address: None })] {
        m.ws.sheet = sheet;
        add(&mut m.ws, blog());
    }
    let page = m.ws.workspace.pages.list[0].id.clone();
    m.ws.sheet = Sheet::Deploy(DeploySheet::Deploy { page });
    m.ws.deploy_ui.drafts.path = "/home/anna/blog".to_string();
    add(&mut m.ws, blog());
    assert_eq!(m.ws.waiting, []);
    add(&mut m.ws, Wish::Deploy("/home/anna/shop".to_string()));
    assert_eq!(m.ws.waiting.len(), 1, "another folder is another order");
}

/// "web2 did not get it" is read before the next form opens; good news hold nothing up.
#[test]
fn bad_news_and_a_typed_token_are_not_wiped_out_by_what_waited() {
    let mut m = window();
    add(&mut m.ws, blog());
    m.ws.notice = Some(Words::new("azworkspace-file-no-servers"));
    assert_eq!(take(&mut m, When::Later), Due::Nothing);
    m.ws.notice = Some(Words::new("azworkspace-pages-done-deploy"));
    m.ws.zone_ui.open = Some("example.org".to_string());
    assert_eq!(take(&mut m, When::Asked), Due::Nothing);
    m.ws.zone_ui.open = None;
    assert_eq!(take(&mut m, When::Later), opens("/home/anna/blog"));
}

/// Without a web server the folder is an open point of the Overview, and its form opens as soon as there is one, but not over another page.
#[test]
fn a_folder_waits_for_a_web_server_and_then_goes_on() {
    let mut m = window();
    m.ws.open_section(Section::Settings);
    let networks = m.ws.workspace.networks.clone();
    for network in &mut m.ws.workspace.networks.list {
        network.members.clear();
    }
    add(&mut m.ws, blog());
    let Due::Act(act) = take(&mut m, When::Asked) else { panic!("nothing is open") };
    crate::ws_e2e::press(&mut m.ws, act);
    assert_eq!((m.ws.section, m.ws.waiting.len(), m.ws.workspace.sent.len(), m.ws.notice.is_none()), (Section::Overview, 0, 1, true));
    assert_eq!(take(&mut m, When::Later), Due::Nothing);
    m.ws.workspace.networks = networks;
    m.ws.open_section(Section::Mail);
    assert_eq!(take(&mut m, When::Later), Due::Nothing, "somebody works on another page");
    m.ws.open_section(Section::Overview);
    let Due::Act(act) = take(&mut m, When::Later) else { panic!("it goes on") };
    assert_eq!(act, Act::Half(HalfAct::PutOnline("/home/anna/blog".to_string())));
    let effects = ws_actions::reduce(&mut m.ws, act);
    assert!(effects.contains(&ws_actions::Effect::Save) && m.ws.workspace.sent.is_empty() && m.ws.section == Section::Pages);
}
