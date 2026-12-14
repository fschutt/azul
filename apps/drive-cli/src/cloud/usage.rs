//! The text of `azdrive cloud --help`: the commands and the flags of every one of them. The rows of
//! the table of the program ([`crate::tools::spec`]) say the same things one verb at a time; a test
//! compares the two lists of verbs.

pub(super) static USAGE: &str = "\
azdrive cloud - the Azlin cloud client: the account and the files of your Azlin drive

usage: azdrive cloud [flags] <command> [arguments]

(Unlike the azcloud this program replaced, azdrive cloud sends every request over HTTPS with the
 hybrid key exchange groups only: it has no S3 over iroh and no classical key exchange fallback.)

commands:
  config                         the effective endpoints and folders, and where each value came
                                 from (a flag, the environment, the config file, a built-in default)
  signup [--tier T] [--name N] [--recovery-out F]
                                 a new drive at the token server (dev servers: POST /v1/drives),
                                 encrypted as it is made: its RECOVERY CODE shows once (or goes
                                 into F, readable by you only)
  invite [--member M] [--out F]  a join code for another device (a member token family of its own;
                                 it holds a secret: --out writes it to a file only you can read)
  join --code-file F | -         this device joins the drive of a code (- reads stdin; a code on the
                                 command line would show in ps and in the shell's history)
  status                         this device's drive, credentials and node list (no network)
  encryption                     whether the drive is encrypted and this device keeps its key
  encrypt --yes [--out F]        encrypts the drive from this device: its keys, and its RECOVERY
                                 CODE, shown once (--out writes it to a file only you can read)
  unlock                         the drive key from this device's own wrap in the bucket
  recover --code-file F | -      this device gets the drive key with the recovery code (F or
                                 stdin, never the command line)
  rotate --yes [--out F]         \"I was hacked\": locks the drive down (every other device, key and
                                 link), then a new drive key; the new RECOVERY CODE shows once
  reencrypt [--erase-old-versions --yes]
                                 after rotate: every file into a new object (recommended);
                                 with --erase-old-versions --yes the old versions - the objects the
                                 old key still opens - are erased for good once it is done, and
                                 never while a file could not be read (it has no --dry-run)
  packs [--grace-days D]         the packs small files share: uploads a crash left half done
                                 cleared up, packs under half live repacked, retired packs
                                 deleted D days after they were retired (default 30)
  mail-drop [--classic] [--cloudflare-account ID --cloudflare-token-file F] [--worker W]
                                 incoming mail for the encrypted drive: its hybrid drop key
                                 (suite 5, ML-KEM-1024); with your Cloudflare account and API
                                 token, set on your mail Worker (default azlin-mail-worker; the
                                 token goes to Cloudflare only). --classic gives the AZD1 key
                                 (X25519 only) to a Worker that does not read the record
  git-remote <remote> <url>      git's remote helper over the drive index (git-remote-azlin
                                 runs it for `git clone azlin::drive://<drive id>`)
                                 (encryption .. git-remote: builds with the feature `encryption`)
  info                           the token server's view of the drive
  refresh                        new credentials and node list now
  transport                      which transport requests take (iroh or https) and why
  up <file> [--key K]            uploads a file (default key uploads/<file name>) through the
                                 encryption and the drive index; an Azlin drive is encrypted, so a
                                 drive this device cannot show to be (a new one, an older one, a
                                 bucket that hides its key files) is refused: nothing is written
                                 (up, down, ls, rm)
  down <key> <file>              downloads an object (decrypted, a segment at a time)
  ls [prefix]                    lists the files under a prefix
  rm <key>                       deletes a file
  sync, share                    refused: the command line does not take an Azlin drive through
                                 the encryption for these yet (AzDrive's sync and Share do)
  lockdown --yes                 revokes every other device, key and link of the drive
  lockdown-cancel --code-file F | -
                                 cancels a pending recovery-key lockdown (the recovery code signs)
  restore <prefix> --as-of T     restores objects as they were at T (RFC 3339)
  restore-status <id>            a restore's progress
  gc <prefix> | gc --azlin [--grace-hours H] [--dry-run]
                                 deletes blobs no sync index names (older than H, default 24)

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
  --no-refresh      do not renew credentials first
  --allow-plain-secrets
                    this computer has no keyring: keep the drive's keys in the state folder's
                    secrets file (readable by this user only; any program of this user reads
                    it). Without it a command that would keep a key there stops and says so
  --json            one JSON object on stdout
";
