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


/// The flags the backup commands that make a backup share: where it goes, how long it is kept, what
/// runs around it, and where its status is written.
macro_rules! backup_flags {
    ($($extra:expr),* $(,)?) => {
        &[
            $($extra,)*
            FlagSpec {
                long: "set",
                short: None,
                value: Some("NAME"),
                help: "the name of the backup set (letters, digits, . _ -); default: the engine and the database",
            },
            FlagSpec {
                long: "folder",
                short: None,
                value: Some("DIR"),
                help: "the remote folder of all backups; default backups",
            },
            FlagSpec {
                long: "recipient",
                short: Some('r'),
                value: Some("FILE"),
                help: "the public key to seal to; default: the one of the login",
            },
            FlagSpec {
                long: "keep-last",
                short: None,
                value: Some("N"),
                help: "after the backup, keep the newest N backups of the set",
            },
            FlagSpec {
                long: "keep-daily",
                short: None,
                value: Some("N"),
                help: "keep the newest backup of each of the last N days",
            },
            FlagSpec {
                long: "keep-weekly",
                short: None,
                value: Some("N"),
                help: "keep the newest backup of each of the last N weeks",
            },
            FlagSpec {
                long: "keep-monthly",
                short: None,
                value: Some("N"),
                help: "keep the newest backup of each of the last N months",
            },
            FlagSpec {
                long: "keep-yearly",
                short: None,
                value: Some("N"),
                help: "keep the newest backup of each of the last N years",
            },
            FlagSpec {
                long: "pre",
                short: None,
                value: Some("COMMAND"),
                help: "run this shell command first; a failure stops the backup",
            },
            FlagSpec {
                long: "post",
                short: None,
                value: Some("COMMAND"),
                help: "run this shell command at the end, with AZDRIVE_BACKUP_STATUS (ok or failed) and AZDRIVE_BACKUP_KEY set",
            },
            FlagSpec {
                long: "prom-dir",
                short: None,
                value: Some("DIR"),
                help: "write a Prometheus textfile azdrive-<set>.prom here, for the node exporter",
            },
        ]
    };
}

/// The flags of the hook commands that say when and how a job runs.
macro_rules! hook_flags {
    ($($extra:expr),* $(,)?) => {
        &[
            $($extra,)*
            FlagSpec {
                long: "every",
                short: None,
                value: Some("hour|day|week|month"),
                help: "how often the job runs; default day",
            },
            FlagSpec {
                long: "at",
                short: None,
                value: Some("HH:MM"),
                help: "the time, in the local time of the computer; default 03:15. For --every hour the minute, like :15",
            },
            FlagSpec {
                long: "on",
                short: None,
                value: Some("DAY"),
                help: "the weekday (mon to sun) for --every week, the day of the month (1 to 28) for --every month",
            },
            FlagSpec {
                long: "scheduler",
                short: None,
                value: Some("systemd|cron|launchd"),
                help: "use this scheduler; default: launchd on macOS, else systemd if it is there, else cron",
            },
            FlagSpec {
                long: "system",
                short: None,
                value: None,
                help: "for the whole computer (needs root); the default for root",
            },
            FlagSpec {
                long: "user",
                short: None,
                value: None,
                help: "for the current user only; the default for everyone else",
            },
            FlagSpec {
                long: "run-as",
                short: None,
                value: Some("USER"),
                help: "system scope: the user the job runs as, for example postgres; default root",
            },
            FlagSpec {
                long: "exe",
                short: None,
                value: Some("PATH"),
                help: "the absolute path of azdrive that the scheduler calls; default: this program",
            },
        ]
    };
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
        name: "backup db",
        summary: "back up a database: postgres, mysql, mariadb, sqlite, mongodb, redis",
        usage: "backup db <engine> [<database>] [flags] [-- <flags of the dump tool>]",
        details: "Dumps a database with the tool of its engine and uploads the dump, sealed to the \
public key. The tools are started, never built in: pg_dump, mysqldump or mariadb-dump, sqlite3, \
mongodump and redis-cli. The dump streams straight into the upload. It is compressed and sealed on \
this computer. No plain dump is written to disk, except for sqlite and redis, whose tools write a \
file first.\n\n\
The object is named <folder>/<set>/<UTC time>.<kind>.azb. A tool that exits with an error leaves \
nothing behind and the command ends with code 10.\n\n\
This computer holds the PUBLIC key only. It can make backups and cannot read them. Restoring needs \
the secret key that azdrive keygen made.\n\n\
A password is never put on a command line. Give a file with --password-file (mode 0600), or use \
what the tool reads itself: .pgpass, my.cnf, a service file. For sqlite the database is the path \
of the file.",
        flags: backup_flags![
            FlagSpec {
                long: "host",
                short: None,
                value: Some("HOST"),
                help: "the host of the database server; default: what the tool uses",
            },
            FlagSpec {
                long: "port",
                short: None,
                value: Some("PORT"),
                help: "the port of the database server",
            },
            FlagSpec {
                long: "user",
                short: None,
                value: Some("USER"),
                help: "the user name for the database",
            },
            FlagSpec {
                long: "password-file",
                short: None,
                value: Some("FILE"),
                help: "a file with the password and nothing else (mode 0600)",
            },
            FlagSpec {
                long: "all",
                short: None,
                value: None,
                help: "every database of the server, not one",
            },
            FlagSpec {
                long: "method",
                short: None,
                value: Some("backup|dump"),
                help: "sqlite only: backup (a copy of the file, default) or dump (SQL text)",
            },
        ],
        examples: &[
            "azdrive backup db postgres shop --user shop --keep-daily 7 --keep-weekly 4",
            "azdrive backup db sqlite /var/lib/app/app.db --set app",
            "azdrive backup db mysql --all --password-file /etc/azdrive/mysql.pw",
        ],
    },
    CommandSpec {
        name: "backup command",
        summary: "back up what any command prints on standard output",
        usage: "backup command --set NAME [--kind WORD] [flags] -- <command> [args]",
        details: "Runs the command after -- and uploads what it prints on standard output, sealed \
to the public key. Use it for a tool this program does not know: etcdctl snapshot save -, \
clickhouse-backup, a tar of a folder. A command that exits with an error leaves nothing behind and \
the command ends with code 10.\n\n\
The command is started as it is, without a shell. Do not put a password in its arguments.",
        flags: backup_flags![FlagSpec {
            long: "kind",
            short: None,
            value: Some("WORD"),
            help: "what the bytes are: tar, sql, dump, ...; default raw",
        }],
        examples: &["azdrive backup command --set www --kind tar -- tar -C /srv/www -c ."],
    },
    CommandSpec {
        name: "backup list",
        summary: "list the backups of a set",
        usage: "backup list <set> [--folder DIR]",
        details: "Lists the backups of a set, newest first, with their size and time. A name that \
is not a backup name is not shown.",
        flags: &[FlagSpec {
            long: "folder",
            short: None,
            value: Some("DIR"),
            help: "the remote folder of all backups; default backups",
        }],
        examples: &["azdrive backup list postgres-shop", "azdrive backup list app --json"],
    },
    CommandSpec {
        name: "backup prune",
        summary: "remove old backups of a set by the keep rules",
        usage: "backup prune <set> [--keep-daily N ...] [--dry-run] [--folder DIR]",
        details: "Keeps the newest backups by the rules and removes the rest. At least one --keep \
rule is needed. The newest backup always stays. Only objects that are named like a backup and start \
with the backup magic are removed. A file that somebody else put in the folder stays.\n\n\
With --dry-run nothing is removed and the command says what it would remove.",
        flags: &[
            FlagSpec {
                long: "keep-last",
                short: None,
                value: Some("N"),
                help: "keep the newest N backups",
            },
            FlagSpec {
                long: "keep-daily",
                short: None,
                value: Some("N"),
                help: "keep the newest backup of each of the last N days",
            },
            FlagSpec {
                long: "keep-weekly",
                short: None,
                value: Some("N"),
                help: "keep the newest backup of each of the last N weeks",
            },
            FlagSpec {
                long: "keep-monthly",
                short: None,
                value: Some("N"),
                help: "keep the newest backup of each of the last N months",
            },
            FlagSpec {
                long: "keep-yearly",
                short: None,
                value: Some("N"),
                help: "keep the newest backup of each of the last N years",
            },
            FlagSpec {
                long: "dry-run",
                short: None,
                value: None,
                help: "remove nothing, say what would go",
            },
            FlagSpec {
                long: "folder",
                short: None,
                value: Some("DIR"),
                help: "the remote folder of all backups; default backups",
            },
        ],
        examples: &["azdrive backup prune postgres-shop --keep-daily 7 --keep-monthly 12 --dry-run"],
    },
    CommandSpec {
        name: "backup verify",
        summary: "read a backup to its end and check it",
        usage: "backup verify <set|object> [--secret-file FILE] [--folder DIR]",
        details: "Reads the backup, opens every chunk, and compares the size and the SHA-256 with \
the sealed trailer. It also checks that the time in the name is the time in the sealed record, \
which catches an old backup that was put under a new name. With a set name it takes the newest \
backup of the set.\n\n\
Opening needs the secret key, so run it on the computer that holds it. Nothing is written to disk.",
        flags: &[
            FlagSpec {
                long: "secret-file",
                short: None,
                value: Some("FILE"),
                help: "the secret key that opens the backup (a file written by azdrive keygen)",
            },
            FlagSpec {
                long: "folder",
                short: None,
                value: Some("DIR"),
                help: "the remote folder of all backups; default backups",
            },
        ],
        examples: &["azdrive backup verify postgres-shop --secret-file backups.key"],
    },
    CommandSpec {
        name: "restore db",
        summary: "put a database backup into a new database or file",
        usage: "restore db <engine> <backup> --to <name|path> [--secret-file FILE] [--overwrite-confirm NAME]",
        details: "Opens the backup with the owner's secret key and gives it to the restore tool of the \
engine: pg_restore for postgres, mysql for mysql and mariadb, sqlite3 for an SQL dump of sqlite. A \
sqlite file and a redis dump.rdb are written as files. <backup> is an object name ending in .azb, or \
a set name for its newest backup.\n\n\
The backup is read and checked first (every chunk opened, the SHA-256 compared). Nothing reaches a \
database from a backup that does not check out.\n\n\
Nothing is overwritten. A database or file that is there is refused with exit 73. To restore into it \
anyway, give its name in full: --overwrite-confirm NAME, the same text as --to. A dump of SQL goes \
into a new database or new file only. A database this command made is left as it is when the tool \
fails, and the message says so.\n\n\
Restoring needs the secret key, which belongs on the owner's computer, not on the backup host. A \
mysql dump of every database is restored with --one-database, so only the statements of the \
database named by --to are applied. The restore of mongodb is not in this version: read the backup \
with azdrive get BACKUP - --secret-file FILE and pipe it to mongorestore --archive.",
        flags: &[
            FlagSpec {
                long: "to",
                short: None,
                value: Some("NAME|PATH"),
                help: "where it goes: a new database (postgres, mysql), or the path of a new file (sqlite, redis)",
            },
            FlagSpec {
                long: "overwrite-confirm",
                short: None,
                value: Some("NAME"),
                help: "restore into a target that is there. Must be the --to text, typed in full",
            },
            FlagSpec {
                long: "secret-file",
                short: None,
                value: Some("FILE"),
                help: "the secret key that opens the backup (a file written by azdrive keygen)",
            },
            FlagSpec {
                long: "host",
                short: None,
                value: Some("HOST"),
                help: "the database server; default what the tool and its environment say",
            },
            FlagSpec {
                long: "port",
                short: None,
                value: Some("PORT"),
                help: "the port of the database server",
            },
            FlagSpec {
                long: "user",
                short: None,
                value: Some("USER"),
                help: "the database user",
            },
            FlagSpec {
                long: "password-file",
                short: None,
                value: Some("FILE"),
                help: "a file (mode 0600) with the password of the user; it is never an argument",
            },
            FlagSpec {
                long: "folder",
                short: None,
                value: Some("DIR"),
                help: "the remote folder of all backups; default backups",
            },
            FlagSpec {
                long: "dry-run",
                short: None,
                value: None,
                help: "print what would be started and change nothing",
            },
        ],
        examples: &[
            "azdrive restore db postgres postgres-shop --to shop_restored --secret-file backups.key",
            "azdrive restore db sqlite backups/app/20261209T031500Z.sqlite.azb --to /var/lib/app/app.db --secret-file backups.key",
            "azdrive restore db mysql mysql-shop --to shop --overwrite-confirm shop --secret-file backups.key",
        ],
    },
    CommandSpec {
        name: "backup detect",
        summary: "show the databases of this computer and the lines that back them up",
        usage: "backup detect [--scan DIR]",
        details: "Looks at what this computer has and changes nothing: the dump tools on the search \
path (pg_dump, mysqldump, mariadb-dump, sqlite3, mongodump, redis-cli), the running services of \
systemd, the containers of docker and podman that run a database image, and whether the default \
port of each engine answers on 127.0.0.1 (one connect, nothing sent). For each engine it prints the \
azdrive backup db line and the azdrive hook install line that would back it up. A word in capitals \
in a line is yours to replace.\n\n\
--scan DIR also looks at the first bytes of the files below DIR to find SQLite databases. It does not \
follow links and stops after 200000 files.",
        flags: &[FlagSpec {
            long: "scan",
            short: None,
            value: Some("DIR"),
            help: "also look for SQLite files below this folder",
        }],
        examples: &["azdrive backup detect", "azdrive backup detect --scan /var/lib --json"],
    },
    CommandSpec {
        name: "backup run",
        summary: "run a saved backup job",
        usage: "backup run <job>",
        details: "Runs the job file <config folder>/jobs/<job>.job. The file holds one argument \
per line, starting with backup db or backup command, for example the lines backup, db, postgres, \
shop. A line that starts with # is a comment. The file must not be writable by others, because it \
says what runs. This is what the scheduler entries of azdrive hook run.",
        flags: &[],
        examples: &["azdrive backup run postgres-shop"],
    },
    CommandSpec {
        name: "hook install",
        summary: "run a backup job on a schedule: a systemd timer, launchd or cron",
        usage: "hook install <job> [--every hour|day|week|month] [--at HH:MM] [--yes] [-- backup db ...]",
        details: "Puts azdrive backup run <job> on the scheduler of this computer. It uses launchd on a \
Mac (a property list of /Library/LaunchDaemons for the system, of ~/Library/LaunchAgents for a \
user), else systemd (a service and a timer) when it is there, else cron: a file of /etc/cron.d for \
the system, a marked block in the crontab of a user. Everything after -- is the backup and is saved as the job file; \
without it the job file must be there already.\n\n\
Nothing is changed without --yes. A dry run prints the files and the commands, and ends with the \
status the real run would end with, a refusal included.\n\n\
Everything it writes carries the marker azdrive-hook v1 job=NAME. A file or a crontab block \
without the marker belongs to somebody else and is never touched. Running it again changes \
nothing. azdrive hook uninstall takes it all away. Times are the local time of the computer. \
The job gets the PATH of the install, so the dump tools are found.\n\n\
The job runs from another folder than yours: files in the backup after -- take absolute paths. \
A user hook of systemd runs only while the user is logged in, unless root runs \
loginctl enable-linger USER.",
        flags: hook_flags![FlagSpec {
            long: "yes",
            short: None,
            value: None,
            help: "do it: write the files and run the commands. Without it only print them",
        }],
        examples: &[
            "azdrive hook install nightly --at 03:15 -- backup db postgres shop --keep-daily 7 --keep-weekly 4",
            "sudo azdrive hook install nightly --run-as postgres --yes -- backup db postgres shop",
            "azdrive hook install www --every week --on sun --user --yes -- backup command --set www -- tar -C /srv/www -c .",
        ],
    },
    CommandSpec {
        name: "hook status",
        summary: "show the installed hooks, their next run and the last backups",
        usage: "hook status [<job>]",
        details: "Lists the hooks that azdrive installed, for the whole computer and for the current \
user: the scheduler, the schedule, whether it is enabled, and for systemd the next and the last run. \
Below them the last run of each backup set from its status file. Nothing is changed and no root is \
needed.",
        flags: &[],
        examples: &["azdrive hook status", "azdrive hook status nightly --json"],
    },
    CommandSpec {
        name: "hook uninstall",
        summary: "take a hook off the scheduler and remove its files",
        usage: "hook uninstall <job> [--system|--user] [--keep-job] [--yes]",
        details: "Stops and removes what azdrive hook install made for the job: the timer and the \
service, the property list of launchd, the file of /etc/cron.d or the block of the crontab, and the \
job file. A file or block \
without the azdrive marker is left alone and said. Nothing is changed without --yes. A job that is \
not installed is not an error: the command says so and ends well.",
        flags: &[
            FlagSpec {
                long: "system",
                short: None,
                value: None,
                help: "the hook of the whole computer (needs root); the default for root",
            },
            FlagSpec {
                long: "user",
                short: None,
                value: None,
                help: "the hook of the current user; the default for everyone else",
            },
            FlagSpec {
                long: "keep-job",
                short: None,
                value: None,
                help: "leave the job file in place",
            },
            FlagSpec {
                long: "yes",
                short: None,
                value: None,
                help: "do it. Without it only print what would go",
            },
        ],
        examples: &["azdrive hook uninstall nightly", "sudo azdrive hook uninstall nightly --yes"],
    },
    CommandSpec {
        name: "hook print",
        summary: "print the files of a hook without looking at this computer",
        usage: "hook print <job> [--scheduler systemd|cron|launchd] [--user] [-- backup db ...]",
        details: "Prints the text azdrive hook install would write, for a computer you are not on or \
to keep in a configuration tool. It reads nothing of this computer, starts nothing and writes \
nothing. The scheduler is systemd unless --scheduler names another.\n\n\
With --kubernetes-cronjob, --compose-sidecar or --docker-run it prints a snippet for a container \
instead: the backup after -- runs inside the container, which holds azdrive and the dump tool of \
the database. The snippet mounts the login (link.json, the public key and the credentials file) \
read-only and never holds a secret itself. A compose sidecar runs every period, not at a time of \
day; for a time of day use --kubernetes-cronjob, or cron on the host with --docker-run.",
        flags: hook_flags![
            FlagSpec {
                long: "kubernetes-cronjob",
                short: None,
                value: None,
                help: "print a Kubernetes CronJob and the command that makes its Secret",
            },
            FlagSpec {
                long: "compose-sidecar",
                short: None,
                value: None,
                help: "print a Docker Compose service that runs the backup every period",
            },
            FlagSpec {
                long: "docker-run",
                short: None,
                value: None,
                help: "print a docker run line, for the cron of a host",
            },
            FlagSpec {
                long: "image",
                short: None,
                value: Some("IMAGE"),
                help: "the image of the container; default azdrive:latest",
            },
            FlagSpec {
                long: "secret-name",
                short: None,
                value: Some("NAME"),
                help: "the Kubernetes Secret that holds the login; default azdrive-login",
            },
        ],
        examples: &[
            "azdrive hook print nightly --scheduler cron -- backup db sqlite /var/lib/app/app.db",
            "azdrive hook print nightly --kubernetes-cronjob --image registry.example/pg-azdrive:16 -- backup db postgres shop --host db",
            "azdrive hook print nightly --compose-sidecar --every day -- backup db mysql shop --host db",
        ],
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
        details: "The same as azdrive <command> --help. azdrive help exit-codes lists the exit codes and azdrive help environment the environment variables. azdrive help markdown prints the whole reference as Markdown.",
        flags: &[],
        examples: &["azdrive help put", "azdrive help exit-codes"],
    },
];

/// The row of a command by its name (one or two words, joined by a space).
#[must_use]
pub fn find(name: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// The rows of `azdrive cloud <command>` of this build: none without the feature `cloud`. They are
/// rows of the same table, and the help, the completions, the man page and the reference write them.
/// The program that runs them is `crate::cloud`, not `super::run`.
#[must_use]
pub fn cloud_commands() -> &'static [CommandSpec] {
    #[cfg(feature = "cloud")]
    {
        super::spec_cloud::COMMANDS
    }
    #[cfg(not(feature = "cloud"))]
    {
        &[]
    }
}

/// The flags every `azdrive cloud` command takes: none without the feature `cloud`.
#[must_use]
pub fn cloud_flags() -> &'static [FlagSpec] {
    #[cfg(feature = "cloud")]
    {
        super::spec_cloud::FLAGS
    }
    #[cfg(not(feature = "cloud"))]
    {
        &[]
    }
}

/// Whether the row is one of `azdrive cloud <command>`.
#[must_use]
pub fn is_cloud(command: &CommandSpec) -> bool {
    command.name.starts_with("cloud ")
}

/// The flags every command of this row takes: the cloud commands have their own.
#[must_use]
pub fn globals_of(command: &CommandSpec) -> &'static [FlagSpec] {
    if is_cloud(command) {
        cloud_flags()
    } else {
        GLOBAL_FLAGS
    }
}

/// Every row of this build: the tools side, then the cloud commands.
pub fn all_commands() -> impl Iterator<Item = &'static CommandSpec> {
    COMMANDS.iter().chain(cloud_commands())
}

/// [`find`] among every row of this build.
#[must_use]
pub fn find_any(name: &str) -> Option<&'static CommandSpec> {
    all_commands().find(|command| command.name == name)
}

/// The first words of every row of this build: [`first_words`], then `cloud` when there are cloud rows.
#[must_use]
pub fn all_first_words() -> Vec<&'static str> {
    let mut words = first_words();
    if !cloud_commands().is_empty() {
        words.push("cloud");
    }
    words
}

/// The line that describes a first word in the completions: the summary of its first row, and for
/// `cloud` (which has no row of its own) what the commands are.
#[must_use]
pub fn summary_of_first_word(first: &str) -> &'static str {
    if first == "cloud" {
        return "the account and the files of your Azlin drive";
    }
    all_commands()
        .find(|command| command.name.split(' ').next() == Some(first))
        .map_or("", |command| command.summary)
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
    ("AZDRIVE_PING_URL", "a healthchecks.io style URL: /start, the URL itself and /fail are called around a backup. It is a secret: keep it in the config file (mode 0600)"),
    ("AZDRIVE_PROM_DIR", "write a Prometheus textfile for each backup set here, as --prom-dir"),
];

/// How the commands are grouped in the list of `azdrive --help`.
pub static GROUPS: &[(&str, &[&str])] = &[
    ("Files and streams", &["put", "get", "ls", "rm"]),
    (
        "Backups",
        &["backup db", "backup command", "backup list", "backup prune", "backup verify", "backup run", "backup detect", "restore db"],
    ),
    ("Schedules", &["hook install", "hook status", "hook uninstall", "hook print"]),
    ("Login and keys", &["login", "logout", "whoami", "keygen"]),
    ("Help", &["completions", "man", "help"]),
];
