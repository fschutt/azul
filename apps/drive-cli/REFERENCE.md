# azdrive command line reference

`azdrive` is one program. It uploads and downloads sealed files, backs up databases, and puts a backup job on the scheduler of a computer. It is made for shell scripts, cron, CI jobs and container sidecars. Messages are in English. Every command has a stable exit code, and `--json` prints one JSON object instead of text.

This page is checked against the program. The part between the markers at the end is printed by `azdrive help markdown`, and a test fails when it differs. The same table writes `azdrive --help`, the shell completions (`azdrive completions bash|zsh|fish`) and the man page (`azdrive man`).

## Who can read a backup

This is the one rule to understand before you use the backup commands.

A backup host holds only a public key. Every backup is sealed to that key on the host, before it leaves the computer. The host makes backups, and only the secret key reads one, also one the host made an hour ago.

Restoring needs the secret key. The secret key stays on the owner's computer, or on the computer of the one person who is allowed to restore. The backup host keeps it off its disk.

This protects you when a backup host is stolen or broken into. Every backup on the drive stays sealed for the thief. The thief can still use the storage credential of the host. So make that credential as weak as you can:

- Give the host a write-only credential. In S3 terms it may call `PutObject` and `AbortMultipartUpload`. Reading and deleting stay with another credential: `GetObject` and `DeleteObject` are left out. The `--keep-*` rules on the host need `ListBucket` and `DeleteObject`, so leave them out and prune from another computer. `backup dir` uploads every file in every run with such a credential, because it may not ask what is there. With `ListBucket` it uploads only what changed. The gaps of the test beds, a policy like this one among them, are in `testbeds/README.md`.
- Turn on versions in the bucket. An overwritten or deleted backup is then still there.
- Prune from the owner's computer or another trusted computer, with a credential that may delete. `azdrive backup prune SET --all-servers` applies the keep rules to the backups of each server by itself. A server that prunes removes only its own backups.
- Run `azdrive backup verify` from time to time, on the computer that holds the secret key. It opens every chunk of the newest backup. It also finds an old backup that someone put under a new name. With `--restore-test` it puts the backup back into a scratch database and counts what came back.

If you lose the secret key, nobody can read the backups. The secret key is the only key, and a lost key stays lost. Keep a copy of it in a safe place away from the backup host.

## First steps

On the owner's computer, make a key pair:

```bash
azdrive keygen backups
```

This writes `backups.key` (the secret key, mode 0600) and `backups.pub`. Copy `backups.pub` to each backup host. Keep `backups.key` on this computer. The key pair is a hybrid of X25519 and ML-KEM-1024.

On the backup host, store the login. The link file says where the drive is. The credentials are a separate file with mode 0600:

```bash
azdrive login --from-link ./drive.json --credentials ./credentials.json --recipient ./backups.pub
azdrive whoami
```

A secret comes from a file only, and a credentials file that others can read is refused. Add `--system` as root to store the login for every user of the computer, in `/etc/azdrive`.

Then back up a database, and check it from the owner's computer:

```bash
azdrive backup db postgres shop --user shop --keep-daily 7 --keep-weekly 4
azdrive backup status
azdrive backup verify web1-3f9a2c-postgres-shop --secret-file backups.key
```

The set has the name of the server in front, so two servers with a database of one name have two sets. `azdrive backup status` shows the names. Give a name of your own with `--set NAME`.

## Files and streams

`put`, `get`, `ls` and `rm` work on single objects and on streams. They fit into a pipe:

```bash
tar -C /srv/www -c . | azdrive put - backups/www/$(date +%F).tar
azdrive get backups/www/2026-12-09.tar - --secret-file backups.key | tar -C /srv/www_copy -x
```

A pipe does not say that the program before it failed: `put` stores what came, and refuses only an empty input. For a dump use `azdrive backup db`, or `azdrive backup command --set NAME -- PROGRAM`, which start the program themselves and store nothing when it fails.

The data is sealed in chunks of 1 MiB and uploaded in parts. A part that fails is sent again. An upload that stops half way leaves the drive as it was. A download writes under a temporary name and renames it when every chunk checked out.

## Databases

`azdrive backup db <engine>` starts the dump tool of the engine and streams its output into the upload. The tool is a separate program, and it is installed on the backup host.

| Engine | Tool on the host | What is stored | Restore |
| --- | --- | --- | --- |
| `postgres` | `pg_dump` | custom format, `pgdump` | `azdrive restore db postgres` with `pg_restore` |
| `mysql`, `mariadb` | `mysqldump`, `mariadb-dump` | SQL text, `sql` | `azdrive restore db mysql` |
| `sqlite` | none, SQLite is a part of `azdrive` | a consistent copy of the file, `sqlite`, or SQL text with `--method dump` | `azdrive restore db sqlite` |
| `mongodb` | `mongodump` | an archive, `archive` | `azdrive restore db mongodb` with `mongorestore` and `mongosh` |
| `redis` | `redis-cli` | the RDB file, `rdb` | `azdrive restore db redis` writes the file |

Anything else goes through `azdrive backup command`. It runs a command directly as a program and uploads what the command prints:

```bash
azdrive backup command --set ldap --kind ldif -- slapcat
```

The object is named `<folder>/<set>/<UTC time>.<kind>.azb`. A dump tool that exits with an error ends the command with code 10, and the upload is dropped.

### Passwords

A password stays out of the arguments, and the program refuses a `--password` flag. Use one of these:

- `--password-file FILE`, a file with mode 0600 that holds only the password.
- What the tool reads itself: `.pgpass`, `my.cnf`, a service file, `REDISCLI_AUTH`.

azdrive hands the password to the tool through a file in a private work folder, or through an environment variable that only the tool sees.

### Privileges of the database user

- PostgreSQL: the user needs `SELECT` on what the dump covers. Use a `pg_dump` of the version of the server or a newer one. The test beds only ran a client and a server of the same version.
- MySQL 8.0.21 and later: a dump with `mysqldump` needs the `PROCESS` privilege for tablespaces, and `SHOW_ROUTINE` for routines. When `PROCESS` is missing, add `-- --no-tablespaces` to the backup.
- MariaDB: `SELECT`, `SHOW VIEW`, `TRIGGER` and `EVENT`.

### Restore

```bash
azdrive restore db postgres web1-3f9a2c-postgres-shop --to shop_restored --secret-file backups.key
```

The backup is read and checked first, chunk by chunk. Only a backup that checks out reaches a database. An existing target stays as it is: a database or file that is there is refused with exit code 73. To restore into it anyway, type its name in full: `--overwrite-confirm shop_restored`. A restore that fails half-way leaves the database it made as it is, and the message says so.

A dump of several MySQL or MongoDB databases gives back the one that `--to` names. A name that is not in the dump is refused.

### Prove that a backup restores

```bash
azdrive backup verify web1-3f9a2c-postgres-shop --restore-test --host 127.0.0.1 --user tester --password-file pg.pw --secret-file backups.key
```

The backup goes back into a scratch copy. Every table of it is read, what came back is counted, and the copy is removed, also when the test fails.

| Backup | Scratch copy | Needs |
| --- | --- | --- |
| `postgres` | a new database `azdrive_test_<time>_<random>` on the server of `--host` | `pg_restore`, `psql`, `createdb`, `dropdb` |
| `mysql`, `mariadb` | the same, one for each database of the dump | `mysql` or `mariadb` |
| `mongodb` | the same | `mongorestore`, `mongosh` |
| `sqlite` | a file in the state folder | nothing |
| `redis` | a server of its own on a socket in the state folder, without a port | `redis-server`, `redis-cli` (or the ones of Valkey) |
| a folder | a folder in the state folder | room for the folder |

The SQL of a backup runs with the rights of the database user, and everyone who has the public key can make a backup. So the test refuses a user that reaches more than scratch databases. Make one for it:

```sql
-- PostgreSQL
CREATE ROLE tester LOGIN CREATEDB PASSWORD '...';
-- MySQL, MariaDB
CREATE USER tester@'127.0.0.1' IDENTIFIED BY '...';
GRANT ALL ON `azdrive\_test\_%`.* TO tester@'127.0.0.1';
```

`--trust-backup` runs the test as any user. Use it only for a backup from a computer you trust.

The scratch copy of a MySQL dump goes without its events (they would run), its views, its foreign keys into other databases, and the statements for the whole server, such as the position of the replication. On a server with a binary log, which lets only a powerful user make triggers and functions, these stay out too, unless `log_bin_trust_function_creators` is on. The command says how many it left out. The test shows that the tables, their rows, and the triggers and routines that went in come back. For PostgreSQL the rights, publications and subscriptions are left out.

A copy with nothing in it fails the test with code 65. A test that was killed leaves its database behind: its name starts with `azdrive_test_`. Dumps of a whole PostgreSQL server (`--all`) and of `backup command` have no restore test.

`restore db` runs the SQL of a dump too, with the rights of `--user`. Everyone who has the public key can make a backup, and SQL can name any database. So for PostgreSQL, MySQL and MariaDB it asks the server what the user reaches, and refuses one that reaches other databases with exit code 2. These rights are enough:

```sql
-- PostgreSQL: a role that owns no other database
CREATE ROLE restorer LOGIN CREATEDB PASSWORD '...';
-- MySQL, MariaDB: the restored database alone
CREATE USER restorer@'127.0.0.1' IDENTIFIED BY '...';
GRANT ALL ON `shop\_restored`.* TO restorer@'127.0.0.1';
```

After a restore the PostgreSQL role owns the new database, so it is refused for the next one. Give the database to its real owner (`ALTER DATABASE ... OWNER TO ...`), or make another role.

`--with-access-to-other-databases` restores as an administrator. The SQL in the backup can then change every database of the server, so use it only for a backup from a computer you trust. A MySQL dump with views, triggers, routines or events of another user needs it: the server lets only an administrator make something in the name of another user. SQLite and Redis backups are files, and a MongoDB backup is written to the database of `--to` only, so there is nothing to refuse.

## Folders

```bash
azdrive backup dir /srv/www --exclude 'cache/' --keep-daily 7 --keep-weekly 4
azdrive restore dir web1-3f9a2c-dir-www --to /srv/www-restored --secret-file backups.key
```

`backup dir` keeps files, folders, symbolic links, second names of one file, modes, owners and times. Extended attributes, access control lists and the times of links are not kept. Sockets, pipes and devices are left out.

When `--set` is left out, the set is named after the server and the folder, `web1-3f9a2c-dir-www`, so two servers with the same folder have a set each. `azdrive backup status` shows the sets. Give each folder a set of its own: the keep rules count the folder backups of one server in a set together, whatever folder they are of.

Each backup is whole. Only new and changed files are uploaded: a file whose size, times and inode are the same as in the last run is not read, and one with new times and old content is read and not uploaded. A big file with a small change is uploaded again.

| Object | What it is |
| --- | --- |
| `<set>/<UTC time>.dir.azb` | the sealed list of all files. The backup counts when this one is there |
| `<set>/<UTC time>.dir.<mark>.<whole or part>.refs` | the names of the packs the backup needs, so that a prune works without the secret key. It holds no names of files. `part` means that something could not be read. The mark is the one of the server, as in the records of the other backups |
| `<set>/data/<UTC time>-<number>-<random>.azb` | a sealed pack, 256 MiB of content |

A run that is stopped goes on after its last whole pack. A pack that no backup needs is removed by the keep rules a week after it was made. Delete a set as a whole, and never its packs by hand: `backup verify` finds a pack that is missing, and the next backup uploads the files in it again.

| What happens | What the run does |
| --- | --- |
| A file cannot be read | it is named, the backup of the rest is stored, the command ends with code 3, and the keep rules wait for a whole backup. A prune counts such backups apart, so they never take the place of a whole one. `backup verify` and `restore dir` name what is missing and end with code 3 |
| A file changes while it is read | it is kept as it was read, and named |
| Something is moved or deleted before it is read | the folder is looked at a second time. What was moved is found under its new name. A file that is gone then is named and not in the backup. When its folder is gone too, the backup counts as one that lacks files (code 3) |
| Another run of the same set is going on | the command ends with code 75 |

`restore dir` makes the folder beside the target, compares the SHA-256 of every file, sets modes, owners and times, and then renames it. A restore that fails removes its half and leaves the target as it was. An existing target is refused with code 73. With `--force` it is renamed to `<name>.before-<time>` and kept.

`--to` is needed. The path in the backup was written by the computer that made it, so the command shows it and leaves the choice to you. Owners and groups come back when root restores, by their names: a user that has another number on this computer gets the files under that number. A name this computer does not have is said, and the files keep the old number. Set-user-id and set-group-id bits of programs come back with `--setuid` only.

For a folder that changes all the time, back up a snapshot of the file system: make it with `--pre`, back it up, and remove it with `--post`.

The files of a running database belong in `backup db`. In a folder backup they are read one after the other while the database writes.

## Retention

`--keep-last`, `--keep-daily`, `--keep-weekly`, `--keep-monthly` and `--keep-yearly` work on `backup db`, `backup dir`, `backup command` and `backup prune`. The rules count each kind of backup in a set by itself, and a run removes only backups of its own kind. The newest backup of each kind always stays. Only objects that are named like a backup and start with the backup magic are removed. A file that somebody else put in the folder stays.

A server removes only the backups that it made, and it counts only those. Beside each backup is a small record (`.by`) with a mark: a hash of the random id that the server drew at its first run and keeps in its state folder (`server.json`). Each job of the system has a state folder and an id of its own, so two jobs never remove each other's backups; `azdrive backup prune SET` on that computer knows all of them. The state folder also keeps the names of the backups that were made from it (`made`), and only those are removed: so the clone of a machine and its original keep theirs. Two jobs of a user share one state folder: give a second rhythm for the same database a set of its own. Several servers can share a set, and each keeps its own backups. A backup that lacks a record, for example one of an older version, stays until you remove it.

Use `azdrive backup prune SET --keep-daily 7 --dry-run` to see what would go. Add `--all-servers` to apply the rules to the backups of every server, those of each server and each kind by itself.

## Schedules

`azdrive hook install` puts a backup job on the scheduler of the computer. It picks launchd on a Mac, systemd when it is running, and cron otherwise. By default it prints the files and the commands. With `--yes` it writes them. Everything it writes carries the marker `azdrive-hook v1 job=NAME`. A file or a crontab block that lacks the marker belongs to somebody else and stays as it is. Running the command again leaves the files as they are. `azdrive hook uninstall` takes it all away.

```bash
azdrive hook install nightly --at 03:15 -- backup db postgres shop --keep-daily 7
sudo azdrive hook install nightly --run-as postgres --yes -- backup db postgres shop
sudo azdrive hook install www --run-as root --at 04:00 --yes -- backup dir /srv/www --keep-daily 7
azdrive hook status
```

A job of the system says with `--run-as` which user it runs as. What it starts has to belong to root or to this user, so that nobody else can put another program in its place; every run checks it again.

Times are the local time of the computer. A user hook of systemd runs only while the user is logged in, and `loginctl enable-linger USER` (run by root) keeps it running.

`azdrive backup detect` looks at what the computer has and prints the `backup db` line and the `hook install` line for each database it finds. It only reads.

### Containers

`azdrive hook print` prints a snippet for a container to the screen:

```bash
azdrive hook print nightly --kubernetes-cronjob --image registry.example/pg-azdrive:16 -- backup db postgres shop --host db --set shop
azdrive hook print nightly --compose-sidecar -- backup db mysql shop --host db --set shop
azdrive hook print nightly --docker-run -- backup db postgres shop --host db --set shop
```

The image needs the `azdrive` program and the dump tool of the database. The snippet mounts the login read-only, and the secrets stay in the mounted files.

The container starts empty each time, so the backup needs a set of its own name (`--set`). The snippet has an id in `AZDRIVE_SERVER`: the keep rules remove the backups with this id. Keep the id when you change the job, and give every copy of the job another one.

A container job of an older version goes on in the set it had, and keeps every backup: it cannot tell its own from those of another container. Each run says what to add, and `azdrive backup status` marks the set.

## Watching a backup

- `azdrive hook status` shows the installed jobs, their next run and the last result of each set.
- Each run writes `<state folder>/status/<set>.json`.
- `--prom-dir DIR` writes `azdrive-<set>.prom` for the node exporter, with the metrics `azdrive_backup_success`, `azdrive_backup_last_success_timestamp_seconds`, `azdrive_backup_duration_seconds`, `azdrive_backup_bytes` and `azdrive_backup_stored_bytes`.
- `AZDRIVE_PING_URL` takes a URL of the kind healthchecks.io uses. Before a backup azdrive calls `URL/start`. After a good one it calls the URL. After a failed one it calls `URL/fail`. The URL is a secret: keep it in the config file with mode 0600.
- `--pre` and `--post` run a shell command before and after the backup. `--post` sees `AZDRIVE_BACKUP_STATUS` (`ok` or `failed`) and `AZDRIVE_BACKUP_KEY`. The keep rules come after `--post`, and when it fails the old backups all stay.

## Not in this version

- Windows Task Scheduler.
- `login --pairing`, `login --device-code` and `link`.
- WAL and binlog hooks for PostgreSQL and MySQL.
- ClickHouse, Elasticsearch and etcd as engines. Use `backup command` for them.

## Test beds

The test beds run these commands against real systems in CI: an S3 server, PostgreSQL, MySQL, MariaDB, MongoDB, Redis, SQLite, systemd, cron and launchd. The gaps of the test beds are listed in `testbeds/README.md`.

<!-- BEGIN generated by `azdrive help markdown`: do not edit by hand -->

## Flags every command takes

- `--json`: print one JSON object (a list: JSON lines) as the whole of stdout
- `-q, --quiet`: print the result only, and leave out the summary line and the progress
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

Uploads a file, or what arrives on standard input when the path is -. The data is sealed on this computer to a PUBLIC key before it leaves. This computer holds the public key, which seals; the secret key that opens the data stays with the owner. The upload is streamed in parts, a part that fails is sent again, and an upload that stops half way leaves the drive as it was.

A name that ends in / takes the file name of the path. A name that starts with .azlin/ is refused (the drive keeps its own files there). With --plain the bytes are stored as they are, for a bucket that holds plain data.

A pipe hides whether the program before it failed: an empty input is refused with code 10, and anything else is stored as it comes. For a dump use azdrive backup db or azdrive backup command, which start the program themselves and see how it ends.

Flags:

- `--plain`: store the plain bytes as they are: sealing and compression are off
- `-r, --recipient FILE`: the public key to seal to (a file written by azdrive keygen); default: the one of the login
- `--compress none|deflate`: compress before sealing; default deflate
- `--kind WORD`: what the bytes are, for the record inside the object; default raw
- `--create-only`: fail with code 12 if the object is there already

Examples:

```bash
azdrive put report.pdf reports/
tar -C /srv/www -c . | azdrive put - backups/www.tar --kind tar
```

### `azdrive get`

Download an object to a file, or to standard output.

```text
azdrive get <remote> [<path|->] [--secret-file FILE] [--raw] [--force]
```

Downloads an object. A sealed object is opened on this computer with the secret key and checked chunk by chunk. A cut, changed or reordered stream is refused with code 65 and the partial file is removed. With - the data goes to standard output. The path is written under a temporary name and renamed when everything checked out.

With a secret key (--secret-file or AZDRIVE_SECRET_FILE) get takes sealed objects only, because everybody who writes to the storage can put another object under the name. Any other object ends the command with code 65. --raw writes the object as it is stored.

When the path is left out, the file is named by the last part of the object name and lands in the current folder. An existing file is replaced only with --force.

Flags:

- `--secret-file FILE`: the secret key that opens a sealed object (a file written by azdrive keygen)
- `--raw`: write the stored bytes as they are (a sealed object stays sealed)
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
- `--recursive`: list everything below the prefix, at every depth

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

Deletes the named objects. A name that ends in / or the flag --recursive deletes everything below it and needs --yes. A missing object ends with code 66, and with --force the command goes on. Names that start with .azlin/ are refused.

Flags:

- `--recursive`: delete everything below the name
- `--yes`: confirm a delete of a whole prefix
- `--force`: go on when an object is missing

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

Dumps a database with the tool of its engine and uploads the dump, sealed to the public key. The tools are started as separate programs: pg_dump, mysqldump or mariadb-dump, mongodump and redis-cli. azdrive reads a sqlite file itself. The dump streams straight into the upload, compressed and sealed on this computer. The copy of a sqlite file and the dump of redis are written to disk first, and that file is a plain dump on disk.

The object is named <folder>/<set>/<UTC time>.<kind>.azb. A tool that exits with an error ends the command with code 10, and the upload is dropped.

This computer holds the PUBLIC key only: it makes backups, and the secret key that azdrive keygen made opens them on another computer.

A password stays off the command line: give a file with --password-file (mode 0600), or use what the tool reads itself: .pgpass, my.cnf, a service file. For sqlite the database is the path of the file.

When --set is left out, the set has the name of this server, the engine and the database: web1-3f9a2c-postgres-shop. The digits are of an id that this server draws once and keeps in its state folder; each job that hook install makes for the system has one of its own. A server that has its backups in the older set postgres-shop goes on there. A second database that would get the same set there (another host, another folder) is refused with code 64: give it a --set of its own.

The --keep rules count and remove the backups that this server made, also in a set that several servers share. Every other backup stays. A container that loses its state folder after each run lacks the means to tell its own backups: it goes on in the older set, keeps every backup, and says in each run what to add. azdrive backup status shows such a set. When azdrive finds damage in a sqlite file, the copy is stored, every older backup is kept, and the command ends with code 1. When the check of the copy leaves it open whether the database is whole, for example because the program of the database has a newer SQLite, the backup counts like any other, with a warning, and the newest backup that azdrive could check stays as well.

Flags:

- `--host HOST`: the host of the database server; default: what the tool uses
- `--port PORT`: the port of the database server
- `--user USER`: the user name for the database
- `--password-file FILE`: a file that holds only the password (mode 0600)
- `--all`: every database of the server
- `--method backup|dump`: sqlite only: backup (a copy of the file, default) or dump (SQL text)
- `--set NAME`: the name of the backup set (letters, digits, . _ -); default: this server, then the engine and the database, or dir and the name of the folder
- `--folder DIR`: the remote folder of all backups; default backups
- `-r, --recipient FILE`: the public key to seal to; default: the one of the login
- `--keep-last N`: after the backup, keep the newest N backups of the set
- `--keep-daily N`: keep the newest backup of each of the last N days
- `--keep-weekly N`: keep the newest backup of each of the last N weeks
- `--keep-monthly N`: keep the newest backup of each of the last N months
- `--keep-yearly N`: keep the newest backup of each of the last N years
- `--pre COMMAND`: run this shell command first; a failure stops the backup
- `--post COMMAND`: run this shell command after the backup, with AZDRIVE_BACKUP_STATUS (ok or failed) and AZDRIVE_BACKUP_KEY set; when it fails, the old backups all stay
- `--prom-dir DIR`: write a Prometheus textfile azdrive-<set>.prom here, for the node exporter

Examples:

```bash
azdrive backup db postgres shop --user shop --keep-daily 7 --keep-weekly 4
azdrive backup db sqlite /var/lib/app/app.db --set app
azdrive backup db mysql --all --password-file /etc/azdrive/mysql.pw
```

### `azdrive backup dir`

Back up a folder: new and changed files only, sealed to the public key.

```text
azdrive backup dir <path> [--exclude PATTERN ...] [flags]
```

Backs up a folder with everything below it. Every backup is whole: restore dir makes the folder of that day from it. Only the content of new and changed files is uploaded, sealed on this computer to the public key. A symbolic link stays a link. The mode, the owner, the group and the time of each file and folder are kept, and a file with two names stays one file. Sockets, pipes and devices are left out.

The objects are <folder>/<set>/<UTC time>.dir.azb for each backup, a list of the packs beside it (.refs), and the packs with the content in <folder>/<set>/data/. The backup counts from the moment its last object is stored. A run that stops half way goes on later after its last whole pack. The keep rules count each kind of backup in a set by itself. They and azdrive backup prune remove the packs that the last backup using them leaves behind, a week after they were made.

A file that this user is refused to read is named, and the command ends with code 3: the backup of the rest is stored, the monitoring hears of a failure, and the keep rules wait for a whole backup. A file that changes while it is read is kept as it was read, and named. When something is moved or deleted during the run, the folder is looked at a second time, and what was moved is found under its new name. For a database use azdrive backup db: the files of a running database belong together in one moment.

--exclude takes a pattern and can be given many times. '*.tmp' is for a name at any depth, '/cache' and 'var/log' are for a path from the folder, '**' stands for any folders, and a / at the end means folders only.

What is on the drive already is known from an index in the state folder of this computer, and the names of the packs are asked from the drive in every run. With a credential that may only write, and when the index is gone, every file is uploaded again.

Flags:

- `--exclude PATTERN`: leave out the files and folders of this pattern; can be given many times
- `--one-file-system`: stay on the disk of the folder: a disk mounted below it is kept as an empty folder
- `--pack-mib N`: the size of one pack in MiB, 1 to 4096; default 256. A stopped run goes on after its last whole pack
- `--set NAME`: the name of the backup set (letters, digits, . _ -); default: this server, then the engine and the database, or dir and the name of the folder
- `--folder DIR`: the remote folder of all backups; default backups
- `-r, --recipient FILE`: the public key to seal to; default: the one of the login
- `--keep-last N`: after the backup, keep the newest N backups of the set
- `--keep-daily N`: keep the newest backup of each of the last N days
- `--keep-weekly N`: keep the newest backup of each of the last N weeks
- `--keep-monthly N`: keep the newest backup of each of the last N months
- `--keep-yearly N`: keep the newest backup of each of the last N years
- `--pre COMMAND`: run this shell command first; a failure stops the backup
- `--post COMMAND`: run this shell command after the backup, with AZDRIVE_BACKUP_STATUS (ok or failed) and AZDRIVE_BACKUP_KEY set; when it fails, the old backups all stay
- `--prom-dir DIR`: write a Prometheus textfile azdrive-<set>.prom here, for the node exporter

Examples:

```bash
azdrive backup dir /srv/www --keep-daily 7 --keep-weekly 4
azdrive backup dir /home --set homes --exclude '.cache/' --exclude '*.tmp'
sudo azdrive hook install www --run-as root --yes -- backup dir /srv/www --keep-daily 7
```

### `azdrive backup command`

Back up what any command prints on standard output.

```text
azdrive backup command --set NAME [--kind WORD] [flags] -- <command> [args]
```

Runs the command after -- and uploads what it prints on standard output, sealed to the public key. Use it for any other tool: etcdctl snapshot save -, clickhouse-backup. A command that exits with an error ends this command with code 10, and the upload is dropped.

The command is started directly as a program, with the arguments as written. Keep a password out of its arguments.

Flags:

- `--kind WORD`: what the bytes are: tar, sql, dump, ...; default raw
- `--set NAME`: the name of the backup set (letters, digits, . _ -); default: this server, then the engine and the database, or dir and the name of the folder
- `--folder DIR`: the remote folder of all backups; default backups
- `-r, --recipient FILE`: the public key to seal to; default: the one of the login
- `--keep-last N`: after the backup, keep the newest N backups of the set
- `--keep-daily N`: keep the newest backup of each of the last N days
- `--keep-weekly N`: keep the newest backup of each of the last N weeks
- `--keep-monthly N`: keep the newest backup of each of the last N months
- `--keep-yearly N`: keep the newest backup of each of the last N years
- `--pre COMMAND`: run this shell command first; a failure stops the backup
- `--post COMMAND`: run this shell command after the backup, with AZDRIVE_BACKUP_STATUS (ok or failed) and AZDRIVE_BACKUP_KEY set; when it fails, the old backups all stay
- `--prom-dir DIR`: write a Prometheus textfile azdrive-<set>.prom here, for the node exporter

Examples:

```bash
azdrive backup command --set www --kind tar -- tar -C /srv/www -c .
```

### `azdrive backup status`

Show every set: how many backups, how much space, the newest.

```text
azdrive backup status [--folder DIR]
```

Shows a line for each set on the drive: the number of its backups, the space they take and the time of the newest. A set that only grows is marked: a container that loses its state folder after each run writes to it, and that container keeps every backup until it gets an id in AZDRIVE_SERVER.

Flags:

- `--folder DIR`: the remote folder of all backups; default backups

Examples:

```bash
azdrive backup status
azdrive backup status --json
```

### `azdrive backup list`

List the backups of a set.

```text
azdrive backup list <set> [--folder DIR]
```

Lists the backups of a set, newest first, with their size and time. Only the names of backups are shown. The names of the sets: azdrive backup status.

Flags:

- `--folder DIR`: the remote folder of all backups; default backups

Examples:

```bash
azdrive backup list web1-3f9a2c-postgres-shop
azdrive backup list app --json
```

### `azdrive backup prune`

Remove old backups of a set by the keep rules.

```text
azdrive backup prune <set> [--keep-daily N ...] [--all-servers] [--dry-run] [--folder DIR]
```

Keeps the newest backups by the rules and removes the rest. At least one --keep rule is needed. The newest backup always stays, and so does the newest one that azdrive could check. Only objects that are named like a backup and start with the backup magic are removed. A file that somebody else put in the folder stays.

The rules hold for the backups that this server made. With --all-servers they hold for every backup of the set, for those of each server and of each kind by itself: use it on the owner's computer, for servers that may only write. Backups of older versions lack the name of their server. They count as those of one more server, and --all-servers is the way to remove them.

With --dry-run the command says what it would remove and leaves every object in place.

Flags:

- `--keep-last N`: keep the newest N backups
- `--keep-daily N`: keep the newest backup of each of the last N days
- `--keep-weekly N`: keep the newest backup of each of the last N weeks
- `--keep-monthly N`: keep the newest backup of each of the last N months
- `--keep-yearly N`: keep the newest backup of each of the last N years
- `--all-servers`: the backups of every server, those of each by itself
- `--dry-run`: say what would go and leave every object in place
- `--folder DIR`: the remote folder of all backups; default backups

Examples:

```bash
azdrive backup prune app --keep-daily 7 --keep-monthly 12 --all-servers --dry-run
```

### `azdrive backup verify`

Read a backup to its end and check it.

```text
azdrive backup verify <set|object> [--restore-test] [--secret-file FILE] [--folder DIR]
```

Reads the backup, opens every chunk, and compares the size and the SHA-256 with the sealed trailer. It also checks that the time in the name is the time in the sealed record, which catches an old backup that was put under a new name. With a set name it takes the newest backup of the set.

For a backup of a folder every pack is read and every file is compared with its SHA-256. When files were unreadable at the time of the backup, they are named and the command ends with code 3.

With --restore-test the backup really goes back, into a scratch copy that is counted and removed: for postgres, mysql, mariadb and mongodb into a new database azdrive_test_<time> on the server of --host and --user, for sqlite into a file, for redis into a server of its own on a socket, for a folder into a folder. The files and the redis server are in the state folder of this computer. Every table is read to its end. A backup that goes back empty is a failure too (code 65). When the check of a restored sqlite file leaves it open whether the file is whole, for example because its program brings a collation of its own, the test says so. It ends with code 0 when the rows can be counted, and the file can be damaged all the same.

The SQL of a backup runs with the rights of the database user, so the test wants a user that reaches scratch databases only, and refuses one that reaches more: for postgres CREATE ROLE tester LOGIN CREATEDB, for mysql and mariadb GRANT ALL ON `azdrive\_test\_%`.* TO tester. --trust-backup lifts this. Events, views, foreign keys into other databases and statements for the whole server (its replication, its settings) are left out of the scratch copy of a mysql dump, and the command says how many.

Opening needs the secret key, so run it on the computer that holds it.

Flags:

- `--restore-test`: put the backup back into a scratch copy, count what came back, and remove the copy
- `--trust-backup`: restore test: run it as a user that reaches other databases too; the SQL in the backup then has all rights of that user
- `--host HOST`: restore test: the database server; default what the tool and its environment say
- `--port PORT`: restore test: the port of the database server
- `--user USER`: restore test: the database user
- `--password-file FILE`: restore test: a file (mode 0600) with the password of the user
- `--max-size GIB`: restore test, a dump of sqlite: how large the restored database may become, in GiB; default 20 times the dump, at least 1
- `--max-minutes NUMBER`: restore test of sqlite: how long SQLite may work on the dump and on the check of the new file; default 60 minutes and a second for each MiB
- `--secret-file FILE`: the secret key that opens the backup (a file written by azdrive keygen)
- `--folder DIR`: the remote folder of all backups; default backups

Examples:

```bash
azdrive backup verify web1-3f9a2c-postgres-shop --secret-file backups.key
azdrive backup verify web1-3f9a2c-postgres-shop --restore-test --host 127.0.0.1 --user tester --password-file pg.pw --secret-file backups.key
```

### `azdrive backup run`

Run a saved backup job.

```text
azdrive backup run <job>
```

Runs the job file <config folder>/jobs/<job>.job. The file holds one argument per line, starting with backup db, backup dir or backup command, for example the lines backup, db, postgres, shop. A line that starts with # is a comment. Only the owner may write the file, because it says what runs. This is what the scheduler entries of azdrive hook run.

Examples:

```bash
azdrive backup run nightly
```

### `azdrive backup detect`

Show the databases of this computer and the lines that back them up.

```text
azdrive backup detect [--scan DIR]
```

Looks at what this computer has and leaves it as it is: the dump tools on the search path (pg_dump, mysqldump, mariadb-dump, mongodump, redis-cli), the running services of systemd, the containers of docker and podman that run a database image, and whether the default port of each engine answers on 127.0.0.1 (a connect only). For each engine it prints the azdrive backup db line and the azdrive hook install line that would back it up. A word in capitals in a line is yours to replace.

--scan DIR also looks at the first bytes of the files below DIR to find SQLite databases. It skips links and stops after 200000 files.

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
azdrive restore db <engine> <backup> --to <name|path> [--secret-file FILE] [--overwrite-confirm NAME] [--with-access-to-other-databases]
```

Opens the backup with the owner's secret key and gives it to the restore tool of the engine: pg_restore for postgres, mysql for mysql and mariadb, mongorestore for mongodb. azdrive runs an SQL dump of sqlite itself, statement by statement, in the new file alone. A dump of sqlite has a limit on the size of the database and on the time (--max-size, --max-minutes), and a tenth of the free disk stays free: past that the restore stops with exit 10 and the half file is removed. A sqlite file and a redis dump.rdb are written as files. A sqlite file is checked before it gets its name: a damaged one is left as NAME.TIME.damaged, a file that was there stays, and the command stops with exit 65. When the check leaves it open whether the file is whole, the file takes the name if that is free. If a file is there, the restored one is left as NAME.TIME.unchecked, with exit 65 as well. When such a name is taken, the file gets a number behind it. <backup> is an object name ending in .azb, or a set name for its newest backup. When the newest one is a copy of a damaged database, or was made with its --pre and --post left out, the command stops with exit 65 and names it and the last good one: give the name of the one to take.

The backup is read and checked first (every chunk opened, the SHA-256 compared). Only a backup that checks out reaches a database. The database gets it from a second read, which is compared with the first: when the storage gives something else this time, the restore stops with exit 65 before the first difference.

An existing target stays as it is: a database or file that is there is refused with exit 73. To restore into it anyway, give its name in full: --overwrite-confirm NAME, the same text as --to. A dump of SQL goes into a new database or new file only. A log beside a sqlite target that holds something (-wal, -journal) is refused with 73 as well: stop the program and move the log away, or sqlite plays it into the restored file. A database this command made is left as it is when the tool fails, and the message says so.

Restoring needs the secret key, which belongs on the owner's computer and stays off the backup host. From a mysql dump of several databases only the statements of the database named by --to are applied, and statements for the whole server (its replication, its settings) are left out. A collation of another server (utf8mb4_unicode_520_ci on TiDB, utf8mb4_0900_ai_ci on an older MariaDB) becomes the unicode_ci of its character set, and one line names it. The SQL of a dump runs with the rights of --user, and everyone who holds the public key can make a backup. So for postgres, mysql and mariadb the server is asked first what the user reaches, and a user that reaches other databases is refused (code 2). Enough is a user for the restored database alone. --with-access-to-other-databases restores as an administrator, for a backup from a computer you trust. A mongodb backup goes back with mongorestore, and mongosh answers whether the database is there; a backup of one database takes the name of --to, and from one of several databases the one with that name is taken.

Flags:

- `--to NAME|PATH`: where it goes: a new database (postgres, mysql, mongodb), or the path of a new file (sqlite, redis)
- `--overwrite-confirm NAME`: restore into a target that is there. Must be the --to text, typed in full
- `--with-access-to-other-databases`: postgres, mysql, mariadb: restore as a user that reaches other databases too; the SQL in the backup can then change them
- `--max-size GIB`: sqlite, a dump of SQL: how large the restored database may become, in GiB; default 20 times the dump, at least 1
- `--max-minutes NUMBER`: sqlite: how long SQLite may work on the dump and on the check of the new file; default 60 minutes and a second for each MiB
- `--secret-file FILE`: the secret key that opens the backup (a file written by azdrive keygen)
- `--host HOST`: the database server; default what the tool and its environment say
- `--port PORT`: the port of the database server
- `--user USER`: the database user
- `--password-file FILE`: a file (mode 0600) with the password of the user (the password stays out of the arguments)
- `--folder DIR`: the remote folder of all backups; default backups
- `--dry-run`: print what would be started and leave everything as it is

Examples:

```bash
azdrive restore db postgres web1-3f9a2c-postgres-shop --to shop_restored --secret-file backups.key
azdrive restore db sqlite backups/app/20261209T031500Z.sqlite.azb --to /var/lib/app/app.db --secret-file backups.key
azdrive restore db mysql mysql-shop --to shop --overwrite-confirm shop --secret-file backups.key
```

### `azdrive restore dir`

Make a folder again from a folder backup.

```text
azdrive restore dir <set|object> --to PATH [--at TIME] [--force] [--setuid] [--with-hooks] [--secret-file FILE]
```

Makes the folder of a backup of azdrive backup dir. With the name of a set it takes the newest backup, and with --at the newest one made at or before that time. --to says where the folder goes. When it is missing, the command says where the folder was and stops: everyone who holds the public key can make a backup, so that path is yours to confirm.

The folder is made beside the target under another name. Every file is compared with its SHA-256, and then the finished folder is renamed. A restore that fails (a damaged backup, a full disk) removes its own half and leaves the target as it was.

A target that is there is refused with exit 73. With --force the old folder is renamed to <name>.before-<time> and stays beside the new one until you remove it.

Links, modes and times come back. A link that leads out of the folder comes back as well, and the command names it: what is behind it lies outside of the backup. The owners and groups come back by their names when root restores; for every other user the files belong to that user, and the command says how many. A program loses its set-user-id and set-group-id bits, and keeps them with --setuid.

The hooks and settings of a git repository can start programs, and so can a rebase or a cherry-pick that is under way. They come back beside the repository, as hooks.restored, config.restored, rebase-merge.restored and sequencer.restored, and the command names them. The repository works with a config that says only how its data is kept. Look at them (the commands of a rebase are in its git-rebase-todo) and give them their old names, or put them in place right away with --with-hooks.

Restoring needs the secret key, which belongs on the owner's computer.

Flags:

- `--at TIME`: the newest backup made at or before this time, in UTC: 2026-12-21 (the end of the day) or 2026-12-21T14:30
- `--to PATH`: the folder to make
- `--force`: take the place of a folder that is there; the old one is renamed and kept
- `--setuid`: keep the set-user-id and set-group-id bits of programs, for a backup you trust
- `--with-hooks`: put the hooks, the settings and the rebases under way of git repositories in place, for a backup you trust
- `--secret-file FILE`: the secret key that opens the backup (a file written by azdrive keygen)
- `--folder DIR`: the remote folder of all backups; default backups
- `--dry-run`: say which backup would go where, and leave everything as it is

Examples:

```bash
azdrive restore dir web1-3f9a2c-dir-www --to /srv/www-restored --secret-file backups.key
azdrive restore dir web1-3f9a2c-dir-www --at 2026-12-20 --to /srv/www --force --secret-file backups.key
```

## Schedules

### `azdrive hook install`

Run a backup job on a schedule: a systemd timer, launchd or cron.

```text
azdrive hook install <job> [--every hour|day|week|month] [--at HH:MM] [--yes] [-- backup db ...]
```

Puts azdrive backup run <job> on the scheduler of this computer. It uses launchd on a Mac (a property list of /Library/LaunchDaemons for the system, of ~/Library/LaunchAgents for a user), else systemd (a service and a timer) when it is there, else cron: a file of /etc/cron.d for the system, a marked block in the crontab of a user. Everything after -- is the backup and is saved as the job file; when it is left out, the job file must be there already.

Only --yes changes the computer. A dry run (the default) prints the files and the commands, and ends with the status the real run would end with, a refusal included.

Everything it writes carries the marker azdrive-hook v1 job=NAME. A file or a crontab block that lacks the marker belongs to somebody else and stays as it is. Running it again leaves the files as they are. azdrive hook uninstall takes it all away. Times are the local time of the computer. The job gets the PATH of the install, so the dump tools are found.

A job of the system names its user with --run-as; for root write --run-as root. Only root, or that user, may be able to change what the job starts: the program after -- has its full path, and it, each argument with a / in it (a web address aside) and every folder above them belong to root or to that user. In a job of root a text (sh -c) and a program that starts another one (env, sudo) are refused: put such a command into a script that belongs to root. The same holds for --pre and --post, and for the files of --config, --link and --recipient. Each run checks this again. When --pre or --post is refused, both are left out: the backup is made, the old ones all stay, and the run ends with code 1.

The job runs from another folder than yours: files in the backup after -- take absolute paths. A user hook of systemd runs only while the user is logged in, unless root runs loginctl enable-linger USER.

Flags:

- `--yes`: do it: write the files and run the commands (the default is to print them)
- `--every hour|day|week|month`: how often the job runs; default day
- `--at HH:MM`: the time, in the local time of the computer; default 03:15. For --every hour the minute, like :15
- `--on DAY`: the weekday (mon to sun) for --every week, the day of the month (1 to 28) for --every month
- `--scheduler systemd|cron|launchd`: use this scheduler; default: launchd on macOS, else systemd if it is there, else cron
- `--system`: for the whole computer (needs root); the default for root
- `--user`: for the current user only; the default for everyone else
- `--run-as USER`: system scope: the user the job runs as, for example postgres; for root write root
- `--exe PATH`: the absolute path of azdrive that the scheduler calls; default: this program

Examples:

```bash
azdrive hook install nightly --at 03:15 -- backup db postgres shop --keep-daily 7 --keep-weekly 4
sudo azdrive hook install nightly --run-as postgres --yes -- backup db postgres shop
azdrive hook install www --every week --on sun --user --yes -- backup dir /srv/www --exclude '*.log'
```

### `azdrive hook status`

Show the installed hooks, their next run and the last backups.

```text
azdrive hook status [<job>]
```

Lists the hooks that azdrive installed, for the whole computer and for the current user: the scheduler, the schedule, whether it is enabled, and for systemd the next and the last run. Below them the last run of each backup set from its status file. It only reads, and a plain user may run it.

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

Stops and removes what azdrive hook install made for the job: the timer and the service, the property list of launchd, the file of /etc/cron.d or the block of the crontab, and the job file. A file or block that lacks the azdrive marker is left alone and said. Only --yes changes the computer. A job that is installed nowhere ends well, and the command says so.

Flags:

- `--system`: the hook of the whole computer (needs root); the default for root
- `--user`: the hook of the current user; the default for everyone else
- `--keep-job`: leave the job file in place
- `--yes`: do it (the default is to print what would go)

Examples:

```bash
azdrive hook uninstall nightly
sudo azdrive hook uninstall nightly --yes
```

### `azdrive hook print`

Print the files of a hook from the arguments alone.

```text
azdrive hook print <job> [--scheduler systemd|cron|launchd] [--user] [-- backup db ...]
```

Prints the text azdrive hook install would write, for another computer or to keep in a configuration tool. It works from the arguments alone and leaves this computer as it is. The scheduler is systemd, or the one --scheduler names.

With --kubernetes-cronjob, --compose-sidecar or --docker-run it prints a snippet for a container instead: the backup after -- runs inside the container, which holds azdrive and the dump tool of the database. The snippet mounts the login (link.json, the public key and the credentials file) read-only, and the secrets stay in the mounted files. A compose sidecar runs every period; for a time of day use --kubernetes-cronjob, or cron on the host with --docker-run.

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
- `--run-as USER`: system scope: the user the job runs as, for example postgres; for root write root
- `--exe PATH`: the absolute path of azdrive that the scheduler calls; default: this program

Examples:

```bash
azdrive hook print nightly --scheduler cron -- backup db sqlite /var/lib/app/app.db
azdrive hook print nightly --kubernetes-cronjob --image registry.example/pg-azdrive:16 -- backup db postgres shop --host db --set shop
azdrive hook print nightly --compose-sidecar --every day -- backup db mysql shop --host db --set shop
```

## Login and keys

### `azdrive login`

Store the login of this computer from a link file.

```text
azdrive login --from-link FILE [--credentials FILE] [--recipient FILE] [--prefix P] [--system]
```

Reads a link file (the one the Workspace app writes for a server, or one you made) and stores it for this computer with mode 0600. The credential stays in its own file. The public key to seal to is stored with it. The login is checked against the storage; --no-check skips the check.

A secret comes from a file: the credential is a file, and the file must be mode 0600. The files go to the folder of the current user, or with --system to /etc/azdrive (root).

Flags:

- `--from-link FILE`: the link file to import (endpoint, bucket, credentials)
- `--credentials FILE`: the credentials file; default: the one the link names
- `-r, --recipient FILE`: the public key file to seal to; default: the one in the link
- `--prefix PREFIX`: put this in front of every remote name
- `--system`: store for every user of this computer (root)
- `--no-check`: skip the check of the login against the storage

Examples:

```bash
azdrive login --from-link ./drive.json --recipient ./backups.pub
```

### `azdrive logout`

Remove the login this tool stored.

```text
azdrive logout [--system]
```

Removes the link file and the credentials file that azdrive login wrote. Every other file stays.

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

Shows where the drive is, which public key backups are sealed to, whether a secret key is set for reading, and when the credential expires. It shows these facts and hides every secret.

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

An existing file is replaced only with --force.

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

## Azlin cloud drive

azdrive cloud sends every request over HTTPS, and every connection takes the hybrid key exchange groups. Its one transport is https; iroh is false in this build.

Every `azdrive cloud` command takes these flags instead of the ones above:

- `--json`: print one JSON object on stdout
- `--config FILE`: the shared config file (AZLIN_CONFIG; default ~/.azlin/config.json)
- `--profile NAME`: local, trial or production (AZLIN_PROFILE). Only a test build reads it
- `--token-url URL`: the token server (AZLIN_TOKEN_URL). Only a test build reads it
- `--s3-url URL`: the S3 endpoint, over the drive's own (AZLIN_S3_URL). Only a test build reads it
- `--meet-url URL`: the meeting server (AZMEET_WORKER)
- `--relay WHERE`: off, default or a relay address (AZMEET_RELAY)
- `--transport HOW`: auto, iroh or https (AZCLOUD_TRANSPORT). This program has https only
- `--iroh-node ID`: the node to dial over iroh (AZLIN_IROH_NODE). Only a test build reads it
- `--iroh-addr IP:PORT`: the address of that node (AZLIN_IROH_ADDR). Only a test build reads it
- `--state-dir DIR`: the state folder of this device (AZCLOUD_HOME; default: azcloud in the config folder of the system)
- `--data-dir DIR`: the data root of the Azlin apps (AZLIN_DATA)
- `--azlin-home DIR`: the .azlin folder (AZLIN_HOME; default ~/.azlin)
- `--drive ID`: which drive of the state folder; default: the current one
- `--device-name NAME`: the name of this device, the first time (AZCLOUD_DEVICE)
- `--no-refresh`: use the stored credentials as they are for this run
- `--allow-plain-secrets`: this computer lacks a keyring: keep the keys of the drive in the secrets file of the state folder, readable by this user only (any program of this user reads it). A command that would keep a key there stops and says so until this flag is given
- `-h, --help`: show this text

A flag beats the environment, the environment beats the config file, and the config file beats the default.

### `azdrive cloud config`

Show the endpoints and folders in use and where each came from.

```text
azdrive cloud config
```

Shows the endpoints and the folders this run would use, and where each value came from: a flag, the environment, the config file or a built-in default. It works from the settings of this computer and leaves the servers and the folders as they are.

Examples:

```bash
azdrive cloud config
azdrive cloud config --json
```

### `azdrive cloud signup`

Make a new encrypted drive at the token server.

```text
azdrive cloud signup [--storage LINE] [--tier SIZE] [--name NAME] [--recovery-out FILE] [--operator NAME]
```

Makes a new drive at the token server and encrypts it as it is made. The recovery code is shown once: on the screen, or in the file --recovery-out names, which only you can read. Keep it: the code alone recovers the drive. The path is tested first, and a path that fails the test stops the command before any drive is made. With --storage the account is opened on the storage servers of that azlin:// line, and --recovery-out is needed: the paper in that file brings the account back when every computer of it is lost. It also needs --name, the name that the people whom you let into your spaces read, and --device-name can name this computer. Both are sealed: no server can read them, and they cannot be changed later. A line with an invitation holds a secret, so it is read from standard input: --storage -

Flags:

- `--storage LINE`: open the account on these storage servers: the azlin:// line of the storage, or - for a line on standard input
- `--tier SIZE`: the size of the drive; default 100GB
- `--name NAME`: the name of the drive; default Azlin Storage. With --storage it is your own name
- `--recovery-out FILE`: write the recovery code into this file
- `--operator NAME`: the storage operator to sign up at, by its name or fingerprint; default: Azlin

Examples:

```bash
azdrive cloud signup --recovery-out ./recovery.txt
azdrive cloud signup --storage 'azlin://203.0.113.7:12611/KEY?map=ROOT' --name Anna --recovery-out ./paper.txt
azdrive cloud signup --storage - --name Anna --recovery-out ./paper.txt < invitation.txt
```

### `azdrive cloud invite`

Make a join code for another device.

```text
azdrive cloud invite [--member NAME] [--code-file FILE --words WORDS [--new-device-name NAME]] [--out FILE]
```

Makes a join code for another device. The code is a secret: whoever has it joins the drive once. It carries the key of an encrypted drive, sealed for the device that joins, so that device reads the files too. The code is printed, or with --out it goes into a file that only you can read. In an account on storage servers it goes the other way round: the new computer shows a code and six words (azdrive cloud join). The code comes in with --code-file, and the words that the new computer shows with --words. When they are the words of the code, the computer is let in, and the answer is a line that it needs. That line is no secret.

Flags:

- `--code-file FILE`: the file with the code that the new computer shows; - reads standard input
- `--words WORDS`: the six words on the screen of the new computer
- `--new-device-name NAME`: what your list of devices calls the new computer; it cannot be changed later
- `--member NAME`: the member the code is for: a family of tokens of its own
- `--out FILE`: write the code, or the line, into this file instead of printing it

Examples:

```bash
azdrive cloud invite --out ./join.txt
azdrive cloud invite --code-file ./code.txt --words 'tamo rida pelo nuka sibo vera'
```

### `azdrive cloud join`

Join the drive of a join code, or show a code to be let in.

```text
azdrive cloud join [--code-file FILE | -] [--out FILE]
```

This device joins the drive of a join code. The code is read from a file, or from standard input with a dash. A code on the command line would show in ps and in the history of the shell, so it is refused there. Without --code-file this computer comes into an account on storage servers: it makes its keys, shows a code and six words, and waits for the line that `azdrive cloud invite` gives on a computer of that account. The line comes on standard input. After a quarter of an hour the code is too old. When a colleague has let this computer in, it counts a day later: run the command again then, and it goes on without a code.

Flags:

- `--code-file FILE`: the file with the join code
- `--out FILE`: write the code and the words of this computer into this file (JSON) instead of showing them

Examples:

```bash
azdrive cloud join --code-file ./join.txt
azdrive cloud join
```

### `azdrive cloud devices`

List the devices of your account on storage servers.

```text
azdrive cloud devices
```

Lists your devices as the signed list of the account has them: since when each one is in, and whether it still has to wait. This computer reads and checks the list itself. The servers add the day on which each one was seen last, and say when two computers use the key of one device: then somebody may have copied it. It is for an account on storage servers.

Examples:

```bash
azdrive cloud devices --json
```

### `azdrive cloud status`

Show the drive, the credentials and the nodes of this device.

```text
azdrive cloud status
```

Shows the drive this device is on, until when its credentials last, and the nodes it knows. It reads the state folder only.

Examples:

```bash
azdrive cloud status --json
```

### `azdrive cloud encryption`

Say whether the drive is encrypted and this device has its key.

```text
azdrive cloud encryption
```

Says whether the drive is encrypted and whether this device keeps its key. With --json the word state is one of encrypted, locked, setup_pending, new, not_encrypted or undecided.

Examples:

```bash
azdrive cloud encryption --json
```

### `azdrive cloud encrypt`

Encrypt the drive from this device.

```text
azdrive cloud encrypt --yes [--out FILE]
```

Makes the keys of the drive on this device and encrypts it. The recovery code is shown once: keep it, the code alone recovers the drive. Files that are in the drive already stay as they are. Only --yes encrypts; the default says what it would do.

Flags:

- `--yes`: do it
- `--out FILE`: write the recovery code into this file instead of the screen

Examples:

```bash
azdrive cloud encrypt --yes --out ./recovery.txt
```

### `azdrive cloud unlock`

Get the drive key from the wrap of this device in the bucket.

```text
azdrive cloud unlock
```

Gets the key of the drive onto this device from the wrap that the drive keeps for it in the bucket. Use it when azdrive cloud encryption says locked.

Examples:

```bash
azdrive cloud unlock
```

### `azdrive cloud recover`

Get the drive key with the recovery code, or come back with the paper or two cards.

```text
azdrive cloud recover --code-file FILE | - | --paper FILE | --contacts FILE [--yes] [--recovery-out FILE]
```

This device gets the key of the drive with the recovery code. The code is read from a file, or from standard input with a dash; a code on the command line is refused.

In an account on storage servers the paper brings you back when every computer of yours is lost. So do the cards of two people (azdrive cloud way-back): put the text of both into one file. The first run takes every other device of yours out and lets this computer in, and it needs --yes for that. This computer then waits, two days with the paper and two weeks with the cards, so that somebody can say no when it is not you. Run the same command again after that time. It makes a new key and a new paper, for which --recovery-out names the file. The cards go on to work.

Flags:

- `--code-file FILE`: the file with the recovery code
- `--paper FILE`: the file with the text of the paper; - reads standard input
- `--contacts FILE`: the file with the texts of two cards; - reads standard input
- `--yes`: take every other device of yours out
- `--recovery-out FILE`: write the new paper into this file

Examples:

```bash
azdrive cloud recover --code-file ./recovery.txt
azdrive cloud recover --paper ./paper.txt --yes
azdrive cloud recover --contacts ./two-cards.txt --recovery-out ./new-paper.txt
```

### `azdrive cloud way-back`

Make a new paper, or cards for three people who can bring you back.

```text
azdrive cloud way-back --recovery-out FILE | --cards-out FILE [--yes]
```

Makes what brings you back when every device of yours is lost, in an account on storage servers. --recovery-out names the file for a new paper. --cards-out makes cards for three people whom you trust: for ./card.txt they are ./card.txt.1, ./card.txt.2 and ./card.txt.3. One card alone is worth nothing. Two together bring you back, and could also take over your account, so give each to another person. Print the files, then delete them. What one device alone has made counts after thirty days, because it could be a stolen one; what you had before counts until then. When something new waits already, --yes puts this in its place.

Flags:

- `--recovery-out FILE`: write a new paper into this file
- `--cards-out FILE`: write three cards into files with this name and a number
- `--yes`: also when others wait that would then never count

Examples:

```bash
azdrive cloud way-back --recovery-out ./paper.txt --cards-out ./card.txt
```

### `azdrive cloud new-key`

Find your key with the paper, or make a new one.

```text
azdrive cloud new-key --paper FILE | --contacts FILE | [--recovery-out FILE] [--lock-others [--erase]] --yes
```

For an account on storage servers, when a colleague has let this computer in and it does not have your key. As long as another device of yours is in the account, that one gives the key when you open AzDrive there. Otherwise --paper or --contacts finds it, also with a paper that does not count any more, and nothing is lost.

Without both the command makes a new key. The files that only you could open stay closed then, until you find a paper of yours and run the command again with it. Files that others have too open again. --recovery-out writes a new paper; without it the paper that you have stays the one that brings you back. Only --yes makes a key.

Flags:

- `--paper FILE`: the text of your paper; - reads standard input
- `--contacts FILE`: the texts of the cards of two people, one below the other; - reads standard input
- `--recovery-out FILE`: the new paper; only this user can read the file
- `--lock-others`: take every other device of yours out with it, for example a stolen phone that has the key
- `--erase`: these devices also delete the files of the account, a day later
- `--yes`: do it

Examples:

```bash
azdrive cloud new-key --paper ./paper.txt
azdrive cloud new-key --recovery-out ./new-paper.txt --yes
```

### `azdrive cloud sign-out`

Sign out on this computer and delete its keys.

```text
azdrive cloud sign-out --yes [--leave-uploads] [--closed]
```

For a computer that you sell or give away, in an account on storage servers. It takes itself out of the account and deletes its keys and what it has seen of the storage. The files in your folders stay. When some files have not reached the storage yet, nothing is done and it says how many. Another device of yours, your paper or your cards let you in again. For a computer that is gone, use azdrive cloud lockdown on another one.

Flags:

- `--yes`: do it
- `--leave-uploads`: also when some files have not reached the storage; your other devices never get them
- `--closed`: also when the storage says that the account is closed, and shows no proof

Examples:

```bash
azdrive cloud sign-out --yes
```

### `azdrive cloud rotate`

Lock the drive down and make a new drive key.

```text
azdrive cloud rotate --yes [--out FILE]
```

For the day you think the drive was taken. It locks the drive down: every other device, key and link is revoked. Then it makes a new drive key. The new recovery code is shown once. Run azdrive cloud reencrypt afterwards. The keys change only with --yes.

Flags:

- `--yes`: do it
- `--out FILE`: write the new recovery code into this file instead of the screen

Examples:

```bash
azdrive cloud rotate --yes --out ./recovery.txt
```

### `azdrive cloud reencrypt`

Put every file into a new object under the new key.

```text
azdrive cloud reencrypt [--erase-old-versions --yes]
```

Run it after azdrive cloud rotate: every file goes into a new object under the new key.

With --erase-old-versions and --yes the old versions, the objects the old key still opens, are erased for good once every file is done; one unreadable file keeps them all.

Flags:

- `--erase-old-versions`: erase the old versions when every file is done
- `--yes`: confirm the erasing

Examples:

```bash
azdrive cloud reencrypt
azdrive cloud reencrypt --erase-old-versions --yes
```

### `azdrive cloud packs`

Tidy the packs that small files share.

```text
azdrive cloud packs
```

Small files share packs. This clears up the uploads that a crash left half done, and repacks the packs that are less than half live. The old packs leave the drive after 90 days, like every old version.

Examples:

```bash
azdrive cloud packs
```

### `azdrive cloud leaving`

Show the old versions and deleted files that leave the drive next.

```text
azdrive cloud leaving [--keep | --go-on | --clean]
```

The drive keeps old versions and deleted files for 90 days. Then they leave it, and their space is free again. This lists what leaves in the next week. An idle AzDrive deletes what is past its time every day; on a server run --clean once a day.

What a link opens stays as long as the link. The 90 days begin with the first cleaning that sees the change, and the deleting starts 90 days after the last change that an older version of the programs made.

Flags:

- `--keep`: keep everything for 90 days more
- `--go-on`: take --keep back
- `--clean`: delete what is past its time now

Examples:

```bash
azdrive cloud leaving
azdrive cloud leaving --clean
```

### `azdrive cloud mail-server`

Let your own mail server store a copy of each mail.

```text
azdrive cloud mail-server [<file|-> --out FILE | REQUEST --end --yes]
```

Lets a mail server of your own put a copy of each mail into the drive, in an account on storage servers. On the server, azdrive deliver key prints one line with its public key; that line is no secret, and it comes in as a file or on standard input. The server can put mails into its mailbox in the drive, and it can read nothing there. --out gets one line for AzWorkspace, which writes the settings on the server. This line is a secret: whoever has it can sign in as this server. So it goes into a file that only you can read. The command a second time for the same server gives it a new key: the mailbox stays, and the key before does not count any more.

Without more words it lists the mail servers. REQUEST --end --yes takes one out: it stores no mail any more, and the mails that are there stay. REQUEST is the first eight digits in the list; AzWorkspace shows the same ones.

Flags:

- `--out FILE`: the file for the line that AzWorkspace takes
- `--end`: take the mail server out
- `--yes`: confirm it

Examples:

```bash
azdrive cloud mail-server ./sender.txt --out ./for-azworkspace.txt
azdrive cloud mail-server
azdrive cloud mail-server 49c1a0b2 --end --yes
```

### `azdrive cloud people`

The people of your account on storage servers: list, invite, let in, remove.

```text
azdrive cloud people [invite --name NAME [--mail ADDRESS] [--as member|guest] --out FILE | let-in --code-file FILE [--words WORDS] [--out FILE] | withdraw PERSON --yes | role PERSON ROLE --yes | suspend PERSON --yes | resume PERSON --yes | remove PERSON --yes | come --invitation FILE --recovery-out FILE [--out FILE] --yes | come --code-file FILE | come --end --yes]
```

Without more words it lists the people as the signed list of the account has them. PERSON is a name in it, or the first eight digits of a number. The role is owner, admin, member or guest.

Somebody comes in with three texts. invite writes a line into a file. The line is a secret, so send it to that person alone. The other person runs people come --invitation on a computer that is in no account: it shows six words, writes the answer for you and the paper that brings this person back when the computer is lost. let-in shows the six words of the answer. When the other person reads the same ones to you, give them with --words, and send the text that you get. people come --code-file ends it. The answer and the last text are no secret. When somebody changes the account in between, run let-in again with the same answer.

suspend locks every device of a person out, and resume lets the person go on with the devices, groups and rights of before. An owner or an administrator of the whole account does that. An order that waits says from when on it counts, and the list shows it until then.

Flags:

- `--name NAME`: what the people of the account read; no server can read it, and it cannot be changed later
- `--mail ADDRESS`: the address to which the invitation goes, for the list
- `--as ROLE`: member or guest: as what the person is invited
- `--code-file FILE`: the text of the other person; - reads standard input
- `--words WORDS`: the six words that the other person has read to you
- `--invitation FILE`: the line that you got; - reads standard input
- `--recovery-out FILE`: the paper of the person who comes in; only this user can read the file
- `--out FILE`: write the line or the text into this file
- `--end`: forget the invitation that was begun on this computer
- `--yes`: do it

Examples:

```bash
azdrive cloud people
azdrive cloud people invite --name Bob --out ./for-bob.txt
azdrive cloud people come --invitation ./for-bob.txt --recovery-out ./paper.txt --out ./answer.txt --yes
azdrive cloud people let-in --code-file ./answer.txt --words 'tamo rida pelo nuka sibo vera' --out ./welcome.txt
```

### `azdrive cloud git-remote`

Git's remote helper over the drive index.

```text
azdrive cloud git-remote <remote> <url>
```

Speaks git's remote helper protocol over the drive index. The program git-remote-azlin runs it for git clone azlin::drive://<drive id>; git starts it.

### `azdrive cloud info`

Show the token server's view of the drive.

```text
azdrive cloud info
```

Asks the token server what it knows of the drive and prints it.

Examples:

```bash
azdrive cloud info
```

### `azdrive cloud refresh`

Get new credentials and the node list at once.

```text
azdrive cloud refresh
```

Gets new credentials and the list of nodes from the token server at once, ahead of the next command that finds them due. On storage servers the answer also says when the paid time of the account ends; after a payment this command takes that line away.

Examples:

```bash
azdrive cloud refresh
```

### `azdrive cloud transport`

Show which transport the requests take and why.

```text
azdrive cloud transport [--parallel N]
```

Shows how requests reach the drive and why. This program sends every request over https, so it says iroh in this build: false.

Flags:

- `--parallel N`: how many requests the drive runs at once

Examples:

```bash
azdrive cloud transport
```

### `azdrive cloud up`

Upload a file through the encryption and the drive index.

```text
azdrive cloud up <file> [--key KEY]
```

Uploads a file through the encryption and the drive index. The file is read in parts: a big one goes up in parts, and can be resumed. An Azlin drive is encrypted, so this device first shows that the drive is: a drive that fails the proof (a new one, one of another format, a bucket that hides its key files) is refused, and the bucket stays as it was.

Flags:

- `--key KEY`: the name in the drive; default uploads/<the name of the file>

Examples:

```bash
azdrive cloud up ./report.pdf --key reports/2026.pdf
```

### `azdrive cloud down`

Download a file, decrypted.

```text
azdrive cloud down <key> <file> [--yes]
```

Downloads the file of the drive that has the name <key> into <file>. It is decrypted a segment at a time. A file that is there stays: only --yes replaces it.

Flags:

- `--yes`: replace the file that is there

Examples:

```bash
azdrive cloud down reports/2026.pdf ./report.pdf
```

### `azdrive cloud ls`

List the files under a prefix.

```text
azdrive cloud ls [prefix]
```

Lists the files of the drive whose names start with the prefix; with the prefix left out, all of them.

Examples:

```bash
azdrive cloud ls reports/
```

### `azdrive cloud rm`

Delete a file.

```text
azdrive cloud rm <key>
```

Deletes the file of the drive that has the name <key>.

Examples:

```bash
azdrive cloud rm reports/2026.pdf
```

### `azdrive cloud sync`

Refused: the sync of AzDrive takes a folder through the encryption.

```text
azdrive cloud sync
```

Refused, and it exits 1. An Azlin drive is always encrypted, and the sync of AzDrive goes through the encryption: use the sync of AzDrive for a folder.

### `azdrive cloud share`

Say who has your files, give them to somebody, or take them away.

```text
azdrive cloud share [PERSON --as viewer|editor|manager | PERSON --end --yes]
```

For an account on storage servers. Without more words it says with whom the files are shared. PERSON is a name in the list of azdrive cloud people, or the first eight digits of a number. A new manager counts a day later, and until then another manager can stop it. With --end the storage gives that person nothing more, and the files that are saved from then on get a new key; what the person has copied stays there.

For a drive of the token server it is refused, and it exits 1: such a drive is always encrypted, and Share in AzDrive goes through the encryption.

Flags:

- `--as ROLE`: viewer reads, editor writes too, manager also says who else has the files
- `--end`: take the files away from this person
- `--yes`: do it

Examples:

```bash
azdrive cloud share
azdrive cloud share Bob --as editor
```

### `azdrive cloud lockdown`

Revoke every other device, key and link of the drive.

```text
azdrive cloud lockdown --yes [--erase]
```

Revokes every other device, key and public link of the drive at once. This device goes on with new credentials; every other one must join again. Only --yes revokes. In an account on storage servers --erase also tells the others to delete the files of the account that lie on them. That counts a day later, and until then a device of yours that is in the account can stop it.

Flags:

- `--yes`: do it
- `--erase`: the other devices also delete the files of the account, a day later

Examples:

```bash
azdrive cloud lockdown --yes
```

### `azdrive cloud lockdown-cancel`

Cancel a lockdown that waits for the recovery code.

```text
azdrive cloud lockdown-cancel --code-file FILE | -
```

Cancels a pending lockdown that was made with the recovery key. The recovery code signs the cancel: the token of this device needs that signature. The code is read from a file, or from standard input with a dash.

Flags:

- `--code-file FILE`: the file with the recovery code

Examples:

```bash
azdrive cloud lockdown-cancel --code-file ./recovery.txt
```

### `azdrive cloud restore`

Restore objects as they were at a time.

```text
azdrive cloud restore <prefix> --as-of TIME
```

Asks for the objects under the prefix to be restored as they were at TIME. The request is queued and its id is printed; azdrive cloud restore-status shows how far it is.

Flags:

- `--as-of TIME`: the time, as RFC 3339 (2026-12-01T09:00:00Z)

Examples:

```bash
azdrive cloud restore reports/ --as-of 2026-12-01T09:00:00Z
```

### `azdrive cloud restore-status`

Show the progress of a restore.

```text
azdrive cloud restore-status <id>
```

Shows how far the restore with this id is.

Examples:

```bash
azdrive cloud restore-status r_123
```

### `azdrive cloud operator`

Add, list and remove storage operators other than Azlin.

```text
azdrive cloud operator list | add CARD [--yes] | remove NAME [--yes] | test [ADDRESS] | prices NAME
```

A storage operator sells drives from its own servers. It gives you a card: a file, or a link that starts with azlin-operator:. The short form of the command is azdrive operator.

add shows the name, the address and the fingerprint of the card. Compare the fingerprint with the one the operator tells you, then add it with --yes. CARD is the file, the link, or a dash for standard input. A newer card of the same operator replaces the older one.

Drives of an operator work like your other drives: sign up with cloud signup --operator NAME, or join with a code. Their requests go to the hosts on the card only.

remove takes an operator off this computer. With drives of it on this computer it asks for --yes: they stop until the card is added again.

test adds the test cluster of this computer (azctl dev up). prices shows the prices an operator has signed.

Flags:

- `--yes`: do it

Examples:

```bash
azdrive cloud operator add ./operator-card.json
azdrive cloud operator add ./operator-card.json --yes
azdrive cloud operator list
azdrive cloud operator test
```

### `azdrive cloud gc`

Delete the blobs that sit outside every sync index.

```text
azdrive cloud gc <prefix> | cloud gc --azlin [--grace-hours HOURS] [--dry-run]
```

Deletes the blobs under the prefix that sit outside every sync index and are past the grace time. With --azlin it takes the two prefixes of the Azlin apps. With --dry-run it says what it would delete and keeps every blob; it is the only command that reads --dry-run.

Flags:

- `--azlin`: the two prefixes of the Azlin apps, instead of one
- `--grace-hours HOURS`: keep blobs younger than this; default 24
- `--dry-run`: say what would be deleted and keep every blob
- `--parallel N`: how many requests the drive runs at once

Examples:

```bash
azdrive cloud gc --azlin --dry-run
```

## Environment

The same keys work as `AZDRIVE_KEY=value` lines in a config file. Keys and credentials are files, and a variable names the file.

| Variable | What it sets |
| --- | --- |
| `AZDRIVE_CONFIG` | the config file to read (AZDRIVE_KEY=value lines, mode 0600 if it holds a URL) |
| `AZDRIVE_CONFIG_DIR` | the folder of the login files; default ~/.config/azdrive, or /etc/azdrive with --system |
| `AZDRIVE_STATE_DIR` | where unfinished uploads and job records are kept; default ~/.local/state/azdrive |
| `AZDRIVE_SERVER` | the id of this server, 8 to 64 letters, digits, . _ -: the keep rules remove the backups with this id. Default: a random id that stays in AZDRIVE_STATE_DIR; a container that loses its state folder after each run needs one here |
| `AZDRIVE_LINK` | the link file: where the drive is and how to sign in |
| `AZDRIVE_RECIPIENT` | the public key file to seal to |
| `AZDRIVE_SECRET_FILE` | the secret key file that opens sealed objects (for get and restore) |
| `AZDRIVE_PREFIX` | put this in front of every remote name |
| `AZDRIVE_FOLDER` | the folder of the backups (backups) |
| `AZDRIVE_JSON` | 1: print JSON, as --json |
| `AZDRIVE_QUIET` | 1: print the result only, as --quiet |
| `AZDRIVE_PING_URL` | a healthchecks.io style URL: /start, the URL itself and /fail are called around a backup. It is a secret: keep it in the config file (mode 0600) |
| `AZDRIVE_PROM_DIR` | write a Prometheus textfile for each backup set here, as --prom-dir |

## Exit codes

The exit code is the same on every command. A script can act on it. With `--json` the error is one JSON object with a stable `code` word.

| Code | Name | Meaning |
| --- | --- | --- |
| 0 | `ok` | done |
| 1 | `failed` | failed while running |
| 2 | `refused` | a local file is missing or refused, and the command leaves everything as it is |
| 3 | `incomplete` | the folder backup is stored, or restored, and some files of the folder were unreadable when it was made, or its links are missing because the disk of the restore takes files and folders only: their names are printed |
| 10 | `tool-failed` | a dump or restore tool exited with an error, and the upload is dropped |
| 11 | `storage-full` | the drive is full or the object is too large |
| 12 | `exists` | the object is there already and the command was told to create only |
| 64 | `usage` | wrong arguments |
| 65 | `integrity` | a checksum or an authentication tag differs, or the stream is cut |
| 66 | `not-found` | the remote object is missing |
| 73 | `cannot-create` | the target exists and an overwrite waits for its confirmation, or a file in the way is left as it is |
| 74 | `io` | a read or write error on this computer |
| 75 | `try-later` | the storage is silent; try again later |
| 77 | `denied` | the credential was refused or has expired, or root is needed |
| 78 | `config` | the login is missing, a link or key file is bad, or a file is too open |

<!-- END generated by `azdrive help markdown` -->
