//! Programs cannot register themselves for the sign-in at the mail server.
//!
//! Stalwart takes a registration of an OAuth client from anybody at `/auth/register` (RFC 7591) and has no setting for it. The
//! hole GHSA-qx64-f4gw-9jmj began there. Nothing of ours registers: AzMail, the copy to the drive and AzWorkspace sign in with a
//! password, an app password or the administrator's secret, and the web interface and Outlook use none. So the server answers 404
//! at that address, by the one rule the server has for it: the expression `allowedEndpoints` of the singleton `Http`.
//!
//! Seen on a real 1.3.2: the rule holds for `/auth/register`, `/auth/register/` and what follows it; the other spellings
//! (`//auth/register`, `%72egister`, upper case) are no address of the server and answer 404 anyway. The rule counts after
//! `Action/ReloadSettings`, and never for a caller on the loopback of the server. A program that signs in by registering itself has
//! to use a password: the server's autoconfiguration names the password for every protocol.
//!
//! As with the `postmaster` group, a server that was set up before gets the rule from the look and the apply of the Configure
//! step. A server whose owner has a rule of his own there is left alone.

/// The rule: the path of a request that begins like this is not there.
const RULE: &str = "starts_with(path, '/auth/register')";

/// The line of the plan that sets the rule.
#[must_use]
pub(crate) fn plan_line() -> serde_json::Value {
    serde_json::json!({
        "@type": "update", "object": "Http",
        "value": { "allowedEndpoints": { "match": { "0": { "if": RULE, "then": "404" } }, "else": "200" } },
    })
}

/// The value of the setting on a server that has no rule at all, as the tool prints it without its spaces.
const NONE: &str = r#"{"match":{},"else":"200"}"#;

/// Every part asks for the rule as the tool prints it (seen on a real 1.3.2, running and in recovery mode). `OPEN=1`: the server
/// answered, and it has no rule at all. `OURS=1`: ours is stored.
const ASK: &str = r#"ENDPOINTS=$(cli get Http --json --fields allowedEndpoints 2>/dev/null | tr -d ' \n') || ENDPOINTS=''
OPEN=0; case "$ENDPOINTS" in *'"allowedEndpoints":{"match":{},"else":"200"}'*) OPEN=1 ;; esac
OURS=0; case "$ENDPOINTS" in *"starts_with(path,'/auth/register')"*) OURS=1 ;; esac
"#;

/// The look: a line of drift when the server answered and has no rule.
#[must_use]
pub(crate) fn look() -> String {
    format!("{ASK}if [ \"$OPEN\" = 1 ]; then echo 'AZ-DRIFT=register:open'; DRIFT=$((DRIFT + 1)); fi\n")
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
         \x20 if ! cli apply --file \"$FILE\"; then rm -f \"$FILE\"; echo 'the registration of programs could not be closed' >&2; exit 1; fi\n\
         \x20 rm -f \"$FILE\"\n\
         fi\n\
         if [ \"$OPEN\" = 1 ] || [ \"$OURS\" = 1 ]; then\n\
         \x20 if cli create Action/ReloadSettings --json '{{}}' >/dev/null; then REPAIRED=$((REPAIRED + OPEN))\n\
         \x20 else\n\
         \x20   if [ \"$OPEN\" = 1 ]; then cli update Http --json '{{\"allowedEndpoints\":{NONE}}}' >/dev/null 2>&1 || true; fi\n\
         \x20   echo 'the registration of programs could not be closed' >&2; exit 1\n\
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
        "{ASK}if [ \"$OPEN\" = 1 ]; then\n  cat > \"$TMP/register.ndjson\" <<'PLAN'\n{}\nPLAN\n  cli apply --file \"$TMP/register.ndjson\"\n\
         elif [ -z \"$ENDPOINTS\" ]; then echo 'the rules for the addresses of the server could not be read' >&2; exit 1; fi\n",
        plan_line()
    )
}

#[cfg(test)]
#[path = "stalwart_register_test.rs"]
mod stalwart_register_test;
