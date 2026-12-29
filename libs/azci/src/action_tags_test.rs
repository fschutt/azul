use std::cell::RefCell;

use super::*;
use crate::action_bed::scratch;

struct Server(RefCell<Points>);

impl Source for Server {
    fn commit_of(&self, _: &str, _: &str) -> Result<Points, String> {
        Ok(self.0.borrow().clone())
    }

    fn files(&self, _: &str, _: &str, _: &Path) -> Result<(), String> {
        panic!("no files are fetched here")
    }
}

fn id(letter: &str) -> String {
    letter.repeat(40)
}

#[test]
fn a_moved_tag_is_held_with_both_commits_until_a_person_approves_the_new_one() {
    let shelf = scratch("tags");
    let named = Named::parse("Acme/Tool", "v1").unwrap();
    let take = |now: Points| take(&shelf, &named, &now);
    assert_eq!(take(Points::Tag(id("a"))), Ok(id("a")));
    assert_eq!(take(Points::Tag(id("a"))), Ok(id("a")));
    for moved in [Points::Tag(id("b")), Points::Branch(id("b"))] {
        let why = take(moved).unwrap_err();
        assert!(why.contains(&id("a")) && why.contains(&id("b")) && why.contains("azci config approve acme/tool@v1"), "{why}");
    }
    let server = Server(RefCell::new(Points::Tag(id("b"))));
    let refused = |answer: Answer| approve(&shelf, &named, &server, false, &mut |_| answer.clone()).unwrap_err();
    assert!(refused(Answer::No).contains("stays held") && refused(Answer::Nobody("nobody is there".to_string())).contains(&id("b")));
    // the command that refused would refuse again
    let too_long = refused(Answer::TooLong("too many pages: do it there".to_string()));
    assert!(too_long.starts_with("too many pages: do it there\n") && !too_long.contains("azci config approve"), "{too_long}");
    assert!(approve(&shelf, &named, &server, true, &mut |_| panic!("an agent is not asked")).is_err());
    assert!(take(Points::Tag(id("b"))).is_err());
    let done = approve(&shelf, &named, &server, false, &mut |question| {
        assert!([&question.text, &question.reason].iter().all(|text| text.contains(&id("a")) && text.contains(&id("b"))), "{question:?}");
        Answer::Yes
    });
    assert_eq!((done, take(Points::Tag(id("b")))), (Ok(0), Ok(id("b"))));
    // the old commit is another one now
    assert!(take(Points::Tag(id("a"))).is_err());
}

#[test]
fn what_was_shown_counts_and_not_what_the_tag_names_a_moment_later() {
    let shelf = scratch("tags-race");
    let named = Named::parse("acme/tool", "v1").unwrap();
    take(&shelf, &named, &Points::Tag(id("a"))).unwrap();
    let server = Server(RefCell::new(Points::Tag(id("b"))));
    approve(&shelf, &named, &server, false, &mut |_| {
        *server.0.borrow_mut() = Points::Tag(id("c"));
        Answer::Yes
    })
    .unwrap();
    assert!(take(&shelf, &named, &Points::Tag(id("c"))).is_err());
    assert_eq!(take(&shelf, &named, &Points::Tag(id("b"))), Ok(id("b")));
}

#[test]
fn a_branch_moves_and_a_note_that_cannot_be_read_holds_the_job() {
    let shelf = scratch("tags-branch");
    let named = Named::parse("acme/tool", "main").unwrap();
    for commit in [id("a"), id("b")] {
        assert_eq!(take(&shelf, &named, &Points::Branch(commit.clone())), Ok(commit));
    }
    let tagged = Named::parse("acme/tool", "v2").unwrap();
    take(&shelf, &tagged, &Points::Tag(id("a"))).unwrap();
    std::fs::write(file_of(&shelf, "acme/tool@v2"), "{").unwrap();
    assert!(take(&shelf, &tagged, &Points::Tag(id("b"))).is_err());
}
