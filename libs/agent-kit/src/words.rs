//! The words of the command lines: one word means one thing in every program.
//!
//! Example: `delete` always means that the thing and its data go, `remove` that it is taken out of a group and still exists. So a
//! computer is taken off a list with `remove`, and a program is taken off a computer with `uninstall`.
//!
//! - [`WORDS`]: each word, what it does, and the words that it replaces.
//! - [`RENAMES`], [`OLD_FLAGS`], [`OLD_TOOLS`], [`OLD_MESSAGES`]: each old spelling and the new one. There are no aliases.
//! - [`SECRET_FLAGS`], [`SECRET_VARIABLES`]: how a secret was handed over before. A secret comes from the keyring, a hidden prompt,
//!   the standard input (`-`) or the credential file of a service, never from an argument or an environment variable.
//!
//! The test `no_old_word_is_left_in_a_command` (crate azlin-srcgate, which reads this file) reads every text of the repository and
//! fails for each old spelling that is left. This file uses the standard library only, so that the test can include it.

/// A program with a command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    Azci,
    Azproxy,
    Azctl,
    Azdrive,
    Azrun,
    AzlinRelease,
}

/// What a command does to the world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// It only looks.
    Looks,
    /// It changes something that another command changes back.
    Changes,
    /// Something is gone or ends for good: the command asks first and can be run dry.
    Destroys,
    /// Other people see the change: visitors, customers, other machines.
    Publishes,
}

/// A word of the command lines.
#[derive(Clone, Copy, Debug)]
pub struct Word {
    pub word: &'static str,
    pub effect: Effect,
    pub means: &'static str,
}

const fn word(word: &'static str, effect: Effect, means: &'static str) -> Word {
    Word {
        word,
        effect,
        means,
    }
}

use Effect::{Changes, Destroys, Looks, Publishes};

pub static WORDS: &[Word] = &[
    word("create", Changes, "a new thing exists; `delete` undoes it"),
    word(
        "add",
        Changes,
        "puts an existing thing into a group; `remove` undoes it",
    ),
    word("show", Looks, "one thing"),
    word("list", Looks, "all of them"),
    word(
        "set",
        Changes,
        "changes a setting and says the old and the new value",
    ),
    word(
        "reset",
        Changes,
        "puts settings back to what a new installation has",
    ),
    word("delete", Destroys, "the thing and its data go"),
    word(
        "remove",
        Destroys,
        "takes a thing out of a group; the thing still exists",
    ),
    word("clean", Destroys, "deletes what nothing refers to any more"),
    word("start", Changes, "a thing runs; `stop` undoes it"),
    word("stop", Changes, "a thing stands still; `start` undoes it"),
    word(
        "cancel",
        Destroys,
        "a run or a job is over, `start` does not bring it back",
    ),
    word(
        "pause",
        Changes,
        "stops for a while; `resume` or the given time ends it",
    ),
    word(
        "resume",
        Changes,
        "goes on after a pause or an unfinished step",
    ),
    word("run", Changes, "runs a job or a round of checks now"),
    word(
        "join",
        Changes,
        "this computer goes into a group of computers",
    ),
    word("leave", Changes, "this computer goes out of it"),
    word("requests", Looks, "who asks to come in"),
    word("accept", Changes, "lets a computer in that asked to join"),
    word(
        "refuse",
        Changes,
        "turns a computer down that asked to join",
    ),
    word(
        "approve",
        Publishes,
        "a person says yes to software or a configuration",
    ),
    word(
        "done",
        Changes,
        "says that a step that a person had to do is done",
    ),
    word("install", Changes, "puts the program on a computer"),
    word("uninstall", Destroys, "takes the program off a computer"),
    word(
        "update",
        Publishes,
        "a newer version, tested before and after; it goes back by itself",
    ),
    word("rollback", Publishes, "the version before"),
    word(
        "activate",
        Publishes,
        "switches to a version that is there already",
    ),
    word("deploy", Publishes, "puts a new version of a site live"),
    word(
        "publish",
        Publishes,
        "makes a release or a link visible to others",
    ),
    word("backup", Changes, "makes a copy to restore from"),
    word(
        "restore",
        Destroys,
        "brings a copy back; replaces nothing without `--replace` and a question",
    ),
    word("check", Looks, "is it in order"),
    word(
        "verify",
        Looks,
        "reads the data or the signature and proves it",
    ),
    word("test", Changes, "runs tests, which may write test data"),
    word(
        "put",
        Changes,
        "copies one file or tree up; replaces nothing without `--replace`",
    ),
    word(
        "get",
        Looks,
        "copies one file or tree down; replaces nothing without `--replace`",
    ),
    word("share", Publishes, "gives others a way to it"),
    word("revoke", Destroys, "ends a key, a link or a right for good"),
    word("login", Changes, "signs this computer in"),
    word("logout", Changes, "signs this computer out"),
    word(
        "rotate",
        Changes,
        "replaces a key; the old one stays valid for a stated time",
    ),
    word(
        "renew",
        Changes,
        "extends what runs out, such as a certificate",
    ),
    word(
        "replace",
        Destroys,
        "puts a value that is given in the place of the old one",
    ),
    word("issue", Changes, "asks an authority for a certificate"),
    word(
        "take",
        Changes,
        "takes over an account that another server made",
    ),
    word(
        "announce",
        Publishes,
        "says on the local network that this computer is here",
    ),
    word("discover", Looks, "asks the local network who is there"),
    word("watch", Looks, "follows until it ends"),
    word("logs", Looks, "the lines that were written"),
    word("status", Looks, "is it running and well, now"),
    word("reencrypt", Changes, "encrypts again under the new key"),
    word(
        "invite",
        Changes,
        "lets a person make an account: `account invite`",
    ),
];

/// What may stand behind the old words for them to be a command that is old.
#[derive(Clone, Copy, Debug)]
pub enum Follows {
    Anything,
    /// The old words alone, or with flags: `azci network` is old, `azci network list` is new.
    NoWord,
    /// Old unless one of these stands behind: `control-link LINK` is old, `control-link set LINK` is new.
    NoneOf(&'static [&'static str]),
}

/// A command that has a new name.
#[derive(Clone, Copy, Debug)]
pub struct Rename {
    pub program: Program,
    /// The words behind the program's name, separated by one blank.
    pub old: &'static str,
    pub follows: Follows,
    pub new: &'static str,
}

const fn to(program: Program, old: &'static str, new: &'static str) -> Rename {
    Rename {
        program,
        old,
        follows: Follows::Anything,
        new,
    }
}

const fn alone(program: Program, old: &'static str, new: &'static str) -> Rename {
    Rename {
        program,
        old,
        follows: Follows::NoWord,
        new,
    }
}

use Program::{Azci, Azctl, Azdrive, AzlinRelease, Azproxy, Azrun};

pub static RENAMES: &[Rename] = &[
    to(Azci, "node ls", "list"),
    to(Azci, "mesh ls", "list"),
    alone(Azci, "network", "network list"),
    to(Azci, "network role", "network set"),
    to(Azci, "network defaults", "network reset"),
    to(Azci, "node requests", "requests"),
    to(Azci, "node accept", "accept"),
    to(Azci, "node refuse", "refuse"),
    to(Azci, "node ask", "join"),
    to(Azci, "node add", "install --ssh"),
    to(Azci, "node update", "update"),
    to(Azci, "node ignore-version", "update ignore"),
    to(Azci, "node discover", "discover"),
    to(Azci, "node announce", "announce"),
    to(Azci, "mesh join", "join"),
    to(Azci, "mesh leave", "leave"),
    to(Azci, "mesh requests", "requests"),
    to(Azci, "mesh accept", "accept"),
    to(Azci, "mesh refuse", "refuse"),
    to(Azci, "mesh update", "update"),
    to(Azci, "mesh set", "set"),
    to(Azci, "mesh status", "status --network"),
    to(Azci, "mesh alert", "alert"),
    to(Azci, "mesh serve", "status --network"),
    to(Azci, "forge ls", "forge list"),
    to(Azci, "forge log", "forge logs"),
    to(Azci, "forge download", "forge get"),
    to(Azci, "watch-github", "forge watch"),
    to(Azci, "tool ls", "tool list"),
    to(Azci, "tool fetch", "tool get"),
    to(Azci, "tool replicate", "tool put"),
    to(Azci, "tools", "tool"),
    to(Azci, "secret ls", "secret list"),
    to(Azci, "secret exchange", "secret replace"),
    alone(Azci, "secret store", "secret store show"),
    to(Azci, "secret store use", "secret store set"),
    to(Azci, "secret store delete", "secret store remove"),
    to(Azci, "hooks trust", "hook approve"),
    to(Azci, "hooks pending", "hook list --pending"),
    to(Azci, "hooks config", "hook show"),
    to(Azci, "workaround ls", "workaround list"),
    to(Azci, "workarounds", "workaround"),
    to(Azci, "install claude", "skill claude"),
    to(Azci, "cache gc", "cache clean"),
    to(Azci, "cache purge", "cache delete --all"),
    to(Azci, "cache evict", "cache clean --url"),
    to(Azci, "cache remove-entries", "cache delete"),
    to(Azci, "cache store", "cache put"),
    to(Azci, "cache pull", "cache get"),
    to(Azproxy, "follow", "deploy"),
    to(Azproxy, "accept", "approve"),
    to(Azproxy, "trust", "control-key set"),
    Rename {
        program: Azproxy,
        old: "control-key",
        follows: Follows::NoneOf(&["set", "show"]),
        new: "control-key show",
    },
    Rename {
        program: Azproxy,
        old: "control-link",
        follows: Follows::NoneOf(&["set", "remove"]),
        new: "control-link set",
    },
    to(Azproxy, "site mode", "site set"),
    to(Azproxy, "site go-on", "site resume"),
    to(Azproxy, "site pinned", "site pin list"),
    to(Azproxy, "relay settings", "relay show"),
    to(Azproxy, "relay unbind", "relay remove"),
    to(Azproxy, "relay disable", "relay revoke"),
    to(Azproxy, "access sign-out", "access logout"),
    to(Azproxy, "template init", "template create"),
    to(Azproxy, "workflow write", "workflow create"),
    to(Azproxy, "acme off", "cert remove"),
    to(Azproxy, "acme new-account", "acme account rotate"),
    to(Azproxy, "acme go-on", "acme resume"),
    to(Azproxy, "acme accounts", "acme account list"),
    to(Azproxy, "acme take-account", "acme account take"),
    to(Azproxy, "remove", "uninstall"),
    to(Azproxy, "rm", "uninstall"),
    to(Azproxy, "ls", "list"),
    to(Azproxy, "upgrade", "update"),
    to(Azproxy, "keygen", "key create"),
    to(Azctl, "block secret-rotate", "block secret rotate"),
    to(Azctl, "block rekey", "block key rotate"),
    to(Azctl, "bucket sweep", "bucket move clean"),
    to(Azctl, "image gc", "image clean"),
    to(Azctl, "image retire", "image revoke"),
    to(Azctl, "rollout halt", "rollout stop"),
    to(Azctl, "check", "verify chunks"),
    alone(Azctl, "verify", "verify objects"),
    to(Azctl, "selftest", "test storage"),
    to(Azctl, "speed", "test speed"),
    to(Azctl, "canary", "test canary"),
    to(Azctl, "watch", "alert run"),
    to(Azctl, "drives bans", "drive ban list"),
    to(Azctl, "drives ban", "drive ban"),
    to(Azctl, "drives unban", "drive unban"),
    to(Azctl, "drives delete-objects", "drive object delete"),
    to(Azctl, "drives", "drive"),
    to(Azctl, "revoke", "member revoke"),
    to(Azctl, "disks", "disk list"),
    to(Azctl, "disk state", "disk set --state"),
    to(Azctl, "disk weight", "disk set --weight"),
    to(Azctl, "reports all", "report list"),
    to(Azctl, "reports show", "report show"),
    to(Azctl, "reports add", "report add"),
    to(Azctl, "reports decide", "report decide"),
    alone(Azctl, "reports", "report list"),
    alone(Azctl, "report", "report daily"),
    to(Azctl, "providers types", "provider type list"),
    to(Azctl, "providers", "provider"),
    to(Azctl, "prices", "price"),
    to(Azctl, "payments", "payment"),
    to(Azctl, "approvers", "approver"),
    to(Azctl, "alerts silence expire", "alert silence remove"),
    to(Azctl, "alerts mute", "alert pause"),
    to(Azctl, "alerts unmute", "alert resume"),
    to(Azctl, "alerts", "alert"),
    to(Azctl, "secrets add-recipient", "secret recipient add"),
    to(Azctl, "secrets remove-recipient", "secret recipient remove"),
    to(Azctl, "secrets recipients", "secret recipient list"),
    to(
        Azctl,
        "secrets accept-recipients",
        "secret recipient accept",
    ),
    to(Azctl, "secrets", "secret"),
    to(Azctl, "release key new", "release key create"),
    to(Azctl, "release key forget", "release key remove"),
    to(Azctl, "dns forget", "dns remove"),
    to(Azctl, "pair forget", "pair remove"),
    alone(Azctl, "map draft", "map draft show"),
    to(Azctl, "map key init", "map key create"),
    // `map key` is the operator's own key; the payments service and the metadata group have keys of their own
    to(
        Azctl,
        "map end-key",
        "map payments-key revoke | map group-key revoke",
    ),
    Rename {
        program: Azctl,
        old: "map payments-key",
        follows: Follows::NoneOf(&["set", "revoke"]),
        new: "map payments-key set",
    },
    Rename {
        program: Azctl,
        old: "map group-key",
        follows: Follows::NoneOf(&["set", "revoke"]),
        new: "map group-key set",
    },
    to(Azctl, "voucher issue", "voucher create"),
    to(Azctl, "overflow up", "overflow start"),
    to(Azctl, "dev up", "dev start"),
    to(Azctl, "dev down", "dev stop"),
    to(Azctl, "dev stack up", "dev stack start"),
    to(Azctl, "dev stack down", "dev stack stop"),
    to(Azctl, "dev stack wipe", "dev stack delete"),
    to(Azdrive, "ls", "list"),
    to(Azdrive, "rm", "delete"),
    to(Azdrive, "backup prune", "backup clean"),
    to(Azdrive, "hook print", "hook show"),
    to(Azdrive, "keygen", "key create"),
    to(Azdrive, "cloud up", "cloud put"),
    to(Azdrive, "cloud down", "cloud get"),
    to(Azdrive, "cloud ls", "cloud list"),
    to(Azdrive, "cloud rm", "cloud delete"),
    to(Azdrive, "cloud rotate", "cloud key rotate"),
    to(Azdrive, "cloud gc", "cloud clean"),
    to(Azdrive, "cloud restore-status", "cloud restore status"),
    to(Azdrive, "cloud lockdown-cancel", "cloud lockdown stop"),
    // these two only said no
    to(Azdrive, "cloud sync", "sync"),
    to(Azdrive, "cloud share", "share"),
    to(Azdrive, "cloud operator", "operator"),
    to(Azdrive, "deliver journal", "deliver logs"),
    to(Azrun, "state", "status"),
    to(Azrun, "switch", "activate"),
    to(AzlinRelease, "check", "verify"),
];

/// A flag that has a new name, or is gone.
#[derive(Clone, Copy, Debug)]
pub struct OldFlag {
    pub program: Program,
    /// The command's words; empty: every command of the program.
    pub command: &'static str,
    pub flag: &'static str,
    /// What is written now; for the reader of a finding.
    pub instead: &'static str,
}

const fn flag(
    program: Program,
    command: &'static str,
    flag: &'static str,
    instead: &'static str,
) -> OldFlag {
    OldFlag {
        program,
        command,
        flag,
        instead,
    }
}

pub static OLD_FLAGS: &[OldFlag] = &[
    flag(Azci, "", "--dry", "--dry-run"),
    flag(Azci, "run", "--server", "--node"),
    flag(Azci, "run", "--runner", "--node"),
    flag(Azci, "remove", "--ssh", "uninstall --ssh USER@HOST"),
    flag(
        Azci,
        "update",
        "--apply",
        "update (which looks only with --dry-run)",
    ),
    flag(Azci, "update", "--publish", "release publish FILE"),
    flag(Azproxy, "update", "--check", "--dry-run"),
    flag(Azproxy, "update", "--rollback", "rollback --proxy NAME"),
    flag(Azproxy, "cert", "--acme", "cert issue"),
    flag(Azproxy, "cert", "--renew", "cert renew"),
    flag(Azproxy, "cert", "--cert", "cert set"),
    flag(Azproxy, "cert", "--new-account", "acme account rotate"),
    flag(Azproxy, "control-link", "--remove", "control-link remove"),
    flag(
        Azproxy,
        "deploy",
        "--key-env",
        "--key - (the value on the standard input)",
    ),
    flag(
        Azctl,
        "image gc",
        "--apply",
        "image clean (which looks only with --dry-run)",
    ),
    flag(Azctl, "map draft", "--discard", "map draft delete"),
    flag(Azctl, "dev down", "--wipe", "dev stack delete"),
    flag(Azdrive, "get", "--force", "--replace"),
    flag(Azdrive, "restore", "--force", "--replace"),
    flag(Azdrive, "restore", "--overwrite-confirm", "--confirm"),
    flag(Azdrive, "rm", "--force", "--if-exists"),
    flag(
        Azdrive,
        "put",
        "--create-only",
        "nothing: put replaces only with --replace",
    ),
];

/// Tools of the MCP servers: old name, new name.
pub static OLD_TOOLS: &[(&str, &str)] = &[
    ("azci_watch_github", "azci_forge_watch"),
    ("azproxy_sites", "azproxy_site_list"),
    ("azproxy_versions", "azproxy_site_show"),
];

/// Messages of the storage protocol: old name, new name. The numbers on the wire stay.
pub static OLD_MESSAGES: &[(&str, &str)] = &[
    ("delete", "object_delete"),
    ("cancel", "pack_cancel"),
    ("locate", "object_locate"),
    ("verify", "object_verify"),
    ("map", "map_get"),
    ("prices", "price_list"),
    ("refresh", "session_refresh"),
    ("lockdown", "account_lockdown"),
    ("head_cas", "head_set"),
    ("head_history", "head_list"),
    ("space_history", "space_history_set"),
    ("space_rekey", "space_key_rotate"),
    ("space_keys_get", "space_key_get"),
    ("grant_add", "grant_set"),
    ("grant_remove", "grant_revoke"),
    ("audit_config", "audit_get"),
    ("legal_hold", "hold_set"),
    ("log_read", "log_get"),
    ("is_member", "member_get"),
];

/// Flags that take a secret: the only value that may stand behind one is `-`, the standard input. Each with the command's words, empty for
/// every command of the program (`azproxy install --key FILE` names a file, `azproxy deploy --key` takes the key itself).
pub static SECRET_FLAGS: &[(Program, &str, &str)] = &[
    (Azctl, "", "--access-key"),
    (Azctl, "", "--secret-key"),
    (Azctl, "", "--ipmi-password"),
    (Azctl, "", "--token"),
    (Azproxy, "", "--token"),
    (Azproxy, "deploy", "--key"),
    (Azci, "", "--token"),
    (Azdrive, "", "--token"),
];

/// Environment variables that carried a secret into one of our programs.
pub static SECRET_VARIABLES: &[&str] = &[
    "AZCTL_ELSTER_PIN",
    "AZLIN_TURSO_TOKEN",
    "AZLIN_CACHE_ACCESS_KEY",
    "AZLIN_CACHE_SECRET_KEY",
    "AZLIN_SETUP_SECRET",
    "AZLIN_KEYCHAIN_PASSPHRASE",
    "AZCI_TURSO_TOKEN",
    "AZCI_TOOLS_TOKEN",
    "AZCI_MASTER_TOKEN",
    "AZCI_FROM_TOKEN",
    "AZCI_TO_TOKEN",
    "AZCI_CACHE_SIGN_KEY",
    "AZPROXY_SETUP_PASSWORD",
];
