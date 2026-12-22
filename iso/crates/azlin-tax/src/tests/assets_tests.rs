use super::*;

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn asset(id: &str, kind: &str, cost: Cents, day: &str, method: Method, life: u32) -> Asset {
    Asset {
        id: id.into(),
        kind: kind.into(),
        label: format!("{kind} {id}"),
        supplier: "Example Hardware B.V.".into(),
        invoice_ref: format!("INV-{id}"),
        acquired: d(day),
        cost,
        method,
        life_months: life,
        installed_in: None,
        disposal: None,
    }
}

fn line_of<'a>(r: &'a Register, id: &str) -> &'a Line {
    r.lines
        .iter()
        .find(|l| l.id == id)
        .expect("the asset's line")
}

#[test]
fn methods_parse_from_the_inventorys_words_and_their_aliases() {
    assert_eq!(Method::parse("straight-line"), Some(Method::StraightLine));
    assert_eq!(Method::parse("linear"), Some(Method::StraightLine));
    assert_eq!(Method::parse("immediate"), Some(Method::Immediate));
    assert_eq!(Method::parse("gwg"), Some(Method::Immediate));
    assert_eq!(Method::parse("one-year"), Some(Method::OneYear));
    assert_eq!(Method::parse("pool"), Some(Method::Pool));
    assert_eq!(Method::parse("Sammelposten"), Some(Method::Pool));
    assert_eq!(Method::parse("expense"), Some(Method::Expense));
    assert_eq!(Method::parse("none"), Some(Method::Rented));
    assert_eq!(Method::parse(""), Some(Method::Rented));
    assert_eq!(Method::parse("declining"), None);
    for m in Method::ALL {
        assert_eq!(Method::parse(m.as_str()), Some(m), "{m:?} round-trips");
    }
}

#[test]
fn a_server_on_straight_line_depreciates_by_the_month_from_its_purchase_month() {
    // § 7 (1) Satz 4 EStG: the month of purchase counts in full
    let s = asset(
        "s1",
        "server",
        360_000,
        "2026-10-15",
        Method::StraightLine,
        36,
    );
    let all = vec![s];
    let by_year: Vec<Cents> = (2026..=2029)
        .map(|y| line_of(&register(&all, y), "s1").depreciation)
        .collect();
    assert_eq!(by_year, vec![30_000, 120_000, 120_000, 90_000]);
    let last = register(&all, 2029);
    assert_eq!(line_of(&last, "s1").closing, 0);
    assert_eq!(line_of(&last, "s1").accumulated, 360_000);
    let first = register(&all, 2026);
    let l = line_of(&first, "s1");
    assert_eq!((l.opening, l.addition, l.closing), (0, 360_000, 330_000));
    assert_eq!(l.asset_account, skr04::EQUIPMENT);
    assert_eq!(l.depreciation_account, skr04::DEPRECIATION);
}

#[test]
fn the_one_year_life_writes_computer_hardware_off_in_the_year_it_is_bought() {
    // BMF letter of 2022-02-22 (IV C 3 - S 2190/21/10002 :025): a one-year life, and the full
    // amount in the year of purchase is not objected to
    let w = asset("w1", "other", 150_000, "2026-11-20", Method::OneYear, 0);
    let all = vec![w];
    let y1 = register(&all, 2026);
    assert_eq!(line_of(&y1, "w1").depreciation, 150_000);
    assert_eq!(line_of(&y1, "w1").closing, 0);
    // still owned: it stays in the register at zero until it leaves
    let y2 = register(&all, 2027);
    let l = line_of(&y2, "w1");
    assert_eq!((l.opening, l.depreciation, l.closing), (0, 0, 0));
}

#[test]
fn a_low_value_asset_up_to_800_euros_is_written_off_at_once_and_above_it_is_refused() {
    let ok = asset("g1", "other", 79_900, "2026-03-02", Method::Immediate, 0);
    let too_dear = asset("g2", "other", 80_001, "2026-03-02", Method::Immediate, 0);
    let all = vec![ok, too_dear];
    let r = register(&all, 2026);
    let l = line_of(&r, "g1");
    assert_eq!((l.depreciation, l.closing), (79_900, 0));
    assert_eq!(l.asset_account, skr04::GWG);
    assert_eq!(l.depreciation_account, skr04::DEPRECIATION_GWG);
    // the refused one depreciates nothing until its record is corrected
    assert_eq!(line_of(&r, "g2").depreciation, 0);
    let errors: Vec<&Finding> = r
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].id, "g2");
    assert!(!r.closable(), "a year with an error does not close");
}

#[test]
fn a_low_value_asset_leaves_the_register_after_its_year() {
    let g = asset("g1", "other", 30_000, "2026-03-02", Method::Immediate, 0);
    let all = vec![g];
    assert!(register(&all, 2027).lines.is_empty());
}

#[test]
fn the_pool_takes_a_fifth_a_year_for_five_years_whatever_the_month() {
    // § 6 (2a) EStG: a fifth in the year it is formed and the next four, even if bought on
    // 30 December, and a disposal does not reduce it
    let mut p = asset("p1", "other", 60_000, "2026-12-30", Method::Pool, 0);
    p.disposal = Some(Disposal {
        day: d("2027-05-01"),
        proceeds: 10_000,
        reason: "sold".into(),
    });
    let all = vec![p];
    let by_year: Vec<Cents> = (2026..=2030)
        .map(|y| line_of(&register(&all, y), "p1").depreciation)
        .collect();
    assert_eq!(by_year, vec![12_000; 5]);
    let sold = register(&all, 2027);
    let l = line_of(&sold, "p1");
    assert_eq!(
        (l.disposal, l.proceeds),
        (0, 10_000),
        "the pool keeps its value"
    );
    assert!(register(&all, 2031).lines.is_empty());
    assert_eq!(
        line_of(&register(&all, 2026), "p1").asset_account,
        skr04::POOL
    );
}

#[test]
fn the_pool_needs_a_cost_between_250_and_1000_euros() {
    let low = asset("p1", "other", 25_000, "2026-02-01", Method::Pool, 0);
    let high = asset("p2", "other", 100_001, "2026-02-01", Method::Pool, 0);
    let r = register(&[low, high], 2026);
    let ids: Vec<&str> = r
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .map(|f| f.id.as_str())
        .collect();
    assert_eq!(ids, vec!["p1", "p2"]);
}

#[test]
fn the_pool_and_the_immediate_write_off_do_not_mix_in_one_year_between_250_and_800_euros() {
    // § 6 (2a) Satz 5 EStG: the choice holds for every such asset of the fiscal year
    let g = asset("g1", "other", 50_000, "2026-04-01", Method::Immediate, 0);
    let p = asset("p1", "other", 60_000, "2026-09-01", Method::Pool, 0);
    // a cheap one below 250 may still be written off at once
    let cheap = asset("g2", "other", 20_000, "2026-09-01", Method::Immediate, 0);
    let r = register(&[g, p, cheap], 2026);
    let mixed: Vec<&Finding> = r
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    assert_eq!(mixed.len(), 1, "{:?}", r.findings);
    assert!(mixed[0].text.contains("6 (2a)"), "{}", mixed[0].text);
}

#[test]
fn a_disposed_disk_leaves_with_its_book_value_and_its_proceeds() {
    let mut disk = asset("k1", "disk", 36_000, "2026-01-10", Method::StraightLine, 36);
    disk.disposal = Some(Disposal {
        day: d("2027-06-05"),
        proceeds: 5_000,
        reason: "failed SMART, sold for parts".into(),
    });
    let all = vec![disk];
    assert_eq!(line_of(&register(&all, 2026), "k1").depreciation, 12_000);
    let out = register(&all, 2027);
    let l = line_of(&out, "k1");
    // depreciated through the month it left (June)
    assert_eq!(l.depreciation, 6_000);
    assert_eq!((l.disposal, l.proceeds, l.closing), (18_000, 5_000, 0));
    assert_eq!(l.disposed, Some(d("2027-06-05")));
    assert_eq!((out.totals.losses, out.totals.gains), (13_000, 0));
    assert!(register(&all, 2028).lines.is_empty());
}

#[test]
fn a_disposal_above_the_book_value_is_a_gain() {
    let mut s = asset("s1", "server", 120_000, "2026-01-01", Method::OneYear, 0);
    s.disposal = Some(Disposal {
        day: d("2028-03-01"),
        proceeds: 20_000,
        reason: "sold".into(),
    });
    let r = register(&[s], 2028);
    assert_eq!((r.totals.gains, r.totals.losses), (20_000, 0));
}

#[test]
fn a_disposal_before_the_purchase_is_refused() {
    let mut s = asset(
        "s1",
        "server",
        120_000,
        "2026-05-01",
        Method::StraightLine,
        36,
    );
    s.disposal = Some(Disposal {
        day: d("2026-04-01"),
        proceeds: 0,
        reason: "typo".into(),
    });
    let r = register(&[s], 2026);
    assert!(r
        .findings
        .iter()
        .any(|f| f.severity == Severity::Error && f.id == "s1"));
}

#[test]
fn a_disk_built_into_a_server_follows_the_servers_remaining_life() {
    // a disk added later is a subsequent cost of the server: it is depreciated over what is left
    // of the server's life (Jul 2026 .. Dec 2028 = 30 months)
    let server = asset(
        "s1",
        "server",
        360_000,
        "2026-01-01",
        Method::StraightLine,
        36,
    );
    let mut disk = asset("k1", "disk", 30_000, "2026-07-01", Method::Immediate, 0);
    disk.installed_in = Some("s1".into());
    let all = vec![server, disk];
    let p = plan(&all[1], &all);
    assert_eq!((p.method, p.life_months), (Method::StraightLine, 30));
    let r = register(&all, 2026);
    assert_eq!(line_of(&r, "k1").depreciation, 6_000);
    assert_eq!(line_of(&r, "k1").asset_account, skr04::EQUIPMENT);
    // no low-value warning: it is not booked as one
    assert!(!r.findings.iter().any(|f| f.id == "k1"), "{:?}", r.findings);
}

#[test]
fn a_disk_in_a_one_year_server_is_written_off_with_it() {
    let server = asset("s1", "server", 200_000, "2026-01-01", Method::OneYear, 0);
    let mut disk = asset("k1", "disk", 30_000, "2027-02-01", Method::StraightLine, 36);
    disk.installed_in = Some("s1".into());
    let all = vec![server, disk];
    assert_eq!(plan(&all[1], &all).method, Method::OneYear);
    assert_eq!(line_of(&register(&all, 2027), "k1").depreciation, 30_000);
}

#[test]
fn a_disk_as_a_low_value_asset_of_its_own_is_flagged_because_it_works_only_inside_a_server() {
    // § 6 (2) Satz 2 EStG: not usable on its own, so no low-value asset (an external disk would be)
    let disk = asset("k1", "disk", 25_000, "2026-07-01", Method::Immediate, 0);
    let r = register(&[disk], 2026);
    assert!(r
        .findings
        .iter()
        .any(|f| f.id == "k1" && f.severity == Severity::Warn && f.text.contains("6 (2)")));
    assert!(r.closable(), "a warning does not stop the year");
}

#[test]
fn a_rack_server_on_the_one_year_life_is_flagged_for_the_small_scale_server_test() {
    let s = asset("s1", "server", 400_000, "2026-07-01", Method::OneYear, 0);
    let r = register(&[s], 2026);
    let w = r
        .findings
        .iter()
        .find(|f| f.id == "s1")
        .expect("a warning on the server");
    assert_eq!(w.severity, Severity::Warn);
    assert!(w.text.contains("Small-Scale-Server"), "{}", w.text);
}

#[test]
fn a_replacement_disk_is_a_repair_and_not_an_asset() {
    let all = vec![asset(
        "k9",
        "disk",
        25_000,
        "2026-08-01",
        Method::Expense,
        0,
    )];
    let r = register(&all, 2026);
    assert!(r.lines.is_empty());
    assert_eq!(r.expensed.len(), 1);
    assert_eq!(r.expensed[0].depreciation, 25_000);
    assert_eq!(r.expensed[0].depreciation_account, skr04::REPAIRS);
    assert!(
        register(&all, 2027).expensed.is_empty(),
        "a cost of its year only"
    );
}

#[test]
fn rented_servers_are_not_in_the_register() {
    let rented = asset("r1", "server", 0, "2026-10-01", Method::Rented, 0);
    let r = register(&[rented], 2026);
    assert!(r.lines.is_empty() && r.expensed.is_empty() && r.findings.is_empty());
}

#[test]
fn a_straight_line_asset_without_a_life_is_refused() {
    let s = asset(
        "s1",
        "server",
        360_000,
        "2026-10-15",
        Method::StraightLine,
        0,
    );
    let r = register(&[s], 2026);
    assert!(!r.closable());
    assert_eq!(line_of(&r, "s1").depreciation, 0);
}

#[test]
fn the_register_totals_add_up_and_split_the_depreciation_by_account() {
    let s = asset(
        "s1",
        "server",
        360_000,
        "2026-01-01",
        Method::StraightLine,
        36,
    );
    let g = asset("g1", "other", 50_000, "2026-02-01", Method::Immediate, 0);
    let mut k = asset("k1", "disk", 36_000, "2025-01-10", Method::StraightLine, 36);
    k.disposal = Some(Disposal {
        day: d("2026-03-31"),
        proceeds: 0,
        reason: "scrapped".into(),
    });
    let r = register(&[s, g, k], 2026);
    let t = &r.totals;
    assert_eq!(
        t.opening + t.additions - t.depreciation - t.disposals,
        t.closing
    );
    assert_eq!(t.additions, 410_000);
    assert_eq!(
        t.depreciation_by_account.get(skr04::DEPRECIATION_GWG),
        Some(&50_000)
    );
    // the server's 12 months and the disk's 3 months of 2026
    assert_eq!(
        t.depreciation_by_account.get(skr04::DEPRECIATION),
        Some(&(120_000 + 3_000))
    );
    assert_eq!(r.year, 2026);
}
