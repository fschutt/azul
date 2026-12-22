//! RF30 4b, class N: a list is read to its last page. REVIEW28 X-AR4-19 (a monitor on page 2 was
//! made again), WO-10 / REVIEW-AZCTL L5 (a zone of more than one page of records), C2-14's paging
//! part, and the reader every list of a provider's API goes through (`Api::list`).

use std::path::Path;

use serde_json::{json, Value};

use super::*;

/// An `Api` of the trial environment that answers from the recordings in `dir`.
pub(super) fn api_over(dir: &Path) -> Api {
    let mut api = Api::new(CtlConfig::default(), "trial".into(), false);
    api.transport = Transport::Fixtures {
        dir: dir.to_path_buf(),
    };
    api.reads = None;
    api
}

/// The recorded answer to `GET path` of the platform's API (Cloudflare's folder).
pub(super) fn recorded(dir: &Path, path: &str, body: Value) {
    recorded_call(dir, "GET", path, body);
}

/// The recorded answer to `method path` of the platform's API.
pub(super) fn recorded_call(dir: &Path, method: &str, path: &str, body: Value) {
    let name = format!(
        "{method} {}.json",
        path.trim_start_matches('/').replace(['/', '?'], "_")
    );
    let d = dir.join("cloudflare");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join(name), body.to_string()).unwrap();
}

/// A page of a Cloudflare list: `items` under `result`, the page it is and how many there are.
pub(super) fn page(items: Vec<Value>, page: u64, total_pages: u64) -> Value {
    json!({"success": true, "result": items,
           "result_info": {"page": page, "per_page": 2, "total_pages": total_pages}})
}

fn record(id: &str) -> Value {
    json!({"id": id, "type": "A", "name": format!("{id}.s3.example"), "content": "203.0.113.1"})
}

/// WO-10 / L5: a zone with three records over two pages lists all three, the first page asked for
/// as the recordings have it and the second with `page=2`.
#[tokio::test]
async fn l5_a_zone_of_more_than_one_page_lists_every_record() {
    let dir = tempfile::tempdir().unwrap();
    let path = "/zones/z1/dns_records?per_page=2";
    recorded(
        dir.path(),
        path,
        page(vec![record("r1"), record("r2")], 1, 2),
    );
    recorded(
        dir.path(),
        &format!("{path}&page=2"),
        page(vec![record("r3")], 2, 2),
    );
    let api = api_over(dir.path());
    let all = cf_list(&api, path).await.unwrap();
    let ids: Vec<&str> = all.iter().filter_map(|r| r["id"].as_str()).collect();
    assert_eq!(ids, ["r1", "r2", "r3"]);
    let asked: Vec<String> = api.calls().into_iter().map(|c| c.path).collect();
    assert_eq!(asked, [path.to_string(), format!("{path}&page=2")]);
}

/// A path without a query gets `?page=N`, one with a query `&page=N`, and the first page is the
/// path as it is.
#[test]
fn l5_the_first_page_is_the_path_as_given_and_a_later_one_ends_in_page() {
    assert_eq!(page_path("/accounts/a/pools", 1), "/accounts/a/pools");
    assert_eq!(
        page_path("/accounts/a/pools", 2),
        "/accounts/a/pools?page=2"
    );
    assert_eq!(
        page_path("/zones/z/dns_records?per_page=500", 3),
        "/zones/z/dns_records?per_page=500&page=3"
    );
}

/// A list that does not end is an error at the cap, never the first pages taken for the list.
#[tokio::test]
async fn l5_a_list_of_more_pages_than_the_cap_is_an_error_not_a_shorter_list() {
    let dir = tempfile::tempdir().unwrap();
    let path = "/zones/z1/dns_records?per_page=2";
    for n in 1..=u64::from(LIST_PAGES_MAX) + 1 {
        let at = if n == 1 {
            path.to_string()
        } else {
            format!("{path}&page={n}")
        };
        recorded(dir.path(), &at, page(vec![record("r")], n, 100_000));
    }
    let api = api_over(dir.path());
    let e = cf_list(&api, path).await.expect_err("endless");
    assert!(
        format!("{e:#}").contains(&format!("more than {LIST_PAGES_MAX} pages")),
        "{e:#}"
    );
}

/// An answer that holds no list is an error, from any transport that really answers; a plan that
/// has nothing recorded (the dev environment's dry run) reads an empty list.
#[tokio::test]
async fn l5_an_answer_without_the_list_is_an_error_but_a_plan_with_no_recording_reads_nothing() {
    let dir = tempfile::tempdir().unwrap();
    recorded(
        dir.path(),
        "/accounts/a1/load_balancers/pools",
        json!({"success": false, "errors": [{"code": 10000}]}),
    );
    let api = api_over(dir.path());
    let e = cf_list(&api, "/accounts/a1/load_balancers/pools")
        .await
        .expect_err("no list in the answer");
    assert!(format!("{e:#}").contains("holds no list `result`"), "{e:#}");

    let mut plan = Api::new(CtlConfig::default(), "dev".into(), true);
    plan.transport = Transport::DryRun;
    plan.reads = None;
    let none = cf_list(&plan, "/accounts/a1/load_balancers/pools")
        .await
        .unwrap();
    assert!(none.is_empty(), "{none:?}");
}

/// A server that ignores `page` answers the first for ever: the page named in the answer is
/// checked against the one asked for.
#[tokio::test]
async fn l5_an_answer_of_another_page_than_the_one_asked_for_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = "/zones/z1/dns_records?per_page=2";
    recorded(dir.path(), path, page(vec![record("r1")], 1, 2));
    // the second request is answered with page 1 again
    recorded(
        dir.path(),
        &format!("{path}&page=2"),
        page(vec![record("r1")], 1, 2),
    );
    let api = api_over(dir.path());
    let e = cf_list(&api, path).await.expect_err("page 1 twice");
    assert!(format!("{e:#}").contains("asked for page 2"), "{e:#}");
}

/// X-AR4-19: the load balancing monitor is on page 2 of the account's monitors. `lb sync` made it
/// again (a POST) because it read page 1 as the list; it now reads both pages, finds it, and makes
/// no monitor.
#[test]
fn x_ar4_19_a_monitor_on_page_two_is_found_and_not_made_again() {
    let dir = tempfile::tempdir().unwrap();
    let fixtures = tempfile::tempdir().unwrap();
    let vars = [
        ("AZLIN_SECRET_TRIAL_CLOUDFLARE_ZONE_ID", "z1".to_string()),
        ("AZLIN_SECRET_TRIAL_CLOUDFLARE_ACCOUNT_ID", "a1".to_string()),
    ];
    let fx = fixtures.path().to_path_buf();
    crate::ctl::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.client
            .apply_schema(crate::ctl::control::SCHEMA_SQL)
            .await
            .unwrap();
        let monitors = "/accounts/a1/load_balancers/monitors";
        recorded(
            &fx,
            monitors,
            page(
                vec![json!({"id": "m-other", "description": "something else"})],
                1,
                2,
            ),
        );
        recorded(
            &fx,
            &format!("{monitors}?page=2"),
            page(
                vec![json!({"id": "m-azlin", "description": "azlin /health"})],
                2,
                2,
            ),
        );
        recorded(&fx, "/accounts/a1/load_balancers/pools", page(vec![], 1, 1));
        recorded(
            &fx,
            "/zones/z1/dns_records?per_page=500",
            page(vec![], 1, 1),
        );
        recorded(&fx, "/zones/z1/load_balancers", page(vec![], 1, 1));
        let api = api_over(&fx);
        let plan = lb_sync(&api, &ctl, true).await.expect("lb sync");
        assert!(
            !plan.creates.iter().any(|c| c.contains("monitor")),
            "the monitor on page 2 was made again: {:?}",
            plan.creates
        );
        let calls = api.calls();
        assert!(
            calls.iter().all(|c| c.method == "GET"),
            "nothing to change, so nothing is sent: {calls:?}"
        );
        assert!(
            calls.iter().any(|c| c.path == format!("{monitors}?page=2")),
            "page 2 of the monitors was asked for: {calls:?}"
        );
    });
}

/// X-DELTA-OPS-CMD-24: an answer that carries no pagination at all (a proxy stripped it, an API that
/// changed) was read as "this is the last page", whatever its size: a full page of `per_page=2` with
/// no `result_info` ended the list at two items. A page of the size asked for with no word on
/// whether it is the last is an error naming it; a short page without pagination is the whole list
/// (the control), and so is a path that names no `per_page` (the page size is the API's own).
#[tokio::test]
async fn x_delta_ops_cmd_24_a_full_page_that_carries_no_pagination_is_an_error_not_the_whole_list()
{
    let dir = tempfile::tempdir().unwrap();
    let path = "/zones/z1/dns_records?per_page=2";
    recorded(
        dir.path(),
        path,
        json!({"success": true, "result": [record("r1"), record("r2")]}),
    );
    let api = api_over(dir.path());
    let e = cf_list(&api, path)
        .await
        .expect_err("a full page that does not say it is the last");
    let said = format!("{e:#}");
    assert!(
        said.contains("carries no pagination") && said.contains("2 items"),
        "{said}"
    );
    // a short page without pagination: the whole list
    let short = tempfile::tempdir().unwrap();
    recorded(
        short.path(),
        path,
        json!({"success": true, "result": [record("r1")]}),
    );
    let got = cf_list(&api_over(short.path()), path)
        .await
        .expect("a page under per_page is the last one");
    assert_eq!(got.len(), 1);
    // no per_page in the path: nothing to call full
    let bare = tempfile::tempdir().unwrap();
    let bare_path = "/zones/z1/dns_records";
    recorded(
        bare.path(),
        bare_path,
        json!({"success": true, "result": [record("r1"), record("r2")]}),
    );
    let got = cf_list(&api_over(bare.path()), bare_path)
        .await
        .expect("the API's own page size is unknown");
    assert_eq!(got.len(), 2);
    // and a full page that does carry its pagination is read as before
    let ok = tempfile::tempdir().unwrap();
    recorded(
        ok.path(),
        path,
        page(vec![record("r1"), record("r2")], 1, 1),
    );
    assert_eq!(cf_list(&api_over(ok.path()), path).await.unwrap().len(), 2);
}
