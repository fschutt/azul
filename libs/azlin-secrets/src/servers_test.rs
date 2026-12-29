//! The same checks for every kind of store. The tests of the servers run when a variable
//! names one ("URL TOKEN"), else they say that they were skipped:
//! `AZLIN_SECRETS_TEST_LIBSQL`, `AZLIN_SECRETS_TEST_VAULT` (an empty server each).

#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use crate::{
    test_folder, Access, Builtin, HttpRequest, HttpResponse, JobScope, MemoryKeyring, Scope,
    Secrets, SecretsError, StoreKind, Transport, Zeroizing,
};

fn value(secrets: &Secrets, store: &str, scope: &Scope, name: &str) -> (u64, String) {
    let (version, value) = secrets.get(store, scope, name).expect("a secret");
    (version, value.to_string())
}

fn job_value(secrets: &Secrets, store: &str, job: &JobScope) -> String {
    let values = secrets
        .for_job(store, &["TOKEN".to_string()], job)
        .expect("the job's secrets");
    assert_eq!(values.len(), 1, "a job gets what it names and no more");
    values["TOKEN"].to_string()
}

/// Create, read, update, delete, scopes, conflicts, rotation. The store must be empty.
pub(crate) fn everything(secrets: &Secrets, store: &str) {
    let org = Scope::Org;
    // as a person types it. The servers of repositories make no difference between this and "me/app"
    let typed = Scope::Repo("Me/App".into());
    let repo = Scope::Repo("me/app".into());
    let env = Scope::Env("prod".into());
    let runner = Scope::Runner("local".into());
    let not_found = Some(SecretsError::NotFound);

    assert_eq!(secrets.get(store, &org, "TOKEN").err(), not_found);
    assert_eq!(secrets.put(store, &org, "TOKEN", "org-value-1"), Ok(1));
    assert_eq!(secrets.put(store, &org, "TOKEN", "org-value-2"), Ok(2));
    assert_eq!(value(secrets, store, &org, "TOKEN"), (2, "org-value-2".into()));
    assert_eq!(secrets.put(store, &org, "OTHER", "another one"), Ok(1));

    // each narrower scope wins over the wider ones
    let job = |runner: &str, environment: Option<&str>, repository: Option<&str>| JobScope {
        runner: runner.to_string(),
        environment: environment.map(str::to_string),
        repository: repository.map(str::to_string),
    };
    let all = job("local", Some("prod"), Some("me/app"));
    assert_eq!(job_value(secrets, store, &all), "org-value-2");
    assert_eq!(secrets.put(store, &repo, "TOKEN", "an older value"), Ok(1));
    assert_eq!(secrets.put(store, &typed, "TOKEN", "repo-value"), Ok(2), "the same secret, not a second one beside it");
    assert_eq!(job_value(secrets, store, &all), "repo-value");
    assert_eq!(secrets.put(store, &env, "TOKEN", "env-value"), Ok(1));
    assert_eq!(job_value(secrets, store, &all), "env-value");
    assert_eq!(secrets.put(store, &runner, "TOKEN", "runner value\nin two lines"), Ok(1));
    assert_eq!(job_value(secrets, store, &all), "runner value\nin two lines");
    assert_eq!(job_value(secrets, store, &job("else", None, None)), "org-value-2");
    assert_eq!(job_value(secrets, store, &job("else", None, Some("me/app"))), "repo-value");
    // no silent value of the organization
    assert_eq!(job_value(secrets, store, &job("else", None, Some("Me/App"))), "repo-value");
    assert_eq!(job_value(secrets, store, &job("else", None, Some("me/app2"))), "org-value-2");
    assert_eq!(
        secrets.for_job(store, &["NOWHERE".to_string()], &all).err(),
        not_found
    );

    let list = secrets.list(store).expect("the list");
    let names: Vec<(&str, &Scope, u64)> = list
        .iter()
        .map(|s| (s.name.as_str(), &s.scope, s.version))
        .collect();
    assert_eq!(
        names,
        [
            ("OTHER", &org, 1),
            ("TOKEN", &org, 2),
            ("TOKEN", &repo, 2),
            ("TOKEN", &env, 1),
            ("TOKEN", &runner, 1),
        ]
    );
    assert!(list.iter().all(|s| s.created_at > 1_700_000_000), "{list:?}");
    let versions = secrets.versions(store, &org, "TOKEN").expect("versions").all;
    assert_eq!(versions.iter().map(|v| v.version).collect::<Vec<_>>(), [2, 1]);

    // edit: only on top of the version that was read
    assert_eq!(
        secrets.edit(store, &org, "TOKEN", 1, "late"),
        Err(SecretsError::Conflict { current: 2 })
    );
    assert_eq!(value(secrets, store, &org, "TOKEN"), (2, "org-value-2".into()));
    assert_eq!(secrets.edit(store, &org, "TOKEN", 2, "org-value-3"), Ok(3));
    assert_eq!(secrets.edit(store, &org, "MISSING", 1, "v").err(), not_found);

    let (version, old) = secrets
        .exchange(store, &org, "TOKEN", "org-value-4")
        .expect("exchanged");
    assert_eq!((version, old.as_str()), (4, "org-value-3"));
    assert_eq!(value(secrets, store, &org, "TOKEN"), (4, "org-value-4".into()));

    assert_eq!(secrets.rotate(store, &org, "TOKEN"), Ok(5));
    let (_, rotated) = value(secrets, store, &org, "TOKEN");
    assert_eq!(rotated.len(), 40);
    assert!(rotated.chars().all(|c| c.is_ascii_alphanumeric()));
    assert_eq!(secrets.rotate(store, &org, "FRESH"), Ok(1));
    assert_ne!(value(secrets, store, &org, "FRESH").1, rotated);

    assert_eq!(secrets.put(store, &org, "token", "v"), Err(SecretsError::Exists));
    assert_eq!(secrets.put(store, &org, "no-dash", "v"), Err(SecretsError::BadName));

    // delete takes every version of one scope and nothing else
    assert_eq!(secrets.delete_secret(store, &org, "TOKEN"), Ok(5));
    assert_eq!(secrets.get(store, &org, "TOKEN").err(), not_found);
    assert_eq!(secrets.delete_secret(store, &org, "TOKEN").err(), not_found);
    assert_eq!(value(secrets, store, &repo, "TOKEN").1, "repo-value");
    // only the letters of the entry itself delete it
    assert_eq!(secrets.delete_secret(store, &typed, "TOKEN").err(), not_found);
    assert_eq!(value(secrets, store, &repo, "TOKEN").1, "repo-value");
    assert_eq!(secrets.delete_secret(store, &repo, "TOKEN"), Ok(2));
    assert_eq!(secrets.get(store, &repo, "TOKEN").err(), Some(SecretsError::NotFound));
    // on a server whose rows this machine remembers the numbers go on, so no old row fits the new version
    let again = secrets.put(store, &org, "TOKEN", "again").expect("put");
    assert_eq!(value(secrets, store, &org, "TOKEN"), (again, "again".into()));
}

/// Runs a competing write just before the first write it is asked for.
struct Between {
    competitor: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Between {
    fn before(&self, writing: bool) {
        if writing {
            let competitor = self.competitor.lock().expect("lock").take();
            if let Some(competitor) = competitor {
                competitor();
            }
        }
    }
}

impl Transport for Between {
    fn http(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let body = request.body.as_deref().unwrap_or("");
        self.before(body.contains("INSERT INTO secrets") || body.contains("\"cas\""));
        Builtin.http(request)
    }

    fn sqlite(&self, file: &Path, statements: &[String]) -> Result<Vec<String>, String> {
        self.before(statements.iter().any(|s| s.starts_with("INSERT INTO secrets")));
        Builtin.sqlite(file, statements)
    }
}

/// The conflict inside the write itself: someone writes after the version was checked.
pub(crate) fn a_write_that_comes_between_wins(
    root: &Path,
    keyring: Arc<MemoryKeyring>,
    store: &'static str,
) {
    let open = || Secrets::open(root, Box::new(keyring.clone())).expect("open");
    let org = Scope::Org;
    let version = open().put(store, &org, "RACE", "first").expect("put");
    let theirs = open();
    let between = Between {
        competitor: Mutex::new(Some(Box::new(move || {
            theirs.put(store, &Scope::Org, "RACE", "theirs").expect("their write");
        }))),
    };
    let mine = Secrets::open_with(root, Box::new(keyring.clone()), Box::new(between))
        .expect("open");
    assert_eq!(
        mine.edit(store, &org, "RACE", version, "mine"),
        Err(SecretsError::Conflict { current: version + 1 })
    );
    assert_eq!(value(&open(), store, &org, "RACE"), (version + 1, "theirs".into()));
}

fn server(variable: &str, kind: StoreKind, name: &'static str) {
    let Ok(server) = std::env::var(variable) else {
        leave_out(Needs::SecretServers, &format!("{variable} is not set"));
        return;
    };
    let (url, token) = server.split_once(' ').expect("URL TOKEN");
    let token = || Some(Zeroizing::new(token.to_string()));
    let root = test_folder(name);
    let keyring = Arc::new(MemoryKeyring::default());
    let mut secrets = Secrets::open(&root, Box::new(keyring.clone())).expect("open");

    let wrong = Some(Zeroizing::new("wrong".to_string()));
    assert_eq!(
        secrets.connect(name, kind, url, wrong),
        Err(SecretsError::TokenRejected)
    );
    assert_eq!(secrets.stores().len(), 1, "a refused store is not saved");
    assert_eq!(
        secrets.connect(name, kind, "http://127.0.0.1:1", token()),
        Err(SecretsError::Unreachable)
    );
    assert_eq!(secrets.connect(name, kind, url, token()), Ok(Access::ReadWrite));
    assert_eq!(secrets.check_store(name), Ok(Access::ReadWrite));
    // another store on the same server has a token of its own
    assert_eq!(secrets.connect("twin", kind, url, token()), Ok(Access::ReadWrite));
    assert_eq!(secrets.delete_store("twin"), Ok(()));
    assert_eq!(secrets.check_store(name), Ok(Access::ReadWrite));

    everything(&secrets, name);
    secrets.switch(name).expect("switch");
    a_write_that_comes_between_wins(&root, keyring.clone(), name);

    let mut secrets = Secrets::open(&root, Box::new(keyring.clone())).expect("open");
    assert_eq!(secrets.delete_store(name), Err(SecretsError::ActiveStore));
    secrets.switch("local").expect("switch");
    assert_eq!(secrets.delete_store(name), Ok(()));
    assert!(!keyring.ids().iter().any(|id| id.starts_with("token:")));
}

#[test]
fn a_libsql_server_does_everything() {
    server("AZLIN_SECRETS_TEST_LIBSQL", StoreKind::Libsql, "libsql-test");
}

#[test]
fn a_vault_server_does_everything() {
    server("AZLIN_SECRETS_TEST_VAULT", StoreKind::Vault, "vault-test");
}
