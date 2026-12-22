//! Honest names that resemble a known one. A warning at one of them is worse than a trick that is missed: a person who was
//! warned for nothing reads no second warning. Many were found by a review that tried to get honest names marked.

use super::*;

/// Nothing at all is said.
#[rustfmt::skip]
static SILENT: &[&str] = &[
    // the companies' own names
    "paypal.com", "www.paypal.com", "epl.paypal-communication.com", "mailings.web.de", "corp.gmx.net", "email.apple.com", "amazon.co.uk", "news.sparkasse.de", "accountprotection.microsoft.com", "mail.instagram.com", "noreply.db.com",
    "t-online.de", "google.com.co", "google.cm", "santander.com.co",
    // the houses of a group, and what they are called abroad
    "sparkasse-musterstadt.de", "ksk-musterstadt.de", "volksbank-musterstadt.de", "vr-bank-musterstadt.de", "berliner-volksbank.de", "aok-verlag.de", "sparkasse.lu", "volksbank.it", "raiffeisen.ch", "sparkassenversicherung.de",
    // other words and firms, one letter away
    "paypay.ne.jp", "papal.example", "klara.example", "barclay.example", "ester.example", "lester.de", "elsner.de", "appel.de", "amazone.de", "morton.com", "telkom.example", "cooking.com", "looking.com", "kleinanzeige.de", "poste.it",
    "postel.it", "goole.co.uk", "mastercare.com", "mastercars.de", "macrosoft.com", "microsort.com", "gls-onlinebanking.de", "gls-sicherheit.de", "eastbank.com", "audibel.com", "boking.de", "karna.example", "window.de", "widows.org", "onlime.ch", "photon.me", "arbor.de",
    // the word inside other words
    "amazonas-reisen.example", "amazonas-payment.example", "elsterwerda.example", "apfel.example", "appleton.example", "hermestown.example", "paypalooza.example", "singing.example", "dhlx.example", "posting.example", "zollern.example",
    "zollernalb-tracking.example", "disneyland.de",
    // words and abbreviations with a life of their own
    "zoll-anmeldung.de", "ing-sicherheit.de", "ing-meier-sicherheit.de", "ups-support.de", "ups-batterie-support.de", "norton-security.de", "booking-confirmation.example", "hotel-booking-confirmation.example", "online-booking-login.example",
    "hermes-support.de", "hermes-apotheke.example", "ups-paket.example",
    // the usual names of computers in front of a firm
    "email.support.firma.de", "email.sicherheit-meier.de", "email.account-firm.example", "online.banking.meinebank.de", "login.online.meinebank.de", "office.support.firma.de", "windows.support.firma.de", "mail.de.firma.com", "web.de.firma.com",
    "email.de.firma.com", "online.de.firma.com", "mail-de.example", "zoll.konto.example",
    // short names, and names that are short in a picture
    "dkb.example", "ups.example", "dpa.de", "ing.example", "gmx.example", "n24.de", "aol.example", "lng.de", "web.example", "me.example", "gls.example", "rne.fr", "a01.de", "maç.com", "zöll.de", "dhbw.de",
    // providers have many endings
    "hotmail.example", "yahoo.example", "mailbox.de", "proton.de", "magenta.at",
    // ordinary ones
    "example.com", "beispiel.example", "müller.example", "straße.example", "bücher.example", "日本.example", "почта.example", "casa-de-campo.example", "elbe-park.example", "check25.de", "mail.example", "xn--mller-kva.example",
];

/// A hint among others: no warning, no question.
#[rustfmt::skip]
static HINT: &[&str] = &[
    "paypal.example", "netfix.example", "commerzbank.example", "pay-pal.com", "hofmann.example", "paypal.status.example", "paypal-com.translate.goog", "www-paypal-com.cdn.ampproject.org", "paypal-login.zendesk.com", "google-updates-blog.de",
    "amazon-fba-service.de", "microsoft-support-hamburg.de", "ebay-ratgeber-login.example", "google-login.uni.example", "sparkasse-login-hilfe-meier.example", "sparkasse-login.de", "volksbank-onlinebanking.at", "paypal-gebuehren.de", "google-security-news.de", "payal.com", "playpal.com", "avanzia.com", "google.de.firma.com", "amazon.de.firma.com", "adobe-konto.de", "gls-konto.de", "elster-login-hilfe.example", "paypal24.com",
    "google.auth.firma.de", "äpple.se", "officer.com", "commerzbenk.example", "muller-bau.example", "modern.example",
];

#[test]
fn honest_names_stay_silent() {
    let known = lib_test::person();
    let wrong: Vec<_> = SILENT
        .iter()
        .filter_map(|name| is_like(name, &known).map(|f| (*name, f.imitates, f.how, f.sure)))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn names_that_may_be_honest_leave_a_hint_and_are_never_sure() {
    let known = lib_test::person();
    let wrong: Vec<_> = HINT
        .iter()
        .map(|name| (*name, is_like(name, &known)))
        .filter(|(_, f)| f.as_ref().is_none_or(|f| f.sure))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
