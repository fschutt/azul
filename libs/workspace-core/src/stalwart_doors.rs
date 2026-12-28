//! What the web address of the mail server answers to the world: calendars, contacts and the set-up of mail programs. The administration and the
//! sign-in for programs answer on the server itself only.
//!
//! Stalwart serves everything on each of its web listeners: its administration is `/jmap` and `/api` with the secret of the administrator, the pages
//! `/admin`, `/account` and `/login`, and a sign-in for programs (OAuth) at which anybody registers a program (`/auth/register`; the hole
//! GHSA-qx64-f4gw-9jmj began there, and CVE-2026-81036 sent the code of a sign-in to an address of the attacker). Nothing of ours needs any of it from outside:
//! AzWorkspace and the copy to the drive ask on the loopback of the server over ssh, and AzMail and other mail programs use IMAP and SMTP with a
//! password. So the server answers 404 to all but the paths of the list, by the one rule it has for it: the expression `allowedEndpoints` of the singleton
//! `Http`. Port 80 answers the check of a certificate and nothing else: a password sent there could be read on the way.
//!
//! Seen on a real 1.4.0 (`scripts/ci/mail_stranger.py` asks it as a stranger): the rule never counts for a caller on the loopback of the server; other
//! spellings (`//admin`, `%61dmin`, `/dav/../api`) are 404 too. It counts after `Action/ReloadSettings`. The secret of the administrator still signs in to
//! IMAP and SMTP from outside, where there is nothing to administrate. A JMAP program has to use IMAP, and the pages for a browser open
//! through an ssh tunnel.
//!
//! As with the `postmaster` group, a server that was set up before gets the rule from the look and the apply of the Configure
//! step. A server whose owner has a rule of his own there is left alone.

/// The paths for mail programs, by their first part in lower case.
const FOR_PROGRAMS: &str =
    "contains(['.well-known', 'dav', 'mail', 'autodiscover', 'ews', 'microsoft-server-activesync', 'mapi', 'oab', 'robots.txt'], to_lowercase(split(path, '/')[1]))";

/// The rules in their order, each with its answer; everything else is [`REST`].
const RULES: [(&str, &str); 4] = [
    ("!is_tls && starts_with(path, '/.well-known/acme-challenge/')", "200"),
    ("!is_tls", REST),
    // they lead to the sign-in for programs and to JMAP, which are closed
    ("starts_with(path, '/.well-known/oauth') || starts_with(path, '/.well-known/openid') || starts_with(path, '/.well-known/jmap')", REST),
    (FOR_PROGRAMS, "200"),
];
const REST: &str = "404";

/// The line of the plan that sets the rules.
#[must_use]
pub(crate) fn plan_line() -> serde_json::Value {
    let rules: serde_json::Map<String, serde_json::Value> =
        RULES.iter().enumerate().map(|(at, (is, then))| (at.to_string(), serde_json::json!({ "if": is, "then": then }))).collect();
    serde_json::json!({
        "@type": "update", "object": "Http",
        "value": { "allowedEndpoints": { "match": rules, "else": REST } },
    })
}

/// The value of the setting on a server that has no rule at all, as the tool prints it without its spaces.
const NONE: &str = r#"{"match":{},"else":"200"}"#;

/// Every part asks for the rule as the tool prints it (seen on a real 1.4.0, running and in recovery mode). `OPEN=1`: the server
/// answered, and it has no rule at all. `OURS=1`: ours is stored.
///
/// Ours is known by the list of the paths, without its spaces.
const ASK: &str = r#"ENDPOINTS=$(cli get Http --json --fields allowedEndpoints 2>/dev/null | tr -d ' \n') || ENDPOINTS=''
OPEN=0; case "$ENDPOINTS" in *'"allowedEndpoints":{"match":{},"else":"200"}'*) OPEN=1 ;; esac
OURS=0; case "$ENDPOINTS" in *"'microsoft-server-activesync','mapi','oab','robots.txt'],to_lowercase(split(path,'/')[1]))"*) OURS=1 ;; esac
"#;

/// The look: a line of drift when the server answered and has no rule.
#[must_use]
pub(crate) fn look() -> String {
    format!("{ASK}if [ \"$OPEN\" = 1 ]; then echo 'AZ-DRIFT=doors:open'; DRIFT=$((DRIFT + 1)); fi\n")
}

/// The repair: the one line of the plan and the reload. It sets `REPAIRED=1` when it changed the server. The rule counts only after
/// the reload: when that fails, the rule that was just stored is taken out again, so that the next look still finds the server open.
/// A rule of ours that was stored before is loaded once more, for a repair that broke off between the two.
#[must_use]
pub(crate) fn repair() -> String {
    format!(
        "{ASK}if [ \"$OPEN\" = 1 ]; then\n\
         \x20 FILE=$(mktemp)\n\
         \x20 cat > \"$FILE\" <<'PLAN'\n{}\nPLAN\n\
         \x20 if ! cli apply --file \"$FILE\"; then rm -f \"$FILE\"; echo 'the administration could not be closed to the outside' >&2; exit 1; fi\n\
         \x20 rm -f \"$FILE\"\n\
         fi\n\
         if [ \"$OPEN\" = 1 ] || [ \"$OURS\" = 1 ]; then\n\
         \x20 if cli create Action/ReloadSettings --json '{{}}' >/dev/null; then REPAIRED=$((REPAIRED + OPEN))\n\
         \x20 else\n\
         \x20   if [ \"$OPEN\" = 1 ]; then cli update Http --json '{{\"allowedEndpoints\":{NONE}}}' >/dev/null 2>&1 || true; fi\n\
         \x20   echo 'the administration could not be closed to the outside' >&2; exit 1\n\
         \x20 fi\n\
         fi\n",
        plan_line()
    )
}

/// The rule of a server that is set up, or set up again while it does not run: only when the server says that it has none. A rule of
/// the owner stays. The server reads it when it starts after the set-up.
#[must_use]
pub(crate) fn first() -> String {
    format!(
        "{ASK}if [ \"$OPEN\" = 1 ]; then\n  cat > \"$TMP/doors.ndjson\" <<'PLAN'\n{}\nPLAN\n  cli apply --file \"$TMP/doors.ndjson\"\n\
         elif [ -z \"$ENDPOINTS\" ]; then echo 'the rules for the addresses of the server could not be read' >&2; exit 1; fi\n",
        plan_line()
    )
}

#[cfg(test)]
#[path = "stalwart_doors_test.rs"]
mod stalwart_doors_test;
