use azul_appkit::azlin_config::UpdatesSection;
use azworkspace_core::{networks_sample::sample_world, words::Words};

use super::*;
use crate::ws_deploy::DeploySheet;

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
    m.install_open = true;
    assert_eq!(take(&mut m, When::Asked), Due::Nothing);
    m.install_open = false;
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

#[test]
fn the_line_names_the_folder_or_the_page() {
    let _words = crate::l10n::in_english();
    let mut m = window();
    for (wish, name) in [(blog(), "blog"), (Wish::Screen("servers".to_string()), "Servers"), (Wish::Update("azwriter".to_string()), "Updates")] {
        m.ws.waiting = vec![wish];
        let shown = format!("{:?}", line(&m.ws).expect("a line"));
        assert!(shown.contains(name), "{shown}");
    }
}

/// The computer slept while the order waited: it is there again after the sign-in.
#[test]
fn an_order_outlives_a_sleep() {
    let mut m = window();
    m.ws.login.required = true;
    assert!(m.ws.login.shown());
    put_back(&mut m.ws, Act::Deploy(DeployAct::Folder("/home/anna/blog".to_string())));
    assert_eq!((m.ws.waiting.clone(), take(&mut m, When::Asked)), (vec![blog()], Due::Nothing));
}

/// No server, no right: the words are said where the person is, and the order is over.
#[test]
fn an_order_that_cannot_be_done_leaves_the_page_where_it_is() {
    let mut m = window();
    m.ws.open_section(Section::Settings);
    for network in &mut m.ws.workspace.networks.list {
        network.members.clear();
    }
    add(&mut m.ws, blog());
    let Due::Act(act) = take(&mut m, When::Asked) else { panic!("nothing is open") };
    crate::ws_e2e::press(&mut m.ws, act);
    assert_eq!((m.ws.section, m.ws.waiting.len(), &m.ws.sheet), (Section::Settings, 0, &Sheet::None));
    assert_eq!(m.ws.notice, Some(Words::new("azworkspace-file-no-servers")));
}
