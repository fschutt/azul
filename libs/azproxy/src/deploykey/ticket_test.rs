use azul_crypto::rng::OsRng;

use super::*;

const HOST: &str = "shop.example.org";
const NOW: u64 = 1_800_000_000;

fn live() -> Ticket {
    Ticket { site: HOST.to_string(), what: Do::Live, build: [7; 32], version: 12, bytes: 4_000, issued: NOW, nonce: [9; 16], link: None, commit: "1f2e3d".to_string() }
}

fn secret() -> Secret {
    Secret::generate(HOST, &mut OsRng).unwrap()
}

#[test]
fn a_ticket_is_read_back_and_holds_for_its_key_only() {
    let secret = secret();
    let preview = Ticket { what: Do::Preview, link: Some(Link { token: [3; HASH_BYTES], until: NOW + 3_600 }), ..live() };
    for ticket in [live(), preview, Ticket { what: Do::Ask, commit: String::new(), ..live() }, Ticket::look(HOST, NOW, [1; 16])] {
        let text = sign(&ticket, &secret, &mut OsRng).unwrap();
        assert!(text.len() < MAX_BYTES && !text.contains("\n\n"), "the empty line after it is its end");
        let read = read(&text).unwrap();
        assert!(read.holds());
        assert_eq!((read.ticket.clone(), read.key), (ticket, secret.id().unwrap()));
    }
}

#[test]
fn a_ticket_that_was_changed_does_not_hold() {
    let text = sign(&live(), &secret(), &mut OsRng).unwrap();
    for (from, to) in [("\"version\":12", "\"version\":13"), ("\"do\":\"live\"", "\"do\":\"ask\""), (HOST, "blog.example.org"), ("\"bytes\":4000", "\"bytes\":4001")] {
        assert!(!read(&text.replace(from, to)).unwrap().holds(), "{from}");
    }
    // The signer of another key: then it is a ticket of that key, and its signature is not.
    let other = sign(&live(), &secret(), &mut OsRng).unwrap();
    let signer = |text: &str| text.lines().nth(3).unwrap().to_string();
    let mixed = read(&text.replace(&signer(&text), &signer(&other))).unwrap();
    assert!(!mixed.holds());
}

#[test]
fn a_ticket_whose_parts_do_not_go_together_is_refused() {
    let secret = secret();
    let link = Some(Link { token: [3; HASH_BYTES], until: NOW + 3_600 });
    let bad = [
        Ticket { what: Do::Preview, ..live() },
        Ticket { link: link.clone(), ..live() },
        Ticket { what: Do::Preview, link: Some(Link { token: [3; HASH_BYTES], until: NOW + MAX_GRANT_SECONDS + 1 }), ..live() },
        Ticket { what: Do::Preview, link: Some(Link { token: [3; HASH_BYTES], until: NOW }), ..live() },
        Ticket { bytes: 0, ..live() },
        Ticket { what: Do::Look, ..live() },
        Ticket { commit: "a b".to_string(), ..live() },
        Ticket { commit: "a".repeat(MAX_COMMIT + 1), ..live() },
        Ticket { site: "../x".to_string(), ..live() },
    ];
    for ticket in bad {
        assert!(read(&sign(&ticket, &secret, &mut OsRng).unwrap()).is_err(), "{ticket:?}");
    }
    let text = sign(&live(), &secret, &mut OsRng).unwrap();
    for bad in [String::new(), "azproxy-deploy 1\n".to_string(), text.replace("azproxy-deploy 1", "azproxy-deploy 2"), text.replace("suite 3", "suite 1"), format!("{text}x"), text.replace("{\"v\":1", "{ \"v\":1"), "x".repeat(MAX_BYTES + 1)] {
        assert!(read(&bad).is_err(), "{}", bad.chars().take(60).collect::<String>());
    }
}
