use serde_json::json;

use super::*;

const NOW: u64 = 1_800_000_000;

fn proxy(name: &str, traffic: Value) -> Value {
    json!({ "name": name, "reachable": true, "memory": { "total_bytes": 1000, "surge_headroom_bytes": 200 }, "sites": [{
        "host": "shop.example.org", "live": { "version": 14 }, "rollout": { "percent": 10, "new_version": 15, "old_version": 14 }, "pinned": true,
        "memory_index_bytes": 1, "memory_body_bytes": 2, "app_cache_bytes": 3, "certificate": { "state": "serving", "ended": false, "days_left": 61 },
        "services": { "relay": { "state": "failed", "since": 5, "note": "the database\ndoes not answer" } }, "traffic": traffic,
        "rolled_back": { "at": 9, "new": { "version": 15, "visitors": 110, "failed": 20 }, "old": { "version": 14, "visitors": 901, "failed": 1 } } }] })
}

fn traffic(requests: u64, p50: u64) -> Value {
    json!({ "checked": NOW, "requests": requests, "errors": 2, "p50_us": p50, "p95_us": 9, "surges": [[100, 400]], "versions": [{ "version": 15, "requests": 10, "errors": 1 }], "steps": [[300, requests, 2, p50, 9, 1, 2, 3, 4, 5, 6]] })
}

#[test]
fn the_answers_of_the_servers_are_read_and_put_together() {
    let text = json!({ "proxies": [proxy("a", traffic(100, 10)), proxy("b", traffic(300, 50)), { "name": "c", "reachable": false, "sites": null }, proxy("old", Value::Null)] }).to_string();
    let day = SiteDay::parse(text.as_bytes(), "shop.example.org").unwrap();
    assert_eq!((day.servers.len(), day.counting().count(), day.requests(), day.errors()), (4, 2, 400, 4));
    assert_eq!(day.speed_us().0, 40, "300 of the 400 took 50");
    assert_eq!(day.merged(), vec![Step { start: 300, requests: 400, errors: 4, p50_us: 40, p95_us: 9, cache_hits: 2, cache_asks: 4, app_us: 3, database_us: 4, memory_bytes: 10, peak: 12 }]);
    assert_eq!(day.versions(), vec![VersionTally { version: 15, requests: 20, errors: 2 }]);
    assert_eq!(day.surges(), vec![(100, 400)]);
    let a = &day.servers[0];
    assert_eq!((a.live, a.rollout, a.memory_bytes, a.memory_free, a.certificate_days), (Some(14), Some((15, Some(14), 10)), 6, 200, Some(61)));
    assert_eq!(a.taken_back, Some(TakenBack { at: 9, new: VersionCrowd { version: 15, visitors: 110, failed: 20 }, old: VersionCrowd { version: 14, visitors: 901, failed: 1 } }));
    assert_eq!(a.relay.as_ref().unwrap().note, "the databasedoes not answer");
    assert!(!day.servers[2].reachable && !day.servers[3].counts);
}

#[test]
fn a_text_that_is_no_answer_is_none_and_an_empty_one_has_no_numbers() {
    assert_eq!(SiteDay::parse(b"nothing", "a"), None);
    assert_eq!(SiteDay::parse(b"{}", "a"), None);
    let empty = SiteDay::parse(b"{\"proxies\":[]}", "a").unwrap();
    assert_eq!((empty.requests(), empty.speed_us(), empty.peak(), empty.merged().len()), (0, (0, 0), None, 0));
}

#[test]
fn the_sample_day_is_a_whole_day_with_one_surge() {
    for hour in 0..24 {
        let day = SiteDay::sample("shop.example.org", NOW + hour * 3_600 + hour * 299, false);
        assert_eq!((day.merged().len(), day.surges().len()), (288, 1));
        let (_, at) = day.peak().unwrap();
        assert!((day.surges()[0].0..day.surges()[0].1).contains(&at), "{hour}");
    }
    assert!(SiteDay::sample("a", NOW, true).servers.iter().all(|server| server.taken_back.is_some()));
}
