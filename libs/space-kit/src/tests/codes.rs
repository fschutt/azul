//! What becomes of a join code: a second use, a code that is over, and the same person invited anew.

use super::*;
use crate::{
    codes::CodeState,
    people::{people_test::append_at, PeopleOp},
    util::{hex, now},
};

fn state(pc: &Computer, code: &str) -> CodeState {
    Service::code_state(&pc.host(), code).unwrap()
}

/// A second use opens nothing, and the people of the account are told: with the name of the one the code was for, until somebody has read it.
#[test]
fn a_second_use_is_refused_and_told() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let code = owner.invite_member("anna").unwrap();
    let (anna, thief) = (Computer::new(dir.path(), "anna"), Computer::new(dir.path(), "thief"));
    assert_eq!(state(&thief, &code), CodeState::Open);
    let hers = anna.join(&code).unwrap();
    assert_eq!((state(&thief, &code), owner.second_uses().unwrap()), (CodeState::Used, Vec::new()));
    assert!(denied(thief.join(&code)).contains("used already"));
    let told = owner.second_uses().unwrap();
    let id = hers.members().unwrap().into_iter().find(|member| member.name == "anna").unwrap().id;
    assert_eq!((told.len(), told[0].member.as_str(), told[0].at.abs_diff(now()) < 60), (1, id.as_str(), true));
    // once more on the thief's computer is the same note, and Anna reads it too
    denied(thief.join(&code));
    assert_eq!(hers.second_uses().unwrap().len(), 1);
    owner.forget_second_use(&told[0].id).unwrap();
    assert!(owner.second_uses().unwrap().is_empty() && hers.second_uses().unwrap().is_empty());
    // when she is out, nobody needs to know it any more
    denied(thief.join(&code));
    owner.remove_member("anna", false).unwrap();
    assert!(owner.second_uses().unwrap().is_empty());
}

/// A folder whose notes cannot be read while the line is down.
struct NoNotes {
    below: ServiceFolder,
    is_down: Arc<std::sync::atomic::AtomicBool>,
}

impl azul_storage::DriveDelegate for NoNotes {
    fn below(&self) -> &dyn Drive {
        &self.below
    }
    fn get_limited(&self, key: &str, limit: azul_storage::Limit) -> Result<Vec<u8>> {
        if key.starts_with("people/t/") && self.is_down.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(DriveError::Transport("the line dropped".into()));
        }
        self.below().get_limited(key, limit)
    }
}

azul_storage::delegate_drive!(NoNotes);

/// Somebody used a code a second time. While the line is down the owner is not told that nobody did.
#[test]
fn a_note_that_cannot_be_read_now_is_not_taken_for_none() {
    let dir = folder();
    let is_down = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let drive = NoNotes { below: ServiceFolder::new(dir.path()), is_down: Arc::clone(&is_down) };
    let owner = Service::connect(Host { drive: Arc::new(drive), ..Computer::new(dir.path(), "owner").host() }, "owner").unwrap();
    let code = owner.invite_member("anna").unwrap();
    Computer::new(dir.path(), "anna").join(&code).unwrap();
    denied(Computer::new(dir.path(), "thief").join(&code));
    is_down.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(matches!(owner.second_uses(), Err(DriveError::Transport(_))));
    is_down.store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(owner.second_uses().unwrap().len(), 1);
}

/// Whoever can write into the folder has not the code: what he puts there is no note.
#[test]
fn a_note_that_the_code_did_not_sign_is_none() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let code = owner.invite_member("anna").unwrap();
    let anna = Computer::new(dir.path(), "anna").join(&code).unwrap();
    denied(Computer::new(dir.path(), "thief").join(&code));
    let id = owner.second_uses().unwrap()[0].id.clone();
    let place = dir.path().join(format!("people/t/{id}.json"));
    let real = std::fs::read_to_string(&place).unwrap();
    let later = {
        let mut note: serde_json::Value = serde_json::from_str(&real).unwrap();
        note["at"] = (now() + 1_000).into();
        note.to_string()
    };
    for bytes in [later.as_str(), "", "{}", "rubbish"] {
        std::fs::write(&place, bytes).unwrap();
        assert!(owner.second_uses().unwrap().is_empty(), "{bytes}");
    }
    std::fs::write(&place, &real).unwrap();
    std::fs::write(dir.path().join(format!("people/t/{}.json", "0".repeat(32))), &real).unwrap();
    std::fs::write(dir.path().join("people/t/x"), &real).unwrap();
    assert_eq!(owner.second_uses().unwrap().len(), 1);
    // and the list of the members is read past all of them
    assert_eq!(anna.members().unwrap().len(), 2);
}

/// A code that is over opens nothing and says why. No note is left: nobody has joined with it.
#[test]
fn a_code_that_is_over_says_why() {
    let dir = folder();
    let owner_pc = Computer::new(dir.path(), "owner");
    let owner = owner_pc.connect().unwrap();
    let ben = Computer::new(dir.path(), "ben");
    let back = owner.invite_member("ben").unwrap();
    owner.withdraw(&owner.invitations().unwrap()[0].id).unwrap();
    assert_eq!(state(&ben, &back), CodeState::TakenBack);
    denied(ben.join(&back));
    assert!(owner.second_uses().unwrap().is_empty() && owner.ran_out().unwrap().is_empty());
    let other = folder();
    let elsewhere = Computer::new(other.path(), "carl").connect().unwrap().invite_member("ben").unwrap();
    assert_eq!(state(&ben, &elsewhere), CodeState::NotOfThisAccount);
    assert!(Service::code_state(&ben.host(), "rubbish").is_err());
    // one whose last day is over
    let keys = crate::keys::SecretKeys::generate().unwrap();
    let member = crate::util::random::<16>().unwrap();
    let id = azlin_seams::MemberId::from_bytes(member);
    let name = Some(owner.inner.me.seal_name(&id, "dora").unwrap());
    let what = PeopleOp::Invite { invite: keys.public.clone(), member: hex(&member), name, until: now() - 1, with_keys: false };
    let people = owner.inner.people().unwrap().clone();
    append_at(&ServiceFolder::new(dir.path()), &people, &owner.inner.me.keys, now(), what);
    assert_eq!(owner.ran_out().unwrap(), ["dora"]);
    assert!(owner.invitations().unwrap().is_empty());
    assert_eq!(owner.ran_out().unwrap(), ["dora"], "also when the list says that it is over");
}

/// Somebody whose code was taken back or has ended can be invited again under the same name; somebody who is there, or can still come, cannot.
#[test]
fn whoever_never_came_is_invited_anew() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    owner.space("books", true).unwrap().drive().unwrap().put("a.txt", b"a").unwrap();
    let first = owner.invite_member("anna").unwrap();
    assert!(matches!(owner.invite_member("anna"), Err(DriveError::Conflict { .. })), "she can still come with the first one");
    owner.withdraw(&owner.invitations().unwrap()[0].id).unwrap();
    let second = owner.invite_member("anna").unwrap();
    assert_eq!(owner.members().unwrap().iter().filter(|member| member.name == "anna").count(), 1);
    denied(Computer::new(dir.path(), "anna").join(&first));
    let anna = Computer::new(dir.path(), "anna").join(&second).unwrap();
    assert!(matches!(owner.invite_member("anna"), Err(DriveError::Conflict { .. })), "she is there");
    owner.space("books", false).unwrap().grant("anna", Role::Editor).unwrap();
    assert_eq!(anna.space("books", false).unwrap().drive().unwrap().get("a.txt").unwrap(), b"a");
}

/// Who let somebody in: the member whose device made the code, and nobody for the one who made the account.
#[test]
fn the_account_says_who_let_somebody_in() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let id = |name: &str| owner.members().unwrap().into_iter().find(|member| member.name == name).map(|member| member.id).unwrap();
    let anna = Computer::new(dir.path(), "anna").join(&owner.invite_member("anna").unwrap()).unwrap();
    owner.set_rank("anna", crate::Rank::Administrator).unwrap();
    let code = anna.invite_member("ben").unwrap();
    let by = |name: &str| owner.came_with(&id(name)).unwrap().and_then(|code| code.by);
    assert_eq!(owner.came_with(&id("ben")).unwrap(), None, "he has not come");
    let until = owner.invitations().unwrap().iter().find(|code| code.member == "ben").unwrap().until;
    let ben = Computer::new(dir.path(), "ben").join(&code).unwrap();
    // his second computer is let in by himself, and that is not the question
    Computer::new(dir.path(), "ben 2").join(&ben.invite_device().unwrap()).unwrap();
    assert_eq!((by("ben"), by("anna")), (Some(id("anna")), Some(id("owner"))));
    assert_eq!(owner.came_with(&id("ben")).unwrap().unwrap().until, until);
    assert_eq!((owner.came_with(&id("owner")).unwrap(), owner.came_with("rubbish").unwrap()), (None, None));
}

/// The bytes of a code are the code.
#[test]
fn a_code_goes_through_its_bytes() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let code = owner.invite_member("anna").unwrap();
    let again = Service::code_of_bytes(&Service::code_bytes(&code).unwrap()).unwrap();
    assert_eq!(*again, *code);
    assert!(Service::code_bytes("azlin-space-join:rubbish").is_err());
    Computer::new(dir.path(), "anna").join(&again).unwrap();
}
