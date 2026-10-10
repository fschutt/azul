//! iso/docs/REVIEW-AZCTL-2026-10.md: one test (or a few) per finding, named after what azctl does
//! right. No Turso, no network: the pure parts of each fix.

use serde_json::json;

use super::out;

// ---- H2 / C1 / H1: a run that stops halfway says what it did ------------------------------------------

#[test]
fn a_run_that_stops_before_changing_anything_answers_with_the_bare_error() {
    let p = out::Progress::new();
    let e = p.fail(out::err(out::UNREACHABLE, "turso did not answer"));
    assert!(e.downcast_ref::<out::HalfDone>().is_none());
    let body = serde_json::to_value(out::error_body(&e)).unwrap();
    assert!(
        body["error"].get("completed").is_none(),
        "no completed list: {body}"
    );
    assert!(
        body["error"].get("next").is_none(),
        "no next command: {body}"
    );
}

#[test]
fn a_run_that_stops_halfway_lists_what_it_did_and_how_to_finish_and_keeps_the_kind_of_its_cause() {
    let mut p = out::Progress::new();
    p.did("created the cloud server n5 (billed by the hour)");
    p.did("registered node n5 in block b1 slot 2");
    p.next("azctl node provision n5 --block b1 --slot 2 --yes");
    let e = p.fail(out::err(
        out::UNREACHABLE,
        "the rescue system did not answer",
    ));
    assert_eq!(
        out::kind_of(&e),
        out::UNREACHABLE,
        "the cause decides the kind"
    );
    let body = serde_json::to_value(out::error_body(&e)).unwrap();
    assert_eq!(
        body["error"]["completed"],
        json!([
            "created the cloud server n5 (billed by the hour)",
            "registered node n5 in block b1 slot 2"
        ])
    );
    assert_eq!(
        body["error"]["next"],
        "azctl node provision n5 --block b1 --slot 2 --yes"
    );
    let msg = body["error"]["message"].as_str().unwrap();
    assert!(msg.contains("stopped halfway"), "{msg}");
    assert!(
        msg.contains("registered node n5 in block b1 slot 2"),
        "{msg}"
    );
    assert!(msg.contains("the rescue system did not answer"), "{msg}");
    assert!(
        msg.contains("azctl node provision n5 --block b1 --slot 2 --yes"),
        "{msg}"
    );
}

#[test]
fn checking_a_result_wraps_only_its_error() {
    let mut p = out::Progress::new();
    p.did("ordered server 1 of 3 (transaction B20261010-1)");
    let ok: anyhow::Result<u32> = p.check(Ok(7));
    assert_eq!(ok.unwrap(), 7);
    let failed: anyhow::Result<u32> = p.check(Err(anyhow::anyhow!("POST timed out")));
    let e = failed.unwrap_err();
    let half = e
        .downcast_ref::<out::HalfDone>()
        .expect("the progress rides along");
    assert_eq!(
        half.completed,
        vec!["ordered server 1 of 3 (transaction B20261010-1)"]
    );
    assert_eq!(p.completed().len(), 1);
}
