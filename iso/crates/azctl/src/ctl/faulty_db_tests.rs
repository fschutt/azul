//! A stand-in database that fails a request on demand: the way a Turso that refuses one statement
//! of a sequence looks to azctl (ARCH28 RF23 and RF16, the cut tests of the money commands). Test
//! support, not a test of its own.

use std::path::Path;
use std::sync::Arc;

use super::control::Ctl;
use crate::ctx::{self, Io};
use crate::localdb::{serve_with, Reply, Standin};

/// Decides from a pipeline request's body whether that request fails.
pub(crate) type Fail = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// `f` with a stand-in database on a port as `env`, served the way
/// [`super::schema::tests::with_db_vars`] serves it, but with `fail` asked about every pipeline
/// request first: when it says yes the request is answered with HTTP 500 and the database never
/// sees it (nothing of it is applied). `vars` stand in for keychain entries
/// (`AZLIN_SECRET_<ENV>_<NAME>`).
pub(crate) fn with_faulty_db<F, Fut>(
    state: &Path,
    env: &str,
    vars: &[(&str, String)],
    fail: Fail,
    f: F,
) where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    with_faulty_db_keys(state, env, vars, fail, None, f);
}

/// [`with_faulty_db`] whose run reads and writes its secrets in `keys` (a test's own key store, the
/// `Counting` double that fails a read of one entry on demand) instead of the encrypted file.
pub(crate) fn with_faulty_db_keys<F, Fut>(
    state: &Path,
    env: &str,
    vars: &[(&str, String)],
    fail: Fail,
    keys: Option<Arc<super::keychain::Keyring>>,
    f: F,
) where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    with_db_faults(state, env, vars, fail, Arc::new(|_: &str| false), keys, f);
}

/// [`with_faulty_db_keys`] that can also LOSE an answer: when `lose` says yes for a pipeline
/// request, the database applies it and the caller is told HTTP 500 (the commit went in and its
/// answer did not come back: the outcome an unknown failure leaves).
pub(crate) fn with_db_faults<F, Fut>(
    state: &Path,
    env: &str,
    vars: &[(&str, String)],
    fail: Fail,
    lose: Fail,
    keys: Option<Arc<super::keychain::Keyring>>,
    f: F,
) where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let mut io = Io::new(std::io::sink(), std::io::sink())
        .with_var("AZLIN_CONFIG_DIR", state.join("config"))
        .with_var("AZLIN_KEYCHAIN", "file")
        .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
        .with_var("AZLIN_DEV_STATE", state);
    if let Some(keys) = keys {
        io = io.with_keyring(keys);
    }
    for (k, v) in vars {
        io = io.with_var(*k, v.clone());
    }
    let (_run, _entered) = ctx::begin(io);
    azinit::util::install_crypto_provider();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let db = Arc::new(Standin::open(None, None).unwrap());
        let handle = move |m: &str, p: &str, a: Option<&str>, body: &[u8]| -> Reply {
            let text = String::from_utf8_lossy(body);
            let pipeline = p == "/v2/pipeline";
            if pipeline && fail(&text) {
                return Reply {
                    status: 500,
                    content_type: "text/plain; charset=utf-8",
                    body: b"injected failure".to_vec(),
                };
            }
            let reply = db.handle(m, p, a, body);
            if pipeline && lose(&text) {
                return Reply {
                    status: 500,
                    content_type: "text/plain; charset=utf-8",
                    body: b"the answer was lost".to_vec(),
                };
            }
            reply
        };
        tokio::spawn(serve_with(listener, Arc::new(handle)));
        f(Ctl::with_token(
            &format!("libsql://{addr}?tls=0"),
            None,
            env,
        ))
        .await;
    });
}

/// A [`Fail`] that LOSES (see [`with_db_faults`]) the first request whose body holds `needle`.
pub(crate) fn lose_once(needle: &'static str) -> Fail {
    let done = std::sync::atomic::AtomicBool::new(false);
    Arc::new(move |body: &str| {
        body.contains(needle) && !done.swap(true, std::sync::atomic::Ordering::SeqCst)
    })
}

/// A [`Fail`] that fails every request whose body holds `needle`, from the `after`th such request
/// on (0: the first): the first `after` pass, so "the second insert fails" is `("insert into x", 1)`.
pub(crate) fn fail_from(needle: &'static str, after: usize) -> Fail {
    let seen = std::sync::atomic::AtomicUsize::new(0);
    Arc::new(move |body: &str| {
        body.contains(needle) && seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= after
    })
}

/// A [`Fail`] that fails the first request whose body holds `needle` and no other: a read that
/// fails once and works when it is asked again (a 5xx, a timeout).
pub(crate) fn fail_once(needle: &'static str) -> Fail {
    let done = std::sync::atomic::AtomicBool::new(false);
    Arc::new(move |body: &str| {
        body.contains(needle) && !done.swap(true, std::sync::atomic::Ordering::SeqCst)
    })
}

/// A [`Fail`] that counts and fails only once `on` is set: the set-up of a test sends the same
/// statements as the step it is about.
pub(crate) fn armed(on: &Arc<std::sync::atomic::AtomicBool>, fail: Fail) -> Fail {
    let on = on.clone();
    Arc::new(move |body: &str| on.load(std::sync::atomic::Ordering::SeqCst) && fail(body))
}

/// Gives each row of `drives` that a test wrote with SQL the MAC with which the token server writes
/// it. A database requires it from its first cluster on.
pub(crate) async fn sign_drives(ctl: &Ctl) {
    use azlin_proto::rowsig::{drive_msg, row_mac, DriveRow};
    let master = ctl.token_master().expect("the test's token master");
    let rows = ctl
        .client
        .query("select * from drives where mac is null", vec![])
        .await
        .expect("the drives");
    for r in rows.iter() {
        let drive = DriveRow::of(&r).expect("a drive").fields;
        let mac = row_mac(&master, &drive_msg(&drive, 1));
        ctl.client
            .execute(
                "update drives set version = 1, mac = ? where id = ?",
                azlin_proto::args![mac, drive.id],
            )
            .await
            .expect("the drive's MAC");
    }
}

/// Signs the rows a test wrote with SQL, as azctl signs the ones it writes, and names the first
/// generation of the token master when the database names none.
pub(crate) async fn sign_rows(ctl: &Ctl) {
    let master = ctl.token_master().expect("the test's token master");
    if ctl.generations().await.expect("the generations").is_empty() {
        let root = azlin_proto::master::GenerationRow::root(&master, 1);
        ctl.client
            .execute(
                super::control::INSERT_GENERATION,
                super::control::generation_args(&root),
            )
            .await
            .expect("the first generation");
    }
    let held = std::slice::from_ref(&master);
    azlin_proto::rowsig::resign_all(&ctl.client, held, &master, 1, true)
        .await
        .expect("the rows are signed");
}
