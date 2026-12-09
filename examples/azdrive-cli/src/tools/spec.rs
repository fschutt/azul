//! The table of the commands: the one place that says what `azdrive` can do. The help, the
//! completions for bash, zsh and fish, and the man page are all written from this table, so they
//! cannot say different things. A command that is not in the table does not exist.

/// One flag of a command.
#[derive(Debug)]
pub struct FlagSpec {
    /// The long name without the dashes: `json` is `--json`.
    pub long: &'static str,
    /// A one letter form, `-q`.
    pub short: Option<char>,
    /// The name of the value, or `None` for a flag that stands alone.
    pub value: Option<&'static str>,
    pub help: &'static str,
}

/// One command.
#[derive(Debug)]
pub struct CommandSpec {
    /// One or two words: `put`, `backup db`.
    pub name: &'static str,
    /// One line for the list of commands.
    pub summary: &'static str,
    /// The usage line after `azdrive `.
    pub usage: &'static str,
    /// What it does, in short sentences. Blank lines separate paragraphs.
    pub details: &'static str,
    pub flags: &'static [FlagSpec],
    /// Ready-to-run examples, one per entry.
    pub examples: &'static [&'static str],
}

/// The flags every command takes.
pub static GLOBAL_FLAGS: &[FlagSpec] = &[
    FlagSpec {
        long: "json",
        short: None,
        value: None,
        help: "print one JSON object (a list: JSON lines) on stdout and nothing else",
    },
    FlagSpec {
        long: "quiet",
        short: Some('q'),
        value: None,
        help: "print no summary line and no progress",
    },
    FlagSpec {
        long: "config",
        short: None,
        value: Some("FILE"),
        help: "read the settings from this file (AZDRIVE_KEY=value lines)",
    },
    FlagSpec {
        long: "link",
        short: None,
        value: Some("FILE"),
        help: "the link file: where the drive is and how to sign in",
    },
];

/// The `--help` flag, shown in every command's list.
pub static HELP: FlagSpec = FlagSpec {
    long: "help",
    short: Some('h'),
    value: None,
    help: "show this text",
};

/// Every command of the tools side. The mail server's two sides (`deliver`, `sync`) have their
/// own help.
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "put",
        summary: "upload a file, or standard input, sealed to the public key",
        usage: "put <path|-> <remote> [--plain] [--recipient FILE] [--compress none|deflate]",
        details: "Uploads a file, or what arrives on standard input when the path is -. \
The data is sealed on this computer to a PUBLIC key before it leaves. This computer holds no \
key that can open it again. The upload is streamed in parts, a part that fails is sent again, \
and an upload that does not finish leaves no object behind.\n\n\
A name that ends in / takes the file name of the path. An object name never starts with .azlin/ \
(the drive keeps its own files there). With --plain the bytes are stored as they are, for a bucket \
that is not meant to hold sealed data.",
        flags: &[
            FlagSpec {
                long: "plain",
                short: None,
                value: None,
                help: "store the bytes as they are, not sealed (no compression either)",
            },
            FlagSpec {
                long: "recipient",
                short: Some('r'),
                value: Some("FILE"),
                help: "the public key to seal to (a file written by azdrive keygen); default: the one of the login",
            },
            FlagSpec {
                long: "compress",
                short: None,
                value: Some("none|deflate"),
                help: "compress before sealing; default deflate",
            },
            FlagSpec {
                long: "kind",
                short: None,
                value: Some("WORD"),
                help: "what the bytes are, for the record inside the object; default raw",
            },
            FlagSpec {
                long: "create-only",
                short: None,
                value: None,
                help: "fail with code 12 if the object is there already",
            },
        ],
        examples: &[
            "pg_dump mydb | azdrive put - backups/mydb/$(date +%F).dump",
            "azdrive put report.pdf reports/",
            "tar -C /srv/www -c . | azdrive put - backups/www.tar --kind tar",
        ],
    },
    CommandSpec {
        name: "get",
        summary: "download an object to a file, or to standard output",
        usage: "get <remote> [<path|->] [--secret-file FILE] [--raw] [--force]",
        details: "Downloads an object. A sealed object is opened on this computer with the secret \
key and checked chunk by chunk. A cut, changed or reordered stream is refused with code 65 and no \
file is left behind. With - the data goes to standard output. The path is written under a \
temporary name and renamed when everything checked out.\n\n\
Without a path the file gets the last part of the object name in the current folder. An existing \
file is never replaced unless --force says so.",
        flags: &[
            FlagSpec {
                long: "secret-file",
                short: None,
                value: Some("FILE"),
                help: "the secret key that opens a sealed object (a file written by azdrive keygen)",
            },
            FlagSpec {
                long: "raw",
                short: None,
                value: None,
                help: "write the stored bytes as they are, do not open them",
            },
            FlagSpec {
                long: "force",
                short: None,
                value: None,
                help: "replace the file if it is there",
            },
        ],
        examples: &[
            "azdrive get backups/mydb/2026-12-09.dump --secret-file backups.key mydb.dump",
            "azdrive get backups/mydb/2026-12-09.dump - --secret-file backups.key | pg_restore -d mydb_copy",
        ],
    },
    CommandSpec {
        name: "ls",
        summary: "list objects under a prefix",
        usage: "ls [<prefix>] [--long] [--recursive]",
        details: "Lists the folders and objects directly under the prefix. With --recursive every \
object below it is listed. With --json every line is one JSON object.",
        flags: &[
            FlagSpec {
                long: "long",
                short: Some('l'),
                value: None,
                help: "show the size and the time of each object",
            },
            FlagSpec {
                long: "recursive",
                short: None,
                value: None,
                help: "list everything below the prefix, not one level",
            },
        ],
        examples: &["azdrive ls backups/ --long", "azdrive ls backups/mydb/ --json"],
    },
    CommandSpec {
        name: "rm",
        summary: "delete objects",
        usage: "rm <remote>... [--recursive --yes] [--force]",
        details: "Deletes the named objects. A name that ends in / or the flag --recursive deletes \
everything below it and needs --yes. An object that is not there ends with code 66 unless --force \
is given. Names that start with .azlin/ are refused.",
        flags: &[
            FlagSpec {
                long: "recursive",
                short: None,
                value: None,
                help: "delete everything below the name",
            },
            FlagSpec {
                long: "yes",
                short: None,
                value: None,
                help: "confirm a delete of a whole prefix",
            },
            FlagSpec {
                long: "force",
                short: None,
                value: None,
                help: "do not fail for an object that is not there",
            },
        ],
        examples: &["azdrive rm backups/mydb/20260101T031500Z.pgdump.azb", "azdrive rm backups/old/ --yes"],
    },
    CommandSpec {
        name: "login",
        summary: "store the login of this computer (no browser needed)",
        usage: "login --from-link FILE [--credentials FILE] [--recipient FILE] [--prefix P] [--system]",
        details: "Reads a link file (the one the Workspace app writes for a server, or one you \
made) and stores it for this computer with mode 0600. The credential stays in its own file. The \
public key to seal to is stored with it. The login is checked against the storage unless \
--no-check is given.\n\n\
Nothing secret is ever taken from a flag: the credential is a file, and the file must be mode \
0600. Without --system the files go to the folder of the current user, with --system to \
/etc/azdrive (root).",
        flags: &[
            FlagSpec {
                long: "from-link",
                short: None,
                value: Some("FILE"),
                help: "the link file to import (endpoint, bucket, credentials)",
            },
            FlagSpec {
                long: "credentials",
                short: None,
                value: Some("FILE"),
                help: "the credentials file; default: the one the link names",
            },
            FlagSpec {
                long: "recipient",
                short: Some('r'),
                value: Some("FILE"),
                help: "the public key file to seal to; default: the one in the link",
            },
            FlagSpec {
                long: "prefix",
                short: None,
                value: Some("PREFIX"),
                help: "put this in front of every remote name",
            },
            FlagSpec {
                long: "system",
                short: None,
                value: None,
                help: "store for every user of this computer (root)",
            },
            FlagSpec {
                long: "no-check",
                short: None,
                value: None,
                help: "do not ask the storage whether the login works",
            },
        ],
        examples: &["azdrive login --from-link ./drive.json --recipient ./backups.pub"],
    },
    CommandSpec {
        name: "logout",
        summary: "remove the login this tool stored",
        usage: "logout [--system]",
        details: "Removes the link file and the credentials file that azdrive login wrote. It \
removes nothing else.",
        flags: &[FlagSpec {
            long: "system",
            short: None,
            value: None,
            help: "remove the login of the whole computer",
        }],
        examples: &["azdrive logout"],
    },
    CommandSpec {
        name: "whoami",
        summary: "show the drive, the keys and when the credential ends",
        usage: "whoami",
        details: "Shows where the drive is, which public key backups are sealed to, whether a \
secret key is set for reading, and when the credential expires. It never shows a secret.",
        flags: &[],
        examples: &["azdrive whoami --json"],
    },
    CommandSpec {
        name: "keygen",
        summary: "make a key pair for sealed backups",
        usage: "keygen <name> [--dir DIR] [--force]",
        details: "Makes a hybrid key pair (X25519 and ML-KEM-1024) with the strongest suite of this \
version. It writes <name>.key (the SECRET key, mode 0600) and <name>.pub (the public key). Keep \
the secret key off the servers: it is the only way to read what they seal. Copy the public key to \
every machine that makes backups.\n\n\
An existing file is never replaced unless --force says so.",
        flags: &[
            FlagSpec {
                long: "dir",
                short: None,
                value: Some("DIR"),
                help: "where to write the two files; default: the current folder",
            },
            FlagSpec {
                long: "force",
                short: None,
                value: None,
                help: "replace the files if they are there",
            },
        ],
        examples: &["azdrive keygen backups"],
    },
    CommandSpec {
        name: "completions",
        summary: "print the completion script for a shell",
        usage: "completions bash|zsh|fish",
        details: "Prints a script for the shell. Put it where the shell reads completions, for \
example: azdrive completions bash > /etc/bash_completion.d/azdrive",
        flags: &[],
        examples: &["azdrive completions zsh > ~/.zfunc/_azdrive"],
    },
    CommandSpec {
        name: "man",
        summary: "print the manual page (roff)",
        usage: "man",
        details: "Prints the manual page in roff. It is written from the same table as --help, so \
the two say the same. Install it with: azdrive man > /usr/local/share/man/man1/azdrive.1",
        flags: &[],
        examples: &["azdrive man | man -l -"],
    },
    CommandSpec {
        name: "help",
        summary: "show the help of a command",
        usage: "help [<command>]",
        details: "The same as azdrive <command> --help. azdrive help exit-codes lists the exit codes.",
        flags: &[],
        examples: &["azdrive help put", "azdrive help exit-codes"],
    },
];

/// The row of a command by its name (one or two words, joined by a space).
#[must_use]
pub fn find(name: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// The words a user can type first, without repeats: `put`, `get`, `backup`, ...
#[must_use]
pub fn first_words() -> Vec<&'static str> {
    let mut words: Vec<&'static str> = Vec::new();
    for command in COMMANDS {
        let first = command.name.split(' ').next().unwrap_or(command.name);
        if !words.contains(&first) {
            words.push(first);
        }
    }
    words
}

/// The environment variables (and the same keys in a config file): the name and what it sets.
/// A flag beats the environment, the environment beats the config file. No variable holds a
/// secret: keys and credentials are files.
pub static ENVIRONMENT: &[(&str, &str)] = &[
    ("AZDRIVE_CONFIG", "the config file to read (AZDRIVE_KEY=value lines, mode 0600 if it holds a URL)"),
    ("AZDRIVE_CONFIG_DIR", "the folder of the login files; default ~/.config/azdrive, or /etc/azdrive with --system"),
    ("AZDRIVE_STATE_DIR", "where unfinished uploads and job records are kept; default ~/.local/state/azdrive"),
    ("AZDRIVE_LINK", "the link file: where the drive is and how to sign in"),
    ("AZDRIVE_RECIPIENT", "the public key file to seal to"),
    ("AZDRIVE_SECRET_FILE", "the secret key file that opens sealed objects (for get and restore)"),
    ("AZDRIVE_PREFIX", "put this in front of every remote name"),
    ("AZDRIVE_JSON", "1: print JSON, as --json"),
    ("AZDRIVE_QUIET", "1: print no summary and no progress, as --quiet"),
];

/// How the commands are grouped in the list of `azdrive --help`.
pub static GROUPS: &[(&str, &[&str])] = &[
    ("Files and streams", &["put", "get", "ls", "rm"]),
    ("Login and keys", &["login", "logout", "whoami", "keygen"]),
    ("Help", &["completions", "man", "help"]),
];
