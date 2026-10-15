//! The operator's side of prices: a plan names the version a draft would get, what changes for
//! new customers, the margins by fill and stage and the issuer keys new tiers need; a change for
//! existing customers needs its notice; the report is one offline page.

use std::collections::BTreeSet;

use azlin_proto::ladder::{self, LadderParams};
use azlin_proto::placement::sign::MapKey;
use azlin_proto::prices::{self, Book, Ladder, Sold, SoldTier};

use super::prices::*;

const T0: i64 = 1_791_255_600; // 2026-10-06T03:00:00Z
const DAY: i64 = 86_400;
const TB: u64 = 1_000_000_000_000;

fn decided(version: u64, from: i64) -> Ladder {
    let mut l = prices::seed("decided").expect("seed");
    l.version = version;
    l.active_from = Some(from);
    l
}

/// The book of `ladders`, each signed with one key.
fn book(ladders: &[Ladder]) -> Book {
    let key = MapKey::from_seed(0, [3; 32]);
    let trust =
        azlin_proto::placement::sign::key_trust(&[key.pin(0)], &[], &[key.root_row(0)], false);
    let rows: Vec<_> = ladders
        .iter()
        .map(|l| prices::sign_ladder(&key, l, 0).expect("signs"))
        .collect();
    let (b, refused) = Book::from_rows(&trust, &rows, &[], T0);
    assert!(refused.is_empty(), "{refused:?}");
    b
}

fn draft(name: &str) -> Draft {
    Draft {
        ladder: prices::seed(name).expect("seed"),
        params: None,
        competitors_version: None,
    }
}

#[test]
fn a_date_or_now_reads_as_a_time() {
    assert_eq!(when("now", T0).expect("now"), T0);
    assert_eq!(
        when("2026-11-01", T0).expect("a day"),
        azlin_proto::time::parse_iso("2026-11-01T00:00:00Z").expect("iso")
    );
    assert_eq!(
        when("2026-11-01T12:00:00Z", T0).expect("a time"),
        azlin_proto::time::parse_iso("2026-11-01T12:00:00Z").expect("iso")
    );
    assert!(when("next tuesday", T0).is_err());
}

#[test]
fn the_plan_of_a_draft_names_its_version_its_changes_and_the_keys_new_tiers_need() {
    let b = book(&[decided(1, 0)]);
    let keys: BTreeSet<String> = [
        "100GB", "200GB", "500GB", "1TB", "2TB", "5TB", "10TB", "20TB",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let p = plan_doc(
        "default",
        &draft("default"),
        &b,
        None,
        &Sold::default(),
        &keys,
        2026,
        T0,
        T0,
    );
    assert!(p.ok, "{:?}", p.error);
    assert_eq!(p.version, 2);
    assert_eq!(p.against, Some(1));
    assert_eq!(p.ladder.active_from, Some(T0));
    assert_eq!(p.new_tiers, ["50GB", "3TB", "6TB", "12TB"]);
    assert_eq!(p.missing_issuer_keys, ["50GB", "3TB", "6TB", "12TB"]);
    let change = |id: &str| {
        p.tiers
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.change.clone())
            .unwrap_or_default()
    };
    assert_eq!(change("1TB"), "dearer");
    assert_eq!(change("20TB"), "cheaper");
    assert_eq!(change("50GB"), "new");
    assert!(
        p.warnings.iter().any(|w| w.contains("new customers only")),
        "{:?}",
        p.warnings
    );
}

#[test]
fn a_plan_warns_about_tiers_that_lose_money_at_full_fill_and_tiers_that_do_not_fit() {
    let b = book(&[decided(1, 0)]);
    let map = {
        let mut m = azlin_proto::placement::map::ClusterMap::first(
            "eu1",
            azlin_proto::placement::map::Rule::ONE_SERVER,
            0,
        );
        m.dcs.push(azlin_proto::placement::map::Dc {
            id: 1,
            name: "ams1".into(),
            metro: "ams".into(),
        });
        m.servers.push(azlin_proto::placement::map::Server {
            id: 1,
            dc: 1,
            name: "s1".into(),
            sign_pubkey: "c2lnbg==".into(),
            cluster_addr: "10.0.0.1:7000".into(),
            public_url: String::new(),
        });
        for id in 1..=12 {
            m.disks.push(azlin_proto::placement::map::Disk {
                id,
                server: 1,
                tag: format!("t{id}"),
                capacity_gb: 16_000,
                state: azlin_proto::placement::map::DiskState::In,
                weight_milli: 1000,
            });
        }
        m
    };
    let cap = prices::capacity_of(&map);
    let mut sold = Sold::default();
    sold.tiers.insert(
        "1TB".into(),
        SoldTier {
            drives: 110,
            quota_bytes: 110 * TB,
        },
    );
    let keys = BTreeSet::new();
    let p = plan_doc(
        "default",
        &draft("default"),
        &b,
        Some(&cap),
        &sold,
        &keys,
        2026,
        T0,
        T0,
    );
    let lossy = p
        .warnings
        .iter()
        .any(|w| w.contains("10TB") && w.contains("100 % fill"));
    assert!(lossy, "{:?}", p.warnings);
    assert_eq!(p.closed, ["20TB"], "20 TB does not fit 18 TB left");
}

#[test]
fn the_margins_cover_four_fills_on_every_stage() {
    let l = decided(1, 0);
    let m = tier_margins(&l, &LadderParams::default());
    assert_eq!(m.len(), l.tiers.len());
    let one = m.iter().find(|t| t.tier == "1TB").expect("1TB");
    assert_eq!(one.stages.len(), ladder::STAGES.len());
    let stage0 = &one.stages[0];
    assert_eq!(stage0.stage, "0");
    let fills: Vec<u32> = stage0.fills.iter().map(|f| f.fill_permille).collect();
    assert_eq!(fills, FILLS);
    let at30 = stage0
        .fills
        .iter()
        .find(|f| f.fill_permille == 300)
        .expect("30 %");
    let want = ladder::margin(
        1000,
        5999,
        ladder::Period::Year,
        300,
        675,
        &LadderParams::default(),
    );
    assert_eq!(at30.year, want);
}

#[test]
fn a_change_that_costs_customers_more_needs_its_notice() {
    let v2 = {
        let mut l = decided(2, T0);
        if let Some(t) = l.tiers.iter_mut().find(|t| t.id == "1TB") {
            t.prices.insert(
                "EUR".into(),
                prices::TierPrice {
                    month_cents: 699,
                    year_cents: 6999,
                },
            );
        }
        l
    };
    let b = book(&[decided(1, 0), v2]);
    let short = schedule_plan(&b, 1, 2, &[], T0, T0 + 30 * DAY, "", T0);
    assert!(short.is_err(), "30 days is too short");
    let ok = schedule_plan(&b, 1, 2, &[], T0, T0 + prices::NOTICE_DAYS * DAY, "", T0)
        .expect("two months");
    assert_eq!(ok.id, 1);
    assert_eq!((ok.from_version, ok.to_version), (1, 2));
    assert!(
        schedule_plan(&b, 1, 9, &[], T0, T0 + 90 * DAY, "", T0).is_err(),
        "no version 9"
    );
    assert!(
        schedule_plan(&b, 1, 2, &[], T0 - DAY, T0 + 90 * DAY, "", T0).is_err(),
        "an announcement is not dated back"
    );
}

#[test]
fn the_report_is_the_pricing_explorer_with_our_table_ladders_and_running_costs() {
    let competitors = ladder::seed_competitors();
    let drafts = vec![("decided".to_string(), decided(0, 0))];
    let active = decided(1, T0);
    let model = azlin_tax::costmodel::Model::default();
    let html = explorer_html(&competitors, &drafts, Some(&active), &model).expect("the page");
    assert!(html.starts_with("<!doctype html>") || html.starts_with("<!DOCTYPE html>"));
    assert!(!html.contains("<script src"), "no external script");
    let open = r#"<script id="data" type="application/json">"#;
    let start = html.find(open).expect("the data block") + open.len();
    let len = html[start..].find("</script>").expect("its end");
    let data: serde_json::Value = serde_json::from_str(&html[start..start + len]).expect("JSON");
    for provider in competitors.providers() {
        assert!(
            data["providers"]
                .as_array()
                .is_some_and(|a| a.contains(&serde_json::json!(provider))),
            "{provider}"
        );
    }
    assert_eq!(
        data["competitors"].as_array().map(Vec::len),
        Some(competitors.plans.len())
    );
    assert!(data["ladders"]["decided"].is_array(), "the drafts");
    assert!(data["ladders"]["active"].is_array(), "the active ladder");
    let per_server: i64 = model.per_server.iter().map(|i| i.cents).sum();
    assert_eq!(
        data["assumptions"]["rent_monthly"],
        serde_json::json!(per_server as f64 / 100.0),
        "the cost model's server rent"
    );
    assert!(data["mix"].is_array(), "the page's own assumptions stay");
}
