//! The pages of a sign-in: one card in the middle, light or dark as the visitor's system is, in the colour that the owner chose. They work
//! without a script, but for passkeys, which a browser offers to a script only. A page takes nothing from another host and cannot be put
//! into a frame.

use super::{words::Words, Session};
use crate::http::{self, Response};

/// The script of a page of the site.
pub static AZL_JS: &str = include_str!("azl.js");
/// The script of the sign-in pages.
pub static SIGN_IN_JS: &str = include_str!("sign-in.js");
static STYLE: &str = include_str!("sign-in.css");
static POLICY: &str = "default-src 'none'; style-src 'self'; script-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

/// What a sign-in page offers.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shown<'a> {
    /// The path to go to afterwards.
    pub to: &'a str,
    pub password: bool,
    pub mail: bool,
    /// The name of the identity provider.
    pub provider: Option<&'a str>,
    pub passkey: bool,
    pub new_account: bool,
    pub invite: Option<&'a str>,
    /// The visitor signs in with the app of the site.
    pub app: bool,
    /// What was typed as the login before.
    pub login: &'a str,
    /// The name of a sentence that says what went wrong, and the minutes to wait.
    pub wrong: Option<(&'a str, u64)>,
}

/// Text in HTML, between tags and in an attribute.
#[must_use]
pub fn escaped(text: &str) -> String {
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

/// The style sheet in the colour `accent`, with text on it that can be read.
#[must_use]
pub fn style(accent: Option<&str>) -> String {
    let accent = accent.filter(|accent| accent.len() == 7 && accent.is_ascii()).unwrap_or("#1f5fbf");
    let part = |at: usize| u32::from_str_radix(accent.get(at..at + 2).unwrap_or("0"), 16).unwrap_or(0);
    // The brightness as the eye sees it, in thousandths of 255.
    let bright = (299 * part(1) + 587 * part(3) + 114 * part(5)) / 1000;
    let ink = if bright > 150 { "#111" } else { "#fff" };
    format!(":root{{--accent:{accent};--ink:{ink}}}\n{STYLE}")
}

fn framed(words: &Words, title: &str, status: u16, body: &str, now: u64) -> Response {
    let page = format!(
        "<!doctype html>\n<html lang=\"{}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"robots\" content=\"noindex\"><title>{}</title><link rel=\"stylesheet\" href=\"/_azl/auth/sign-in.css\"></head><body><main>{body}</main></body></html>\n",
        words.lang,
        escaped(title),
    );
    let mut response = http::html(status, page.into_bytes(), now);
    for (name, value) in &mut response.headers {
        if *name == "Content-Security-Policy" {
            POLICY.clone_into(value);
        }
    }
    // With no-referrer a browser would send `Origin: null` with the form.
    response.headers.push(("Referrer-Policy", "same-origin".to_string()));
    response.headers.push(("X-Frame-Options", "DENY".to_string()));
    response
}

fn passkey_words(words: &Words) -> String {
    format!(
        " data-failed=\"{}\" data-none=\"{}\" data-refused=\"{}\" data-limit=\"{}\" data-old=\"{}\"",
        escaped(words.get("passkey-failed")),
        escaped(words.get("no-passkeys")),
        escaped(words.get("not-allowed")),
        escaped(words.get("passkey-limit")),
        escaped(words.get("invite-old")),
    )
}

/// The page to sign in.
#[must_use]
pub fn sign_in(words: &Words, site: &str, shown: &Shown<'_>, status: u16, now: u64) -> Response {
    let heading = if shown.invite.is_some() { words.with("invited", site) } else { words.with("sign-in-to", site) };
    let to = escaped(shown.to);
    let mut body = format!("<h1>{}</h1>", escaped(&heading));
    if let Some((name, minutes)) = shown.wrong {
        body.push_str(&format!("<p class=\"wrong\" role=\"alert\">{}</p>", escaped(&words.with(name, &minutes.max(1).to_string()))));
    }
    if let Some(provider) = shown.provider {
        let name = if provider.is_empty() { words.get("provider") } else { provider };
        body.push_str(&format!("<a class=\"button\" href=\"/_azl/auth/idp?to={}\">{}</a>", super::idp::encoded(shown.to), escaped(&words.with("with-provider", name))));
    }
    if shown.password {
        body.push_str(&format!(
            "<form method=\"post\" action=\"/_azl/auth/site\"><input type=\"hidden\" name=\"to\" value=\"{to}\"><label>{}<input name=\"login\" autocomplete=\"username\" autocapitalize=\"none\" spellcheck=\"false\" maxlength=\"254\" required value=\"{}\"{}></label><label>{}<input type=\"password\" name=\"password\" autocomplete=\"current-password\" required{}></label><button>{}</button></form>",
            escaped(words.get("login")),
            escaped(shown.login),
            if shown.login.is_empty() { " autofocus" } else { "" },
            escaped(words.get("password")),
            if shown.login.is_empty() { "" } else { " autofocus" },
            escaped(words.get("sign-in")),
        ));
    }
    if shown.mail {
        body.push_str(&format!(
            "<form method=\"post\" action=\"/_azl/auth/mail\" class=\"second\"><input type=\"hidden\" name=\"to\" value=\"{to}\"><label>{}<input type=\"email\" name=\"email\" autocomplete=\"email\" maxlength=\"254\" required></label><button class=\"quiet\">{}</button></form>",
            escaped(words.get("email")),
            escaped(words.get("send-link")),
        ));
    }
    if shown.passkey {
        let invite = shown.invite.map(|invite| format!(" data-invite=\"{}\"", escaped(invite))).unwrap_or_default();
        body.push_str(&format!("<div id=\"passkey\" data-to=\"{to}\"{invite}{}>", passkey_words(words)));
        if shown.invite.is_some() {
            body.push_str(&format!("<button data-for=\"new\">{}</button>", escaped(words.get("add-passkey"))));
        } else {
            body.push_str(&format!("<button data-for=\"in\">{}</button>", escaped(words.get("with-passkey"))));
            if shown.new_account {
                body.push_str(&format!("<button data-for=\"new\" class=\"quiet\">{}</button>", escaped(words.get("new-passkey"))));
            }
        }
        body.push_str("<p class=\"wrong\" role=\"alert\" hidden></p></div><script src=\"/_azl/auth/sign-in.js\"></script>");
    }
    if shown.app {
        body.push_str(&format!("<p>{}</p>", escaped(&words.with("use-app", site))));
    }
    framed(words, &heading, status, &body, now)
}

/// A page with one sentence and the way back to the sign-in.
#[must_use]
pub fn message(words: &Words, site: &str, status: u16, name: &str, now: u64) -> Response {
    let body = format!("<h1>{}</h1><p role=\"status\">{}</p><a class=\"button quiet\" href=\"/_azl/auth/sign-in?to=%2F\">{}</a>", escaped(site), escaped(words.get(name)), escaped(words.get("back")));
    framed(words, site, status, &body, now)
}

/// The page that says how long to wait.
#[must_use]
pub fn waiting(words: &Words, site: &str, minutes: u64, now: u64) -> Response {
    let body = format!("<h1>{}</h1><p role=\"status\">{}</p>", escaped(site), escaped(&words.with("too-many", &minutes.max(1).to_string())));
    framed(words, site, 429, &body, now)
}

/// The page of a visitor who has signed in: the devices, and the way out.
#[must_use]
pub fn account(words: &Words, site: &str, session: &Session, devices: &[(String, String)], passkeys: bool, now: u64) -> Response {
    let mut body = format!("<h1>{}</h1>", escaped(site));
    let name = if session.name.is_empty() { words.get("signed-in") } else { session.name.as_str() };
    body.push_str(&format!("<p>{}</p>", escaped(name)));
    if passkeys {
        body.push_str(&format!("<h2>{}</h2><ul>", escaped(words.get("passkeys"))));
        for (id, device) in devices {
            let device = if device.is_empty() { "Passkey" } else { device.as_str() };
            body.push_str(&format!("<li><span>{}</span><form method=\"post\" action=\"/_azl/auth/passkey/remove\"><input type=\"hidden\" name=\"id\" value=\"{}\"><button class=\"small\">{}</button></form></li>", escaped(device), escaped(id), escaped(words.get("remove"))));
        }
        body.push_str(&format!(
            "</ul><div id=\"passkey\" data-to=\"/_azl/auth/account\"{}><label>{}<input id=\"device\" maxlength=\"40\"></label><button data-for=\"new\" class=\"quiet\">{}</button><p class=\"wrong\" role=\"alert\" hidden></p></div><script src=\"/_azl/auth/sign-in.js\"></script>",
            passkey_words(words),
            escaped(words.get("device-name")),
            escaped(words.get("add-passkey")),
        ));
    }
    body.push_str(&format!(
        "<form method=\"post\" action=\"/_azl/auth/sign-out\" class=\"second\"><button>{}</button><button class=\"quiet\" name=\"everywhere\" value=\"1\">{}</button></form>",
        escaped(words.get("sign-out")),
        escaped(words.get("sign-out-everywhere")),
    ));
    framed(words, site, 200, &body, now)
}

#[cfg(test)]
#[path = "page_test.rs"]
mod tests;
