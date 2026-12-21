use super::*;

fn line(seq: u64, kind: &str, amount: u64, extra: u64, after: (u64, u64, u64)) -> Line<'_> {
    Line { seq, kind, amount, extra, balance: after.0, held: after.1, owed: after.2 }
}

fn good() -> Vec<Line<'static>> {
    vec![
        line(1, "deposit", 10, 0, (10, 0, 0)),
        line(2, "hold", 6, 0, (10, 6, 0)),
        line(3, "settle", 4, 2, (6, 0, 0)),
        line(4, "storage_day", 9, 3, (0, 0, 3)),
        line(5, "deposit", 5, 3, (2, 0, 0)),
        line(6, "reversal", 7, 5, (0, 0, 5)),
        line(7, "limit", 99, 0, (0, 0, 5)),
    ]
}

fn sum(lines: &[Line<'_>]) -> Result<Sum, Wrong> {
    lines.iter().try_fold(Sum::default(), |s, l| s.add(l))
}

#[test]
fn a_whole_journal_adds_up() {
    assert_eq!(sum(&good()), Ok(Sum { seq: 7, balance: 0, held: 0, owed: 5 }));
}

#[test]
fn a_changed_missing_or_unknown_row_is_found() {
    let mut raised = good();
    raised[0].amount = 1000;
    assert_eq!(sum(&raised), Err(Wrong::Sum { seq: 1 }));
    let mut both = good();
    both[0].amount = 1000;
    both[0].balance = 1000;
    assert_eq!(sum(&both), Err(Wrong::Sum { seq: 2 }), "the row after a changed one says so");
    let mut missing = good();
    missing.remove(1);
    assert_eq!(sum(&missing), Err(Wrong::Seq { want: 2, got: 3 }));
    let mut other = good();
    other[2].kind = "gift";
    assert_eq!(sum(&other), Err(Wrong::Kind { seq: 3, kind: "gift".into() }));
}

#[test]
fn a_hold_above_the_balance_is_wrong() {
    let lines = [line(1, "deposit", 5, 0, (5, 0, 0)), line(2, "hold", 6, 0, (5, 6, 0))];
    assert_eq!(sum(&lines), Err(Wrong::Sum { seq: 2 }));
}
