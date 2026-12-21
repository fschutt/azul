//! The `postmaster` group on a server that was set up before the plan made it.
//!
//! The plan of the Configure step ([`crate::stalwart_plan::config_plan`]) makes a group `postmaster`,
//! so that the address the DMARC line names for the reports takes mail. A server that was set up
//! earlier has no such group, and the server answers every report to it with 550. The Configure
//! step of such a server is "done", so the look and the repair here sit in that branch of the
//! script:
//!
//! - the look prints `AZ-DRIFT=account:postmaster`,
//! - the apply puts the one line of the group on the running server and prints `AZ-STATE=changed`.
//!
//! Both ask the tool of the server for the accounts first. When the tool does not answer (exit
//! code not 0), nothing is said and nothing is changed: a failed question is no finding.

use crate::stalwart_plan::POSTMASTER;

/// The line of the plan that makes the group. `domain` is the id of the domain, or a reference to
/// it in the same plan (`#dom`).
#[must_use]
pub(crate) fn group_line(domain: &str) -> serde_json::Value {
    serde_json::json!({
        "@type": "upsert", "object": "Account", "matchOn": ["name", "domainId"],
        "value": { "grp-postmaster": { "@type": "Group", "name": POSTMASTER, "domainId": domain } },
    })
}

/// The question both parts ask: the addresses of the accounts, as the tool prints them (one JSON object
/// per line). `ACCOUNTS` is set when the tool answered. The group of another domain is not the one of this domain.
const ASK: &str = "ACCOUNTS=$(cli query Account --json --fields emailAddress 2>/dev/null) && ASKED=1 || ASKED=0\n\
                    HAS=0; if printf '%s\\n' \"$ACCOUNTS\" | grep -qF \"\\\"postmaster@$DOMAIN\\\"\"; then HAS=1; fi\n";

/// The look: a line of drift when the tool answered and the group is not in the answer.
#[must_use]
pub(crate) fn look() -> String {
    format!("    {ASK}    if [ \"$ASKED\" = 1 ] && [ \"$HAS\" = 0 ]; then echo 'AZ-DRIFT=account:{POSTMASTER}'; DRIFT=$((DRIFT + 1)); fi\n")
}

/// The repair: the one line of the group, with the id of the domain read from the server (only
/// letters and digits are taken for an id), applied to the running server. It ends the script
/// with `AZ-STATE=changed` when it made the group; when it did not, the script goes on.
#[must_use]
pub(crate) fn repair() -> String {
    let line = group_line("@ID@").to_string();
    let (head, tail) = line.split_once("@ID@").unwrap_or((&line, ""));
    format!(
        "  {ASK}  if [ \"$ASKED\" = 1 ] && [ \"$HAS\" = 0 ]; then\n\
         \x20   ID=$(cli query Domain --json --fields name 2>/dev/null | tr '{{}}' '\\n\\n' | grep -F \"\\\"$DOMAIN\\\"\" | sed -n 's/.*\"id\": *\"\\([a-z0-9]*\\)\".*/\\1/p' | head -n 1)\n\
         \x20   if [ -n \"$ID\" ]; then\n\
         \x20     FILE=$(mktemp)\n\
         \x20     printf '%s\\n' '{head}'\"$ID\"'{tail}' > \"$FILE\"\n\
         \x20     if cli apply --file \"$FILE\"; then rm -f \"$FILE\"; echo 'AZ-STATE=changed'; exit 0; fi\n\
         \x20     rm -f \"$FILE\"\n\
         \x20     echo 'the group {POSTMASTER} could not be made' >&2; exit 1\n\
         \x20   fi\n\
         \x20 fi\n"
    )
}

#[cfg(test)]
#[path = "stalwart_postmaster_repair_test.rs"]
mod stalwart_postmaster_repair_test;
