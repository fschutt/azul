//! What `azproxy package <repo>` says: the report (`.azproxy/report.txt`, and its short form on the terminal), the migration list of
//! the SQL sites (`.azproxy/relay/migration.md`), and the modes (`.azproxy/relay/mode.toml`). No finding shows a secret's value.
//!
//! The names and the lines of the repository in a report are written by its authors, who can be strangers: a character that a terminal would
//! take for a command is shown as text ([`visible_lines`]).

use std::fmt::Write as _;

use azlin_sdt::text::{visible_line, visible_lines};

use super::{
    phpscan::Class,
    secrets::{Class as SecretClass, Finding},
    Outcome, SqlMode,
};

/// The counts of the SQL sites by class: literal, from a variable, the DB layer, builder, dynamic.
#[must_use]
pub fn site_counts(outcome: &Outcome) -> [usize; 5] {
    let mut counts = [0; 5];
    for (_, site) in &outcome.sites {
        let at = match site.class {
            Class::Literal { .. } => 0,
            Class::VarLiteral { .. } => 1,
            Class::PassThrough { .. } => 2,
            Class::Builder => 3,
            Class::Dynamic { .. } => 4,
        };
        counts[at] += 1;
    }
    counts
}

/// Where a finding is: `working tree`, or the commits of the history that added it and the branches and tags that still hold it.
#[must_use]
pub fn source_of(finding: &Finding) -> String {
    let Some(seen) = finding.seen.as_deref() else {
        return if finding.commit.is_some() { "history".to_string() } else { "working tree".to_string() };
    };
    let shown: Vec<&str> = seen.commits.iter().take(6).map(String::as_str).collect();
    let more = seen.commit_count.saturating_sub(shown.len());
    let added = format!("added in {}{}", shown.join(", "), if more > 0 { format!(" and {more} more") } else { String::new() });
    let held = if seen.refs.is_empty() { "no branch or tag holds it in its newest commit".to_string() } else { format!("still in {}", seen.refs.join(", ")) };
    let also = if seen.paths.len() > 1 { format!("; also as {}", seen.paths[1..].join(", ")) } else { String::new() };
    format!("history: {added}; {held}{also}")
}

/// The whole report.
#[must_use]
pub fn text(outcome: &Outcome) -> String {
    let mut out = String::new();
    let detection = &outcome.detection;
    let app = if detection.app_root.is_empty() { "the top folder".to_string() } else { format!("{}/", detection.app_root) };
    let _ = writeln!(out, "Detected: {} in {app}{}", detection.framework.name(), if detection.docroot.is_empty() { String::new() } else { format!(" (served folder {}/)", detection.docroot) });
    let counts = site_counts(outcome);
    let _ = writeln!(
        out,
        "PHP files: {}. SQL call sites: {} (written out {}, a variable given one string {}, the DB layer {}, a query builder {}, put together at run time {}).",
        detection.php_files.len(),
        outcome.sites.len(),
        counts[0],
        counts[1],
        counts[2],
        counts[3],
        counts[4]
    );
    let rewritable = counts[0] + counts[1];
    let needing = outcome.sites.len() - counts[2];
    if needing > 0 {
        let _ = writeln!(out, "Rewritten to handles at package time: {rewritable} of {needing} sites ({}%).", rewritable * 100 / needing);
    }
    let _ = writeln!(
        out,
        "Statements: {} (mode sql = \"{}\": {}).",
        outcome.planner.entries.len(),
        outcome.sql.word(),
        if outcome.sql == SqlMode::Handles { "the build calls them by handle" } else { "the build sends its SQL as it is; the statements are the proposal for the relay" }
    );
    if !outcome.refusals.is_empty() {
        let _ = writeln!(out, "\nRefused ({}); the build folder was not written:", outcome.refusals.len());
        for refusal in &outcome.refusals {
            let _ = writeln!(out, "  {}: {}\n    way out: {}", refusal.code, refusal.text, refusal.fix);
        }
    }
    if !outcome.secrets.is_empty() {
        let _ = writeln!(out, "\nSecrets (place and kind; the values are never shown):");
        for finding in &outcome.secrets {
            let class = match (finding.class, finding.acked(&outcome.secret_ok)) {
                (SecretClass::Live, false) => "LIVE   ",
                (SecretClass::Live, true) => "marked ",
                (SecretClass::Public, _) => "public ",
                (SecretClass::Listed, _) => "listed ",
            };
            let _ = writeln!(out, "  {class} {} {} ({})", visible_line(&finding.place()), finding.kind, visible_line(&source_of(finding)));
        }
    }
    if let Some(stats) = &outcome.history {
        let _ = writeln!(
            out,
            "\nHistory: {} commits, {} distinct blobs, {} read ({:.1} MiB), {} over the cap of a blob, {} refs checked, in {} ms.",
            stats.commits,
            stats.blobs,
            stats.blobs_read,
            stats.bytes_read as f64 / (1024.0 * 1024.0),
            stats.over_size,
            stats.refs_checked,
            outcome.history_millis
        );
        for note in &stats.notes {
            let _ = writeln!(out, "  {note}");
        }
    }
    if !outcome.cleanup.text.is_empty() {
        let _ = write!(out, "\n{}", outcome.cleanup.text);
        match &outcome.fix_script {
            Some(path) => {
                let _ = writeln!(out, "The same commands are in {} for review; azproxy runs none of them.", path.display());
            }
            None => {
                let _ = writeln!(out, "With --fix-history the same commands go into .azproxy/fix-history.sh for review.");
            }
        }
    }
    if !detection.facts.is_empty() {
        let _ = writeln!(out, "\nFacts:");
        for fact in &detection.facts {
            let _ = writeln!(out, "  {}: {}", fact.code, fact.text);
        }
    }
    old_php(&mut out, outcome);
    let rules = &outcome.rules;
    for line in &outcome.loud {
        let _ = writeln!(out, "\nOPEN: {line}.");
    }
    if let Some(first) = rules.passwords.first().filter(|_| !rules.require.is_empty()) {
        let _ = writeln!(
            out,
            "\nSign-in: {} asked for a password on the old server ({}). Only who has signed in gets it now, with a passkey (access in .azproxy/azproxy.json; another mode of azproxy access may stand there). The accounts of the old server do not come along. After the deploy: azproxy access invite --site HOST --network NAME",
            rules.require.join(", "),
            first.place
        );
        // Closed is the safe side, and the owner has to know it.
        for note in &rules.any_way_in {
            let _ = writeln!(out, "  {}: {} let some visitors in without the password. Everybody signs in there now.", note.place, note.text);
        }
    }
    let translated = rules.fronts.len() + rules.pages.len() + rules.redirects.len() + rules.cache.len() + rules.headers.len() + rules.deny.len() + rules.ini.len();
    if translated + rules.dropped.len() + rules.refused.len() > 0 {
        let _ = writeln!(out, "\n.htaccess: {translated} rules translated, {} dropped, {} not translated.", rules.dropped.len(), rules.refused.len());
        for note in &rules.dropped {
            let _ = writeln!(out, "  dropped {}: {}", note.place, note.text);
        }
        for note in &rules.refused {
            let _ = writeln!(out, "  NOT TRANSLATED {}: {}", note.place, note.text);
        }
    }
    if !outcome.planner.notes.is_empty() {
        let _ = writeln!(out, "\nSQL sites that were not taken:");
        for note in &outcome.planner.notes {
            let _ = writeln!(out, "  {} {}: {}", note.place, note.code, note.text);
        }
    }
    if !outcome.warnings.is_empty() {
        let _ = writeln!(out, "\nWarnings:");
        for warning in &outcome.warnings {
            let _ = writeln!(out, "  {warning}");
        }
    }
    visible_lines(&out)
}

/// What the build changed of old PHP, and the places to look at.
fn old_php(out: &mut String, outcome: &Outcome) {
    let old = &outcome.old_php;
    if !old.counts.is_empty() {
        let _ = writeln!(out, "\nOld PHP, changed in the build ({} files):", old.changed);
        for (what, count) in &old.counts {
            let _ = writeln!(out, "  {count} x {what}");
        }
    }
    if !old.facts.shims.is_empty() {
        let names: Vec<&str> = old.facts.shims.iter().map(String::as_str).collect();
        let _ = writeln!(out, "\nFunctions that PHP 8 does not have, and the build brings along: {}", names.join(", "));
    }
    if !old.review.counts.is_empty() {
        let _ = writeln!(out, "\nOld PHP, to look at (every place is in .azproxy/php-review.md):");
        for (kind, changed, _) in super::review::KINDS.iter().filter(|(kind, _, _)| old.review.counts.contains_key(kind)) {
            let places: Vec<String> = old.review.items.iter().filter(|item| item.kind == *kind).take(3).map(|item| format!("{}:{}", item.path, item.line)).collect();
            let _ = writeln!(out, "  {} x {kind}: {changed}. First: {}", old.review.counts[kind], places.join(", "));
        }
    }
}

/// `migration.md`: every SQL site, what was done, and what is offered for the ones that were not rewritten.
#[must_use]
pub fn migration(outcome: &Outcome) -> String {
    let mut out = String::from("# SQL call sites\n\nWritten by azproxy package. A site that is put together at run time cannot be checked by the relay until it is one\nstatement with ? marks. The offered text is the statement with a ? for each value; a {name} is a table or column name that comes\nfrom the code, which needs a list of the values it may take (one statement each).\n");
    for (place, site) in &outcome.sites {
        let _ = write!(out, "\n## {place} `{}`\n\n", site.call);
        match &site.class {
            Class::Literal { .. } | Class::VarLiteral { .. } => {
                let handle = site.sql.as_deref().and_then(|sql| {
                    let template = outcome.planner.template_of(sql)?;
                    outcome.planner.entries.iter().find(|entry| entry.template == template).map(|entry| entry.handle.clone())
                });
                match handle {
                    Some(handle) => {
                        let _ = writeln!(out, "Taken as statement az_{handle}{}.", if outcome.sql == SqlMode::Handles { ", rewritten in the build" } else { "" });
                    }
                    None => {
                        let _ = writeln!(out, "Written out, not taken (see the report).");
                    }
                }
            }
            Class::PassThrough { var } => {
                let _ = writeln!(out, "The DB layer: it sends ${var}, which its callers give. Nothing to change here.");
            }
            Class::Builder => {
                let _ = writeln!(out, "A query builder with a table name: the builder writes the SQL at run time. The relay needs its statements: run the site once in record mode (DESIGN 4.0) or list them.");
            }
            Class::Dynamic { reason, offer } => {
                let _ = writeln!(out, "Put together at run time: {reason}.");
                if let Some(offer) = offer {
                    let _ = writeln!(out, "\nOffered:\n\n```sql\n{}\n```\n", offer.text.trim());
                    if !offer.params.is_empty() {
                        let _ = writeln!(out, "Values, in order: {}", offer.params.join(", "));
                    }
                    if !offer.names.is_empty() {
                        let _ = writeln!(out, "Names from the code: {} (give the values they may take)", offer.names.join(", "));
                    }
                }
            }
        }
    }
    visible_lines(&out)
}

/// `mode.toml`: the modes of DESIGN 3A for this build.
#[must_use]
pub fn mode_toml(sql: SqlMode) -> String {
    format!(
        "# The modes of this build (DESIGN 3A). P1 writes the server mode; the browser and mixed modes come with the relay (P3).\n[mode]\nexecution = \"server\"\nsql = \"{}\"\nsql_encrypt = false\ncolumn_alias = false\n",
        sql.word()
    )
}
