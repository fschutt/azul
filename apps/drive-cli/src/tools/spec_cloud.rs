//! The rows of `azdrive cloud <command>` in the table of the commands: the account and the files of an
//! Azlin drive. They are in the same table as the others, so the
//! help, the completions, the man page and the reference say them too. The program that runs them is
//! [`crate::cloud`], with its own flags and its own words for usage (`azdrive cloud --help`); a test
//! there compares this table with that program.

use super::spec::{CommandSpec, FlagSpec};

/// The title of the group in the list of `azdrive --help` and in the reference.
pub static TITLE: &str = "Azlin cloud drive";

/// The one transport of the cloud commands. It is said in the help, in the reference and in
/// `azdrive cloud --help`.
pub static LIMITS: &str = "azdrive cloud sends every request over HTTPS, and every connection takes the \
hybrid key exchange groups. Its one transport is https; iroh is false in this build.";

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
    switch("no-refresh", "use the stored credentials as they are for this run"),
    switch(
        "allow-plain-secrets",
        "this computer lacks a keyring: keep the keys of the drive in the secrets file of the state folder, readable by this user only (any program of this user reads it). A command that would keep a key there stops and says so until this flag is given",
    ),
];

/// The command rows, in the order of the list.
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "cloud config",
        summary: "show the endpoints and folders in use and where each came from",
        usage: "cloud config",
        details: "Shows the endpoints and the folders this run would use, and where each value \
came from: a flag, the environment, the config file or a built-in default. It works from the \
settings of this computer and leaves the servers and the folders as they are.",
        flags: &[],
        examples: &["azdrive cloud config", "azdrive cloud config --json"],
    },
    CommandSpec {
        name: "cloud signup",
        summary: "make a new encrypted drive at the token server",
        usage: "cloud signup [--storage LINE] [--tier SIZE] [--name NAME] [--recovery-out FILE] [--operator NAME]",
        details: "Makes a new drive at the token server and encrypts it as it is made. The recovery \
code is shown once: on the screen, or in the file --recovery-out names, which only you can read. \
Keep it: the code alone recovers the drive. The path is tested first, and a path that fails the \
test stops the command before any drive is made. With --storage the account is opened on the storage \
servers of that azlin:// line, and --recovery-out is needed: the paper in that file brings the account \
back when every computer of it is lost. It also needs --name, the name that the people whom you let into \
your spaces read, and --device-name can name this computer. Both are sealed: no server can read them, and \
they cannot be changed later. A line with an invitation holds a secret, so it is read from \
standard input: --storage -",
        flags: &[
            valued("storage", "LINE", "open the account on these storage servers: the azlin:// line of the storage, or - for a line on standard input"),
            valued("tier", "SIZE", "the size of the drive; default 100GB"),
            valued("name", "NAME", "the name of the drive; default Azlin Storage. With --storage it is your own name"),
            valued("recovery-out", "FILE", "write the recovery code into this file"),
            valued("operator", "NAME", "the storage operator to sign up at, by its name or fingerprint; default: Azlin"),
        ],
        examples: &[
            "azdrive cloud signup --recovery-out ./recovery.txt",
            "azdrive cloud signup --storage 'azlin://203.0.113.7:12611/KEY?map=ROOT' --name Anna --recovery-out ./paper.txt",
            "azdrive cloud signup --storage - --name Anna --recovery-out ./paper.txt < invitation.txt",
        ],
    },
    CommandSpec {
        name: "cloud invite",
        summary: "make a join code for another device",
        usage: "cloud invite [--member NAME] [--code-file FILE --words WORDS [--new-device-name NAME]] [--out FILE]",
        details: "Makes a join code for another device. The code is a secret: whoever has it joins \
the drive once. It carries the key of an encrypted drive, sealed for the device that joins, so that \
device reads the files too. The code is printed, or with --out it goes into a file that only you \
can read. In an account on storage servers it goes the other way round: the new computer shows a code \
and six words (azdrive cloud join). The code comes in with --code-file, and the words that the new \
computer shows with --words. When they are the words of the code, the computer is let in, and the \
answer is a line that it needs. That line is no secret.",
        flags: &[
            valued("code-file", "FILE", "the file with the code that the new computer shows; - reads standard input"),
            valued("words", "WORDS", "the six words on the screen of the new computer"),
            valued("new-device-name", "NAME", "what your list of devices calls the new computer; it cannot be changed later"),
            valued("member", "NAME", "the member the code is for: a family of tokens of its own"),
            valued("out", "FILE", "write the code, or the line, into this file instead of printing it"),
        ],
        examples: &[
            "azdrive cloud invite --out ./join.txt",
            "azdrive cloud invite --code-file ./code.txt --words 'tamo rida pelo nuka sibo vera'",
        ],
    },
    CommandSpec {
        name: "cloud join",
        summary: "join the drive of a join code, or show a code to be let in",
        usage: "cloud join [--code-file FILE | -] [--out FILE]",
        details: "This device joins the drive of a join code. The code is read from a file, or from \
standard input with a dash. A code on the command line would show in ps and in the history of the \
shell, so it is refused there. Without --code-file this computer comes into an account on storage \
servers: it makes its keys, shows a code and six words, and waits for the line that `azdrive cloud \
invite` gives on a computer of that account. The line comes on standard input. After a quarter of an \
hour the code is too old. When a colleague has let this computer in, it counts a day later: run the \
command again then, and it goes on without a code.",
        flags: &[
            valued("code-file", "FILE", "the file with the join code"),
            valued("out", "FILE", "write the code and the words of this computer into this file (JSON) instead of showing them"),
        ],
        examples: &["azdrive cloud join --code-file ./join.txt", "azdrive cloud join"],
    },
    CommandSpec {
        name: "cloud devices",
        summary: "list the devices of your account on storage servers",
        usage: "cloud devices",
        details: "Lists your devices as the signed list of the account has them: since when each one is \
in, and whether it still has to wait. This computer reads and checks the list itself. The servers add the \
day on which each one was seen last, and say when two computers use the key of one device: then somebody \
may have copied it. It is for an account on storage servers.",
        flags: &[],
        examples: &["azdrive cloud devices --json"],
    },
    CommandSpec {
        name: "cloud status",
        summary: "show the drive, the credentials and the nodes of this device",
        usage: "cloud status",
        details: "Shows the drive this device is on, until when its credentials last, and the nodes \
it knows. It reads the state folder only.",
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
shown once: keep it, the code alone recovers the drive. Files that are in the drive already stay \
as they are. Only --yes encrypts; the default says what it would do.",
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
        summary: "get the drive key with the recovery code, or come back with the paper or two cards",
        usage: "cloud recover --code-file FILE | - | --paper FILE | --contacts FILE [--yes] [--recovery-out FILE]",
        details: "This device gets the key of the drive with the recovery code. The code is read \
from a file, or from standard input with a dash; a code on the command line is refused.\n\n\
In an account on storage servers the paper brings you back when every computer of yours is lost. So do \
the cards of two people (azdrive cloud way-back): put the text of both into one file. The first run takes \
every other device of yours out and lets this computer in, and it needs --yes for that. This computer \
then waits, two days with the paper and two weeks with the cards, so that somebody can say no when it is \
not you. Run the same command again after that time. It makes a new key and a new paper, for which \
--recovery-out names the file. The cards go on to work.",
        flags: &[
            valued("code-file", "FILE", "the file with the recovery code"),
            valued("paper", "FILE", "the file with the text of the paper; - reads standard input"),
            valued("contacts", "FILE", "the file with the texts of two cards; - reads standard input"),
            switch("yes", "take every other device of yours out"),
            valued("recovery-out", "FILE", "write the new paper into this file"),
        ],
        examples: &[
            "azdrive cloud recover --code-file ./recovery.txt",
            "azdrive cloud recover --paper ./paper.txt --yes",
            "azdrive cloud recover --contacts ./two-cards.txt --recovery-out ./new-paper.txt",
        ],
    },
    CommandSpec {
        name: "cloud way-back",
        summary: "make a new paper, or cards for three people who can bring you back",
        usage: "cloud way-back --recovery-out FILE | --cards-out FILE [--yes]",
        details: "Makes what brings you back when every device of yours is lost, in an account on storage \
servers. --recovery-out names the file for a new paper. --cards-out makes cards for three people whom you \
trust: for ./card.txt they are ./card.txt.1, ./card.txt.2 and ./card.txt.3. One card alone is worth \
nothing. Two together bring you back, and could also take over your account, so give each to another \
person. Print the files, then delete them. What one device alone has made counts after thirty days, \
because it could be a stolen one; what you had before counts until then. When something new waits \
already, --yes puts this in its place.",
        flags: &[
            valued("recovery-out", "FILE", "write a new paper into this file"),
            valued("cards-out", "FILE", "write three cards into files with this name and a number"),
            switch("yes", "also when others wait that would then never count"),
        ],
        examples: &["azdrive cloud way-back --recovery-out ./paper.txt --cards-out ./card.txt"],
    },
    CommandSpec {
        name: "cloud new-key",
        summary: "find your key with the paper, or make a new one",
        usage: "cloud new-key --paper FILE | --contacts FILE | [--recovery-out FILE] [--lock-others [--erase]] --yes",
        details: "For an account on storage servers, when a colleague has let this computer in and it does not have your key. As long as another \
device of yours is in the account, that one gives the key when you open AzDrive there. Otherwise --paper or --contacts finds it, also with a paper \
that does not count any more, and nothing is lost.\n\nWithout both the command makes a new key. The files that only you could open stay closed then, \
until you find a paper of yours and run the command again with it. Files that others have too open again. --recovery-out writes a new paper; without \
it the paper that you have stays the one that brings you back. Only --yes makes a key.",
        flags: &[
            valued("paper", "FILE", "the text of your paper; - reads standard input"),
            valued("contacts", "FILE", "the texts of the cards of two people, one below the other; - reads standard input"),
            valued("recovery-out", "FILE", "the new paper; only this user can read the file"),
            switch("lock-others", "take every other device of yours out with it, for example a stolen phone that has the key"),
            switch("erase", "these devices also delete the files of the account, a day later"),
            switch("yes", "do it"),
        ],
        examples: &["azdrive cloud new-key --paper ./paper.txt", "azdrive cloud new-key --recovery-out ./new-paper.txt --yes"],
    },
    CommandSpec {
        name: "cloud sign-out",
        summary: "sign out on this computer and delete its keys",
        usage: "cloud sign-out --yes [--leave-uploads] [--closed]",
        details: "For a computer that you sell or give away, in an account on storage servers. It takes itself \
out of the account and deletes its keys and what it has seen of the storage. The files in your folders \
stay. When some files have not reached the storage yet, nothing is done and it says how many. Another \
device of yours, your paper or your cards let you in again. For a computer that is gone, use azdrive cloud \
lockdown on another one.",
        flags: &[
            switch("yes", "do it"),
            switch("leave-uploads", "also when some files have not reached the storage; your other devices never get them"),
            switch("closed", "also when the storage says that the account is closed, and shows no proof"),
        ],
        examples: &["azdrive cloud sign-out --yes"],
    },
    CommandSpec {
        name: "cloud rotate",
        summary: "lock the drive down and make a new drive key",
        usage: "cloud rotate --yes [--out FILE]",
        details: "For the day you think the drive was taken. It locks the drive down: every other \
device, key and link is revoked. Then it makes a new drive key. The new recovery code is shown \
once. Run azdrive cloud reencrypt afterwards. The keys change only with --yes.",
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
erased for good once every file is done; one unreadable file keeps them all.",
        flags: &[
            switch("erase-old-versions", "erase the old versions when every file is done"),
            switch("yes", "confirm the erasing"),
        ],
        examples: &["azdrive cloud reencrypt", "azdrive cloud reencrypt --erase-old-versions --yes"],
    },
    CommandSpec {
        name: "cloud packs",
        summary: "tidy the packs that small files share",
        usage: "cloud packs",
        details: "Small files share packs. This clears up the uploads that a crash left half done, \
and repacks the packs that are less than half live. The old packs leave the drive after 90 days, \
like every old version.",
        flags: &[],
        examples: &["azdrive cloud packs"],
    },
    CommandSpec {
        name: "cloud leaving",
        summary: "show the old versions and deleted files that leave the drive next",
        usage: "cloud leaving [--keep | --go-on | --clean]",
        details: "The drive keeps old versions and deleted files for 90 days. Then they leave it, \
and their space is free again. This lists what leaves in the next week. An idle AzDrive \
deletes what is past its time every day; on a server run --clean once a day.\n\n\
What a link opens stays as long as the link. The 90 days begin with the first cleaning that sees \
the change, and the deleting starts 90 days after the last change that an older version of the \
programs made.",
        flags: &[
            switch("keep", "keep everything for 90 days more"),
            switch("go-on", "take --keep back"),
            switch("clean", "delete what is past its time now"),
        ],
        examples: &["azdrive cloud leaving", "azdrive cloud leaving --clean"],
    },
    CommandSpec {
        name: "cloud mail-server",
        summary: "let your own mail server store a copy of each mail",
        usage: "cloud mail-server [<file|-> --out FILE [--domain DOMAIN [--host HOST]] | --domain DOMAIN [--host HOST] | [REQUEST | --domain DOMAIN] --end --yes]",
        details: "Lets a mail server of your own put a copy of each mail into the drive, in an account on storage servers. On the server, \
azdrive deliver key prints one line with its public key; that line is no secret, and it comes in as a file or on standard input. The server \
can put mails into its mailbox in the drive, and it can read nothing there. --out gets one line for AzWorkspace, which writes the \
settings on the server. This line is a secret: whoever has it can sign in as this server. So it goes into a file that only you can read. The \
command a second time for the same server gives it a new key: the mailbox stays, and the key before does not count any more.\n\n\
Without more words it lists the mail servers. REQUEST --end --yes takes one out: it stores no mail any more, and the mails that are there stay. \
REQUEST is the first eight digits in the list; AzWorkspace shows the same ones.\n\n\
--domain writes into the signed log of the team where the mail server of these addresses is. Then everybody's AzMail finds it. Only an owner or \
an admin can do that. The server has a name at the domain, because AzMail gives a password to no other one. A team with addresses at two domains \
gives the command once for each. The servers of the storage can read it, and it stays in the log for good. --domain DOMAIN --end --yes says that \
there is no server for these addresses any more, and --end --yes alone says it of all; the last server that is taken out says that too.",
        flags: &[
            valued("out", "FILE", "the file for the line that AzWorkspace takes"),
            valued("domain", "DOMAIN", "the part of the addresses behind the @, for example example.org"),
            valued("host", "HOST", "the name of the mail server, at the domain; without it mail.DOMAIN"),
            switch("end", "take the mail server out"),
            switch("yes", "confirm it"),
        ],
        examples: &["azdrive cloud mail-server ./sender.txt --out ./for-azworkspace.txt --domain example.org", "azdrive cloud mail-server", "azdrive cloud mail-server 49c1a0b2 --end --yes"],
    },
    CommandSpec {
        name: "cloud people",
        summary: "the people of your account on storage servers: list, invite, let in, remove",
        usage: "cloud people [invite --name NAME [--mail ADDRESS] [--as member|guest] --out FILE | let-in --code-file FILE [--words WORDS] [--out FILE] | \
withdraw PERSON --yes | role PERSON ROLE --yes | suspend PERSON --yes | resume PERSON --yes | remove PERSON --yes | come --invitation FILE --recovery-out FILE [--out FILE] \
--yes | come --code-file FILE | come --end --yes]",
        details: "Without more words it lists the people as the signed list of the account has them. PERSON is a name in it, or the first eight \
digits of a number. The role is owner, admin, member or guest.\n\nSomebody comes in with three texts. invite writes a line into a file. The line is \
a secret, so send it to that person alone. The other person runs people come --invitation on a computer that is in no account: it shows six words, \
writes the answer for you and the paper that brings this person back when the computer is lost. let-in shows the six words of the answer. When the \
other person reads the same ones to you, give them with --words, and send the text that you get. people come --code-file ends it. The answer and the \
last text are no secret. When somebody changes the account in between, run let-in again with the same answer.\n\nsuspend locks every device of a \
person out, and resume lets the person go on with the devices, groups and rights of before. An owner or an administrator of the whole account does \
that. An order that waits says from when on it counts, and the list shows it until then.",
        flags: &[
            valued("name", "NAME", "what the people of the account read; no server can read it, and it cannot be changed later"),
            valued("mail", "ADDRESS", "the address to which the invitation goes, for the list"),
            valued("as", "ROLE", "member or guest: as what the person is invited"),
            valued("code-file", "FILE", "the text of the other person; - reads standard input"),
            valued("words", "WORDS", "the six words that the other person has read to you"),
            valued("invitation", "FILE", "the line that you got; - reads standard input"),
            valued("recovery-out", "FILE", "the paper of the person who comes in; only this user can read the file"),
            valued("out", "FILE", "write the line or the text into this file"),
            switch("end", "forget the invitation that was begun on this computer"),
            switch("yes", "do it"),
        ],
        examples: &[
            "azdrive cloud people",
            "azdrive cloud people invite --name Bob --out ./for-bob.txt",
            "azdrive cloud people come --invitation ./for-bob.txt --recovery-out ./paper.txt --out ./answer.txt --yes",
            "azdrive cloud people let-in --code-file ./answer.txt --words 'tamo rida pelo nuka sibo vera' --out ./welcome.txt",
        ],
    },
    CommandSpec {
        name: "cloud git-remote",
        summary: "git's remote helper over the drive index",
        usage: "cloud git-remote <remote> <url>",
        details: "Speaks git's remote helper protocol over the drive index. The program \
git-remote-azlin runs it for git clone azlin::drive://<drive id>; git starts it.",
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
        summary: "get new credentials and the node list at once",
        usage: "cloud refresh",
        details: "Gets new credentials and the list of nodes from the token server at once, ahead of \
the next command that finds them due. On storage servers the answer also says when the paid time of the \
account ends; after a payment this command takes that line away.",
        flags: &[],
        examples: &["azdrive cloud refresh"],
    },
    CommandSpec {
        name: "cloud transport",
        summary: "show which transport the requests take and why",
        usage: "cloud transport [--parallel N]",
        details: "Shows how requests reach the drive and why. This program sends every request over \
https, so it says iroh in this build: false.",
        flags: &[valued("parallel", "N", "how many requests the drive runs at once")],
        examples: &["azdrive cloud transport"],
    },
    CommandSpec {
        name: "cloud up",
        summary: "upload a file through the encryption and the drive index",
        usage: "cloud up <file> [--key KEY]",
        details: "Uploads a file through the encryption and the drive index. The file is read in \
parts: a big one goes up in parts, and can be resumed. An Azlin drive is encrypted, so this device \
first shows that the drive is: a drive that fails the proof (a new one, one of another format, a \
bucket that hides its key files) is refused, and the bucket stays as it was.",
        flags: &[valued("key", "KEY", "the name in the drive; default uploads/<the name of the file>")],
        examples: &["azdrive cloud up ./report.pdf --key reports/2026.pdf"],
    },
    CommandSpec {
        name: "cloud down",
        summary: "download a file, decrypted",
        usage: "cloud down <key> <file> [--yes]",
        details: "Downloads the file of the drive that has the name <key> into <file>. It is \
decrypted a segment at a time. A file that is there stays: only --yes replaces it.",
        flags: &[switch("yes", "replace the file that is there")],
        examples: &["azdrive cloud down reports/2026.pdf ./report.pdf"],
    },
    CommandSpec {
        name: "cloud ls",
        summary: "list the files under a prefix",
        usage: "cloud ls [prefix]",
        details: "Lists the files of the drive whose names start with the prefix; with the prefix \
left out, all of them.",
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
        summary: "refused: the sync of AzDrive takes a folder through the encryption",
        usage: "cloud sync",
        details: "Refused, and it exits 1. An Azlin drive is always encrypted, and the sync of AzDrive \
goes through the encryption: use the sync of AzDrive for a folder.",
        flags: &[],
        examples: &[],
    },
    CommandSpec {
        name: "cloud share",
        summary: "say who has your files, give them to somebody, or take them away",
        usage: "cloud share [PERSON --as viewer|editor|manager | PERSON --end --yes]",
        details: "For an account on storage servers. Without more words it says with whom the files are shared. PERSON is a name in the list of \
azdrive cloud people, or the first eight digits of a number. A new manager counts a day later, and until then another manager can stop it. With \
--end the storage gives that person nothing more, and the files that are saved from then on get a new key; what the person has copied stays \
there.\n\nFor a drive of the token server it is refused, and it exits 1: such a drive is always encrypted, and Share in AzDrive goes through the \
encryption.",
        flags: &[
            valued("as", "ROLE", "viewer reads, editor writes too, manager also says who else has the files"),
            switch("end", "take the files away from this person"),
            switch("yes", "do it"),
        ],
        examples: &["azdrive cloud share", "azdrive cloud share Bob --as editor"],
    },
    CommandSpec {
        name: "cloud lockdown",
        summary: "revoke every other device, key and link of the drive",
        usage: "cloud lockdown --yes [--erase]",
        details: "Revokes every other device, key and public link of the drive at once. This device \
goes on with new credentials; every other one must join again. Only --yes revokes. In an account on storage \
servers --erase also tells the others to delete the files of the account that lie on them. That counts a \
day later, and until then a device of yours that is in the account can stop it.",
        flags: &[
            switch("yes", "do it"),
            switch("erase", "the other devices also delete the files of the account, a day later"),
        ],
        examples: &["azdrive cloud lockdown --yes"],
    },
    CommandSpec {
        name: "cloud lockdown-cancel",
        summary: "cancel a lockdown that waits for the recovery code",
        usage: "cloud lockdown-cancel --code-file FILE | -",
        details: "Cancels a pending lockdown that was made with the recovery key. The recovery code \
signs the cancel: the token of this device needs that signature. The code is read from a file, or \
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
        name: "cloud operator",
        summary: "add, list and remove storage operators other than Azlin",
        usage: "cloud operator list | add CARD [--yes] | remove NAME [--yes] | test [ADDRESS] | prices NAME",
        details: "A storage operator sells drives from its own servers. It gives you a card: a file, or a \
link that starts with azlin-operator:. The short form of the command is azdrive operator.\n\n\
add shows the name, the address and the fingerprint of the card. Compare the fingerprint with the one the \
operator tells you, then add it with --yes. CARD is the file, the link, or a dash for standard input. A newer \
card of the same operator replaces the older one.\n\n\
Drives of an operator work like your other drives: sign up with cloud signup --operator NAME, or join with a \
code. Their requests go to the hosts on the card only.\n\n\
remove takes an operator off this computer. With drives of it on this computer it asks for --yes: they stop \
until the card is added again.\n\n\
test adds the test cluster of this computer (azctl dev up). prices shows the prices an operator has signed.",
        flags: &[switch("yes", "do it")],
        examples: &[
            "azdrive cloud operator add ./operator-card.json",
            "azdrive cloud operator add ./operator-card.json --yes",
            "azdrive cloud operator list",
            "azdrive cloud operator test",
        ],
    },
    CommandSpec {
        name: "cloud gc",
        summary: "delete the blobs that sit outside every sync index",
        usage: "cloud gc <prefix> | cloud gc --azlin [--grace-hours HOURS] [--dry-run]",
        details: "Deletes the blobs under the prefix that sit outside every sync index and are past \
the grace time. With --azlin it takes the two prefixes of the Azlin apps. With --dry-run it \
says what it would delete and keeps every blob; it is the only command that reads --dry-run.",
        flags: &[
            switch("azlin", "the two prefixes of the Azlin apps, instead of one"),
            valued("grace-hours", "HOURS", "keep blobs younger than this; default 24"),
            switch("dry-run", "say what would be deleted and keep every blob"),
            valued("parallel", "N", "how many requests the drive runs at once"),
        ],
        examples: &["azdrive cloud gc --azlin --dry-run"],
    },
];
