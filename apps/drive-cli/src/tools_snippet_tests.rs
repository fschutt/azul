//! `azdrive hook print --kubernetes-cronjob | --compose-sidecar | --docker-run`: the snippets for
//! containers, as exact text. They are printed and nothing else happens.

use crate::{
    tools::{schedule, snippets, units},
    tools_harness::World,
};

const BACKUP: [&str; 8] = ["backup", "db", "postgres", "shop", "--host", "db", "--set", "shop"];
/// The id of the job, given: without it each print draws a new one.
const ID: &str = "nightly-3f9a2c71";

fn world(name: &str) -> World {
    let mut w = World::bare(name);
    w.set("AZDRIVE_SERVER", ID);
    w
}

const ID_NOTE: &str = "\
# AZDRIVE_SERVER is the id of this job. The keep rules remove the backups with this id only. Keep it when you change the job, and give every
# copy of the job an id of its own.
";

fn print(w: &mut World, flags: &[&str], backup: &[&str]) -> crate::tools_harness::Out {
    let mut args = vec!["hook", "print", "nightly"];
    args.extend_from_slice(flags);
    args.push("--");
    args.extend_from_slice(backup);
    w.run(&args, b"")
}

const LOGIN_NOTE: &str = "\
# \"credentials_file\": \"/etc/azdrive/credentials.json\", the path inside the container.
";

#[test]
fn a_kubernetes_cronjob_is_printed_as_documented() {
    let mut w = world("snippet-k8s");
    let out = print(&mut w, &["--kubernetes-cronjob"], &BACKUP);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let want = format!(
        "\
# azdrive-hook v1 job=nightly kind=kubernetes-cronjob
# The image holds azdrive and the dump tool of your database, for example: FROM postgres:16, then COPY azdrive /usr/local/bin/.
# The Secret azdrive-login holds link.json, recipient.pub and credentials.json. link.json names the credentials by the path inside the
# container: \"credentials_file\": \"/etc/azdrive/credentials.json\". Make the Secret with:
#   kubectl create secret generic azdrive-login --from-file=link.json --from-file=recipient.pub --from-file=credentials.json
# A backup with --password-file /etc/azdrive/db.pw needs that file in the Secret too (--from-file=db.pw).
{ID_NOTE}# The schedule is every day at 03:15, in the time zone of the cluster's controller (usually UTC).
apiVersion: batch/v1
kind: CronJob
metadata:
  name: azdrive-nightly
spec:
  schedule: \"15 3 * * *\"
  concurrencyPolicy: Forbid
  successfulJobsHistoryLimit: 3
  failedJobsHistoryLimit: 3
  jobTemplate:
    spec:
      backoffLimit: 0
      template:
        spec:
          restartPolicy: Never
          containers:
            - name: azdrive
              image: \"azdrive:latest\"
              command: [\"azdrive\"]
              args:
                - \"backup\"
                - \"db\"
                - \"postgres\"
                - \"shop\"
                - \"--host\"
                - \"db\"
                - \"--set\"
                - \"shop\"
              env:
                - {{ name: AZDRIVE_CONFIG_DIR, value: \"/etc/azdrive\" }}
                - {{ name: AZDRIVE_STATE_DIR, value: \"/tmp/azdrive\" }}
                - {{ name: AZDRIVE_SERVER, value: \"nightly-3f9a2c71\" }}
              volumeMounts:
                - {{ name: login, mountPath: \"/etc/azdrive\", readOnly: true }}
                - {{ name: state, mountPath: \"/tmp/azdrive\" }}
          volumes:
            - name: login
              secret:
                secretName: \"azdrive-login\"
                defaultMode: 0400
            - name: state
              emptyDir: {{}}
"
    );
    assert_eq!(out.out(), want);
    assert_eq!(units::marked_job(&out.out()).as_deref(), Some("nightly"), "the marker names the job");
    assert!(w.starts().is_empty(), "print starts nothing: {:?}", w.starts());
}

#[test]
fn the_schedule_image_and_secret_name_of_a_cronjob_follow_the_flags() {
    let mut w = World::bare("snippet-k8s-flags");
    let out = print(
        &mut w,
        &["--kubernetes-cronjob", "--every", "week", "--on", "mon", "--at", "04:30", "--image", "registry.example/pg-azdrive:16", "--secret-name", "my.login"],
        &BACKUP,
    );
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = out.out();
    assert!(text.contains("  schedule: \"30 4 * * 1\"\n"), "{text}");
    assert!(text.contains("# The schedule is every Mon at 04:30,"), "{text}");
    assert!(text.contains("              image: \"registry.example/pg-azdrive:16\"\n"), "{text}");
    assert!(text.contains("                secretName: \"my.login\"\n"), "{text}");
    assert!(text.contains("kubectl create secret generic my.login --from-file=link.json"), "{text}");
}

#[test]
fn a_compose_sidecar_runs_the_backup_in_a_loop_and_keeps_dollar_signs_for_the_shell() {
    let mut w = world("snippet-compose");
    let out = print(&mut w, &["--compose-sidecar"], &BACKUP);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let want = format!(
        "\
# azdrive-hook v1 job=nightly kind=compose-sidecar
# The image holds azdrive and the dump tool of your database, for example: FROM postgres:16, then COPY azdrive /usr/local/bin/.
# It runs when it starts and then every 86400 seconds (every day at 03:15), not at a time of day. For a time of day use cron on the host with `azdrive hook print --docker-run`.
# ./azdrive holds link.json, recipient.pub and credentials.json, mode 0400 or 0600. link.json names the credentials as
{LOGIN_NOTE}{ID_NOTE}services:
  azdrive-nightly:
    image: \"azdrive:latest\"
    restart: unless-stopped
    environment:
      AZDRIVE_CONFIG_DIR: \"/etc/azdrive\"
      AZDRIVE_STATE_DIR: \"/tmp/azdrive\"
      AZDRIVE_SERVER: \"nightly-3f9a2c71\"
    volumes:
      - \"./azdrive:/etc/azdrive:ro\"
    entrypoint: [\"sh\", \"-c\", \"seconds=$$1; shift; while true; do azdrive \\\"$$@\\\" || echo \\\"azdrive: the backup failed, the next try is in $$seconds s\\\" >&2; sleep \\\"$$seconds\\\"; done\", \"sh\"]
    command: [\"86400\", \"backup\", \"db\", \"postgres\", \"shop\", \"--host\", \"db\", \"--set\", \"shop\"]
"
    );
    assert_eq!(out.out(), want);

    let with_dollar = print(&mut w, &["--compose-sidecar", "--every", "hour"], &["backup", "command", "--set", "x", "--", "sh", "-c", "echo $HOME"]);
    assert_eq!(with_dollar.code, 0, "{}", with_dollar.stderr);
    let text = with_dollar.out();
    assert!(text.contains("    command: [\"3600\", \"backup\", \"command\", \"--set\", \"x\", \"--\", \"sh\", \"-c\", \"echo $$HOME\"]\n"), "compose reads $: {text}");
}

#[test]
fn a_word_of_a_sidecar_is_no_part_of_its_script() {
    let mut w = world("snippet-compose-words");
    let entrypoint = |text: &str| text.lines().find(|line| line.contains("entrypoint:")).map(str::to_string);
    let plain = print(&mut w, &["--compose-sidecar"], &BACKUP).out();
    let hostile = print(&mut w, &["--compose-sidecar"], &["backup", "command", "--set", "x", "--", "echo", "it's; touch marker"]).out();
    assert!(hostile.contains("\"it's; touch marker\""), "{hostile}");
    assert!(entrypoint(&plain).is_some() && entrypoint(&plain) == entrypoint(&hostile), "{hostile}");
}

#[test]
fn a_docker_run_line_is_printed_as_documented() {
    let mut w = world("snippet-docker");
    let out = print(&mut w, &["--docker-run"], &BACKUP);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let want = format!(
        "\
# azdrive-hook v1 job=nightly kind=docker-run
# The image holds azdrive and the dump tool of your database, for example: FROM postgres:16, then COPY azdrive /usr/local/bin/.
# /etc/azdrive on the host holds link.json, recipient.pub and credentials.json. link.json names the credentials as
{LOGIN_NOTE}# Add --network host when the database listens on the host.
{ID_NOTE}docker run --rm \\
  -e AZDRIVE_CONFIG_DIR=/etc/azdrive -e AZDRIVE_STATE_DIR=/tmp/azdrive \\
  -e AZDRIVE_SERVER=nightly-3f9a2c71 \\
  -v /etc/azdrive:/etc/azdrive:ro \\
  azdrive:latest \\
  azdrive backup db postgres shop --host db --set shop
"
    );
    assert_eq!(out.out(), want);

    let quoted = print(&mut w, &["--docker-run"], &["backup", "command", "--set", "x", "--", "sh", "-c", "echo it's"]);
    assert!(quoted.out().contains("  azdrive backup command --set x -- sh -c 'echo it'\\''s'\n"), "{}", quoted.out());
}

/// The container keeps no state folder: with one id for all, or with a new one each night, the keep rules
/// would remove another job's backups or none at all.
#[test]
fn every_print_has_an_id_of_its_own_and_a_given_one_stays() {
    let mut w = World::bare("snippet-id");
    let id = |text: &str| text.split("AZDRIVE_SERVER=").nth(1).unwrap().split(' ').next().unwrap().to_string();
    let one = id(&print(&mut w, &["--docker-run"], &BACKUP).out());
    let two = id(&print(&mut w, &["--docker-run"], &BACKUP).out());
    assert_eq!((one.len(), two.len()), (32, 32));
    assert_ne!(one, two);
    w.set("AZDRIVE_SERVER", &one);
    assert_eq!(id(&print(&mut w, &["--docker-run"], &BACKUP).out()), one, "the same job printed again");
    let prune = ["backup", "prune", "shop", "--keep-last", "3", "--all-servers"];
    let mut other = World::bare("snippet-id-prune");
    assert!(!print(&mut other, &["--docker-run"], &prune).out().contains("AZDRIVE_SERVER"), "a prune has no backups of its own");
}

#[test]
fn the_json_of_a_snippet_carries_the_text() {
    let mut w = World::bare("snippet-json");
    let mut args = vec!["hook", "print", "nightly", "--docker-run", "--json", "--"];
    args.extend_from_slice(&BACKUP);
    let v = w.run(&args, b"").json();
    assert_eq!((v["ok"].as_bool(), v["kind"].as_str(), v["job"].as_str()), (Some(true), Some("docker-run"), Some("nightly")));
    assert!(v["content"].as_str().unwrap().contains("docker run --rm \\\n"));
}

#[test]
fn a_snippet_needs_a_backup_and_refuses_what_does_not_apply() {
    let mut w = World::bare("snippet-usage");
    let cases: &[(&[&str], &[&str], &str)] = &[
        (&["--kubernetes-cronjob", "--docker-run"], &BACKUP, "exclude each other"),
        (&["--kubernetes-cronjob"], &[], "needs the backup after --"),
        (&["--docker-run", "--scheduler", "cron"], &BACKUP, "do not apply"),
        (&["--docker-run", "--user"], &BACKUP, "do not apply"),
        (&["--docker-run", "--exe", "/x/azdrive"], &BACKUP, "do not apply"),
        (&["--docker-run", "--image", "bad image"], &BACKUP, "is not the name of an image"),
        (&["--kubernetes-cronjob", "--secret-name", "Bad_Name"], &BACKUP, "is not a name for a Kubernetes Secret"),
        (&["--kubernetes-cronjob", "--every", "year"], &BACKUP, "--every"),
        (&["--image", "x:1"], &BACKUP, "goes with --kubernetes-cronjob"),
        (&["--secret-name", "x"], &BACKUP, "goes with --kubernetes-cronjob"),
        (&["--docker-run"], &["put", "-", "a"], "starts with backup db"),
        (&["--docker-run"], &["backup", "db", "postgres", "shop"], "--set NAME"),
    ];
    for (flags, backup, word) in cases {
        let mut args = vec!["hook", "print", "nightly"];
        args.extend_from_slice(flags);
        if !backup.is_empty() {
            args.push("--");
            args.extend_from_slice(backup);
        }
        let out = w.run(&args, b"");
        assert_eq!(out.code, 64, "{args:?}: {}", out.stderr);
        assert!(out.stderr.contains(word), "{args:?} should say {word:?}: {}", out.stderr);
    }
}

#[test]
fn a_sidecar_runs_every_period_of_the_schedule() {
    let rows = [
        (Some("hour"), 3600),
        (None, 86_400),
        (Some("week"), 7 * 86_400),
        (Some("month"), 30 * 86_400),
    ];
    for (every, seconds) in rows {
        let s = schedule::parse(every, None, None).unwrap();
        assert_eq!(snippets::interval_seconds(&s), seconds, "{every:?}");
    }
}
