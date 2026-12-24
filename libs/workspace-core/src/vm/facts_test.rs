//! Who sets the reverse DNS: always the person, on the page of the provider.

use super::*;
use crate::vm::model::PROVIDERS;

#[test]
fn every_provider_has_a_line_that_names_it() {
    for provider in PROVIDERS {
        let words = reverse_dns_words(provider);
        assert!(words.key.starts_with("azworkspace-vm-ptr-fix-"), "{}", words.key);
        assert_eq!(words.get("provider"), Some(provider.display()));
    }
}

#[test]
fn linode_wants_the_record_first_and_digitalocean_takes_the_name_of_the_server() {
    assert_eq!(reverse_dns_words(ProviderId::Linode).key, "azworkspace-vm-ptr-fix-record");
    assert_eq!(reverse_dns_words(ProviderId::DigitalOcean).key, "azworkspace-vm-ptr-fix-rename");
    assert_eq!(reverse_dns_words(ProviderId::Hetzner).key, "azworkspace-vm-ptr-fix-panel");
}
