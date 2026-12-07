//! The categories: what each rule puts where, and the reasons that come with it.

use super::*;

fn facts(from: &str, subject: &str, headers: &[(&str, &str)]) -> Facts {
    Facts {
        from: from.to_string(),
        subject: subject.to_string(),
        headers: headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
        ..Facts::default()
    }
}

fn category(from: &str, subject: &str, headers: &[(&str, &str)]) -> Category {
    classify(&facts(from, subject, headers), &Learned::default()).category
}

#[test]
fn a_person_writing_is_primary_and_has_no_reasons() {
    let verdict = classify(&facts("ben@example.net", "Garden plan for Saturday", &[]), &Learned::default());
    assert_eq!(verdict, Verdict { category: Category::Primary, reasons: vec![] });
}

#[test]
fn a_social_network_is_social_by_its_domain() {
    assert_eq!(category("notification@facebookmail.com", "Ada has a new photo", &[]), Category::Social);
    assert_eq!(category("noreply@linkedin.com", "You appeared in 3 searches", &[]), Category::Social);
}

#[test]
fn orders_and_receipts_are_purchases_by_the_subject_and_a_shop_by_its_domain() {
    let verdict = classify(&facts("auto-confirm@amazon.com", "Your order #123 has shipped", &[]), &Learned::default());
    assert_eq!(verdict.category, Category::Purchases);
    assert!(verdict.reasons[0].contains("your order"), "{verdict:?}");
    assert_eq!(category("service@paypal.com", "A message from PayPal", &[]), Category::Purchases);
    assert_eq!(category("billing@example.net", "Rechnung 2026-17", &[]), Category::Purchases);
    // A shop's newsletter is no purchase.
    assert_eq!(category("news@amazon.com", "Today's deals", &[("list-unsubscribe", "<mailto:u@a>")]), Category::Promotions);
}

#[test]
fn bulk_mail_with_an_unsubscribe_header_is_a_promotion_and_says_why() {
    let verdict = classify(
        &facts("news@garden.example.net", "Bulbs: 20% off", &[("list-unsubscribe", "<https://x/u>"), ("precedence", "bulk")]),
        &Learned::default(),
    );
    assert_eq!(verdict.category, Category::Promotions);
    assert!(verdict.reasons.iter().any(|r| r.contains("List-Unsubscribe")), "{verdict:?}");
    assert!(verdict.reasons.iter().any(|r| r.contains("bulk")), "{verdict:?}");
}

#[test]
fn a_mailing_list_that_sells_nothing_is_a_forum() {
    assert_eq!(
        category("dev@lists.example.org", "Re: the release", &[("list-id", "<dev.lists.example.org>")]),
        Category::Forums
    );
    assert_eq!(
        category("dev@lists.example.org", "Re: the release", &[("list-id", "<dev.lists.example.org>"), ("list-unsubscribe", "<mailto:x>")]),
        Category::Forums,
        "a list with an unsubscribe header and no sale word is still a list"
    );
}

#[test]
fn a_program_that_writes_is_an_update() {
    assert_eq!(category("no-reply@bank.example.net", "Security alert", &[]), Category::Updates);
    assert_eq!(category("alerts@bank.example.net", "Statement", &[("auto-submitted", "auto-generated")]), Category::Updates);
    assert_eq!(category("alerts@bank.example.net", "Hello", &[("auto-submitted", "no")]), Category::Primary);
}

#[test]
fn a_correction_is_remembered_for_the_sender_and_wins_next_time() {
    let mut learned = Learned::default();
    let mail = facts("news@garden.example.net", "Bulbs: 20% off", &[("list-unsubscribe", "<x>")]);
    assert_eq!(classify(&mail, &learned).category, Category::Promotions);
    learned.teach("News@Garden.example.net", Category::Primary);
    let verdict = classify(&mail, &learned);
    assert_eq!(verdict.category, Category::Primary);
    assert!(verdict.reasons[0].contains("before"), "{verdict:?}");
    // A domain can be taught as well, and the address wins over it.
    learned.teach("garden.example.net", Category::Updates);
    assert_eq!(classify(&facts("other@garden.example.net", "x", &[]), &learned).category, Category::Updates);
    assert_eq!(classify(&mail, &learned).category, Category::Primary);
}

#[test]
fn what_is_learned_is_capped() {
    let mut learned = Learned::default();
    for n in 0..MAX_LEARNED + 10 {
        learned.teach(&format!("s{n}@example.net"), Category::Social);
    }
    assert_eq!(learned.senders.len(), MAX_LEARNED);
    // A sender that is known can still change its category.
    learned.teach("s0@example.net", Category::Updates);
    assert_eq!(learned.of("s0@example.net"), Some(Category::Updates));
}

#[test]
fn a_category_is_a_keyword_and_primary_is_none() {
    assert_eq!(Category::Promotions.keyword().as_deref(), Some("azlin.cat.promotions"));
    assert_eq!(Category::Primary.keyword(), None);
    for category in Category::ALL {
        if let Some(keyword) = category.keyword() {
            assert_eq!(Category::of_keyword(&keyword), Some(category));
        }
    }
    assert_eq!(Category::of_keyword("AZLIN.CAT.Social"), Some(Category::Social));
    assert_eq!(Category::of_keyword("$seen"), None);
    assert_eq!(Category::of_flags(&[String::from("\\Seen"), String::from("azlin.cat.forums")]), Category::Forums);
    assert_eq!(Category::of_flags(&[String::from("\\Seen")]), Category::Primary);
}

#[test]
fn the_chips_count_every_category_even_when_it_is_empty() {
    let counted = counts(&[Category::Primary, Category::Social, Category::Primary]);
    assert_eq!(counted.len(), 6);
    assert_eq!(counted[0], (Category::Primary, 2));
    assert_eq!(counted[2], (Category::Social, 1));
    assert_eq!(counted[5], (Category::Forums, 0));
}

#[test]
fn a_service_is_matched_by_its_domain_and_not_by_a_part_of_a_word() {
    assert!(domain_matches("mail.x.com", "x.com") && domain_matches("x.com", "x.com"));
    assert!(!domain_matches("linux.com", "x.com") && !domain_matches("dropbox.com", "x.com"));
    assert!(domain_matches("facebookmail.com", "facebook") && domain_matches("amazon.co.uk", "amazon"));
    assert!(!domain_matches("notfacebook.com", "facebook"));
    assert_eq!(category("a@dropbox.com", "Hello", &[]), Category::Primary);
}
