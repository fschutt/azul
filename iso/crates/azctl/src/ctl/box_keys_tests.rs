//! `secrets rotate box-keys` on the statements a real SQLite runs: the change from X25519 to the
//! strong form, a run that stopped in the middle, a server that cannot take it, and rows a writer of
//! the database planted.

use azlin_proto::admin_doc::NodeAdminStatus;
use azlin_proto::keys::{is_strong, seal_to_b64, Seed};
use azlin_proto::master::MasterKey;
use azlin_proto::node_toml::{Dev, NodeToml, Ports};

use super::*;

/// One block as it was made before the strong form: an X25519 key, two servers with X25519 keys.
async fn before(ctl: &Ctl) -> (Signed<Block>, BoxKey, Vec<(Signed<Node>, NodeToml)>) {
    ctl.apply_schema().await.unwrap();
    let older = BoxKey::generate_x25519();
    keychain::put(
        &secret_name(&ctl.env, "block/b1/box-secret-pending"),
        "the test's block key",
        &older.to_b64(),
    )
    .unwrap();
    let (block, key) = ctl
        .block_create("b1", "http://b1.test", 2, 1, "local")
        .await
        .unwrap();
    assert_eq!(key.public_b64(), older.public_b64());
    let mut nodes = Vec::new();
    for (slot, name, addr) in [(0, "n1", "10.0.0.1:7000"), (1, "n2", "10.0.0.2:7000")] {
        let added = ctl
            .node_add(
                &block,
                &key,
                slot,
                name,
                addr,
                &format!("http://{name}.test"),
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
        assert!(!is_strong(&added.0.box_pubkey), "as the block's key is");
        nodes.push(added);
    }
    (block, key, nodes)
}

/// What a server of this release answers.
fn answer(seed: &Seed) -> Result<NodeAdminStatus, String> {
    Ok(NodeAdminStatus {
        strong_box_pubkey: seed.strong_public(),
        ..NodeAdminStatus::default()
    })
}

async fn work(ctl: &Ctl, nodes: &[(Signed<Node>, NodeToml)]) -> Left {
    let mut asked = Vec::new();
    for (n, toml) in nodes {
        let row = ctl.node_by_name(&n.name).await.unwrap();
        let said = says(&row, answer(&toml.seed));
        asked.push((row, said));
    }
    left(
        asked,
        ctl.blocks().await.unwrap(),
        own_older(ctl, &ctl.env).await.unwrap(),
    )
}

fn with<Fut: std::future::Future<Output = ()>>(test: impl FnOnce(Ctl) -> Fut) {
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, test);
}

#[test]
fn every_key_is_changed_once_and_every_server_opens_the_new_one() {
    with(|ctl| async move {
        let (block, older, nodes) = before(&ctl).await;
        // the operator's own keys, made before too, with a row sealed to each
        for (leaf, table) in [("inventory-key", "assets"), ("moderation-key", "reports")] {
            let key = BoxKey::generate_x25519();
            keychain::put(&secret_name(&ctl.env, leaf), leaf, &key.to_b64()).unwrap();
            let sealed = seal_to_b64(&key.public_b64(), b"kept").unwrap();
            let sql = if table == "assets" {
                "insert into assets(id, kind, sealed, updated_at) values('server:1', 'server', ?, 1)"
            } else {
                "insert into reports(received_at, url, reason, category, key_material) values(1, 'https://x.test/l/a', 'r', 'other', ?)"
            };
            ctl.client.execute(sql, args![sealed]).await.unwrap();
        }
        let l = work(&ctl, &nodes).await;
        assert_eq!(l.nodes.len(), 2);
        assert_eq!(l.blocks.len(), 1);
        assert_eq!(l.own, ["inventory-key", "moderation-key"]);
        assert!(l.stuck.is_empty(), "{:?}", l.stuck);
        let a = run(&ctl, &ctl.env, &l, plan("trial", &l, false))
            .await
            .unwrap();
        assert_eq!(a.result["rows"], 2);

        let now = ctl.block_by_name("b1").await.unwrap();
        assert!(is_strong(&now.box_pubkey));
        let key = ctl.block_key("b1").unwrap();
        assert_eq!(key.public_b64(), now.box_pubkey);
        assert_ne!(key.secret(), older.secret());
        let sealed = ctl
            .client
            .query(
                "select node_id, sealed_key from block_keys where block_id = ?",
                args![block.id],
            )
            .await
            .unwrap();
        assert_eq!(sealed.len(), 2);
        for r in sealed.iter() {
            let (n, toml) = nodes
                .iter()
                .find(|(n, _)| n.id == r.i64("node_id"))
                .unwrap();
            let row = ctl.node_by_name(&n.name).await.unwrap();
            assert_eq!(row.box_pubkey, toml.seed.strong_public());
            let text = r.str("sealed_key");
            assert!(is_strong(&text), "nothing of it is left in the older form");
            let opened = toml.seed.box_key().unseal_b64(&text).unwrap();
            assert_eq!(
                BoxKey::from_secret(&opened).unwrap().public_b64(),
                key.public_b64()
            );
        }
        // the operator's rows open with the changed keys, and are sealed in the strong form
        for (leaf, sql) in [
            ("inventory-key", "select sealed as s from assets"),
            ("moderation-key", "select key_material as s from reports"),
        ] {
            let held = keychain::get_lenient(&secret_name(&ctl.env, leaf)).unwrap();
            let held = BoxKey::from_b64(&held).unwrap();
            let r = ctl.client.query(sql, vec![]).await.unwrap();
            let text = r.first().unwrap().str("s");
            assert!(is_strong(&text));
            assert_eq!(held.unseal_b64(&text).unwrap(), b"kept");
        }
        // again: nothing left
        let l = work(&ctl, &nodes).await;
        assert!(l.nothing() && l.stuck.is_empty());
        // a server added now gets the strong form at once
        let (n3, toml) = ctl
            .node_add(
                &now,
                &key,
                2,
                "n3",
                "10.0.0.3:7000",
                "http://n3.test",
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
        assert_eq!(n3.box_pubkey, toml.seed.strong_public());
    });
}

#[test]
fn a_run_that_stopped_after_one_server_is_finished_by_the_next() {
    with(|ctl| async move {
        let (_, _, nodes) = before(&ctl).await;
        let mut l = work(&ctl, &nodes).await;
        // the run ends after the first server's row
        l.nodes.truncate(1);
        l.blocks.clear();
        run(&ctl, &ctl.env, &l, plan("trial", &l, false))
            .await
            .unwrap();
        // a fence in this state still changes the block's key, in the form every server can hold
        let block = ctl.block_by_name("b1").await.unwrap();
        ctl.block_rekey(&block).await.unwrap();
        let block = ctl.block_by_name("b1").await.unwrap();
        assert!(!is_strong(&block.box_pubkey));
        let l = work(&ctl, &nodes).await;
        assert_eq!((l.nodes.len(), l.blocks.len()), (1, 1));
        run(&ctl, &ctl.env, &l, plan("trial", &l, false))
            .await
            .unwrap();
        assert!(is_strong(
            &ctl.block_by_name("b1").await.unwrap().box_pubkey
        ));
    });
}

#[test]
fn an_operators_key_that_was_kept_and_never_announced_is_finished_by_the_next_run() {
    with(|ctl| async move {
        before(&ctl).await;
        let older = BoxKey::generate_x25519();
        ctl.node_config_set("inventory_pubkey", &older.public_b64())
            .await
            .unwrap();
        let key = older.made_strong();
        let name = secret_name(&ctl.env, "inventory-key");
        keychain::put(&name, "inventory-key", &key.to_b64()).unwrap();
        let l = Left {
            own: own_older(&ctl, &ctl.env).await.unwrap(),
            ..Left::default()
        };
        assert_eq!(l.own, ["inventory-key"]);
        run(&ctl, &ctl.env, &l, plan("trial", &l, false))
            .await
            .unwrap();
        let said = ctl
            .client
            .query(
                "select value from node_config where key = 'inventory_pubkey'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(said.first().unwrap().str("value"), key.public_b64());
        assert!(own_older(&ctl, &ctl.env).await.unwrap().is_empty());
    });
}

#[test]
fn a_server_that_names_no_strong_key_is_named_and_stops_the_change() {
    let node = |name: &str| {
        Signed::for_test(Node {
            name: name.into(),
            box_pubkey: Seed::generate().public_keys().1,
            ..(*test_node()).clone()
        })
    };
    let answers = |key: String| {
        Ok(NodeAdminStatus {
            strong_box_pubkey: key,
            ..NodeAdminStatus::default()
        })
    };
    let good = Seed::generate().strong_public();
    let cases = [
        (answers(String::new()), Says::Older),
        (answers(good.clone()), Says::Key(good.clone())),
        (Err("refused".to_string()), Says::Silent("refused".into())),
    ];
    for (status, want) in cases {
        assert_eq!(says(&node("n1"), status), want);
    }
    for bad in [&good[..good.len() - 8], "s3:", "s3:AAAA", "AAAA"] {
        assert!(matches!(
            says(&node("n1"), answers(bad.to_string())),
            Says::NoKey(_)
        ));
    }
    let l = left(
        vec![(node("n1"), Says::Older), (node("n2"), Says::Key(good))],
        Vec::new(),
        Vec::new(),
    );
    assert_eq!(l.stuck.len(), 1);
    assert!(l.stuck[0].contains("n1") && l.stuck[0].contains("rollout"));
    let shown = plan("trial", &l, true);
    assert!(shown.warnings.iter().any(|w| w.contains("n1")));
}

fn test_node() -> Signed<Node> {
    Signed::for_test(Node {
        id: 1,
        block_id: 1,
        slot: 0,
        name: "n1".into(),
        sign_pubkey: String::new(),
        mesh_id: String::new(),
        box_pubkey: String::new(),
        cluster_addr: String::new(),
        public_url: String::new(),
        desired_release: None,
        created_at: 0,
        ipv4: None,
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    })
}

/// A writer of the control database adds a server of his own, changes one of ours and plants a
/// long-lived key: the next change of the block's key gives him nothing, and signs none of it.
#[test]
fn what_a_writer_of_the_database_planted_gets_no_key_and_no_signature() {
    with(|ctl| async move {
        let (block, older, nodes) = before(&ctl).await;
        ctl.ensure_generations(&MasterKey::new(0, [3; 32]))
            .await
            .unwrap();
        let thief = Seed::generate();
        ctl.client
            .execute(
                "insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(?, 2, 'n9', ?, ?, '10.9.9.9:7000', 'http://n9.test', 1)",
                args![block.id, thief.public_keys().0, thief.public_keys().1],
            )
            .await
            .unwrap();
        ctl.client
            .execute(
                "update nodes set box_pubkey = ? where name = 'n2'",
                args![thief.public_keys().1],
            )
            .await
            .unwrap();
        ctl.bucket_create(
            "bk1",
            &block,
            azlin_proto::units::ByteSize::new(1 << 20),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
        let sealed = seal_to_b64(&older.public_b64(), b"the thief's secret").unwrap();
        ctl.client
            .execute(
                "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at, sig) values('AKTHIEF', 'bk1', ?, 'rw', 1, 4102444800, 'bm90IGEgc2lnbmF0dXJl')",
                args![sealed.clone()],
            )
            .await
            .unwrap();
        ctl.block_rekey(&block).await.unwrap();
        let holders = ctl
            .client
            .query("select node_id, sealed_key from block_keys", vec![])
            .await
            .unwrap();
        let key = ctl.block_key("b1").unwrap();
        for r in holders.iter() {
            let text = r.str("sealed_key");
            // whatever he opens is not the key the block has now
            if let Ok(b) = thief.box_key().unseal_b64(&text) {
                assert_ne!(b, key.secret().to_vec());
            }
        }
        let n1 = &nodes[0];
        let mine = holders
            .iter()
            .find(|r| r.i64("node_id") == n1.0.id)
            .unwrap();
        assert_eq!(
            n1.1.seed
                .box_key()
                .unseal_b64(&mine.str("sealed_key"))
                .unwrap(),
            key.secret().to_vec(),
            "our own server has it"
        );
        let planted = ctl
            .client
            .query("select * from access_keys where id = 'AKTHIEF'", vec![])
            .await
            .unwrap();
        let r = planted.first().unwrap();
        assert_eq!(r.str("secret_sealed"), sealed, "left as it was");
        assert_eq!(r.str("sig"), "bm90IGEgc2lnbmF0dXJl");
        // the changed row is no server of ours, and a change of it is refused, not signed
        assert!(ctl.node_by_name("n2").await.is_err());
        let e = ctl
            .node_change(nodes[1].0.id, |row| row.site = Some("another".into()))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("no signature"), "{e}");
    });
}
