use azul_storage::{HttpCall, HttpReply, Transport};
use azcloud_kit::azlin_contract::{WithdrawalReceipt, WithdrawalView};

use super::*;

const SERVER: &str = "https://token.azlin.io";
const NOW: i64 = 1_797_933_600;

/// A token server that answers every call with `status` and `body(path)`.
struct Serves<F: Fn(&str) -> (u16, String)>(F);

impl<F: Fn(&str) -> (u16, String) + Send + Sync> Transport for Serves<F> {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let (status, body) = (self.0)(call.url.strip_prefix(SERVER).unwrap_or(&call.url));
        Ok(HttpReply { status, headers: Vec::new(), body: body.into_bytes() })
    }

    fn trust_class(&self) -> azul_storage::trust::TrustClass {
        azul_storage::trust::TrustClass::Azlin
    }
}

fn key(id: &str) -> OrderKey {
    OrderKey { checkout_id: id.into(), issue_key: "A".repeat(43) }
}

fn view(id: &str, open: bool, withdrawn: bool) -> WithdrawalView {
    let json = format!(
        r#"{{"checkout_id": "{id}", "tier": "1TB", "months": 12, "ordered_at": "2026-12-22T00:00:00Z",
            "last_day": "2027-01-05T00:00:00Z", "open": {open}, "name_asked": true,
            "paid": {{"amount": 4990, "currency": "EUR"}}, "refund": {{"amount": 4990, "currency": "EUR"}},
            "days": {{"used": 0, "of": 365}}}}"#
    );
    let mut view: WithdrawalView = serde_json::from_str(&json).unwrap();
    if withdrawn {
        view.withdrawn = Some(WithdrawalReceipt {
            received_at: Rfc3339::parse("2026-12-23T09:12:44Z").unwrap(),
            name: Some("Ada Lovelace".into()),
            refund_by: Rfc3339::parse("2027-01-06T00:00:00Z").unwrap(),
        });
    }
    view
}

fn answers(path: &str) -> (u16, String) {
    let id = path.split('/').nth(3).unwrap_or_default().to_string();
    if path.ends_with("/withdraw") {
        return (200, serde_json::to_string(&view(&id, false, true)).unwrap());
    }
    match id.as_str() {
        "ck_old" => (200, serde_json::to_string(&view(&id, false, false)).unwrap()),
        "ck_gone" => (404, r#"{"error": "no_such_checkout"}"#.into()),
        _ => (200, serde_json::to_string(&view(&id, true, false)).unwrap()),
    }
}

fn step(page: &mut WithdrawalPage, event: WithdrawalEvent) {
    if let Some(work) = page.on(event) {
        assert!(page.busy);
        assert!(page.on(WithdrawalEvent::Confirm).is_none(), "one at a time");
        let transport = Serves(answers);
        page.done(work.run(&TokenServer::new(SERVER, &transport).unwrap()));
    }
    assert!(!page.busy);
}

#[test]
fn one_order_is_shown_at_once_and_withdrawn_from_with_two_presses_and_a_name() {
    let mut page = WithdrawalPage::default();
    step(&mut page, WithdrawalEvent::Open { drive: "Photos".into(), orders: vec![key("ck_old"), key("ck_gone"), key("ck_new")] });
    assert_eq!(page.orders.len(), 1, "an order whose time is over and one the server does not know are not offered");
    assert!(page.order().is_some());
    step(&mut page, WithdrawalEvent::Confirm);
    assert_ne!(page.error, Text::default(), "the name is missing");
    assert!(page.order().unwrap().view.withdrawn.is_none(), "nothing was sent");
    step(&mut page, WithdrawalEvent::Name("  Ada  Lovelace ".into()));
    assert_eq!(page.error, Text::default());
    step(&mut page, WithdrawalEvent::Confirm);
    let view = &page.order().unwrap().view;
    assert!(view.withdrawn.is_some());
    assert!(page.on(WithdrawalEvent::Confirm).is_none(), "it is withdrawn from: nothing is sent again");
}

#[test]
fn several_orders_are_a_list_and_none_says_so() {
    let mut page = WithdrawalPage::default();
    step(&mut page, WithdrawalEvent::Open { drive: "Photos".into(), orders: vec![key("ck_a"), key("ck_b")] });
    assert!(page.orders.len() == 2 && page.chosen.is_none());
    step(&mut page, WithdrawalEvent::Choose(1));
    assert_eq!(page.order().unwrap().view.checkout_id.as_str(), "ck_b");
    step(&mut page, WithdrawalEvent::Back);
    step(&mut page, WithdrawalEvent::Choose(7));
    assert!(page.order().is_none());
    step(&mut page, WithdrawalEvent::Open { drive: "Photos".into(), orders: Vec::new() });
    assert!(page.orders.is_empty() && page.error == Text::default());
}

#[test]
fn a_server_that_does_not_answer_is_said_and_nothing_is_taken_for_withdrawn() {
    let down = Serves(|_: &str| (503, r#"{"error": "try_again"}"#.into()));
    let server = TokenServer::new(SERVER, &down).unwrap();
    assert!(matches!(WithdrawalWork::Look(vec![key("ck_a")]).run(&server), WithdrawalDone::Failed(_)));
    let work = WithdrawalWork::Withdraw { key: key("ck_a"), name: Some("Ada".into()) };
    assert!(matches!(work.run(&server), WithdrawalDone::Failed(_)));
}

#[test]
fn the_confirmation_names_the_declaration_its_time_and_the_money_and_the_same_goes_by_mail() {
    let page = WithdrawalPage { drive: "Photos".into(), ..WithdrawalPage::default() };
    let done = view("ck_abc", false, true);
    let rows = confirmation(&page, &done);
    let says = |key: &str| rows.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str()).unwrap_or_default().to_string();
    assert!(says("azdrive-withdraw-received").contains(":12:44 (UTC"), "{rows:?}");
    assert_eq!(says("azdrive-withdraw-name"), "Ada Lovelace");
    assert_eq!(says("azdrive-receipt-drive"), "Photos");
    assert!(says("azdrive-withdraw-refund").contains("49"));
    assert!(says("azdrive-withdraw-contract").contains("ck_abc"));
    assert!(says("azdrive-withdraw-refund-by").contains("2027"));
    assert!(rows.iter().all(|(key, _)| *key != "azdrive-withdraw-until"), "the time to withdraw is no part of it");
    let link = mail_link(&page, &done);
    assert!(link.starts_with("mailto:?subject=") && link.contains("Ada%20Lovelace") && !link.contains(' '), "{link}");
    assert!(file_name(&done).ends_with("ck_abc.pdf"));
    assert!(confirmation(&page, &view("ck_abc", true, false)).is_empty(), "nothing was declared");
}

#[test]
fn the_button_of_a_receipt_is_there_as_long_as_the_server_takes_it() {
    let day = 86_400;
    assert!(may_offer(NOW, NOW) && may_offer(NOW, NOW + 14 * day));
    assert!(!may_offer(NOW, NOW + 40 * day));
}
