//! `backup detect`: pretend tools, services, containers and ports, and a folder as the root of the
//! files for `--scan`.

use crate::{
    tools::detect::{published_port, running_services},
    tools_harness::{Program, World},
};

fn tool(stdout: &str) -> Program {
    Program {
        stdout: stdout.as_bytes().to_vec(),
        ..Program::default()
    }
}

const UNITS: &str = "\
postgresql@16-main.service loaded active running PostgreSQL Cluster 16-main
ssh.service                loaded active running OpenBSD Secure Shell server
cron.service               loaded active running Regular background program processing daemon
mysqlrouter.service        loaded active running MySQL Router
redis-server.service       loaded active exited  Redis for something else
";

fn detect(w: &mut World, extra: &[&str]) -> crate::tools_harness::Out {
    let mut args = vec!["backup", "detect"];
    args.extend_from_slice(extra);
    w.run(&args, b"")
}

#[test]
fn what_is_found_is_the_tool_the_service_and_the_port_with_the_lines_that_back_it_up() {
    let mut w = World::bare("detect-pg");
    w.program("pg_dump", tool(""));
    w.program("pg_dumpall", tool(""));
    w.program("systemctl", tool(UNITS));
    *w.ports.lock().unwrap() = vec![5432, 3306];
    let out = detect(&mut w, &[]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = out.out();
    assert!(text.starts_with("azdrive backup detect: what this computer has. Nothing was changed.\n"), "{text}");
    let postgres = "\
postgres
  tools      /usr/bin/pg_dump, /usr/bin/pg_dumpall
  service    postgresql@16-main (running)
  port       5432 answers on 127.0.0.1
  backup     azdrive backup db postgres DATABASE
  schedule   sudo azdrive hook install postgres-DATABASE --run-as postgres --yes -- backup db postgres DATABASE --keep-daily 7 --keep-weekly 4
  where      DATABASE is the database to back up (psql -l lists them)
";
    assert!(text.contains(postgres), "{text}");
    assert!(!text.contains("ssh") && !text.contains("mysqlrouter"), "a service that is not a database is not listed: {text}");
    assert!(!text.contains("redis"), "a service that is not running is not listed: {text}");
    assert!(
        text.contains("mysql\n  tools      none of mysqldump is on the search path. Install the client package of mysql\n  port       3306 answers on 127.0.0.1\n"),
        "a server without a client tool is said, without lines that cannot run: {text}"
    );
    assert!(!text.contains("--password-file /etc/azdrive/db.pw"), "no line for an engine without its tool: {text}");

    let starts: Vec<String> = w.starts().iter().map(|s| s.program.clone()).collect();
    assert_eq!(starts, ["systemctl"], "only the lists are asked for, no dump tool is started: {starts:?}");
}

#[test]
fn the_shared_port_belongs_to_the_engine_that_has_a_tool() {
    let mut w = World::bare("detect-mariadb");
    w.program("mariadb-dump", tool(""));
    *w.ports.lock().unwrap() = vec![3306];
    let text = detect(&mut w, &[]).out();
    assert!(text.contains("mariadb\n  tools      /usr/bin/mariadb-dump\n  port       3306 answers on 127.0.0.1\n"), "{text}");
    assert!(!text.contains("\nmysql\n"), "{text}");
    assert!(text.contains("  backup     azdrive backup db mariadb DATABASE --user USER --password-file /etc/azdrive/db.pw\n"), "{text}");
    assert!(text.contains("  schedule   azdrive hook install mariadb-DATABASE --yes -- backup db mariadb DATABASE"), "no sudo and no --run-as for a user that is not known: {text}");

    // root reads a line that hook install takes from root
    w.parts.platform.account = crate::tools::platform::Account::Root;
    let text = detect(&mut w, &[]).out();
    assert!(text.contains("  schedule   azdrive hook install mariadb-DATABASE --run-as root --yes -- backup db mariadb DATABASE"), "{text}");
}

#[test]
fn containers_get_the_published_port_or_a_sidecar() {
    let mut w = World::bare("detect-containers");
    w.program(
        "docker",
        tool("shop-db\tpostgres:16\t0.0.0.0:5433->5432/tcp, :::5433->5432/tcp\ncache\tregistry.example/lib/redis:7.2\t6379/tcp\nweb\tnginx:1\t0.0.0.0:80->80/tcp\n"),
    );
    let text = detect(&mut w, &[]).out();
    assert!(text.contains("  container  docker shop-db: image postgres:16\n               azdrive backup db postgres DATABASE --host 127.0.0.1 --port 5433\n"), "{text}");
    assert!(
        text.contains("  container  docker cache: image registry.example/lib/redis:7.2\n               no port is published. Put azdrive in a sidecar: azdrive hook print JOB --compose-sidecar -- backup db redis --host cache --set NAME\n"),
        "{text}"
    );
    let line = text.lines().find_map(|line| line.split_once("sidecar: azdrive ")).expect("the line for the sidecar").1;
    let words: Vec<&str> = line.split(' ').collect();
    let printed = w.run(&words, b"");
    assert_eq!(printed.code, 0, "what it suggests is taken: {line}: {}", printed.stderr);
    assert!(!text.contains("nginx"), "{text}");

    let mut broken = World::bare("detect-docker-down");
    broken.program(
        "docker",
        Program {
            code: 1,
            stderr: "permission denied while trying to connect to the Docker daemon socket".to_string(),
            ..Program::default()
        },
    );
    let out = detect(&mut broken, &[]).out();
    assert!(out.contains("note: docker is installed and did not answer `docker ps`: permission denied"), "{out}");
}

#[test]
fn scan_finds_sqlite_files_by_their_first_bytes_and_nothing_else() {
    let mut w = World::bare("detect-scan");
    w.program("sqlite3", tool(""));
    let mut sqlite = b"SQLite format 3\0".to_vec();
    sqlite.resize(1024, 0);
    for (name, bytes) in [
        ("root/var/lib/app/app.db", sqlite.clone()),
        ("root/var/lib/app/notes.txt", vec![b'x'; 1024]),
        ("root/var/lib/app/tiny.db", b"SQLite format 3\0".to_vec()),
        ("root/var/lib/app/.git/hidden.db", sqlite.clone()),
        ("root/var/lib/other/deep/er/cache.sqlite", sqlite),
    ] {
        w.write(name, &bytes);
    }
    let out = detect(&mut w, &["--scan", "/var/lib"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = out.out();
    assert!(text.contains("SQLite files below /var/lib\n"), "{text}");
    assert!(
        text.contains("  /var/lib/app/app.db\n    azdrive backup db sqlite /var/lib/app/app.db\n    azdrive hook install sqlite-app --yes -- backup db sqlite /var/lib/app/app.db --keep-daily 7\n"),
        "{text}"
    );
    assert!(text.contains("/var/lib/other/deep/er/cache.sqlite"), "{text}");
    assert!(!text.contains("notes.txt") && !text.contains("tiny.db") && !text.contains("hidden.db"), "{text}");

    // a user of the server chose these names, and root reads the output (S0041)
    let mut head = b"SQLite format 3\0".to_vec();
    head.resize(1024, 0);
    w.write("root/srv/$(touch pwned).db", &head);
    w.write("root/srv/a\u{1b}[2Jb.db", &head);
    let theirs = detect(&mut w, &["--scan", "/srv"]).out();
    assert!(!theirs.lines().any(|line| line.contains("azdrive ") && line.contains("$(")), "a line to copy: {theirs}");
    let job = "      backup\n      db\n      sqlite\n      /srv/$(touch pwned).db\n      --keep-daily\n      7\n    azdrive hook install sqlite-touch-pwned --yes\n";
    assert!(theirs.contains(job), "{theirs}");
    assert!(!theirs.contains('\u{1b}') && theirs.contains("/srv/a<U+001B>[2Jb.db\n    this name has"), "{theirs}");

    let none = detect(&mut w, &["--scan", "/nowhere"]).out();
    assert!(none.contains("SQLite files below /nowhere\n  none found\n"), "{none}");
}

#[test]
fn json_has_the_same_findings_for_machines() {
    let mut w = World::bare("detect-json");
    w.program("pg_dump", tool(""));
    w.program("systemctl", tool(UNITS));
    *w.ports.lock().unwrap() = vec![5432];
    let v = detect(&mut w, &["--json"]).json();
    assert_eq!(v["ok"], true);
    let engines = v["engines"].as_array().unwrap();
    assert_eq!(engines.len(), 1);
    assert_eq!(engines[0]["engine"], "postgres");
    assert_eq!(engines[0]["ready"], true);
    assert_eq!(engines[0]["tools"][0], "/usr/bin/pg_dump");
    assert_eq!(engines[0]["services"][0], "postgresql@16-main");
    assert_eq!(engines[0]["port"], 5432);
    assert_eq!(engines[0]["backup"], "azdrive backup db postgres DATABASE");
    assert_eq!(engines[0]["lines"][1]["kind"], "schedule");
}

#[test]
fn a_computer_with_nothing_says_so_and_a_name_is_refused() {
    let mut w = World::bare("detect-none");
    let out = detect(&mut w, &[]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.out().contains("No database tool, service or container was found."), "{}", out.out());
    assert!(w.starts().is_empty());
    let named = detect(&mut w, &["postgres"]);
    assert_eq!(named.code, 64, "{}", named.stderr);
}

#[test]
fn the_pieces_of_the_listings_are_read_as_documented() {
    assert_eq!(
        running_services(UNITS),
        ["postgresql@16-main", "ssh", "cron", "mysqlrouter"],
        "an exited service is not running"
    );
    assert_eq!(published_port("0.0.0.0:5433->5432/tcp, :::5433->5432/tcp", 5432), Some(5433));
    assert_eq!(published_port("0.0.0.0:80->80/tcp", 5432), None);
    assert_eq!(published_port("6379/tcp", 6379), None, "a port that is not published has no host port");
    assert_eq!(published_port("127.0.0.1:16379->6379/tcp", 6379), Some(16379));
}
