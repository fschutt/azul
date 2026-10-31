//! M11: a fenced node keeps the block's box key. `block rekey` (every fence runs it) gives the
//! block a new one and seals everything again to it, so the old key opens nothing the block
//! holds from then on, and the nodes that stay open all of it.

use azlin_proto::args;
use azlin_proto::creds::Perms;
use azlin_proto::keys::{seal_to_b64, BoxKey};
use azlin_proto::master::MasterKey;
use azlin_proto::node_toml::{Dev, Ports};

use super::*;

fn opens(key: &BoxKey, sealed: &str) -> Option<Vec<u8>> {
    key.unseal_b64(sealed).ok()
}

#[test]
fn a_rekeyed_block_seals_everything_again_to_a_key_the_fenced_node_does_not_have() {
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (block, old) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let mut added = Vec::new();
        for (slot, name, addr, url) in [
            (0, "n1", "10.0.0.1:7000", "http://n1.test"),
            (1, "n2", "10.0.0.2:7000", "http://n2.test"),
        ] {
            let (n, toml) = ctl
                .node_add(
                    &block,
                    &old,
                    slot,
                    name,
                    addr,
                    url,
                    None,
                    None,
                    Some("a token".into()),
                    Ports::default(),
                    Vec::new(),
                    None,
                    Dev::default(),
                )
                .await
                .unwrap();
            added.push((n, toml));
        }
        let stays = added[0].1.clone();
        let gone = added[1].0.clone();
        let bucket = ctl
            .bucket_create(
                "bk1",
                &block,
                azlin_proto::units::ByteSize::gib(1),
                false,
                azlin_proto::units::Days::new(14),
            )
            .await
            .unwrap();
        let (akid, secret) = ctl
            .key_create(&bucket, &block, Perms::Rw, 86_400)
            .await
            .unwrap();
        let tls = seal_to_b64(&block.box_pubkey, b"the TLS key").unwrap();
        ctl.client
            .execute_many(&[rowsig::tls_cert_upsert(
                &master, block.id, "CHAIN", &tls, 9_999, 1,
            )])
            .await
            .unwrap();
        let remote = format!("remote_s3:{}:secret_sealed", block.id);
        let rs = seal_to_b64(&block.box_pubkey, b"remote secret").unwrap();
        ctl.node_config_set(&remote, &rs).await.unwrap();
        // the fence
        ctl.client
            .transaction(&super::super::fleet::remove_node_stmts(gone.id))
            .await
            .unwrap();
        let r = ctl.block_rekey(&block).await.unwrap();
        assert_eq!(
            (r.nodes, r.epochs, r.access_keys, r.certs, r.config),
            (1, 3, 1, 1, 1),
            "{r:?}"
        );
        let new = ctl.block_key("b1").unwrap();
        assert_ne!(new.public_b64(), old.public_b64());
        let b = ctl.block_by_name("b1").await.unwrap();
        assert_eq!(b.box_pubkey, new.public_b64());
        let row = ctl
            .client
            .query("select * from blocks where id = ?", args![block.id])
            .await
            .unwrap();
        let sig = azlin_proto::control::rows::row_sig(row.first().unwrap());
        assert!(
            rowsig::block_signed(std::slice::from_ref(&master), &b, &sig),
            "signed anew"
        );
        // the node that stays opens the new key; the fenced one has no row
        let node_box = BoxKey(stays.seed.box_secret());
        let keys_rows = ctl
            .client
            .query(
                "select node_id, sealed_key from block_keys where block_id = ?",
                args![block.id],
            )
            .await
            .unwrap();
        assert_eq!(keys_rows.len(), 1);
        let k = opens(&node_box, &keys_rows.first().unwrap().str("sealed_key")).unwrap();
        assert_eq!(k, new.0.to_bytes().to_vec());
        // the long-lived key, the TLS key, the remote secret, the block secrets: new key only
        let ak = ctl
            .client
            .query(
                "select * from access_keys where id = ?",
                args![akid.clone()],
            )
            .await
            .unwrap();
        let ak = ak.first().unwrap();
        let sealed = ak.str("secret_sealed");
        assert_eq!(opens(&new, &sealed), Some(secret.as_bytes().to_vec()));
        assert_eq!(opens(&old, &sealed), None);
        let perms = ak.str("perms");
        let fields = AccessKeyFields {
            id: &akid,
            bucket: "bk1",
            perms: &perms,
            created_at: ak.i64("created_at"),
            expires_at: ak.i64("expires_at"),
            secret_sealed: &sealed,
        };
        assert_eq!(
            ak.str("sig"),
            master.sign_access_key(&fields),
            "signed over the new seal"
        );
        let cert = ctl
            .client
            .query(
                "select key_sealed, version from tls_certs where block_id = ?",
                args![block.id],
            )
            .await
            .unwrap();
        let cert = cert.first().unwrap();
        assert_eq!(
            opens(&new, &cert.str("key_sealed")),
            Some(b"the TLS key".to_vec())
        );
        assert_eq!(
            cert.i64("version"),
            2,
            "a version the nodes take over the old one"
        );
        let cfg = ctl
            .client
            .query("select value from node_config where key = ?", args![remote])
            .await
            .unwrap();
        assert_eq!(
            opens(&new, &cfg.first().unwrap().str("value")),
            Some(b"remote secret".to_vec())
        );
        let secrets = ctl
            .client
            .query(
                "select sealed from block_secrets where block_id = ?",
                args![block.id],
            )
            .await
            .unwrap();
        assert!(secrets.len() >= 3);
        for s in secrets.iter() {
            assert!(opens(&new, &s.str("sealed")).is_some());
            assert!(opens(&old, &s.str("sealed")).is_none());
        }
        assert!(
            keychain::get(&secret_name("trial", "block/b1/box-secret-next")).is_none(),
            "the new key moved to box-secret"
        );
    });
}

/// A block `b1` with one node `n1` and the bucket `bk1`, in a trial database whose token master is
/// `master` (the keychain holds it).
async fn one_block(ctl: &Ctl) -> (Block, BoxKey, Node, Bucket) {
    ctl.apply_schema().await.unwrap();
    let (block, key) = ctl
        .block_create("b1", "http://b1.test", 2, 1, "local")
        .await
        .unwrap();
    let (node, _) = ctl
        .node_add(
            &block,
            &key,
            0,
            "n1",
            "10.0.0.1:7000",
            "http://n1.test",
            None,
            None,
            Some("a token".into()),
            Ports::default(),
            Vec::new(),
            None,
            Dev::default(),
        )
        .await
        .unwrap();
    let bucket = ctl
        .bucket_create(
            "bk1",
            &block,
            azlin_proto::units::ByteSize::gib(1),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
    (block, key, node, bucket)
}

/// ARCH27 K2-10: a long-lived key the token server made after a rekey read the block's keys,
/// sealed to the old box key, refuses the rekey's transaction, and the rekey plans again and
/// re-seals it too. Before, the rekey never saw it, and the key stayed sealed to the key a
/// fenced node holds.
#[test]
fn k2_10_a_key_made_after_the_rekeys_read_refuses_its_transaction_and_is_resealed() {
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        let (block, old, _, bucket) = one_block(&ctl).await;
        let (first, _) = ctl
            .key_create(&bucket, &block, Perms::Rw, 86_400)
            .await
            .unwrap();
        let new = BoxKey::generate();
        let (tx, planned) = ctl.rekey_plan(&block, &old, &new, &master).await.unwrap();
        assert_eq!(planned.access_keys, 1);
        // the token server's key, made between the read and the commit, sealed to the old key
        let (late, late_secret) = ctl
            .key_create(&bucket, &block, Perms::Rw, 86_400)
            .await
            .unwrap();
        let refused = ctl.client.commit(&tx).await;
        assert!(
            matches!(refused, Err(TxError::Refused(ref why)) if why == REKEY_KEYS_CHANGED),
            "{refused:?}"
        );
        let row = ctl.block_by_name("b1").await.unwrap();
        assert_eq!(
            row.box_pubkey,
            old.public_b64(),
            "nothing of the try written"
        );
        // the rekey itself: both keys re-sealed to its new key
        let r = ctl.block_rekey(&block).await.unwrap();
        assert_eq!(r.access_keys, 2, "{r:?}");
        let rekeyed = ctl.block_key("b1").unwrap();
        for id in [first.as_str(), late.as_str()] {
            let k = ctl
                .client
                .query(
                    "select secret_sealed from access_keys where id = ?",
                    args![id],
                )
                .await
                .unwrap();
            let sealed = k.first().unwrap().str("secret_sealed");
            assert!(
                opens(&rekeyed, &sealed).is_some(),
                "{id}: the new key opens it"
            );
            assert!(opens(&old, &sealed).is_none(), "{id}: the old key does not");
        }
        let k = ctl
            .client
            .query(
                "select secret_sealed from access_keys where id = ?",
                args![late],
            )
            .await
            .unwrap();
        let opened = opens(&rekeyed, &k.first().unwrap().str("secret_sealed")).unwrap();
        assert_eq!(opened, late_secret.as_bytes());
    });
}

/// TESTREVIEW27 (rekey_tests): a rekey whose transaction went in but whose keychain write did not
/// leaves the new secret as `box-secret-next`; the next seal to the block finishes it - the next
/// key becomes the block's - instead of refusing every seal from then on.
#[test]
fn a_rekey_interrupted_after_its_transaction_is_finished_from_box_secret_next() {
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        let (block, old, _, _) = one_block(&ctl).await;
        let new = BoxKey::generate();
        let next = secret_name("trial", "block/b1/box-secret-next");
        keychain::set(&next, &new.to_b64()).unwrap();
        let (tx, _) = ctl.rekey_plan(&block, &old, &new, &master).await.unwrap();
        ctl.client.commit(&tx).await.unwrap();
        // the run stopped here: the keychain still holds the old key as box-secret
        assert_eq!(ctl.block_key("b1").unwrap().public_b64(), old.public_b64());
        let row = ctl.block_by_name("b1").await.unwrap();
        assert_eq!(row.box_pubkey, new.public_b64());
        ctl.check_sealing_key(&row).await.unwrap();
        assert_eq!(
            ctl.block_key("b1").unwrap().public_b64(),
            new.public_b64(),
            "the next key is the block's now"
        );
        assert!(keychain::get(&next).is_none());
    });
}

/// ARCH27 K2-11: a block key sealed to a node is written only while that node is there with the
/// key it was sealed to: a node fenced (its row deleted) or given another key after the read gets
/// nothing. Before, the seal was written for whatever node the read named.
#[test]
fn k2_11_a_block_key_is_sealed_only_to_a_node_still_there_with_its_key() {
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        let (block, key, node, _) = one_block(&ctl).await;
        let count = || {
            let c = ctl.client.clone();
            async move {
                let r = c
                    .query(
                        "select count(*) as n from block_keys where node_id = ?",
                        args![node.id],
                    )
                    .await
                    .unwrap();
                r.first().unwrap().i64("n")
            }
        };
        assert_eq!(count().await, 1, "node_add sealed it");
        let sealed = seal_to_b64(&node.box_pubkey, &key.0.to_bytes()).unwrap();
        // another key than the node's: nothing
        let other = BoxKey::generate().public_b64();
        let wrong = azlin_proto::stmts::block_key_sealed(block.id, node.id, &other, &sealed);
        ctl.client
            .execute("delete from block_keys where node_id = ?", args![node.id])
            .await
            .unwrap();
        let n = ctl.client.execute(&wrong.sql, wrong.args).await.unwrap();
        assert_eq!(n, 0, "sealed to a key the node does not have");
        assert_eq!(count().await, 0);
        // the node's own key: written
        let right =
            azlin_proto::stmts::block_key_sealed(block.id, node.id, &node.box_pubkey, &sealed);
        let n = ctl
            .client
            .execute(&right.sql, right.args.clone())
            .await
            .unwrap();
        assert_eq!(n, 1);
        // the node fenced after the read: nothing
        ctl.client
            .transaction(&super::super::fleet::remove_node_stmts(node.id))
            .await
            .unwrap();
        let n = ctl.client.execute(&right.sql, right.args).await.unwrap();
        assert_eq!(n, 0, "a fenced node gets no key");
        assert_eq!(count().await, 0);
    });
}
