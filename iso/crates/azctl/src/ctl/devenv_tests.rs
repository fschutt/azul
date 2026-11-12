//! The local environment for the person testing apps (`ctl/devenv.rs`): the plans, the documents,
//! the shared Azlin config's endpoints, the test drives' masks. No process starts, no network: the
//! builders take what the IO wrappers read.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::*;
use crate::ctl::dev::{DevNode, DevNodeStatus, DevService, UpOpts};

fn env() -> DevJson {
    DevJson {
        mode: "processes".into(),
        layout: "2+1".into(),
        block: "b1".into(),
        block_id: 1,
        endpoint: "http://127.0.0.1:9000".into(),
        control_url: "libsql://127.0.0.1:8080?tls=0".into(),
        token_url: "http://127.0.0.1:8081".into(),
        test_bucket: "d-devtest".into(),
        canary_bucket: "d-devcanary".into(),
        nodes: (0..3)
            .map(|slot| DevNode {
                id: slot as i64 + 1,
                name: format!("n{}", slot + 1),
                slot,
                s3: 9001 + slot as u16,
                cluster: 17001 + slot as u16,
                admin: 9101 + slot as u16,
                dir: format!("/tmp/dev/nodes/n{}", slot + 1),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

fn object(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        other => panic!("not an object: {other}"),
    }
}

fn opts(nodes: u32, layout: &str) -> UpOpts {
    UpOpts {
        processes: true,
        nodes,
        layout: layout.into(),
        no_token: false,
        fast_raft: false,
        disks_per_node: 2,
        extra_node_args: vec![],
        fault_proxy: false,
        canary_release: None,
        target: None,
        store: None,
    }
}

/// The answer of the token server's development sign-up (`POST /v1/drives`, azlin-token
/// `signup_response`).
fn signup() -> Value {
    json!({
        "drive": {
            "id": "d_7f3a",
            "name": "Test drive",
            "location": {"kind": "s3", "endpoint": "http://127.0.0.1:9000", "region": "us-east-1",
                "bucket": "d-7f3a", "path_style": true,
                "auth": {"type": "azlin", "drive_id": "d_7f3a",
                    "account_url": "http://127.0.0.1:8081"}}
        },
        "credentials": {"access_key_id": "AZT1", "secret_access_key": "tmp-secret",
            "session_token": "tok", "expires_at": "2026-10-10T12:00:00Z"},
        "failover": [],
        "nodes": [],
        "quota_bytes": 100_000_000_000_i64,
        "read_only": false,
        "period_until": "2026-11-09T00:00:00Z",
        "drive_token": "dt_secret",
        "tier": "100GB"
    })
}

// ---- the status light ---------------------------------------------------------------------------

#[test]
fn an_environment_runs_when_every_node_and_every_started_service_runs() {
    let node = |alive| DevNodeStatus {
        name: "n1".into(),
        pid: Some(4242),
        alive,
        ..Default::default()
    };
    let service = |pid: Option<u32>, alive| DevService {
        name: "token".into(),
        pid,
        alive,
        ..Default::default()
    };
    let never_started = service(None, false);
    let services = [service(Some(1), true), never_started];
    assert_eq!(
        dev::state_of(&[node(true)], &services),
        "running",
        "a service never started (the proxy without --fault-proxy) does not count"
    );
    let token = [service(Some(1), true)];
    assert_eq!(dev::state_of(&[node(false)], &token), "degraded");
    let died = [service(Some(1), false)];
    assert_eq!(
        dev::state_of(&[node(true)], &died),
        "degraded",
        "a token server that died"
    );
}

/// After a restart of the computer dev.json is kept and nothing of it runs: the light says
/// `down` (Start brings it back with its data), never `degraded` with a Stop to offer.
#[test]
fn an_environment_none_of_whose_processes_runs_is_down() {
    let node = |alive| DevNodeStatus {
        name: "n1".into(),
        pid: None,
        alive,
        ..Default::default()
    };
    let service = |pid: Option<u32>, alive| DevService {
        name: "sqld".into(),
        pid,
        alive,
        ..Default::default()
    };
    assert_eq!(
        dev::state_of(&[node(false), node(false)], &[service(None, false)]),
        "down",
        "pid files from before the boot name nothing"
    );
    assert_eq!(
        dev::state_of(&[node(false)], &[service(Some(7), false)]),
        "down",
        "every process ended"
    );
    assert_eq!(dev::state_of(&[], &[]), "down");
    assert_eq!(
        dev::state_of(&[node(false)], &[service(Some(7), true)]),
        "degraded",
        "the database still runs"
    );
}

#[test]
fn without_an_environment_the_light_says_stopped_starting_or_failed_and_why() {
    assert_eq!(state_without_env(None, false), ("stopped", None));
    let starting = UpMarker {
        pid: 4242,
        state: "starting".into(),
        ..Default::default()
    };
    assert_eq!(state_without_env(Some(&starting), true), ("starting", None));
    let (state, why) = state_without_env(Some(&starting), false);
    assert_eq!(state, "failed", "azctl ended while the start ran");
    assert_eq!(why.as_deref(), Some(INTERRUPTED));
    let failed = UpMarker {
        state: "failed".into(),
        failure: Some("sqld did not come up".into()),
        ..Default::default()
    };
    assert_eq!(
        state_without_env(Some(&failed), false),
        ("failed", Some("sqld did not come up".to_string()))
    );
}

#[test]
fn the_status_document_names_each_process_its_address_and_its_log() {
    let d = env();
    let nodes = vec![DevNodeStatus {
        name: "n1".into(),
        pid: Some(4242),
        alive: true,
        url: "http://127.0.0.1:9001".into(),
        admin_url: "https://127.0.0.1:9101".into(),
        log: "/tmp/dev/nodes/n1/s3d.log".into(),
        ..Default::default()
    }];
    let doc = dev::status_doc(&d, nodes, vec![], true);
    let v = serde_json::to_value(&doc).unwrap();
    assert_eq!(v["state"], "running");
    assert_eq!(v["quick"], true);
    assert_eq!(v["nodes_up"], 1);
    assert_eq!(v["nodes_total"], 1);
    assert_eq!(v["endpoint"], "http://127.0.0.1:9000");
    assert_eq!(v["token_url"], "http://127.0.0.1:8081");
    assert_eq!(v["nodes"][0]["url"], "http://127.0.0.1:9001");
    assert_eq!(v["nodes"][0]["log"], "/tmp/dev/nodes/n1/s3d.log");
    assert!(v["nodes"][0]["admin"].is_null(), "--quick asks no node");
    assert!(
        v.get("error").is_none(),
        "never the key of an error document"
    );
}

// ---- dev up / dev down --------------------------------------------------------------------------

#[test]
fn the_up_plan_says_what_starts_on_which_ports_and_that_it_wipes_the_previous_data() {
    let dir = Path::new("/tmp/dev");
    let a = up_plan(&opts(0, "2+1"), false, Some(dir)).unwrap();
    assert_eq!(a.action, "dev up");
    assert!(a.dry_run && !a.done);
    assert!(a.summary.contains("3 nodes"), "{}", a.summary);
    let steps = a.steps.join("\n");
    for want in [
        "127.0.0.1:8080",
        "9001-9003",
        "127.0.0.1:9000",
        "127.0.0.1:8081",
    ] {
        assert!(steps.contains(want), "{want} in {steps}");
    }
    let wiped = a.warnings.iter().any(|w| w.contains("/tmp/dev"));
    assert!(wiped, "{:?}", a.warnings);
    assert_eq!(a.details["nodes"], 3);
    let up = up_plan(&opts(0, "2+1"), true, None).unwrap();
    assert!(up.warnings.iter().any(|w| w.contains("already up")));
    assert!(
        up_plan(&opts(4, "2+1"), false, None).is_err(),
        "4 nodes are no 2+1 block"
    );
}

#[test]
fn stopping_keeps_the_data_and_wiping_is_a_destructive_plan_that_lists_every_process() {
    let running = vec![("n1".to_string(), 11), ("sqld".to_string(), 12)];
    let dir = Path::new("/tmp/dev");
    let stop = down_plan(false, &running, dir, false);
    assert!(!stop.is_destructive());
    assert!(stop.steps.iter().any(|s| s == "stop n1 (pid 11)"));
    assert!(stop.steps.iter().any(|s| s.starts_with("keep the data")));
    let wipe = down_plan(true, &running, dir, true);
    assert!(wipe.is_destructive() && wipe.dry_run);
    assert!(wipe.steps.iter().any(|s| s.starts_with("delete /tmp/dev")));
    assert_eq!(wipe.details["processes"][1]["name"], "sqld");
    let nothing = down_plan(false, &[], dir, true);
    assert!(!nothing.warnings.is_empty(), "nothing runs: it says so");
}

// ---- test drives --------------------------------------------------------------------------------

#[test]
fn a_drive_from_the_development_sign_up_has_its_id_bucket_endpoint_region_and_drive_token() {
    let d = drive_from_signup(&signup(), "1TB", 1_760_000_000).unwrap();
    assert_eq!(d.id, "d_7f3a");
    assert_eq!(d.name, "Test drive");
    assert_eq!(
        d.tier, "100GB",
        "the token server's tier wins over the one asked for"
    );
    assert_eq!(d.bucket, "d-7f3a");
    assert_eq!(d.endpoint, "http://127.0.0.1:9000");
    assert_eq!(d.region, "us-east-1");
    assert!(d.path_style);
    assert_eq!(d.drive_token.expose(), "dt_secret");
    assert_eq!(d.quota_bytes, 100_000_000_000);
    assert_eq!(d.created_at, 1_760_000_000);
    assert!(
        d.access_key_id.is_empty(),
        "the S3 key comes after the sign-up"
    );
    let mut broken = signup();
    broken["drive"]["location"]["bucket"] = Value::Null;
    let why = drive_from_signup(&broken, "100GB", 0).unwrap_err();
    assert!(why.contains("bucket"), "{why}");
}

#[test]
fn a_drives_secrets_are_masked_unless_they_are_asked_for() {
    let mut d = drive_from_signup(&signup(), "100GB", 0).unwrap();
    d.access_key_id = "AZKTEST".into();
    d.secret_access_key = "s3-secret".into();
    let masked = d.shown(false);
    assert_eq!(masked.access_key_id, "AZKTEST", "a key id is no secret");
    assert_eq!(masked.secret_access_key.expose(), MASK);
    assert_eq!(masked.drive_token.expose(), MASK);
    let shown = d.shown(true);
    assert_eq!(shown.secret_access_key.expose(), "s3-secret");
    assert_eq!(shown.drive_token.expose(), "dt_secret");
    assert!(
        !format!("{d:?}").contains("s3-secret") && !format!("{d:?}").contains("dt_secret"),
        "a drive's Debug shows neither secret (ARCH27 RF10): {d:?}"
    );
    assert_eq!(mask(""), "", "nothing stays nothing");
}

#[test]
fn the_drive_plans_say_what_they_create_and_what_they_delete() {
    let token = "http://127.0.0.1:8081";
    let create = drive_create_plan(token, "100GB", "Test drive", true);
    assert_eq!(create.action, "dev drive create");
    assert!(!create.is_destructive() && !create.costs_money);
    assert!(create.steps[0].contains("http://127.0.0.1:8081/v1/drives"));
    let mut d = drive_from_signup(&signup(), "100GB", 0).unwrap();
    d.access_key_id = "AZKTEST".into();
    let delete = drive_delete_plan(&d, true);
    assert_eq!(delete.action, "dev drive delete");
    assert!(delete.is_destructive());
    let steps = delete.steps.join("\n");
    assert!(steps.contains("revoke drive d_7f3a") && steps.contains("AZKTEST"));
    assert!(steps.contains("d-7f3a"));
}

// ---- dev keys -----------------------------------------------------------------------------------

#[test]
fn the_keys_document_names_every_endpoint_and_masks_the_drives_secrets() {
    let mut drive = drive_from_signup(&signup(), "100GB", 0).unwrap();
    drive.access_key_id = "AZKTEST".into();
    drive.secret_access_key = "s3-secret".into();
    let (d, apps) = (env(), AppsConfig::default());
    let drives = [drive];
    let k = keys_doc(&d, "running", true, &drives, false, apps.clone());
    let v = serde_json::to_value(&k).unwrap();
    assert_eq!(v["token_url"], "http://127.0.0.1:8081");
    assert_eq!(v["s3_endpoint"], "http://127.0.0.1:9000");
    assert_eq!(v["region"], "us-east-1");
    assert_eq!(v["control_url"], "libsql://127.0.0.1:8080?tls=0");
    assert_eq!(v["nodes"][2]["s3_url"], "http://127.0.0.1:9003");
    assert_eq!(
        v["nodes"][0]["admin_url"], "https://127.0.0.1:9101",
        "the admin port is TLS"
    );
    assert_eq!(v["drives"][0]["access_key_id"], "AZKTEST");
    assert_eq!(v["drives"][0]["secret_access_key"], MASK);
    assert_eq!(v["secrets_shown"], false);
    assert!(!v.to_string().contains("s3-secret"), "{v}");
    assert!(!v.to_string().contains("dt_secret"), "{v}");
    let shown = keys_doc(&d, "running", true, &drives, true, apps.clone());
    assert_eq!(shown.drives[0].secret_access_key.expose(), "s3-secret");
    let no_token = keys_doc(&d, "running", false, &[], false, apps);
    assert!(no_token.token_url.is_none(), "dev up --no-token");
    for key in ["env", "command", "contract", "at", "error"] {
        assert!(v.get(key).is_none(), "{key} is the envelope's");
    }
}

#[test]
fn the_variables_name_the_local_profile_the_token_server_the_s3_endpoint_and_the_relay() {
    let names = |d: &DevJson| -> Vec<String> {
        variables(d)
            .iter()
            .map(|v| format!("{}={}", v.name, v.value))
            .collect()
    };
    let mut d = env();
    assert_eq!(
        names(&d),
        [
            "AZLIN_PROFILE=local",
            "AZLIN_TOKEN_URL=http://127.0.0.1:8081",
            "AZLIN_S3_URL=http://127.0.0.1:9000"
        ]
    );
    d.iroh_relay = Some("http://127.0.0.1:3340".into());
    assert!(names(&d).contains(&"AZMEET_RELAY=http://127.0.0.1:3340".to_string()));
}

// ---- the shared Azlin config --------------------------------------------------------------------

#[test]
fn the_shared_config_is_azlin_config_else_the_home_folders_and_off_means_none() {
    let home = Path::new("/Users/ann");
    assert_eq!(
        config_path(None, Some(home)),
        Some(PathBuf::from("/Users/ann/.azlin/config.json"))
    );
    assert_eq!(
        config_path(Some("/tmp/c.json"), Some(home)),
        Some(PathBuf::from("/tmp/c.json"))
    );
    assert_eq!(config_path(Some("off"), Some(home)), None);
    assert_eq!(config_path(Some(" "), Some(home)), None);
    assert_eq!(config_path(None, None), None);
    assert_eq!(
        backup_path(Path::new("/Users/ann/.azlin/config.json")),
        PathBuf::from("/Users/ann/.azlin/config.json.before-local")
    );
}

#[test]
fn a_config_that_is_no_json_object_is_refused_and_an_empty_file_is_an_empty_config() {
    assert!(parse_config("").unwrap().is_empty());
    assert!(parse_config("  \n").unwrap().is_empty());
    assert!(parse_config("[1, 2]").is_err());
    assert!(parse_config("not json").is_err());
    let c = parse_config(r#"{"mode": "dark"}"#).unwrap();
    assert_eq!(c["mode"], "dark");
}

#[test]
fn the_local_profile_sets_the_profile_the_token_server_and_s3_and_keeps_every_other_endpoint() {
    let current = json!({"profile": "production", "meet": "http://127.0.0.1:8790", "tiles": "x"});
    let s = local_section(
        Some(&current),
        "http://127.0.0.1:8081",
        "http://127.0.0.1:9000",
        None,
    );
    assert_eq!(s["profile"], "local");
    assert_eq!(s["token"], "http://127.0.0.1:8081");
    assert_eq!(s["s3"], "http://127.0.0.1:9000");
    assert_eq!(s["meet"], "http://127.0.0.1:8790", "AzMeet's server stays");
    assert_eq!(s["tiles"], "x", "a newer app's key stays");
    assert!(
        s.get("relay").is_none(),
        "no relay of its own: the apps keep theirs"
    );
    let with_relay = local_section(None, "t", "s", Some("http://127.0.0.1:3340"));
    assert_eq!(with_relay["relay"], "http://127.0.0.1:3340");
}

#[test]
fn only_the_endpoints_section_changes_and_the_file_reads_as_the_apps_write_it() {
    let config = object(json!({"currentTheme": "flora:green", "mode": "dark",
        "endpoints": {"profile": "trial"}}));
    let after = with_section(&config, Some(json!({"profile": "local"})));
    assert_eq!(after["currentTheme"], "flora:green");
    assert_eq!(after["mode"], "dark");
    assert_eq!(after["endpoints"]["profile"], "local");
    let removed = with_section(&config, None);
    assert!(removed.get("endpoints").is_none());
    assert_eq!(removed["mode"], "dark");
    let text = config_text(&after);
    assert!(text.ends_with("}\n"), "a final newline: {text}");
    assert!(text.contains("\n  \""), "pretty: {text}");
    assert_eq!(parse_config(&text).unwrap(), after, "it reads back");
}

#[test]
fn the_apps_token_server_is_the_files_token_else_its_profiles_else_the_local_one() {
    let local = "http://127.0.0.1:8081";
    assert_eq!(
        apps_token(None),
        local,
        "no file: the built-in local profile"
    );
    let production = json!({"profile": "production"});
    assert_eq!(apps_token(Some(&production)), "https://token.azlin.io");
    let trial = json!({"profile": "trial"});
    assert_eq!(apps_token(Some(&trial)), "https://token-trial.azlin.io");
    let own = json!({"profile": "production", "token": "http://127.0.0.1:18081/"});
    assert_eq!(apps_token(Some(&own)), "http://127.0.0.1:18081");
    let typo = json!({"profile": "prodution"});
    assert_eq!(
        apps_token(Some(&typo)),
        local,
        "an unknown profile: the apps fall back to local"
    );
}

#[test]
fn the_apps_config_says_whether_the_apps_use_this_environment() {
    let path = Some(Path::new("/Users/ann/.azlin/config.json"));
    let token = "http://127.0.0.1:8081";
    let local = r#"{"endpoints": {"profile": "local", "token": "http://127.0.0.1:8081"}}"#;
    let a = apps_config_of(path, Some(local), true, token);
    assert!(a.uses_local && a.exists);
    assert!(a.names_local, "the file itself names this token server");
    assert_eq!(a.profile.as_deref(), Some("local"));
    assert_eq!(
        a.backup.as_deref(),
        Some("/Users/ann/.azlin/config.json.before-local")
    );
    let prod = r#"{"endpoints": {"profile": "production"}}"#;
    let b = apps_config_of(path, Some(prod), false, token);
    assert!(!b.uses_local);
    assert_eq!(b.token, "https://token.azlin.io");
    assert!(b.backup.is_none());
    let broken = apps_config_of(path, Some("not json"), false, token);
    assert!(broken.problem.is_some());
    let off = apps_config_of(None, None, false, token);
    assert!(off.path.is_none() && !off.exists);
}

/// No file, or one without endpoints: the apps' built-in profile is local, so they do use the
/// local token server - but nothing names it, and `dev use-local` still has something to write.
#[test]
fn without_endpoints_the_apps_use_local_by_default_but_the_file_does_not_name_it() {
    let path = Some(Path::new("/tmp/azctl-e2e/config.json"));
    let token = "http://127.0.0.1:8081";
    let none = apps_config_of(path, None, false, token);
    assert!(none.uses_local, "the built-in local profile");
    assert!(!none.names_local, "nothing in a file names it");
    let look = apps_config_of(path, Some(r#"{"mode": "dark"}"#), false, token);
    assert!(look.uses_local && !look.names_local);
    let profile = r#"{"endpoints": {"profile": "local"}}"#;
    let p = apps_config_of(path, Some(profile), false, token);
    assert!(
        p.uses_local && !p.names_local,
        "a profile alone names no token server"
    );
    let trailing = r#"{"endpoints": {"token": "http://127.0.0.1:8081/"}}"#;
    assert!(apps_config_of(path, Some(trailing), false, token).names_local);
}

#[test]
fn use_local_plans_the_before_and_after_and_keeps_a_copy_of_the_file() {
    let path = Path::new("/Users/ann/.azlin/config.json");
    let config = object(json!({"mode": "dark", "endpoints": {"profile": "production"}}));
    let d = env();
    let (a, after, changed) = use_local_plan(path, &config, true, false, &d, true);
    assert!(changed);
    assert_eq!(a.action, "dev use-local");
    assert!(a.dry_run && !a.is_destructive());
    assert_eq!(a.details["before"]["profile"], "production");
    assert_eq!(a.details["after"]["profile"], "local");
    assert_eq!(after["token"], "http://127.0.0.1:8081");
    let steps = a.steps.join("\n");
    assert!(
        steps.contains("/Users/ann/.azlin/config.json.before-local"),
        "the copy: {steps}"
    );
    assert!(steps.contains("endpoints before") && steps.contains("endpoints after"));
    assert!(
        a.warnings.iter().any(|w| w.contains("production")),
        "the drives of the production profile are out of reach: {:?}",
        a.warnings
    );
    let fresh = object(json!({}));
    let (b, _, _) = use_local_plan(path, &fresh, false, false, &d, true);
    assert!(b.steps[0].contains("no config file"), "{:?}", b.steps);
    let done = with_section(&config, Some(after));
    let (c, _, again) = use_local_plan(path, &done, true, false, &d, true);
    assert!(!again, "already local: nothing to change");
    assert!(c.steps.is_empty());
}

#[test]
fn back_to_default_puts_back_the_saved_section_or_removes_only_what_use_local_wrote() {
    let token = "http://127.0.0.1:8081";
    let local = json!({"profile": "local", "token": token, "s3": "http://127.0.0.1:9000",
        "meet": "http://127.0.0.1:8790"});
    let saved = object(json!({"mode": "light", "endpoints": {"profile": "production"}}));
    assert_eq!(
        default_section(Some(&local), Some(&saved), token),
        Some(json!({"profile": "production"})),
        "the section of the saved file, not its look"
    );
    let nothing_saved = object(json!({"mode": "light"}));
    assert_eq!(
        default_section(Some(&local), Some(&nothing_saved), token),
        None,
        "there was no section before"
    );
    assert_eq!(
        default_section(Some(&local), None, token),
        Some(json!({"meet": "http://127.0.0.1:8790"})),
        "no copy: only the local profile's keys go"
    );
    let other = json!({"profile": "trial"});
    assert_eq!(
        default_section(Some(&other), None, token),
        Some(other.clone()),
        "not the local environment's: left as it is"
    );
    let path = Path::new("/c.json");
    let config = object(json!({"endpoints": other}));
    let (a, _, changed) = use_default_plan(path, &config, None, token, true);
    assert!(!changed);
    assert!(a.summary.starts_with("Nothing to change"), "{}", a.summary);
    let config = object(json!({"endpoints": local}));
    let saved = Some(&saved);
    let (b, after, changed) = use_default_plan(path, &config, saved, token, true);
    assert!(changed);
    assert_eq!(after, Some(json!({"profile": "production"})));
    assert!(b.steps.iter().any(|s| s.contains("/c.json.before-local")));
}

#[test]
fn azdrive_comes_from_the_azul_checkouts_release_build_with_its_own_data_folder() {
    let bin = azdrive_binary(Path::new("/src/azul"));
    assert!(bin.starts_with("/src/azul/target/release"));
    let vars = variables(&env());
    let data = Path::new("/tmp/dev/apps-data");
    let a = open_azdrive_plan(&bin, &vars, data, true);
    assert_eq!(a.action, "dev open-azdrive");
    let steps = a.steps.join("\n");
    assert!(
        steps.contains("AZLIN_TOKEN_URL=http://127.0.0.1:8081"),
        "{steps}"
    );
    assert!(steps.contains("/tmp/dev/apps-data"), "{steps}");
    assert_eq!(a.details["variables"][0]["name"], "AZLIN_PROFILE");
}

#[test]
fn a_second_use_local_keeps_the_copy_from_before_the_first() {
    let path = Path::new("/Users/ann/.azlin/config.json");
    let mut d = env();
    let config = object(json!({"endpoints": {"profile": "local", "token": d.token_url}}));
    // the environment came back with a relay: the section changes, the copy must not
    d.iroh_relay = Some("http://127.0.0.1:3340".into());
    let (a, after, changed) = use_local_plan(path, &config, true, true, &d, true);
    assert!(changed);
    assert_eq!(after["relay"], "http://127.0.0.1:3340");
    assert!(
        a.steps[0].starts_with("keep the copy"),
        "the copy from before the local environment stays: {:?}",
        a.steps
    );
    assert!(!a.steps[0].contains("keep a copy of"), "{:?}", a.steps);
}

#[test]
fn one_node_with_a_larger_layout_is_stage_0_of_the_storage_design() {
    let mut o = opts(1, "4+2");
    o.disks_per_node = 12;
    // one slot in the block; the cluster map places 4+2 over the node's 12 directories
    assert_eq!(crate::ctl::dev::block_layout(&o).unwrap(), (1, 0, 1, true));
    assert_eq!(
        crate::ctl::dev::block_layout(&opts(3, "2+1")).unwrap(),
        (2, 1, 3, false)
    );
    assert_eq!(
        crate::ctl::dev::block_layout(&opts(0, "2+1")).unwrap(),
        (2, 1, 3, false)
    );
    o.disks_per_node = 4;
    assert!(
        crate::ctl::dev::block_layout(&o).is_err(),
        "a placement needs six disks at least"
    );
    let mut o = opts(1, "4+2");
    o.disks_per_node = 12;
    let plan = up_plan(&o, false, None).unwrap();
    assert!(
        plan.steps.iter().any(|s| s.contains("cluster map")),
        "{:?}",
        plan.steps
    );
}

#[test]
fn the_dev_token_server_renews_the_nodes_certificates_against_the_mock_ca() {
    let cmd = crate::ctl::dev::token_command(Path::new("/tmp/dev"), &env());
    let args: Vec<String> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().to_string())
        .collect();
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    assert_eq!(
        value("--acme-directory").as_deref(),
        Some("http://127.0.0.1:8785/acme/directory")
    );
    // its issuer keys come from a file made like `token keys --file`, never from a request
    assert_eq!(
        value("--issuer-keys").as_deref(),
        Some("/tmp/dev/token-issuer-keys.json")
    );
    assert_eq!(
        value("--challenge-api").as_deref(),
        Some("http://127.0.0.1:8785/client/v4")
    );
    assert_eq!(
        value("--challenge-zone").as_deref(),
        Some("acme.azlin.test")
    );
    assert_eq!(value("--challenge-zone-id").as_deref(), Some("local"));
    assert!(value("--acme-account-key").is_some_and(|p| p.ends_with("acme-account")));
    assert!(value("--challenge-token").is_some_and(|p| p.ends_with("acme-zone-token")));
    assert!(
        value("--acme-wait-secs").is_some(),
        "the mock answers at once"
    );
    // the mock is one of the environment's services, at the directory's address
    assert!(crate::ctl::dev::SERVICES.contains(&"acme"));
    // the nodes' names sit under a test domain: no production name in a local log
    let domain = crate::ctl::testing::acme_mock::LOCAL_DOMAIN;
    assert!(domain.ends_with(".test"), "{domain}");
}

#[test]
fn the_dev_token_server_sells_through_the_payment_sandbox() {
    let args_of = |cmd: &std::process::Command| -> Vec<String> {
        cmd.get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect()
    };
    let every = |args: &[String], flag: &str| -> Vec<String> {
        args.windows(2)
            .filter(|w| w[0] == flag)
            .map(|w| w[1].clone())
            .collect()
    };
    let mut dev = env();
    dev.pay_sandbox = Some("http://127.0.0.1:8784".into());
    let args = args_of(&crate::ctl::dev::token_command(Path::new("/tmp/dev"), &dev));
    assert_eq!(
        every(&args, "--provider"),
        [
            "fake-stripe:test",
            "fake-gocardless:test",
            "fake-dlocal:test",
            "fake-ebanx:test",
            "fake-komoju:test"
        ]
    );
    let apis = every(&args, "--provider-api");
    assert!(
        apis.contains(&"fake-stripe=http://127.0.0.1:8784/stripe".to_string()),
        "{apis:?}"
    );
    assert!(
        apis.contains(&"fake-gocardless=http://127.0.0.1:8784/gocardless".to_string()),
        "{apis:?}"
    );
    assert!(
        apis.contains(&"fake-dlocal=http://127.0.0.1:8784/dlocal".to_string()),
        "{apis:?}"
    );
    assert!(
        apis.contains(&"fake-ebanx=http://127.0.0.1:8784/ebanx".to_string()),
        "{apis:?}"
    );
    let has = |flag: &str, prefix: &str| every(&args, flag).iter().any(|v| v.starts_with(prefix));
    assert!(
        has("--provider-secret", "fake-stripe=sk_test_")
            && has("--provider-secret", "fake-gocardless=sandbox_")
    );
    assert!(
        has("--provider-webhook-secret", "fake-stripe=whsec_")
            && has("--provider-webhook-secret", "fake-gocardless=")
    );
    assert!(has("--provider-public", "fake-stripe=pk_test_"));
    // dLocal signs with its login and sends its trans key; both sell the methods the sandbox has
    // documented test data for, which a provider by contract needs named
    assert!(has("--provider-login", "fake-dlocal=") && has("--provider-trans-key", "fake-dlocal="));
    assert!(
        has("--provider-secret", "fake-ebanx=") && has("--provider-webhook-secret", "fake-ebanx=")
    );
    let methods = every(&args, "--provider-methods");
    assert!(
        methods.contains(&"fake-dlocal=pix,boleto,oxxo".to_string()),
        "{methods:?}"
    );
    assert!(
        methods.contains(&"fake-ebanx=pix,boleto,oxxo".to_string()),
        "{methods:?}"
    );
    // KOMOJU's API is below /api/v1; it sells the methods its test mode documents
    assert!(
        apis.contains(&"fake-komoju=http://127.0.0.1:8784/komoju/api/v1".to_string()),
        "{apis:?}"
    );
    assert!(
        methods.iter().any(|m| m.starts_with("fake-komoju=")
            && m.contains("konbini")
            && m.contains("paypay")),
        "{methods:?}"
    );
    // the return pages are the token server's own in the local stack
    assert_eq!(every(&args, "--pay-base-url"), ["http://127.0.0.1:8081"]);
    // without a sandbox: the v1 checkout only
    let plain = args_of(&crate::ctl::dev::token_command(
        Path::new("/tmp/dev"),
        &env(),
    ));
    assert!(!plain.iter().any(|a| a == "--provider"), "{plain:?}");
    // the sandbox is one of the environment's services, posting its webhooks to the token server
    assert!(crate::ctl::dev::SERVICES.contains(&"sandbox"));
    let sandbox = args_of(&crate::ctl::dev::sandbox_command(&dev));
    assert_eq!(
        sandbox.first().map(String::as_str),
        Some("pay-sandbox"),
        "{sandbox:?}"
    );
    assert_eq!(every(&sandbox, "--port"), ["8784"]);
    assert_eq!(
        every(&sandbox, "--webhook-url"),
        ["http://127.0.0.1:8081/v1/webhook/{provider}"]
    );
    // a release azctl or AzCtl starts it: the local test stack opts in, nothing else does
    assert!(
        sandbox.iter().any(|a| a == "--local-test-stack"),
        "{sandbox:?}"
    );
    let cfg = crate::pay_sandbox::config(&sandbox[1..]).expect("the stack's arguments read");
    assert!(cfg.local_test_stack, "{sandbox:?}");
    let plain =
        crate::pay_sandbox::config(&["--port".to_string(), "8784".to_string()]).expect("reads");
    assert!(!plain.local_test_stack, "only the stack opts in");
}

/// The plan names the database the control plane runs on: AzCtl's own stand-in for Turso by
/// default, sqld when the settings choose it.
#[test]
fn the_up_plan_names_the_database_the_control_plane_runs_on() {
    use crate::localcfg::{DbEngine, LocalConfig};
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = LocalConfig::default();
    cfg.paths.state_dir = Some(dir.path().to_path_buf());
    let io = || crate::ctx::Io::new(Vec::new(), Vec::new());
    let (_run, entered) = crate::ctx::begin(io().with_local(cfg.clone()));
    let builtin = up_plan(&opts(0, "2+1"), false, None)
        .unwrap()
        .steps
        .join("\n");
    drop(entered);
    assert!(builtin.contains("stand-in for Turso"), "{builtin}");
    assert!(builtin.contains("127.0.0.1:8080"), "{builtin}");
    cfg.db.engine = Some(DbEngine::Sqld);
    let (_run, entered) = crate::ctx::begin(io().with_local(cfg));
    let sqld = up_plan(&opts(0, "2+1"), false, None)
        .unwrap()
        .steps
        .join("\n");
    drop(entered);
    assert!(sqld.contains("sqld on 127.0.0.1:8080"), "{sqld}");
}

/// ARCH30-3: `dev use-local` keeps the user's own config in a copy, once ("a second run must not save the local
/// one"). `backup.exists()` said "no copy" for an entry it could not look at, and the copy was written - here
/// through a link whose target is gone, so the file appeared somewhere else; for a copy whose stat fails
/// (EIO), over it, and the user's config from before was lost. Now the entry is a copy: nothing is written
/// through it. (RED: the file at the link's target was made.)
#[test]
fn x_arch30_3_use_local_does_not_write_the_backup_through_an_entry_it_cannot_look_at() {
    use crate::ctl::keychain::tests::{run_with, Counting};
    let dir = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(Counting::default());
    let config = dir.path().join("azlin.json");
    let io = run_with(&store, dir.path()).with_var("AZLIN_CONFIG", &config);
    let (_run, _entered) = crate::ctx::begin(io);
    std::fs::create_dir_all(crate::ctl::dev::state_dir()).unwrap();
    std::fs::write(
        crate::ctl::dev::dev_json_path(),
        serde_json::to_vec(&env()).unwrap(),
    )
    .unwrap();
    let mine = br#"{"endpoints": {"profile": "mine"}}"#;
    std::fs::write(&config, mine).unwrap();
    let elsewhere = dir.path().join("elsewhere");
    std::os::unix::fs::symlink(&elsewhere, backup_path(&config)).unwrap();
    use_local(false, true).expect("the plan goes on: the entry is a copy");
    assert!(
        !elsewhere.try_exists().unwrap(),
        "the backup was written through the link: the user's own config is somewhere else now"
    );
    assert!(std::fs::symlink_metadata(backup_path(&config))
        .unwrap()
        .file_type()
        .is_symlink());
}
