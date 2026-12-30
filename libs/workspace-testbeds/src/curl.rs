//! The `curl` of a computer as an HTTP client. Everything of a call goes through its standard input, so no list of arguments holds a password.

use std::time::Duration;

use azlin_run_program::{Cap, Env, Input, Output, Program, Run, Time, Zeroizing, NETWORK, SYSTEM};
use azul_storage::transport::{HttpCall, HttpReply, Transport};

/// A text as a value of a config file of curl.
#[must_use]
pub fn quoted(text: &str) -> Zeroizing<String> {
    let mut quoted = Zeroizing::new(String::with_capacity(2 * text.len() + 2));
    quoted.push('"');
    for letter in text.chars() {
        match letter {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            letter => quoted.push(letter),
        }
    }
    quoted.push('"');
    quoted
}

/// A copy that is wiped after its use.
#[must_use]
pub fn kept(bytes: &[u8]) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(bytes.to_vec())
}

/// The lines of a config file. The number of the answer comes behind its text, in a line of its own ([`split`]).
#[must_use]
pub fn config(lines: &[(&str, &str)]) -> Zeroizing<Vec<u8>> {
    let mut config = Zeroizing::new(Vec::new());
    for (name, value) in lines.iter().chain(&[("write-out", "\n%{http_code}")]) {
        for part in [name.as_bytes(), b" = ", quoted(value).as_bytes(), b"\n"] {
            config.extend_from_slice(part);
        }
    }
    config
}

/// The number of an answer, and its text.
///
/// # Errors
///
/// curl printed something else.
pub fn split(printed: &[u8]) -> Result<(u16, &[u8]), String> {
    let at = printed.iter().rposition(|byte| *byte == b'\n').ok_or("curl gave no status")?;
    let status = std::str::from_utf8(&printed[at + 1..]).ok().and_then(|text| text.trim().parse().ok()).ok_or("curl gave no status")?;
    Ok((status, &printed[..at]))
}

/// The `curl` of this computer, for `https` alone.
pub struct Curl;

impl Transport for Curl {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let budget = call.budget();
        let headers: Vec<String> = call.headers.iter().map(|(name, value)| format!("{name}: {value}")).collect();
        let (kind, body) = (format!("Content-Type: {}", call.content_type), std::str::from_utf8(&call.body).map_err(|_| "a body that is no text".to_string())?);
        let mut lines = vec![("url", call.url.as_str()), ("request", call.method.as_str())];
        lines.extend(headers.iter().map(|header| ("header", header.as_str())));
        if !body.is_empty() {
            lines.extend([("header", kind.as_str()), ("data-raw", body)]);
        }
        let (seconds, most) = (budget.overall.as_secs().max(1), usize::try_from(budget.max_answer).unwrap_or(usize::MAX));
        // the first argument: no settings of the person count
        let words = ["--disable", "--silent", "--show-error", "--location", "--proto", "=https", "--proto-redir", "=https", "--config", "-"].map(String::from);
        let limits = ["--max-time".to_string(), seconds.to_string(), "--max-filesize".to_string(), most.to_string()];
        let ran = Run::new(Program::on_path("curl"), words.into_iter().chain(limits), Env::ours(&[SYSTEM, NETWORK]), Time::AtMost(Duration::from_secs(seconds + 5)))
            .input(Input::Bytes(config(&lines)))
            // the status is behind the answer
            .out(Output::Kept(Cap::first(most.saturating_add(16))))
            .run()
            .map_err(|error| error.to_string())?;
        if !ran.went_well() {
            return Err(format!("curl {}: {}", ran.end, ran.err.text().trim()));
        }
        let (status, body) = split(ran.out.whole().map_err(|_| "the answer is too long")?)?;
        Ok(HttpReply { status, headers: Vec::new(), body: body.to_vec() })
    }
}

/// Asks a trial server from here, as a stranger on the network does, and answers the last number that it said. Its certificate is not looked at: the one of
/// a trial server comes from no authority.
fn as_stranger(words: &[&str], lines: &[(&str, &str)]) -> Result<u16, String> {
    let all: Vec<String> = ["--disable", "--silent", "--show-error", "--insecure", "--max-time", "60"].iter().chain(words).chain(&["--config", "-"]).map(|word| (*word).to_string()).collect();
    // the text of the answer is not asked for
    let lines: Vec<(&str, &str)> = lines.iter().copied().chain([("output", "/dev/null")]).collect();
    let ran = Run::new(Program::on_path("curl"), all, Env::ours(&[SYSTEM, NETWORK]), Time::AtMost(Duration::from_secs(65)))
        .input(Input::Bytes(config(&lines)))
        .out(Output::Kept(Cap::first(1 << 10)))
        .run()
        .map_err(|error| error.to_string())?;
    // a no of a mail server ends curl with an error, and the number is there all the same
    match split(ran.out.whole().map_err(|_| "the answer is too long")?)?.0 {
        0 => Err(format!("curl {}: {}", ran.end, ran.err.text().trim())),
        said => Ok(said),
    }
}

/// The number that a page of a trial server answers with. `signed`: a line `user` for curl, or nothing.
///
/// # Errors
///
/// Nobody answers there.
pub fn page(url: &str, signed: &[(&str, &str)]) -> Result<u16, String> {
    let lines: Vec<(&str, &str)> = [("url", url)].iter().chain(signed).copied().collect();
    as_stranger(&["--proto", "=http,https"], &lines)
}

/// Asks a trial server to send the letter in `file` on, over TLS and without a sign-in, and answers its last number.
///
/// # Errors
///
/// Nobody answers there, or it speaks no TLS.
pub fn send_on(url: &str, from: &str, to: &str, file: &str) -> Result<u16, String> {
    as_stranger(&["--proto", "=smtp,smtps", "--ssl-reqd"], &[("url", url), ("mail-from", from), ("mail-rcpt", to), ("upload-file", file)])
}

#[cfg(test)]
#[path = "curl_test.rs"]
mod curl_test;
