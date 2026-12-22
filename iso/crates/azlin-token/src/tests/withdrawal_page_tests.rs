//! The web page of the withdrawal: what a browser without the app sees, step by step, in both languages.

use super::*;
use crate::payments::new_issue_key;
use crate::sqlite_db::{sqlite_service, Sqlite};
use crate::tests::{post, ready};

const NOW: i64 = 1_797_933_600;
const ORDER: &str = "ck_abcdefghijklmnopqrstuvwxy4";

fn paid_order() -> (Service<Sqlite>, Sqlite, String) {
    let (svc, db) = sqlite_service();
    let (_, hash) = new_issue_key();
    let day = azlin_proto::time::day_start(NOW);
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, currency, approved_at, issue_key_hash) \
         values('{ORDER}', '1TB', 'card', 12, 4990, 'approved', {day}, 'EUR', {day}, '{hash}'); \
         insert into payment_events(at, checkout_id, kind, amount_cents) values({day}, '{ORDER}', 'paid', 4990)"
    ));
    let code = withdrawal::code_for(ORDER, &hash).expect("a code");
    (svc, db, code)
}

fn html(r: &Response) -> String {
    let head = |name: &str| {
        r.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(head("content-type"), Some("text/html; charset=utf-8"));
    assert_eq!(head("cache-control"), Some("no-store"));
    let csp = head("content-security-policy").expect("a policy");
    assert!(
        csp.contains("default-src 'none'") && !csp.contains("script-src"),
        "{csp}"
    );
    let text = String::from_utf8(r.body.clone()).unwrap();
    assert!(!text.contains("<script") && text.contains("name=\"viewport\""));
    text
}

fn send(svc: &Service<Sqlite>, form: &str, language: &str) -> (u16, String, Response) {
    let mut req = post("/withdraw", form);
    req.headers
        .push(("Accept-Language".into(), language.into()));
    let r = ready(svc.handle(req, NOW + 60));
    (r.status, html(&r), r)
}

#[test]
fn the_three_steps_withdraw_and_nothing_is_written_before_the_last_button() {
    let (svc, db, code) = paid_order();
    let mut start = post("/withdraw", "");
    start.method = "GET".into();
    start
        .headers
        .push(("accept-language".into(), "de-DE,de;q=0.9,en;q=0.8".into()));
    let first = html(&ready(svc.handle(start, NOW)));
    assert!(first.contains("<html lang=\"de\">") && first.contains("<h1>Vertrag widerrufen</h1>"));
    // the code: the order is shown, with the button of § 356a BGB
    let (status, second, _) = send(&svc, &format!("code={code}"), "de");
    assert_eq!(status, 200);
    for word in [
        "Azlin Storage 1TB, 12 Monate",
        "22.12.2026",
        "05.01.2027",
        "49,90 EUR",
        ">Widerruf bestätigen</button>",
        "for=\"name\"",
    ] {
        assert!(second.contains(word), "{word}");
    }
    assert_eq!(db.count("from withdrawals"), 0);
    // the name is missing, then it is there
    let (status, again, _) = send(&svc, &format!("code={code}&do=confirm&name="), "de");
    assert_eq!((status, db.count("from withdrawals")), (400, 0));
    assert!(again.contains("role=\"alert\">Es fehlt noch Ihr Name."));
    let (status, done, _) = send(
        &svc,
        &format!("code={code}&name=Zo%C3%AB+%3Cb%3E&do=confirm"),
        "de",
    );
    assert_eq!(
        (status, db.count("from withdrawals where way = 'web'")),
        (200, 1)
    );
    for word in [
        "Widerruf eingegangen",
        "Hiermit widerrufe ich den Vertrag.",
        "22.12.2026, 10:01:00 Uhr (UTC)",
        "Zoë &lt;b&gt;",
        "05.01.2027",
        "Bestätigung speichern",
    ] {
        assert!(done.contains(word), "{word}: {done}");
    }
    // saved as a file, and asked for again with the code alone
    let (status, file, r) = send(&svc, &format!("code={code}&do=save"), "de");
    assert_eq!(status, 200);
    let named = r
        .headers
        .iter()
        .find(|(k, _)| k == "content-disposition")
        .map(|(_, v)| v.as_str());
    assert_eq!(
        named,
        Some("attachment; filename=\"Azlin-Widerruf-2026-12-22.html\"")
    );
    assert!(file.contains("10:01:00") && !file.contains("<button"));
    assert_eq!(send(&svc, &format!("code={code}"), "de").1, done);
}

#[test]
fn english_for_everybody_else_and_a_wrong_code_says_so_without_a_word_about_any_order() {
    let (svc, db, code) = paid_order();
    let (status, page, _) = send(&svc, &format!("code={code}"), "fr-FR,fr;q=0.9,de;q=0.1");
    assert_eq!(status, 200);
    assert!(
        page.contains("<html lang=\"en\">")
            && page.contains("49.90 EUR")
            && page.contains("Confirm withdrawal")
    );
    for bad in [
        "",
        "code=",
        "code=AZW1-AAAA",
        "code=%22%3E%3Cimg%3E",
        "code=%ZZ",
        &format!("code={code}&code={code}"),
        "name=Ada&do=confirm",
    ] {
        let (status, page, _) = send(&svc, bad, "en");
        assert_eq!(status, 400, "{bad}");
        assert!(
            page.contains("We do not know this code")
                && !page.contains("Azlin Storage")
                && !page.contains("<img"),
            "{bad}"
        );
    }
    assert_eq!(db.count("from withdrawals"), 0);
}

#[test]
fn when_the_time_is_over_the_page_says_it_and_offers_no_button() {
    let (svc, db, code) = paid_order();
    db.exec("update checkouts set created_at = created_at - 40 * 86400, approved_at = approved_at - 40 * 86400");
    for form in [
        format!("code={code}"),
        format!("code={code}&name=Ada&do=confirm"),
    ] {
        let (status, page, _) = send(&svc, &form, "en");
        assert_eq!(status, 409);
        assert!(page.contains("The time to withdraw is over") && !page.contains("<button"));
    }
    assert_eq!(db.count("from withdrawals"), 0);
}

#[test]
fn a_database_that_does_not_answer_is_said_as_that() {
    let (svc, db, code) = paid_order();
    db.fail_once("select issue_key_hash from checkouts");
    let (status, page, _) = send(&svc, &format!("code={code}"), "de");
    assert_eq!(status, 503);
    assert!(page.contains("Versuchen Sie es in einer Minute noch einmal"));
}
