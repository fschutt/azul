use super::*;
use crate::dns_records::{mail_records, DmarcPolicy, MailSpec};

fn records(state: State) -> Vec<Expected> {
    let spec = MailSpec { domain: "shop.example".to_string(), server_ip: Some("192.0.2.1".to_string()), dkim: Vec::new(), dmarc: DmarcPolicy::Quarantine };
    let mut all = mail_records(&spec);
    for record in all.iter_mut().filter(|record| record.role == Role::MailExchanger) {
        record.state = state.clone();
    }
    all
}

fn name_of(found: &str) -> Option<String> {
    match mail_today(&records(State::Wrong(found.to_string()))) {
        MailToday::Elsewhere(host) => Some(host.name().to_string()),
        MailToday::LeftAlone | MailToday::NotKnown | MailToday::Nobody | MailToday::Ours => None,
    }
}

#[test]
fn the_company_that_has_the_mail_today_is_named() {
    assert_eq!(name_of("1 aspmx.l.google.com, 5 alt1.aspmx.l.google.com").as_deref(), Some("Google"));
    assert_eq!(name_of("0 shop-example.mail.protection.outlook.com").as_deref(), Some("Microsoft 365"));
    assert_eq!(name_of("10 mx00.kundenserver.de.").as_deref(), Some("IONOS"));
    assert_eq!(name_of("10 mail.Other.Example").as_deref(), Some("mail.other.example"));
    assert_eq!(name_of("10 mx.notgoogle.com").as_deref(), Some("mx.notgoogle.com"), "the end of a word is not the end of a name");
}

#[test]
fn a_domain_without_mail_has_nobody_to_name() {
    assert_eq!(mail_today(&records(State::Missing)), MailToday::Nobody);
    assert_eq!(mail_today(&records(State::Wrong("0 .".to_string()))), MailToday::Nobody);
    assert_eq!(mail_today(&records(State::Wrong("0 ".to_string()))), MailToday::Nobody);
    assert_eq!(mail_today(&records(State::Found)), MailToday::Ours);
}

#[test]
fn before_the_look_nothing_is_said() {
    assert_eq!(mail_today(&records(State::Waiting)), MailToday::NotKnown);
    assert_eq!(mail_today(&records(State::CouldNotAsk)), MailToday::NotKnown);
    assert_eq!(mail_today(&[]), MailToday::LeftAlone, "the records of a website");
}
