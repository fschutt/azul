//! `azctl map pay-at`: the site that the operator names is the one that the signed map says, and nobody has to pay before there is one.

use azlin_proto::placement::fixture;
use azlin_proto::placement::map::{Rule, SignUp};
use clap::Parser;

use super::super::changes::changes;
use super::super::sign_up::set_sign_up;
use super::*;

#[derive(clap::Parser)]
struct Line {
    #[command(flatten)]
    args: PayAtArgs,
}

fn cluster() -> ClusterMap {
    fixture::first("eu1", Rule::ONE_SERVER, 0)
}

/// `azctl map pay-at` followed by `word`.
fn say(map: &mut ClusterMap, word: &str) -> Result<(), String> {
    let line = Line::try_parse_from(["pay-at", word]).map_err(|e| e.to_string())?;
    set_pay_at(map, line.args.read()).map_err(|e| e.to_string())
}

fn site(name: &str) -> PayAt {
    let host = HostName::parse(name).expect("a name");
    PayAt::Site { host }
}

#[test]
fn the_operator_names_the_site() {
    let mut map = cluster();
    assert_eq!(say(&mut map, "pay.example.com"), Ok(()));
    assert_eq!(map.pay_at, site("pay.example.com"));
    assert_eq!(say(&mut map, "nobody"), Ok(()));
    assert_eq!(map.pay_at, PayAt::Nobody);
}

/// RED when a site gets into the draft that is not the name alone.
#[test]
fn a_slip_changes_nothing() {
    let mut map = cluster();
    for word in [
        "",
        "https://pay.example.com",
        "pay.example.com:443",
        "pay.example.com/card",
        "Pay.example.com",
        "192.0.2.7",
        "Nobody",
    ] {
        assert!(say(&mut map, word).is_err(), "{word:?}");
        assert_eq!(map, cluster(), "{word:?}");
    }
}

/// RED when a draft asks for money and names no site, in whichever order the operator says the two things.
#[test]
fn nobody_has_to_pay_before_there_is_a_site() {
    let mut map = cluster();
    let too_early = set_sign_up(&mut map, SignUp::Paid).expect_err("no site yet");
    assert!(too_early.to_string().contains("azctl map pay-at"));
    assert_eq!(map, cluster());

    say(&mut map, "pay.example.com").expect("a site");
    set_sign_up(&mut map, SignUp::Paid).expect("there is a site");
    let with_both = map.clone();
    let without = say(&mut map, "nobody").expect_err("accounts cost money");
    assert!(without.contains("azctl map sign-up"), "{without}");
    assert_eq!(map, with_both);
    say(&mut map, "pay.other.example").expect("another site");
}

/// RED when the plan hides that people will pay somewhere else.
#[test]
fn the_plan_shows_the_site() {
    let lines = |old: PayAt, new: PayAt| -> Vec<String> {
        let of = |pay_at| ClusterMap {
            pay_at,
            ..cluster()
        };
        let all = changes(Some(&of(old)), &of(new));
        all.iter().map(ToString::to_string).collect()
    };
    assert_eq!(
        lines(site("pay.example.com"), site("pay.other.example")),
        ["the cluster: its site for paying changes from pay.example.com to pay.other.example"]
    );
    assert_eq!(
        lines(PayAt::Nobody, site("pay.example.com")),
        ["the cluster: its site for paying changes from nobody to pay.example.com"]
    );
}
