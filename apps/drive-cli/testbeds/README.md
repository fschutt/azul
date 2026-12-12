# Test beds of azdrive

The unit tests of azdrive use fakes for every program they start. These beds use the real thing: a real S3 server, real databases, real
schedulers. They run in CI (job `azdrive_testbeds`) and on any throw-away computer.

A bed prints `PASS name` or `FAIL name` for each check and ends with `TESTBED-RESULT PASS` or `TESTBED-RESULT FAIL`. Do not run them on a
computer you care about: they install packages, start services and write to `/etc`.

| Script | Where | What it proves |
| --- | --- | --- |
| `linux.sh` | Ubuntu 22.04 | `login`, `put`, `get`, `backup db` and `restore db` for SQLite, PostgreSQL, MySQL, MariaDB, MongoDB and Redis against an S3 server; `hook` for systemd (`systemd-analyze verify`, a service run), cron (`/etc/cron.d`, a user crontab) and a container without systemd |
| `macos.sh` | macOS 15 | `hook install`, `status` and `uninstall` with launchd: `plutil -lint`, `launchctl print`, a kickstarted run |

`linux.sh` takes bed names as arguments: `sqlite postgres sample mysql mariadb mongodb redis systemd cron container`. Without arguments it runs all. The bed `sample` needs `postgres` before it. It runs one session and prints each command with its real output as `SAMPLE` lines. `sample-session.txt` is that output from one CI run. The documentation quotes it.
`AZDRIVE=path` names the program under test.

## Where the stand-ins come from

| Stand-in | Source |
| --- | --- |
| S3 server | versitygw v1.12.0, a Go binary that serves a folder as S3. `github.com/versity/versitygw/releases`. MinIO is not used: it no longer publishes binaries or images (the download answers 410). |
| S3 client for the bucket | The AWS CLI of the runner image (installed with pip when it is missing). |
| SQLite, PostgreSQL 14, MySQL 8.0, Redis 6.0 | The packages of Ubuntu 22.04, `apt-get install`. |
| MariaDB 11 | The official image `mariadb:11`. The test mounts the azdrive program into the container and runs it there. |
| MongoDB 7 | The official image `mongo:7` for the server. The MongoDB Database Tools 100.9.4 from `fastdl.mongodb.org` for `mongodump` and `mongorestore`. |
| systemd and cron | The ones of the runner. |
| Container without systemd | The image `debian:12-slim`. |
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
- MongoDB has no `restore db`. The bed restores with `azdrive get - | mongorestore --archive`.
- There is no `--restore-test` yet. The beds restore into a new database and count the rows themselves.
- Windows (Task Scheduler) has no bed yet.
- A GitHub runner has no GUI session. The launchd bed installs a job in the domain of the user that the runner provides. If that
  domain is not there, the bed says so.
