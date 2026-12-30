use azlin_keys::SeededEntropy;

use super::*;

fn address(account: u8) -> AccountAddress {
    let (key, root) = ("a1".repeat(48), "5c".repeat(48));
    let account = format!("{account:02x}").repeat(16);
    let line = format!("azlin://203.0.113.7:12611/{key}?map={root}&account={account}");
    match azlin_cluster_map::address::AzlinText::read(&line).unwrap() {
        azlin_cluster_map::address::AzlinText::Account(address) => address,
        other => panic!("{other:?}"),
    }
}

/// The cards of one person. Another `draw` is another set of hers.
fn cards(account: u8, member: u8, draw: u64) -> NewCards {
    let (address, member) = (address(account), MemberId::from_bytes([member; 16]));
    let form = WayForm::ForTests;
    let mut random = SeededEntropy::from_u64(draw);
    NewCards::draw(&address, member, form, Stamp::from_secs(0), &mut random).unwrap()
}

fn read(texts: &[&Zeroizing<String>]) -> Result<Cards, NoCards> {
    let whole: Vec<&str> = texts.iter().map(|text| text.as_str()).collect();
    Cards::read(&whole.join("\n\n"))
}

/// The keys of the way have to be those that the log got when the cards were made. RED when a card leaves out whose it is: the keys are made
/// from the account and the person too.
#[test]
fn any_two_of_the_three_cards_give_the_way_back_and_one_gives_nothing() {
    let new = cards(7, 3, 1);
    let [one, two, three] = new.texts() else {
        panic!("three cards");
    };
    for pair in [[one, two], [three, one], [two, three]] {
        let read = read(&pair).unwrap();
        assert_eq!(read.address, address(7));
        let now = Stamp::from_secs(0);
        let way = WayBack::by_contacts(&read.owner(), &read.secret, WayForm::ForTests, now);
        let (way, meant) = (way.unwrap(), new.way());
        assert_eq!(way.public().unwrap(), meant.public().unwrap());
    }
    assert!(matches!(read(&[one]), Err(NoCards::Shares(_))));
    // The same card scanned twice is still one.
    assert!(matches!(read(&[two, two]), Err(NoCards::Shares(_))));
}

/// Two friends of two people sit at the same table. If the program took the address of the first card for both, Anna would ask for the account
/// of somebody else with a secret that is nobody's.
#[test]
fn cards_of_two_people_or_of_an_older_set_are_refused_and_so_is_text_between_them() {
    let (anna, bob, older) = (cards(7, 3, 1), cards(7, 4, 2), cards(7, 3, 3));
    let (one, his, before) = (&anna.texts()[0], &bob.texts()[1], &older.texts()[1]);
    assert_eq!(read(&[one, his]).err(), Some(NoCards::OtherPerson));
    assert!(matches!(read(&[one, before]), Err(NoCards::Shares(_))));

    let note = Zeroizing::new(String::from("call me when you need it"));
    let refused = read(&[&note, one, &anna.texts()[1]]).err();
    assert_eq!(refused, Some(NoCards::Card(NoPaper::OtherText)));
    assert_eq!(read(&[]).err(), Some(NoCards::Card(NoPaper::OtherText)));
}
