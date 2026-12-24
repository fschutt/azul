//! The rows of the providers and the ticket text: every fact has a source, the sources are
//! honest about what was read, the five providers the app orders from agree with the picker's
//! older facts, and the ticket is English, complete, capped and free of any secret.

use super::*;
use crate::vm::{
    facts::{facts_of, Port25},
    model::{API_PROVIDERS, GUIDED_PROVIDERS},
};

fn fields() -> TicketFields<'static> {
    TicketFields { domain: "Example.org", server_address: "203.0.113.10", purpose: "Mail server of a small business", contact_name: Some("Ada Lovelace"), volume_per_day: Some(200), auth_ready: true }
}

fn all_cites(row: &Unblock) -> Vec<Cite> {
    vec![
        row.in_ssh.cite,
        row.in_web.cite,
        row.in_smtp.cite,
        row.out_https.cite,
        row.out_smtp.cite,
        row.out_587.cite,
        row.out_465.cite,
        row.way.cite,
        row.support_url.cite,
        row.wait.cite,
        row.asks.cite,
        row.ticket_api.cite,
    ]
}

#[test]
fn there_is_one_row_for_each_of_the_fourteen_providers_and_the_lookup_finds_it() {
    assert_eq!(TABLE.len(), 14);
    let mut ids: Vec<&str> = TABLE.iter().map(|r| r.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 14);
    for row in &TABLE {
        assert!(!row.name.is_empty());
        assert!(row.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()), "{}", row.id);
        assert_eq!(of(row.id).map(|r| r.name), Some(row.name));
    }
    assert!(of("epik").is_none() && of("").is_none() && of("Hetzner").is_none());
}

#[test]
fn the_five_providers_the_app_orders_from_are_rows_by_the_name_of_their_provider_id() {
    for provider in API_PROVIDERS.iter().chain(GUIDED_PROVIDERS.iter()) {
        assert!(of(provider.as_str()).is_some(), "{provider:?}");
    }
}

#[test]
fn every_fact_names_its_source_honestly() {
    for row in &TABLE {
        for cite in all_cites(row) {
            assert_eq!(cite.read, READ_ON, "{}", row.id);
            match cite.basis {
                Basis::Page => assert!(cite.url.starts_with("https://"), "{}: a fact read on a page names the page", row.id),
                Basis::Search | Basis::Memory => assert!(cite.url.is_empty() || cite.url.starts_with("https://"), "{}", row.id),
                Basis::NotFound => assert!(cite.url.is_empty() || cite.url.starts_with("https://"), "{}: the page that was read and says nothing, or none", row.id),
            }
            assert_eq!(cite.verified(), cite.basis == Basis::Page);
        }
    }
}

#[test]
fn a_fact_that_is_not_known_says_that_nothing_was_found_and_a_page_is_https() {
    for row in &TABLE {
        for channel in [Channel::InSsh, Channel::InWeb, Channel::InSmtp, Channel::OutHttps, Channel::OutSmtp, Channel::Out587, Channel::Out465] {
            let fact = row.reach(channel);
            if fact.value == Reach::Unknown {
                assert_eq!(fact.cite.basis, Basis::NotFound, "{} {channel:?}", row.id);
            }
        }
        // a page that the button opens is https, or there is none
        let url = row.support_url.value;
        assert!(url.is_empty() || url.starts_with("https://"), "{}: {url}", row.id);
        if url.is_empty() {
            assert!(!row.support_url.cite.verified(), "{}", row.id);
        }
    }
}

#[test]
fn the_five_older_facts_of_the_picker_and_the_rows_say_the_same_about_port_25() {
    let way_of = |id: &str| of(id).unwrap().way.value;
    for provider in API_PROVIDERS.iter().chain(GUIDED_PROVIDERS.iter()) {
        let expected = match facts_of(*provider).port25 {
            Port25::MonthThenRequest => UnblockWay::WaitThenRequest,
            Port25::SupportForm | Port25::Ticket => UnblockWay::Ticket,
            Port25::Never => UnblockWay::NotAtAll,
        };
        assert_eq!(way_of(provider.as_str()), expected, "{provider:?}");
        let blocked = of(provider.as_str()).unwrap().out_smtp.value;
        assert_eq!(blocked == Reach::Blocked, facts_of(*provider).port25 == Port25::Never, "{provider:?}");
    }
}

#[test]
fn what_was_read_on_a_page_today_is_what_the_brief_says() {
    let hetzner = of("hetzner").unwrap();
    assert_eq!((hetzner.out_smtp.value, hetzner.out_465.value, hetzner.out_587.value), (Reach::ClosedAtFirst, Reach::ClosedAtFirst, Reach::Open));
    assert_eq!(hetzner.wait.value, Wait::MonthThenRequest);
    let digitalocean = of("digitalocean").unwrap();
    assert_eq!((digitalocean.out_smtp.value, digitalocean.out_587.value, digitalocean.out_465.value), (Reach::Blocked, Reach::Blocked, Reach::Blocked));
    let scaleway = of("scaleway").unwrap();
    assert_eq!((scaleway.way.value, scaleway.wait.value), (UnblockWay::CheckboxAfterIdentity, Wait::Instant));
    assert_eq!(of("netcup").unwrap().way.value, UnblockWay::PanelRule);
    assert_eq!(of("ionos").unwrap().way.value, UnblockWay::Phone);
    assert_eq!(of("hostinger").unwrap().out_smtp.value, Reach::Capped);
    assert_eq!(of("vultr").unwrap().out_587.value, Reach::RelayOnly);
}

#[test]
fn linode_has_a_ticket_call_and_says_which_permission_it_needs() {
    let api = of("linode").unwrap().ticket_api;
    assert!(api.cite.verified());
    let api = api.value.expect("the API of Linode opens a ticket");
    assert_eq!((api.method, api.url, api.scope), ("POST", "https://api.linode.com/v4/support/tickets", "account:read_write"));
    assert_eq!((api.auth, api.summary_max, api.description_max), (TicketAuth::Bearer, 64, 65_000));
    assert!(api.own_key, "the right reaches the whole account: the app asks for a key made only for this");
}

#[test]
fn vultr_has_a_ticket_call_that_needs_no_wider_key_and_ovh_has_one_that_is_signed() {
    let vultr = of("vultr").unwrap().ticket_api;
    assert!(vultr.cite.verified());
    let vultr = vultr.value.expect("the documentation of Vultr has a create-ticket call");
    assert_eq!((vultr.method, vultr.url, vultr.auth), ("POST", "https://api.vultr.com/v2/tickets", TicketAuth::Bearer));
    assert!(!vultr.own_key, "a key of Vultr has the rights of the whole account already");
    let ovh = of("ovhcloud").unwrap().ticket_api;
    assert!(ovh.cite.verified() && ovh.cite.url == "https://eu.api.ovh.com/v1/support.json");
    let ovh = ovh.value.expect("the API of OVHcloud has a create-ticket call");
    assert_eq!((ovh.url, ovh.auth, ovh.scope), ("https://eu.api.ovh.com/v1/support/tickets/create", TicketAuth::SignedRequest, "account:apiovh:support/tickets/create"));
    assert!(ovh.own_key);
}

#[test]
fn a_provider_with_no_ticket_call_says_what_was_looked_at() {
    for id in ["hetzner", "digitalocean", "scaleway", "buyvm", "netcup", "ionos", "contabo", "hostinger", "mythicbeasts"] {
        let row = of(id).unwrap();
        assert_eq!(row.ticket_api.value, None, "{id}");
        assert!(row.ticket_api.cite.verified() && row.ticket_api.cite.url.starts_with("https://"), "{id}: the page or the list that was looked at");
    }
    // two were not looked at again on the day: the answer is "none found", and it is marked so
    for id in ["upcloud", "exoscale"] {
        let row = of(id).unwrap();
        assert_eq!(row.ticket_api.value, None, "{id}");
        assert!(!row.ticket_api.cite.verified() && row.ticket_api.cite.url.starts_with("https://"), "{id}");
    }
}

#[test]
fn every_ticket_call_is_https_and_names_its_permission() {
    for row in &TABLE {
        if let Some(api) = row.ticket_api.value {
            assert_eq!(api.method, "POST");
            assert!(api.url.starts_with("https://") && !api.scope.is_empty(), "{}", row.id);
            assert!(api.summary_max >= 20 && api.description_max >= 1000, "{}", row.id);
            assert!(api.summary_max <= 255, "{}: a subject that fits any form", row.id);
        }
    }
}

#[test]
fn the_words_keys_of_the_vocabulary_are_unique_and_in_the_vm_namespace() {
    let mut keys: Vec<&str> = Vec::new();
    for reach in [Reach::Open, Reach::ClosedAtFirst, Reach::Blocked, Reach::RelayOnly, Reach::Capped, Reach::Disputed, Reach::Unknown] {
        keys.push(reach.key());
    }
    for channel in [Channel::InSsh, Channel::InWeb, Channel::InSmtp, Channel::OutHttps, Channel::OutSmtp, Channel::Out587, Channel::Out465] {
        keys.push(channel.key());
    }
    for way in [UnblockWay::Ticket, UnblockWay::WaitThenRequest, UnblockWay::CheckboxAfterIdentity, UnblockWay::PanelRule, UnblockWay::Phone, UnblockWay::NotAtAll, UnblockWay::NotNeeded, UnblockWay::Unknown] {
        keys.push(way.key());
    }
    for ask in [Ask::UseCase, Ask::DomainNames, Ask::SpfDkimDmarc, Ask::Spf, Ask::ReverseDns, Ask::Volume, Ask::ContactName, Ask::IdentityProof, Ask::PaymentProof, Ask::PaidInvoice, Ask::AccountAge] {
        keys.push(ask.key());
    }
    let count = keys.len();
    assert!(keys.iter().all(|k| k.starts_with("azworkspace-vm-")));
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), count);
}

#[test]
fn a_wait_says_its_number_in_its_words() {
    assert_eq!(Wait::UpToHours(72).words().get("hours"), Some("72"));
    assert_eq!(Wait::UpToDays(3).words().get("days"), Some("3"));
    for wait in [Wait::Unstated, Wait::Instant, Wait::MonthThenRequest] {
        assert!(wait.words().args.is_empty());
    }
    assert_eq!(Wait::MonthThenRequest.words().key, "azworkspace-vm-wait-month");
}

#[test]
fn the_ticket_for_linode_has_the_name_the_domain_the_address_and_the_purpose() {
    let ticket = ticket(of("linode").unwrap(), &fields()).unwrap();
    assert!(ticket.subject.chars().count() <= 64, "{}", ticket.subject);
    assert!(ticket.subject.contains("example.org"), "the domain is in the subject in lower case");
    for wanted in ["203.0.113.10", "example.org", "Mail server of a small business", "Name: Ada Lovelace", "TCP port 25", "no bulk mail", "SPF, DKIM and DMARC are set up", "not an open relay", "about 200 messages a day"] {
        assert!(ticket.body.contains(wanted), "{wanted}\n{}", ticket.body);
    }
    assert!(ticket.notes.is_empty());
    assert!(ticket.body.starts_with("Hello,") && ticket.body.trim_end().ends_with("Thank you for your help."));
}

#[test]
fn a_provider_that_wants_a_name_gets_none_without_one_and_the_others_do_not_need_it() {
    let mut f = fields();
    f.contact_name = None;
    let words = ticket(of("linode").unwrap(), &f).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("provider")), ("azworkspace-vm-ticket-need-name", Some("Linode")));
    let hetzner = ticket(of("hetzner").unwrap(), &f).unwrap();
    assert!(!hetzner.body.contains("Name:"));
    // a name that is given is used where it is not asked for, and is cut at its limit
    let long_name = "N".repeat(200);
    f.contact_name = Some(&long_name);
    let with_long_name = ticket(of("vultr").unwrap(), &f).unwrap();
    assert!(with_long_name.body.contains(&format!("Name: {}\n", "N".repeat(NAME_MAX))));
    assert_eq!(with_long_name.notes[0].key, "azworkspace-vm-ticket-name-cut");
}

#[test]
fn a_ticket_that_says_the_mail_authentication_is_not_ready_yet_does_not_claim_it_is() {
    let mut f = fields();
    f.auth_ready = false;
    let body = ticket(of("hetzner").unwrap(), &f).unwrap().body;
    assert!(body.contains("are being set up now") && !body.contains("are set up for"), "{body}");
}

#[test]
fn a_way_with_no_written_request_has_no_ticket() {
    for id in ["digitalocean", "scaleway", "netcup", "ionos", "hostinger", "contabo"] {
        let words = ticket(of(id).unwrap(), &fields()).unwrap_err();
        assert_eq!(words.key, "azworkspace-vm-ticket-none", "{id}");
        assert_eq!(words.get("provider"), Some(of(id).unwrap().name));
    }
    // a provider whose way is not known still gets a request that asks what to do
    assert!(ticket(of("mythicbeasts").unwrap(), &fields()).is_ok());
}

#[test]
fn the_fields_are_checked_before_a_word_is_written() {
    let hetzner = of("hetzner").unwrap();
    let bad = |f: TicketFields<'_>| ticket(hetzner, &f).unwrap_err().key;
    assert_eq!(bad(TicketFields { domain: "localhost", ..fields() }), "azworkspace-vm-ticket-domain-bad");
    assert_eq!(bad(TicketFields { domain: "", ..fields() }), "azworkspace-vm-ticket-domain-bad");
    assert_eq!(bad(TicketFields { domain: "exa mple.org", ..fields() }), "azworkspace-vm-ticket-domain-bad");
    assert_eq!(bad(TicketFields { server_address: "10.0.0.5", ..fields() }), "azworkspace-vm-ip-private");
    assert_eq!(bad(TicketFields { server_address: "mail.example.org", ..fields() }), "azworkspace-vm-ip-not-address");
    assert_eq!(bad(TicketFields { purpose: "  \n\t ", ..fields() }), "azworkspace-vm-ticket-purpose-empty");
}

#[test]
fn a_long_purpose_and_a_huge_volume_are_cut_with_a_note_and_control_characters_are_dropped() {
    let hetzner = of("hetzner").unwrap();
    let long = "x".repeat(PURPOSE_MAX + 50);
    let ticket = ticket(hetzner, &TicketFields { purpose: &long, volume_per_day: Some(5_000_000), ..fields() }).unwrap();
    assert!(ticket.body.contains(&format!("What the server is for: {}\n", "x".repeat(PURPOSE_MAX))));
    assert!(ticket.body.contains("about 100000 messages a day"));
    let keys: Vec<&str> = ticket.notes.iter().map(|n| n.key.as_str()).collect();
    assert_eq!(keys, vec!["azworkspace-vm-ticket-purpose-cut", "azworkspace-vm-ticket-volume-cut"]);
    let messy = TicketFields { purpose: "Mail\u{7}\n\nfor   a\tclub", ..fields() };
    let body = super::ticket(hetzner, &messy).unwrap().body;
    assert!(body.contains("What the server is for: Mail for a club\n"), "{body:?}");
    // no volume line when none is given or when it is zero
    for none in [None, Some(0)] {
        let body = super::ticket(hetzner, &TicketFields { volume_per_day: none, ..fields() }).unwrap().body;
        assert!(!body.contains("messages a day"));
    }
}

#[test]
fn a_ticket_holds_no_placeholder_no_secret_and_stays_far_under_every_limit() {
    for row in TABLE.iter().filter(|r| r.ticket_possible()) {
        let ticket = ticket(row, &fields()).unwrap();
        assert!(!ticket.body.contains('{') && !ticket.body.contains('}') && !ticket.body.contains("<") && !ticket.body.contains("TODO"), "{}", row.id);
        assert!(ticket.body.chars().count() < 2000 && ticket.subject.chars().count() <= 120, "{}", row.id);
        assert!(ticket.body.is_ascii(), "{}: plain text a ticket system takes", row.id);
        if let Some(api) = row.ticket_api.value {
            assert!(ticket.subject.chars().count() <= api.summary_max as usize && ticket.body.chars().count() <= api.description_max as usize);
        }
    }
}

#[test]
fn a_subject_that_is_too_long_for_the_form_of_linode_is_cut_to_its_limit() {
    let long = "a-very-long-name-for-a-mail-server.of-a-small-company-with-a-long-name.example.org";
    let ticket = ticket(of("linode").unwrap(), &TicketFields { domain: long, ..fields() }).unwrap();
    assert_eq!(ticket.subject.chars().count(), 64);
    assert!(ticket.subject.starts_with("Port 25 request: small business mail server for a-very-long"));
    assert!(ticket.body.contains(long), "the whole domain is in the text");
}

#[test]
fn a_port_that_no_page_lists_as_filtered_counts_as_open_but_is_shown_as_unverified() {
    let hetzner = of("hetzner").unwrap();
    assert_eq!(hetzner.in_smtp.value, Reach::Open);
    assert_eq!(hetzner.in_smtp.cite.basis, Basis::NotFound);
    assert!(!hetzner.in_smtp.cite.verified() && hetzner.in_smtp.cite.url.starts_with("https://"));
    // a default that a page states is verified
    let scaleway = of("scaleway").unwrap();
    assert!(scaleway.in_ssh.cite.verified() && scaleway.in_smtp.cite.verified() && scaleway.out_https.cite.verified());
    // the pages of Vultr and DigitalOcean do not say what a server with no firewall lets in
    for id in ["vultr", "digitalocean"] {
        let row = of(id).unwrap();
        assert_eq!((row.in_ssh.value, row.in_web.value), (Reach::Unknown, Reach::Unknown), "{id}");
    }
}

#[test]
fn the_card_of_port_25_is_words_and_flags_and_the_ticket_flags_are_true_only_where_they_are() {
    let linode = of("linode").unwrap().card();
    assert_eq!(linode.way.key, "azworkspace-vm-way-ticket");
    assert_eq!(linode.way.get("provider"), Some("Linode"));
    assert!(linode.ticket_text && linode.ticket_call && linode.way_verified && linode.url_verified);
    assert_eq!(linode.url, "https://cloud.linode.com/support/tickets");
    assert_eq!(linode.asks.len(), 5);
    let hetzner = of("hetzner").unwrap().card();
    assert!(hetzner.ticket_text && !hetzner.ticket_call);
    assert_eq!(hetzner.wait.key, "azworkspace-vm-wait-month");
    assert_eq!(hetzner.url, "https://console.hetzner.com/limits");
    let digitalocean = of("digitalocean").unwrap().card();
    assert!(!digitalocean.ticket_text && !digitalocean.ticket_call);
    assert_eq!(digitalocean.way.key, "azworkspace-vm-way-not-at-all");
    let mythic = of("mythicbeasts").unwrap().card();
    assert_eq!(mythic.way.key, "azworkspace-vm-way-unknown");
    assert!(!mythic.way_verified && mythic.url_verified && mythic.ticket_text, "no page names a way: the app writes the request and says it does not know the way");
    assert_eq!(mythic.url, "https://www.mythic-beasts.com/support/support_email");
    let contabo = of("contabo").unwrap().card();
    assert_eq!(contabo.way.key, "azworkspace-vm-way-not-needed");
    assert!(!contabo.ticket_text && contabo.way_verified);
}
