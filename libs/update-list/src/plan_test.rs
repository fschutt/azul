use azlin_update_flow::part::{Have, Kind, Newer, Offer, Way, Weight};

use super::*;

fn part(id: &str, place: Where, offer: Offer) -> Part {
    Part { id: id.into(), kind: Kind::Azci, name: id.into(), place, have: Have::Version("1".into()), offer, way: Way::Flow, kept: None }
}

fn newer(weight: Weight) -> Offer {
    Offer::Newer(Newer { version: "2".into(), weight, news: String::new(), bytes: None, away_seconds: None })
}

#[test]
fn holes_come_first_then_the_rest_by_place_and_what_is_up_to_date_last() {
    let machine = |name: &str| Where::Machine(name.into());
    let parts = [
        part("fine", machine("a"), Offer::None),
        part("late-b", machine("b"), newer(Weight::Ordinary)),
        part("late-here", Where::ThisComputer, newer(Weight::Ordinary)),
        part("hole", machine("b"), newer(Weight::Security { holes: vec!["GHSA-1".into()] })),
        part("silent", machine("b"), Offer::NoAnswer("no route".into())),
    ];
    let rests = Progress::Rests;
    let list: Vec<(&Part, &Progress)> = parts.iter().map(|part| (part, &rests)).collect();
    let got: Vec<(Band, Vec<&str>)> = groups(&list).into_iter().map(|group| (group.band, group.cards.iter().map(|at| parts[*at].id.as_str()).collect())).collect();
    assert_eq!(got, vec![(Band::Security, vec!["hole"]), (Band::Rest, vec!["late-here"]), (Band::Rest, vec!["late-b", "silent"]), (Band::UpToDate, vec!["fine"])]);
}

#[test]
fn what_was_updated_just_now_is_not_folded_away() {
    let fine = part("fine", Where::ThisComputer, Offer::None);
    assert_eq!(band(&fine, &Progress::Rests), Band::UpToDate);
    assert_eq!(band(&fine, &Progress::Runs("Testing".into())), Band::Rest);
    assert_eq!(band(&fine, &Progress::Ended { verdict: Verdict::Good, text: "5 of 5".into() }), Band::Rest);
}

#[test]
fn an_id_is_letters_digits_and_dashes() {
    assert_eq!(slug("plugin:forms@shop.example"), "plugin-forms-shop-example");
    assert_eq!(slug("azsheets"), "azsheets");
}
