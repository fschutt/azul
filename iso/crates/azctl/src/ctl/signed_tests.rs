//! Whose rows count: what somebody who can write the control database does with the tables of the
//! servers and the clusters, and what azctl makes of it.

use std::path::Path;

use azlin_proto::master::{GenerationRow, MasterKey};
use azlin_proto::pins::gate::kit::{Debt, Gate};
use azlin_proto::pins::gate::{Allow, Needle, Root};

use super::super::backup::{restore_recorded_held, OldMaster, Restorable};
use super::super::faulty_db_tests::sign_rows;
use super::super::keychain::tests::{run_with, Counting};
use super::super::keychain::KeyStore;
use super::super::schema::tests::with_db_vars;
use super::super::strangers::{self, Step};
use super::*;

/// The token master in the operator's keychain.
fn master() -> MasterKey {
    MasterKey::new(0, [3; 32])
}

/// Server `id` of the cluster 1, which stands at `10.0.0.<id>`.
fn server(id: i64) -> Node {
    Node {
        id,
        block_id: 1,
        slot: u32::try_from(id).expect("a small number"),
        name: format!("n{id}"),
        sign_pubkey: format!("sign{id}"),
        mesh_id: String::new(),
        box_pubkey: format!("box{id}"),
        cluster_addr: format!("10.0.0.{id}:7000"),
        public_url: format!("https://n{id}.test"),
        desired_release: None,
        created_at: 1,
        ipv4: Some(format!("203.0.113.{id}")),
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    }
}

/// `f` with a control database that has the cluster b1 and its servers n1 and n2, written by azctl.
fn with_two_servers<F, Fut>(dir: &Path, f: F)
where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    with_db_vars(dir, "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.expect("the schema");
        write(&ctl, "insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values(1, 'b1', 'http://b1.test', 'box', 2, 1, 'local', 1)").await;
        sign_rows(&ctl).await;
        put(&ctl, &master(), &server(1), 10).await;
        put(&ctl, &master(), &server(2), 10).await;
        f(ctl).await;
    });
}

/// What somebody with a token of the database does: he writes what he likes.
async fn write(ctl: &Ctl, sql: &str) {
    ctl.client
        .execute(sql, vec![])
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// The row of `node` at `version`, signed by `by`.
async fn put(ctl: &Ctl, by: &MasterKey, node: &Node, version: i64) {
    ctl.client
        .transaction(&[rowsig::node_insert(by, node, version)])
        .await
        .expect("the row");
}

async fn names(ctl: &Ctl) -> Vec<String> {
    ctl.nodes(None)
        .await
        .expect("the servers")
        .iter()
        .map(|n| n.name.clone())
        .collect()
}

/// Why the row of server `id` is left out.
async fn why(ctl: &Ctl, id: i64) -> Option<NotOurs> {
    let found = ctl.nodes_by_id(&[id]).await.expect("a read");
    found.strangers.first().map(|s| s.why)
}

/// `r` failed, with this kind.
fn kind<T>(r: anyhow::Result<T>) -> &'static str {
    match r {
        Ok(_) => "no error",
        Err(e) => out::kind_of(&e),
    }
}

/// He adds a server of his own: without a signature, and with the signature of a key of his own.
#[test]
fn a_planted_server_is_none_of_ours() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        write(&ctl, "insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, ipv4, created_at) values(8, 1, 8, 'n8', 'his', 'his', '198.51.100.8:7000', 'https://n8', '198.51.100.8', 1)").await;
        put(&ctl, &MasterKey::new(0, [9; 32]), &server(9), 1).await;
        assert_eq!(names(&ctl).await, ["n1", "n2"]);
        assert_eq!(why(&ctl, 8).await, Some(NotOurs::Signature));
        assert_eq!(why(&ctl, 9).await, Some(NotOurs::Signature));
        // by name it is an error, and a step that needs the whole list does not run
        assert_eq!(kind(ctl.node_by_name("n8").await), out::REFUSED);
        assert_eq!(kind(ctl.signed_node(9).await), out::REFUSED);
        assert_eq!(kind(ctl.all_nodes(None).await), out::REFUSED);
        assert_eq!(kind(ctl.all_nodes(Some(1)).await), out::REFUSED);
    });
}

/// He writes his own key or address into the row of one of our servers.
#[test]
fn a_changed_row_is_none_of_ours() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        assert_eq!(names(&ctl).await, ["n1", "n2"]);
        write(&ctl, "update nodes set box_pubkey = 'his' where id = 1").await;
        write(&ctl, "update nodes set ipv4 = '198.51.100.8' where id = 2").await;
        assert!(names(&ctl).await.is_empty());
        assert_eq!(why(&ctl, 1).await, Some(NotOurs::Signature));
        assert_eq!(why(&ctl, 2).await, Some(NotOurs::Signature));
        // the cluster's row in the same way
        assert!(ctl.block_by_name("b1").await.is_ok());
        write(&ctl, "update blocks set box_pubkey = 'his' where id = 1").await;
        assert_eq!(kind(ctl.block_by_name("b1").await), out::REFUSED);
        assert_eq!(kind(ctl.all_blocks().await), out::REFUSED);
        assert!(ctl.blocks().await.expect("a read").is_empty());
    });
}

/// A name goes into entries of the keychain and into arguments of programs, an address into rules of
/// a firewall. Such a row counts for nobody, also with a good signature.
#[test]
fn a_name_or_an_address_that_is_none_is_refused_at_the_read() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        for (id, name) in [
            (3, "../../live/token"),
            (4, "$(reboot)"),
            (5, "-oProxyCommand"),
        ] {
            let node = Node {
                name: name.to_string(),
                ..server(id)
            };
            put(&ctl, &master(), &node, 1).await;
            assert_eq!(why(&ctl, id).await, Some(NotOurs::Name), "{name}");
        }
        for (id, ip) in [(6, "0.0.0.0/0"), (7, "203.0.113.7; reboot")] {
            let node = Node {
                ipv4: Some(ip.to_string()),
                ..server(id)
            };
            put(&ctl, &master(), &node, 1).await;
            assert_eq!(why(&ctl, id).await, Some(NotOurs::Address), "{ip}");
        }
        assert_eq!(names(&ctl).await, ["n1", "n2"]);
    });
}

/// Server n2 was replaced. He kept a copy of its row, whose signature is still good, and puts it
/// back: azctl would hand the server that was thrown out the keys once more.
#[test]
fn the_row_of_a_removed_server_does_not_come_back() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        assert_eq!(names(&ctl).await, ["n1", "n2"]);
        let now = azlin_proto::units::UnixSecs::new(100);
        let mut removal = super::super::fleet::remove_node_stmts(2);
        removal.push(rowsig::node_removed_stmt(&master(), 2, now));
        ctl.client.transaction(&removal).await.expect("removed");
        assert_eq!(names(&ctl).await, ["n1"]);
        put(&ctl, &master(), &server(2), 10).await;
        assert_eq!(names(&ctl).await, ["n1"]);
        assert_eq!(why(&ctl, 2).await, Some(NotOurs::Removed));
        // he deletes the word about the removal too: this computer has read it
        write(&ctl, "delete from node_config where key = 'node_removed:2'").await;
        assert_eq!(why(&ctl, 2).await, Some(NotOurs::Removed));
        assert_eq!(kind(ctl.node_by_name("n2").await), out::REFUSED);
    });
}

/// n1 moved to another address. He puts the row from before the move back.
#[test]
fn an_older_row_of_a_server_does_not_come_back() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        write(&ctl, "delete from nodes where id = 1").await;
        let moved = Node {
            ipv4: Some("203.0.113.77".to_string()),
            ..server(1)
        };
        put(&ctl, &master(), &moved, 20).await;
        assert_eq!(names(&ctl).await, ["n1", "n2"]);
        write(&ctl, "delete from nodes where id = 1").await;
        put(&ctl, &master(), &server(1), 10).await;
        assert_eq!(why(&ctl, 1).await, Some(NotOurs::Older));
        assert_eq!(names(&ctl).await, ["n2"]);
    });
}

/// He deletes the row of n2. A step that takes the list for all servers there are would wipe n2, or
/// shut the others' firewalls to it.
#[test]
fn a_deleted_row_stops_what_needs_every_server() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        assert_eq!(ctl.all_nodes(None).await.expect("both").len(), 2);
        write(&ctl, "delete from nodes where id = 2").await;
        let e = ctl.all_nodes(None).await.expect_err("n2 is missing");
        assert_eq!(out::kind_of(&e), out::REFUSED);
        assert!(format!("{e:#}").contains("server number 2"), "{e:#}");
        // for one cluster too: its free places and its map are read off the list
        assert_eq!(kind(ctl.all_nodes(Some(1)).await), out::REFUSED);
    });
}

/// He deletes the row of a cluster. The step that matches the load balancers with the clusters would
/// delete the load balancer and the DNS records of the one that is missing.
#[test]
fn a_deleted_cluster_stops_what_needs_every_cluster() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        assert_eq!(ctl.all_blocks().await.expect("b1").len(), 1);
        // the database lets no cluster go that has servers, so their rows go first
        write(&ctl, "delete from nodes").await;
        write(&ctl, "delete from blocks where id = 1").await;
        let e = ctl.all_blocks().await.expect_err("b1 is missing");
        assert_eq!(out::kind_of(&e), out::REFUSED);
        assert!(format!("{e:#}").contains("cluster number 1"), "{e:#}");
        // its number is not given to the next one
        assert_eq!(ctl.next_block_id().await.expect("a number"), 2);
        // the owner set the database back himself, to a state without the cluster
        let answer = strangers::run(&ctl, Step::TakeBack, true, true)
            .await
            .expect("a plan");
        assert!(
            answer.text().contains("cluster 1 (no row)"),
            "{}",
            answer.text()
        );
        assert_eq!(
            kind(ctl.all_blocks().await),
            out::REFUSED,
            "a plan changes nothing"
        );
        strangers::run(&ctl, Step::TakeBack, false, true)
            .await
            .expect("taken back");
        assert!(ctl.all_blocks().await.expect("no cluster").is_empty());
        assert_eq!(ctl.next_block_id().await.expect("a number"), 2);
    });
}

/// He plants rows before a backup is made: an old version of n2, and a server that never was. The
/// owner restores the backup. Neither row may change what this computer remembers.
#[test]
fn a_planted_row_in_a_backup_changes_no_memory() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        write(&ctl, "delete from nodes").await;
        put(&ctl, &master(), &server(1), 20).await;
        put(&ctl, &master(), &server(2), 20).await;
        assert_eq!(names(&ctl).await, ["n1", "n2"]);
        // what the restore wrote: n1 as it was before, and the two planted rows
        write(&ctl, "delete from nodes").await;
        put(&ctl, &master(), &server(1), 10).await;
        put(&ctl, &MasterKey::new(0, [9; 32]), &server(2), 1).await;
        put(&ctl, &MasterKey::new(0, [9; 32]), &server(77), 1).await;
        ctl.take_restored()
            .await
            .expect("the memory follows the backup");
        assert_eq!(names(&ctl).await, ["n1"], "the restored row of n1 counts");
        // an old row of n2 with our signature counts no more than before
        write(&ctl, "delete from nodes where id in (2, 77)").await;
        put(&ctl, &master(), &server(2), 10).await;
        assert_eq!(why(&ctl, 2).await, Some(NotOurs::Older));
        // and nobody misses the server that never was
        write(&ctl, "delete from nodes where id = 2").await;
        put(&ctl, &master(), &server(2), 20).await;
        assert_eq!(ctl.all_nodes(None).await.expect("n1 and n2").len(), 2);
    });
}

/// Whoever holds the keys of the off-site store puts a backup there that he signed, with a row that
/// gives his key to the server n3. The question before the restore calls the maker our server only
/// when our token master signed that row.
#[test]
fn a_backup_is_of_our_server_only_by_our_signature() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        let ctl = &ctl;
        let key = ed25519_dalek::SigningKey::from_bytes(&[21; 32]);
        let mut n3 = server(3);
        n3.sign_pubkey = azlin_proto::b64(key.verifying_key().as_bytes());
        let key = &key;
        let question = || async move {
            let backup = azlin_proto::backup::read_export(&ctl.client, "trial", 1)
                .await
                .expect("the backup");
            let packed = super::super::backup::encode(&backup).expect("packed");
            super::super::backup::open(&azlin_proto::backup::sign(&packed, key))
                .expect("signed")
                .other_maker()
                .expect("the keychain is read")
                .expect("not this computer")
                .to_string()
        };
        put(ctl, &master(), &n3, 10).await;
        let said = question().await;
        assert!(said.contains("the backup of trial"), "{said}");
        assert!(said.contains("the server n3, whose row"), "{said}");
        assert!(!said.contains("removed since"), "{said}");
        // n3 was thrown out: it still has its key
        super::super::seen::Memory::of("trial")
            .change(|seen| seen.remove(3))
            .await
            .expect("remembered");
        let said = question().await;
        assert!(said.contains("n3, which was removed since"), "{said}");
        // a memory that does not read is said, and the question is still asked
        let memory = super::super::config::config_dir().join("seen-servers");
        std::fs::write(memory.join("trial.json"), "{").expect("a damaged file");
        let said = question().await;
        assert!(said.contains("removed since is not known"), "{said}");
        write(ctl, "delete from nodes where id = 3").await;
        put(ctl, &MasterKey::new(0, [9; 32]), &n3, 10).await;
        let said = question().await;
        assert!(said.contains("anybody may have made"), "{said}");
    });
}

/// A backup of a database with the cluster b1 and its servers n1 and n2, which [`master`] signed.
fn backup_of_two_servers() -> Export {
    let dir = tempfile::tempdir().expect("a folder");
    let made = std::cell::RefCell::new(None);
    let keep = &made;
    with_two_servers(dir.path(), |ctl| async move {
        let backup = azlin_proto::backup::read_export(&ctl.client, "trial", 1)
            .await
            .expect("the backup");
        keep.replace(Some(backup));
    });
    made.take().expect("the backup")
}

/// `backup` as this computer made it: its restore asks nothing about the maker.
fn made_here(backup: &Export) -> Restorable {
    let packed = super::super::backup::encode(backup).expect("packed");
    let file = super::super::backup::signed("trial", &packed).expect("signed here");
    super::super::backup::open(&file)
        .expect("a good signature")
        .for_restore(None)
        .expect("made by this computer")
}

/// The computer is lost. On the new one `azctl init` made a token master, because the keychain had
/// none. It signed no server of the backup: the restore went through, and afterwards azctl left out
/// every server and cluster. Now it stops before the first write and says which key is the right one.
/// When that key is lost too, the person says so: the data comes back, the servers are left out.
#[test]
fn a_backup_of_another_token_master_is_restored_only_when_that_one_is_lost() {
    let mut backup = backup_of_two_servers();
    let new = tempfile::tempdir().expect("a folder");
    let another = MasterKey::new(0, [9; 32]).entry();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", another)];
    with_db_vars(new.path(), "trial", &vars, |ctl| async move {
        let ours = made_here(&backup);
        let (ctl, ours) = (&ctl, &ours);
        let restore = |old| restore_recorded_held(ctl, ours, false, old, "x", None);
        let e = restore(OldMaster::Needed)
            .await
            .expect_err("no server is ours");
        assert_eq!(out::kind_of(&e), out::REFUSED);
        let said = format!("{e:#}");
        for part in [
            "none of the servers (2) and clusters (1)",
            "`trial/token-master`",
            "--token-master-lost",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
        let tables = ctl
            .client
            .query(
                "select count(*) as n from sqlite_master where type = 'table'",
                vec![],
            )
            .await
            .expect("a count");
        assert_eq!(tables.first().map(|r| r.i64("n")), Some(0), "it wrote");

        restore(OldMaster::Lost).await.expect("the restore");
        let rows = ctl
            .client
            .query("select count(*) as n from nodes", vec![])
            .await
            .expect("the table is back");
        assert_eq!(rows.first().map(|r| r.i64("n")), Some(2));
        assert!(names(ctl).await.is_empty(), "their signature is not ours");
        assert_eq!(kind(ctl.node_by_name("n1").await), out::REFUSED);
        // the servers of another environment never count here: their data is wanted
        backup.env = "live".into();
        assert_eq!(
            ctl.can_take(&backup)
                .expect("a backup of another environment"),
            SignedBy::ThisMaster
        );
    });
}

/// The new computer has no token master at all. The refusal names the entry to copy from the old
/// computer. That is no help to a person who has just said that the old one is lost: he is told to
/// make a new one.
#[test]
fn a_restore_without_a_token_master_asks_for_a_new_one_when_the_old_one_is_lost() {
    let backup = backup_of_two_servers();
    let new = tempfile::tempdir().expect("a folder");
    with_db_vars(new.path(), "trial", &[], |ctl| async move {
        let ours = made_here(&backup);
        for (old, way) in [
            (OldMaster::Needed, "copy `trial/token-master`"),
            (OldMaster::Lost, "Make a new one first: `azctl init`"),
        ] {
            let e = restore_recorded_held(&ctl, &ours, false, old, "x", None)
                .await
                .expect_err("no token master here");
            assert_eq!(out::kind_of(&e), out::NOT_CONFIGURED);
            let said = format!("{e:#}");
            assert!(said.contains(way), "{way}: {said}");
        }
        let tables = ctl
            .client
            .query(
                "select count(*) as n from sqlite_master where type = 'table'",
                vec![],
            )
            .await
            .expect("a count");
        assert_eq!(tables.first().map(|r| r.i64("n")), Some(0), "it wrote");
    });
}

/// The person did what the refusal said and copied the right token master over the wrong one by hand.
/// The public half of the wrong one was still beside it, and the check looked only there: it refused
/// again and again.
#[test]
fn a_token_master_that_was_copied_over_a_wrong_one_is_the_one_that_counts() {
    let backup = backup_of_two_servers();
    let dir = tempfile::tempdir().expect("a folder");
    let store = std::sync::Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
    let (name, public) = ("trial/token-master", "trial/token-master.pub");
    keychain::set(name, &MasterKey::new(0, [9; 32]).entry()).expect("kept");
    let ctl = Ctl::with_token("libsql://127.0.0.1:1?tls=0", None, "trial");
    let found = ctl.can_take(&backup).expect("the keychain is read");
    assert!(matches!(found, SignedBy::AnotherMaster(_)), "{found:?}");
    let wrong = store.held(public).expect("a public half");
    // the same program goes on, and has the wrong key in its memory
    store.set(name, &master().entry()).expect("kept");
    assert_eq!(store.held(public).as_ref(), Some(&wrong), "not copied");
    let found = ctl.can_take(&backup).expect("the keychain is read");
    assert_eq!(found, SignedBy::ThisMaster);
    assert_ne!(store.held(public), Some(wrong), "the half is renewed");
    // an owner who does not unlock the key gets no answer, neither yes nor no
    keychain::set(name, &MasterKey::new(0, [9; 32]).entry()).expect("kept");
    store.lock_up_item(Some(name));
    assert_eq!(kind(ctl.can_take(&backup)), out::FAILED);
}

/// The memory of this computer is damaged. The restore finds that out before its first write.
#[test]
fn a_memory_that_does_not_read_stops_a_restore_before_it_writes() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |mut ctl| async move {
        let backup = azlin_proto::backup::read_export(&ctl.client, "trial", 1)
            .await
            .expect("the backup");
        assert_eq!(
            ctl.can_take(&backup).expect("our servers"),
            SignedBy::ThisMaster
        );
        // the memory in its file, as a run outside of the tests has it
        ctl.seen = super::super::seen::Memory::of("trial");
        ctl.can_take(&backup).expect("no file yet");
        let memory = super::super::config::config_dir().join("seen-servers");
        std::fs::create_dir_all(&memory).expect("the folder of the memory");
        std::fs::write(memory.join("trial.json"), "{").expect("a damaged file");
        assert_eq!(kind(ctl.can_take(&backup)), out::FAILED);
    });
}

/// He deletes the last row and empties the table in which SQLite counts the numbers it gave. A new
/// server with the number of an old one would be taken for it.
#[test]
fn a_number_is_given_once_although_the_database_forgot_it() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        assert_eq!(names(&ctl).await, ["n1", "n2"]);
        write(&ctl, "delete from nodes").await;
        write(&ctl, "delete from sqlite_sequence").await;
        assert_eq!(ctl.next_node_id().await.expect("a number"), 3);
        // the number of a server that was removed is not free either
        ctl.seen.change(|seen| seen.remove(9)).await.expect("kept");
        assert_eq!(ctl.next_node_id().await.expect("a number"), 10);
    });
}

/// He empties the table that names the generations of the token master. azctl once took that for a
/// database from before the signatures and signed whatever rows were there.
#[test]
fn an_emptied_table_of_generations_makes_no_row_ours_and_signs_none() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        let planted = "insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(8, 1, 8, 'n8', 'his', 'his', '198.51.100.8:7000', 'https://n8', 1)";
        write(&ctl, planted).await;
        write(&ctl, "drop trigger master_generations_never_deleted").await;
        write(&ctl, "delete from master_generations").await;
        assert_eq!(kind(ctl.row_signers().await), out::REFUSED);
        assert_eq!(kind(ctl.signer().await), out::REFUSED);
        assert_eq!(kind(ctl.ensure_generations(&master()).await), out::REFUSED);
        assert_eq!(
            names(&ctl).await,
            ["n1", "n2"],
            "the keychain says who counts"
        );
        assert_eq!(why(&ctl, 8).await, Some(NotOurs::Signature));
        // and with his own key in the place of ours
        let his = GenerationRow::root(&MasterKey::new(0, [9; 32]), 1);
        ctl.client
            .execute(
                super::super::control::INSERT_GENERATION,
                super::super::control::generation_args(&his),
            )
            .await
            .expect("his generation");
        assert_eq!(kind(ctl.row_signers().await), out::REFUSED);
        assert_eq!(names(&ctl).await, ["n1", "n2"]);
    });
}

/// A computer whose keychain has no token master can tell no row of ours from another one.
#[test]
fn without_a_token_master_no_row_counts() {
    let dir = tempfile::tempdir().expect("a folder");
    with_db_vars(dir.path(), "trial", &[], |ctl| async move {
        ctl.apply_schema().await.expect("the schema");
        assert!(ctl
            .nodes(None)
            .await
            .expect("no rows, no question")
            .is_empty());
        write(&ctl, "insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values(1, 'b1', 'http://b1.test', 'box', 2, 1, 'local', 1)").await;
        put(&ctl, &master(), &server(1), 1).await;
        assert_eq!(kind(ctl.nodes(None).await), out::NOT_CONFIGURED);
        assert_eq!(kind(ctl.node_by_name("n1").await), out::NOT_CONFIGURED);
    });
}

/// `node strangers --remove` deletes what somebody else wrote, and not the row of our own server
/// that he spoiled: that one is put back from a backup.
#[test]
fn removing_the_strangers_leaves_our_own_servers_alone() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        assert_eq!(names(&ctl).await, ["n1", "n2"]);
        put(&ctl, &MasterKey::new(0, [9; 32]), &server(9), 1).await;
        write(&ctl, "update nodes set box_pubkey = 'his' where id = 2").await;
        let answer = strangers::run(&ctl, Step::Remove, true, true)
            .await
            .expect("a plan");
        assert!(answer.text().contains("9 n9"), "{}", answer.text());
        assert_eq!(
            why(&ctl, 9).await,
            Some(NotOurs::Signature),
            "a plan deletes no row"
        );
        strangers::run(&ctl, Step::Remove, false, true)
            .await
            .expect("removed");
        assert_eq!(why(&ctl, 9).await, None);
        assert_eq!(
            why(&ctl, 2).await,
            Some(NotOurs::Signature),
            "n2's row is still there"
        );
        assert_eq!(names(&ctl).await, ["n1"]);
    });
}

/// The owner set the database back himself: `--take-back` takes the older rows, and forgets a
/// server whose row is gone.
#[test]
fn the_owner_who_set_the_database_back_takes_the_older_rows() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        write(&ctl, "delete from nodes where id = 1").await;
        put(&ctl, &master(), &server(1), 20).await;
        assert_eq!(names(&ctl).await, ["n1", "n2"]);
        write(&ctl, "delete from nodes").await;
        put(&ctl, &master(), &server(1), 10).await;
        assert!(names(&ctl).await.is_empty());
        strangers::run(&ctl, Step::TakeBack, false, true)
            .await
            .expect("taken back");
        assert_eq!(names(&ctl).await, ["n1"]);
        assert_eq!(ctl.all_nodes(None).await.expect("n2 is forgotten").len(), 1);
    });
}

/// How often `line` reads the tables of the servers, the clusters or the map's keys. A `delete` is
/// no read.
fn reads(line: &str) -> usize {
    ["nodes", "blocks", "map_keys"]
        .iter()
        .flat_map(|table| ["from ", "join "].map(|word| format!("{word}{table}")))
        .map(|text| {
            line.match_indices(&text)
                .filter(|(at, _)| {
                    let after = line[at + text.len()..].chars().next();
                    let whole = after.is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
                    whole && !line[..*at].ends_with("delete ")
                })
                .count()
        })
        .sum()
}

/// Every read of these tables goes through `signed.rs`, which checks the signature of each row. A
/// statement elsewhere fails here with its file and its line, or says why it needs no check.
#[test]
fn the_rows_of_servers_are_read_in_one_module() {
    Gate {
        name: "a read of the servers' or the clusters' rows beside signed.rs",
        roots: &[Root {
            dir: "iso/crates/azctl/src",
            min_files: 100,
        }],
        needles: vec![Needle::line(
            "rows-of-servers",
            reads,
            &[
                "ctl.client.query(\"select * from nodes where id = ?\", args).await?;",
                "\"select s.release from node_status s join nodes n on n.id = s.node_id\"",
                "\"select box_pubkey from blocks\"",
            ],
            &[
                "Stmt::new(\"delete from nodes where id = ?\", args![id]),",
                "\"select * from node_status\"",
                "\"select node_id from block_keys\"",
                "ctl.nodes(None).await?;",
            ],
        )],
        allows: &[
            Allow::file(
                "iso/crates/azctl/src/ctl/signed.rs",
                "the module that checks every row it reads",
            ),
            Allow::file(
                "iso/crates/azctl/src/ctl/approvers.rs",
                "a row can only add an image that a new list of approvers must still allow, which refuses the list",
            ),
            Allow::file(
                "iso/crates/azctl/src/ctl/setup.rs",
                "the page of the set-up counts rows and shows the keys beside the keychain's own",
            ),
        ],
        debt: Debt::None,
    }
    .run();
}
