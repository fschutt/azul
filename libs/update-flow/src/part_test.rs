use super::*;

fn part(id: &str, kind: Kind, place: Where, have: Have, offer: Offer) -> Part {
    Part { id: id.into(), kind, name: id.into(), place, have, offer, kept: None }
}

fn newer(holes: &[&str]) -> Offer {
    let weight = if holes.is_empty() { Weight::Ordinary } else { Weight::Security { holes: holes.iter().map(ToString::to_string).collect() } };
    Offer::Newer(Newer { version: "2".into(), weight, news: String::new(), bytes: None, away_seconds: None })
}

fn list() -> Vec<Part> {
    let have = || Have::Version("1".into());
    vec![
        part("new", Kind::Plugin, Where::Site("s".into()), Have::NotInstalled, newer(&["X"])),
        part("fine", Kind::App, Where::ThisComputer, have(), Offer::None),
        part("quiet", Kind::Azci, Where::Machine("b".into()), have(), Offer::NoAnswer("off".into())),
        part("app", Kind::App, Where::ThisComputer, have(), newer(&[])),
        part("proxy", Kind::Azproxy, Where::Machine("a".into()), Have::NotKnown, newer(&[])),
        part("hole", Kind::Plugin, Where::Site("s".into()), have(), newer(&["GHSA-1"])),
    ]
}

#[test]
fn holes_come_first_and_what_is_not_known_is_not_up_to_date() {
    let mut parts = list();
    sort(&mut parts);
    let ids: Vec<&str> = parts.iter().map(|part| part.id.as_str()).collect();
    assert_eq!(ids, ["hole", "app", "proxy", "quiet", "fine", "new"]);
    assert_eq!(parts[3].shelf(), Shelf::Unclear);
}

#[test]
fn update_all_takes_holes_first_and_never_installs() {
    let parts = list();
    let ids: Vec<&str> = all_in_order(&parts).iter().map(|part| part.id.as_str()).collect();
    assert_eq!(ids, ["hole", "proxy", "app"]);
}
