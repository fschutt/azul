use super::*;

fn names(all: &[&str]) -> Vec<Arc<str>> {
    all.iter().map(|name| Arc::from(*name)).collect()
}

#[test]
fn a_write_makes_what_was_asked_before_it_old_and_nothing_else() {
    let written = Written::default();
    let asked = written.now();
    assert_eq!(written.last(&names(&["posts"])), 0);
    written.write(["posts"].into_iter(), 1);
    assert!(written.last(&names(&["posts", "options"])) > asked);
    assert_eq!(written.last(&names(&["options"])), 0);
    let later = written.now();
    assert!(written.last(&names(&["posts"])) < later);
    written.all_changed(0);
    assert!(written.last(&names(&["options"])) > later, "a write that names no table is one to all of them");
}

#[test]
fn a_commit_shows_the_writes_of_the_last_minutes() {
    let written = Written::default();
    written.write(["posts"].into_iter(), 1_000);
    written.write(["terms"].into_iter(), 700_000);
    let asked = written.now();
    assert_eq!(written.commits(710_000), Some(names(&["terms"])));
    assert!(written.last(&names(&["terms"])) > asked && written.last(&names(&["posts"])) < asked);
}

#[test]
fn names_that_are_made_up_fill_no_memory() {
    let written = Written::default();
    let all: Vec<String> = (0..MOST_TABLES + 10).map(|at| format!("t{at}")).collect();
    for name in &all {
        written.write([name.as_str()].into_iter(), 1);
    }
    let asked = written.now();
    written.write(["another"].into_iter(), 2);
    assert!(written.last(&names(&["never-seen"])) > asked, "over the limit every table counts as written");
    assert!(written.tables.read().unwrap().len() <= MOST_TABLES);
}

#[test]
fn an_earlier_note_that_comes_late_does_not_hide_a_later_one() {
    let mark = Mark::default();
    let rows = Rows(vec![super::super::rows::Condition { column: "id".to_string(), values: vec!["5".to_string()] }]);
    mark.note(9, 1, Some(&rows));
    mark.note(5, 1, Some(&rows));
    assert!(mark.is_newer(7, Some(&rows)));
}
