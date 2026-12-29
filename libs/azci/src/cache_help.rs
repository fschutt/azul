//! The commands of `azci cache` as a table: the name, one sentence, the flags with what each does, and examples that run as they stand.
//! `azci cache --help` and `azci cache COMMAND --help` print from it, and the arguments of every command are checked against it before the
//! command runs, so the help and what a command accepts cannot differ. A flag that was a command of its own is named in
//! [`RETIRED`], and the error that a run with the old flag gives names the new command.

/// One flag: `value` names what follows it (`""` for a switch).
pub struct Flag {
    pub name: &'static str,
    pub value: &'static str,
    pub text: &'static str,
}

const fn flag(name: &'static str, value: &'static str, text: &'static str) -> Flag {
    Flag { name, value, text }
}

pub struct Command {
    pub name: &'static str,
    pub sentence: &'static str,
    /// What follows `azci cache NAME`, one line for each way to call it (never two commands in one line).
    pub usages: &'static [&'static str],
    /// The least and the most words that are no flag and no value of a flag.
    pub positional: (usize, usize),
    /// The address and the token of the cache database are flags of this command.
    pub remote: bool,
    pub flags: &'static [Flag],
    /// A comment line and the example under it, one example for each line.
    pub examples: &'static [(&'static str, &'static str)],
}

/// The address and the token of the cache database, first among the flags of every command that talks to it.
pub static REMOTE_FLAGS: [Flag; 2] = [
    flag("--url", "URL", "the address of the cache database, such as libsql://NAME.turso.io"),
    flag("--token", "TOKEN", "its token (the read-write one for a command that writes); --token - reads it from standard input, which keeps it out of the process list and the shell history, and is the better way"),
];

const DRY: Flag = flag("--dry", "", "list what would happen");

/// The flags that were a way of changing what another command does, and the command that does it now.
pub static RETIRED: [(&str, &str); 11] = [
    ("--schema", "azci cache init-schema makes or migrates the tables"),
    ("--hits-schema", "azci cache init-hits-db makes the table of the hit counters"),
    ("--max-bytes", "azci cache set-capacity BYTES sets the capacity"),
    ("--pool-list", "azci cache set-pool-list FILE stores the pool list"),
    ("--quorum", "azci cache set-pool-list FILE --quorum N sets the quorum together with the list"),
    ("--evict", "azci cache evict takes out the entries of least value"),
    ("--remove", "azci cache remove-entries takes entries out of the database"),
    ("--url-file", "--url URL takes the address itself"),
    ("--token-file", "--token TOKEN takes the token, and --token - reads it from standard input"),
    ("--hits-url-file", "--hits-url URL takes the address of the counter database itself"),
    ("--hits-token-file", "--hits-token TOKEN takes its token, and --hits-token - reads it from standard input"),
];

/// In the order of use; `azci cache --help` prints them in this order.
pub static COMMANDS: [Command; 22] = [
    Command {
        name: "stats",
        sentence: "Shows what the cache folder of this machine holds, its hits and misses and the slowest crates.",
        usages: &["", "--crates N", "--json", "--dir DIR"],
        positional: (0, 0),
        remote: false,
        flags: &[
            flag("--dir", "DIR", "the cache folder (default: the one AZCI_CACHE_DIR names, else the folder of AzCI)"),
            flag("--crates", "N", "how many of the slowest crates are listed (default 12)"),
            flag("--json", "", "print the numbers as one JSON document"),
        ],
        examples: &[("What the cache folder holds, with the hits and misses of the event log.", "azci cache stats"), ("The five slowest crates, as JSON.", "azci cache stats --crates 5 --json")],
    },
    Command {
        name: "summary",
        sentence: "Prints one line: the hits, the crates compiled and the seconds the cache saved.",
        usages: &["", "--since TIME", "--dir DIR"],
        positional: (0, 0),
        remote: false,
        flags: &[flag("--since", "TIME", "how far back to count, such as 30m or 2h (default 1h)"), flag("--dir", "DIR", "the cache folder")],
        examples: &[("The line a build ends with, for the last hour.", "azci cache summary"), ("The same for the last two hours.", "azci cache summary --since 2h")],
    },
    Command {
        name: "env",
        sentence: "Prints the lines that turn the compile cache on. Dependencies and the test binary of the crate you build come from it. Executables are cached in the local scope only. A hit replaces the compile and the link; the tests run every time.",
        usages: &["", "--dir DIR", "--peers LIST"],
        positional: (0, 0),
        remote: false,
        flags: &[flag("--dir", "DIR", "the cache folder"), flag("--peers", "LIST", "machines to ask for an entry first, separated by commas")],
        examples: &[("The lines that turn the cache on; paste them into the shell of the build.", "azci cache env"), ("Ask two other machines for an entry before compiling.", "azci cache env --dir cache --peers build-1,build-2")],
    },
    Command {
        name: "init-schema",
        sentence: "Makes or migrates the tables of the cache database; a database of before the ecosystems gets its column ecosystem, and every row reads rust.",
        usages: &["--url URL --token -", "--url URL --token - --dry"],
        positional: (0, 0),
        remote: true,
        flags: &[DRY],
        examples: &[("The token is read from one line of standard input.", "azci cache init-schema --url libsql://NAME.turso.io --token -"), ("List how many statements would run.", "azci cache init-schema --url libsql://NAME.turso.io --token - --dry")],
    },
    Command {
        name: "init-hits-db",
        sentence: "Makes the table of the hit counters in their own database, a second one next to the cache database.",
        usages: &["--url URL --token -", "--url URL --token - --dry"],
        positional: (0, 0),
        remote: true,
        flags: &[DRY],
        examples: &[("The URL and the token are those of the counter database.", "azci cache init-hits-db --url libsql://NAME.turso.io --token -"), ("List the statements that would run.", "azci cache init-hits-db --url libsql://NAME.turso.io --token - --dry")],
    },
    Command {
        name: "set-capacity",
        sentence: "Sets how many stored bytes the cache database may hold, or with --ecosystem the ceiling of one ecosystem; a higher number sends evicted entries again.",
        usages: &["BYTES --url URL --token -", "BYTES --url URL --token - --dry", "BYTES --ecosystem NAME --url URL --token -"],
        positional: (1, 1),
        remote: true,
        flags: &[flag("--ecosystem", "NAME", "the ceiling of this ecosystem, such as go; the capacity of the database holds the other ecosystems"), DRY],
        examples: &[
            ("2.5 GB of stored bytes.", "azci cache set-capacity 2500000000 --url libsql://NAME.turso.io --token -"),
            ("Show the old and the new capacity as a plan.", "azci cache set-capacity 2500000000 --url libsql://NAME.turso.io --token - --dry"),
            ("The entries of go may take 500 MB of it.", "azci cache set-capacity 500000000 --ecosystem go --url libsql://NAME.turso.io --token -"),
        ],
    },
    Command {
        name: "set-pool-list",
        sentence: "Stores the pool list, the signed list of the keys whose entries readers believe.",
        usages: &["FILE --url URL --token -", "FILE --quorum N --url URL --token -", "FILE --url URL --token - --dry"],
        positional: (1, 1),
        remote: true,
        flags: &[flag("--quorum", "N", "how many of the signers must have made an entry before a reader believes it"), DRY],
        examples: &[("Store the list the release key signed, and two signers must agree.", "azci cache set-pool-list POOLLIST --quorum 2 --url libsql://NAME.turso.io --token -"), ("Check the list and its signature as a plan.", "azci cache set-pool-list POOLLIST --url libsql://NAME.turso.io --token - --dry")],
    },
    Command {
        name: "pool-key",
        sentence: "Shows the id and the public key of the signing key of this machine, and makes the key with --create.",
        usages: &["", "--create", "--public", "--serve --socket PATH", "--serve --group --socket PATH"],
        positional: (0, 0),
        remote: false,
        flags: &[
            flag("--create", "", "make the key when it is missing on this machine"),
            flag("--public", "", "print the public key line alone (the file a pool list is made from)"),
            flag("--serve", "", "run the signer: it holds the key and signs the entries that other processes send to the socket"),
            flag("--socket", "PATH", "the unix socket of the signer (a folder with mode 0700, a file with mode 0600)"),
            flag("--group", "", "the signer is a user of its own: the group of the folder of the socket (mode 0750) may ask it"),
        ],
        examples: &[
            ("Make the key of this machine and show its id.", "azci cache pool-key --create"),
            ("Print the public key line, the file a pool list is made from.", "azci cache pool-key --public"),
            ("Run the signer of this machine on a socket.", "azci cache pool-key --serve --socket SOCKET"),
        ],
    },
    Command {
        name: "pool-list",
        sentence: "Writes the text of a pool list from public key files, and checks a signed pool list.",
        usages: &["text --serial N KEYFILE1 KEYFILE2", "text --serial N --issued SECONDS KEYFILE1 KEYFILE2", "text --serial N --host HOST1 KEYFILE1 --host HOST2 KEYFILE2", "text --serial N --quorum 1 KEYFILE1 KEYFILE2", "verify FILE SIG"],
        positional: (1, 64),
        remote: false,
        flags: &[
            flag("--serial", "N", "the number of the list; a higher one replaces a lower one"),
            flag("--issued", "SECONDS", "the time of issue in seconds (default: now)"),
            flag("--host", "NAME", "the host the signer of the next key file runs on; signers of one host count once for the quorum"),
            flag("--lane-required", "", "readers believe only the entries that name the lane wasm or pin"),
            flag("--quorum", "N", "how many hosts must have made an entry (default: 2 as soon as the signers may be on two hosts); an azci before 0.2.1 refuses a list that says it"),
        ],
        examples: &[("The unsigned text of list number 3 for two machines.", "azci cache pool-list text --serial 3 KEYFILE1 KEYFILE2"), ("Check a list and its signature with the release key of this build.", "azci cache pool-list verify POOLLIST POOLLIST.SIG")],
    },
    Command {
        name: "store",
        sentence: "Sends the signed entries of this machine to the cache database; it is the only command that sends entries.",
        usages: &["--url URL --token -", "--url URL --token - --dry", "--url URL --token - --from DIR", "--url URL --token - --lockfile PATH", "--url URL --token - --signer pool --dry"],
        positional: (0, 0),
        remote: true,
        flags: &[
            flag("--from", "DIR", "the cache folder to send from (default: the one of this machine)"),
            flag("--lockfile", "PATH", "a Cargo.lock whose crates are in use, so that the entries it names are evicted last; the flag can be given again for another file"),
            flag("--signer", "WORD", "self (default) sends the entries of the key of this machine; pool sends the entries of every key of the pool list the database holds, after checking each signature and file here"),
            flag("--least-verified", "N", "send an entry only when compiling again gave the same files at least N times (default 1)"),
            flag("--max-file-bytes", "N", "leave out an entry that has a file over N bytes"),
            flag("--json", "", "print the plan as one JSON document"),
            DRY,
        ],
        examples: &[("List what would be sent and why the rest stays.", "azci cache store --url libsql://NAME.turso.io --token - --from DIR --dry"), ("Send the entries; the entries of crates in that Cargo.lock are evicted last.", "azci cache store --url libsql://NAME.turso.io --token - --lockfile PATH")],
    },
    Command {
        name: "evict",
        sentence: "Takes the entries of least value out of the cache database when it is over 90 percent of its capacity.",
        usages: &["--url URL --token -", "--url URL --token - --dry", "--url URL --token - --hits-url URL --hits-token -"],
        positional: (0, 0),
        remote: true,
        flags: &[
            flag("--hits-url", "URL", "the address of the counter database (a second database), to count the hits of the last 90 days"),
            flag("--hits-token", "TOKEN", "its token; it is only read here, and --hits-token - reads it from standard input (the second line, after --token -)"),
            DRY,
        ],
        examples: &[("List the entries that would go.", "azci cache evict --url libsql://NAME.turso.io --token - --dry"), ("Count the hits too; the two tokens are the first and the second line of standard input.", "azci cache evict --url libsql://NAME.turso.io --token - --hits-url libsql://HITS.turso.io --hits-token -")],
    },
    Command {
        name: "remove-entries",
        sentence: "Takes entries out of the cache database: those of one signer and day, or those named in a file.",
        usages: &["--signer ID --day YYYY-MM-DD --url URL --token -", "--keys-file FILE --url URL --token -", "--signer ID --day YYYY-MM-DD --url URL --token - --dry", "--keys-file FILE --url URL --token - --dry"],
        positional: (0, 0),
        remote: true,
        flags: &[
            flag("--signer", "ID", "the id of the signing key (with --day)"),
            flag("--day", "DAY", "the day the entries were inserted, such as 2026-12-10 (with --signer)"),
            flag("--keys-file", "FILE", "a file with one entry key on each line"),
            DRY,
        ],
        examples: &[("List the entries of one signer and day, and the files that go with them.", "azci cache remove-entries --signer KEYID --day 2026-12-10 --url libsql://NAME.turso.io --token - --dry"), ("The same for the keys named in a file.", "azci cache remove-entries --keys-file KEYS --url libsql://NAME.turso.io --token - --dry")],
    },
    Command {
        name: "suggest",
        sentence: "Says which folders of a workflow are worth a cache.",
        usages: &["", "FILE", "--called", "--json"],
        positional: (0, 64),
        remote: false,
        flags: &[flag("--called", "", "include the workflows it calls"), flag("--json", "", "print the answer as JSON")],
        examples: &[("Which folders of the workflows here are worth a cache.", "azci cache suggest"), ("The same for one workflow file, as JSON.", "azci cache suggest WORKFLOW --json")],
    },
    Command {
        name: "sync",
        sentence: "Copies the entries that one machine has and the other lacks. Each machine checks what it gets, as in a build.",
        usages: &["NODE", "NODE --push", "NODE --pull", "NODE --dir DIR"],
        positional: (1, 1),
        remote: false,
        flags: &[flag("--push", "", "only send entries to the machine"), flag("--pull", "", "only fetch entries from the machine"), flag("--dir", "DIR", "the cache folder")],
        examples: &[("Copy the entries that one side has and the other lacks, both ways.", "azci cache sync build-1"), ("Only fetch.", "azci cache sync build-1 --pull")],
    },
    Command {
        name: "pull",
        sentence: "Copies the entries of the shared cache that this folder lacks, so that the first build on this machine finds them here; a target such as ci:push copies the entries its jobs use and brings their tools.",
        usages: &["--all", "--all --dry", "--lock FILE", "--graph PACKAGE", "TARGET", "TARGET --dry", "--all --max-mb N --keep-free-mb N", "--lock FILE --workers 4"],
        positional: (0, 1),
        remote: false,
        flags: &[
            flag("--all", "", "every entry of the pool"),
            flag("--lock", "FILE", "the crates a Cargo.lock names; repeat the flag for more files"),
            flag("--graph", "PACKAGE", "the crates a package of the workspace here depends on, read by cargo metadata"),
            flag("--workers", "N", "entries fetched at a time, 1 to 8 (default 4)"),
            flag("--all-hosts", "", "copy the entries made for another target or rustc as well (default: they are left alone once their document is read)"),
            flag("--manifest", "FILE", "the tool list that the programs of a target are judged by; repeat the flag for more files"),
            flag("--max-mb", "N", "stop after N MiB were fetched (stored size)"),
            flag("--keep-free-mb", "N", "stop before the disk has less than N MiB free (default 6144)"),
            DRY,
            flag("--dir", "DIR", "the cache folder"),
        ],
        examples: &[
            ("Copy every entry of the pool that this folder lacks.", "azci cache pull --all"),
            ("List what would be copied and what would be removed.", "azci cache pull --all --dry"),
            ("Copy what the lock file of a project names.", "azci cache pull --lock Cargo.lock"),
            ("Copy what one package of the workspace needs, up to two gibibytes.", "azci cache pull --graph azlin-azci --max-mb 2048"),
            ("Copy what the jobs of a push need: the crates of its Cargo.lock files, the entries of go, the tools of the jobs.", "azci cache pull ci:push"),
            ("List what the jobs of a pull request would copy.", "azci cache pull ci:pr --dry"),
            ("Copy what the jobs of one workflow file need, up to 512 mebibytes.", "azci cache pull ci.yml --max-mb 512"),
        ],
    },
    Command {
        name: "gc",
        sentence: "Deletes the oldest entries of the cache folder until it is at 90 percent of its limit.",
        usages: &["", "--dir DIR"],
        positional: (0, 0),
        remote: false,
        flags: &[flag("--dir", "DIR", "the cache folder")],
        examples: &[("Delete the oldest entries until the folder is at 90 percent.", "azci cache gc")],
    },
    Command {
        name: "purge",
        sentence: "Deletes every entry of the cache folder; --yes says that you mean it.",
        usages: &["--yes", "--yes --dir DIR"],
        positional: (0, 0),
        remote: false,
        flags: &[flag("--yes", "", "confirm the deletion"), flag("--dir", "DIR", "the cache folder")],
        examples: &[("Delete every entry of the folder.", "azci cache purge --yes")],
    },
    Command {
        name: "helper",
        sentence: "Holds the connection to the shared cache for the builds of this machine; a build starts it, and it ends ten minutes after the last request.",
        usages: &["", "--dir DIR", "--idle-s N"],
        positional: (0, 0),
        remote: false,
        flags: &[flag("--dir", "DIR", "the cache folder the helper works for"), flag("--idle-s", "N", "end N seconds after the last request (default 600, from 1 to 86400)")],
        examples: &[("Run the helper of this cache folder in this terminal.", "azci cache helper"), ("End it one minute after the last request.", "azci cache helper --idle-s 60")],
    },
    Command {
        name: "go-prog",
        sentence: "Is the cache program of the go command: it keeps every output of go build on this machine and shares the compiled packages of public modules.",
        usages: &["", "--dir DIR", "--min-ms N"],
        positional: (0, 0),
        remote: false,
        flags: &[
            flag("--dir", "DIR", "the cache folder"),
            flag("--min-ms", "N", "a package that compiled faster than N milliseconds stays on this machine (default 100)"),
        ],
        examples: &[("Set GOCACHEPROG to these words once (go 1.24 or later), then run go build as usual.", "azci cache go-prog"), ("Keep packages from 200 milliseconds up.", "azci cache go-prog --min-ms 200")],
    },
    Command {
        name: "seed",
        sentence: "Keeps the Go modules, Python files or npm tarballs that a lock file pins as signed entries of the cache folder, each file checked against its pin first.",
        usages: &["gomod --lock FILE --from DIR", "pip --lock FILE --from DIR", "npm --lock FILE --from DIR", "gomod --lock FILE --from DIR --dir DIR"],
        positional: (1, 1),
        remote: false,
        flags: &[
            flag("--lock", "FILE", "the lock file: go.sum for gomod, a requirements file with --hash lines for pip, package-lock.json for npm"),
            flag("--from", "DIR", "the files: the download folder in the cache folder of GOMODCACHE, a folder of wheels and sdists, a folder of npm tarballs or the npm cache folder"),
            flag("--dir", "DIR", "the cache folder"),
        ],
        examples: &[
            ("Keep the modules go.sum pins, from the module cache of this machine.", "azci cache seed gomod --lock go.sum --from MODCACHE"),
            ("Keep the wheels and sdists a requirements file pins.", "azci cache seed pip --lock REQUIREMENTS --from WHEELHOUSE"),
            ("Keep the tarballs of a package-lock.json, from the npm cache of this machine.", "azci cache seed npm --lock package-lock.json --from NPMCACHE"),
        ],
    },
    Command {
        name: "materialize",
        sentence: "Writes the files that the lock files of a project pin from the cache into folders that go, pip and npm read, and prints the environment lines for them.",
        usages: &["--dir DIR --out DIR", "--dir DIR --out DIR --cache-dir DIR"],
        positional: (0, 0),
        remote: false,
        flags: &[
            flag("--dir", "DIR", "the project folder with go.sum, requirements files with --hash lines or package-lock.json"),
            flag("--out", "DIR", "the folder the files are written to"),
            flag("--cache-dir", "DIR", "the cache folder"),
        ],
        examples: &[("Write what the lock files of a checkout pin; the lines it prints go into the environment of the job.", "azci cache materialize --dir CHECKOUT --out SEEDS")],
    },
    Command {
        name: "step",
        sentence: "Keeps the files a long step of a workflow wrote under the files it read, and puts them back when the same files come again. The save line gives the MiB stored (packed); the hit line gives the MiB restored (unpacked).",
        usages: &[
            "restore NAME --deps PATTERN --outputs PATH",
            "restore NAME --deps PATTERN --outputs PATH --bust TEXT",
            "save NAME",
            "list",
            "drop NAME",
            "drop NAME --scope push",
        ],
        positional: (1, 2),
        remote: false,
        flags: &[
            flag("--deps", "PATTERN", "a file, a folder, a pattern with stars, or cargo:PACKAGE for a crate and the crates it names by path; repeat the flag for more"),
            flag("--outputs", "PATH", "a file or a folder the step writes; repeat the flag for more"),
            flag("--bust", "TEXT", "a text that is part of the key; change it to start over"),
            flag("--volatile", "PATTERN", "output files that count by their presence when a repeat run is compared with the entry"),
            flag("--max-mb", "N", "the most mebibytes one entry holds as stored (default 1024)"),
            flag("--scope", "SCOPE", "push or pr: the entries that drop removes (default both)"),
            flag("--root", "DIR", "the checkout the files are read from (default the current folder)"),
            flag("--dir", "DIR", "the cache folder"),
        ],
        examples: &[
            ("Look for the files of the codegen step, and put them in place on a hit.", "azci cache step restore codegen --deps api.json --deps cargo:azul-doc --outputs target"),
            ("Keep them after the step ran.", "azci cache step save codegen"),
            ("List the entries of this machine.", "azci cache step list"),
        ],
    },
];

/// The overview: each group of commands under a heading that says what they are for, in the order of use, with an example under it.
pub static GROUPS: [(&str, &[&str], &str, &str); 5] = [
    ("Look at the cache:", &["stats", "summary", "env"], "azci cache stats --crates 5", "Example: the five slowest crates."),
    (
        "Set up the shared database, once:",
        &["init-schema", "init-hits-db", "set-capacity", "set-pool-list", "pool-key", "pool-list"],
        "azci cache init-schema --url libsql://NAME.turso.io --token -",
        "Example: the token is read from one line of standard input.",
    ),
    (
        "Fill it and keep it tidy:",
        &["store", "evict", "remove-entries"],
        "azci cache store --url libsql://NAME.turso.io --token - --from DIR --dry",
        "Example: list what would be sent.",
    ),
    ("The cache folder of this machine:", &["suggest", "sync", "pull", "gc", "purge", "helper", "go-prog", "seed", "materialize"], "azci cache gc", "Example: delete the oldest entries."),
    ("Steps of a workflow that keep their files:", &["step"], "azci cache step list", "Example: the entries of this machine."),
];

pub fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name == name)
}

impl Command {
    /// A flag of this command, the address and token ones included.
    pub fn flag(&self, name: &str) -> Option<&'static Flag> {
        let own = self.flags.iter().find(|f| f.name == name);
        own.or_else(|| if self.remote { REMOTE_FLAGS.iter().find(|f| f.name == name) } else { None })
    }

    pub fn all_flags(&self) -> Vec<&'static Flag> {
        let mut list: Vec<&'static Flag> = Vec::new();
        if self.remote {
            list.extend(REMOTE_FLAGS.iter());
        }
        list.extend(self.flags.iter());
        list
    }
}

/// `azci cache --help`: at most 31 lines, each command on a line of its own that begins with `azci cache` and the name of the command.
pub fn overview() -> Vec<String> {
    let mut lines = Vec::new();
    for (title, names, example, about) in GROUPS.iter() {
        lines.push(title.to_string());
        for name in names.iter() {
            if let Some(command) = find(name) {
                lines.push(format!("{:26}{}", format!("azci cache {}", command.name), command.sentence));
            }
        }
        lines.push(format!("{example}  {about}"));
    }
    lines.push("Store is the command that sends entries. A --dry shows what a command would do. Run azci cache COMMAND --help for the flags and more examples.".to_string());
    lines
}

/// `azci cache COMMAND --help`: the sentence, the usage (a line for each way to call it), the flags in the order of use, and examples
/// (a comment line, then the example, one example for each line; an example begins with `azci `).
pub fn command_help(command: &Command) -> Vec<String> {
    let mut lines = vec![command.sentence.to_string()];
    lines.push("usage, one line for each form:".to_string());
    lines.extend(usage_forms(command));
    lines.push("flags, in the order of use:".to_string());
    for f in command.all_flags() {
        let name = if f.value.is_empty() { f.name.to_string() } else { format!("{} {}", f.name, f.value) };
        lines.push(format!("  {name:24} {}", f.text));
    }
    lines.push("examples:".to_string());
    for (comment, example) in command.examples.iter() {
        lines.push(format!("# {comment}"));
        lines.push(example.to_string());
    }
    lines
}

/// The forms of a command, each a line that begins with `azci cache` and the name.
fn usage_forms(command: &Command) -> Vec<String> {
    command.usages.iter().map(|u| format!("azci cache {} {u}", command.name).trim_end().to_string()).collect()
}

pub fn usage_lines(command: &Command) -> String {
    format!("usage, one line for each form:\n{}", usage_forms(command).join("\n"))
}

fn unknown(command: &Command, flag: &str) -> String {
    match RETIRED.iter().find(|(name, _)| *name == flag) {
        Some((_, instead)) => format!("{flag} is not a flag of azci cache {} any more: {instead}", command.name),
        None => format!("{flag}: not a flag of azci cache {}\n{}", command.name, usage_lines(command)),
    }
}

/// Checks the arguments of a command against its table row: the flags are the command's own, a flag with a value has one, and the
/// number of other words is right. It reads no file and asks no question of a database.
pub fn validate(name: &str, args: &[String]) -> Result<(), String> {
    let command = find(name).ok_or_else(|| format!("azci cache {name}: not a command (azci cache --help lists them)"))?;
    let (mut words, mut at) = (0usize, 0usize);
    while at < args.len() {
        let arg = args[at].as_str();
        if arg.starts_with("--") {
            let flag = command.flag(arg).ok_or_else(|| unknown(command, arg))?;
            if !flag.value.is_empty() {
                at += 1;
                if at >= args.len() {
                    return Err(format!("{arg} needs a value ({})", flag.value));
                }
            }
        } else {
            words += 1;
        }
        at += 1;
    }
    let (least, most) = command.positional;
    if words < least || words > most {
        return Err(format!("azci cache {name}: {words} words where {least} to {most} are expected\n{}", usage_lines(command)));
    }
    Ok(())
}

#[cfg(test)]
#[path = "cache_help_test.rs"]
mod tests;
