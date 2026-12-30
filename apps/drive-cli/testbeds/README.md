# Test beds of azdrive

The unit tests of azdrive use fakes for every program they start. These beds use the real thing: a real S3 server, real databases, real
schedulers. They run in CI (job `azdrive_testbeds`) and on any throw-away computer.

A bed prints `PASS name` or `FAIL name` for each check and ends with `TESTBED-RESULT PASS` or `TESTBED-RESULT FAIL`. Do not run them on a
computer you care about: they install packages, start services and write to `/etc`.

| Script | Where | What it proves |
| --- | --- | --- |
| `linux.sh` | Ubuntu 22.04 | `login`, `put`, `get`, `backup db` and `restore db` for SQLite, PostgreSQL, MySQL, MariaDB, MongoDB and Redis against an S3 server; `hook` for systemd (`systemd-analyze verify`, a service run), cron (`/etc/cron.d`, a user crontab) and a container without systemd |
| `restore.sh` | any Linux computer, as a normal user, with nothing installed and own ports | back up, damage, restore, compare: `restore db` and `backup verify --restore-test` for PostgreSQL, MariaDB, MongoDB, Redis and SQLite; forged dumps that try to start a program, to read a file of this computer or to reach another database; `backup dir` and `restore dir` with 10,000 files, a folder that moves during the run, two servers with one name, a killed run, a full disk and a file that grows; no password in a command line |
| `macos.sh` | macOS 15 | `hook install`, `status` and `uninstall` with launchd: `plutil -lint`, `launchctl print`, a kickstarted run |

`linux.sh` takes bed names as arguments: `sqlite postgres sample mysql mariadb mongodb redis systemd cron container`. Without arguments it runs all. The bed `sample` needs `postgres` before it. It runs one session and prints each command with its real output as `SAMPLE` lines. `sample-session.txt` is that output from one CI run. The documentation quotes it.
`AZDRIVE=path` names the program under test. `restore.sh` also takes `DB=folder` with the unpacked databases: `pg/bin`, `mariadb/bin`,
`mongod/bin`, `mongotools/bin`, `mongosh/bin` and `bin/` (`sqlite3`, `redis-server`, `redis-cli`, `versitygw`). It is run by hand, not in CI.

## Where the stand-ins come from

| Stand-in | Source |
| --- | --- |
| S3 server | versitygw v1.12.0, a Go binary that serves a folder as S3. `github.com/versity/versitygw/releases`, compared with the SHA-256 in `s3.sh`. A folder of its data is a bucket. MinIO is not used: it no longer publishes binaries or images (the download answers 410). |
| SQLite, PostgreSQL 14, MySQL 8.0, Redis 6.0 | The packages of Ubuntu 22.04, `apt-get install`. |
| MariaDB 11 | The official image `mariadb:11.8.9`, by its SHA-256. The test mounts the azdrive program into the container and runs it there. |
| MongoDB 7 | The official image `mongo:7.0.48` for the server, by its SHA-256. The MongoDB Database Tools 100.9.4 from `fastdl.mongodb.org` for `mongodump` and `mongorestore`. |
| For `restore.sh`: PostgreSQL 16.6, Redis 7.2.6, SQLite 3.47.2 | The source archives of postgresql.org, redis.io and sqlite.org, compiled. |
| For `restore.sh`: MariaDB 11.4.4, MongoDB 7.0.15 with tools 100.10.0 and mongosh 2.3.4 | The binary archives of archive.mariadb.org and mongodb.com. |
| systemd and cron | The ones of the runner. |
| Container without systemd | The image `debian:bookworm-20261123-slim`, by its SHA-256. |
| launchd | The one of the macOS 15 runner. |

## Known deviations from a real deployment

Read these before you trust a green run for more than it says.

- versitygw is not Azlin storage. It has no versioning and no access policies. A write-only credential is therefore not tested: the beds
  use one credential that can do everything.
- The data is small and made up: 5000 rows for PostgreSQL, a few for the rest. There is no test of a multi-gigabyte dump and none of a
  connection that breaks half-way.
- The version of the client tool and of the server are the same in every bed. A `pg_dump` 16 against a server 14 is not tested.
- The MySQL user is granted `PROCESS` and `SHOW_ROUTINE`. A user without `PROCESS` makes `mysqldump` 8.0.21 and later fail on tablespaces
  unless the backup is given `-- --no-tablespaces`. This is a MySQL rule, the bed only grants what a dump needs.
- Cron and systemd jobs are started by hand (`systemctl start`, running the line of cron with an empty environment). The beds do not wait
  for the clock.
- The MongoDB bed of `linux.sh` restores with `azdrive get - | mongorestore --archive`. `restore db mongodb` is in `restore.sh`.
- `restore.sh` runs as a normal user, so owners and set-user-id bits that come back when root restores are not tested. Neither is MySQL
  itself with a restore test (MariaDB is), nor TLS to a database, nor a forged archive of `pg_dump`.
- The packs that no backup needs are removed a week after they were made. The bed does not wait: only the unit tests, with a clock of
  their own and a folder as the drive, see it.
- The bed `diskfull` needs user name spaces for its small disk. Ubuntu 24.04 does not allow them to a normal user.
- Windows (Task Scheduler) has no bed yet.
- A GitHub runner has no GUI session. The launchd bed installs a job in the domain of the user that the runner provides. If that
  domain is not there, the bed says so.
