//! `pay.azlin.io/withdraw`: withdrawing from an order without the app, with the code of its receipt. Plain forms without a
//! script: the code, then what is withdrawn and the name, then the confirmation, which can be saved. German for a browser
//! that asks for German, else English. Nothing is written before the last button.
//!
//! The answer of the last button is the confirmation itself; asked again with the same code it is the same one
//! ([`crate::withdrawal::declare`]), so a page that was closed too early loses nothing.

use azlin_contract::{minor_digits, Cents, Rfc3339, WithdrawalView, WITHDRAWAL_NAME_MAX};
use azlin_proto::hrana::HttpPost;
use azlin_proto::units::{UnixSecs, WorkerClock};
use serde_json::Value;

use crate::{withdrawal, ApiResult, Request, Response, Service};

/// Its own forms and nothing else: no script, no picture, no frame around it.
const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";
const STYLE: &str = "body{font:16px/1.5 system-ui,sans-serif;max-width:34rem;margin:0 auto;padding:1.5rem;color:#1a1a1a;background:#fff}\
h1{font-size:1.5rem;font-weight:600}label{display:block;margin:1rem 0 .25rem}\
input{font:inherit;width:100%;box-sizing:border-box;padding:.6rem;border:1px solid #767676;border-radius:6px;background:#fff;color:inherit}\
button{font:inherit;margin:1.25rem .5rem 0 0;padding:.65rem 1.2rem;border:0;border-radius:6px;background:#1f4fd1;color:#fff}\
dt{margin-top:.75rem;color:#555}dd{margin:0}.bad{color:#a40000}\
@media(prefers-color-scheme:dark){body{color:#eee;background:#161616}input{background:#222;border-color:#8a8a8a}dt{color:#aaa}.bad{color:#ff9a9a}button{background:#7ea2ff;color:#101010}}\
@media print{button{display:none}}";

/// The words of the page.
struct Words {
    lang: &'static str,
    title: &'static str,
    code: &'static str,
    code_where: &'static str,
    next: &'static str,
    contract: &'static str,
    ordered: &'static str,
    last_day: &'static str,
    refund: &'static str,
    refund_by: &'static str,
    drive: &'static str,
    drive_says: &'static str,
    name: &'static str,
    confirm: &'static str,
    received_title: &'static str,
    received: &'static str,
    declaration: &'static str,
    save: &'static str,
    wrong_code: &'static str,
    over: &'static str,
    name_missing: &'static str,
    later: &'static str,
    month: &'static str,
    months: &'static str,
}

const DE: Words = Words {
    lang: "de",
    title: "Vertrag widerrufen",
    code: "Widerrufscode",
    code_where: "Er steht auf Ihrer Quittung und beginnt mit AZW1. Bei Barzahlung per Post gilt auch der Code des Briefs.",
    next: "Weiter",
    contract: "Vertrag",
    ordered: "Bestellt am",
    last_day: "Widerruf möglich bis",
    refund: "Erstattung",
    refund_by: "Erstattung spätestens am",
    drive: "Ihre Dateien",
    drive_says: "Das Laufwerk wird nach der bezahlten Zeit schreibgeschützt und später gesperrt. Ihre Dateien löschen wir deswegen nicht.",
    name: "Ihr Name",
    confirm: "Widerruf bestätigen",
    received_title: "Widerruf eingegangen",
    received: "Eingegangen am",
    declaration: "Hiermit widerrufe ich den Vertrag.",
    save: "Bestätigung speichern",
    wrong_code: "Diesen Code kennen wir nicht. Prüfen Sie ihn noch einmal.",
    over: "Die Widerrufsfrist ist abgelaufen. Ein Monatsabo können Sie in AzDrive kündigen.",
    name_missing: "Es fehlt noch Ihr Name.",
    later: "Das hat gerade nicht geklappt. Versuchen Sie es in einer Minute noch einmal.",
    month: "Monat",
    months: "Monate",
};

const EN: Words = Words {
    lang: "en",
    title: "Withdraw from contract",
    code: "Withdrawal code",
    code_where: "It is on your receipt and starts with AZW1. If you paid cash by post, the code of the letter works too.",
    next: "Continue",
    contract: "Contract",
    ordered: "Ordered on",
    last_day: "You can withdraw until",
    refund: "Refund",
    refund_by: "Refund at the latest on",
    drive: "Your files",
    drive_says: "After the paid time the drive becomes read-only and is locked later. We do not delete your files for that.",
    name: "Your name",
    confirm: "Confirm withdrawal",
    received_title: "Withdrawal received",
    received: "Received on",
    declaration: "I hereby withdraw from the contract.",
    save: "Save confirmation",
    wrong_code: "We do not know this code. Check it once more.",
    over: "The time to withdraw is over. You can cancel a monthly plan in AzDrive.",
    name_missing: "Your name is missing.",
    later: "That did not work just now. Try again in a minute.",
    month: "month",
    months: "months",
};

/// The language the browser asks for first.
fn words(req: &Request) -> &'static Words {
    let first = req
        .header("accept-language")
        .and_then(|v| v.split(',').next())
        .unwrap_or("");
    if first.trim().to_ascii_lowercase().starts_with("de") {
        &DE
    } else {
        &EN
    }
}

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// `field` of a form body (`application/x-www-form-urlencoded`), if it is there once.
fn field(body: &[u8], name: &str) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    let mut found = text
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .filter(|(k, _)| *k == name);
    let (_, value) = found.next()?;
    if found.next().is_some() {
        return None;
    }
    azlin_proto::sigv4::uri_decode(&value.replace('+', " "))
}

/// An amount with its currency: `49.90 EUR`, German `49,90 EUR`.
fn money(cents: &Cents, w: &Words) -> String {
    let digits = minor_digits(cents.currency.as_str());
    let unit = 10_u64.saturating_pow(digits);
    let whole = cents.amount / unit;
    if digits == 0 {
        return format!("{whole} {}", cents.currency);
    }
    let point = if w.lang == "de" { ',' } else { '.' };
    let width = usize::try_from(digits).unwrap_or(2);
    format!(
        "{whole}{point}{:0width$} {}",
        cents.amount % unit,
        cents.currency
    )
}

fn day(at: &Rfc3339, w: &Words) -> String {
    let iso = azlin_proto::time::ymd(at.unix());
    match (w.lang, iso.split('-').collect::<Vec<_>>().as_slice()) {
        ("de", [y, m, d]) => format!("{d}.{m}.{y}"),
        _ => iso,
    }
}

/// Date and time of a declaration, with the zone it is in: this server knows the time in one zone only.
fn moment(at: &Rfc3339, w: &Words) -> String {
    let secs = at.unix().rem_euclid(86_400);
    let clock = format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60);
    let day = day(at, w);
    if w.lang == "de" {
        format!("{day}, {clock} Uhr (UTC)")
    } else {
        format!("{day}, {clock} UTC")
    }
}

fn page(status: u16, w: &Words, title: &str, body: &str) -> Response {
    let html = format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta name=\"robots\" content=\"noindex\"><title>{title}</title><style>{STYLE}</style></head><body><main><h1>{title}</h1>{body}</main></body></html>",
        w.lang
    );
    let mut r = Response::text(status, &html, "text/html; charset=utf-8");
    for (name, value) in [
        ("content-security-policy", CSP),
        ("cache-control", "no-store"),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        ("vary", "accept-language"),
    ] {
        r.headers.push((name.into(), value.into()));
    }
    r
}

/// The first page: the code.
fn ask_code(w: &Words, code: &str, bad: Option<&str>) -> Response {
    let (status, alert) = match bad {
        Some(why) => (400, format!("<p class=\"bad\" role=\"alert\">{why}</p>")),
        None => (200, String::new()),
    };
    let body = format!(
        "{alert}<form method=\"post\" action=\"/withdraw\"><label for=\"code\">{}</label>\
         <input id=\"code\" name=\"code\" value=\"{}\" required maxlength=\"90\" autocomplete=\"off\" autocapitalize=\"characters\" spellcheck=\"false\" aria-describedby=\"where\">\
         <p id=\"where\">{}</p><button type=\"submit\">{}</button></form>",
        w.code,
        escaped(code),
        w.code_where,
        w.next
    );
    page(status, w, w.title, &body)
}

/// The contract as both later pages name it.
fn contract(v: &WithdrawalView, w: &Words) -> String {
    let months = if v.months == 1 { w.month } else { w.months };
    format!(
        "Azlin Storage {}, {} {months} ({})",
        escaped(&v.tier),
        v.months,
        escaped(v.checkout_id.as_str())
    )
}

fn list(rows: &[(&str, String)]) -> String {
    let rows: String = rows
        .iter()
        .map(|(name, value)| format!("<dt>{name}</dt><dd>{value}</dd>"))
        .collect();
    format!("<dl>{rows}</dl>")
}

/// The second page: what is withdrawn, the name, the button.
fn ask_confirm(w: &Words, v: &WithdrawalView, code: &str, bad: Option<&str>) -> Response {
    if !v.open {
        return page(
            409,
            w,
            w.title,
            &format!("<p class=\"bad\" role=\"alert\">{}</p>", w.over),
        );
    }
    let (status, alert) = match bad {
        Some(why) => (400, format!("<p class=\"bad\" role=\"alert\">{why}</p>")),
        None => (200, String::new()),
    };
    let rows = list(&[
        (w.contract, contract(v, w)),
        (w.ordered, day(&v.ordered_at, w)),
        (w.last_day, day(&v.last_day, w)),
        (w.refund, money(&v.refund, w)),
        (w.drive, w.drive_says.to_string()),
    ]);
    let name = if v.name_asked {
        format!(
            "<label for=\"name\">{}</label><input id=\"name\" name=\"name\" required maxlength=\"{WITHDRAWAL_NAME_MAX}\" autocomplete=\"name\">",
            w.name
        )
    } else {
        String::new()
    };
    let body = format!(
        "{alert}{rows}<form method=\"post\" action=\"/withdraw\"><input type=\"hidden\" name=\"code\" value=\"{}\">{name}\
         <button type=\"submit\" name=\"do\" value=\"confirm\">{}</button></form>",
        escaped(code),
        w.confirm
    );
    page(status, w, w.title, &body)
}

/// The confirmation (§ 356a (4) BGB): what was declared, date and time. `code`: with the button that saves it.
fn confirmation(w: &Words, v: &WithdrawalView, code: Option<&str>) -> Option<Response> {
    let done = v.withdrawn.as_ref()?;
    let mut rows = vec![
        (w.received, moment(&done.received_at, w)),
        (w.contract, contract(v, w)),
    ];
    if let Some(name) = &done.name {
        rows.push((w.name, escaped(name)));
    }
    rows.push((w.ordered, day(&v.ordered_at, w)));
    rows.push((w.refund, money(&v.refund, w)));
    if v.refund.amount > 0 {
        rows.push((w.refund_by, day(&done.refund_by, w)));
    }
    rows.push((w.drive, w.drive_says.to_string()));
    let save = code.map_or_else(String::new, |code| {
        format!(
            "<form method=\"post\" action=\"/withdraw\"><input type=\"hidden\" name=\"code\" value=\"{}\">\
             <button type=\"submit\" name=\"do\" value=\"save\">{}</button></form>",
            escaped(code),
            w.save
        )
    });
    Some(page(
        200,
        w,
        w.received_title,
        &format!("<p>{}</p>{}{save}", w.declaration, list(&rows)),
    ))
}

/// `GET /withdraw`.
pub fn start(req: &Request) -> Response {
    ask_code(words(req), "", None)
}

/// `POST /withdraw`: the code; with `do=confirm` the declaration; with `do=save` the confirmation as a file.
pub async fn answer<H: HttpPost>(
    svc: &Service<H>,
    req: &Request,
    now: UnixSecs<WorkerClock>,
) -> ApiResult {
    let w = words(req);
    let code = field(&req.body, "code").unwrap_or_default();
    let step = field(&req.body, "do");
    let id = match withdrawal::order_of_code(svc, &code).await {
        Ok(id) => id,
        Err(e) if matches!(e.status, 400..=499) => {
            return Ok(ask_code(w, &code, Some(w.wrong_code)))
        }
        Err(_) => {
            return Ok(page(
                503,
                w,
                w.title,
                &format!("<p role=\"alert\">{}</p>", w.later),
            ))
        }
    };
    let answered = if step.as_deref() == Some("confirm") {
        let name = field(&req.body, "name");
        withdrawal::declare(svc, &id, withdrawal::Proof::Code, name.as_deref(), now).await
    } else {
        withdrawal::view(svc, &id, withdrawal::Proof::Code, now).await
    };
    let v = match answered {
        Ok(v) => v,
        Err(e) if matches!(e.status, 400..=499) => {
            // the name is missing, or the time ran out between the two pages: the page before says it
            let said: Value = serde_json::from_slice(&e.body).unwrap_or(Value::Null);
            let Ok(v) = withdrawal::view(svc, &id, withdrawal::Proof::Code, now).await else {
                return Ok(ask_code(w, &code, Some(w.wrong_code)));
            };
            let why = (said["error"] == "name_required").then_some(w.name_missing);
            return Ok(ask_confirm(w, &v, &code, why));
        }
        Err(_) => {
            return Ok(page(
                503,
                w,
                w.title,
                &format!("<p role=\"alert\">{}</p>", w.later),
            ))
        }
    };
    if step.as_deref() == Some("save") {
        if let Some(mut file) = confirmation(w, &v, None) {
            let name = if w.lang == "de" {
                "Widerruf"
            } else {
                "Withdrawal"
            };
            let day = v.withdrawn.as_ref().map_or_else(String::new, |d| {
                azlin_proto::time::ymd(d.received_at.unix())
            });
            file.headers.push((
                "content-disposition".into(),
                format!("attachment; filename=\"Azlin-{name}-{day}.html\""),
            ));
            return Ok(file);
        }
    }
    Ok(confirmation(w, &v, Some(&code)).unwrap_or_else(|| ask_confirm(w, &v, &code, None)))
}

#[cfg(test)]
#[path = "tests/withdrawal_page_tests.rs"]
mod tests;
