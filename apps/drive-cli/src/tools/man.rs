//! The manual page of `azdrive` in roff, written from the table of the commands, the table of
//! the exit codes and the table of the environment.

use super::{
    exit::TABLE,
    help::flag_head,
    spec::{
        all_commands, cloud_commands, cloud_flags, CommandSpec, FlagSpec, ENVIRONMENT,
        GLOBAL_FLAGS, GROUPS,
    },
};

/// Text as roff: a backslash, a hyphen, and a dot or quote at the start of a line are escaped.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::new();
    for line in text.split('\n') {
        let mut escaped = line.replace('\\', "\\\\").replace('-', "\\-");
        if escaped.starts_with('.') || escaped.starts_with('\'') {
            escaped.insert_str(0, "\\&");
        }
        out.push_str(&escaped);
        out.push('\n');
    }
    out.pop();
    out
}

fn paragraphs(text: &str) -> String {
    let mut out = String::new();
    for paragraph in text.split("\n\n") {
        out.push_str(".PP\n");
        out.push_str(&escape(&paragraph.split_whitespace().collect::<Vec<_>>().join(" ")));
        out.push('\n');
    }
    out
}

fn flag_entry(flag: &FlagSpec) -> String {
    format!(".TP\n.B {}\n{}\n", escape(flag_head(flag).trim_start()), escape(flag.help))
}

fn command_section(command: &CommandSpec) -> String {
    let mut out = format!(".SS {}\n", escape(command.name));
    out.push_str(&format!(".B azdrive {}\n", escape(command.usage)));
    out.push_str(&paragraphs(command.details));
    if !command.flags.is_empty() {
        out.push_str(".PP\nFlags:\n");
        for flag in command.flags {
            out.push_str(&flag_entry(flag));
        }
    }
    if !command.examples.is_empty() {
        out.push_str(".PP\nExamples:\n");
        for example in command.examples {
            out.push_str(&format!(".PP\n.RS\n.nf\n$ {}\n.fi\n.RE\n", escape(example)));
        }
    }
    out
}

// The title of the group of the cloud commands; there are none without the feature `cloud`.
#[cfg(feature = "cloud")]
use super::spec_cloud::TITLE as CLOUD_TITLE;
#[cfg(not(feature = "cloud"))]
static CLOUD_TITLE: &str = "";

/// The manual page.
#[must_use]
pub fn page() -> String {
    let mut out = String::from(".TH AZDRIVE 1 \"\" \"azdrive\" \"User Commands\"\n");
    out.push_str(".SH NAME\nazdrive \\- files, streams and backups for Azlin storage\n");
    out.push_str(".SH SYNOPSIS\n.B azdrive\n.I command\n[flags]\n");
    out.push_str(".SH DESCRIPTION\n");
    out.push_str(&paragraphs(
        "azdrive puts files and streams on an Azlin drive (or any S3 compatible bucket), reads them \
back, and runs backups of databases. It is made for scripts, cron jobs, containers and CI. Every \
command has stable exit codes and, with --json, output a program can read.\n\n\
Everything that leaves this computer is sealed to a PUBLIC key first. A computer that makes backups \
holds no key that can open them again. Reading needs the secret key, which stays with the owner.\n\n\
Messages are in English. The words after code are stable and are meant for programs.",
    ));
    out.push_str(".SH COMMANDS\n");
    for (title, names) in GROUPS {
        out.push_str(&format!(".SS {}\n", escape(title)));
        for name in *names {
            if let Some(command) = all_commands().find(|c| c.name == *name) {
                out.push_str(&format!(".TP\n.B {}\n{}\n", escape(command.name), escape(command.summary)));
            }
        }
    }
    if !cloud_commands().is_empty() {
        out.push_str(&format!(".SS {}\n", escape(CLOUD_TITLE)));
        for command in cloud_commands() {
            out.push_str(&format!(".TP\n.B {}\n{}\n", escape(command.name), escape(command.summary)));
        }
    }
    out.push_str(".SH FLAGS OF EVERY COMMAND\n");
    for flag in GLOBAL_FLAGS {
        out.push_str(&flag_entry(flag));
    }
    if !cloud_commands().is_empty() {
        out.push_str(".SH FLAGS OF EVERY AZDRIVE CLOUD COMMAND\n");
        for flag in cloud_flags() {
            out.push_str(&flag_entry(flag));
        }
    }
    out.push_str(".SH THE COMMANDS IN DETAIL\n");
    for command in all_commands() {
        out.push_str(&command_section(command));
    }
    out.push_str(".SH ENVIRONMENT\nA flag beats the environment, the environment beats the config file. No variable holds a secret.\n");
    for (name, meaning) in ENVIRONMENT {
        out.push_str(&format!(".TP\n.B {}\n{}\n", escape(name), escape(meaning)));
    }
    out.push_str(".SH EXIT STATUS\n");
    for (code, name, meaning) in &TABLE {
        out.push_str(&format!(".TP\n.B {code}\n{} \\- {}\n", escape(name), escape(meaning)));
    }
    out.push_str(".SH FILES\n");
    for (name, text) in [
        ("~/.config/azdrive/link.json", "The login: where the drive is and how to sign in. Mode 0600. The credential may be in a file of its own that the link names; that file is read again at every run."),
        ("~/.config/azdrive/recipient.pub", "The public key that backups and uploads are sealed to. It is no secret."),
        ("~/.config/azdrive/config", "Settings as AZDRIVE_KEY=value lines, for example AZDRIVE_PING_URL. Mode 0600 when it holds a secret."),
        ("~/.config/azdrive/jobs/NAME.job", "A saved backup, one argument per line. azdrive backup run NAME runs it. Not writable by others."),
        ("~/.local/state/azdrive/", "The status file of each backup set (status/SET.json) and the work folders of a run (tmp/), which are removed when the run ends."),
        ("/etc/azdrive/", "The same login, config and jobs for every user of the computer (azdrive login --system). The state goes to /var/lib/azdrive/."),
    ] {
        out.push_str(&format!(".TP\n.B {}\n{}\n", escape(name).trim_end(), escape(text).trim_end()));
    }
    out.push_str(".SH SECURITY\n");
    out.push_str(&paragraphs(
        "A token, a password or a key is never read from a flag and never written to a log. They are \
files, and a file that holds one must be mode 0600. A sealed backup can be read only with the secret \
key. A thief of the computer that made it can add objects with the credential, so give it a \
credential that cannot read or delete, and keep versions on the bucket.",
    ));
    out
}
