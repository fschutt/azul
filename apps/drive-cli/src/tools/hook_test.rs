use std::{fs, sync::Arc};

use crate::tools_harness::{Program, World};

fn computer(name: &str) -> World {
    let mut w = World::bare(name);
    w.parts.vars.remove("AZDRIVE_STATE_DIR");
    w.set("HOME", "/home/tester");
    w.set("USER", "tester");
    w.set("PATH", "/usr/bin:/bin");
    for dir in ["etc/azdrive", "home/tester"] {
        fs::create_dir_all(w.path("root").join(dir)).unwrap();
    }
    let id = Program {
        stdout: b"1000\n".to_vec(),
        ..Program::default()
    };
    w.program("id", id);
    w
}

/// The crontab was read up to 64 KiB, and that beginning was written back: every line after it was
/// gone. Letters that are not UTF-8 were replaced.
#[test]
fn a_crontab_that_cannot_be_read_whole_is_not_written() {
    let long = "0 3 * * * /usr/local/bin/report --all\n"
        .repeat(2_000)
        .into_bytes();
    for (what, text) in [
        ("long", long),
        ("latin-1", b"0 3 * * * /srv/K\xf6ln/run\n".to_vec()),
    ] {
        let mut w = computer(&format!("hook-crontab-{what}"));
        let crontab = Program {
            stdout: text,
            code_when: Some(Arc::new(|_| 0)),
            ..Program::default()
        };
        w.program("crontab", crontab);
        let args = [
            "hook",
            "install",
            "nightly",
            "--user",
            "--scheduler",
            "cron",
            "--yes",
            "--",
            "backup",
            "db",
            "sqlite",
            "/x.db",
        ];
        let out = w.run(&args, b"");
        assert_eq!(out.code, 73, "{what}: {}", out.stderr);
        assert!(out.stderr.contains("left as it is"), "{}", out.stderr);
        let wrote = w
            .starts()
            .iter()
            .any(|s| s.program == "crontab" && s.args != ["-l"]);
        assert!(!wrote, "{what}: {:?}", w.starts());
    }
}

/// The job file is readable by everyone: a password of the dump tool in it was, too.
#[test]
fn a_job_with_a_password_in_it_is_refused() {
    let mut w = computer("hook-password");
    for (engine, flags) in [
        ("mysql", &["-pSECRET"][..]),
        ("mongodb", &["-p", "SECRET"]),
        ("redis", &["-a", "SECRET"]),
        ("mariadb", &["--password=SECRET"]),
    ] {
        let mut args = vec!["hook", "print", "nightly", "--", "backup", "db", engine];
        if engine != "redis" {
            args.push("shop");
        }
        args.push("--");
        args.extend_from_slice(flags);
        let out = w.run(&args, b"");
        assert_eq!(out.code, 64, "{engine}: {} {}", out.out(), out.stderr);
        assert!(
            out.stderr.contains("--password-file"),
            "{engine}: {}",
            out.stderr
        );
        assert!(!out.stderr.contains("SECRET"), "{}", out.stderr);
    }
    // The flags may come before the engine, and `backup command` may start a dump tool.
    for args in [
        &[
            "backup", "db", "--host", "db1", "mysql", "shop", "--", "-pSECRET",
        ][..],
        &[
            "backup",
            "command",
            "--set",
            "shop",
            "--",
            "/usr/bin/mysqldump",
            "-pSECRET",
            "shop",
        ],
        &[
            "backup", "command", "--set", "shop", "--", "env", "PGPASSWORD=SECRET", "pg_dump", "shop",
        ],
        &[
            "backup", "command", "--set", "shop", "--", "sh", "-c", "export MYSQL_PWD='SECRET'; mysqldump shop",
        ],
        &[
            "backup", "command", "--set", "shop", "--", "sh", "-c", "cd /srv && mysqldump --password=SECRET shop",
        ],
        &[
            "backup", "command", "--set", "shop", "--", "docker", "exec", "db", "mysqldump", "-uroot", "-pSECRET", "shop",
        ],
        &[
            "backup", "command", "--set", "shop", "--", "env", "REDISCLI_AUTH=SECRET", "redis-cli", "--rdb", "-",
        ],
        &[
            "backup", "command", "--set", "shop", "--", "docker", "exec", "db", "/usr/bin/mysqldump", "-pSECRET",
        ],
        &["backup", "command", "--set", "shop", "--", "env", "B2_APPLICATION_KEY=SECRET", "restic"],
        &["backup", "command", "--set", "shop", "--", "env", "AZURE_STORAGE_KEY=SECRET", "restic"],
        &["backup", "command", "--set", "shop", "--", "env", "AWS_SECRET_ACCESS_KEY=SECRET", "restic"],
    ] {
        let out = w.run(
            &[&["hook", "print", "nightly", "--"][..], args].concat(),
            b"",
        );
        assert_eq!(out.code, 64, "{args:?}: {}", out.stderr);
        assert!(!out.stderr.contains("SECRET"), "{}", out.stderr);
    }
    let tar = [
        "hook", "print", "nightly", "--", "backup", "command", "--set", "www", "--", "tar", "-cp",
        ".",
    ];
    assert_eq!(
        w.run(&tar, b"").code,
        0,
        "another program's -p is no password"
    );
    // A file with the password, or a value that is read when the job runs, is the right way.
    for right in [
        &["restic", "--password-file", "/etc/restic.pw", "dump", "latest", "/"][..],
        &["env", "RESTIC_PASSWORD_FILE=/etc/restic.pw", "restic", "dump", "latest", "/"],
        &["sh", "-c", "PGPASSWORD=$(cat /etc/shop.pw) pg_dump shop"],
        &["docker", "exec", "-e", "LANG=C", "db", "pg_dump", "shop"],
        &["sh", "-c", "mysqldump shop | pigz -p 4"],
        &["docker", "exec", "db", "sh", "-c", "exec mysqldump --all-databases -uroot -p\"$MYSQL_ROOT_PASSWORD\""],
        &["sh", "-c", "mysqldump -p\"$(cat /etc/shop.pw)\" shop"],
        &["tar", "-C", "/var/lib/mysql", "-cpf", "-", "."],
        &["docker", "exec", "mysql", "tar", "-cpf", "-", "/data"],
        &["env", "GPG_KEY=ABCD1234", "duplicity"],
        &["env", "AWS_ACCESS_KEY_ID=AKIA1234", "restic", "dump", "latest", "/"],
        &["env", "BORG_PASSPHRASE_FD=3", "PASSWORD_STORE_DIR=/x", "borg", "create"],
        &["psql", "shop", "-c", "copy (select * from t where is_token=true) to stdout"],
    ] {
        let out = w.run(&[&["hook", "print", "nightly", "--", "backup", "command", "--set", "shop", "--"][..], right].concat(), b"");
        assert_eq!(out.code, 0, "{right:?}: {}", out.stderr);
    }
    // A port is no password.
    let port = [
        "hook", "print", "nightly", "--", "backup", "db", "mysql", "shop", "--", "-P3307",
    ];
    assert_eq!(w.run(&port, b"").code, 0);
}
