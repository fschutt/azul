//! The help text, made from the same table the arguments are read against, so the two never disagree.
//! The numbers in it are printed from the limits themselves.

use crate::{
    args::{Command, Flag},
    limits::Limits,
};

const ROOT_FLAG: Flag = Flag { name: "root", value: Some("DIR"), help: "the state folder of the proxy (default /var/lib/azproxy)" };
const CONFIG_FLAG: Flag = Flag { name: "config", value: Some("FILE"), help: "the settings file (default /etc/azproxy/azproxy.conf; the built-in settings when it is not there)" };
const LIMIT_FLAG: Flag = Flag { name: "limit", value: Some("NAME=VALUE"), help: "raise or lower a cap for this run (see: azproxy help limits); can be given more than once" };

static INSTALL_FLAGS: [Flag; 7] = [
    Flag { name: "ssh", value: Some("USER@HOST[:PORT]"), help: "the server to install on (required)" },
    Flag { name: "key", value: Some("FILE"), help: "the private key that signs in to the server (required)" },
    Flag { name: "name", value: Some("NAME"), help: "what to call this proxy on this computer (default: the host)" },
    Flag { name: "binary", value: Some("FILE"), help: "the program for the server (default: azproxy-<triple> beside this program)" },
    Flag { name: "port", value: Some("N"), help: "the port the proxy listens on (default 8080); rewrites the settings" },
    Flag { name: "bind", value: Some("ADDRESS"), help: "the address it listens on: 127.0.0.1 (the default) or ::1, this computer only, until HTTPS exists; rewrites the settings" },
    Flag { name: "host-key", value: Some("SHA256:..."), help: "the fingerprint of the server's host key as your provider shows it; asked on the terminal when it is not given" },
];

static CONNECT_FLAGS: [Flag; 4] = [
    Flag { name: "proxy", value: Some("NAME"), help: "the proxy to connect (made by install)" },
    Flag { name: "root", value: Some("DIR"), help: "connect a proxy that runs on this computer, in this state folder, instead; run as the user the proxy runs as" },
    Flag { name: "pin-owner", value: None, help: "only take files signed by the owner key of this computer" },
    Flag { name: "publisher", value: Some("HEX"), help: "only take files signed by this public key (64 hexadecimal digits)" },
];

static PACKAGE_FLAGS: [Flag; 6] = [
    Flag { name: "proxy", value: Some("NAME"), help: "the proxy the file is for (made by install); the file is sealed to its key (required)" },
    Flag { name: "out", value: Some("FILE"), help: "the .sdt file to write; it is replaced when it is there (required)" },
    Flag { name: "version", value: Some("N"), help: "the version of this build (default: the time now in seconds; every build of a page needs a higher one)" },
    Flag { name: "name", value: Some("TEXT"), help: "the name of the page (default: the name of the folder)" },
    Flag { name: "allow", value: Some("PATH"), help: "a path that looks like a secret (.env, *.pem, id_*, .git/) and goes into the page on purpose, as /PATH; can be given more than once" },
    LIMIT_FLAG,
];

static SERVE_FLAGS: [Flag; 5] = [
    CONFIG_FLAG,
    ROOT_FLAG,
    Flag { name: "bind", value: Some("ADDRESS"), help: "listen on this address, whatever the settings say (127.0.0.1 or ::1: this computer only)" },
    Flag { name: "port", value: Some("N"), help: "listen on this port, whatever the settings say" },
    LIMIT_FLAG,
];

static SYNC_FLAGS: [Flag; 3] = [CONFIG_FLAG, ROOT_FLAG, LIMIT_FLAG];

static STATUS_FLAGS: [Flag; 3] = [Flag { name: "proxy", value: Some("NAME"), help: "ask the proxy installed on a server (over ssh) instead of this computer" }, CONFIG_FLAG, ROOT_FLAG];

static ROOT_ONLY: [Flag; 1] = [ROOT_FLAG];

static PROBE_FLAGS: [Flag; 3] = [
    Flag { name: "port", value: Some("N"), help: "the port to ask (required)" },
    Flag { name: "host", value: Some("ADDRESS"), help: "the address to ask (default 127.0.0.1)" },
    Flag { name: "path", value: Some("PATH"), help: "the path to ask for (default /)" },
];


/// Every command, in the order the help prints them.
pub static COMMANDS: [Command; 12] = [
    Command {
        name: "install",
        summary: "put azproxy on a server over ssh and start it, or bring it to this version",
        usage: "install --ssh USER@HOST[:PORT] --key FILE [--name NAME] [--binary FILE] [--port N] [--bind ADDRESS] [--host-key SHA256:...]",
        details: "Runs in four steps: connect (the host key is confirmed first and checked on every later run), copy the program to a private folder, install it (the user azproxy, its folders, the program, the key of the proxy, a systemd service), check that the service is active and answers.\n\nIt can be run again and again. What is as wanted is left alone; a program that changed is replaced and the service restarted; the settings are kept unless --port or --bind is given. The user needs root, or sudo without a password.\n\nThe program for the server is a static Linux binary: build it with --no-default-features and a musl target (the error says the exact command when it is not found).",
        flags: &INSTALL_FLAGS,
        positionals: 0,
        examples: &["azproxy install --ssh root@pages.example.org --key ~/.ssh/id_ed25519 --name pages --binary target/x86_64-unknown-linux-musl/release/azproxy"],
    },
    Command {
        name: "connect",
        summary: "tie a proxy to a place: one object of a drive",
        usage: "connect PLACE-FILE (--proxy NAME | --root DIR) [--pin-owner] [--publisher HEX]",
        details: "The place file is text:\n\n  azproxy-place 1\n  link /home/me/.config/azdrive/drive.json\n  object pages/site.sdt\n  follow latest\n\n`link` is the drive link file of AzDrive and azdrive (a `folder /path` stands in for a drive that is a folder on the server). `follow latest` is the one rule this version has: the proxy takes the newest file at `object` that it can verify. A line `publisher HEX` makes the proxy refuse a file signed by any other key.\n\nThe link and its credentials are read on this computer and sent over ssh with the place; nothing secret is in an argument list. Credentials that end (a 12-hour key) end the proxy's reading too: connect again to renew them.\n\nThe proxy looks at once and says what it found: a version is live, the place has no file yet, or the file was refused and why.",
        flags: &CONNECT_FLAGS,
        positionals: 1,
        examples: &["azproxy connect my-place.txt --proxy pages"],
    },
    Command {
        name: "package",
        summary: "make the .sdt file of a folder for a proxy",
        usage: "package FOLDER --proxy NAME --out FILE [--version N] [--name TEXT] [--allow PATH] [--limit NAME=VALUE]",
        details: "Reads every file under FOLDER (links are refused; .DS_Store is left out) and writes one file: sealed to the key of the proxy, so only it reads it, sealed to your own key, so you can read it back, and signed by your key. The first time it makes your key (a file in the folder of azproxy on this computer) and the id of the page; both stay the same for every later build. A file that looks like a secret (.env, *.pem, id_*, .git/) is refused unless it is named with --allow. Put the file where the proxy follows it, in the place you connected: the proxy takes it at its next look when its version is higher than the live one.",
        flags: &PACKAGE_FLAGS,
        positionals: 1,
        examples: &["azproxy package ./site --proxy pages --out ./drive/pages/site.sdt"],
    },
    Command {
        name: "serve",
        summary: "run the proxy: answer requests and follow the place (what the service runs)",
        usage: "serve [--config FILE] [--root DIR] [--bind ADDRESS] [--port N] [--limit NAME=VALUE]",
        details: "Answers GET, HEAD and OPTIONS for the files of the newest verified version, over plain HTTP: put a TLS front in front of it. It decodes each version once, runs no code, and keeps the old version answering until the new one is verified. It looks at the place every poll-seconds and re-reads the place file and the key each time, so connect needs no restart.\n\nA file that is refused (not for this key, not signed by the publisher, an older version, another site, damaged) is a line in `azproxy status`, never a crash.",
        flags: &SERVE_FLAGS,
        positionals: 0,
        examples: &["azproxy serve --root ./state --port 8080 --bind 127.0.0.1"],
    },
    Command {
        name: "sync",
        summary: "look at the place once and say what was found",
        usage: "sync [--config FILE] [--root DIR] [--limit NAME=VALUE]",
        details: "One look, as serve makes it, then the result as a line. Run it as the user the proxy runs as. Exit status: 0 when a version is live or the place has no file yet, 2 when the file was refused, 75 when the place could not be reached.",
        flags: &SYNC_FLAGS,
        positionals: 0,
        examples: &["sudo -u azproxy azproxy sync"],
    },
    Command {
        name: "status",
        summary: "what the proxy is doing now",
        usage: "status [--proxy NAME | --root DIR] [--config FILE]",
        details: "Prints the state of the proxy: where it listens, what it follows, whether a version is live, and the note of the last look. It prints no key and no credential. With --proxy it asks the proxy installed on a server, over ssh.",
        flags: &STATUS_FLAGS,
        positionals: 0,
        examples: &["azproxy status --proxy pages"],
    },
    Command { name: "list", summary: "the proxies installed from this computer", usage: "list", details: "One line for each proxy: its name, its login, its address and what it follows.", flags: &[], positionals: 0, examples: &[] },
    Command { name: "keygen", summary: "make the key of the proxy when there is none, and print its public half", usage: "keygen [--root DIR]", details: "Prints BRIDGE_PUBLIC=<64 hexadecimal digits>, the key a page is sealed to, and AZ-STATE=changed or unchanged. The secret half stays in bridge.key (mode 0600) and is never printed. install runs this; you rarely do.", flags: &ROOT_ONLY, positionals: 0, examples: &[] },
    Command { name: "print-unit", summary: "print the systemd unit of the service", usage: "print-unit [--root DIR]", details: "The unit install writes: its own user, no new privileges, a read-only disk except the state folder, the one capability to bind a low port.", flags: &ROOT_ONLY, positionals: 0, examples: &[] },
    Command { name: "probe", summary: "ask a server for a path and print the HTTP status", usage: "probe --port N [--host ADDRESS] [--path PATH]", details: "Prints AZ-HTTP=<status>. Exit status 75 when nothing answers. install uses it to check the service.", flags: &PROBE_FLAGS, positionals: 0, examples: &["azproxy probe --port 8080"] },
    Command { name: "help", summary: "this text, or the text of one command", usage: "help [COMMAND | limits]", details: "`azproxy help limits` prints every cap and how to change it.", flags: &[], positionals: 1, examples: &[] },
    Command { name: "version", summary: "print the version", usage: "version", details: "Prints `azproxy VERSION`.", flags: &[], positionals: 0, examples: &[] },
];

/// The command of a name.
#[must_use]
pub fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// What this version leaves out.
pub static LEFT_OUT: &str = "Not in this version:\n  HTTPS and certificates (it listens on 127.0.0.1 or ::1 only; use a TLS front)\n  range requests and compressed bodies (gzip and br files of a container are refused)\n  more than one manifest page (about 4,000 files at most)\n  any rule but `follow latest` (no pinned root, no share link)\n  a drive link that renews its credentials (connect again to renew)\n  more than one place for a proxy\n  Windows servers";

/// The text of `azproxy help`.
#[must_use]
pub fn overview() -> String {
    let mut text = format!("azproxy {}: serves the newest verified .sdt file of a drive as static pages\n\nUsage: azproxy COMMAND [OPTIONS]\n\nCommands:\n", env!("CARGO_PKG_VERSION"));
    for command in &COMMANDS {
        text.push_str(&format!("  {:<10} {}\n", command.name, command.summary));
    }
    text.push_str("\nThe first run, in this order:\n  azproxy install --ssh USER@HOST --key FILE\n  azproxy package FOLDER --proxy NAME --out FILE\n  azproxy connect PLACE-FILE --proxy NAME\n\n");
    text.push_str(LEFT_OUT);
    text.push_str("\n\nRun: azproxy help COMMAND   (azproxy help limits for the caps)\n");
    text
}

/// The text of `azproxy help COMMAND`.
#[must_use]
pub fn command_help(command: &Command) -> String {
    let mut text = format!("azproxy {}\n\n{}\n\n{}\n", command.usage, command.summary, command.details);
    if !command.flags.is_empty() {
        text.push_str("\nOptions:\n");
        for flag in command.flags {
            let left = flag.value.map_or_else(|| format!("--{}", flag.name), |value| format!("--{} {value}", flag.name));
            text.push_str(&format!("  {left:<30} {}\n", flag.help));
        }
    }
    if !command.examples.is_empty() {
        text.push_str("\nExamples:\n");
        for example in command.examples {
            text.push_str(&format!("  {example}\n"));
        }
    }
    text
}

/// The text of `azproxy help limits`: every cap, its value now, its range, and how to change it.
#[must_use]
pub fn limits_help() -> String {
    format!("Caps. A number over its cap is refused with a sentence that names the setting; nothing crashes. Change one for a run with --limit NAME=VALUE (serve and sync).\n\n  name                         now   range               what it caps\n{}\nThe container caps take digits, or digits with k, m or g.\n", Limits::default().describe())
}

#[cfg(test)]
#[path = "help_test.rs"]
mod tests;
