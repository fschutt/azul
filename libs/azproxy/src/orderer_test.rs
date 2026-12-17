use super::{orderer, ranked, score};

fn names(count: usize) -> Vec<String> {
    (0..count).map(|number| format!("proxy-{number:02}")).collect()
}

#[test]
fn the_number_of_a_member_for_a_site_is_the_same_on_every_computer_and_in_every_version() {
    // These numbers are fixed: a change of the function would make two programs of two versions name two servers.
    assert_eq!(score("web1", "pages.test"), 0x32e8_2738_8380_d1f1);
    assert_eq!(score("web2", "pages.test"), 0xd68a_ca16_4508_f5b2);
    assert_eq!(score("us-east", "pages.example.org"), 0x3049_1528_b39e_dedc);
    assert_eq!(score("eu-west", "pages.example.org"), 0x7cbf_b150_bce5_a770);
    assert_ne!(score("web1", "pages.test"), score("web1", "other.test"), "a site is part of the number");
    assert_ne!(score("ab", "c"), score("a", "bc"), "the end of the name of the member is not mixed with the start of the site");
}

#[test]
fn the_member_with_the_highest_number_orders_and_the_others_follow_in_order() {
    let members = ["web1".to_string(), "web2".to_string()];
    assert_eq!(orderer(&members, "pages.test"), Some("web2"));
    assert_eq!(ranked(&members, "pages.test"), ["web2", "web1"]);
}

#[test]
fn the_order_of_the_list_and_a_member_listed_twice_give_the_same_orderer() {
    let members = names(9);
    let wanted = ranked(&members, "pages.example.org");
    assert_eq!(wanted.len(), 9);
    let mut reversed = members.clone();
    reversed.reverse();
    assert_eq!(ranked(&reversed, "pages.example.org"), wanted);
    let mut rotated = members.clone();
    rotated.rotate_left(4);
    assert_eq!(ranked(&rotated, "pages.example.org"), wanted);
    let mut twice = members.clone();
    twice.extend(members.iter().cloned());
    assert_eq!(ranked(&twice, "pages.example.org"), wanted, "a member that is listed twice is one member");
}

#[test]
fn a_network_of_none_has_no_orderer_and_a_network_of_one_is_its_own() {
    let none: [String; 0] = [];
    assert_eq!(orderer(&none, "a.test"), None);
    assert!(ranked(&none, "a.test").is_empty());
    assert_eq!(orderer(&["only".to_string()], "a.test"), Some("only"));
    let borrowed = ["a", "b"];
    assert!(orderer(&borrowed, "x.test").is_some(), "names that are borrowed work as names that are owned");
}

#[test]
fn a_member_that_leaves_moves_the_work_only_when_it_was_the_one_that_ordered() {
    let members = names(12);
    let mut moved = 0;
    for site in (0..400).map(|number| format!("site-{number}.example.org")) {
        let before = orderer(&members, &site).unwrap().to_string();
        let leaving = &members[5];
        let after_members: Vec<String> = members.iter().filter(|member| *member != leaving).cloned().collect();
        let after = orderer(&after_members, &site).unwrap();
        if before == *leaving {
            moved += 1;
            assert_eq!(after, ranked(&members, &site)[1], "the next one in order takes the work of the one that left");
        } else {
            assert_eq!(after, before, "{site}: a member that did not order left, and the work stays");
        }
    }
    assert!(moved > 10 && moved < 70, "about a twelfth of the sites were ordered by the member that left: {moved}");
}

#[test]
fn a_member_that_joins_takes_only_the_sites_it_scores_highest_for() {
    let members = names(7);
    let mut joined = members.clone();
    joined.push("proxy-new".to_string());
    let mut taken = 0;
    for site in (0..400).map(|number| format!("site-{number}.example.org")) {
        let before = orderer(&members, &site).unwrap();
        let after = orderer(&joined, &site).unwrap();
        if after == "proxy-new" {
            taken += 1;
        } else {
            assert_eq!(after, before, "{site}: the work of a site that the new member did not take stays where it was");
        }
    }
    assert!(taken > 20 && taken < 90, "about an eighth of the sites go to the new member: {taken}");
}

#[test]
fn the_sites_are_spread_over_the_members() {
    let members = names(15);
    let mut counts = vec![0usize; members.len()];
    for site in (0..3000).map(|number| format!("site-{number}.example.org")) {
        let chosen = orderer(&members, &site).unwrap();
        counts[members.iter().position(|member| member == chosen).unwrap()] += 1;
    }
    for (member, count) in members.iter().zip(&counts) {
        assert!((120..=300).contains(count), "{member} orders {count} of 3000 sites (200 is even)");
    }
}
