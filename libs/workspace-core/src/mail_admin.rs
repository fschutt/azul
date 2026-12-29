//! What every script asks and does before a password goes to the mail server on its own computer.
//!
//! The mail server is administered on `127.0.0.1:8080`. While it is stopped, for example during a restart, every account of the computer can
//! listen on that port and would get what is sent there. Each script therefore asks the kernel which user listens (`mail_server_listens`), and
//! sends a password only to the user `stalwart`. A server that stops between this question and the request is not covered: that is a moment of
//! some milliseconds.
//!
//! A password that the server makes gets its place in a plan here ([`place_of_password`]). The place is a field of the plan with the name
//! `secret`. Example: a member whose display name is `@@PASSWORD@@` keeps this name, and the new password does not appear in it.

use serde_json::Value;

use crate::{
    ssh::Output,
    stalwart_plan::{values, PASSWORD_PLACEHOLDER},
    words::Words,
};

/// The shell functions that ask who listens. A macro, so that [`CLI_FUNCTION`] can begin with the same text.
macro_rules! listens {
    () => {
        r#"listeners() {
  # listeners <own|all>: who listens for connections, as "<user number> <address>:<port>" in the numbers of the kernel: 8080 is 1F90, and 127.0.0.1 is
  # 0100007F. The kernel knows the user behind a socket. The name of a program proves less, because each program chooses its own
  OWN=$(id -u stalwart 2>/dev/null) || return 1
  cat /proc/net/tcp /proc/net/tcp6 2>/dev/null | awk -v own="$OWN" -v want="$1" '$4 == "0A" && (want == "all" || $8 == own) { print $8, $2 }'
}
admin_port() {
  # who gets what is sent to 127.0.0.1:8080: the mail server (own), somebody else (other), or nobody. A listener on exactly this address comes before
  # one on all addresses
  if ! A=$(listeners all) || [ -z "$A" ]; then echo unknown; return 0; fi
  echo "$A" | awk -v own="$(id -u stalwart)" '
    function note(kind) { seen[kind] = 1; if ($1 != own) foreign[kind] = 1 }
    $2 ~ /^(0000000000000000FFFF0000)?0100007F:1F90$/ { note("exact") }
    $2 ~ /^0+:1F90$/ { note("all") }
    END { kind = seen["exact"] ? "exact" : "all"; print (seen[kind] ? (foreign[kind] ? "other" : "own") : "nobody") }'
}
mail_server_listens() {
  # asked before each request with a password: true only when the mail server itself gets it
  case "$(admin_port)" in
    own) return 0 ;;
    other) echo 'AZ-ERROR=port-taken' >&2 ;;
    nobody) echo 'AZ-ERROR=mail-not-up' >&2 ;;
    *) echo 'AZ-ERROR=port-not-known' >&2 ;;
  esac
  return 1
}
"#
    };
}

/// The shell functions `listeners`, `admin_port` and `mail_server_listens`.
pub(crate) const LISTENS: &str = listens!();

/// The tool, run on the server with the administrator's password from its file (never from an argument). It runs only while the mail server
/// itself listens, and it asks no proxy: a computer can name one for all its programs in `/etc/environment`.
pub const CLI_FUNCTION: &str = concat!(
    listens!(),
    r#"cli() {
  mail_server_listens || return 1
  $SUDO sh -c 'unset http_proxy HTTP_PROXY all_proxy ALL_PROXY; . /etc/stalwart/cli.env && export STALWART_URL STALWART_USER STALWART_PASSWORD && exec /opt/stalwart/bin/stalwart-cli --no-color "$@"' cli "$@" </dev/null
}
"#
);

/// A shell function that writes `$PASSWORD` into a file in the place of a mark. The shell does it with its own words, because every user of a
/// server can read the arguments of a running program.
pub(crate) const PUT_PASSWORD: &str = r#"put_password() {
  # put_password <mark> <file>
  while IFS= read -r LINE; do
    case "$LINE" in *$1*) printf '%s%s%s\n' "${LINE%%$1*}" "$PASSWORD" "${LINE#*$1}" ;; *) printf '%s\n' "$LINE" ;; esac
  done < "$2" > "$2.new"
  mv "$2.new" "$2"
}
"#;

/// Why a script that asked `mail_server_listens` sent no password, or `otherwise` when it failed for another reason.
pub(crate) fn why(output: &Output, otherwise: impl FnOnce() -> Words) -> Words {
    match values(&output.stderr, "AZ-ERROR", 120).last().map_or("", |code| code.trim()) {
        "port-taken" => Words::new("azworkspace-mail-admin-port"),
        "port-not-known" => Words::new("azworkspace-mail-admin-unknown"),
        "mail-not-up" => Words::new("azworkspace-mail-admin-nobody"),
        _ => otherwise(),
    }
}

/// The line of a file for `curl -K` that signs in with this name and password.
pub(crate) fn curl_login(user: &str, password: &str) -> String {
    let quoted = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r");
    format!("user = \"{}:{}\"", quoted(user), quoted(password))
}

/// Where a plan takes the password that the server makes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// The plan takes none.
    Nowhere,
    /// In one field. `text` is the plan, one object per line, with `mark` in this field; the mark stands nowhere else in it.
    Once { text: String, mark: String },
    /// In several fields, so it is not clear whose password it is.
    Several,
}

/// Looks for the field with [`PASSWORD_PLACEHOLDER`]. Only a field counts whose name is `secret`, or whose path ends with it
/// (`credentials/0/secret`).
pub(crate) fn place_of_password(plan: &[Value]) -> Place {
    let with = |mark: &str| {
        let mut plan = plan.to_vec();
        let found: usize = plan.iter_mut().map(|value| put(value, mark)).sum();
        (found, plan.iter().map(|value| format!("{value}\n")).collect::<String>())
    };
    let (found, rest) = with("");
    match found {
        0 => Place::Nowhere,
        1 => {
            let mut mark = PASSWORD_PLACEHOLDER.to_string();
            let mut number = 0u32;
            while rest.contains(&mark) {
                number += 1;
                mark = format!("@@PASSWORD-{number}@@");
            }
            Place::Once { text: with(&mark).1, mark }
        }
        _ => Place::Several,
    }
}

/// Puts `mark` into every field for a password that the server makes, and says how many there are.
fn put(value: &mut Value, mark: &str) -> usize {
    match value {
        Value::Object(fields) => fields
            .iter_mut()
            .map(|(name, field)| {
                if is_place(name, field) {
                    *field = mark.into();
                    1
                } else {
                    put(field, mark)
                }
            })
            .sum(),
        Value::Array(items) => items.iter_mut().map(|item| put(item, mark)).sum(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => 0,
    }
}

fn is_place(name: &str, field: &Value) -> bool {
    (name == "secret" || name.ends_with("/secret")) && field.as_str() == Some(PASSWORD_PLACEHOLDER)
}

#[cfg(test)]
#[path = "mail_admin_test.rs"]
pub(crate) mod mail_admin_test;
