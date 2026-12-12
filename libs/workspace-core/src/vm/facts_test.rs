//! The facts the picker shows before the order: every provider has one row, port 25 is said to be
//! closed at every one of them, and the one that cannot send mail at all says so.

use super::*;
use crate::vm::model::{API_PROVIDERS, GUIDED_PROVIDERS};

#[test]
fn every_provider_has_exactly_one_row_and_the_row_is_found_by_it() {
    let all: Vec<ProviderId> = API_PROVIDERS.iter().chain(GUIDED_PROVIDERS.iter()).copied().collect();
    assert_eq!(FACTS.len(), all.len());
    for provider in all {
        assert_eq!(FACTS.iter().filter(|f| f.provider == provider).count(), 1, "{provider:?}");
        assert_eq!(facts_of(provider).provider, provider);
    }
}

#[test]
fn port_25_is_said_to_be_closed_at_first_at_every_provider_and_never_called_open() {
    for facts in &FACTS {
        let words = facts.port25_words();
        assert!(words.key.starts_with("azworkspace-vm-port25-"), "{}", words.key);
        assert!(!words.key.contains("open"), "{}", words.key);
        assert_eq!(words.get("provider"), Some(facts.provider.display()));
        let ask = facts.port25_ask();
        assert!(ask.key.starts_with("azworkspace-vm-port25-ask-"), "{}", ask.key);
    }
}

#[test]
fn only_digitalocean_cannot_send_mail_and_linode_is_the_one_with_a_short_step() {
    let fit = |provider| facts_of(provider).mail_fit();
    assert_eq!(fit(ProviderId::DigitalOcean), MailFit::Cannot);
    assert_eq!(fit(ProviderId::Linode), MailFit::Opens);
    for waiting in [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::BuyVm] {
        assert_eq!(fit(waiting), MailFit::Waits, "{waiting:?}");
    }
}

#[test]
fn the_way_port_25_opens_is_the_one_each_provider_documents() {
    let port = |provider| facts_of(provider).port25;
    assert_eq!(port(ProviderId::Hetzner), Port25::MonthThenRequest);
    assert_eq!(port(ProviderId::Linode), Port25::SupportForm);
    assert_eq!(port(ProviderId::Vultr), Port25::Ticket);
    assert_eq!(port(ProviderId::BuyVm), Port25::Ticket);
    assert_eq!(port(ProviderId::DigitalOcean), Port25::Never);
}

#[test]
fn who_sets_the_reverse_name_is_the_way_each_provider_takes_it() {
    let ptr = |provider| facts_of(provider).ptr;
    assert_eq!(ptr(ProviderId::Hetzner), PtrWay::ByApp);
    assert_eq!(ptr(ProviderId::Vultr), PtrWay::ByApp);
    assert_eq!(ptr(ProviderId::Linode), PtrWay::ByAppAfterRecord);
    assert_eq!(ptr(ProviderId::DigitalOcean), PtrWay::ByRename);
    assert_eq!(ptr(ProviderId::BuyVm), PtrWay::InPanel);
    for facts in &FACTS {
        assert!(facts.ptr_words().key.starts_with("azworkspace-vm-ptr-"));
        assert!(facts.ptr_fix().key.starts_with("azworkspace-vm-ptr-fix-"));
    }
}

#[test]
fn the_lines_under_a_row_are_port_25_the_reverse_name_the_address_and_the_tax() {
    for facts in &FACTS {
        let keys: Vec<String> = facts.lines().into_iter().map(|w| w.key).collect();
        assert_eq!(keys.len(), 4);
        assert!(keys[0].starts_with("azworkspace-vm-port25-") && keys[1].starts_with("azworkspace-vm-ptr-") && keys[2].starts_with("azworkspace-vm-ipv4-") && keys[3].starts_with("azworkspace-vm-tax-"), "{keys:?}");
    }
}

#[test]
fn the_tax_line_follows_what_the_provider_says_about_its_prices() {
    for provider in [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode] {
        assert_eq!(facts_of(provider).tax_words().key, "azworkspace-vm-tax-excluded", "{provider:?}");
    }
    assert_eq!(facts_of(ProviderId::BuyVm).tax_words().key, "azworkspace-vm-tax-unknown");
}

#[test]
fn every_provider_says_what_a_new_customer_needs_in_one_line() {
    for facts in &FACTS {
        let words = facts.account_words();
        assert_eq!(words.key, format!("azworkspace-vm-account-{}", facts.provider.as_str()));
    }
}

#[test]
fn buyvm_is_the_only_provider_with_a_high_sign_up_effort() {
    for facts in &FACTS {
        assert_eq!(facts.sign_up == SignUp::High, facts.provider == ProviderId::BuyVm, "{:?}", facts.provider);
    }
}
