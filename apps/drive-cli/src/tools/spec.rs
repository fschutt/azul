//! The table of the commands: the one place that says what `azdrive` can do. The help, the
//! completions for bash, zsh and fish, and the man page are all written from this table, so they
//! say the same things. Every command of the program is a row of this table.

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
                help: "the name of the backup set (letters, digits, . _ -); default: this server, then the engine and the database, or dir and the name of the folder",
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
                help: "run this shell command after the backup, with AZDRIVE_BACKUP_STATUS (ok or failed) and AZDRIVE_BACKUP_KEY set; when it fails, the old backups all stay",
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
                help: "system scope: the user the job runs as, for example postgres; for root write root",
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
        help: "print one JSON object (a list: JSON lines) as the whole of stdout",
    },
    FlagSpec {
        long: "quiet",
        short: Some('q'),
        value: None,
        help: "print the result only, and leave out the summary line and the progress",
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
The data is sealed on this computer to a PUBLIC key before it leaves. This computer holds the \
public key, which seals; the secret key that opens the data stays with the owner. The upload is \
streamed in parts, a part that fails is sent again, and an upload that stops half way leaves the \
drive as it was.\n\n\
A name that ends in / takes the file name of the path. A name that starts with .azlin/ is refused \
(the drive keeps its own files there). With --plain the bytes are stored as they are, for a bucket \
that holds plain data.\n\n\
A pipe hides whether the program before it failed: an empty input is refused with code 10, and \
anything else is stored as it comes. For a dump use azdrive backup db or azdrive backup command, \
which start the program themselves and see how it ends.",
        flags: &[
            FlagSpec {
                long: "plain",
                short: None,
                value: None,
                help: "store the plain bytes as they are: sealing and compression are off",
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
            "azdrive put report.pdf reports/",
            "tar -C /srv/www -c . | azdrive put - backups/www.tar --kind tar",
        ],
    },
    CommandSpec {
        name: "get",
        summary: "download an object to a file, or to standard output",
        usage: "get <remote> [<path|->] [--secret-file FILE] [--raw] [--force]",
        details: "Downloads an object. A sealed object is opened on this computer with the secret \
key and checked chunk by chunk. A cut, changed or reordered stream is refused with code 65 and the \
partial file is removed. With - the data goes to standard output. The path is written under a \
temporary name and renamed when everything checked out.\n\n\
With a secret key (--secret-file or AZDRIVE_SECRET_FILE) get takes sealed objects only, because everybody who writes to \
the storage can put another object under the name. Any other object ends the command with code 65. --raw writes the \
object as it is stored.\n\n\
When the path is left out, the file is named by the last part of the object name and lands in the \
current folder. An existing file is replaced only with --force.",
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
                help: "write the stored bytes as they are (a sealed object stays sealed)",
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
                help: "list everything below the prefix, at every depth",
            },
        ],
        examples: &["azdrive ls backups/ --long", "azdrive ls backups/mydb/ --json"],
    },
    CommandSpec {
        name: "rm",
        summary: "delete objects",
        usage: "rm <remote>... [--recursive --yes] [--force]",
        details: "Deletes the named objects. A name that ends in / or the flag --recursive deletes \
everything below it and needs --yes. A missing object ends with code 66, and with --force the \
command goes on. Names that start with .azlin/ are refused.",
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
                help: "go on when an object is missing",
            },
        ],
        examples: &["azdrive rm backups/mydb/20260101T031500Z.pgdump.azb", "azdrive rm backups/old/ --yes"],
    },
    CommandSpec {
        name: "backup db",
        summary: "back up a database: postgres, mysql, mariadb, sqlite, mongodb, redis",
        usage: "backup db <engine> [<database>] [flags] [-- <flags of the dump tool>]",
        details: "Dumps a database with the tool of its engine and uploads the dump, sealed to the \
public key. The tools are started as separate programs: pg_dump, mysqldump or mariadb-dump, \
mongodump and redis-cli. azdrive reads a sqlite file itself. The dump streams straight into the upload, compressed and sealed \
on this computer. The copy of a sqlite file and the dump of redis are written to disk first, and that file is a plain \
dump on disk.\n\n\
The object is named <folder>/<set>/<UTC time>.<kind>.azb. A tool that exits with an error ends the \
command with code 10, and the upload is dropped.\n\n\
This computer holds the PUBLIC key only: it makes backups, and the secret key that azdrive keygen \
made opens them on another computer.\n\n\
A password stays off the command line: give a file with --password-file (mode 0600), or use \
what the tool reads itself: .pgpass, my.cnf, a service file. For sqlite the database is the path \
of the file.\n\n\
When --set is left out, the set has the name of this server, the engine and the database: \
web1-3f9a2c-postgres-shop. The digits are of an id that this server draws once and keeps in its state \
folder; each job that hook install makes for the system has one of its own. A server that has its \
backups in the older set postgres-shop goes on there. A second database that would get the same set there (another host, another folder) is refused with code 64: \
give it a --set of its own.\n\n\
The --keep rules count and remove the backups that this server made, also in a set that several \
servers share. Every other backup stays. A container that loses its state folder after each run lacks \
the means to tell its own backups: it goes on in the older set, keeps every backup, and says in each run \
what to add. azdrive backup status shows such a set. When azdrive finds damage in \
a sqlite file, the \
copy is stored, every older backup is kept, and the command ends with code 1. When the check of the copy leaves it open whether the database is whole, for example because the program of the database has a newer SQLite, the backup counts like any other, with a warning, and the newest backup that azdrive could check stays as well.",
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
                help: "a file that holds only the password (mode 0600)",
            },
            FlagSpec {
                long: "all",
                short: None,
                value: None,
                help: "every database of the server",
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
        name: "backup dir",
        summary: "back up a folder: new and changed files only, sealed to the public key",
        usage: "backup dir <path> [--exclude PATTERN ...] [flags]",
        details: "Backs up a folder with everything below it. Every backup is whole: restore dir makes the \
folder of that day from it. Only the content of new and changed files is uploaded, sealed on this \
computer to the public key. A symbolic link stays a link. The mode, the owner, the group and the time of each file and \
folder are kept, and a file with two names stays one file. Sockets, pipes and devices are left out.\n\n\
The objects are <folder>/<set>/<UTC time>.dir.azb for each backup, a list of the packs beside it \
(.refs), and the packs with the content in <folder>/<set>/data/. The backup counts from \
the moment its last object is stored. A run that stops half way goes on later after its last whole pack. The keep rules count each kind of backup in a set by itself. They and \
azdrive backup prune remove the packs that the last backup using them leaves behind, a week after they were made.\n\n\
A file that this user is refused to read is named, and the command ends with code 3: the backup of the \
rest is stored, the monitoring hears of a failure, and the keep rules wait for a whole backup. A file that changes while it \
is read is kept as it was read, and named. When something is moved or deleted during the run, the folder is looked at a second time, \
and what was moved is found under its new name. For a database use azdrive backup db: the files of a \
running database belong together in one moment.\n\n\
--exclude takes a pattern and can be given many times. '*.tmp' is for a name at any depth, '/cache' \
and 'var/log' are for a path from the folder, '**' stands for any folders, and a / at the end means \
folders only.\n\n\
What is on the drive already is known from an index in the state folder of this computer, and the names \
of the packs are asked from the drive in every run. With a credential that may only write, and when the index is gone, every \
file is uploaded again.",
        flags: backup_flags![
            FlagSpec {
                long: "exclude",
                short: None,
                value: Some("PATTERN"),
                help: "leave out the files and folders of this pattern; can be given many times",
            },
            FlagSpec {
                long: "one-file-system",
                short: None,
                value: None,
                help: "stay on the disk of the folder: a disk mounted below it is kept as an empty folder",
            },
            FlagSpec {
                long: "pack-mib",
                short: None,
                value: Some("N"),
                help: "the size of one pack in MiB, 1 to 4096; default 256. A stopped run goes on after its last whole pack",
            },
        ],
        examples: &[
            "azdrive backup dir /srv/www --keep-daily 7 --keep-weekly 4",
            "azdrive backup dir /home --set homes --exclude '.cache/' --exclude '*.tmp'",
            "sudo azdrive hook install www --run-as root --yes -- backup dir /srv/www --keep-daily 7",
        ],
    },
    CommandSpec {
        name: "backup command",
        summary: "back up what any command prints on standard output",
        usage: "backup command --set NAME [--kind WORD] [flags] -- <command> [args]",
        details: "Runs the command after -- and uploads what it prints on standard output, sealed \
to the public key. Use it for any other tool: etcdctl snapshot save -, clickhouse-backup. A command that exits with an error ends this command with code 10, and the upload is \
dropped.\n\n\
The command is started directly as a program, with the arguments as written. Keep a password out \
of its arguments.",
        flags: backup_flags![FlagSpec {
            long: "kind",
            short: None,
            value: Some("WORD"),
            help: "what the bytes are: tar, sql, dump, ...; default raw",
        }],
        examples: &["azdrive backup command --set www --kind tar -- tar -C /srv/www -c ."],
    },
    CommandSpec {
        name: "backup status",
        summary: "show every set: how many backups, how much space, the newest",
        usage: "backup status [--folder DIR]",
        details: "Shows a line for each set on the drive: the number of its backups, the space they take \
and the time of the newest. A set that only grows is marked: a container that loses its state folder \
after each run writes to it, and that container keeps every backup until it gets an id in AZDRIVE_SERVER.",
        flags: &[FlagSpec {
            long: "folder",
            short: None,
            value: Some("DIR"),
            help: "the remote folder of all backups; default backups",
        }],
        examples: &["azdrive backup status", "azdrive backup status --json"],
    },
    CommandSpec {
        name: "backup list",
        summary: "list the backups of a set",
        usage: "backup list <set> [--folder DIR]",
        details: "Lists the backups of a set, newest first, with their size and time. Only the names \
of backups are shown. The names of the sets: azdrive backup status.",
        flags: &[FlagSpec {
            long: "folder",
            short: None,
            value: Some("DIR"),
            help: "the remote folder of all backups; default backups",
        }],
        examples: &["azdrive backup list web1-3f9a2c-postgres-shop", "azdrive backup list app --json"],
    },
    CommandSpec {
        name: "backup prune",
        summary: "remove old backups of a set by the keep rules",
        usage: "backup prune <set> [--keep-daily N ...] [--all-servers] [--dry-run] [--folder DIR]",
        details: "Keeps the newest backups by the rules and removes the rest. At least one --keep \
rule is needed. The newest backup always stays, and so does the newest one that azdrive could check. Only objects that are named like a backup and start \
with the backup magic are removed. A file that somebody else put in the folder stays.\n\n\
The rules hold for the backups that this server made. With --all-servers they hold for every backup of \
the set, for those of each server and of each kind by itself: use it on the owner's computer, for \
servers that may only write. Backups of older versions lack the name of their server. They count as \
those of one more server, and --all-servers is the way to remove them.\n\n\
With --dry-run the command says what it would remove and leaves every object in place.",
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
                long: "all-servers",
                short: None,
                value: None,
                help: "the backups of every server, those of each by itself",
            },
            FlagSpec {
                long: "dry-run",
                short: None,
                value: None,
                help: "say what would go and leave every object in place",
            },
            FlagSpec {
                long: "folder",
                short: None,
                value: Some("DIR"),
                help: "the remote folder of all backups; default backups",
            },
        ],
        examples: &["azdrive backup prune app --keep-daily 7 --keep-monthly 12 --all-servers --dry-run"],
    },
    CommandSpec {
        name: "backup verify",
        summary: "read a backup to its end and check it",
        usage: "backup verify <set|object> [--restore-test] [--secret-file FILE] [--folder DIR]",
        details: "Reads the backup, opens every chunk, and compares the size and the SHA-256 with \
the sealed trailer. It also checks that the time in the name is the time in the sealed record, \
which catches an old backup that was put under a new name. With a set name it takes the newest \
backup of the set.\n\n\
For a backup of a folder every pack is read and every file is compared with its SHA-256. When files were unreadable at the time \
of the backup, they are named and the command ends with code 3.\n\n\
With --restore-test the backup really goes back, into a scratch copy that is counted and removed: for \
postgres, mysql, mariadb and mongodb into a new database azdrive_test_<time> on the server of --host \
and --user, for sqlite into a file, for redis into a server of its own on a socket, for a folder into \
a folder. The files and the redis server are in the state folder of this computer. Every table is read \
to its end. A backup that goes back empty is a failure too (code 65). When the check of a restored sqlite file leaves it open whether the file is whole, for example because its program brings a collation of its own, the test says so. It ends with code 0 when the rows can be counted, and the file can be damaged all the same.\n\n\
The SQL of a backup runs with the rights of the database user, so the test wants a user that reaches scratch databases only, and refuses \
one that reaches more: for postgres CREATE ROLE tester LOGIN CREATEDB, for mysql and mariadb GRANT ALL ON `azdrive\\_test\\_%`.* TO tester. \
--trust-backup lifts this. Events, views, foreign keys into other databases and statements for the whole server (its replication, \
its settings) are left out of the scratch copy of a mysql dump, and the command says how many.\n\n\
Opening needs the secret key, so run it on the computer that holds it.",
        flags: &[
            FlagSpec {
                long: "restore-test",
                short: None,
                value: None,
                help: "put the backup back into a scratch copy, count what came back, and remove the copy",
            },
            FlagSpec {
                long: "trust-backup",
                short: None,
                value: None,
                help: "restore test: run it as a user that reaches other databases too; the SQL in the backup then has all rights of that user",
            },
            FlagSpec {
                long: "host",
                short: None,
                value: Some("HOST"),
                help: "restore test: the database server; default what the tool and its environment say",
            },
            FlagSpec {
                long: "port",
                short: None,
                value: Some("PORT"),
                help: "restore test: the port of the database server",
            },
            FlagSpec {
                long: "user",
                short: None,
                value: Some("USER"),
                help: "restore test: the database user",
            },
            FlagSpec {
                long: "password-file",
                short: None,
                value: Some("FILE"),
                help: "restore test: a file (mode 0600) with the password of the user",
            },
            FlagSpec {
                long: "max-size",
                short: None,
                value: Some("GIB"),
                help: "restore test, a dump of sqlite: how large the restored database may become, in GiB; default 20 times the dump, at least 1",
            },
            FlagSpec {
                long: "max-minutes",
                short: None,
                value: Some("NUMBER"),
                help: "restore test of sqlite: how long SQLite may work on the dump and on the check of the new file; default 60 minutes and a second for each MiB",
            },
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
        examples: &[
            "azdrive backup verify web1-3f9a2c-postgres-shop --secret-file backups.key",
            "azdrive backup verify web1-3f9a2c-postgres-shop --restore-test --host 127.0.0.1 --user tester --password-file pg.pw --secret-file backups.key",
        ],
    },
    CommandSpec {
        name: "restore db",
        summary: "put a database backup into a new database or file",
        usage: "restore db <engine> <backup> --to <name|path> [--secret-file FILE] [--overwrite-confirm NAME] [--with-access-to-other-databases]",
        details: "Opens the backup with the owner's secret key and gives it to the restore tool of the \
engine: pg_restore for postgres, mysql for mysql and mariadb, mongorestore for mongodb. azdrive runs an SQL dump of sqlite itself, statement by statement, in the new file alone. A dump of sqlite has a limit on the size of the database and on the time (--max-size, --max-minutes), and a tenth of the free disk stays free: past that the restore stops with exit 10 and the half file is removed. A \
sqlite file and a redis dump.rdb are written as files. A sqlite file is checked before it gets its name: a damaged one is left as NAME.TIME.damaged, a file that was there stays, and the command stops with exit 65. When the check leaves it open whether the file is whole, the file takes the name if that is free. If a file is there, the restored one is left as NAME.TIME.unchecked, with exit 65 as well. When such a name is taken, the file gets a number behind it. <backup> is an object name ending in .azb, or \
a set name for its newest backup. When the newest one is a copy of a damaged database, or was made with its --pre and --post left out, the command stops \
with exit 65 and names it and the last good one: give the name of the one to take.\n\n\
The backup is read and checked first (every chunk opened, the SHA-256 compared). Only a backup that \
checks out reaches a database. The database gets it from a second read, which is compared with the first: when the storage \
gives something else this time, the restore stops with exit 65 before the first difference.\n\n\
An existing target stays as it is: a database or file that is there is refused with exit 73. To \
restore into it anyway, give its name in full: --overwrite-confirm NAME, the same text as --to. A dump of SQL goes \
into a new database or new file only. A log beside a sqlite target that holds something (-wal, -journal) is refused with 73 as well: \
stop the program and move the log away, or sqlite plays it into the restored file. A database this command made is left as it is when the tool \
fails, and the message says so.\n\n\
Restoring needs the secret key, which belongs on the owner's computer and stays off the backup \
host. From a mysql dump of several databases only the statements of the database named by --to are applied, and statements \
for the whole server (its replication, its settings) are left out. \
A collation of another server (utf8mb4_unicode_520_ci on TiDB, utf8mb4_0900_ai_ci on an older MariaDB) becomes the unicode_ci of its character set, \
and one line names it. \
The SQL of a dump runs with the rights of --user, and everyone who holds the public key can make a backup. So for postgres, mysql and mariadb \
the server is asked first what the user reaches, and a user that reaches other databases is refused (code 2). Enough is a user for \
the restored database alone. --with-access-to-other-databases restores as an administrator, for a backup from a computer you trust. A mongodb backup goes back with mongorestore, and mongosh \
answers whether the database is there; a backup of one database takes the name of --to, and from one \
of several databases the one with that name is taken.",
        flags: &[
            FlagSpec {
                long: "to",
                short: None,
                value: Some("NAME|PATH"),
                help: "where it goes: a new database (postgres, mysql, mongodb), or the path of a new file (sqlite, redis)",
            },
            FlagSpec {
                long: "overwrite-confirm",
                short: None,
                value: Some("NAME"),
                help: "restore into a target that is there. Must be the --to text, typed in full",
            },
            FlagSpec {
                long: "with-access-to-other-databases",
                short: None,
                value: None,
                help: "postgres, mysql, mariadb: restore as a user that reaches other databases too; the SQL in the backup can then change them",
            },
            FlagSpec {
                long: "max-size",
                short: None,
                value: Some("GIB"),
                help: "sqlite, a dump of SQL: how large the restored database may become, in GiB; default 20 times the dump, at least 1",
            },
            FlagSpec {
                long: "max-minutes",
                short: None,
                value: Some("NUMBER"),
                help: "sqlite: how long SQLite may work on the dump and on the check of the new file; default 60 minutes and a second for each MiB",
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
                help: "a file (mode 0600) with the password of the user (the password stays out of the arguments)",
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
                help: "print what would be started and leave everything as it is",
            },
        ],
        examples: &[
            "azdrive restore db postgres web1-3f9a2c-postgres-shop --to shop_restored --secret-file backups.key",
            "azdrive restore db sqlite backups/app/20261209T031500Z.sqlite.azb --to /var/lib/app/app.db --secret-file backups.key",
            "azdrive restore db mysql mysql-shop --to shop --overwrite-confirm shop --secret-file backups.key",
        ],
    },
    CommandSpec {
        name: "restore dir",
        summary: "make a folder again from a folder backup",
        usage: "restore dir <set|object> --to PATH [--at TIME] [--force] [--setuid] [--with-hooks] [--secret-file FILE]",
        details: "Makes the folder of a backup of azdrive backup dir. With the name of a set it takes the \
newest backup, and with --at the newest one made at or before that time. --to says where the folder goes. When it is missing, the command \
says where the folder was and stops: everyone who holds the public key can make a backup, so that path is yours to confirm.\n\n\
The folder is made beside the target under another name. Every file is compared with its SHA-256, and \
then the finished folder is renamed. A restore that fails (a damaged backup, a full disk) removes its \
own half and leaves the target as it was.\n\n\
A target that is there is refused with exit 73. With --force the old folder is renamed to \
<name>.before-<time> and stays beside the new one until you remove it.\n\n\
Links, modes and times come back. A link that leads out of the folder comes back as well, and the command names it: \
what is behind it lies outside of the backup. The owners and groups come back by their names when root restores; for every other user the \
files belong to that user, and the command says how many. A program loses its set-user-id and set-group-id bits, and keeps them with --setuid.\n\n\
The hooks and settings of a git repository can start programs, and so can a rebase or a cherry-pick that is under way. They come back beside the \
repository, as hooks.restored, config.restored, rebase-merge.restored and sequencer.restored, and the command names them. The repository works with a config \
that says only how its data is kept. Look at them (the commands of a rebase are in its git-rebase-todo) and give them their old names, or put them in place \
right away with --with-hooks.\n\n\
Restoring needs the secret key, which belongs on the owner's computer.",
        flags: &[
            FlagSpec {
                long: "at",
                short: None,
                value: Some("TIME"),
                help: "the newest backup made at or before this time, in UTC: 2026-12-21 (the end of the day) or 2026-12-21T14:30",
            },
            FlagSpec {
                long: "to",
                short: None,
                value: Some("PATH"),
                help: "the folder to make",
            },
            FlagSpec {
                long: "force",
                short: None,
                value: None,
                help: "take the place of a folder that is there; the old one is renamed and kept",
            },
            FlagSpec {
                long: "setuid",
                short: None,
                value: None,
                help: "keep the set-user-id and set-group-id bits of programs, for a backup you trust",
            },
            FlagSpec {
                long: "with-hooks",
                short: None,
                value: None,
                help: "put the hooks, the settings and the rebases under way of git repositories in place, for a backup you trust",
            },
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
            FlagSpec {
                long: "dry-run",
                short: None,
                value: None,
                help: "say which backup would go where, and leave everything as it is",
            },
        ],
        examples: &[
            "azdrive restore dir web1-3f9a2c-dir-www --to /srv/www-restored --secret-file backups.key",
            "azdrive restore dir web1-3f9a2c-dir-www --at 2026-12-20 --to /srv/www --force --secret-file backups.key",
        ],
    },
    CommandSpec {
        name: "backup detect",
        summary: "show the databases of this computer and the lines that back them up",
        usage: "backup detect [--scan DIR]",
        details: "Looks at what this computer has and leaves it as it is: the dump tools on the search \
path (pg_dump, mysqldump, mariadb-dump, mongodump, redis-cli), the running services of \
systemd, the containers of docker and podman that run a database image, and whether the default \
port of each engine answers on 127.0.0.1 (a connect only). For each engine it prints the \
azdrive backup db line and the azdrive hook install line that would back it up. A word in capitals \
in a line is yours to replace.\n\n\
--scan DIR also looks at the first bytes of the files below DIR to find SQLite databases. It skips \
links and stops after 200000 files.",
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
per line, starting with backup db, backup dir or backup command, for example the lines backup, db, postgres, \
shop. A line that starts with # is a comment. Only the owner may write the file, because it \
says what runs. This is what the scheduler entries of azdrive hook run.",
        flags: &[],
        examples: &["azdrive backup run nightly"],
    },
    CommandSpec {
        name: "hook install",
        summary: "run a backup job on a schedule: a systemd timer, launchd or cron",
        usage: "hook install <job> [--every hour|day|week|month] [--at HH:MM] [--yes] [-- backup db ...]",
        details: "Puts azdrive backup run <job> on the scheduler of this computer. It uses launchd on a \
Mac (a property list of /Library/LaunchDaemons for the system, of ~/Library/LaunchAgents for a \
user), else systemd (a service and a timer) when it is there, else cron: a file of /etc/cron.d for \
the system, a marked block in the crontab of a user. Everything after -- is the backup and is saved as the job file; \
when it is left out, the job file must be there already.\n\n\
Only --yes changes the computer. A dry run (the default) prints the files and the commands, and \
ends with the status the real run would end with, a refusal included.\n\n\
Everything it writes carries the marker azdrive-hook v1 job=NAME. A file or a crontab block \
that lacks the marker belongs to somebody else and stays as it is. Running it again leaves the \
files as they are. azdrive hook uninstall takes it all away. Times are the local time of the computer. \
The job gets the PATH of the install, so the dump tools are found.\n\n\
A job of the system names its user with --run-as; for root write --run-as root. Only root, or that user, may be able to \
change what the job starts: the program after -- has its full path, and it, each argument with a / in it (a web address aside) and every folder above \
them belong to root or to that user. In a job of root a text (sh -c) and a program that starts another one (env, sudo) are refused: \
put such a command into a script that belongs to root. The same holds for --pre and --post, and for the files of --config, --link and --recipient. Each run checks this \
again. When --pre or --post is refused, both are left out: the backup is made, the old ones all stay, and the run ends with code 1.\n\n\
The job runs from another folder than yours: files in the backup after -- take absolute paths. \
A user hook of systemd runs only while the user is logged in, unless root runs \
loginctl enable-linger USER.",
        flags: hook_flags![FlagSpec {
            long: "yes",
            short: None,
            value: None,
            help: "do it: write the files and run the commands (the default is to print them)",
        }],
        examples: &[
            "azdrive hook install nightly --at 03:15 -- backup db postgres shop --keep-daily 7 --keep-weekly 4",
            "sudo azdrive hook install nightly --run-as postgres --yes -- backup db postgres shop",
            "azdrive hook install www --every week --on sun --user --yes -- backup dir /srv/www --exclude '*.log'",
        ],
    },
    CommandSpec {
        name: "hook status",
        summary: "show the installed hooks, their next run and the last backups",
        usage: "hook status [<job>]",
        details: "Lists the hooks that azdrive installed, for the whole computer and for the current \
user: the scheduler, the schedule, whether it is enabled, and for systemd the next and the last run. \
Below them the last run of each backup set from its status file. It only reads, and a plain user \
may run it.",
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
that lacks the azdrive marker is left alone and said. Only --yes changes the computer. A job that \
is installed nowhere ends well, and the command says so.",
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
                help: "do it (the default is to print what would go)",
            },
        ],
        examples: &["azdrive hook uninstall nightly", "sudo azdrive hook uninstall nightly --yes"],
    },
    CommandSpec {
        name: "hook print",
        summary: "print the files of a hook from the arguments alone",
        usage: "hook print <job> [--scheduler systemd|cron|launchd] [--user] [-- backup db ...]",
        details: "Prints the text azdrive hook install would write, for another computer or to keep in \
a configuration tool. It works from the arguments alone and leaves this computer as it is. The \
scheduler is systemd, or the one --scheduler names.\n\n\
With --kubernetes-cronjob, --compose-sidecar or --docker-run it prints a snippet for a container \
instead: the backup after -- runs inside the container, which holds azdrive and the dump tool of \
the database. The snippet mounts the login (link.json, the public key and the credentials file) \
read-only, and the secrets stay in the mounted files. A compose sidecar runs every period; for a \
time of day use --kubernetes-cronjob, or cron on the host with --docker-run.",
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
            "azdrive hook print nightly --kubernetes-cronjob --image registry.example/pg-azdrive:16 -- backup db postgres shop --host db --set shop",
            "azdrive hook print nightly --compose-sidecar --every day -- backup db mysql shop --host db --set shop",
        ],
    },
    CommandSpec {
        name: "storage check",
        summary: "ask every server of a storage whether it is there",
        usage: "storage check <azlin://...>",
        details: "Asks the servers of the storage and names those that are silent. The line names one \
server and the root key of the storage; the command learns the others from it. It needs no login. \
Each server has to prove its key, so another computer at its address counts for nothing.\n\n\
A server that does not answer is asked again for some seconds, because one packet can get lost. \
When no server answers, this computer or its network may be the reason, and no server is named.\n\n\
An answer shows that a server is there. How it is, for example whether a disk is full, a server \
tells only its operator. The code is 0 when every server answers, and 75 otherwise.",
        flags: &[],
        examples: &["azdrive storage check 'azlin://203.0.113.7:12611/<key>?map=<root key>'"],
    },
    CommandSpec {
        name: "login",
        summary: "store the login of this computer from a link file",
        usage: "login --from-link FILE [--credentials FILE] [--recipient FILE] [--prefix P] [--system]",
        details: "Reads a link file (the one the Workspace app writes for a server, or one you \
made) and stores it for this computer with mode 0600. The credential stays in its own file. The \
public key to seal to is stored with it. The login is checked against the storage; --no-check \
skips the check.\n\n\
A secret comes from a file: the credential is a file, and the file must be mode 0600. The files \
go to the folder of the current user, or with --system to /etc/azdrive (root).",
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
                help: "skip the check of the login against the storage",
            },
        ],
        examples: &["azdrive login --from-link ./drive.json --recipient ./backups.pub"],
    },
    CommandSpec {
        name: "logout",
        summary: "remove the login this tool stored",
        usage: "logout [--system]",
        details: "Removes the link file and the credentials file that azdrive login wrote. Every other \
file stays.",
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
secret key is set for reading, and when the credential expires. It shows these facts and hides \
every secret.",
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
An existing file is replaced only with --force.",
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
/// A flag beats the environment, the environment beats the config file. Keys and credentials are
/// files, and a variable names the file.
pub static ENVIRONMENT: &[(&str, &str)] = &[
    ("AZDRIVE_CONFIG", "the config file to read (AZDRIVE_KEY=value lines, mode 0600 if it holds a URL)"),
    ("AZDRIVE_CONFIG_DIR", "the folder of the login files; default ~/.config/azdrive, or /etc/azdrive with --system"),
    ("AZDRIVE_STATE_DIR", "where unfinished uploads and job records are kept; default ~/.local/state/azdrive"),
    ("AZDRIVE_SERVER", "the id of this server, 8 to 64 letters, digits, . _ -: the keep rules remove the backups with this id. Default: a random id that stays in AZDRIVE_STATE_DIR; a container that loses its state folder after each run needs one here"),
    ("AZDRIVE_LINK", "the link file: where the drive is and how to sign in"),
    ("AZDRIVE_RECIPIENT", "the public key file to seal to"),
    ("AZDRIVE_SECRET_FILE", "the secret key file that opens sealed objects (for get and restore)"),
    ("AZDRIVE_PREFIX", "put this in front of every remote name"),
    ("AZDRIVE_FOLDER", "the folder of the backups (backups)"),
    ("AZDRIVE_JSON", "1: print JSON, as --json"),
    ("AZDRIVE_QUIET", "1: print the result only, as --quiet"),
    ("AZDRIVE_PING_URL", "a healthchecks.io style URL: /start, the URL itself and /fail are called around a backup. It is a secret: keep it in the config file (mode 0600)"),
    ("AZDRIVE_PROM_DIR", "write a Prometheus textfile for each backup set here, as --prom-dir"),
];

/// How the commands are grouped in the list of `azdrive --help`.
pub static GROUPS: &[(&str, &[&str])] = &[
    ("Files and streams", &["put", "get", "ls", "rm"]),
    (
        "Backups",
        &[
            "backup db", "backup dir", "backup command", "backup status", "backup list", "backup prune", "backup verify", "backup run", "backup detect", "restore db",
            "restore dir",
        ],
    ),
    ("Schedules", &["hook install", "hook status", "hook uninstall", "hook print"]),
    ("Storage", &["storage check"]),
    ("Login and keys", &["login", "logout", "whoami", "keygen"]),
    ("Help", &["completions", "man", "help"]),
];
