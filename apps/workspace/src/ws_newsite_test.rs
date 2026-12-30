//! "New site" with the stand-in machines, without a window.

use std::sync::Arc;

use azul::dom::CopyRefusal;
use azworkspace_core::{fleet::FleetBackend, fleet_fake::FakeFleet, pages_backend_fake::{FakePages, SAMPLE_PASSWORD}};

use super::*;
use crate::screen::Stage;

/// An owner with the network `mesh` of two servers, a form with a database, and the stand-in of the pages.
fn world() -> (Stage, Workspace, NewUi, Arc<FakePages>) {
    let pages = Arc::new(FakePages::new(Stage::NOW));
    let mut stage = Stage::new("account:me");
    stage.backends.pages = pages.clone();
    let mut model = Workspace::made_by("me");
    let limits = azworkspace_core::limits::Limits::default();
    let c = PagesCtx { actor: "account:me", today: 1, limits: &limits };
    model.take_over(&c, None, &FakeFleet::new().import("/x").unwrap(), 1).unwrap();
    let st = NewUi { db_address: "mysql://wp@db.example.org/wp".to_string(), db_password: Some(Secret::new("Kestrel-Lagoon-7")), ..NewUi::default() };
    (stage, model, st, pages)
}

/// What the presses left: the words that were said, the sheet, the clipboard, the log.
#[derive(Default)]
struct Seen {
    said: Option<String>,
    sheet: Option<NewSheet>,
    copied: Vec<String>,
    log: Vec<Words>,
    from: Vec<(Id, String)>,
    steps: usize,
}

fn press(stage: &Stage, st: &mut NewUi, model: &mut Workspace, seen: &mut Seen, act: NewAct) {
    let mut cmds = update(st, model, &stage.facts(), seen.sheet.as_ref(), act);
    while !cmds.is_empty() {
        let mut next = Vec::new();
        for cmd in cmds {
            match cmd {
                Cmd::Notice(words) => seen.said = words.map(|words| words.key),
                Cmd::Open(sheet) => seen.sheet = Some(sheet),
                Cmd::Close => {
                    seen.sheet = None;
                    st.closed();
                }
                Cmd::CopySecret(text) => seen.copied.push(text.to_string()),
                Cmd::Log(_, words) => seen.log.push(words),
                Cmd::Out(Out::From { page, folder }) => seen.from.push((page, folder)),
                Cmd::Out(Out::Job { job, .. }) => {
                    let mut heard = Vec::new();
                    let answer = run(job, &mut |answer| heard.push(answer));
                    seen.steps += heard.len();
                    for one in heard {
                        next.extend(apply(st, model, &stage.facts(), one));
                    }
                    next.extend(apply(st, model, &stage.facts(), answer));
                }
                _ => {}
            }
        }
        cmds = next;
    }
}

#[test]
fn a_site_is_made_from_an_address_and_its_password_is_gone_with_the_sheet() {
    let (stage, mut model, mut st, _) = world();
    let mut seen = Seen::default();
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Open);
    assert_eq!((seen.sheet.as_ref(), st.admin.as_str(), st.network.is_some(), st.language.is_empty()), (Some(&NewSheet::Form), "admin", true, false));
    st.set(NewField::Title, "Mein Laden");
    st.set(NewField::Address, "shop.example.org");
    st.set(NewField::Email, "ada@example.org");
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Make);
    assert_eq!((seen.sheet.as_ref(), seen.steps), (Some(&NewSheet::Made), 4), "{:?}", seen.said);
    let made = st.made.clone().unwrap();
    assert_eq!((made.host.as_str(), made.admin_url.as_str()), ("shop.example.org", "https://shop.example.org/wp-admin/"));
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Copy);
    assert_eq!(seen.copied, [SAMPLE_PASSWORD]);
    assert!(!format!("{:?}{st:?}", seen.log).contains(SAMPLE_PASSWORD), "neither the log nor a debug text has it");
    assert!(model.has_database("shop.example.org") && st.db_password.is_none());
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Close);
    assert!(st.made.is_none() && st.title.is_empty());
    let page = &model.pages.list[0];
    assert_eq!((page.name.as_str(), page.app.as_ref().unwrap().admin.as_str()), ("Mein Laden", "admin"));
}

/// "Connect domain" closes the sheet that shows the password once. Somebody who has not copied it is told first.
#[test]
fn connect_does_not_take_a_password_away_that_nobody_copied() {
    let made = |stage: &Stage, model: &mut Workspace, st: &mut NewUi, seen: &mut Seen, host: &str| {
        press(stage, st, model, seen, NewAct::Open);
        st.set(NewField::Address, host);
        st.set(NewField::Email, "ada@example.org");
        st.set(NewField::DbAddress, "mysql://wp@db.example.org/wp");
        st.set(NewField::DbPassword, "Kestrel-Lagoon-7");
        press(stage, st, model, seen, NewAct::Make);
        assert_eq!(seen.sheet, Some(NewSheet::Made), "{:?}", seen.said);
        st.made.as_ref().and_then(|made| made.page.clone()).unwrap()
    };
    // the domain has no certificate, so the sheet offers "Connect domain" beside the password
    let (stage, mut model, mut st, _) = world();
    let mut seen = Seen::default();
    let page = made(&stage, &mut model, &mut st, &mut seen, "bare.example.org");
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Connect(page.clone()));
    assert_eq!((seen.sheet.as_ref(), st.password), (Some(&NewSheet::Made), Password::Asked), "the password is still there");
    assert!(st.made.as_ref().is_some_and(|made| made.password.is_some()));
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Copy);
    assert_eq!((seen.copied.len(), st.password), (1, Password::Copying));
    // a clipboard that did not take it: the sheet stays at the next press, and says that the password goes with it
    st.copy_answered(CopyAnswer::Refused(CopyRefusal::System));
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Connect(page.clone()));
    assert_eq!((seen.sheet.as_ref(), st.password), (Some(&NewSheet::Made), Password::Asked), "it is not copied");
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Copy);
    st.copy_answered(CopyAnswer::Accepted);
    assert_eq!((seen.copied.len(), st.password), (2, Password::Copied));
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Connect(page));
    assert_eq!((seen.sheet.as_ref(), st.password), (None, Password::OnTheSheet), "it is copied: the sheet may go");

    // the second press is the answer of somebody who does not want it
    let (stage, mut model, mut st, _) = world();
    let mut seen = Seen::default();
    let page = made(&stage, &mut model, &mut st, &mut seen, "bare.example.org");
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Connect(page.clone()));
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Connect(page));
    assert!(seen.sheet.is_none() && st.made.is_none() && seen.copied.is_empty());
}

#[test]
fn a_database_needs_its_password_and_one_with_a_site_in_it_is_taken_as_it_is() {
    let (stage, mut model, mut st, pages) = world();
    let mut seen = Seen::default();
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Open);
    st.set(NewField::Address, "shop.example.org");
    st.set(NewField::Email, "ada@example.org");
    assert_eq!(st.data, Some(Pick::New), "the list has none");
    st.set(NewField::DbAddress, "mysql://wp@db.example.org/old");
    st.set(NewField::DbPassword, "");
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Make);
    assert_eq!((seen.said.as_deref(), st.making), (Some("azworkspace-databases-secret-value-empty"), false));
    assert!(pages.calls().is_empty());
    st.set(NewField::DbPassword, "Kestrel-Lagoon-7");
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Make);
    assert_eq!(seen.steps, 4);
    assert!(st.made.as_ref().is_some_and(|made| made.password.is_none() && matches!(made.what, Ordered::Site(OrderEnd::WasThere, _))), "no password was made for a site that was there");
    assert!(model.has_database("shop.example.org") && st.db_password.is_none());
    assert!(!serde_json::to_string(&model).unwrap().contains("Kestrel"));
}

/// Two windows on one home folder. While one makes a site, the other removes no account: at every step its turn is taken. And while the other
/// is at a removal, no site is begun, and what was typed stays.
#[test]
fn no_account_is_removed_while_another_window_makes_a_site() {
    let home = azul_storage::testing::TempDir::new("newsite-two-windows");
    let other_window = || account_remove::turn(home.path(), Duration::ZERO);
    let (stage, model, mut st, pages) = world();
    let _open = update(&mut st, &model, &stage.facts(), None, NewAct::Open);
    st.set(NewField::Address, "shop.example.org");
    st.set(NewField::Email, "ada@example.org");
    let job = |st: &mut NewUi| {
        let cmds = update(st, &model, &stage.facts(), Some(&NewSheet::Form), NewAct::Make);
        let job = cmds.into_iter().find_map(|cmd| if let Cmd::Out(Out::Job { job, .. }) = cmd { Some(job) } else { None }).expect("a job");
        Work { home: home.path().to_path_buf(), job }
    };

    let removal = other_window().unwrap();
    let work = job(&mut st);
    let answer = run_in_turn(work, Duration::ZERO, &mut |_| panic!("nothing is begun"));
    assert!(matches!(&answer, Answer::Made { result: Err(PagesError::Refused(why)), .. } if why.key == "azworkspace-other-window"), "{answer:?}");
    assert!(pages.calls().is_empty());
    let _said = apply(&mut st, &mut model.clone(), &stage.facts(), answer);
    assert_eq!((st.making, st.address.as_str(), st.db_password.is_some()), (false, "shop.example.org", true));
    drop(removal);

    let work = job(&mut st);
    let mut was_free = Vec::new();
    let answer = run_in_turn(work, Duration::ZERO, &mut |_| was_free.push(other_window().is_ok()));
    assert_eq!(was_free, [false; 4]);
    assert!(matches!(answer, Answer::Made { result: Ok(_), .. }));
    assert!(other_window().is_ok(), "the turn ends with the site");
}

/// The home folder of the window cannot be made or written: the person reads which folder it is, and no server is asked for a site.
#[test]
fn no_site_is_made_when_the_folder_of_the_workspace_cannot_be_written() {
    let place = azul_storage::testing::TempDir::new("newsite-no-folder");
    let file = place.path().join("a-file");
    std::fs::write(&file, "").unwrap();
    let home = file.join("home");
    let (stage, model, mut st, pages) = world();
    let _open = update(&mut st, &model, &stage.facts(), None, NewAct::Open);
    st.set(NewField::Address, "shop.example.org");
    st.set(NewField::Email, "ada@example.org");
    let cmds = update(&mut st, &model, &stage.facts(), Some(&NewSheet::Form), NewAct::Make);
    let job = cmds.into_iter().find_map(|cmd| if let Cmd::Out(Out::Job { job, .. }) = cmd { Some(job) } else { None }).expect("a job");
    let answer = run_in_turn(Work { home: home.clone(), job }, Duration::ZERO, &mut |_| panic!("nothing is begun"));
    let Answer::Made { result: Err(PagesError::Refused(why)), .. } = &answer else { panic!("{answer:?}") };
    assert_eq!((why.key.as_str(), why.get("path")), ("azworkspace-model-save-failed", home.to_str()));
    assert!(pages.calls().is_empty());
}

/// The activity list says what happened: only a setup that is over is one, and a site that was there was not made.
#[test]
fn each_end_has_its_line_in_the_activity_list() {
    use azworkspace_core::new_site::OrderWait;
    let open = [OrderEnd::Runs, OrderEnd::Waits(OrderWait::Database), OrderEnd::Waits(OrderWait::Server), OrderEnd::NoAnswer, OrderEnd::NotKnown];
    for good in [OrderEnd::Done, OrderEnd::WasThere] {
        assert!(open.iter().all(|end| end.setup_log() != good.setup_log() && end.password_log() != good.password_log()));
    }
    assert_ne!(OrderEnd::Done.setup_log(), OrderEnd::WasThere.setup_log());
    assert_ne!(OrderEnd::Done.password_log(), OrderEnd::WasThere.password_log());
}

#[test]
fn what_failed_is_said_and_the_form_keeps_what_was_typed() {
    let (stage, mut model, mut st, pages) = world();
    let mut seen = Seen::default();
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Open);
    st.set(NewField::Address, "shop.example.org");
    st.set(NewField::Email, "nobody");
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Enter);
    assert_eq!(seen.said.as_deref(), Some("azworkspace-newsite-email-invalid"));
    st.set(NewField::Email, "ada@example.org");
    pages.fail_next(PagesError::Unreachable);
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Enter);
    assert!(!st.making && st.made.is_none() && model.pages.list.is_empty() && seen.said.is_some());
    assert_eq!((seen.sheet.as_ref(), st.address.as_str()), (Some(&NewSheet::Form), "shop.example.org"));
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Make);
    assert_eq!(seen.sheet, Some(NewSheet::Made), "the second try works");
}

/// A server that is off may have a site at the address. The form asks, and a yes is for that server and that address only.
#[test]
fn a_silent_server_is_named_and_the_person_decides() {
    let (stage, mut model, mut st, pages) = world();
    let mut seen = Seen::default();
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Open);
    st.set(NewField::Address, "shop.example.org");
    st.set(NewField::Email, "ada@example.org");
    let web2_is_off = || pages.fail_next(PagesError::MayStand { host: "shop.example.org".to_string(), silent: vec!["web2".to_string()] });
    web2_is_off();
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Make);
    assert_eq!((seen.said.as_deref(), st.silent.as_slice(), st.making), (Some("azworkspace-newsite-may-stand"), ["web2".to_string()].as_slice(), false));
    assert!(model.pages.list.is_empty() && seen.sheet == Some(NewSheet::Form));

    // another address is another question
    st.set(NewField::Address, "blog.example.org");
    assert!(st.silent.is_empty());
    st.set(NewField::Address, "shop.example.org");
    web2_is_off();
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Make);
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Make);
    assert_eq!(seen.sheet, Some(NewSheet::Made), "{:?}", seen.said);
    let made: Vec<String> = pages.calls().into_iter().filter(|call| call.starts_with("make ")).collect();
    assert_eq!(made.iter().map(|call| call.ends_with(" without web2")).collect::<Vec<_>>(), [false, false, true], "{made:?}");
}

#[test]
fn the_admin_of_a_page_gets_a_new_password() {
    let (stage, mut model, mut st, pages) = world();
    let mut seen = Seen::default();
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Open);
    st.set(NewField::Address, "shop.example.org");
    st.set(NewField::Admin, "ada");
    st.set(NewField::Email, "ada@example.org");
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Make);
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Close);
    let page = model.pages.list[0].id.clone();
    press(&stage, &mut st, &mut model, &mut seen, NewAct::AskPassword(page.clone()));
    assert_eq!(seen.sheet, Some(NewSheet::Password { page: page.clone() }));
    press(&stage, &mut st, &mut model, &mut seen, NewAct::NewPassword(page));
    assert!(st.made.as_ref().is_some_and(|made| made.what == Ordered::Password(OrderEnd::Done) && made.password.is_some()));
    assert!(pages.calls().contains(&"password shop.example.org for ada".to_string()));
    // somebody who may not
    let mut other = Stage::new("nobody@example.org");
    other.backends.pages = pages.clone();
    let mut seen = Seen::default();
    press(&other, &mut st, &mut model, &mut seen, NewAct::Open);
    assert_eq!((seen.said.as_deref(), seen.sheet), (Some("azworkspace-pages-not-allowed"), None));
}

/// The folder of a WordPress that AzDrive made: its title and its language are in the form, and its page gets the next version from it.
#[test]
fn a_site_is_made_from_a_folder_and_the_next_form_knows_nothing_of_it() {
    let (stage, mut model, mut st, pages) = world();
    let mut seen = Seen::default();
    let from = |language: &str, address: Option<&str>| {
        let setup = FolderSetup { title: "Mein Laden".to_string(), language: language.to_string() };
        NewAct::OpenFor(Box::new(FromFolder { folder: "/home/ada/laden ".to_string(), address: address.map(str::to_string), setup }))
    };
    press(&stage, &mut st, &mut model, &mut seen, from("xx_XX", Some("shop.kestrel.test")));
    assert_eq!((st.title.as_str(), st.address.as_str()), ("Mein Laden", "shop.kestrel.test"));
    assert!(LANGUAGES.iter().any(|(word, _)| *word == st.language), "a language that is not offered is not taken over: {}", st.language);
    press(&stage, &mut st, &mut model, &mut seen, from("de_DE_formal", None));
    assert_eq!((seen.sheet.as_ref(), st.language.as_str(), st.address.as_str()), (Some(&NewSheet::Form), "de_DE_formal", ""));
    st.set(NewField::Address, "shop.example.org");
    st.set(NewField::Email, "ada@example.org");
    st.set(NewField::DbAddress, "mysql://wp@db.example.org/wp");
    st.set(NewField::DbPassword, "Kestrel-Lagoon-7");
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Make);
    assert_eq!(seen.sheet, Some(NewSheet::Made), "{:?}", seen.said);
    assert!(pages.calls().iter().any(|call| call.ends_with(" from /home/ada/laden ")), "{:?}", pages.calls());
    assert_eq!(seen.from, [(model.pages.list[0].id.clone(), "/home/ada/laden ".to_string())]);
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Close);
    press(&stage, &mut st, &mut model, &mut seen, from("de_DE_formal", None));
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Close);
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Open);
    assert_eq!((st.files(), st.title.as_str()), (SiteFiles::Fetched, ""));
    // the folder is the one of a page that is there: another address would take it away from that page
    model.pages.list[0].address = "laden.kestrel.test".to_string();
    press(&stage, &mut st, &mut model, &mut seen, from("de_DE_formal", Some("laden.kestrel.test")));
    st.set(NewField::Address, "neu.example.org");
    st.set(NewField::Email, "ada@example.org");
    st.set(NewField::DbAddress, "mysql://wp@db.example.org/neu");
    st.set(NewField::DbPassword, "Kestrel-Lagoon-7");
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Make);
    assert_eq!((seen.said.as_deref(), st.making), (Some("azworkspace-newsite-folder-other"), false));
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Close);
    press(&stage, &mut st, &mut model, &mut seen, NewAct::Open);
    // a site that is being made keeps its form
    st.making = true;
    press(&stage, &mut st, &mut model, &mut seen, from("de_DE_formal", None));
    assert_eq!((st.folder.as_ref(), seen.said.as_deref()), (None, Some("azworkspace-busy")));
}

#[test]
fn the_password_of_a_pasted_connection_string_goes_to_the_hidden_field() {
    let mut st = NewUi::default();
    st.set(NewField::DbAddress, "mysql://abc.root:geheim@gateway01.eu.example.com:4000/wp?sslaccept=strict");
    assert_eq!(st.get(NewField::DbAddress), "mysql://abc.root@gateway01.eu.example.com:4000/wp?sslaccept=strict");
    assert_eq!(st.get(NewField::DbPassword), "geheim");
    // the line is left: its text has no password, and the one that was taken stays
    st.set(NewField::DbAddress, "mysql://abc.root@gateway01.eu.example.com:4000/wp");
    assert_eq!(st.get(NewField::DbPassword), "geheim");
}
