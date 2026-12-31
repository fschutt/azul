//! The text of `azdrive cloud --help`: the commands and the flags of every one of them. The rows of
//! the table of the program ([`crate::tools::spec`]) say the same things one verb at a time; a test
//! compares the two lists of verbs.

pub(super) static USAGE: &str = "\
azdrive cloud - the Azlin cloud client: the account and the files of your Azlin drive

usage: azdrive cloud [flags] <command> [arguments]

(azdrive cloud sends every request over HTTPS, and every connection takes the hybrid key
 exchange groups: https is its one transport, and iroh is false in this build.)

commands:
  config                         the effective endpoints and folders, and where each value came
                                 from (a flag, the environment, the config file, a built-in default)
  signup [--tier T] [--name N] [--recovery-out F] [--operator O]
                                 a new drive at the token server, or at that of the storage
                                 operator O (dev servers: POST /v1/drives),
                                 encrypted as it is made: its RECOVERY CODE shows once (or goes
                                 into F, readable by you only)
  signup --storage L --name N --recovery-out F
                                 the same on storage servers: L is their azlin:// line, N is what
                                 the people whom you let in read (--device-name: this computer)
  invite [--member M] [--out F]  a join code for another device (a member token family of its own;
                                 it holds a secret: --out writes it to a file only you can read)
  invite --code-file F --words W [--new-device-name N] [--out F]
                                 an account on storage servers: lets in the computer whose code is in
                                 the first F when W are its six words, and gives the line for it
  join [--out F]                 this computer shows its code and six words for `invite`, and waits
                                 for the line on standard input
  join --code-file F | -         this device joins the drive of a code (- reads stdin; a code on the
                                 command line would show in ps and in the shell's history)
  status                         this device's drive, credentials and node list (read from the state folder)
  devices                        your devices in an account on storage servers
  encryption                     whether the drive is encrypted and this device keeps its key
  encrypt --yes [--out F]        encrypts the drive from this device: its keys, and its RECOVERY
                                 CODE, shown once (--out writes it to a file only you can read)
  unlock                         the drive key from this device's own wrap in the bucket
  recover --code-file F | -      this device gets the drive key with the recovery code (F or
                                 stdin; a code on the command line is refused)
  recover --paper F | --contacts F [--yes] [--recovery-out F]
                                 an account on storage servers, when every computer is lost: lets
                                 this one in with the paper (and once more after two days) or with
                                 the cards of two people (two weeks); every other device is out
  way-back --recovery-out F | --cards-out F [--yes]
                                 an account on storage servers: a new paper, or cards for three
                                 people, two of whom together can bring you back
  new-key --paper F | --contacts F | [--recovery-out F] [--lock-others [--erase]] --yes
                                 an account on storage servers, when a colleague has let this
                                 computer in and no other one of yours is left: finds your key
                                 with the paper or the cards, or makes a new one
  sign-out --yes [--leave-uploads] [--closed]
                                 an account on storage servers: this computer goes out of it and
                                 deletes its keys; the files in your folders stay
  rotate --yes [--out F]         \"I was hacked\": locks the drive down (every other device, key and
                                 link), then a new drive key; the new RECOVERY CODE shows once
  reencrypt [--erase-old-versions --yes]
                                 after rotate: every file into a new object (recommended);
                                 with --erase-old-versions --yes the old versions - the objects the
                                 old key still opens - are erased for good once it is done; one
                                 unreadable file keeps them all
  packs                          the packs small files share: uploads a crash left half done
                                 cleared up, packs under half live repacked
  leaving [--keep | --go-on | --clean]
                                 the old versions and deleted files that leave the drive in the
                                 next week, after 90 days. --keep keeps everything for 90 days
                                 more, --go-on takes that back, --clean deletes what is past its
                                 time now (an idle AzDrive does it every day)
  mail-server <file | -> --out F lets your own mail server put a copy of each mail into the drive of
                                 an account on storage servers. The file has the line of `azdrive
                                 deliver key` on the server; F gets the line for AzWorkspace, a
                                 secret that only you can read. Once more: a new key, same mailbox.
                                 mail-server alone lists the servers; mail-server REQUEST --end
                                 --yes takes one out, and the mails that are there stay.
                                 --domain D [--host H] tells everybody's AzMail where the server
                                 of the addresses in D is (H, a name below D; without it mail.D);
                                 --domain D --end --yes takes that back
  people                         who is in an account on storage servers. people invite --name N
                                 --out F invites somebody: F gets a line that is a secret. That
                                 person runs people come --invitation F --recovery-out P --yes,
                                 you run people let-in --code-file F [--words W], and people come
                                 --code-file F ends it. Also people withdraw | role | suspend |
                                 resume | remove PERSON
  git-remote <remote> <url>      git's remote helper over the drive index (git-remote-azlin
                                 runs it for `git clone azlin::drive://<drive id>`)
                                 (encryption .. git-remote: builds with the feature `encryption`)
  info                           the token server's view of the drive
  refresh                        new credentials and node list at once
  transport                      which transport requests take (iroh or https) and why
  up <file> [--key K]            uploads a file (default key uploads/<file name>) through the
                                 encryption and the drive index; an Azlin drive is encrypted, so a
                                 drive that fails the proof of this device (a new one, one of
                                 another format, a bucket that hides its key files) is refused:
                                 the bucket stays as it was
                                 (up, down, ls, rm)
  down <key> <file> [--yes]      downloads an object (decrypted, a segment at a time); a file that
                                 is there stays unless --yes replaces it
  ls [prefix]                    lists the files under a prefix
  rm <key>                       deletes a file
  sync, share                    refused: AzDrive's sync and Share take an Azlin drive through
                                 the encryption. In an account on storage servers share says who
                                 has your files; share PERSON --as viewer|editor|manager gives
                                 them, share PERSON --end --yes takes them away
  lockdown --yes [--erase]       revokes every other device, key and link of the drive; with
                                 --erase they also delete its files a day later (an account on
                                 storage servers)
  lockdown-cancel --code-file F | -
                                 cancels a pending recovery-key lockdown (the recovery code signs)
  restore <prefix> --as-of T     restores objects as they were at T (RFC 3339)
  restore-status <id>            a restore's progress
  operator list | add <card|link|-> [--yes] | remove <name> [--yes] | test [address] | prices <name>
                                 storage operators other than Azlin. add shows the name, the address
                                 and the fingerprint of a card (a file, a link azlin-operator:...,
                                 stdin) and takes it with --yes; test adds the test cluster of this
                                 computer (azctl dev up); prices shows the signed prices
                                 (short: azdrive operator ...)
  gc <prefix> | gc --azlin [--grace-hours H] [--dry-run]
                                 deletes blobs outside every sync index (past H hours, default 24)

flags (every one also has an environment variable; flag > environment > config file > default):
  (azdrive cloud as shipped talks to the live token server: --profile, --token-url and --s3-url, their
   variables and the config file's endpoints are read by a test build only, --features test-hooks;
   so are --iroh-node and --iroh-addr and their variables: a shipped build dials the nodes the
   token server's list names)
  --config F        the shared config file (AZLIN_CONFIG; default ~/.azlin/config.json)
  --profile P       local | trial | production (AZLIN_PROFILE; config endpoints.profile)
  --token-url U     the token server (AZLIN_TOKEN_URL, also AZLIN_TOKEN_SERVER)
  --s3-url U        the S3 endpoint, over the drive's own (AZLIN_S3_URL)
  --meet-url U      the meeting server (AZMEET_WORKER)
  --relay R         off | default | a relay address (AZMEET_RELAY)
  --transport T     auto | iroh | https (AZCLOUD_TRANSPORT)
  --iroh-node ID    the node to dial over iroh (AZLIN_IROH_NODE), --iroh-addr IP:PORT (AZLIN_IROH_ADDR);
                    test builds only
  --state-dir D     this device's state folder (AZCLOUD_HOME; default <OS config folder>/azcloud)
  --data-dir D      the data root of the Azlin apps (AZLIN_DATA)
  --azlin-home D    the .azlin folder (AZLIN_HOME; default ~/.azlin)
  --drive ID        which drive of the state folder (default the current one)
  --device-name N   this device's name the first time (AZCLOUD_DEVICE)
  --no-refresh      use the stored credentials as they are for this run
  --allow-plain-secrets
                    this computer lacks a keyring: keep the drive's keys in the state folder's
                    secrets file (readable by this user only; any program of this user reads
                    it). A command that would keep a key there stops and says so until this
                    flag is given
  --json            one JSON object on stdout
";
