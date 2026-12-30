use azul_storage::testing::TempDir;
use azworkspace_core::{admin_model, limits::Limits, team_file::TeamFile};

use super::*;
use crate::{
    ws::{Services, Sheet},
    ws_team_work::{Arrival, Computer, ForWhom, Made, Newcomer, OpenCode, Tried, Vouched},
};

fn sample() -> Ws {
    Ws::with(TempDir::new("team-ui").path().to_path_buf(), admin_model::sample(), Limits::default(), Services::sample(), None)
}

fn has(dom: &Dom, ids: &[&str]) {
    for id in ids {
        assert!(crate::has_id(dom, id), "{id}");
    }
}

#[test]
fn the_card_says_who_can_open_the_workspace_and_who_wants_in() {
    let _english = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = sample();
    let alone = card_of(&ws, &app);
    has(&alone, &["workspace-team", "workspace-team-share"]);
    assert!(!crate::has_id(&alone, "workspace-team-join"), "this computer has a workspace");
    ws.team.file = Some(TeamFile::new(Place::Folder("/srv/company".to_string()), "a1", "key"));
    ws.team.arrivals = vec![Newcomer { person: "ben@example.org".to_string(), member: "0123456789abcdef0123456789abcdef".to_string(), vouched: Vouched::No }];
    ws.team.tried = vec![Tried { id: "2".to_string(), person: ws.workspace.people[1].id.clone(), at: 1 }];
    ws.team.codes = vec![OpenCode { id: "1".to_string(), person: "carla@example.org".to_string(), until: 1_800_000_000 }];
    ws.team.strangers = vec![Arrival { person: "dora@example.org".to_string(), member: "f".repeat(32) }];
    has(&card_of(&ws, &app), &["workspace-team-look", "workspace-team-let-in-0", "workspace-team-stranger-0", "workspace-team-withdraw-0", "workspace-team-tried-read-0", "workspace-team-tried-remove-0"]);
    // a person who is not in, and one with two computers
    let mut person = ws.workspace.people[0].clone();
    assert!(of_person(&ws, &app, &person).iter().any(|dom| crate::has_id(dom, "workspace-person-invite")));
    assert_eq!(standing(&ws, &person), Standing::NotInvited);
    ws.team.ran_out = vec![person.id.clone()];
    assert_eq!(standing(&ws, &person), Standing::Ended);
    ws.team.codes[0].person.clone_from(&person.id);
    assert_eq!(standing(&ws, &person), Standing::Waiting { until: 1_800_000_000 });
    ws.team.arrivals[0].person.clone_from(&person.id);
    assert_eq!(standing(&ws, &person), Standing::Arrived);
    person.member = Some("a1".to_string());
    ws.team.computers = ["1", "2"].map(|id| Computer { id: id.to_string(), person: person.id.clone(), joined: 1, own: id == "1" }).to_vec();
    let rows = of_person(&ws, &app, &person);
    assert_eq!(standing(&ws, &person), Standing::In { since: Some(1) });
    for id in ["workspace-computer-remove-1", "workspace-computer-add"] {
        assert!(rows.iter().any(|dom| crate::has_id(dom, id)), "{id}");
    }
}

/// The page says before the click which links end, and offers to keep them only where that holds.
#[test]
fn before_a_computer_goes_the_page_says_which_links_end() {
    let _english = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = sample();
    ws.team.file = Some(TeamFile::new(Place::Folder("/srv/company".to_string()), "a1", "key"));
    ws.workspace.people[0].member = Some("a1".to_string());
    ws.workspace.people[1].member = Some("b2".to_string());
    let (me, other) = (ws.workspace.people[0].id.clone(), ws.workspace.people[1].id.clone());
    let computer = |id: &str, person: &str, own: bool| Computer { id: id.repeat(32), person: person.to_string(), joined: 1, own };
    ws.team.computers = vec![computer("1", &me, true), computer("2", &me, false), computer("3", &other, false)];
    for (id, keeps) in [("1", false), ("2", true), ("3", false)] {
        ws.team.leaving = Some(id.repeat(32));
        let (title, dom) = sheet(&ws, &app, TeamSheet::Computer);
        let said = crate::ws_mac_test::texts(std::slice::from_ref(&dom));
        has(&dom, &["workspace-team-leaving", "workspace-team-leaving-end", "workspace-team-leaving-views"]);
        assert_eq!((t(title).as_str(), crate::has_id(&dom, "workspace-team-leaving-keep")), ("Remove computer", keeps), "{said:?}");
        assert!(said.iter().any(|text| text.contains("Links to documents and links that let others add files end")), "{said:?}");
        assert!(said.iter().all(|text| !text.contains("azworkspace-")), "{said:?}");
    }
    ws.team.leaving = Some("4".repeat(32));
    let (_, dom) = sheet(&ws, &app, TeamSheet::Computer);
    assert!(crate::has_id(&dom, "workspace-team-leaving-gone") && !crate::has_id(&dom, "workspace-team-leaving-end"));
}

#[test]
fn each_sheet_has_its_fields_and_its_button() {
    let _english = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = sample();
    ws.team.drives = vec![("d_1".to_string(), "Company".to_string())];
    ws.team.file = Some(TeamFile::new(Place::Folder("/srv/company".to_string()), "a1", "key"));
    let code = azlin_space_kit::Service::code_of_bytes(&[7; 48]).unwrap();
    ws.team.code = Some(Made { id: "1".to_string(), for_whom: ForWhom::Person(ws.workspace.people[1].id.clone()), code, until: 1_800_000_000 });
    for (which, ids) in [
        (TeamSheet::Share, &["workspace-team-folder", "workspace-team-drive-0", "workspace-team-share-go"][..]),
        (TeamSheet::Code, &["workspace-team-code-shown", "workspace-team-code-copy", "workspace-team-code-qr"]),
    ] {
        ws.sheet = Sheet::Team(which);
        let (title, dom) = sheet(&ws, &app, which);
        has(&dom, ids);
        assert!(!t(title).starts_with("azworkspace-"));
    }
}
