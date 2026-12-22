use serde_json::json;

use super::*;

#[test]
fn a_pong_tells_what_a_machine_takes_and_an_older_one_takes_nothing() {
    let facts = facts_of(&json!({"t": "pong", "ci": pong_part(None, 4, 1)}));
    assert_eq!((facts.protocol, facts.slots, facts.closed.as_str()), (ci_ask::PROTOCOL, 4, ""));
    assert_eq!(facts.engine, crate::ci_cache::engine_mark());
    assert_eq!(facts_of(&json!({"ci": pong_part(None, 2, 2)})).closed, "it runs 2 jobs already");
    let old = facts_of(&json!({"t": "pong", "v": 1}));
    assert_eq!((old.protocol, old.slots), (0, 0));
    let odd = facts_of(&json!({"ci": {"v": 1, "slots": 100000, "load": -3.0}}));
    assert_eq!((odd.slots, odd.load), (crate::ci_box::MOST_SLOTS, 0.0));
}

#[test]
fn the_files_of_a_job_are_the_checkout_and_what_it_was_given() {
    let dir = super::super::scratch("cinet");
    let (src, given) = (dir.join("src"), dir.join("art"));
    std::fs::create_dir_all(src.join("a")).unwrap();
    std::fs::create_dir_all(given.join("out")).unwrap();
    std::fs::write(src.join("a/x"), "x").unwrap();
    std::fs::write(given.join("out/bin"), "bin").unwrap();
    let index = dir.join("index");
    write_index(&src, &["a/x".to_string()], &index).unwrap();
    let parts = Parts { src: src.clone(), index: index.clone(), given: vec![given.clone()] };
    let (manifest, paths) = files_of(&parts).unwrap();
    let names: Vec<&str> = manifest.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(names, ["a/x", ".azci-given/0/out/bin"]);
    assert!(manifest.entries.iter().all(|e| paths[&e.id].is_file()));
    assert!(files_of(&Parts { index: dir.join("none"), ..parts }).is_err(), "a list that is gone sends nothing");
}
