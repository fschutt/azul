//! The rows of `azdrive cloud <command>` in the table of the commands: the account and the files of an
//! Azlin drive, the verbs of the former `azcloud`. They are in the same table as the others, so the
//! help, the completions, the man page and the reference say them too. The program that runs them is
//! [`crate::cloud`], with its own flags and its own words for usage (`azdrive cloud --help`); a test
//! there compares this table with that program.

use super::spec::{CommandSpec, FlagSpec};

/// The title of the group in the list of `azdrive --help` and in the reference.
pub static TITLE: &str = "Azlin cloud drive";

/// What the cloud commands cannot do that the `azcloud` before them could. It is said in the help, in
/// the reference and in `azdrive cloud --help`.
pub static LIMITS: &str = "azdrive cloud sends every request over HTTPS with the hybrid key exchange groups \
only. It has no S3 over iroh and no classical key exchange for a host that takes none of the hybrid \
groups: the azcloud before it had both.";

const fn switch(long: &'static str, help: &'static str) -> FlagSpec {
    FlagSpec {
        long,
        short: None,
        value: None,
        help,
    }
}

const fn valued(long: &'static str, value: &'static str, help: &'static str) -> FlagSpec {
    FlagSpec {
        long,
        short: None,
        value: Some(value),
        help,
    }
}

/// The flags every `azdrive cloud` command takes (every one has an environment variable too: a flag
/// beats the environment, the environment beats the config file, the config file beats the default).
pub static FLAGS: &[FlagSpec] = &[
    switch("json", "print one JSON object on stdout"),
    valued("config", "FILE", "the shared config file (AZLIN_CONFIG; default ~/.azlin/config.json)"),
    valued("profile", "NAME", "local, trial or production (AZLIN_PROFILE). Only a test build reads it"),
    valued("token-url", "URL", "the token server (AZLIN_TOKEN_URL). Only a test build reads it"),
    valued("s3-url", "URL", "the S3 endpoint, over the drive's own (AZLIN_S3_URL). Only a test build reads it"),
    valued("meet-url", "URL", "the meeting server (AZMEET_WORKER)"),
    valued("relay", "WHERE", "off, default or a relay address (AZMEET_RELAY)"),
    valued("transport", "HOW", "auto, iroh or https (AZCLOUD_TRANSPORT). This program has https only"),
    valued("iroh-node", "ID", "the node to dial over iroh (AZLIN_IROH_NODE). Only a test build reads it"),
    valued("iroh-addr", "IP:PORT", "the address of that node (AZLIN_IROH_ADDR). Only a test build reads it"),
    valued("state-dir", "DIR", "the state folder of this device (AZCLOUD_HOME; default: azcloud in the config folder of the system)"),
    valued("data-dir", "DIR", "the data root of the Azlin apps (AZLIN_DATA)"),
    valued("azlin-home", "DIR", "the .azlin folder (AZLIN_HOME; default ~/.azlin)"),
    valued("drive", "ID", "which drive of the state folder; default: the current one"),
    valued("device-name", "NAME", "the name of this device, the first time (AZCLOUD_DEVICE)"),
    switch("no-refresh", "do not renew the credentials first"),
    switch(
        "allow-plain-secrets",
        "this computer has no keyring: keep the keys of the drive in the secrets file of the state folder, readable by this user only. Any program of this user reads it. Without the flag a command that would keep a key there stops and says so",
    ),
];

/// The command rows, in the order of the list.
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "cloud config",
        summary: "show the endpoints and folders in use and where each came from",
        usage: "cloud config",
        details: "Shows the endpoints and the folders this run would use, and where each value \
came from: a flag, the environment, the config file or a built-in default. It asks no server and \
makes no folder.",
        flags: &[],
        examples: &["azdrive cloud config", "azdrive cloud config --json"],
    },
    CommandSpec {
        name: "cloud signup",
        summary: "make a new encrypted drive at the token server",
        usage: "cloud signup [--tier SIZE] [--name NAME] [--recovery-out FILE]",
        details: "Makes a new drive at the token server and encrypts it as it is made. The recovery \
code is shown once: on the screen, or in the file --recovery-out names, which only you can read. \
Azlin cannot reset it. A path that cannot be written stops the command before any drive is made.",
        flags: &[
            valued("tier", "SIZE", "the size of the drive; default 100GB"),
            valued("name", "NAME", "the name of the drive; default Azlin Storage"),
            valued("recovery-out", "FILE", "write the recovery code into this file"),
        ],
        examples: &["azdrive cloud signup --recovery-out ./recovery.txt"],
    },
    CommandSpec {
        name: "cloud invite",
        summary: "make a join code for another device",
        usage: "cloud invite [--member NAME] [--out FILE]",
        details: "Makes a join code for another device. The code is a secret: whoever has it joins \
the drive once. It carries the key of an encrypted drive, sealed for the device that joins, so that \
device reads the files too. Without --out the code is printed; with --out it goes into a file that \
only you can read.",
        flags: &[
            valued("member", "NAME", "the member the code is for: a family of tokens of its own"),
            valued("out", "FILE", "write the code into this file instead of printing it"),
        ],
        examples: &["azdrive cloud invite --out ./join.txt"],
    },
    CommandSpec {
        name: "cloud join",
        summary: "join the drive of a join code",
        usage: "cloud join --code-file FILE | -",
        details: "This device joins the drive of a join code. The code is read from a file, or from \
standard input with a dash. A code on the command line would show in ps and in the history of the \
shell, so it is refused there.",
        flags: &[valued("code-file", "FILE", "the file with the join code")],
        examples: &["azdrive cloud join --code-file ./join.txt"],
    },
    CommandSpec {
        name: "cloud status",
        summary: "show the drive, the credentials and the nodes of this device",
        usage: "cloud status",
        details: "Shows the drive this device is on, until when its credentials last, and the nodes \
it knows. It reads the state folder and asks no server.",
        flags: &[],
        examples: &["azdrive cloud status --json"],
    },
    CommandSpec {
        name: "cloud encryption",
        summary: "say whether the drive is encrypted and this device has its key",
        usage: "cloud encryption",
        details: "Says whether the drive is encrypted and whether this device keeps its key. With \
--json the word state is one of encrypted, locked, setup_pending, new, not_encrypted or undecided.",
        flags: &[],
        examples: &["azdrive cloud encryption --json"],
    },
    CommandSpec {
        name: "cloud encrypt",
        summary: "encrypt the drive from this device",
        usage: "cloud encrypt --yes [--out FILE]",
        details: "Makes the keys of the drive on this device and encrypts it. The recovery code is \
shown once: Azlin cannot reset it. Files that are in the drive already stay as they are. Without \
--yes nothing is done, and the command says what it would do.",
        flags: &[
            switch("yes", "do it"),
            valued("out", "FILE", "write the recovery code into this file instead of the screen"),
        ],
        examples: &["azdrive cloud encrypt --yes --out ./recovery.txt"],
    },
    CommandSpec {
        name: "cloud unlock",
        summary: "get the drive key from the wrap of this device in the bucket",
        usage: "cloud unlock",
        details: "Gets the key of the drive onto this device from the wrap that the drive keeps for \
it in the bucket. Use it when azdrive cloud encryption says locked.",
        flags: &[],
        examples: &["azdrive cloud unlock"],
    },
    CommandSpec {
        name: "cloud recover",
        summary: "get the drive key with the recovery code",
        usage: "cloud recover --code-file FILE | -",
        details: "This device gets the key of the drive with the recovery code. The code is read \
from a file, or from standard input with a dash, never from the command line.",
        flags: &[valued("code-file", "FILE", "the file with the recovery code")],
        examples: &["azdrive cloud recover --code-file ./recovery.txt"],
    },
    CommandSpec {
        name: "cloud rotate",
        summary: "lock the drive down and make a new drive key",
        usage: "cloud rotate --yes [--out FILE]",
        details: "For the day you think the drive was taken. It locks the drive down: every other \
device, key and link is revoked. Then it makes a new drive key. The new recovery code is shown \
once. Run azdrive cloud reencrypt afterwards. Without --yes nothing is done.",
        flags: &[
            switch("yes", "do it"),
            valued("out", "FILE", "write the new recovery code into this file instead of the screen"),
        ],
        examples: &["azdrive cloud rotate --yes --out ./recovery.txt"],
    },
    CommandSpec {
        name: "cloud reencrypt",
        summary: "put every file into a new object under the new key",
        usage: "cloud reencrypt [--erase-old-versions --yes]",
        details: "Run it after azdrive cloud rotate: every file goes into a new object under the \
new key.\n\n\
With --erase-old-versions and --yes the old versions, the objects the old key still opens, are \
erased for good once every file is done, and never while a file could not be read. The command has \
no --dry-run.",
        flags: &[
            switch("erase-old-versions", "erase the old versions when every file is done"),
            switch("yes", "confirm the erasing"),
        ],
        examples: &["azdrive cloud reencrypt", "azdrive cloud reencrypt --erase-old-versions --yes"],
    },
    CommandSpec {
        name: "cloud packs",
        summary: "tidy the packs that small files share",
        usage: "cloud packs [--grace-days DAYS]",
        details: "Small files share packs. This clears up the uploads that a crash left half done, \
repacks the packs that are less than half live, and deletes the retired packs a number of days \
after they were retired.",
        flags: &[valued("grace-days", "DAYS", "days between the retiring of a pack and its deleting; default 30")],
        examples: &["azdrive cloud packs --grace-days 14"],
    },
    CommandSpec {
        name: "cloud mail-drop",
        summary: "give the drop key for the mail of the encrypted drive",
        usage: "cloud mail-drop [--classic] [--cloudflare-account ID --cloudflare-token-file FILE] [--worker NAME]",
        details: "Gives the hybrid drop key of the drive (suite 5, ML-KEM-1024) for incoming mail. \
With your Cloudflare account and a file with an API token the key is set on your mail Worker; the \
token goes to Cloudflare only.\n\n\
--classic gives the AZD1 key (X25519 only) to a Worker that does not read the record.",
        flags: &[
            switch("classic", "give the AZD1 key, X25519 only"),
            valued("cloudflare-account", "ID", "your Cloudflare account"),
            valued("cloudflare-token-file", "FILE", "the file with your Cloudflare API token"),
            valued("worker", "NAME", "the mail Worker; default azlin-mail-worker"),
        ],
        examples: &["azdrive cloud mail-drop --cloudflare-account 0123abcd --cloudflare-token-file ./cf.token"],
    },
    CommandSpec {
        name: "cloud git-remote",
        summary: "git's remote helper over the drive index",
        usage: "cloud git-remote <remote> <url>",
        details: "Speaks git's remote helper protocol over the drive index. The program \
git-remote-azlin runs it for git clone azlin::drive://<drive id>; you do not type it.",
        flags: &[],
        examples: &[],
    },
    CommandSpec {
        name: "cloud info",
        summary: "show the token server's view of the drive",
        usage: "cloud info",
        details: "Asks the token server what it knows of the drive and prints it.",
        flags: &[],
        examples: &["azdrive cloud info"],
    },
    CommandSpec {
        name: "cloud refresh",
        summary: "get new credentials and the node list now",
        usage: "cloud refresh",
        details: "Gets new credentials and the list of nodes from the token server now, not at the \
next command that finds them due.",
        flags: &[],
        examples: &["azdrive cloud refresh"],
    },
    CommandSpec {
        name: "cloud transport",
        summary: "show which transport the requests take and why",
        usage: "cloud transport [--parallel N]",
        details: "Shows how requests reach the drive and why. This program has no S3 over iroh, so \
it says iroh in this build: false.",
        flags: &[valued("parallel", "N", "how many requests the drive runs at once")],
        examples: &["azdrive cloud transport"],
    },
    CommandSpec {
        name: "cloud up",
        summary: "upload a file through the encryption and the drive index",
        usage: "cloud up <file> [--key KEY]",
        details: "Uploads a file through the encryption and the drive index. The file is never read \
whole: a big one goes up in parts, and can be resumed. An Azlin drive is encrypted, so a drive that \
this device cannot show to be (a new one, an older one, a bucket that hides its key files) is \
refused, and nothing is written.",
        flags: &[valued("key", "KEY", "the name in the drive; default uploads/<the name of the file>")],
        examples: &["azdrive cloud up ./report.pdf --key reports/2026.pdf"],
    },
    CommandSpec {
        name: "cloud down",
        summary: "download a file, decrypted",
        usage: "cloud down <key> <file>",
        details: "Downloads the file of the drive that has the name <key> into <file>. It is \
decrypted a segment at a time.",
        flags: &[],
        examples: &["azdrive cloud down reports/2026.pdf ./report.pdf"],
    },
    CommandSpec {
        name: "cloud ls",
        summary: "list the files under a prefix",
        usage: "cloud ls [prefix]",
        details: "Lists the files of the drive whose names start with the prefix; without one, all \
of them.",
        flags: &[],
        examples: &["azdrive cloud ls reports/"],
    },
    CommandSpec {
        name: "cloud rm",
        summary: "delete a file",
        usage: "cloud rm <key>",
        details: "Deletes the file of the drive that has the name <key>.",
        flags: &[],
        examples: &["azdrive cloud rm reports/2026.pdf"],
    },
    CommandSpec {
        name: "cloud sync",
        summary: "refused: no folder sync through the encryption yet",
        usage: "cloud sync",
        details: "Refused, and it exits 1. The sync of the command line stored the files of a folder \
in the clear, and an Azlin drive is always encrypted. The sync of AzDrive goes through the \
encryption; this one does not yet.",
        flags: &[],
        examples: &[],
    },
    CommandSpec {
        name: "cloud share",
        summary: "refused: no link to a file through the encryption yet",
        usage: "cloud share",
        details: "Refused, and it exits 1. A link made here pointed at a file in the clear, and an \
Azlin drive is always encrypted. Share in AzDrive goes through the encryption; this does not yet.",
        flags: &[],
        examples: &[],
    },
    CommandSpec {
        name: "cloud lockdown",
        summary: "revoke every other device, key and link of the drive",
        usage: "cloud lockdown --yes",
        details: "Revokes every other device, key and public link of the drive at once. This device \
goes on with new credentials; every other one must join again. Without --yes nothing is done.",
        flags: &[switch("yes", "do it")],
        examples: &["azdrive cloud lockdown --yes"],
    },
    CommandSpec {
        name: "cloud lockdown-cancel",
        summary: "cancel a lockdown that waits for the recovery code",
        usage: "cloud lockdown-cancel --code-file FILE | -",
        details: "Cancels a pending lockdown that was made with the recovery key. The recovery code \
signs the cancel: the token of this device alone cancels nothing. The code is read from a file, or \
from standard input with a dash.",
        flags: &[valued("code-file", "FILE", "the file with the recovery code")],
        examples: &["azdrive cloud lockdown-cancel --code-file ./recovery.txt"],
    },
    CommandSpec {
        name: "cloud restore",
        summary: "restore objects as they were at a time",
        usage: "cloud restore <prefix> --as-of TIME",
        details: "Asks for the objects under the prefix to be restored as they were at TIME. The \
request is queued and its id is printed; azdrive cloud restore-status shows how far it is.",
        flags: &[valued("as-of", "TIME", "the time, as RFC 3339 (2026-12-01T09:00:00Z)")],
        examples: &["azdrive cloud restore reports/ --as-of 2026-12-01T09:00:00Z"],
    },
    CommandSpec {
        name: "cloud restore-status",
        summary: "show the progress of a restore",
        usage: "cloud restore-status <id>",
        details: "Shows how far the restore with this id is.",
        flags: &[],
        examples: &["azdrive cloud restore-status r_123"],
    },
    CommandSpec {
        name: "cloud gc",
        summary: "delete the blobs that no sync index names",
        usage: "cloud gc <prefix> | cloud gc --azlin [--grace-hours HOURS] [--dry-run]",
        details: "Deletes the blobs under the prefix that no sync index names and that are older \
than the grace time. With --azlin it takes the two prefixes of the Azlin apps. With --dry-run it \
says what it would delete and deletes nothing; it is the only command that reads --dry-run.",
        flags: &[
            switch("azlin", "the two prefixes of the Azlin apps, instead of one"),
            valued("grace-hours", "HOURS", "keep blobs younger than this; default 24"),
            switch("dry-run", "say what would be deleted and delete nothing"),
            valued("parallel", "N", "how many requests the drive runs at once"),
        ],
        examples: &["azdrive cloud gc --azlin --dry-run"],
    },
];
