use serde_json::json;

use super::*;

/// The whole answer with everything around it, as `azctl db token rotate --stolen ctl --json > new.json` leaves it.
#[test]
fn the_file_is_the_answer_of_the_other_command_as_it_was_written() {
    let answer = json!({
        "contract": 1, "command": "db token rotate", "env": "live", "at": 5,
        "action": "db token rotate", "done": true,
        "result": { "lists": ["fra1-s1"], "papers": { "keys": [], "lists": [] } },
    });
    let read = papers_in(answer.to_string().as_bytes()).unwrap();
    assert_eq!(read, Bundle::default());
}

/// An error document has no papers. Without this a server would get an order with an empty file, and the operator would think that it has the lists.
#[test]
fn an_answer_without_papers_gives_no_server_an_empty_order() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("new.json");
    let failed = json!({ "error": { "kind": "unreachable", "message": "no answer" } });
    let plan = json!({ "dry_run": true, "result": null });
    for answer in [failed, plan] {
        std::fs::write(&file, answer.to_string()).unwrap();
        let why = read(&file).unwrap_err();
        assert_eq!(out::kind_of(&why), out::USAGE, "{answer}");
    }
}

#[test]
fn a_list_that_was_not_taken_stands_out() {
    let why = "another map key signed it".to_string();
    let doc = PapersDoc {
        server: "fra1-s2".to_string(),
        came: PapersCame {
            map: MapCame::WasNotThere,
            lists: vec![ListCame::Took, ListCame::Refused { why }],
        },
    };
    let says = text(&doc);
    assert!(says.contains("list 1: new"), "{says}");
    assert!(
        says.contains("list 2: NOT taken: another map key"),
        "{says}"
    );
    assert!(!says.contains("the map"), "there was none: {says}");
}
