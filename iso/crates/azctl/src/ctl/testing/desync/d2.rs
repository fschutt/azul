//! D2 (ARCH29 9.10.10): Turso rotates all tokens of a database while writes are in flight. Must hold: every write
//! is retried with the new token or dropped and COUNTED; no duplicate row (writes are keyed) (`planning/architecture.md`
//! 4.1: "Turso invalidates all tokens of a database at once ... new tokens for that database for every other node,
//! through the next endpoints document", "a failed write to `fleet`, `tele` or `bulk` is dropped and counted, never
//! fatal"; 1.4 rules 9 and 10).
//!
//! The writer is the node's own event path: `EventQueue` and `send_events` (`azinit` `s3d/status.rs`), the code that
//! writes `node_events` from the heartbeat - bounded, counted, each row keyed (`stmts::node_event_once`). The token's
//! delivery to the node (the endpoints document, S12) is not built: the test hands the new token to the node at a
//! beat of the plan, which is the only thing the delivery decides. A seeded plan places the rotation among the node's
//! beats, a request whose answer is lost (the database applied it), and the beat the new token arrives; the plan is
//! printed with every assertion.

use azinit::s3d::status::{send_events, Delivery, EventQueue, EVENT_QUEUE_MAX};
use azinit::util::logging::Event;
use std::sync::Mutex;

use crate::localdb::Cut;

use super::*;

fn event(n: u64) -> Event {
    Event {
        at: 1_800_000_000 + i64::try_from(n).expect("a small number"),
        level: log::Level::Warn,
        kind: "d2".into(),
        message: format!("event {n}"),
    }
}

/// The rows of node 7 in `node_events`, and how many of them are distinct events.
async fn rows(t: &Turso) -> (i64, i64) {
    let r = t
        .ctl()
        .client
        .query(
            "select count(*) as n, count(distinct at || kind || message) as d from node_events where node_id = 7 and kind = 'd2'",
            args![],
        )
        .await
        .expect("the rows");
    let row = r.first().expect("a count");
    (row.i64("n"), row.i64("d"))
}

/// D2, the property: a node that beats once a second writes one event a beat to `node_events`; Turso rotates
/// every token of the database at a pipeline the plan names, an answer is lost (the row IS written), and the new
/// token reaches the node some beats after the rotation. Every event ends in the database exactly once: none is
/// dropped (a 401 judges no row: the events wait, bounded), none twice (the resend after the lost answer is the
/// same keyed row), and `rows + still queued + dropped-and-counted` is what the node produced.
#[test]
fn d2_every_write_of_a_node_lands_once_when_the_tokens_rotate_and_an_answer_is_lost() {
    world(|_master| async move {
        for seed in 0..8u64 {
            let mut rng = Rng::new(seed);
            let beats = rng.between(8, 16);
            let rotate = rng.between(2, beats - 2);
            let lose = rng.between(1, beats);
            let deliver = rotate + rng.between(1, 3);
            let plan = format!(
                "seed {seed}: {beats} beats, tokens rotated at pipeline {rotate}, answer of pipeline {lose} lost, new token at beat {deliver}"
            );
            let t = Turso::start(1, false).await;
            t.ctl().apply_schema().await.expect("the schema");
            let base = t.pipelines();
            t.rotate_at(base + usize::try_from(rotate).expect("a small number"));
            t.plan()
                .cut_request(usize::try_from(lose).expect("a small number"), Cut::Lose);
            let queue = Mutex::new(EventQueue::new());
            let mut token = t.node_token("n7");
            let mut sent = 0usize;
            for beat in 1..=beats + 4 {
                if beat <= beats {
                    queue.lock().expect("the queue").push(event(beat));
                }
                if beat == deliver {
                    token = t.node_token("n7");
                }
                let client = t.client(Some(token.clone()));
                if let Delivery::Sent(n) = send_events(&client, &queue, 7, 60).await {
                    sent += n;
                }
            }
            let (n, distinct) = rows(&t).await;
            let waiting = queue.lock().expect("the queue").len() as i64;
            assert_eq!(n, distinct, "{plan}: no duplicate row");
            assert_eq!(t.rotations(), 1, "{plan}: the tokens were rotated");
            assert_eq!(waiting, 0, "{plan}: nothing waits after the new token");
            assert_eq!(
                n, beats as i64,
                "{plan}: every event landed once (sent {sent})"
            );
        }
    });
}

/// D2, dropped and COUNTED (4.1: "a failed write is dropped and counted, never fatal"; 1.4 rule 4: everything has
/// a limit): the new token never arrives while the node keeps producing. The queue holds [`EVENT_QUEUE_MAX`] events
/// and drops the oldest, counting each; when the token is back the next batch carries the count, and what is in the
/// database plus what was dropped is what the node produced.
#[test]
fn d2_what_a_node_cannot_write_is_dropped_and_counted_never_silently() {
    world(|_master| async move {
        let t = Turso::start(1, false).await;
        t.ctl().apply_schema().await.expect("the schema");
        let old = t.node_token("n7");
        t.rotate();
        let queue = Mutex::new(EventQueue::new());
        let produced = EVENT_QUEUE_MAX as u64 + 40;
        for n in 1..=produced {
            queue.lock().expect("the queue").push(event(n));
        }
        // refused with 401 at every beat: nothing is judged, nothing leaves, the queue stays at its limit
        for beat in 1..=3 {
            let d = send_events(&t.client(Some(old.clone())), &queue, 7, 60).await;
            assert!(matches!(d, Delivery::Waiting(_)), "beat {beat}: {d:?}");
        }
        assert_eq!(queue.lock().expect("the queue").len(), EVENT_QUEUE_MAX);
        // the new token arrives; the queue drains in batches
        let fresh = t.client(Some(t.node_token("n7")));
        for _ in 0..(EVENT_QUEUE_MAX / 60 + 3) {
            if queue.lock().expect("the queue").is_empty() {
                break;
            }
            send_events(&fresh, &queue, 7, 60).await;
        }
        assert!(
            queue.lock().expect("the queue").is_empty(),
            "the queue drained"
        );
        let (n, distinct) = rows(&t).await;
        assert_eq!(n, distinct, "no duplicate row");
        let told = t
            .ctl()
            .client
            .query(
                "select message from node_events where node_id = 7 and kind = 'events_dropped'",
                args![],
            )
            .await
            .expect("the summary");
        let said = told
            .iter()
            .map(|r| r.str("message"))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            said.contains("40 event(s) dropped"),
            "the drop is counted in the next batch: {said:?}"
        );
        assert_eq!(n as u64 + 40, produced, "rows + dropped = produced");
    });
}
