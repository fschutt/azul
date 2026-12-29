//! `lb sync` against Cloudflare-shaped answers: a pool without its load balancer, the pools of an
//! environment whose name extends another's, the ids it needs, the origins it compares (REVIEW28
//! C2-2, C2-9, C2-14, C2-TS3). The recordings are started from the account's real state, not
//! from an empty account and an invented pool.

use std::path::Path;

use serde_json::{json, Value};

use super::pager_tests::{api_over, page, recorded, recorded_call};
use super::*;

const POOL_OLD: &str = "pool-old";

/// The trial environment with a block `b1` in the stand-in database, Cloudflare's ids `z1` and
/// `a1` (unless `ids` is false), and `f(api over the recordings in fx, ctl)`.
fn with_lb<F, Fut>(fx: &Path, ids: bool, f: F)
where
    F: FnOnce(Api, Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let dir = tempfile::tempdir().unwrap();
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
    let mut vars: Vec<(&str, String)> = if ids {
        vec![
            ("AZLIN_SECRET_TRIAL_CLOUDFLARE_ZONE_ID", "z1".to_string()),
            ("AZLIN_SECRET_TRIAL_CLOUDFLARE_ACCOUNT_ID", "a1".to_string()),
        ]
    } else {
        Vec::new()
    };
    vars.push(("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry()));
    let fx = fx.to_path_buf();
    crate::ctl::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.client
            .apply_schema(crate::ctl::control::SCHEMA_SQL)
            .await
            .unwrap();
        ctl.client
            .execute(
                "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'http://b1', 'B', 1)",
                vec![],
            )
            .await
            .unwrap();
        crate::ctl::faulty_db_tests::sign_rows(&ctl).await;
        f(api_over(&fx), ctl).await;
    });
}

/// The account as Cloudflare answers it: the monitor, `pools`, no records, `lbs`.
fn account(fx: &Path, pools: Vec<Value>, lbs: Vec<Value>) {
    recorded(
        fx,
        "/accounts/a1/load_balancers/monitors",
        page(
            vec![json!({"id": "m1", "description": "azlin /health"})],
            1,
            1,
        ),
    );
    recorded(fx, "/accounts/a1/load_balancers/pools", page(pools, 1, 1));
    recorded(fx, "/zones/z1/dns_records?per_page=500", page(vec![], 1, 1));
    recorded(fx, "/zones/z1/load_balancers", page(lbs, 1, 1));
}

fn ok() -> Value {
    json!({"success": true, "result": {"id": "new"}})
}

/// `b1.<domain>` as `lb sync` names the block's load balancer in the trial environment.
fn lb_name() -> String {
    format!("b1.{}", CtlConfig::default().domain("trial"))
}

fn stamped(name: &str, id: &str, env: &str, block: &str) -> Value {
    json!({"id": id, "name": name, "origins": [], "description": format!("azlin {env} block {block}")})
}

fn sent(api: &Api, method: &str) -> Vec<String> {
    api.calls()
        .into_iter()
        .filter(|c| c.method == method)
        .map(|c| c.path)
        .collect()
}

/// C2-2: the pool of `b1` was made and the load balancer was not (a token without the zone's load
/// balancing permission, a 5xx on that one POST). The next run took the "pool exists" arm and
/// never reached the load balancer: "in sync", and `b1.<domain>` never existed. It is a step of
/// its own now.
#[test]
fn c2_2_a_pool_that_exists_without_its_load_balancer_gets_the_load_balancer() {
    let fx = tempfile::tempdir().unwrap();
    account(
        fx.path(),
        vec![stamped("azlin-trial-b1", "p1", "trial", "b1")],
        vec![],
    );
    recorded_call(fx.path(), "POST", "/zones/z1/load_balancers", ok());
    with_lb(fx.path(), true, |api, ctl| async move {
        let plan = lb_sync(&api, &ctl, true).await.expect("lb sync");
        assert_eq!(
            plan.creates,
            vec![format!("load balancer {}", lb_name())],
            "only the load balancer is missing"
        );
        let post = api
            .calls()
            .into_iter()
            .find(|c| c.method == "POST" && c.path == "/zones/z1/load_balancers")
            .expect("the load balancer was made");
        let body = post.body.expect("a body");
        assert_eq!(body["name"], json!(lb_name()));
        assert_eq!(body["default_pools"], json!(["p1"]), "{body}");
        assert!(plan.updates.is_empty() && plan.deletes.is_empty());
    });
}

/// The other half: the load balancer is there, so a second run makes nothing.
#[test]
fn c2_2_a_load_balancer_that_exists_is_not_made_again() {
    let fx = tempfile::tempdir().unwrap();
    account(
        fx.path(),
        vec![stamped("azlin-trial-b1", "p1", "trial", "b1")],
        vec![json!({"id": "lb1", "name": lb_name(), "default_pools": ["p1"]})],
    );
    with_lb(fx.path(), true, |api, ctl| async move {
        let plan = lb_sync(&api, &ctl, true).await.expect("lb sync");
        assert!(
            plan.creates.is_empty() && plan.updates.is_empty() && plan.deletes.is_empty(),
            "in sync: {:?} {:?} {:?}",
            plan.creates,
            plan.updates,
            plan.deletes
        );
        assert!(sent(&api, "POST").is_empty() && sent(&api, "PUT").is_empty());
    });
}

/// C2-2 part B: a load balancer that serves only a pool whose block is gone is deleted before the
/// pool (Cloudflare does not delete a pool a load balancer names); one that serves a foreign pool
/// stays.
#[test]
fn c2_2_a_load_balancer_on_a_stale_pool_goes_before_the_pool_and_a_foreign_one_stays() {
    let fx = tempfile::tempdir().unwrap();
    let stale = lb_name().replace("b1.", "b9.");
    account(
        fx.path(),
        vec![
            stamped("azlin-trial-b1", "p1", "trial", "b1"),
            stamped("azlin-trial-b9", POOL_OLD, "trial", "b9"),
        ],
        vec![
            json!({"id": "lb1", "name": lb_name(), "default_pools": ["p1"]}),
            json!({"id": "lb9", "name": stale, "default_pools": [POOL_OLD]}),
            json!({"id": "lbx", "name": "shop.example.org", "default_pools": ["someone-elses"]}),
        ],
    );
    recorded_call(fx.path(), "DELETE", "/zones/z1/load_balancers/lb9", ok());
    recorded_call(
        fx.path(),
        "DELETE",
        &format!("/accounts/a1/load_balancers/pools/{POOL_OLD}"),
        ok(),
    );
    with_lb(fx.path(), true, |api, ctl| async move {
        let plan = lb_sync(&api, &ctl, true).await.expect("lb sync");
        assert_eq!(
            sent(&api, "DELETE"),
            [
                "/zones/z1/load_balancers/lb9".to_string(),
                format!("/accounts/a1/load_balancers/pools/{POOL_OLD}")
            ],
            "the load balancer first, and nothing of the foreign one"
        );
        assert_eq!(
            plan.deletes,
            vec![
                format!("load balancer {stale}"),
                "pool azlin-trial-b9".into()
            ]
        );
    });
}

/// C2-9: `trial` and `trial-eu` in one Cloudflare account. `lb sync --env trial` took every pool
/// named `azlin-trial-...` that no block of `trial` wants for its own stale one and deleted the
/// other environment's, the GUI's confirm skipped. A pool is deleted only when it carries this
/// environment's stamp; a lookalike with no stamp is left alone.
#[test]
fn c2_9_a_pool_of_an_environment_whose_name_extends_ours_is_not_deleted() {
    let fx = tempfile::tempdir().unwrap();
    account(
        fx.path(),
        vec![
            stamped("azlin-trial-b1", "p1", "trial", "b1"),
            stamped("azlin-trial-b9", POOL_OLD, "trial", "b9"),
            stamped("azlin-trial-eu-b1", "p-eu", "trial-eu", "b1"),
            json!({"id": "p-legacy", "name": "azlin-trial-b8", "origins": [], "description": "block b8"}),
        ],
        vec![json!({"id": "lb1", "name": lb_name(), "default_pools": ["p1"]})],
    );
    recorded_call(
        fx.path(),
        "DELETE",
        &format!("/accounts/a1/load_balancers/pools/{POOL_OLD}"),
        ok(),
    );
    with_lb(fx.path(), true, |api, ctl| async move {
        let plan = lb_sync(&api, &ctl, true).await.expect("lb sync");
        assert_eq!(
            sent(&api, "DELETE"),
            [format!("/accounts/a1/load_balancers/pools/{POOL_OLD}")],
            "only the pool this environment made for a block that is gone"
        );
        assert_eq!(plan.deletes, vec!["pool azlin-trial-b9".to_string()]);
    });
}

/// C2-14: no zone or no account is `not_configured` before a single call, where it became the
/// text "zone" / "account" and went to the live API ("invalid identifier").
#[test]
fn c2_14_a_missing_zone_or_account_is_refused_before_any_call() {
    let fx = tempfile::tempdir().unwrap();
    with_lb(fx.path(), false, |api, ctl| async move {
        let e = lb_sync(&api, &ctl, true).await.expect_err("no ids");
        assert_eq!(
            crate::ctl::out::kind_of(&e),
            crate::ctl::out::NOT_CONFIGURED
        );
        assert!(format!("{e:#}").contains("no Cloudflare zone"), "{e:#}");
        assert!(api.calls().is_empty(), "{:?}", api.calls());
    });
}

/// C2-14: Cloudflare's answer to a pool carries fields that were not sent (a weight, a time); the
/// raw comparison never held, so every `lb sync` put every pool again. The fields sent are compared.
#[test]
fn c2_14_a_pool_answer_with_more_fields_than_were_sent_is_not_put_again() {
    let fx = tempfile::tempdir().unwrap();
    let host = format!("b1.{}", CtlConfig::default().domain("trial"));
    let mut pool = stamped("azlin-trial-b1", "p1", "trial", "b1");
    pool["origins"] = json!([{
        "name": "n1", "address": "203.0.113.10", "enabled": true, "weight": 1,
        "disabled_at": null, "virtual_network_id": null,
        "header": {"Host": [host]}
    }]);
    account(
        fx.path(),
        vec![pool],
        vec![json!({"id": "lb1", "name": lb_name(), "default_pools": ["p1"]})],
    );
    recorded_call(fx.path(), "POST", "/zones/z1/dns_records", ok());
    with_lb(fx.path(), true, |api, ctl| async move {
        ctl.client
            .execute(
                "insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, ipv4, created_at) values(1, 1, 'n1', 'x', 'y', '203.0.113.10:7000', 'https://n1', '203.0.113.10', 0)",
                vec![],
            )
            .await
            .unwrap();
        crate::ctl::faulty_db_tests::sign_rows(&ctl).await;
        let plan = lb_sync(&api, &ctl, true).await.expect("lb sync");
        assert!(
            plan.updates.is_empty(),
            "the pool was put again: {:?}",
            plan.updates
        );
        assert!(sent(&api, "PUT").is_empty());
    });
}

/// And a pool whose origin changed is put.
#[test]
fn c2_14_a_pool_whose_origin_address_changed_is_put() {
    let fx = tempfile::tempdir().unwrap();
    let mut pool = stamped("azlin-trial-b1", "p1", "trial", "b1");
    pool["origins"] = json!([{
        "name": "n1", "address": "203.0.113.99", "enabled": true, "weight": 1,
        "header": {"Host": [lb_name()]}
    }]);
    account(
        fx.path(),
        vec![pool],
        vec![json!({"id": "lb1", "name": lb_name(), "default_pools": ["p1"]})],
    );
    recorded_call(
        fx.path(),
        "PUT",
        "/accounts/a1/load_balancers/pools/p1",
        ok(),
    );
    recorded_call(fx.path(), "POST", "/zones/z1/dns_records", ok());
    with_lb(fx.path(), true, |api, ctl| async move {
        ctl.client
            .execute(
                "insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, ipv4, created_at) values(1, 1, 'n1', 'x', 'y', '203.0.113.10:7000', 'https://n1', '203.0.113.10', 0)",
                vec![],
            )
            .await
            .unwrap();
        crate::ctl::faulty_db_tests::sign_rows(&ctl).await;
        let plan = lb_sync(&api, &ctl, true).await.expect("lb sync");
        assert_eq!(plan.updates, vec!["pool azlin-trial-b1".to_string()]);
        assert_eq!(sent(&api, "PUT"), ["/accounts/a1/load_balancers/pools/p1"]);
    });
}

/// The origins comparison itself: names, addresses, flags and the Host header, whatever else the
/// answer holds; a different count is a difference.
#[test]
fn c2_14_same_origins_compares_the_fields_sent() {
    let want =
        json!([{"name": "n1", "address": "1.2.3.4", "enabled": true, "header": {"Host": ["h"]}}]);
    let more = json!([{"name": "n1", "address": "1.2.3.4", "enabled": true, "weight": 1,
        "header": {"Host": ["h"]}, "disabled_at": null}]);
    assert!(same_origins(&more, &want));
    assert!(!same_origins(&json!([]), &want), "an origin is missing");
    assert!(!same_origins(&Value::Null, &want), "no list");
    let moved =
        json!([{"name": "n1", "address": "1.2.3.5", "enabled": true, "header": {"Host": ["h"]}}]);
    assert!(!same_origins(&moved, &want));
    let off =
        json!([{"name": "n1", "address": "1.2.3.4", "enabled": false, "header": {"Host": ["h"]}}]);
    assert!(!same_origins(&off, &want));
    let renamed = json!([{"name": "n1", "address": "1.2.3.4", "enabled": true, "header": {"Host": ["other"]}}]);
    assert!(!same_origins(&renamed, &want));
}
