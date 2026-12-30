use super::*;

/// `ok` is a promise: `azctl test native` compares the folders of two computers after it. So nothing that a pass
/// left undone may stand beside it.
#[test]
fn a_pass_that_left_something_undone_never_says_ok() {
    let answer = |held: &[String], change: fn(&mut SyncReport)| {
        let mut report = SyncReport::default();
        report.files_up = 2;
        change(&mut report);
        said(Path::new("/anna/folder"), &report, &left(held, &report)).0
    };
    let whole = answer(&[], |_| {});
    assert_eq!(
        (&whole["ok"], &whole["up"], &whole["why"]),
        (&json!(true), &json!(2), &json!(null))
    );

    let undone: [fn(&mut SyncReport); 9] = [
        |r| r.errors.push(String::from("a.txt")),
        |r| {
            r.skipped
                .push((String::from("a.txt"), String::from("its name")))
        },
        |r| r.conflicts.push(String::from("a.txt")),
        |r| r.changed_during_sync.push(String::from("a.txt")),
        |r| r.cloud_only.push(String::from("a.txt")),
        |r| r.held_back.push(String::from("a.txt")),
        |r| r.newer_format.push(String::from("a.txt")),
        |r| r.refused = Some(String::from("no folder")),
        |r| r.cancelled = true,
    ];
    for (number, change) in undone.into_iter().enumerate() {
        let answer = answer(&[], change);
        assert_eq!(
            (&answer["ok"], &answer["why"]),
            (&json!(false), &json!("unfinished")),
            "case {number}"
        );
    }
    assert_eq!(answer(&[String::from("a.txt")], |_| {})["ok"], json!(false));
}
