//! C04 (M10): on the local stack a node's Turso token comes from the environment's seed. It names
//! the node's tables, as Turso's Platform API mints a node's token on Turso Cloud, and the TURSO
//! MODEL of the local stand-in (`Standin::turso_model`, off by default: ARCH31-4a) holds it to
//! them: the node's control poll runs on its grants alone, and a statement of the node on a table
//! no grant names fails in the model as the owner supposes it does on Turso. sqld, which the
//! default stand-in answers as, reads no such claim (X-DELTA-ARCH31-1): the test below proves the
//! model, and says so in its name.

use std::time::Duration;

use azinit::s3d::control::Control;
use azlin_proto::creds::epoch_of;

use super::*;

/// The claims of a JWT, unverified.
fn claims_of(jwt: &str) -> serde_json::Value {
    let part = jwt.split('.').nth(1).expect("a JWT");
    serde_json::from_slice(&azlin_proto::b64url_decode(part).expect("base64url")).unwrap()
}

#[test]
fn c04_a_node_token_from_the_seed_names_the_tables_the_platform_api_grants_a_node() {
    let seed = Seed::generate();
    let jwt = mint_node_jwt(&seed, now() + 60, "n1").unwrap();
    let c = claims_of(&jwt);
    let grants = azlin_token::upkeep::node_permissions()["fine_grained_permissions"].clone();
    assert!(grants.as_array().is_some_and(|g| !g.is_empty()), "{grants}");
    assert_eq!(c["fine_grained_permissions"], grants, "{c}");
    assert_eq!(
        (c["a"].as_str(), c["sub"].as_str()),
        (Some("rw"), Some("n1"))
    );
    // azctl's own token and the Workers' stay without limits
    let own = claims_of(&mint_jwt(&seed, "rw", now() + 60, Some("ctl")).unwrap());
    assert!(own.get("fine_grained_permissions").is_none(), "{own}");
}

#[test]
fn c04_model_a_nodes_control_poll_runs_on_its_grants_and_nothing_beyond_them() {
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let seed = Seed::generate();
    // the database checks with the seed's key; the node's token is minted inside from a copy
    let node_seed = seed.clone();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_model_db_vars(
        dir.path(),
        "trial",
        &vars,
        &seed,
        |ctl| async move {
            ctl.apply_schema().await.unwrap();
            let t = now();
            let (block, key) = ctl
                .block_create("b1", "http://b1.test", 2, 1, "local")
                .await
                .unwrap();
            let node_token = mint_node_jwt(&node_seed, t + 3600, "n1").unwrap();
            let (_, toml) = ctl
                .node_add(
                    &block,
                    &key,
                    0,
                    "n1",
                    "10.0.0.1:7000",
                    "http://n1.test",
                    None,
                    None,
                    Some(node_token.clone()),
                    Ports::default(),
                    Vec::new(),
                    None,
                    Dev::default(),
                )
                .await
                .unwrap();
            assert_eq!(
                toml.control_token.expose(),
                &node_token,
                "the node holds the scoped token"
            );
            ctl.seal_block_secrets(&block, &master, false)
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
            let (akid, secret) = ctl
                .key_create(
                    &bucket,
                    &block,
                    Perms::Rw,
                    azlin_proto::units::Secs::new(86_400),
                )
                .await
                .unwrap();

            // the node's poll, with the node's own token: every table it reads is granted
            let client = azinit::util::http::control_client(
                &ctl.url,
                Some(toml.control_token.expose().clone()),
            );
            let c = Control::new(
                toml.node_id as i64,
                Some(client),
                None,
                BoxKey(toml.seed.box_secret()),
                Duration::from_secs(3600),
                86_400,
            );
            c.poll_once().await.unwrap();
            let st = c.get();
            assert!(st.bucket("bk1").is_some(), "the block's bucket");
            let (got, _) = st.access_key(&akid, t).expect("the long-lived key opens");
            assert_eq!(got, secret.as_str());
            let word = master.word(epoch_of(t));
            assert!(
                st.epoch_secret_of(block.id as u32, word, t).is_some(),
                "the block secret of the epoch now"
            );

            // the same token on the payment side, or writing a table it only reads: refused
            let raw = azinit::util::http::control_client(&ctl.url, Some(node_token));
            let err = raw
                .query("select * from checkouts", vec![])
                .await
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("may not data_read on the table checkouts"),
                "{err}"
            );
            let err = raw
                .execute(
                    "update blocks set box_pubkey = 'x' where id = ?",
                    azlin_proto::args![block.id],
                )
                .await
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("may not data_update on the table blocks"),
                "{err}"
            );
            let still = ctl.blocks().await.unwrap();
            assert_eq!(
                still
                    .iter()
                    .find(|b| b.id == block.id)
                    .map(|b| b.box_pubkey.clone()),
                Some(block.box_pubkey.clone()),
                "the refused write changed nothing"
            );
        },
    );
}

/// ARCH27 C17: node tokens from Turso live a week, but the local stack's come from its seed and
/// no upkeep renews them: they keep a year there, and a week on a self-hosted sqld elsewhere.
#[test]
fn c17_a_seed_token_keeps_a_year_on_this_computer_and_a_week_elsewhere() {
    assert_eq!(seed_token_days("libsql://127.0.0.1:18080?tls=0").get(), 365);
    assert_eq!(seed_token_days("http://localhost:8080").get(), 365);
    assert_eq!(seed_token_days("http://[::1]:8080").get(), 365);
    assert_eq!(
        seed_token_days("http://[2001:db8::1]:8080"),
        azlin_token::upkeep::NODE_TOKEN_DAYS
    );
    assert_eq!(
        seed_token_days("libsql://sqld.example.org"),
        azlin_token::upkeep::NODE_TOKEN_DAYS
    );
    assert_eq!(azlin_token::upkeep::NODE_TOKEN_DAYS.get(), 7);
}
