//! Where the reverse DNS of a server is set, per provider. Azlin does not set it: a person does it
//! on the page of the provider, and the row of the reputation says how.
//!
//! Read on the pages of the providers on 2026-12-09.

use super::model::ProviderId;
use crate::words::Words;

/// The one line the reputation shows when the reverse DNS is not right.
#[must_use]
pub fn reverse_dns_words(provider: ProviderId) -> Words {
    let key = match provider {
        ProviderId::Hetzner | ProviderId::Vultr | ProviderId::BuyVm => "azworkspace-vm-ptr-fix-panel",
        // Linode takes the name only when its A record is there
        ProviderId::Linode => "azworkspace-vm-ptr-fix-record",
        // DigitalOcean uses the name of the server
        ProviderId::DigitalOcean => "azworkspace-vm-ptr-fix-rename",
    };
    Words::new(key).arg("provider", provider.display())
}

#[cfg(test)]
#[path = "facts_test.rs"]
mod facts_test;
