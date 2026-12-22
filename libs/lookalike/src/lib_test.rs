use super::*;

/// What a person has in their mailbox: the list, their own domain, contacts.
pub(crate) fn person() -> Known {
    let mut known = Known::listed();
    known.add("musterbau.example", Source::Own);
    for contact in [
        "hoffmann.example",
        "kanzlei-beispiel.example",
        "modem.example",
        "dom.example",
        "groß.example",
        "müller-bau.example",
    ] {
        known.add(contact, Source::Contact);
    }
    known
}

fn found(name: &str) -> Option<(String, How, bool)> {
    is_like(name, &person()).map(|f| (f.imitates, f.how, f.sure))
}

#[test]
fn the_tricks_of_the_reports_are_found_and_sure() {
    use How::{Letters, NameInFront, NamePlusWords, Typo};
    let list = [
        ("paypa1.com", "paypal.com", Letters),
        ("pаypal.com", "paypal.com", Letters),
        ("xn--pypal-4ve.com", "paypal.com", Letters),
        ("раураӏ.com", "paypal.com", Letters),
        ("paypál.com", "paypal.com", Letters),
        ("pay\u{200B}pal.com", "paypal.com", Letters),
        ("pay\u{3164}pal.com", "paypal.com", Letters),
        ("xn--paypal-gf0c.com", "paypal.com", Letters),
        ("arnazon.de", "amazon.de", Letters),
        ("cornmerzbank.example", "commerzbank.de", Letters),
        ("g00gle.com", "google.com", Letters),
        ("dh1.example", "dhl.de", Letters),
        ("ѕраrkаѕѕе.de", "sparkasse.de", Letters),
        ("paypall.com", "paypal.com", Typo),
        ("paypal1.com", "paypal.com", Typo),
        ("papyal.de", "paypal.com", Typo),
        ("paypai.com", "paypal.com", Typo),
        ("comerzbank.de", "commerzbank.de", Typo),
        ("commerzbamk.example", "commerzbank.de", Typo),
        ("wwwpaypal.com", "paypal.com", Typo),
        ("netfllx.com", "netflix.com", Typo),
        ("lnstagram.com", "instagram.com", Typo),
        ("sparkase.de", "sparkasse.de", Typo),
        ("paypal.com.konto.example", "paypal.com", NameInFront),
        ("paypal.com-konto.example", "paypal.com", NameInFront),
        ("www-paypal-com.evil.example", "paypal.com", NameInFront),
        ("paypal-com.example", "paypal.com", NameInFront),
        ("dkb.de.anmeldung.example", "dkb.de", NameInFront),
        ("dkb.de-anmeldung.example", "dkb.de", NameInFront),
        ("mein-dkb.de.evil.example", "dkb.de", NameInFront),
        (
            "deutsche-bank.de.example.org",
            "deutsche-bank.de",
            NameInFront,
        ),
        ("apple.com.evil.example", "apple.com", NameInFront),
        ("elster.de.anmeldung.example", "elster.de", NameInFront),
        (
            "www.sparkasse-hannover.de.konto.example",
            "sparkasse.de",
            NameInFront,
        ),
        (
            "volksbank-musterstadt.de.evil.example",
            "vr.de",
            NameInFront,
        ),
        (
            "paypal.com\u{FF0F}konto.evil.example",
            "paypal.com",
            NameInFront,
        ),
        ("paypal.comノkonto.evil.example", "paypal.com", NameInFront),
        ("paypal.konto-sicherheit.example", "paypal.com", NameInFront),
        ("dkb.konto-login.example", "dkb.de", NameInFront),
        ("web.de.konto-login.example", "web.de", NameInFront),
        ("paypal-login.example", "paypal.com", NamePlusWords),
        ("paypal_login.example", "paypal.com", NamePlusWords),
        ("sicherheit-paypal.example", "paypal.com", NamePlusWords),
        ("paypalsecure.example", "paypal.com", NamePlusWords),
        ("my-paypallogin.example", "paypal.com", NamePlusWords),
        ("paypa1-login.example", "paypal.com", NamePlusWords),
        ("paypal24-login.example", "paypal.com", NamePlusWords),
        ("pay-pal-login.example", "paypal.com", NamePlusWords),
        ("paypall-login.example", "paypal.com", NamePlusWords),
        ("rnicrosoft-login.example", "microsoft.com", NamePlusWords),
        ("netflix-billing.example", "netflix.com", NamePlusWords),
        (
            "trade-republic-login.example",
            "traderepublic.com",
            NamePlusWords,
        ),
        (
            "deutschebank-login.example",
            "deutsche-bank.de",
            NamePlusWords,
        ),
        ("disney-login.example", "disneyplus.com", NamePlusWords),
        ("outlook-login.example", "microsoft.com", NamePlusWords),
        ("gmx-login.example", "gmx.net", NamePlusWords),
        ("web-de-login.example", "web.de", NamePlusWords),
        ("elster-login.example", "elster.de", NamePlusWords),
        ("apple-id.example", "apple.com", NamePlusWords),
        ("dkb-konto.example", "dkb.de", NamePlusWords),
        ("dhl-zollgebuehren.example", "dhl.de", NamePlusWords),
        ("dpd-zahlung.example", "dpd.de", NamePlusWords),
        ("sparkasse-login.example", "sparkasse.de", NamePlusWords),
        ("sparkassen-pushtan.example", "sparkasse.de", NamePlusWords),
        ("volksbanken-login.example", "vr.de", NamePlusWords),
        ("vr-bank-login.example", "vr.de", NamePlusWords),
        (
            "commerzbank-login.konto.example",
            "commerzbank.de",
            NamePlusWords,
        ),
        ("commerzbnk-konto.example", "commerzbank.de", NamePlusWords),
        ("paypal-login.pages.dev", "paypal.com", NamePlusWords),
    ];
    let wrong: Vec<_> = list
        .into_iter()
        .filter(|(name, imitates, how)| found(name) != Some(((*imitates).to_string(), *how, true)))
        .map(|(name, ..)| (name, found(name)))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_known_name_and_everything_below_it_is_never_a_finding() {
    let known = Known::from_domains([
        "crates.io",
        "crates.dev",
        "ghcr.io",
        "gcr.io",
        "pythonhosted.org",
        "npmjs.org",
    ]);
    for name in [
        "crates.io",
        "crates.dev",
        "static.crates.io",
        "files.pythonhosted.org",
        "ghcr.io",
        "gcr.io",
        "registry.npmjs.org",
        "NPMJS.org.",
    ] {
        assert_eq!(is_like(name, &known), None, "{name}");
        assert!(known.holds(name));
    }
    assert_eq!(known.len(), 6);
    assert!(!known.holds("npm\u{200B}js.org"));
}

#[test]
fn a_program_with_its_own_list_finds_the_names_of_strangers() {
    // the list of azci
    let known = Known::from_domains([
        "npmjs.org",
        "yarnpkg.com",
        "crates.io",
        "pypi.org",
        "pythonhosted.org",
        "rubygems.org",
        "golang.org",
        "maven.org",
        "nuget.org",
        "packagist.org",
        "github.com",
        "githubusercontent.com",
        "ghcr.io",
        "docker.io",
        "docker.com",
        "quay.io",
        "gitlab.com",
        "debian.org",
        "ubuntu.com",
        "alpinelinux.org",
    ]);
    assert_eq!(
        known.len(),
        20,
        "also githubusercontent.com, below which strangers have names"
    );
    let like = |name: &str| is_like(name, &known).map(|f| (f.imitates, f.how, f.sure));
    for (name, imitates, how, sure) in [
        ("npmjs.pages.dev", "npmjs.org", How::NameInFront, false),
        (
            "npmjs.org.evil.example",
            "npmjs.org",
            How::NameInFront,
            true,
        ),
        (
            "npmjs-org.evil.example",
            "npmjs.org",
            How::NameInFront,
            true,
        ),
        ("nprnjs.org", "npmjs.org", How::Letters, true),
        ("npmsj.org", "npmjs.org", How::Typo, true),
        ("githud.com", "github.com", How::Typo, false),
        ("gihtub.com", "github.com", How::Typo, true),
        (
            "githubusercontet.com",
            "githubusercontent.com",
            How::Typo,
            true,
        ),
        ("npmjs.com", "npmjs.org", How::OtherEnding, false),
        ("crate.io", "crates.io", How::Typo, false),
        ("hacked-npmjs.org", "npmjs.org", How::NamePlusWords, false),
        ("npmjs-login.example", "npmjs.org", How::NamePlusWords, true),
    ] {
        assert_eq!(
            like(name),
            Some((imitates.to_string(), how, sure)),
            "{name}"
        );
    }
    for name in [
        "example.org",
        "deb.debian.org",
        "raw.githubusercontent.com",
        "dockers.example",
        "paypa1.com",
    ] {
        assert_eq!(like(name), None, "{name}");
    }
}

#[test]
fn a_contact_that_resembles_is_a_hint_and_a_foreign_letter_is_more() {
    let known = person();
    let like = |name: &str| is_like(name, &known).map(|f| (f.imitates, f.how, f.source, f.sure));
    let contact =
        |how: How, sure: bool| Some(("hoffmann.example".to_string(), how, Source::Contact, sure));
    assert_eq!(
        like("hofmann.example"),
        contact(How::Typo, false),
        "two firms, or a trick: a hint"
    );
    assert_eq!(
        like("hoffrnann.example"),
        contact(How::Letters, false),
        "hornbach and hombach are both surnames"
    );
    assert_eq!(like("hоffmann.example"), contact(How::Letters, true));
    assert_eq!(
        like("hoffmann.example.mailer.test"),
        contact(How::NameInFront, false),
        "mailing services do this"
    );
    assert_eq!(
        like("rnusterbau.example"),
        Some(("musterbau.example".into(), How::Letters, Source::Own, false))
    );
    assert_eq!(
        like("modern.example"),
        Some(("modem.example".into(), How::Letters, Source::Contact, false)),
        "two words"
    );
    assert_eq!(
        like("kanzlei-beispiel-rechnung.example"),
        None,
        "words beside a contact's name are not looked for"
    );
    // one name, written out
    for same in ["mueller-bau.example", "gross.example"] {
        assert_eq!(like(same), None, "{same}");
    }
    assert_eq!(like("muller-bau.example").map(|f| f.3), Some(false));
}

#[test]
fn addresses_single_words_and_noise_are_none() {
    let known = person();
    for name in [
        "",
        "localhost",
        "paypal",
        "192.0.2.1",
        "::1",
        "com",
        "co.uk",
        "pages.dev",
        "...",
        "a b.com",
        &"a.".repeat(5000),
        &"\u{0430}".repeat(5000),
    ] {
        assert_eq!(is_like(name, &known), None, "{name:?}");
    }
    let mut empty = Known::new();
    assert!(empty.is_empty());
    for nobody in ["not a domain", "pages.dev", "pay\u{200B}pal.com"] {
        empty.add(nobody, Source::Contact);
    }
    assert!(
        empty.is_empty(),
        "a suffix would make every stranger below it known"
    );
    // whatever stands in a name, there is an answer
    for c in (0x20..=0x2FFu32)
        .chain(0x370..=0x5FF)
        .chain(0x2000..=0x2300)
        .chain(0xFF00..=0xFFFF)
        .filter_map(char::from_u32)
    {
        for name in [
            format!("p{c}ypal{c}.{c}om"),
            format!("{c}.{c}.com"),
            format!("paypal.com{c}x.example"),
            format!("xn--{c}.com"),
        ] {
            let _ = is_like(&name, &known);
            let _ = readable(&name);
        }
    }
}

#[test]
fn a_mailbox_full_of_contacts_is_quick_and_has_an_end() {
    let mut known = Known::listed();
    for at in 0..MOST_KNOWN + 100 {
        known.add(&format!("firma{at}-beispiel.example"), Source::Contact);
    }
    assert_eq!(known.len(), MOST_KNOWN);
    let start = std::time::Instant::now();
    for at in 0..100 {
        assert_eq!(
            is_like(&format!("mail{at}.anderer-name.example"), &known),
            None
        );
    }
    let took = start.elapsed();
    // a mail with links to a hundred hosts; an unoptimised build on a full host is slow
    assert!(
        took.as_secs() < 20,
        "{took:?} for 100 names beside {MOST_KNOWN}"
    );
}

#[test]
fn the_words_for_programs_stay_as_they_are() {
    // azci writes them into JSON
    for (how, word) in [
        (How::Letters, "letters"),
        (How::Typo, "typo"),
        (How::NameInFront, "name-in-front"),
        (How::NamePlusWords, "name-plus-words"),
        (How::OtherEnding, "other-ending"),
    ] {
        assert_eq!(how.as_str(), word);
    }
}
