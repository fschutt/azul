//! A database server that shows an old state, or a part of it, to the machine that knows the new one.

use std::sync::Arc;

use super::*;
use crate::{test_folder, Builtin, HttpRequest, HttpResponse, JobScope, MemoryKeyring, Secrets, StoreKind, Transport, Zeroizing};

/// A libsql server with its table in a file. What a request selects comes in one result, as one column.
#[derive(Clone)]
struct Server(PathBuf);

impl Server {
    fn run(&self, statements: &[&str]) -> Vec<String> {
        Builtin.sqlite(&self.0, &statements.iter().map(|sql| (*sql).to_string()).collect::<Vec<_>>()).expect("the database of the server")
    }
}

impl Transport for Server {
    fn http(&self, request: &HttpRequest) -> std::result::Result<HttpResponse, String> {
        let asked: Json = serde_json::from_str(request.body.as_deref().unwrap_or_default()).map_err(|e| e.to_string())?;
        let statements: Vec<&str> = asked["requests"].as_array().into_iter().flatten().filter_map(|one| one["stmt"]["sql"].as_str()).collect();
        let rows: Vec<Json> = self.run(&statements).iter().map(|row| json!([{ "type": "text", "value": row }])).collect();
        Ok(HttpResponse { status: 200, body: json!({ "results": [{ "type": "ok", "response": { "result": { "rows": rows } } }] }).to_string() })
    }

    fn sqlite(&self, file: &Path, statements: &[String]) -> std::result::Result<Vec<String>, String> {
        Builtin.sqlite(file, statements)
    }
}

const DB: &str = "team";

/// A machine of the team with a folder of its own. All have the root key.
fn machine(folder: &Path, name: &str, keyring: &Arc<MemoryKeyring>) -> (Secrets, Server) {
    fs::create_dir_all(folder).expect("a folder");
    let server = Server(folder.join("server.sqlite.db"));
    let mut secrets = Secrets::open_with(&folder.join(name), Box::new(keyring.clone()), Box::new(server.clone())).expect("open");
    secrets.connect(DB, StoreKind::Libsql, "https://db.example.org", Some(Zeroizing::new("t0ken".to_string()))).expect("connected");
    (secrets, server)
}

fn job() -> JobScope {
    JobScope { runner: "local".to_string(), environment: Some("test".to_string()), repository: None }
}

fn job_value(secrets: &Secrets) -> Result<String> {
    secrets.for_job(DB, &["PASSWORD".to_string()], &job()).map(|values| values["PASSWORD"].to_string())
}

#[test]
fn a_server_that_hides_the_newest_version_gives_no_job_the_old_password() {
    let folder = test_folder("seen-older");
    let (secrets, server) = machine(&folder, "one", &Arc::default());
    secrets.put(DB, &Scope::Org, "PASSWORD", "leaked").expect("put");
    let old = server.run(&["SELECT hex(sealed) FROM secrets WHERE version = 1"]).remove(0);
    secrets.put(DB, &Scope::Org, "PASSWORD", "changed").expect("put");
    assert_eq!(job_value(&secrets).as_deref(), Ok("changed"));
    server.run(&["DELETE FROM secrets WHERE version = 2"]);
    assert_eq!(job_value(&secrets), Err(SecretsError::Older { known: 2, shown: 1 }));
    server.run(&["DELETE FROM secrets"]);
    assert_eq!(job_value(&secrets), Err(SecretsError::Gone { known: 2 }));
    // the way out for the person: a new value. Its number is one that no hidden row has
    assert_eq!(secrets.put(DB, &Scope::Org, "PASSWORD", "third"), Ok(3));
    assert_eq!(job_value(&secrets).as_deref(), Ok("third"));
    // and what is deleted does not come back
    assert_eq!(secrets.delete_secret(DB, &Scope::Org, "PASSWORD"), Ok(1));
    assert_eq!(job_value(&secrets), Err(SecretsError::NotFound));
    server.run(&[&format!("INSERT INTO secrets(scope, target, name, version, sealed) VALUES ('org', '', 'PASSWORD', 1, X'{old}')")]);
    assert_eq!(job_value(&secrets), Err(SecretsError::Older { known: 3, shown: 1 }));
}

#[test]
fn a_server_that_hides_the_value_of_an_environment_gives_no_job_the_one_of_the_organization() {
    let folder = test_folder("seen-scope");
    let (secrets, server) = machine(&folder, "one", &Arc::default());
    secrets.put(DB, &Scope::Org, "PASSWORD", "of everybody").expect("put");
    secrets.put(DB, &Scope::Env("test".to_string()), "PASSWORD", "of test").expect("put");
    server.run(&["DELETE FROM secrets WHERE scope = 'env'"]);
    assert_eq!(job_value(&secrets), Err(SecretsError::Gone { known: 1 }));
    // deleted by somebody on another machine: the person says so here, and then the wider one counts
    assert_eq!(secrets.delete_secret(DB, &Scope::Env("test".to_string()), "PASSWORD"), Ok(0));
    assert_eq!(job_value(&secrets).as_deref(), Ok("of everybody"));
}

#[test]
fn two_machines_change_a_secret_in_turn_and_each_takes_the_newer_value() {
    let folder = test_folder("seen-two");
    let keyring = Arc::default();
    let ((one, _), (two, _)) = (machine(&folder, "one", &keyring), machine(&folder, "two", &keyring));
    assert_eq!(one.put(DB, &Scope::Org, "PASSWORD", "first"), Ok(1));
    assert_eq!(job_value(&two).as_deref(), Ok("first"));
    assert_eq!(two.put(DB, &Scope::Org, "PASSWORD", "second"), Ok(2));
    assert_eq!(job_value(&one).as_deref(), Ok("second"));
}

#[test]
fn a_number_that_the_server_makes_up_closes_no_secret() {
    let folder = test_folder("seen-number");
    let (secrets, server) = machine(&folder, "one", &Arc::default());
    secrets.put(DB, &Scope::Org, "PASSWORD", "real").expect("put");
    server.run(&["INSERT INTO secrets(scope, target, name, version, sealed) VALUES ('org', '', 'PASSWORD', 9000000000000000000, X'00')"]);
    assert_eq!(job_value(&secrets), Err(SecretsError::Damaged), "a row that the root key does not open");
    server.run(&["DELETE FROM secrets WHERE version > 1"]);
    assert_eq!(job_value(&secrets).as_deref(), Ok("real"));
}

#[test]
fn a_memory_that_cannot_be_read_is_an_error_and_no_empty_one() {
    let folder = test_folder("seen-damaged");
    let (secrets, _) = machine(&folder, "one", &Arc::default());
    secrets.put(DB, &Scope::Org, "PASSWORD", "value").expect("put");
    for text in ["", "{}", r#"{"version":1,"servers":{"https://db.example.org":{"org//PASSWORD":{"there":-1}}}}"#] {
        fs::write(folder.join("one").join(FILE), text).expect("written");
        assert_eq!(job_value(&secrets), Err(SecretsError::Damaged), "{text:?}");
    }
}
