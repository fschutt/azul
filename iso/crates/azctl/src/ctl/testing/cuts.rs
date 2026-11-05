//! The cut matrix on azctl's side (ARCH28 RF16, AR1-8; azlin-token's `tests/cuts.rs` is its twin
//! for the token server). An operation is run once clean to count its requests, then once per
//! request and per way a request can be cut ([`Cut`]: the database fails it, its answer is lost,
//! it never arrives), each on a fresh stand-in for the control database; after every cut the
//! operation is asked again as its caller does (the operator's re-run) on a clean transport.
//! What must hold is asserted after the cut and after the redo, and what the operation counts
//! (rows of both sides of a pair, a marker and its effect) must be, at the end of the redo, what
//! the clean run left. A finding's own test cuts the place its reviewer thought of; this cuts
//! every request, and the places nobody thought of fail too.
//!
//! Registered by name: `ar1_gate_every_listed_operation_has_a_cut_test` finds every operation the
//! registry lists as the first argument of an `every_cut(` call.

use std::sync::Arc;

use crate::localdb::{serve_cuts, Cut, CutPlan, Standin};

/// What an operation under test is given: a fresh stand-in behind a cut plan, and where it
/// listens. A test builds its `Ctl` from `url` (`Ctl::with_token(&rig.url, None, "trial")`) and
/// reads the database through it.
pub(crate) struct Rig {
    pub plan: Arc<CutPlan>,
    /// `libsql://127.0.0.1:<port>?tls=0`: the control URL `Ctl::with_token` takes.
    pub url: String,
}

impl Rig {
    /// A new in-memory stand-in on a port of its own, behind a plan that cuts nothing yet.
    pub(crate) async fn new() -> Rig {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a free port on localhost");
        let addr = listener.local_addr().expect("its address");
        let db = Arc::new(Standin::open(None, None).expect("an in-memory stand-in"));
        let plan = CutPlan::new();
        tokio::spawn(serve_cuts(listener, db, plan.clone()));
        Rig {
            plan,
            url: format!("libsql://{addr}?tls=0"),
        }
    }
}

/// Every way a request is cut: the matrix runs each at each request.
pub(crate) const HOW: [Cut; 3] = [Cut::Fail, Cut::Lose, Cut::Drop];

/// What a matrix ran: the requests of the operation and the cut runs (one per request and way).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ran {
    pub requests: usize,
    pub runs: usize,
}

/// Runs the operation `name` through every cut (see the module).
///
/// - `world`: a fresh stand-in's schema and rows, and whatever the operation needs of it (its
///   `Ctl`). Built again for every run; the requests it sends are not the operation's.
/// - `op`: the operation, once. What it says after a cut is not asserted, only what the cut left
///   (`holds`) and what the redo reaches.
/// - `redo`: the operation asked again by the one who asked it, on a clean transport. `Ok` when
///   it reached the end the clean run did (done, or the first answer again).
/// - `holds`: what is true in every state the operation can be left in, after the cut and after
///   the redo (no half-written pair, no marker without its effect).
/// - `conserved`: what the operation counts, as one text; the redo must leave the clean run's.
///
/// Not vacuous: the clean run must send at least two requests, and every cut must have fired.
///
/// # Panics
///
/// When a cut run breaks `holds`, the redo does not finish, or the counts differ from the clean
/// run's: the panic names the request, the way it was cut and what the operation said.
pub(crate) async fn every_cut<W>(
    name: &'static str,
    world: impl AsyncFn(&Rig) -> W,
    op: impl AsyncFn(&Rig, &W) -> Result<(), String>,
    redo: impl AsyncFn(&Rig, &W) -> Result<(), String>,
    holds: impl AsyncFn(&Rig, &W) -> Result<(), String>,
    conserved: impl AsyncFn(&Rig, &W) -> String,
) -> Ran {
    // the clean run: the requests the operation sends, and the state it leaves
    let rig = Rig::new().await;
    let w = world(&rig).await;
    let before = rig.plan.requests();
    if let Err(e) = op(&rig, &w).await {
        panic!("{name}: the clean run does not finish: {e}");
    }
    let requests = rig.plan.requests() - before;
    if let Err(e) = holds(&rig, &w).await {
        panic!("{name}: the clean run breaks what must hold: {e}");
    }
    let clean = conserved(&rig, &w).await;
    assert!(
        requests >= 2,
        "{name}: an operation of {requests} request(s) is no matrix - it cuts nothing a retry could not repeat"
    );
    let mut runs = 0;
    for at in 1..=requests {
        for how in HOW {
            let rig = Rig::new().await;
            let w = world(&rig).await;
            rig.plan.cut_request(at, how);
            let first = op(&rig, &w).await;
            assert_eq!(
                rig.plan.fired(),
                vec![how],
                "{name}: the cut of request {at} ({how:?}) never fired: the operation sent fewer than {at} requests (it said {first:?})"
            );
            if let Err(e) = holds(&rig, &w).await {
                panic!("{name}: after request {at} of {requests} was cut ({how:?}; the operation said {first:?}): {e}");
            }
            if let Err(e) = redo(&rig, &w).await {
                panic!("{name}: asked again after request {at} of {requests} was cut ({how:?}; the operation said {first:?}), it does not finish: {e}");
            }
            if let Err(e) = holds(&rig, &w).await {
                panic!("{name}: after the redo of request {at} ({how:?}): {e}");
            }
            assert_eq!(
                conserved(&rig, &w).await,
                clean,
                "{name}: after the redo of request {at} ({how:?}) the counts are not the clean run's"
            );
            runs += 1;
        }
    }
    assert_eq!(runs, requests * HOW.len(), "{name}: every cut ran");
    Ran { requests, runs }
}

/// Runs `f` in what a cut test of azctl needs: a run context of its own (no state folder, key
/// store or settings of the machine), a current-thread runtime, and the TLS provider the HTTP
/// client builds with.
pub(crate) fn in_world<F, Fut>(f: F)
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let dir = tempfile::tempdir().expect("a temp folder");
    let io = crate::Io::new(std::io::sink(), std::io::sink())
        .with_var("AZLIN_CONFIG_DIR", dir.path().join("config"))
        .with_var("AZLIN_KEYCHAIN", "file")
        .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
        .with_var("AZLIN_DEV_STATE", dir.path());
    let (_run, _entered) = crate::ctx::begin(io);
    azinit::util::install_crypto_provider();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    rt.block_on(f());
}

/// The matrix itself, proved on a toy operation (a pair written to two rows): a matrix that
/// cannot fail is no oracle (K13). The pair `a`, `b` must be whole or absent in every state.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ctl::control::Ctl;
    use azlin_proto::hrana::Stmt;

    async fn toy(rig: &Rig) -> Ctl {
        let ctl = Ctl::with_token(&rig.url, None, "trial");
        ctl.client
            .execute(
                "create table pair(side text primary key, done integer not null)",
                vec![],
            )
            .await
            .expect("the toy table");
        ctl
    }

    fn pair() -> [Stmt; 2] {
        [
            Stmt::new(
                "insert or ignore into pair(side, done) values('a', 1)",
                vec![],
            ),
            Stmt::new(
                "insert or ignore into pair(side, done) values('b', 1)",
                vec![],
            ),
        ]
    }

    /// The rows of the pair.
    async fn count(ctl: &Ctl) -> Result<i64, String> {
        let rows = ctl
            .client
            .query("select count(*) as n from pair", vec![])
            .await
            .map_err(|e| e.to_string())?;
        let row = rows.first().ok_or("the count answered no row")?;
        row.int("n").map_err(|e| e.to_string())
    }

    /// Both sides or neither.
    async fn whole(_: &Rig, ctl: &Ctl) -> Result<(), String> {
        match count(ctl).await? {
            0 | 2 => Ok(()),
            n => Err(format!("{n} of the pair's 2 rows")),
        }
    }

    async fn rows_of(_: &Rig, ctl: &Ctl) -> String {
        count(ctl)
            .await
            .map_or_else(|e| format!("unread: {e}"), |n| n.to_string())
    }

    /// A read, then the pair in one transaction: two requests.
    async fn pair_in_one_tx(_: &Rig, ctl: &Ctl) -> Result<(), String> {
        count(ctl).await?;
        ctl.client
            .transaction(&pair())
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// A read, then the pair as two independent statements of one pipeline: two requests.
    async fn pair_as_two_statements(_: &Rig, ctl: &Ctl) -> Result<(), String> {
        count(ctl).await?;
        ctl.client
            .execute_many(&pair())
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// RF16: one transaction is whole whatever is cut, and the redo adds nothing twice.
    #[test]
    fn rf16_a_pair_written_in_one_transaction_survives_every_cut() {
        in_world(|| async {
            let ran = every_cut(
                "toy_pair_in_one_tx",
                toy,
                pair_in_one_tx,
                pair_in_one_tx,
                whole,
                rows_of,
            )
            .await;
            assert_eq!(
                ran,
                Ran {
                    requests: 2,
                    runs: 6
                }
            );
        });
    }

    /// RF16: the same pair as independent statements of one pipeline is NOT whole when the last
    /// is failed: the matrix finds it, as it must for an operation like `shares::create` was.
    #[test]
    #[should_panic(expected = "1 of the pair's 2 rows")]
    fn rf16_a_pair_written_as_independent_statements_is_caught_by_the_matrix() {
        in_world(|| async {
            every_cut(
                "toy_pair_as_two_statements",
                toy,
                pair_as_two_statements,
                pair_as_two_statements,
                whole,
                rows_of,
            )
            .await;
        });
    }

    /// RF16: an operation of one request cuts nothing a retry could not repeat: refused, not
    /// passed.
    #[test]
    #[should_panic(expected = "is no matrix")]
    fn rf16_an_operation_of_one_request_is_no_matrix() {
        async fn one(_: &Rig, ctl: &Ctl) -> Result<(), String> {
            count(ctl).await.map(|_| ())
        }
        in_world(|| async {
            every_cut("toy_one_request", toy, one, one, whole, rows_of).await;
        });
    }

    /// RF16: a cut that never fires proves nothing - an operation that sends fewer requests under
    /// a cut than it did clean (here: only its first run sends the second request) is refused by
    /// name.
    #[test]
    #[should_panic(expected = "never fired")]
    fn rf16_a_cut_that_never_fires_is_refused() {
        in_world(|| async {
            let calls = std::sync::atomic::AtomicUsize::new(0);
            let op = async |_: &Rig, ctl: &Ctl| -> Result<(), String> {
                count(ctl).await?;
                if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    ctl.client
                        .transaction(&pair())
                        .await
                        .map(|_| ())
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            };
            every_cut(
                "toy_fewer_requests_when_cut",
                toy,
                &op,
                &op,
                async |_: &Rig, _: &Ctl| Ok(()),
                async |_: &Rig, _: &Ctl| String::new(),
            )
            .await;
        });
    }
}
