use super::*;
use crate::github_api::tests::bed;

#[test]
fn the_labels_that_a_workflow_names_are_found() {
    let text = "run: |\n  gh pr create --label release --title x\n  gh issue edit 1 --add-label \"needs triage\" --remove-label='7.x: old'\n  gh issue create --label a,b --label \"$LABEL\" --label ${{ x }}\n  tool --labels c --no-label d --label";
    assert_eq!(named_labels(text), ["release", "needs triage", "7.x: old", "a", "b"]);
    let env = "env:\n  NEXT: \"next release\"\n  LEFT: ${{ inputs.x }}\nrun: |\n  ls -l files\n  gh pr create -l 'ci: skip news' -t x -l plain\n  gh issue edit 1 --add-label \"$NEXT\" --remove-label ${LEFT}\n";
    assert_eq!(named_labels(env), ["next release", "ci: skip news", "plain"]);
}

#[test]
fn a_record_is_taken_out_and_a_file_has_room_for_the_next() {
    let bed = bed("kept");
    let write = |key: &str, value: Value| bed.local.change_kept("x.json", key, |one| { *one = value; Ok(()) }).map_err(|_| ()).unwrap();
    write("b", json!(1));
    write("a", json!(2));
    write("b", Value::Null);
    assert_eq!(bed.local.kept("x.json").map_err(|_| ()).unwrap(), json!({"a": 2}));
    let mut records: Map<String, Value> = (0..MOST + 5).map(|at| (format!("{at:05}"), json!(at))).collect();
    make_room(&mut records, "00000");
    assert!(records.len() == MOST && records.contains_key("00000") && !records.contains_key("00001"));
    let mut large: Map<String, Value> = (0..5).map(|at| (at.to_string(), json!("x".repeat(6 << 20)))).collect();
    make_room(&mut large, "0");
    assert_eq!(large.keys().collect::<Vec<_>>(), ["0", "4"]);
}
