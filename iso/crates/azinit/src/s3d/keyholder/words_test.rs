//! What the line carries, and what it does not.

use azlin_registry::rows::VOTERS_MAX;
use azlin_registry::store::KEY_EPOCHS_PER_GROUP_MAX;

use super::super::bed::Bed;
use super::*;

#[test]
fn a_question_that_this_version_does_not_know_is_refused() {
    let read = |text: &str| serde_json::from_str::<Question>(text).map(|asked| asked.name());
    assert_eq!(read(r#"{"CatchUp":{}}"#).unwrap(), "CatchUp");
    for other in [
        r#"{"CatchUp":{"more":1}}"#,
        r#"{"SignBytes":{"bytes":"AAAA"}}"#,
        r#"{"OpenToken":{}}"#,
        "null",
    ] {
        assert!(read(other).is_err(), "{other}");
    }
}

/// RED when a group with the most keys and the most voters has a question that the program refuses: then its numbers rise no more, and its log
/// stands still.
#[tokio::test]
async fn the_rows_of_the_largest_group_fit_into_a_question() {
    let bed = Bed::founded().await;
    let mut rows = bed.key_rows().into_iter();
    let mut row = rows.find(|row| row.kind == KeyKind::Credential).unwrap();
    let (_, copy) = row.sealed[0].clone();
    let voters = (1..).map(VoterId::new).take(VOTERS_MAX);
    row.sealed = voters.map(|voter| (voter, copy.clone())).collect();
    let keys = vec![row; KEY_EPOCHS_PER_GROUP_MAX];
    let asked = serde_json::to_vec(&Question::from(Raise { keys })).unwrap();
    assert!(asked.len() < QUESTION_MAX, "{} bytes", asked.len());
}
