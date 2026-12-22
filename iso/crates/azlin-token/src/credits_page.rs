//! The page of a top-up paid with cash by post: the amount, the code to put in the letter and the
//! address. Static HTML, no script; it prints on one sheet.

use azlin_credits::{Micros, Round};

use crate::cash::MailTo;
use crate::credits_topup::Topup;
use crate::Response;

/// Text as it stands in HTML.
fn esc(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            '\'' => "&#39;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

pub(crate) fn cash(t: &Topup, code: &str, to: &MailTo, until: &str, german: bool) -> Response {
    let (lang, title, amount, put, post, by) = if german {
        (
            "de",
            "Azlin-Guthaben bar per Post",
            "Betrag",
            "Legen Sie diesen Code in den Umschlag:",
            "Senden Sie den Brief an:",
            "Gültig bis",
        )
    } else {
        (
            "en",
            "Azlin credits, cash by post",
            "Amount",
            "Put this code into the envelope:",
            "Post the letter to:",
            "Valid until",
        )
    };
    let units = Micros(u64::try_from(t.amount).unwrap_or(0)).text(2, Round::Down);
    let units = if german {
        units.replace('.', ",")
    } else {
        units
    };
    let address: String = std::iter::once(&to.name)
        .chain(&to.lines)
        .map(|l| format!("{}<br>", esc(l)))
        .collect();
    let html = format!(
        "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>{title}</title>\
         <style>body{{font:16px/1.5 system-ui,sans-serif;max-width:32rem;margin:2rem auto;padding:0 1rem}}code{{font-size:1.1rem;overflow-wrap:anywhere}}</style></head>\
         <body><h1>{title}</h1><p>{amount}: <strong>{units} {}</strong></p><p>{put}<br><code>{}</code></p><p>{post}<br>{address}</p><p>{by}: {}</p></body></html>",
        esc(&t.currency),
        esc(code),
        esc(until),
    );
    let mut r = Response::text(200, &html, "text/html; charset=utf-8");
    for (name, value) in [
        ("cache-control", "no-store"),
        ("content-security-policy", "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
    ] {
        r.headers.push((name.into(), value.into()));
    }
    r
}
