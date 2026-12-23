use azul_storage::testing::TempDir;
use azworkspace_core::{admin_model, limits::Limits, team_file::TeamFile};

use super::*;
use crate::{
    ws::{Services, Sheet},
    ws_team_work::{Arrival, Computer, OpenCode},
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
    ws.team.arrivals = vec![Arrival { address: "ben@example.org".to_string(), member: "0123456789abcdef0123456789abcdef".to_string() }];
    ws.team.codes = vec![OpenCode { id: "1".to_string(), address: "carla@example.org".to_string(), until: 1_800_000_000 }];
    ws.team.strangers = vec![Arrival { address: "dora@example.org".to_string(), member: "f".repeat(32) }];
    has(&card_of(&ws, &app), &["workspace-team-look", "workspace-team-let-in-0", "workspace-team-stranger-0", "workspace-team-withdraw-0"]);
    // a person who is not in, and one with two computers
    let mut person = ws.workspace.people[0].clone();
    assert!(of_person(&ws, &app, &person).iter().any(|dom| crate::has_id(dom, "workspace-person-invite")));
    person.member = Some("a1".to_string());
    ws.team.computers = ["1", "2"].map(|id| Computer { id: id.to_string(), address: person.address(), joined: 1, own: id == "1" }).to_vec();
    let rows = of_person(&ws, &app, &person);
    for id in ["workspace-computer-remove-1", "workspace-computer-add"] {
        assert!(rows.iter().any(|dom| crate::has_id(dom, id)), "{id}");
    }
}

#[test]
fn each_sheet_has_its_fields_and_its_button() {
    let _english = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = sample();
    ws.team.drives = vec![("d_1".to_string(), "Company".to_string())];
    ws.team.code = Some(("ben@example.org".to_string(), azworkspace_core::secret_stores::Zeroizing::new("azlin-space-join:x".to_string())));
    for (which, ids) in [
        (TeamSheet::Share, &["workspace-team-folder", "workspace-team-drive-0", "workspace-team-share-go"][..]),
        (TeamSheet::Join, &["workspace-team-code", "workspace-team-folder", "workspace-team-join-go"]),
        (TeamSheet::Code, &["workspace-team-code-shown", "workspace-team-code-copy"]),
    ] {
        ws.sheet = Sheet::Team(which);
        let (title, dom) = sheet(&ws, &app, which);
        has(&dom, ids);
        assert!(!t(title).starts_with("azworkspace-"));
    }
}
