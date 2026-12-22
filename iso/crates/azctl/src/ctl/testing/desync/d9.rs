//! D9 (ARCH29 9.10.10): a writer crashes between two rows of one change. Must hold: readers never act on
//! half a change (`planning/architecture.md` 4.1 "Flows across databases": "each flow moves one way ... in
//! steps that are harmless to repeat; a flow that stops halfway resumes from its source, and nothing is
//! rolled back", and 1.4 rule 2: a crash at any point).
//!
//! The change is the overflow backend's configuration (`azctl overflow-up`, `Ctl::node_config_set_many`):
//! four signed `node_config` rows - the endpoint, the bucket, the access key and the key's secret sealed to
//! the block - that a node acts on only together (`remote::client` reads all four or none). The writer puts
//! them in ONE transaction; the cut matrix (`testing/cuts.rs`, RF16) cuts every request of the operation
//! three ways - the database fails it, its answer is lost, it never arrives - and after every cut and after
//! the writer's redo a real node's control poll reads the database: it sees none of the four or all of them,
//! never one, two or three. The same matrix holds for any change that is a batch, in any of the eight
//! databases.

use crate::ctl::testing::cuts::{every_cut, Ran, Rig};

use super::*;

/// What the matrix runs: the cluster, a node polling the database, and the change's four rows.
struct Change {
    c: Cluster,
    node: Control,
    rows: Vec<(String, String)>,
}

async fn change(rig: &Rig, master: &MasterKey) -> Change {
    let ctl = Ctl::with_token(&rig.url, None, "trial");
    let c = Cluster::on(ctl, None, master).await;
    let node = c.node_at(azinit::util::http::control_client(&rig.url, None), None);
    let p = format!("remote_s3:{}:", c.block.id);
    let rows = ["endpoint", "bucket", "access_key", "secret_sealed"]
        .into_iter()
        .map(|k| (format!("{p}{k}"), format!("value of {k}")))
        .collect();
    Change { c, node, rows }
}

/// The change, once: the writer's own function, as `overflow-up` calls it.
async fn write(_: &Rig, w: &Change) -> Result<(), String> {
    w.c.ctl
        .node_config_set_many(&w.rows)
        .await
        .map_err(|e| e.to_string())
}

/// What a node reads: none of the four rows or all of them.
async fn whole(_: &Rig, w: &Change) -> Result<(), String> {
    w.node.poll_once().await.map_err(|e| e.to_string())?;
    let st = w.node.get();
    let seen = w
        .rows
        .iter()
        .filter(|(k, _)| st.config(k).is_some())
        .count();
    match seen {
        0 => Ok(()),
        n if n == w.rows.len() => Ok(()),
        n => Err(format!(
            "a node reads {n} of the change's {} rows: half a change",
            w.rows.len()
        )),
    }
}

/// The rows the database holds for the change, as one text.
async fn held(_: &Rig, w: &Change) -> String {
    match w
        .c
        .ctl
        .client
        .query(
            "select key, value from node_config where key like 'remote_s3:%' order by key",
            args![],
        )
        .await
    {
        Ok(rows) => rows
            .iter()
            .map(|r| format!("{}={}", r.str("key"), r.str("value")))
            .collect::<Vec<_>>()
            .join(";"),
        Err(e) => format!("unread: {e}"),
    }
}

/// D9, the property: a change of four rows written by a writer that is cut at any request - failed, its
/// answer lost, never arrived - and asks again, is whole for a node after each cut and after the redo, and
/// the rows the redo leaves are the rows of a clean run.
#[test]
fn d9_a_node_never_reads_half_of_a_change_of_four_rows_whatever_cut_the_writer() {
    world(|master| async move {
        let ran = every_cut(
            "node_config_set_many",
            async |rig: &Rig| change(rig, &master).await,
            write,
            write,
            whole,
            held,
        )
        .await;
        assert!(ran.requests >= 2, "{ran:?}");
        assert_eq!(
            ran,
            Ran {
                requests: ran.requests,
                runs: ran.requests * 3
            },
            "every request is cut three ways"
        );
    });
}
