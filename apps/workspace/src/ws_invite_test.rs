//! The way of an invitation: from an empty account to a workspace with two people, and everything that must not work. Each person has a computer of
//! their own, and all of them can write into one folder.

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    ws_e2e::press,
    ws_login::LoginAct,
    ws_team::ws_team_test::{act, comes_with, has_read, is_told, look, message, Desk},
    ws_team_ui::{standing, Standing},
    ws_team_work::Vouched,
};

fn signed_in(desk: &Desk) -> Ws {
    let mut ws = desk.start();
    press(&mut ws, Act::Login(LoginAct::Create));
    ws
}

/// Anna, whose account was empty, adds Ben, shares in `folder` and has an invitation for him.
fn anna(desk: &Desk, folder: &TempDir) -> Ws {
    let mut ws = signed_in(desk);
    act(&mut ws, TeamAct::AddPerson);
    (ws.drafts.invite_name, ws.drafts.own_name) = ("Ben".to_string(), "Anna".to_string());
    act(&mut ws, TeamAct::InviteNext);
    ws.drafts.team_folder = folder.path().display().to_string();
    act(&mut ws, TeamAct::InviteNext);
    assert_eq!((ws.team.problem.clone(), ws.invite.step, ws.team.code.is_some()), (None, InviteStep::Code, true));
    ws
}

fn id(ws: &Ws, name: &str) -> String {
    ws.workspace.people.iter().find(|person| person.name == name).unwrap().id.clone()
}

fn stands(ws: &Ws, name: &str) -> Standing {
    standing(ws, ws.workspace.people.iter().find(|person| person.name == name).unwrap())
}

fn why(ws: &Ws) -> Option<&str> {
    ws.invite.problem.as_ref().or(ws.join.problem.as_ref()).or(ws.team.problem.as_ref()).map(|words| words.key.as_str())
}

/// No domain, no mail address, no server.
#[test]
fn an_empty_account_becomes_a_workspace_of_two() {
    let _english = crate::l10n::in_english();
    let (at_anna, at_ben, folder) = (Desk::new("invite-anna"), Desk::new("invite-ben"), TempDir::new("invite-folder"));
    let mut anna = signed_in(&at_anna);
    act(&mut anna, TeamAct::AddPerson);
    act(&mut anna, TeamAct::InviteNext);
    assert_eq!((anna.flows.shown(), why(&anna)), (Some(Flow::Invite), Some("azworkspace-model-person-name")));
    anna.drafts.invite_name = "Ben".to_string();
    act(&mut anna, TeamAct::InviteNext);
    assert_eq!(why(&anna), Some("azworkspace-invite-own-name-missing"), "the list says who may say the rest: she is in it first");
    anna.drafts.own_name = "Anna".to_string();
    act(&mut anna, TeamAct::InviteNext);
    assert_eq!((anna.invite.step, anna.workspace.people.len()), (InviteStep::Place, 0));
    act(&mut anna, TeamAct::InviteNext);
    assert_eq!((why(&anna), anna.team.file.is_none()), (Some("azworkspace-team-no-folder"), true));
    anna.drafts.team_folder = folder.path().display().to_string();
    act(&mut anna, TeamAct::InviteNext);
    assert_eq!((why(&anna), anna.invite.step, anna.workspace.people.len()), (None, InviteStep::Code, 2));
    assert!(anna.workspace.domains.is_empty() && anna.workspace.people.iter().all(|person| person.mail.is_none()));
    assert!(matches!(stands(&anna, "Ben"), Standing::Waiting { .. }) && is_waiting(&anna));

    // what he sees before he says yes: who, into what, as whom
    let message = message(&anna);
    assert!(message.contains("Anna invites you") && message.contains(APP_PAGE) && message.contains("Join team"), "{message}");
    let mut ben = signed_in(&at_ben);
    act(&mut ben, TeamAct::OpenJoin);
    ben.drafts.team_code = message;
    act(&mut ben, TeamAct::JoinNext);
    let found = ben.join.found.clone().unwrap();
    assert_eq!((found.by.as_str(), found.name.as_str(), found.role), ("Anna", "Ben", Role::Member));
    assert!(ben.team.file.is_none() && ben.drafts.team_code.is_empty());
    let (page, _) = join_page(&ben, &RefAny::new(()));
    for id in ["workspace-join-by", "workspace-join-what"] {
        assert!(page.iter().any(|dom| crate::has_id(dom, id)), "{id}");
    }
    act(&mut ben, TeamAct::JoinNext);
    assert!(ben.team.file.is_none(), "the second click of a double click is no yes");
    has_read(&mut ben);
    act(&mut ben, TeamAct::JoinNext);
    assert_eq!((why(&ben), ben.flows.shown(), ben.team.waits), (None, None, true));

    // she presses nothing, and is told who came
    look(&mut anna);
    look(&mut anna);
    assert!(is_told(&anna, "azworkspace-invite-came") && matches!(stands(&anna, "Ben"), Standing::In { .. }) && !is_waiting(&anna));
    look(&mut ben);
    look(&mut ben);
    assert_eq!((ben.actor(), ben.actor_role(), ben.workspace.people.len()), (id(&anna, "Ben"), Some(Role::Member), 2));
}

/// Whoever finds the message later comes in no more, and she hears of it.
#[test]
fn an_invitation_works_once() {
    let (at_anna, at_ben, at_dora, folder) = (Desk::new("invite-anna"), Desk::new("invite-ben"), Desk::new("invite-dora"), TempDir::new("invite-folder"));
    let mut anna = anna(&at_anna, &folder);
    let message = message(&anna);
    let ben = comes_with(&at_ben, &message);
    assert!(ben.team.waits);
    let dora = comes_with(&at_dora, &message);
    assert_eq!((why(&dora), dora.team.file.is_none()), (Some("azworkspace-team-code-used"), true));
    look(&mut anna);
    look(&mut anna);
    assert_eq!(anna.team.tried.iter().map(|one| one.person.clone()).collect::<Vec<_>>(), [id(&anna, "Ben")]);
    assert_eq!(anna.workspace.people.iter().filter(|person| person.member.is_some()).count(), 2, "Anna and Ben");
    let tried = anna.team.tried[0].id.clone();
    act(&mut anna, TeamAct::ForgetTried(tried));
    look(&mut anna);
    assert!(anna.team.tried.is_empty());
}

#[test]
fn an_invitation_that_was_taken_back_or_has_ended_opens_nothing() {
    let (at_anna, at_ben, folder) = (Desk::new("invite-anna"), Desk::new("invite-ben"), TempDir::new("invite-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ended = anna.team.code.clone().unwrap();
    ended.until = 1;
    let ended = text(&invitation(&anna, &ended).unwrap(), &ended.for_whom);
    let mut ben = signed_in(&at_ben);
    link_came(&mut ben, &ended);
    assert_eq!((why(&ben), ben.join.step), (Some("azworkspace-team-code-ended"), JoinStep::Paste));
    let first = message(&anna);
    let code = anna.team.codes[0].id.clone();
    act(&mut anna, TeamAct::Withdraw(code));
    assert_eq!((stands(&anna, "Ben"), anna.team.code.is_none()), (Standing::NotInvited, true));
    let ben = comes_with(&Desk::new("invite-later"), &first);
    assert_eq!((why(&ben), ben.team.file.is_none()), (Some("azworkspace-team-code-back"), true));
}

/// He was invited and taken out of the list before he came: the invitation goes with him.
#[test]
fn whoever_is_removed_before_he_comes_does_not_come_in() {
    let (at_anna, at_ben, folder) = (Desk::new("invite-anna"), Desk::new("invite-ben"), TempDir::new("invite-folder"));
    let mut anna = anna(&at_anna, &folder);
    let message = message(&anna);
    let ben = id(&anna, "Ben");
    anna.workspace.remove_person(&ben).unwrap();
    look(&mut anna);
    assert!(anna.team.codes.is_empty());
    assert_eq!(why(&comes_with(&at_ben, &message)), Some("azworkspace-team-code-back"));
}

/// An invitation alone makes nobody an administrator.
#[test]
fn an_administrator_comes_in_by_a_press() {
    let (at_anna, at_ben, folder) = (Desk::new("invite-anna"), Desk::new("invite-ben"), TempDir::new("invite-folder"));
    let mut anna = anna(&at_anna, &folder);
    let person = id(&anna, "Ben");
    anna.workspace.set_role(&person, Role::Admin).unwrap();
    look(&mut anna);
    let mut ben = comes_with(&at_ben, &message(&anna));
    look(&mut anna);
    look(&mut anna);
    let one = anna.team.arrivals[0].clone();
    assert_eq!((one.vouched, stands(&anna, "Ben")), (Vouched::No, Standing::Arrived));
    look(&mut ben);
    assert!(ben.is_stranger());
    act(&mut anna, TeamAct::LetIn { person: one.person, member: one.member });
    look(&mut ben);
    look(&mut ben);
    assert_eq!(ben.actor_role(), Some(Role::Admin));
}

/// Anna's computer lets Carla in, and Ben, an administrator, gives Carla a higher role before he knows of it: whoever has the link is no administrator.
#[test]
fn a_higher_role_of_the_same_moment_is_not_for_whoever_came() {
    for lets_in_first in [false, true] {
        let (at_anna, at_ben, at_carla, folder) = (Desk::new("invite-anna"), Desk::new("invite-ben"), Desk::new("invite-carla"), TempDir::new("invite-folder"));
        let mut anna = anna(&at_anna, &folder);
        let mut ben = comes_with(&at_ben, &message(&anna));
        let his = id(&anna, "Ben");
        look(&mut anna);
        anna.workspace.set_role(&his, Role::Admin).unwrap();
        look(&mut anna);
        act(&mut anna, TeamAct::AddPerson);
        anna.drafts.invite_name = "Carla".to_string();
        act(&mut anna, TeamAct::InviteNext);
        let her = id(&anna, "Carla");
        look(&mut ben);
        look(&mut ben);
        assert!(ben.actor_role() == Some(Role::Admin) && matches!(stands(&ben, "Carla"), Standing::Waiting { .. }));
        let mut carla = comes_with(&at_carla, &message(&anna));
        // decided, and not signed yet
        look(&mut anna);
        assert!(anna.workspace.person(&her).unwrap().member.is_some());
        if lets_in_first {
            look(&mut anna);
        }
        ben.workspace.set_role(&her, Role::Admin).unwrap();
        look(&mut ben);
        look(&mut anna);
        look(&mut ben);
        let (role, comes) = if lets_in_first { (Role::Member, true) } else { (Role::Admin, false) };
        for ws in [&anna, &ben] {
            let person = ws.workspace.person(&her).unwrap();
            assert_eq!((person.role, person.member.is_some()), (role, comes), "{lets_in_first}");
        }
        act(&mut carla, TeamAct::Look);
        act(&mut carla, TeamAct::Look);
        assert_eq!(carla.actor_role(), comes.then_some(Role::Member));
    }
}

/// "Make Ben an administrator?" was open while somebody came in as Ben: the yes was not meant for that one.
#[test]
fn a_question_about_a_role_ends_when_somebody_comes_in() {
    let (at_anna, at_ben, folder) = (Desk::new("invite-anna"), Desk::new("invite-ben"), TempDir::new("invite-folder"));
    let mut anna = anna(&at_anna, &folder);
    let ask = Some((id(&anna, "Ben"), Role::Admin));
    anna.groups_ui.role_ask.clone_from(&ask);
    look(&mut anna);
    assert_eq!(anna.groups_ui.role_ask, ask);
    let ben = comes_with(&at_ben, &message(&anna));
    assert!(ben.team.waits);
    look(&mut anna);
    assert_eq!(anna.groups_ui.role_ask, None);
}

/// The newest invitation is the one that works, whoever made it. Two people can have one name.
#[test]
fn a_new_invitation_ends_the_one_before() {
    let (at_anna, at_ben, folder) = (Desk::new("invite-anna"), Desk::new("invite-ben"), TempDir::new("invite-folder"));
    let mut anna = anna(&at_anna, &folder);
    let first = message(&anna);
    let ben = id(&anna, "Ben");
    act(&mut anna, TeamAct::Invite(ben.clone()));
    assert_eq!(anna.team.codes.len(), 1);
    assert_eq!(why(&comes_with(&at_ben, &first)), Some("azworkspace-team-code-back"));
    act(&mut anna, TeamAct::AddPerson);
    anna.drafts.invite_name = "Ben".to_string();
    act(&mut anna, TeamAct::InviteNext);
    let other = anna.invite.person.clone().unwrap();
    assert!(other != ben && anna.workspace.people.len() == 3 && anna.team.codes.len() == 2);
}

/// "Invite later": the person is in the list, and nothing is shared.
#[test]
fn a_person_can_be_added_before_there_is_a_place() {
    let at_anna = Desk::new("invite-anna");
    let mut anna = signed_in(&at_anna);
    act(&mut anna, TeamAct::AddPerson);
    (anna.drafts.invite_name, anna.drafts.own_name) = ("Ben".to_string(), "Anna".to_string());
    act(&mut anna, TeamAct::InviteNext);
    act(&mut anna, TeamAct::InviteLater);
    assert_eq!((anna.flows.shown(), anna.workspace.people.len(), anna.team.file.is_none(), stands(&anna, "Ben")), (None, 2, true, Standing::NotInvited));
    let ben = id(&anna, "Ben");
    act(&mut anna, TeamAct::Invite(ben));
    assert_eq!(anna.invite.step, InviteStep::Place, "the place is asked for with the first invitation");
}

/// A link only opens its page. A computer that has a workspace says so.
#[test]
fn a_link_joins_nothing_by_itself() {
    let (at_anna, at_ben, folder) = (Desk::new("invite-anna"), Desk::new("invite-ben"), TempDir::new("invite-folder"));
    let mut anna = anna(&at_anna, &folder);
    let link = invitation(&anna, anna.team.code.as_ref().unwrap()).unwrap().link();
    let mut ben = signed_in(&at_ben);
    link_came(&mut ben, &link);
    assert_eq!((ben.flows.shown(), ben.join.step, ben.team.file.is_none(), ben.team.busy), (Some(Flow::Join), JoinStep::Look, true, false));
    link_came(&mut anna, &link);
    assert_eq!((anna.notice.as_ref().map(|words| words.key.as_str()), anna.flows.is_begun(Flow::Join)), (Some("azworkspace-team-not-empty"), false));
}

/// Nobody is signed in any more: the invitation that was shown is not behind the lock.
#[test]
fn the_lock_leaves_no_invitation() {
    let (at_anna, folder) = (Desk::new("invite-anna"), TempDir::new("invite-folder"));
    let mut anna = anna(&at_anna, &folder);
    ws_team::locked(&mut anna);
    assert!(anna.team.code.is_none() && !anna.flows.is_begun(Flow::Invite) && anna.invite.person.is_none());
}

/// On Windows a look at `\\host\share` sends that computer a proof of the person's password. A link of a stranger can name one.
#[test]
fn a_folder_on_another_computer_is_not_taken_from_a_link() {
    for path in [r"\\files.example\team", "//files.example/team", r"\??\UNC\files.example\team"] {
        assert_eq!(folder_of_link(path, true), "", "{path}");
    }
    assert_eq!(folder_of_link(r"D:\Team", true), r"D:\Team");
    assert_eq!(folder_of_link("/Volumes/Team", false), "/Volumes/Team");
}
