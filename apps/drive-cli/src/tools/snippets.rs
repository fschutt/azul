//! Ready snippets for containers: a Kubernetes CronJob, a Docker Compose sidecar and a `docker run`
//! line. `azdrive hook print` prints them and nothing else: no file is written and no program is
//! started. They hold the backup itself (the arguments after `--`), not a job file, so the container
//! needs the login and the keys and nothing more.
//!
//! The image is the one thing azdrive cannot know: it must hold the `azdrive` program and the dump
//! tool of the database (`pg_dump`, `mysqldump`, ...). The snippets say so in their first lines.

use super::{exit::Failure, schedule::Schedule, units};

/// What the snippets are made from.
pub struct SnippetInput<'a> {
    pub job: &'a str,
    /// The backup: `backup db postgres shop ...`.
    pub args: &'a [String],
    pub schedule: &'a Schedule,
    pub image: &'a str,
    /// The Kubernetes Secret that holds the login files.
    pub secret_name: &'a str,
    /// The id of the job ([`super::server::VARIABLE`]): the container keeps no state folder, so nothing
    /// else tells its backups from those of another one.
    pub server: Option<&'a str>,
}

/// Where the login is inside the container.
pub static CONFIG_DIR: &str = "/etc/azdrive";
/// Where a run keeps its work files inside the container.
pub static STATE_DIR: &str = "/tmp/azdrive";

fn check(input: &SnippetInput<'_>) -> Result<(), Failure> {
    if !units::valid_job(input.job) {
        return Err(Failure::usage(format!("\"{}\" is not a name for a job", input.job)));
    }
    let image_ok = !input.image.is_empty()
        && input.image.len() <= 255
        && input
            .image
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | ':' | '@'));
    if !image_ok {
        return Err(Failure::usage(format!("--image: \"{}\" is not the name of an image", input.image)));
    }
    let secret_ok = !input.secret_name.is_empty()
        && input.secret_name.len() <= 253
        && input.secret_name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.'));
    if !secret_ok {
        return Err(Failure::usage(format!(
            "--secret-name: \"{}\" is not a name for a Kubernetes Secret (lowercase letters, digits, - and .)",
            input.secret_name
        )));
    }
    if input.args.iter().any(|a| a.chars().any(char::is_control)) {
        return Err(Failure::usage("the backup after -- has an argument with a control character"));
    }
    Ok(())
}

/// A string for YAML: JSON is YAML.
fn yaml(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string())
}

/// A word for a POSIX shell.
fn shell(text: &str) -> String {
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+' | '=' | ',' | ':' | '@'));
    if plain {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

fn shell_line(args: &[String]) -> String {
    std::iter::once("azdrive".to_string())
        .chain(args.iter().map(|a| shell(a)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn server_note(input: &SnippetInput<'_>) -> String {
    input.server.map_or_else(String::new, |_| {
        format!(
            "# {} is the id of this job. The keep rules remove the backups with this id only. Keep it when you change the job, and give every\n# copy of the job an id of its own.\n",
            super::server::VARIABLE
        )
    })
}

fn image_note() -> &'static str {
    "# The image holds azdrive and the dump tool of your database, for example: FROM postgres:16, then COPY azdrive /usr/local/bin/.\n"
}

/// The seconds between two runs of a sidecar for a schedule.
#[must_use]
pub fn interval_seconds(schedule: &Schedule) -> u64 {
    use super::schedule::Every;
    match schedule.every {
        Every::Hour => 3600,
        Every::Day => 86_400,
        Every::Week => 7 * 86_400,
        Every::Month => 30 * 86_400,
    }
}

/// A Kubernetes CronJob.
///
/// # Errors
///
/// A usage failure (64) for a name that is not one.
pub fn kubernetes_cronjob(input: &SnippetInput<'_>) -> Result<String, Failure> {
    check(input)?;
    let mut out = String::new();
    out.push_str(&format!("# {} kind=kubernetes-cronjob\n", units::job_marker(input.job)));
    out.push_str(image_note());
    out.push_str(&format!(
        "# The Secret {name} holds link.json, recipient.pub and credentials.json. link.json names the credentials by the path inside the\n# container: \"credentials_file\": \"{CONFIG_DIR}/credentials.json\". Make the Secret with:\n#   kubectl create secret generic {name} --from-file=link.json --from-file=recipient.pub --from-file=credentials.json\n# A backup with --password-file {CONFIG_DIR}/db.pw needs that file in the Secret too (--from-file=db.pw).\n",
        name = input.secret_name
    ));
    out.push_str(&server_note(input));
    out.push_str(&format!("# The schedule is {}, in the time zone of the cluster's controller (usually UTC).\n", input.schedule.describe()));
    out.push_str("apiVersion: batch/v1\nkind: CronJob\nmetadata:\n");
    out.push_str(&format!("  name: azdrive-{}\n", input.job));
    out.push_str("spec:\n");
    out.push_str(&format!("  schedule: {}\n", yaml(&input.schedule.cron_fields())));
    out.push_str("  concurrencyPolicy: Forbid\n  successfulJobsHistoryLimit: 3\n  failedJobsHistoryLimit: 3\n");
    out.push_str("  jobTemplate:\n    spec:\n      backoffLimit: 0\n      template:\n        spec:\n          restartPolicy: Never\n          containers:\n");
    out.push_str("            - name: azdrive\n");
    out.push_str(&format!("              image: {}\n", yaml(input.image)));
    out.push_str("              command: [\"azdrive\"]\n");
    out.push_str("              args:\n");
    for arg in input.args {
        out.push_str(&format!("                - {}\n", yaml(arg)));
    }
    out.push_str("              env:\n");
    out.push_str(&format!("                - {{ name: AZDRIVE_CONFIG_DIR, value: {} }}\n", yaml(CONFIG_DIR)));
    out.push_str(&format!("                - {{ name: AZDRIVE_STATE_DIR, value: {} }}\n", yaml(STATE_DIR)));
    if let Some(id) = input.server {
        out.push_str(&format!("                - {{ name: {}, value: {} }}\n", super::server::VARIABLE, yaml(id)));
    }
    out.push_str("              volumeMounts:\n");
    out.push_str(&format!("                - {{ name: login, mountPath: {}, readOnly: true }}\n", yaml(CONFIG_DIR)));
    out.push_str(&format!("                - {{ name: state, mountPath: {} }}\n", yaml(STATE_DIR)));
    out.push_str("          volumes:\n");
    out.push_str(&format!("            - name: login\n              secret:\n                secretName: {}\n                defaultMode: 0400\n", yaml(input.secret_name)));
    out.push_str("            - name: state\n              emptyDir: {}\n");
    Ok(out)
}

/// What the shell of the sidecar runs, always the same: the seconds and the words of azdrive are its arguments.
static AGAIN_AND_AGAIN: &str = "seconds=$1; shift; while true; do azdrive \"$@\" || echo \"azdrive: the backup failed, the next try is in $seconds s\" >&2; sleep \"$seconds\"; done";

/// A Docker Compose service that runs the backup when it starts and then every period.
///
/// # Errors
///
/// A usage failure (64) for a name that is not one.
pub fn compose_sidecar(input: &SnippetInput<'_>) -> Result<String, Failure> {
    check(input)?;
    let seconds = interval_seconds(input.schedule);
    let mut out = String::new();
    out.push_str(&format!("# {} kind=compose-sidecar\n", units::job_marker(input.job)));
    out.push_str(image_note());
    out.push_str(&format!(
        "# It runs when it starts and then every {seconds} seconds ({}), not at a time of day. For a time of day use cron on the host with `azdrive hook print --docker-run`.\n",
        input.schedule.describe()
    ));
    out.push_str("# ./azdrive holds link.json, recipient.pub and credentials.json, mode 0400 or 0600. link.json names the credentials as\n# \"credentials_file\": \"/etc/azdrive/credentials.json\", the path inside the container.\n");
    out.push_str(&server_note(input));
    out.push_str("services:\n");
    out.push_str(&format!("  azdrive-{}:\n", input.job));
    out.push_str(&format!("    image: {}\n", yaml(input.image)));
    out.push_str("    restart: unless-stopped\n");
    out.push_str("    environment:\n");
    out.push_str(&format!("      AZDRIVE_CONFIG_DIR: {}\n      AZDRIVE_STATE_DIR: {}\n", yaml(CONFIG_DIR), yaml(STATE_DIR)));
    if let Some(id) = input.server {
        out.push_str(&format!("      {}: {}\n", super::server::VARIABLE, yaml(id)));
    }
    out.push_str("    volumes:\n");
    out.push_str(&format!("      - {}\n", yaml(&format!("./azdrive:{CONFIG_DIR}:ro"))));
    // Compose reads $ in a value: a doubled one is a plain one.
    let word = |text: &str| yaml(&text.replace('$', "$$"));
    out.push_str(&format!("    entrypoint: [\"sh\", \"-c\", {}, \"sh\"]\n", word(AGAIN_AND_AGAIN)));
    let words: Vec<String> = std::iter::once(yaml(&seconds.to_string())).chain(input.args.iter().map(|arg| word(arg))).collect();
    out.push_str(&format!("    command: [{}]\n", words.join(", ")));
    Ok(out)
}

/// A `docker run` line, for the cron of a host.
///
/// # Errors
///
/// A usage failure (64) for a name that is not one.
pub fn docker_run(input: &SnippetInput<'_>) -> Result<String, Failure> {
    check(input)?;
    let mut out = String::new();
    out.push_str(&format!("# {} kind=docker-run\n", units::job_marker(input.job)));
    out.push_str(image_note());
    out.push_str("# /etc/azdrive on the host holds link.json, recipient.pub and credentials.json. link.json names the credentials as\n# \"credentials_file\": \"/etc/azdrive/credentials.json\", the path inside the container.\n");
    out.push_str("# Add --network host when the database listens on the host.\n");
    out.push_str(&server_note(input));
    out.push_str("docker run --rm \\\n");
    out.push_str(&format!("  -e AZDRIVE_CONFIG_DIR={CONFIG_DIR} -e AZDRIVE_STATE_DIR={STATE_DIR} \\\n"));
    if let Some(id) = input.server {
        out.push_str(&format!("  -e {}={} \\\n", super::server::VARIABLE, shell(id)));
    }
    out.push_str(&format!("  -v /etc/azdrive:{CONFIG_DIR}:ro \\\n"));
    out.push_str(&format!("  {} \\\n", shell(input.image)));
    out.push_str(&format!("  {}\n", shell_line(input.args)));
    Ok(out)
}
