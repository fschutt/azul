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

fn came(map: MapCame, lists: Vec<ListCame>) -> anyhow::Result<PapersDoc> {
    all_taken(PapersDoc {
        server: "fra1-s2".to_string(),
        came: PapersCame { map, lists },
    })
}

/// The operator goes on after this command, because a token was stolen. An exit code of 0 would tell him that the old lists count nowhere any more.
#[test]
fn a_paper_that_was_not_taken_is_no_success() {
    let refused = || "another map key signed it".to_string();
    let bad = [
        came(MapCame::Took, vec![ListCame::Refused { why: refused() }]),
        came(MapCame::Took, vec![ListCame::TwoOfOneNumber]),
        came(MapCame::Refused { why: refused() }, Vec::new()),
        came(MapCame::NotWritten, vec![ListCame::Took]),
    ];
    for one in bad {
        let why = one.unwrap_err();
        assert_eq!(out::kind_of(&why), out::REFUSED);
        assert!(why.to_string().contains("NOT"), "{why}");
    }
    // the server had them already, or has a newer one
    let had = came(
        MapCame::Older,
        vec![ListCame::Known, ListCame::ServerIsGone],
    );
    assert!(text(&had.unwrap()).contains("fra1-s2 has them"));
}

#[test]
fn a_list_that_was_not_taken_stands_out() {
    let why = "another map key signed it".to_string();
    let lists = vec![ListCame::Took, ListCame::Refused { why }];
    let says = came(MapCame::WasNotThere, lists).unwrap_err().to_string();
    assert!(says.contains("list 1: new"), "{says}");
    assert!(
        says.contains("list 2: NOT taken: another map key"),
        "{says}"
    );
    assert!(!says.contains("the map"), "there was none: {says}");
}
