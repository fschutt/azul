use super::*;

#[test]
fn every_domain_of_the_list_is_a_registered_one_and_every_name_is_found_as_a_claim() {
    for company in COMPANIES {
        for domain in std::iter::once(&company.site).chain(company.domains) {
            assert_eq!(
                crate::registered(domain),
                Some(*domain),
                "{}: {domain}",
                company.name
            );
            assert!(company.owns(domain) && company.owns(&format!("mail.{domain}")));
        }
        for name in std::iter::once(&company.name).chain(company.also) {
            assert_eq!(claimed(name).map(|c| c.name), Some(company.name), "{name}");
        }
        assert!(COMPANIES.iter().filter(|c| c.name == company.name).count() == 1);
        for not in company.not {
            assert_eq!(*not, not.to_lowercase(), "compared in small letters");
        }
    }
    for domain in FREE_MAIL {
        assert_eq!(crate::registered(domain), Some(*domain));
        assert!(is_free_mail(domain));
    }
}

#[test]
fn invisible_letters_do_not_make_a_name_too_long() {
    let padded = format!("PayPal{}", "\u{200B}".repeat(200));
    assert_eq!(claimed(&padded).map(|c| c.name), Some("PayPal"));
    assert_eq!(
        claimed(&format!("PayPal{}", " ".repeat(200))).map(|c| c.name),
        Some("PayPal")
    );
    assert_eq!(claimed(&"PayPal ".repeat(5000)).map(|c| c.name), None);
}

#[test]
fn a_company_name_with_service_words_is_a_claim() {
    for (shown, company) in [
        ("PayPal", "PayPal"),
        ("PayPal Kundenservice", "PayPal"),
        ("Service@PayPal", "PayPal"),
        ("PAYPAL®", "PayPal"),
        ("PayPaI", "PayPal"),
        ("Pay\u{200B}Pal", "PayPal"),
        ("РауРаl Support", "PayPal"),
        ("Ihre Sparkasse", "Sparkasse"),
        ("Commerzbank AG", "Commerzbank"),
        ("Volksbanken Raiffeisenbanken", "Volksbank"),
        ("Amazon.de", "Amazon"),
        ("DHL Paket", "DHL"),
        ("no-reply Netflix", "Netflix"),
        ("Microsoft 365 Team", "Microsoft"),
        ("Deutsche Bank Sicherheit", "Deutsche Bank"),
        ("ING", "ING"),
        ("KIarna", "Klarna"),
        ("lnstagram", "Instagram"),
        ("Mlcrosoft", "Microsoft"),
        ("Arnazon", "Amazon"),
        ("VVhatsApp Support", "WhatsApp"),
        ("D\u{41D}L", "DHL"),
        ("D\u{200B}HL Paketzustellung", "DHL"),
        ("ＤＨＬ", "DHL"),
        ("Netflix Abo", "Netflix"),
        ("PayPal Sicherheitsabteilung", "PayPal"),
        ("Sparkasse S-pushTAN", "Sparkasse"),
        ("ELSTER Portal", "ELSTER"),
        ("Volksbank eG", "Volksbank"),
    ] {
        assert_eq!(claimed(shown).map(|c| c.name), Some(company), "{shown}");
    }
}

#[test]
fn people_and_other_firms_claim_nothing() {
    for shown in [
        "", "   ", "Anna Beispiel", "Anna from the PayPal community", "Ing. Meier", "ing", "Dr. Ing. Beispiel", "DHL Paketshop Meier", "Apple Hof Meier", "Hermes Apotheke",
        "Your friends at Example", "Amazonas Reisen", "Team", "Info", "Support", "Postbankfiliale 12", "Sparkasse Musterstadt", "Norton Meier", "GLS Bank", "GLS Bank Kundenservice", "Eister", "Appie", "Dhl",
        "A sentence that is far too long to be the name of a sender, and that mentions PayPal somewhere in the middle of it",
    ] {
        assert_eq!(claimed(shown).map(|c| c.name), None, "{shown}");
    }
}

#[test]
fn a_group_and_other_endings_may_be_the_companys_own() {
    let find = |name: &str| COMPANIES.iter().find(|c| c.name == name).unwrap();
    let sparkasse = find("Sparkasse");
    for host in [
        "sparkasse-musterstadt.de",
        "ksk-musterstadt.de",
        "www.sparkasse.de",
        "spk-example.de",
        "news.sparkasse.at",
    ] {
        assert!(sparkasse.may_own(host), "{host}");
    }
    for host in ["mailer.example", "ksk.example", "spk-example.ru"] {
        assert!(!sparkasse.may_own(host), "{host}");
    }
    assert!(
        find("Volksbank").may_own("vr-musterstadt.de")
            && find("Volksbank").may_own("volksbank-example.de")
    );
    assert!(
        find("PayPal").may_own("paypal.example"),
        "the name with another ending"
    );
    assert!(
        !find("PayPal").may_own("paypal.pages.dev"),
        "a stranger rents this one"
    );
    assert!(!find("PayPal").may_own("mailer.example") && !find("PayPal").may_own(""));
}

#[test]
fn a_domain_leads_to_its_company() {
    assert_eq!(of("www.paypal.com").map(|c| c.name), Some("PayPal"));
    assert_eq!(
        of("db.com").map(|c| c.name),
        Some("Postbank"),
        "the first of several"
    );
    assert_eq!(of("example.com"), None);
}
