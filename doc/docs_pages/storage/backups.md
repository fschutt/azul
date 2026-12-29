# Backups

## What it is

Two kinds of backup belong to Storage Server. The first protects your cluster: an encrypted off-site copy of all stored data, and a daily encrypted export of the control database. The second protects your own servers: `azdrive` seals files and database dumps on a server and uploads them to a drive, so that a stolen backup host cannot read old backups.

## How it works

The off-site copy. Each server copies every committed object, which is ciphertext, and its metadata snapshots to a storage server of another provider, a few minutes behind. The target can be any WebDAV server. Once a day the control database is exported, encrypted to your recipients and put in the same copy. A server cannot open an export it made. `azctl check` turns red and an alert goes out when the copy falls behind.

The copy at another provider matters. One provider failing or suspending your account then cannot take both the servers and the copy.

`azdrive`. A backup host holds only a public key and seals every backup before it leaves the computer. Only the private key reads a backup, also one the host made an hour ago. The private key stays on your own computer.

## Set up

1. Make an account for the copy at a provider other than the server's, with a folder for it. The target needs these things:
   - WebDAV with `PUT`, `GET`, `DELETE`, `MKCOL`, `PROPFIND` and `MOVE`.
   - Basic authentication over https.
   - A certificate that the servers trust. A target under another certificate authority needs its root named in the secrets store as `offsite.roots`.
   - Room for the stored bytes and the exports. A full target answers `507 Insufficient Storage`, and the alert for a late copy follows.

2. Put the target into the secrets store. The password is typed or piped, never put on the command line:

   ```bash
   azctl secrets set trial/offsite.url https://dav.example.net/azlin/
   azctl secrets set trial/offsite.user <user>
   azctl secrets set trial/offsite.password -
   ```

3. Try the target. The export probes it first and refuses a server it cannot use, with the reason:

   ```bash
   azctl --env trial backup export --offsite
   ```

4. Register servers with the target. `server add` writes the target into the server's configuration and refuses to run without one. `--no-offsite` skips the copy for a server on purpose.

5. Schedule a daily export on your computer as well. This writes a launchd agent (macOS) or a systemd user timer:

   ```bash
   azctl backup schedule
   ```

## Use it

Look at the copy:

```bash
azctl offsite status --node s1
azctl check
```

`offsite status` shows the lag, what was copied, the last error and the progress of a restore.

Prove that a backup restores. Open an export and check every table of it:

```bash
azctl backup drill --from turso-trial-2026-12-19.azlb
```

Run the restore drill before the first customer. It proves both halves, the control database export and the object copy, on a scratch server while the first server stays untouched:

1. Store test files in a drill account and delete one of them again.
2. Wait until `azctl offsite status` shows a lag of a few seconds and no error.
3. Run `azctl backup export --offsite` and `azctl backup drill --from <export>`.
4. Boot a scratch server in place of the first one: `azctl server add --name s1b --replace s1 ...`, then restore the objects:

   ```bash
   azctl offsite restore --node s1b --wait
   ```

5. Read the files back and compare them. The deleted file must stay deleted.

Repair one object from the copy when its chunks no longer read:

```bash
azctl offsite repair --node s1 --bucket <bucket> --key <key> --dry-run
azctl offsite repair --node s1 --bucket <bucket> --key <key>
```

Restore a whole server from the copy:

```bash
azctl offsite restore --node s1b --wait
```

`--wait` waits until the restore is done and then announces it to the devices of every restored bucket. Without `--wait`, run `azctl offsite announce --node s1b` afterwards. Devices that meet an older state take it as this restore and send again what is missing.

Restore the control database into a fresh environment:

```bash
azctl backup restore --from <export> --into-env <env>
```

An export that a server made is signed with the key of that server. The first try restores nothing. It names the key and the server, or says that nothing proves whose key it is. When it is the server that makes your exports, repeat the command with the key:

```bash
azctl backup restore --from <export> --into-env <env> --maker <key>
```

AzCtl asks the same question in its window: **Go live**, **Backups**, **Restore**.

<!-- scene: backups-restore-drill -->

**Backups of your own servers.**

1. Make a key pair on your own computer. Keep `backups.key` off servers. If it is lost, nobody can read the backups.

   ```bash
   azdrive keygen backups
   ```

2. In AzDrive, right-click the drive and choose **Backup servers**. Enter the name of the server and choose a folder. AzDrive writes `drive.json` and `credentials.json` into it. The operator of the storage can write the same files:

   ```bash
   azctl key create --bucket <bucket> --perms wo --prefix backups/web1 --backup-host ./web1
   ```

3. Copy both files and `backups.pub` to the server, and sign in there:

   ```bash
   azdrive login --from-link ./drive.json --credentials ./credentials.json --recipient ./backups.pub
   ```

The key in these files adds new backups to the folder `backups/web1/` and does nothing else. The storage servers refuse to read, list, replace or delete with it. To end it, choose **Remove** beside the server in the same dialog.

Old backups are removed from your own computer, because the server's key cannot:

```bash
azdrive backup prune web1-3f9a2c-postgres-shop --folder backups/web1 --keep-daily 7 --keep-weekly 4 --all-servers
```

The rules count a backup only if it arrived on the day its name says. `prune` leaves every other one where it is and names it. After a break-in on the server, end its key first, then check the backups with `azdrive backup verify`, and remove old ones last.

At another S3 provider the same dialog shows the policy for a key that you make there. Turn on versions in that bucket: other providers let the key write over a backup.

Back up a database. `azdrive backup db` runs the dump tool that is installed on the host and uploads its output. Passwords come from a file (`--password-file`) or from the tool's own config such as `.pgpass`, never from the command line:

```bash
azdrive backup db postgres shop --user shop
```

On your own computer, look at the backups and check them:

```bash
azdrive backup list web1-3f9a2c-postgres-shop --folder backups/web1
azdrive backup verify web1-3f9a2c-postgres-shop --folder backups/web1 --secret-file backups.key
```

`backup verify` runs where `backups.key` lives and checks every chunk. `backup prune` removes only backups that `azdrive` made.

Restore into a new database. The restore reads and checks the backup first. An existing target is refused with exit status 73 unless you add `--overwrite-confirm <name>`:

```bash
azdrive restore db postgres web1-3f9a2c-postgres-shop --folder backups/web1 --to shop_sample --user restorer --secret-file backups.key
```

The SQL of a backup runs with the rights of the database user. So the restore wants a user for the restored database alone, and refuses one that reaches other databases. On PostgreSQL, `CREATE ROLE restorer LOGIN CREATEDB` is enough. The restored database belongs to that role. Before the role restores another database, run `REASSIGN OWNED BY restorer TO shop;` as an administrator in each database it restored. On MySQL and MariaDB, `GRANT ALL ON shop_sample.*` is enough. `--with-access-to-other-databases` restores as an administrator, for a backup from a computer you trust.

Prove that a backup restores. The backup goes into a scratch database that is counted and removed:

```bash
azdrive backup verify web1-3f9a2c-postgres-shop --folder backups/web1 --restore-test --user tester --secret-file backups.key
```

Back up a folder. Only new and changed files are uploaded. The second command runs on your own computer:

```bash
azdrive backup dir /srv/www --set www
azdrive restore dir www --folder backups/web1 --to /srv/www-restored --secret-file backups.key
```

`restore dir` compares every file with its SHA-256 before the folder gets its name. A folder that is there is refused unless you add `--force`, which renames the old one and keeps it. `--at 2026-12-20` restores the state of that day.

Find the databases on a host and schedule a nightly job:

```bash
azdrive backup detect
azdrive hook install nightly --at 03:15 -- backup db postgres shop
sudo azdrive hook install nightly --run-as postgres --yes -- backup db postgres shop
azdrive hook status
```

`hook install` uses launchd on macOS, systemd when it runs, and cron otherwise. Without `--yes` it prints the files and commands. For containers, `azdrive hook print` prints a Kubernetes CronJob, a Compose sidecar or a `docker run` line.

Files and streams fit into a pipe:

```bash
pg_dump mydb | azdrive put - backups/mydb/$(date +%F).dump
```

## Reference

- `backup export [--offsite] [--to <url>] [--dir <folder>] [--out <file>]`, `backup schedule`, `backup drill --from <file>`, `backup restore --from <file> --into-env <env> [--maker <key>] [--token-master-lost] [--force]`.
- `offsite status --node <n>`, `offsite repair --node <n> --bucket <b> --key <k>`, `offsite restore --node <n> [--wait]`, `offsite announce [--bucket <b> | --node <n>] [--as-of <time>]`.
- `azdrive`: `keygen`, `login`, `whoami`, `backup db|dir|command|status|list|verify|prune|detect`, `restore db|dir`, `hook install|status|uninstall|print`, `put`, `get`, `ls`, `rm`.
- Databases: PostgreSQL, MySQL, MariaDB, MongoDB, Redis and SQLite. `restore db` and `backup verify --restore-test` work for all of them. A Redis backup is restored as its `dump.rdb` file. Any other database goes through `azdrive backup command`.
- Retention: `--keep-last`, `--keep-daily`, `--keep-weekly`, `--keep-monthly`, `--keep-yearly`. The newest backup always stays.
- Monitoring: `hook status`, a status file for each set, `--prom-dir` for Prometheus metrics, `AZDRIVE_PING_URL` for a ping service.
- Binaries: static Linux builds for x86-64 and arm64 come with the server tools. On macOS, build from source.

## Limits

- `backup dir` keeps files, folders, links, modes, owners and times. For a folder that changes all the time, back up a snapshot of the file system. Scheduling uses launchd, systemd or cron.
- Whoever breaks into a backup host can add objects with its key until you remove it, and so fill the drive.
- `azdrive backup verify` checks every chunk with its SHA-256. `--restore-test` also puts the backup back into a scratch copy.
- `backup restore` into an environment that already holds rows needs `--force`.

## Works with

- [Install the first server](/storage/docs/install): the Setup checklist asks for backups and the restore drill.
- [Disks and health](/storage/docs/disks-and-health): `check` reports the age of the copy.
- [AzDrive for servers](/apps/drive/server): the download of `azdrive`.

## More

Back to the [Storage Server documentation](/storage/docs).
