use super::*;

fn usd() -> Currency {
    Currency::parse("USD").expect("USD")
}

fn dec() -> Month {
    Month { year: 2026, month: 12 }
}

#[test]
fn a_project_limit_names_the_project_and_the_command() {
    let r = Refusal::Spend {
        bound: Bound::ProjectLimit,
        needed: Micros(30_000),
        left: Micros(40_000),
        used: Micros(4_960_000),
        limit: Micros(5_000_000),
        month: dec(),
        project: "azul".into(),
    };
    assert_eq!(
        r.message(&usd()),
        "Spend limit reached: 4.96 of 5.00 USD used in December (project azul). Job not started. Raise: azci credits limit 10 --project azul"
    );
    assert_eq!(r.exit_code(), 9);
}

#[test]
fn an_account_limit_names_the_account() {
    let r = Refusal::Spend {
        bound: Bound::AccountLimit,
        needed: Micros(30_000),
        left: Micros(0),
        used: Micros(5_000_000),
        limit: Micros(5_000_000),
        month: dec(),
        project: "azul".into(),
    };
    assert_eq!(
        r.message(&usd()),
        "Spend limit reached: 5.00 of 5.00 USD used in December (account). Job not started. Raise: azci credits limit 10"
    );
}

#[test]
fn a_low_balance_asks_for_a_top_up() {
    let r = Refusal::Spend {
        bound: Bound::Balance,
        needed: Micros(100_000),
        left: Micros(20_000),
        used: Micros(0),
        limit: Micros(5_000_000),
        month: dec(),
        project: "azul".into(),
    };
    assert_eq!(
        r.message(&usd()),
        "Balance too low: 0.02 USD available, the job needs 0.10 USD held. Job not started. Top up: azci credits topup 5"
    );
}

#[test]
fn suggestions_cover_the_need() {
    assert_eq!(suggested_limit(Micros(5_000_000), Micros(5_000_000), Micros(12_000_000)), 17);
    assert_eq!(suggested_limit(Micros(0), Micros(0), Micros(1)), 1);
    assert_eq!(suggested_topup(Micros(7_500_000)), 10);
    assert_eq!(suggested_topup(Micros(1)), 5);
}

#[test]
fn other_refusals_exit_with_two() {
    let r = Refusal::OwnerOnly { scope: Scope::Project("azul".into()) };
    assert_eq!(r.exit_code(), 2);
    assert_eq!(
        r.message(&usd()),
        "Limit unchanged: only an owner device raises the limit of the project azul or switches it off."
    );
    assert!(Refusal::BadName { name: "x".repeat(500) }.message(&usd()).len() < 120);
}
