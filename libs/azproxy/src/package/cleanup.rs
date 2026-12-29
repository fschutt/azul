//! The clean-up of the secrets that `azproxy package` found (owner, 2026-12-19): one block of commands per repository that can be
//! copied as it is, for the findings at hand only.
//!
//! 1. Rotate first, by kind, and the plain fact that a rewrite does not un-leak a secret that was pushed.
//! 2. The tree: the value goes to the secret file of the site on the proxy (from the standard input, never in an argument), the
//!    code reads it with `getenv`, a secret file leaves the index and goes into `.gitignore`, one commit.
//! 3. The history of every branch and tag, in a fresh mirror clone: `git filter-repo --replace-text` for values and
//!    `--invert-paths --path` for whole files when git-filter-repo is installed, else `git filter-branch --index-filter` with a
//!    script. The values go into a replace file of mode 0600 in a private folder of this computer; they are never printed.
//! 4. After it: the reflog and gc, the force push as a command (never run), and that every other clone must be cloned again.
//!
//! `--fix-history` writes the same commands into `.azproxy/fix-history.sh` for review. Nothing here runs any of them.
//!
//! A person copies these commands or runs the script, and the names in them were chosen by the authors of the repository. In a command a name
//! stands in single quotes ([`sh`]). In a comment a line end in a name would end the comment, and the rest of the name would be a command: there
//! it is written out ([`visible_line`]).

use std::path::{Path, PathBuf};

use azdrive_cli::tools::{exit::Failure, perm};
use azlin_sdt::text::visible_line;

use super::secrets::{Finding, Values};

/// What the clean-up is made from.
pub struct Input<'a> {
    pub repo: &'a Path,
    pub host: &'a str,
    /// The live findings of the site's own files that were not marked with `--secret-ok`.
    pub findings: &'a [&'a Finding],
    pub values: &'a Values,
    /// Whether `git-filter-repo` is on this computer.
    pub filter_repo: bool,
    /// A private folder (mode 0700) for the replace files.
    pub private_dir: &'a Path,
    /// The URL of `origin` without user info, and whether user info was taken out.
    pub remote: Option<(String, bool)>,
}

/// The commands, as text for the report and as a script for `--fix-history`, and the private files that were written.
#[derive(Debug, Default)]
pub struct Plan {
    pub text: String,
    pub script: String,
    pub files: Vec<PathBuf>,
}

/// A text in single quotes for `sh`.
#[must_use]
pub fn sh(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The name of the secret file for a kind.
#[must_use]
pub fn secret_name(kind: &str) -> String {
    match kind {
        "password" | "db-password" | "sql-password" => "DB_PASSWORD".to_string(),
        "stripe-secret-key" | "stripe-restricted-key" => "STRIPE_SECRET".to_string(),
        "stripe-webhook-secret" => "STRIPE_WEBHOOK_SECRET".to_string(),
        "laravel-app-key" => "APP_KEY".to_string(),
        "secret" => "APP_SECRET".to_string(),
        "token" => "API_TOKEN".to_string(),
        other => other.to_ascii_uppercase().replace('-', "_"),
    }
}

/// Where and how a kind of secret is rotated.
#[must_use]
pub fn rotation(kind: &str) -> &'static str {
    match kind {
        "stripe-secret-key" | "stripe-restricted-key" | "stripe-webhook-secret" => {
            "in the Stripe Dashboard, Developers > API keys (or Webhooks): roll the key; a test key opens the test account and is rotated the same way"
        }
        "aws-access-key-id" => "in AWS IAM, Security credentials of the user: make a new access key, then deactivate and delete this one",
        "github-token" => "on GitHub, Settings > Developer settings > tokens: delete it and make a new one",
        "gitlab-token" => "on GitLab, User settings > Access tokens: revoke it and make a new one",
        "azlin-deploy-key" => "with azproxy deploy-key revoke on the computer of the owner, and azproxy deploy-key create for a new one",
        "slack-token" => "in the Slack app settings, OAuth & Permissions: rotate the token",
        "anthropic-key" | "openai-key" | "sendgrid-key" | "google-api-key" => "in the console of the provider: delete the key and make a new one",
        "password" | "db-password" | "sql-password" => "in the database: ALTER USER 'USER'@'HOST' IDENTIFIED BY 'NEW PASSWORD'; (MySQL, MariaDB)",
        "laravel-app-key" => "with php artisan key:generate --show; sessions, remember-me cookies and values encrypted with the old key stop working",
        "private-key" | "private-key-encrypted" | "ssh-private-key-file" | "putty-key-file" | "keystore-file" => {
            "make a new key pair, and remove the old public key wherever it is trusted (authorized_keys, deploy keys of the forge; revoke a TLS certificate of it)"
        }
        "env-file" => "every value in the file: each one at the service that issued it",
        _ => "at the service that issued it: revoke it and make a new one",
    }
}

const REMOVED: &str = "***REMOVED***";

/// The patterns of a private key block for `--replace-text` (Python regular expressions). They are put together from pieces so this
/// source holds no key marker.
fn key_patterns() -> [String; 2] {
    let (begin, end, key) = (["-----", "BEGIN "].concat(), ["-----", "END "].concat(), ["PRIVATE", " KEY-----"].concat());
    [
        format!("regex:(?s){begin}(?:[A-Z0-9]+ )*{key}.*?{end}(?:[A-Z0-9]+ )*{key}==>{REMOVED}"),
        format!("regex:(?s){}-User-Key-File-[0-9]+:.*?Private-MAC: [0-9a-fA-F]+==>{REMOVED}", ["Pu", "TTY"].concat()),
    ]
}

/// One line of a `--replace-text` file for a literal value. A value that git-filter-repo would read as a rule is written as a
/// regular expression of its bytes.
fn replace_line(value: &[u8]) -> Vec<u8> {
    let rule_like = [&b"regex:"[..], b"glob:", b"literal:"].iter().any(|prefix| value.starts_with(prefix)) || value.windows(3).any(|window| window == b"==>");
    if !rule_like {
        let mut line = value.to_vec();
        line.extend_from_slice(format!("==>{REMOVED}\n").as_bytes());
        return line;
    }
    let mut line = b"regex:".to_vec();
    for &byte in value {
        if !byte.is_ascii_alphanumeric() && byte.is_ascii() {
            line.push(b'\\');
        }
        line.push(byte);
    }
    line.extend_from_slice(format!("==>{REMOVED}\n").as_bytes());
    line
}

/// The index filter for `git filter-branch` (the fallback without git-filter-repo): removes whole files, and replaces the values
/// (read from `values`, one per line) and private key blocks in the files that held them.
fn index_filter(remove: &[String], edit: &[String], values: &Path) -> String {
    let mut script = String::from("#!/bin/sh\n# Written by azproxy package: the index filter of the history rewrite (git filter-branch --index-filter).\nset -e\n");
    if !remove.is_empty() {
        let paths: Vec<String> = remove.iter().map(|path| sh(&format!(":(literal){path}"))).collect();
        script.push_str(&format!("git rm -r -q --cached --ignore-unmatch -- {}\n", paths.join(" ")));
    }
    if !edit.is_empty() {
        let (begin, end, key) = (["-----", "BEGIN "].concat(), ["-----", "END "].concat(), ["PRIVATE", " KEY-----"].concat());
        script.push_str(&format!("AZL_VALUES={}\nexport AZL_VALUES\n", sh(&values.display().to_string())));
        let paths: Vec<String> = edit.iter().map(|path| sh(path)).collect();
        script.push_str(&format!("for p in {}; do\n", paths.join(" ")));
        script.push_str("  entry=$(git ls-files -s -- \":(literal)$p\")\n  [ -n \"$entry\" ] || continue\n  mode=${entry%% *}; rest=${entry#* }; blob=${rest%% *}\n");
        script.push_str(&format!(
            "  new=$(git cat-file blob \"$blob\" | perl -0777 -pe 'BEGIN {{ local $/ = \"\\n\"; if (open(my $f, \"<\", $ENV{{AZL_VALUES}})) {{ @v = grep {{ length }} map {{ chomp; $_ }} <$f>; close $f }} }} for my $v (@v) {{ s/\\Q$v\\E/{REMOVED}/g }} s/{begin}(?:[A-Z0-9]+ )*{key}.*?{end}(?:[A-Z0-9]+ )*{key}/{REMOVED}/gs' | git hash-object -w --stdin)\n"
        ));
        script.push_str("  git update-index --cacheinfo \"$mode,$new,$p\"\ndone\n");
    }
    script
}

/// Builds the clean-up (see the module) and writes its private files.
///
/// # Errors
///
/// A failure (74) when a private file cannot be written.
pub fn plan(input: &Input<'_>) -> Result<Plan, Failure> {
    let mut plan = Plan::default();
    if input.findings.is_empty() {
        return Ok(plan);
    }
    let repo = input.repo.display().to_string();
    let tree: Vec<&Finding> = input.findings.iter().copied().filter(|finding| finding.commit.is_none()).collect();
    let past: Vec<&Finding> = input.findings.iter().copied().filter(|finding| finding.commit.is_some()).collect();
    let mut text = format!("Clean-up of {repo}: {} secrets that look live, {} of them in the history. Nothing here was run.\n", input.findings.len(), past.len());
    let mut script = format!("#!/bin/sh\n# Written by azproxy package for {}. Read it first: azproxy never runs it.\n# The steps that need a person (rotation, the edit of the code) are comments.\nset -eu\necho 'Read this file first, then delete this line and the next one.' >&2\nexit 1\n", visible_line(&repo));

    // 1. Rotate.
    text.push_str("\n1. Rotate first. Rewriting the history does not un-leak a secret that was pushed: whoever cloned, forked or fetched the\n   repository keeps the old value. Make a new one and revoke the old one:\n");
    let mut kinds: Vec<&str> = Vec::new();
    for finding in input.findings {
        if !kinds.contains(&finding.kind) {
            kinds.push(finding.kind);
        }
    }
    for kind in &kinds {
        let places: Vec<String> = input.findings.iter().filter(|finding| finding.kind == *kind).take(4).map(|finding| visible_line(&finding.place())).collect();
        let more = input.findings.iter().filter(|finding| finding.kind == *kind).count().saturating_sub(places.len());
        let line = format!("   - {kind} ({}{}): {}\n", places.join(", "), if more > 0 { format!(" and {more} more") } else { String::new() }, rotation(kind));
        text.push_str(&line);
        script.push_str(&format!("# rotate:{}", &line[4..]));
    }

    // 2. The tree.
    if !tree.is_empty() {
        text.push_str(&format!("\n2. Take it out of the tree, then commit:\n   cd {}\n", sh(&repo)));
        script.push_str(&format!("\n# 2. the tree\ncd {}\n", sh(&repo)));
        let mut names: Vec<String> = Vec::new();
        let mut edited: Vec<String> = Vec::new();
        let mut untracked: Vec<String> = Vec::new();
        for finding in &tree {
            if finding.whole_file() {
                if !untracked.contains(&finding.path) {
                    untracked.push(finding.path.clone());
                }
                continue;
            }
            let name = secret_name(finding.kind);
            let line = format!("   # {}:{} ({}): read it with getenv('{name}') instead of the value, or delete the line\n", visible_line(&finding.path), finding.line, finding.kind);
            text.push_str(&line);
            script.push_str(&format!("#{}", &line[4..]));
            if !names.contains(&name) {
                names.push(name);
            }
            if !edited.contains(&finding.path) {
                edited.push(finding.path.clone());
            }
        }
        for name in &names {
            let folder = format!("/var/lib/azproxy/secrets/{}", input.host);
            let inner = format!("umask 077; cat > {folder}/{name}");
            let remote = format!("sudo install -d -m 700 -o azproxy -g azproxy {folder} && sudo -u azproxy sh -c {}", sh(&inner));
            text.push_str(&format!("   # the new value of {name}, typed on the standard input (end with Ctrl-D), never in an argument:\n   ssh SERVER {}\n", sh(&remote)));
            script.push_str(&format!("# ssh SERVER {}\n", sh(&remote)));
        }
        for path in &untracked {
            let line = format!("   git rm --cached -q -- {} && printf '%s\\n' {} >> .gitignore\n", sh(path), sh(&format!("/{path}")));
            text.push_str(&line);
            script.push_str(&line[3..]);
        }
        let mut add: Vec<String> = edited.iter().map(|path| sh(path)).collect();
        if !untracked.is_empty() {
            add.push(".gitignore".to_string());
        }
        let commit = format!("   git add -- {}\n   git commit -q -m 'Move the secrets out of the repository'\n", add.join(" "));
        text.push_str(&commit);
        script.push_str(&commit.replace("\n   ", "\n").trim_start().to_string());
    }

    // 3. The history.
    if !past.is_empty() {
        let mirror = format!("{}.rewrite.git", repo.trim_end_matches('/'));
        let mut remove: Vec<String> = Vec::new();
        let mut edit: Vec<String> = Vec::new();
        let mut keys = false;
        for finding in &past {
            if finding.whole_file() {
                if !remove.contains(&finding.path) {
                    remove.push(finding.path.clone());
                }
                continue;
            }
            keys |= finding.kind.starts_with("private-key");
            let paths = finding.seen.as_ref().map_or_else(|| vec![finding.path.clone()], |seen| seen.paths.clone());
            for path in paths {
                if !edit.contains(&path) {
                    edit.push(path);
                }
            }
        }
        let wanted_places: Vec<String> = past.iter().map(|finding| format!("{}:{}", finding.path, finding.line)).collect();
        let wanted = |place: &str| wanted_places.iter().any(|known| known == place);
        let values: Vec<&[u8]> = input.values.lines(&wanted).collect();
        let step = format!("\n3. Rewrite the history of every branch and tag, in a fresh mirror clone (the checkout above stays as it is):\n   git clone -q --no-local --mirror {} {}\n   cd {}\n", sh(&repo), sh(&mirror), sh(&mirror));
        text.push_str(&step);
        script.push_str(&format!("\n# 3. the history\ngit clone -q --no-local --mirror {} {}\ncd {}\n", sh(&repo), sh(&mirror), sh(&mirror)));
        let command = if input.filter_repo {
            let mut command = String::from("git filter-repo");
            if !values.is_empty() || keys {
                let file = input.private_dir.join("replace-text.txt");
                let mut bytes = Vec::new();
                for value in &values {
                    bytes.extend(replace_line(value));
                }
                if keys {
                    for pattern in key_patterns() {
                        bytes.extend_from_slice(pattern.as_bytes());
                        bytes.push(b'\n');
                    }
                }
                perm::write_file(&file, &bytes, 0o600, true)?;
                command.push_str(&format!(" --replace-text {}", sh(&file.display().to_string())));
                plan.files.push(file);
            }
            if !remove.is_empty() {
                command.push_str(" --invert-paths");
                for path in &remove {
                    command.push_str(&format!(" --path {}", sh(path)));
                }
            }
            format!("{command}\n")
        } else {
            let values_file = input.private_dir.join("values.txt");
            if !values.is_empty() {
                let mut bytes = Vec::new();
                for value in &values {
                    bytes.extend_from_slice(value);
                    bytes.push(b'\n');
                }
                perm::write_file(&values_file, &bytes, 0o600, true)?;
                plan.files.push(values_file.clone());
            }
            let filter = input.private_dir.join("index-filter.sh");
            perm::write_file(&filter, index_filter(&remove, if values.is_empty() && !keys { &[] } else { edit.as_slice() }, &values_file).as_bytes(), 0o600, true)?;
            plan.files.push(filter.clone());
            format!(
                "FILTER_BRANCH_SQUELCH_WARNING=1 git filter-branch --force --index-filter {} --prune-empty --tag-name-filter cat -- --all\ngit for-each-ref --format='delete %(refname)' refs/original | git update-ref --stdin\n",
                sh(&format!("sh {}", sh(&filter.display().to_string())))
            )
        };
        for line in command.lines() {
            text.push_str(&format!("   {line}\n"));
        }
        script.push_str(&command);
        if !input.filter_repo {
            text.push_str("   # git-filter-repo is faster and safer: with it installed, package again for its command.\n");
        }
        if input.values.left_out > 0 {
            text.push_str(&format!("   # {} values were too long or had a line break for the replace file: remove those files with --invert-paths --path, or edit them\n", input.values.left_out));
        }

        // 4. After it.
        let url = input.remote.as_ref().map_or_else(|| "URL".to_string(), |(url, _)| visible_line(&sh(url)));
        let mut after = String::from("\n4. After the rewrite, in the same folder:\n   git reflog expire --expire=now --all && git gc -q --prune=now --aggressive\n");
        after.push_str("   # Every branch and tag above was rewritten. The push replaces them at the remote. That is your decision; azproxy never runs it:\n");
        after.push_str(&format!("   git push --force --all {url} && git push --force --tags {url}\n"));
        if input.remote.as_ref().is_some_and(|(_, stripped)| *stripped) {
            after.push_str("   # The URL of origin held a user name or token; it is left out above. That token is a secret too: rotate it.\n");
        } else if input.remote.is_none() {
            after.push_str("   # The repository has no remote origin: put the URL of the remote in place of URL.\n");
        }
        after.push_str("   # Every other clone and fork still holds the old commits: delete it and clone again (a pull would bring them back).\n");
        after.push_str("   # A forge keeps old commits reachable from pull requests and its caches: ask its support to purge them.\n");
        text.push_str(&after);
        script.push_str("\n# 4. after it\ngit reflog expire --expire=now --all && git gc -q --prune=now --aggressive\n");
        script.push_str(&format!("# the push is your decision:\n# git push --force --all {url} && git push --force --tags {url}\n"));
    }
    plan.text = text;
    plan.script = script;
    Ok(plan)
}

#[cfg(test)]
#[path = "cleanup_test.rs"]
mod tests;
