# azdrive command line reference

`azdrive` is one program. It uploads and downloads sealed files, backs up databases, and puts a backup job on the scheduler of a computer. It is made for shell scripts, cron, CI jobs and container sidecars. Messages are in English. Every command has a stable exit code, and `--json` prints one JSON object instead of text.

This page is checked against the program. The part between the markers at the end is printed by `azdrive help markdown`, and a test fails when it differs. The same table writes `azdrive --help`, the shell completions (`azdrive completions bash|zsh|fish`) and the man page (`azdrive man`).

## Who can read a backup

This is the one rule to understand before you use the backup commands.

A backup host holds only a public key. Every backup is sealed to that key on the host, before it leaves the computer. The host can make backups. It cannot read one, not even one it made an hour ago.

Restoring needs the secret key. The secret key stays on the owner's computer, or on the computer of the one person who is allowed to restore. It does not belong on the backup host.

This protects you when a backup host is stolen or broken into. The thief reads no earlier backup. The thief can still use the storage credential of the host. So make that credential as weak as you can:

- Give the host a write-only credential. In S3 terms it may call `PutObject` and `AbortMultipartUpload`. It gets no `GetObject` and no `DeleteObject`. The `--keep-*` rules on the host need `ListBucket` and `DeleteObject`, so leave them out and prune from another computer. The test beds do not try a policy like this one: see `testbeds/README.md`.
- Turn on versions in the bucket. An overwritten or deleted backup is then still there.
- Prune from the owner's computer or another trusted computer, with a credential that may delete. `azdrive backup prune` works from either side, and it removes only objects that azdrive made.
- Run `azdrive backup verify` now and then, on the computer that holds the secret key. It opens every chunk of the newest backup. It also finds an old backup that someone put under a new name.

If you lose the secret key, nobody can read the backups. There is no second key and no recovery. Keep a copy of the secret key in a safe place that is not the backup host.

## First steps

On the owner's computer, make a key pair:

```bash
azdrive keygen backups
```

This writes `backups.key` (the secret key, mode 0600) and `backups.pub`. Copy `backups.pub` to each backup host. Do not copy `backups.key`. The key pair is a hybrid of X25519 and ML-KEM-1024.

On the backup host, store the login. The link file says where the drive is. The credentials are a separate file with mode 0600:

```bash
azdrive login --from-link ./drive.json --credentials ./credentials.json --recipient ./backups.pub
azdrive whoami
```

No secret is ever read from a flag or an environment variable. A credentials file that others can read is refused. Add `--system` as root to store the login for every user of the computer, in `/etc/azdrive`.

Then back up a database, and check it from the owner's computer:

```bash
azdrive backup db postgres shop --user shop --keep-daily 7 --keep-weekly 4
azdrive backup list postgres-shop
azdrive backup verify postgres-shop --secret-file backups.key
```

## Files and streams

`put`, `get`, `ls` and `rm` work on single objects and on streams. They fit into a pipe:

```bash
pg_dump mydb | azdrive put - backups/mydb/$(date +%F).dump
azdrive get backups/mydb/2026-12-09.dump - --secret-file backups.key | pg_restore -d mydb_copy
```

The data is sealed in chunks of 1 MiB and uploaded in parts. A part that fails is sent again. An upload that does not finish leaves no object behind. A download writes under a temporary name and renames it when every chunk checked out.

## Databases

`azdrive backup db <engine>` starts the dump tool of the engine and streams its output into the upload. The tool is not built in. It must be installed on the backup host.

| Engine | Tool on the host | What is stored | Restore |
| --- | --- | --- | --- |
| `postgres` | `pg_dump` | custom format, `pgdump` | `azdrive restore db postgres` with `pg_restore` |
| `mysql`, `mariadb` | `mysqldump`, `mariadb-dump` | SQL text, `sql` | `azdrive restore db mysql` |
| `sqlite` | `sqlite3` | a consistent copy of the file, `sqlite`, or SQL text with `--method dump` | `azdrive restore db sqlite` |
| `mongodb` | `mongodump` | an archive, `archive` | `azdrive get BACKUP - --secret-file KEY \| mongorestore --archive` |
| `redis` | `redis-cli` | the RDB file, `rdb` | `azdrive restore db redis` writes the file |

Anything else goes through `azdrive backup command`. It runs a command without a shell and uploads what the command prints:

```bash
azdrive backup command --set www --kind tar -- tar -C /srv/www -c .
azdrive backup command --set ldap --kind ldif -- slapcat
```

The object is named `<folder>/<set>/<UTC time>.<kind>.azb`. A dump tool that exits with an error leaves nothing on the drive, and the command ends with code 10.

### Passwords

A password is never an argument. The program refuses a `--password` flag. Use one of these:

- `--password-file FILE`, a file with mode 0600 that holds the password and nothing else.
- What the tool reads itself: `.pgpass`, `my.cnf`, a service file, `REDISCLI_AUTH`.

azdrive hands the password to the tool through a file in a private work folder, or through an environment variable that only the tool sees.

### Privileges of the database user

- PostgreSQL: the user needs `SELECT` on what the dump covers. Use a `pg_dump` that is not older than the server. The test beds only ran a client and a server of the same version.
- MySQL 8.0.21 and later: a dump with `mysqldump` needs the `PROCESS` privilege for tablespaces, and `SHOW_ROUTINE` for routines. Without `PROCESS`, add `-- --no-tablespaces` to the backup.
- MariaDB: `SELECT`, `SHOW VIEW`, `TRIGGER` and `EVENT`.

### Restore

```bash
azdrive restore db postgres postgres-shop --to shop_restored --secret-file backups.key
```

The backup is read and checked first, chunk by chunk. Nothing reaches a database from a backup that does not check out. Nothing is overwritten. A database or file that is there is refused with exit code 73. To restore into it anyway, type its name in full: `--overwrite-confirm shop_restored`. A restore that fails half-way leaves the database it made as it is, and the message says so.

## Retention

`--keep-last`, `--keep-daily`, `--keep-weekly`, `--keep-monthly` and `--keep-yearly` work on `backup db`, `backup command` and `backup prune`. The newest backup always stays. Only objects that are named like a backup and start with the backup magic are removed. A file that somebody else put in the folder stays.

Use `azdrive backup prune SET --keep-daily 7 --dry-run` to see what would go.

## Schedules

`azdrive hook install` puts a backup job on the scheduler of the computer. It picks launchd on a Mac, systemd when it is running, and cron otherwise. Without `--yes` it prints the files and the commands and changes nothing. With `--yes` it writes them. Everything it writes carries the marker `azdrive-hook v1 job=NAME`. A file or a crontab block without the marker belongs to somebody else and is never touched. Running the command again changes nothing. `azdrive hook uninstall` takes it all away.

```bash
azdrive hook install nightly --at 03:15 -- backup db postgres shop --keep-daily 7
sudo azdrive hook install nightly --run-as postgres --yes -- backup db postgres shop
azdrive hook status
```

Times are the local time of the computer. A user hook of systemd runs only while the user is logged in, unless root runs `loginctl enable-linger USER`.

The scheduler of a Windows computer is not in this version.

`azdrive backup detect` looks at what the computer has and prints the `backup db` line and the `hook install` line for each database it finds. It changes nothing.

### Containers

`azdrive hook print` prints a snippet for a container and writes nothing:

```bash
azdrive hook print nightly --kubernetes-cronjob --image registry.example/pg-azdrive:16 -- backup db postgres shop --host db
azdrive hook print nightly --compose-sidecar -- backup db mysql shop --host db
azdrive hook print nightly --docker-run -- backup db postgres shop --host db
```

The image needs the `azdrive` program and the dump tool of the database. The snippet mounts the login read-only and never holds a secret itself.

## Watching a backup

- `azdrive hook status` shows the installed jobs, their next run and the last result of each set.
- Each run writes `<state folder>/status/<set>.json`.
- `--prom-dir DIR` writes `azdrive-<set>.prom` for the node exporter, with the metrics `azdrive_backup_success`, `azdrive_backup_last_success_timestamp_seconds`, `azdrive_backup_duration_seconds`, `azdrive_backup_bytes` and `azdrive_backup_stored_bytes`.
- `AZDRIVE_PING_URL` takes a URL of the kind healthchecks.io uses. Before a backup azdrive calls `URL/start`. After a good one it calls the URL. After a failed one it calls `URL/fail`. The URL is a secret: keep it in the config file with mode 0600.
- `--pre` and `--post` run a shell command before and after the backup. `--post` sees `AZDRIVE_BACKUP_STATUS` (`ok` or `failed`) and `AZDRIVE_BACKUP_KEY`.

## Not in this version

- Windows Task Scheduler.
- Backup and restore of a folder (`backup dir`).
- `login --pairing`, `login --device-code` and `link`.
- WAL and binlog hooks for PostgreSQL and MySQL.
- ClickHouse, Elasticsearch and etcd as engines. Use `backup command` for them.
- `restore db mongodb`. Use the `get | mongorestore` line above.
- `backup verify --restore-test`, which restores into a scratch database and checks it. `backup verify` itself works for every engine: it opens every chunk and compares the SHA-256. A test restore by hand is `azdrive restore db ENGINE SET --to NEWNAME`.

## Test beds

The test beds run these commands against real systems in CI: an S3 server, PostgreSQL, MySQL, MariaDB, MongoDB, Redis, SQLite, systemd, cron and launchd. What they do not cover is listed in `testbeds/README.md`.

<!-- BEGIN generated by `azdrive help markdown`: do not edit by hand -->

## Flags every command takes

- `--json`: print one JSON object (a list: JSON lines) on stdout and nothing else
- `-q, --quiet`: print no summary line and no progress
- `--config FILE`: read the settings from this file (AZDRIVE_KEY=value lines)
- `--link FILE`: the link file: where the drive is and how to sign in
- `-h, --help`: show this text

A flag beats the environment, and the environment beats the config file.

## Files and streams

### `azdrive put`

Upload a file, or standard input, sealed to the public key.

```text
azdrive put <path|-> <remote> [--plain] [--recipient FILE] [--compress none|deflate]
```

Uploads a file, or what arrives on standard input when the path is -. The data is sealed on this computer to a PUBLIC key before it leaves. This computer holds no key that can open it again. The upload is streamed in parts, a part that fails is sent again, and an upload that does not finish leaves no object behind.

A name that ends in / takes the file name of the path. An object name never starts with .azlin/ (the drive keeps its own files there). With --plain the bytes are stored as they are, for a bucket that is not meant to hold sealed data.

Flags:

- `--plain`: store the bytes as they are, not sealed (no compression either)
- `-r, --recipient FILE`: the public key to seal to (a file written by azdrive keygen); default: the one of the login
- `--compress none|deflate`: compress before sealing; default deflate
- `--kind WORD`: what the bytes are, for the record inside the object; default raw
- `--create-only`: fail with code 12 if the object is there already

Examples:

```bash
pg_dump mydb | azdrive put - backups/mydb/$(date +%F).dump
azdrive put report.pdf reports/
tar -C /srv/www -c . | azdrive put - backups/www.tar --kind tar
```

### `azdrive get`

Download an object to a file, or to standard output.

```text
azdrive get <remote> [<path|->] [--secret-file FILE] [--raw] [--force]
```

Downloads an object. A sealed object is opened on this computer with the secret key and checked chunk by chunk. A cut, changed or reordered stream is refused with code 65 and no file is left behind. With - the data goes to standard output. The path is written under a temporary name and renamed when everything checked out.

Without a path the file gets the last part of the object name in the current folder. An existing file is never replaced unless --force says so.

Flags:

- `--secret-file FILE`: the secret key that opens a sealed object (a file written by azdrive keygen)
- `--raw`: write the stored bytes as they are, do not open them
- `--force`: replace the file if it is there

Examples:

```bash
azdrive get backups/mydb/2026-12-09.dump --secret-file backups.key mydb.dump
azdrive get backups/mydb/2026-12-09.dump - --secret-file backups.key | pg_restore -d mydb_copy
```

### `azdrive ls`

List objects under a prefix.

```text
azdrive ls [<prefix>] [--long] [--recursive]
```

Lists the folders and objects directly under the prefix. With --recursive every object below it is listed. With --json every line is one JSON object.

Flags:

- `-l, --long`: show the size and the time of each object
- `--recursive`: list everything below the prefix, not one level

Examples:

```bash
azdrive ls backups/ --long
azdrive ls backups/mydb/ --json
```

### `azdrive rm`

Delete objects.

```text
azdrive rm <remote>... [--recursive --yes] [--force]
```

Deletes the named objects. A name that ends in / or the flag --recursive deletes everything below it and needs --yes. An object that is not there ends with code 66 unless --force is given. Names that start with .azlin/ are refused.

Flags:

- `--recursive`: delete everything below the name
- `--yes`: confirm a delete of a whole prefix
- `--force`: do not fail for an object that is not there

Examples:

```bash
azdrive rm backups/mydb/20260101T031500Z.pgdump.azb
azdrive rm backups/old/ --yes
```

## Backups

### `azdrive backup db`

Back up a database: postgres, mysql, mariadb, sqlite, mongodb, redis.

```text
azdrive backup db <engine> [<database>] [flags] [-- <flags of the dump tool>]
```

Dumps a database with the tool of its engine and uploads the dump, sealed to the public key. The tools are started, never built in: pg_dump, mysqldump or mariadb-dump, sqlite3, mongodump and redis-cli. The dump streams straight into the upload. It is compressed and sealed on this computer. No plain dump is written to disk, except for sqlite and redis, whose tools write a file first.

The object is named <folder>/<set>/<UTC time>.<kind>.azb. A tool that exits with an error leaves nothing behind and the command ends with code 10.

This computer holds the PUBLIC key only. It can make backups and cannot read them. Restoring needs the secret key that azdrive keygen made.

A password is never put on a command line. Give a file with --password-file (mode 0600), or use what the tool reads itself: .pgpass, my.cnf, a service file. For sqlite the database is the path of the file.

Flags:

- `--host HOST`: the host of the database server; default: what the tool uses
- `--port PORT`: the port of the database server
- `--user USER`: the user name for the database
- `--password-file FILE`: a file with the password and nothing else (mode 0600)
- `--all`: every database of the server, not one
- `--method backup|dump`: sqlite only: backup (a copy of the file, default) or dump (SQL text)
- `--set NAME`: the name of the backup set (letters, digits, . _ -); default: the engine and the database
- `--folder DIR`: the remote folder of all backups; default backups
- `-r, --recipient FILE`: the public key to seal to; default: the one of the login
- `--keep-last N`: after the backup, keep the newest N backups of the set
- `--keep-daily N`: keep the newest backup of each of the last N days
- `--keep-weekly N`: keep the newest backup of each of the last N weeks
- `--keep-monthly N`: keep the newest backup of each of the last N months
- `--keep-yearly N`: keep the newest backup of each of the last N years
- `--pre COMMAND`: run this shell command first; a failure stops the backup
- `--post COMMAND`: run this shell command at the end, with AZDRIVE_BACKUP_STATUS (ok or failed) and AZDRIVE_BACKUP_KEY set
- `--prom-dir DIR`: write a Prometheus textfile azdrive-<set>.prom here, for the node exporter

Examples:

```bash
azdrive backup db postgres shop --user shop --keep-daily 7 --keep-weekly 4
azdrive backup db sqlite /var/lib/app/app.db --set app
azdrive backup db mysql --all --password-file /etc/azdrive/mysql.pw
```

### `azdrive backup command`

Back up what any command prints on standard output.

```text
azdrive backup command --set NAME [--kind WORD] [flags] -- <command> [args]
```

Runs the command after -- and uploads what it prints on standard output, sealed to the public key. Use it for a tool this program does not know: etcdctl snapshot save -, clickhouse-backup, a tar of a folder. A command that exits with an error leaves nothing behind and the command ends with code 10.

The command is started as it is, without a shell. Do not put a password in its arguments.

Flags:

- `--kind WORD`: what the bytes are: tar, sql, dump, ...; default raw
- `--set NAME`: the name of the backup set (letters, digits, . _ -); default: the engine and the database
- `--folder DIR`: the remote folder of all backups; default backups
- `-r, --recipient FILE`: the public key to seal to; default: the one of the login
- `--keep-last N`: after the backup, keep the newest N backups of the set
- `--keep-daily N`: keep the newest backup of each of the last N days
- `--keep-weekly N`: keep the newest backup of each of the last N weeks
- `--keep-monthly N`: keep the newest backup of each of the last N months
- `--keep-yearly N`: keep the newest backup of each of the last N years
- `--pre COMMAND`: run this shell command first; a failure stops the backup
- `--post COMMAND`: run this shell command at the end, with AZDRIVE_BACKUP_STATUS (ok or failed) and AZDRIVE_BACKUP_KEY set
- `--prom-dir DIR`: write a Prometheus textfile azdrive-<set>.prom here, for the node exporter

Examples:

```bash
azdrive backup command --set www --kind tar -- tar -C /srv/www -c .
```

### `azdrive backup list`

List the backups of a set.

```text
azdrive backup list <set> [--folder DIR]
```

Lists the backups of a set, newest first, with their size and time. A name that is not a backup name is not shown.

Flags:

- `--folder DIR`: the remote folder of all backups; default backups

Examples:

```bash
azdrive backup list postgres-shop
azdrive backup list app --json
```

### `azdrive backup prune`

Remove old backups of a set by the keep rules.

```text
azdrive backup prune <set> [--keep-daily N ...] [--dry-run] [--folder DIR]
```

Keeps the newest backups by the rules and removes the rest. At least one --keep rule is needed. The newest backup always stays. Only objects that are named like a backup and start with the backup magic are removed. A file that somebody else put in the folder stays.

With --dry-run nothing is removed and the command says what it would remove.

Flags:

- `--keep-last N`: keep the newest N backups
- `--keep-daily N`: keep the newest backup of each of the last N days
- `--keep-weekly N`: keep the newest backup of each of the last N weeks
- `--keep-monthly N`: keep the newest backup of each of the last N months
- `--keep-yearly N`: keep the newest backup of each of the last N years
- `--dry-run`: remove nothing, say what would go
- `--folder DIR`: the remote folder of all backups; default backups

Examples:

```bash
azdrive backup prune postgres-shop --keep-daily 7 --keep-monthly 12 --dry-run
```

### `azdrive backup verify`

Read a backup to its end and check it.

```text
azdrive backup verify <set|object> [--secret-file FILE] [--folder DIR]
```

Reads the backup, opens every chunk, and compares the size and the SHA-256 with the sealed trailer. It also checks that the time in the name is the time in the sealed record, which catches an old backup that was put under a new name. With a set name it takes the newest backup of the set.

Opening needs the secret key, so run it on the computer that holds it. Nothing is written to disk.

Flags:

- `--secret-file FILE`: the secret key that opens the backup (a file written by azdrive keygen)
- `--folder DIR`: the remote folder of all backups; default backups

Examples:

```bash
azdrive backup verify postgres-shop --secret-file backups.key
```

### `azdrive backup run`

Run a saved backup job.

```text
azdrive backup run <job>
```

Runs the job file <config folder>/jobs/<job>.job. The file holds one argument per line, starting with backup db or backup command, for example the lines backup, db, postgres, shop. A line that starts with # is a comment. The file must not be writable by others, because it says what runs. This is what the scheduler entries of azdrive hook run.

Examples:

```bash
azdrive backup run postgres-shop
```

### `azdrive backup detect`

Show the databases of this computer and the lines that back them up.

```text
azdrive backup detect [--scan DIR]
```

Looks at what this computer has and changes nothing: the dump tools on the search path (pg_dump, mysqldump, mariadb-dump, sqlite3, mongodump, redis-cli), the running services of systemd, the containers of docker and podman that run a database image, and whether the default port of each engine answers on 127.0.0.1 (one connect, nothing sent). For each engine it prints the azdrive backup db line and the azdrive hook install line that would back it up. A word in capitals in a line is yours to replace.

--scan DIR also looks at the first bytes of the files below DIR to find SQLite databases. It does not follow links and stops after 200000 files.

Flags:

- `--scan DIR`: also look for SQLite files below this folder

Examples:

```bash
azdrive backup detect
azdrive backup detect --scan /var/lib --json
```

### `azdrive restore db`

Put a database backup into a new database or file.

```text
azdrive restore db <engine> <backup> --to <name|path> [--secret-file FILE] [--overwrite-confirm NAME]
```

Opens the backup with the owner's secret key and gives it to the restore tool of the engine: pg_restore for postgres, mysql for mysql and mariadb, sqlite3 for an SQL dump of sqlite. A sqlite file and a redis dump.rdb are written as files. <backup> is an object name ending in .azb, or a set name for its newest backup.

The backup is read and checked first (every chunk opened, the SHA-256 compared). Nothing reaches a database from a backup that does not check out.

Nothing is overwritten. A database or file that is there is refused with exit 73. To restore into it anyway, give its name in full: --overwrite-confirm NAME, the same text as --to. A dump of SQL goes into a new database or new file only. A database this command made is left as it is when the tool fails, and the message says so.

Restoring needs the secret key, which belongs on the owner's computer, not on the backup host. A mysql dump of every database is restored with --one-database, so only the statements of the database named by --to are applied. The restore of mongodb is not in this version: read the backup with azdrive get BACKUP - --secret-file FILE and pipe it to mongorestore --archive.

Flags:

- `--to NAME|PATH`: where it goes: a new database (postgres, mysql), or the path of a new file (sqlite, redis)
- `--overwrite-confirm NAME`: restore into a target that is there. Must be the --to text, typed in full
- `--secret-file FILE`: the secret key that opens the backup (a file written by azdrive keygen)
- `--host HOST`: the database server; default what the tool and its environment say
- `--port PORT`: the port of the database server
- `--user USER`: the database user
- `--password-file FILE`: a file (mode 0600) with the password of the user; it is never an argument
- `--folder DIR`: the remote folder of all backups; default backups
- `--dry-run`: print what would be started and change nothing

Examples:

```bash
azdrive restore db postgres postgres-shop --to shop_restored --secret-file backups.key
azdrive restore db sqlite backups/app/20261209T031500Z.sqlite.azb --to /var/lib/app/app.db --secret-file backups.key
azdrive restore db mysql mysql-shop --to shop --overwrite-confirm shop --secret-file backups.key
```

## Schedules

### `azdrive hook install`

Run a backup job on a schedule: a systemd timer, launchd or cron.

```text
azdrive hook install <job> [--every hour|day|week|month] [--at HH:MM] [--yes] [-- backup db ...]
```

Puts azdrive backup run <job> on the scheduler of this computer. It uses launchd on a Mac (a property list of /Library/LaunchDaemons for the system, of ~/Library/LaunchAgents for a user), else systemd (a service and a timer) when it is there, else cron: a file of /etc/cron.d for the system, a marked block in the crontab of a user. Everything after -- is the backup and is saved as the job file; without it the job file must be there already.

Nothing is changed without --yes. A dry run prints the files and the commands, and ends with the status the real run would end with, a refusal included.

Everything it writes carries the marker azdrive-hook v1 job=NAME. A file or a crontab block without the marker belongs to somebody else and is never touched. Running it again changes nothing. azdrive hook uninstall takes it all away. Times are the local time of the computer. The job gets the PATH of the install, so the dump tools are found.

The job runs from another folder than yours: files in the backup after -- take absolute paths. A user hook of systemd runs only while the user is logged in, unless root runs loginctl enable-linger USER.

Flags:

- `--yes`: do it: write the files and run the commands. Without it only print them
- `--every hour|day|week|month`: how often the job runs; default day
- `--at HH:MM`: the time, in the local time of the computer; default 03:15. For --every hour the minute, like :15
- `--on DAY`: the weekday (mon to sun) for --every week, the day of the month (1 to 28) for --every month
- `--scheduler systemd|cron|launchd`: use this scheduler; default: launchd on macOS, else systemd if it is there, else cron
- `--system`: for the whole computer (needs root); the default for root
- `--user`: for the current user only; the default for everyone else
- `--run-as USER`: system scope: the user the job runs as, for example postgres; default root
- `--exe PATH`: the absolute path of azdrive that the scheduler calls; default: this program

Examples:

```bash
azdrive hook install nightly --at 03:15 -- backup db postgres shop --keep-daily 7 --keep-weekly 4
sudo azdrive hook install nightly --run-as postgres --yes -- backup db postgres shop
azdrive hook install www --every week --on sun --user --yes -- backup command --set www -- tar -C /srv/www -c .
```

### `azdrive hook status`

Show the installed hooks, their next run and the last backups.

```text
azdrive hook status [<job>]
```

Lists the hooks that azdrive installed, for the whole computer and for the current user: the scheduler, the schedule, whether it is enabled, and for systemd the next and the last run. Below them the last run of each backup set from its status file. Nothing is changed and no root is needed.

Examples:

```bash
azdrive hook status
azdrive hook status nightly --json
```

### `azdrive hook uninstall`

Take a hook off the scheduler and remove its files.

```text
azdrive hook uninstall <job> [--system|--user] [--keep-job] [--yes]
```

Stops and removes what azdrive hook install made for the job: the timer and the service, the property list of launchd, the file of /etc/cron.d or the block of the crontab, and the job file. A file or block without the azdrive marker is left alone and said. Nothing is changed without --yes. A job that is not installed is not an error: the command says so and ends well.

Flags:

- `--system`: the hook of the whole computer (needs root); the default for root
- `--user`: the hook of the current user; the default for everyone else
- `--keep-job`: leave the job file in place
- `--yes`: do it. Without it only print what would go

Examples:

```bash
azdrive hook uninstall nightly
sudo azdrive hook uninstall nightly --yes
```

### `azdrive hook print`

Print the files of a hook without looking at this computer.

```text
azdrive hook print <job> [--scheduler systemd|cron|launchd] [--user] [-- backup db ...]
```

Prints the text azdrive hook install would write, for a computer you are not on or to keep in a configuration tool. It reads nothing of this computer, starts nothing and writes nothing. The scheduler is systemd unless --scheduler names another.

With --kubernetes-cronjob, --compose-sidecar or --docker-run it prints a snippet for a container instead: the backup after -- runs inside the container, which holds azdrive and the dump tool of the database. The snippet mounts the login (link.json, the public key and the credentials file) read-only and never holds a secret itself. A compose sidecar runs every period, not at a time of day; for a time of day use --kubernetes-cronjob, or cron on the host with --docker-run.

Flags:

- `--kubernetes-cronjob`: print a Kubernetes CronJob and the command that makes its Secret
- `--compose-sidecar`: print a Docker Compose service that runs the backup every period
- `--docker-run`: print a docker run line, for the cron of a host
- `--image IMAGE`: the image of the container; default azdrive:latest
- `--secret-name NAME`: the Kubernetes Secret that holds the login; default azdrive-login
- `--every hour|day|week|month`: how often the job runs; default day
- `--at HH:MM`: the time, in the local time of the computer; default 03:15. For --every hour the minute, like :15
- `--on DAY`: the weekday (mon to sun) for --every week, the day of the month (1 to 28) for --every month
- `--scheduler systemd|cron|launchd`: use this scheduler; default: launchd on macOS, else systemd if it is there, else cron
- `--system`: for the whole computer (needs root); the default for root
- `--user`: for the current user only; the default for everyone else
- `--run-as USER`: system scope: the user the job runs as, for example postgres; default root
- `--exe PATH`: the absolute path of azdrive that the scheduler calls; default: this program

Examples:

```bash
azdrive hook print nightly --scheduler cron -- backup db sqlite /var/lib/app/app.db
azdrive hook print nightly --kubernetes-cronjob --image registry.example/pg-azdrive:16 -- backup db postgres shop --host db
azdrive hook print nightly --compose-sidecar --every day -- backup db mysql shop --host db
```

## Login and keys

### `azdrive login`

Store the login of this computer (no browser needed).

```text
azdrive login --from-link FILE [--credentials FILE] [--recipient FILE] [--prefix P] [--system]
```

Reads a link file (the one the Workspace app writes for a server, or one you made) and stores it for this computer with mode 0600. The credential stays in its own file. The public key to seal to is stored with it. The login is checked against the storage unless --no-check is given.

Nothing secret is ever taken from a flag: the credential is a file, and the file must be mode 0600. Without --system the files go to the folder of the current user, with --system to /etc/azdrive (root).

Flags:

- `--from-link FILE`: the link file to import (endpoint, bucket, credentials)
- `--credentials FILE`: the credentials file; default: the one the link names
- `-r, --recipient FILE`: the public key file to seal to; default: the one in the link
- `--prefix PREFIX`: put this in front of every remote name
- `--system`: store for every user of this computer (root)
- `--no-check`: do not ask the storage whether the login works

Examples:

```bash
azdrive login --from-link ./drive.json --recipient ./backups.pub
```

### `azdrive logout`

Remove the login this tool stored.

```text
azdrive logout [--system]
```

Removes the link file and the credentials file that azdrive login wrote. It removes nothing else.

Flags:

- `--system`: remove the login of the whole computer

Examples:

```bash
azdrive logout
```

### `azdrive whoami`

Show the drive, the keys and when the credential ends.

```text
azdrive whoami
```

Shows where the drive is, which public key backups are sealed to, whether a secret key is set for reading, and when the credential expires. It never shows a secret.

Examples:

```bash
azdrive whoami --json
```

### `azdrive keygen`

Make a key pair for sealed backups.

```text
azdrive keygen <name> [--dir DIR] [--force]
```

Makes a hybrid key pair (X25519 and ML-KEM-1024) with the strongest suite of this version. It writes <name>.key (the SECRET key, mode 0600) and <name>.pub (the public key). Keep the secret key off the servers: it is the only way to read what they seal. Copy the public key to every machine that makes backups.

An existing file is never replaced unless --force says so.

Flags:

- `--dir DIR`: where to write the two files; default: the current folder
- `--force`: replace the files if they are there

Examples:

```bash
azdrive keygen backups
```

## Help

### `azdrive completions`

Print the completion script for a shell.

```text
azdrive completions bash|zsh|fish
```

Prints a script for the shell. Put it where the shell reads completions, for example: azdrive completions bash > /etc/bash_completion.d/azdrive

Examples:

```bash
azdrive completions zsh > ~/.zfunc/_azdrive
```

### `azdrive man`

Print the manual page (roff).

```text
azdrive man
```

Prints the manual page in roff. It is written from the same table as --help, so the two say the same. Install it with: azdrive man > /usr/local/share/man/man1/azdrive.1

Examples:

```bash
azdrive man | man -l -
```

### `azdrive help`

Show the help of a command.

```text
azdrive help [<command>]
```

The same as azdrive <command> --help. azdrive help exit-codes lists the exit codes and azdrive help environment the environment variables. azdrive help markdown prints the whole reference as Markdown.

Examples:

```bash
azdrive help put
azdrive help exit-codes
```

## Environment

The same keys work as `AZDRIVE_KEY=value` lines in a config file. No variable holds a secret: keys and credentials are files.

| Variable | What it sets |
| --- | --- |
| `AZDRIVE_CONFIG` | the config file to read (AZDRIVE_KEY=value lines, mode 0600 if it holds a URL) |
| `AZDRIVE_CONFIG_DIR` | the folder of the login files; default ~/.config/azdrive, or /etc/azdrive with --system |
| `AZDRIVE_STATE_DIR` | where unfinished uploads and job records are kept; default ~/.local/state/azdrive |
| `AZDRIVE_LINK` | the link file: where the drive is and how to sign in |
| `AZDRIVE_RECIPIENT` | the public key file to seal to |
| `AZDRIVE_SECRET_FILE` | the secret key file that opens sealed objects (for get and restore) |
| `AZDRIVE_PREFIX` | put this in front of every remote name |
| `AZDRIVE_JSON` | 1: print JSON, as --json |
| `AZDRIVE_QUIET` | 1: print no summary and no progress, as --quiet |
| `AZDRIVE_PING_URL` | a healthchecks.io style URL: /start, the URL itself and /fail are called around a backup. It is a secret: keep it in the config file (mode 0600) |
| `AZDRIVE_PROM_DIR` | write a Prometheus textfile for each backup set here, as --prom-dir |

## Exit codes

The exit code is the same on every command. A script can act on it. With `--json` the error is one JSON object with a stable `code` word.

| Code | Name | Meaning |
| --- | --- | --- |
| 0 | `ok` | done |
| 1 | `failed` | failed while running |
| 2 | `refused` | a local file is missing or refused; nothing changed |
| 10 | `tool-failed` | a dump or restore tool exited with an error; nothing was uploaded |
| 11 | `storage-full` | the drive is full or the object is too large |
| 12 | `exists` | the object is there already and the command was told to create only |
| 64 | `usage` | wrong arguments |
| 65 | `integrity` | a checksum or an authentication tag did not match, or the stream is cut |
| 66 | `not-found` | the remote object is not there |
| 73 | `cannot-create` | the target exists and no overwrite was confirmed |
| 74 | `io` | a read or write error on this computer |
| 75 | `try-later` | the storage did not answer; try again later |
| 77 | `denied` | the credential was refused or has expired, or root is needed |
| 78 | `config` | no login, a bad link or key file, or a file that is too open |

<!-- END generated by `azdrive help markdown` -->
