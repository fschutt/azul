//! The process that opens an account and lets more computers in, as the windows of the apps do it.
//!
//! The person of the test has all of them on one desk. The first one gets the line of the storage and makes the
//! account and its first space. Each of the others shows a code and six words, the first one reads the code and lets
//! it in, and then the new one goes on with the line that it gets. So a computer of the test has its keys, its
//! credential and its place in the signed lists in no other way than that of a customer.
//!
//! All computers are in one process here, since only the servers are under test. That a second program can do the same
//! with nothing but the code and the line is shown with `azdrive` ([`devices`](super::devices)).

use std::path::Path;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use azlin_client::{Client, Limits};
use azlin_cloud_kit::devices::{
    connect, here, words, AccountKind, AzlinText, Decided, EntryNames, Fault, Here, Joining, Name,
    SeenCode, SignUp, StorageAddress, ThisDevice, Way,
};
use azul_storage::runtime::block_on;

use super::computer::{account_folder, may_go_better, waits, Settings, VERSION};
use super::orders::{Opens, Told};

/// The pause between two tries of one step.
const BETWEEN_TRIES: Duration = Duration::from_millis(500);

/// Opens the account. The answer is what the test wants to know of it.
///
/// # Errors
/// The storage did not take the account or one of the computers.
pub async fn open(orders: Opens) -> Result<Told, Fault> {
    waits(move || all(&orders)).await
}

fn all(orders: &Opens) -> Result<Told, Fault> {
    let odd = |why: String| Fault::Computer(why);
    let line = AzlinText::read(&orders.storage).map_err(|e| odd(format!("the line: {e}")))?;
    let AzlinText::Storage(storage) = line else {
        return Err(odd(format!("{} names no storage", orders.storage)));
    };
    let (first, others) = orders.computers.split_first().ok_or_else(|| {
        odd("an account needs a computer that opens it, and the orders name none".to_string())
    })?;
    let until = Instant::now() + orders.patience_secs.to_duration();
    let device = tries(until, || signs_up(first, &storage))?;
    let done = others
        .iter()
        .try_for_each(|folder| lets_in(&device, folder, until));
    let done = done.and_then(|()| {
        Ok(Told::AccountOpen {
            account: device.account().to_string(),
            space: device.first_space()?.to_string(),
        })
    });
    device.stop();
    done
}

/// Does something until it is done, or a storage that gives no answer has given none until `until`.
fn tries<T>(until: Instant, mut work: impl FnMut() -> Result<T, Fault>) -> Result<T, Fault> {
    loop {
        match work() {
            Err(why) if may_go_better(&why) && Instant::now() < until => sleep(BETWEEN_TRIES),
            done => return done,
        }
    }
}

fn starts() -> impl Fn(std::path::PathBuf, Way) -> azlin_client::ClientSettings + Send + Sync {
    let settings = Settings {
        nodes: None,
        limits: Limits::STANDARD,
        uploads: None,
    };
    move |folder, way| settings.client(folder, way)
}

/// Opens the account. After a lost answer the next call goes on with the same one.
fn signs_up(path: &Path, storage: &StorageAddress) -> Result<ThisDevice, Fault> {
    let folder = account_folder(path)?;
    let device = match here(&folder)? {
        Here::In(_) => ThisDevice::open(&folder, &starts())?,
        // This program invites nobody and has no paper, so somebody else has used the folder.
        Here::Coming(_) | Here::LetIn(_) | Here::Back(_) => return Err(Fault::HasAccount),
        Here::Nobody | Here::Opening(_) => {
            let who = EntryNames::Person {
                name: Name::new("Anna").map_err(|why| Fault::Computer(why.to_string()))?,
                mail: None,
                device: None,
            };
            let new = SignUp::begin(&folder, storage, AccountKind::Personal, &who)?;
            let client = connect(&folder, storage, &starts())?;
            let sent = new.send(Arc::clone(&client), VERSION, None);
            sent.inspect_err(|_| stop(&client))?
        }
    };
    match device.first_space() {
        Ok(_) => Ok(device),
        Err(why) => {
            device.stop();
            Err(why)
        }
    }
}

/// Lets one more computer in, and has it come in.
fn lets_in(device: &ThisDevice, path: &Path, until: Instant) -> Result<(), Fault> {
    let joining = Joining::begin()?;
    let shown = joining.shown()?;
    let seen = SeenCode::from_text(&shown.code);
    let seen = seen.map_err(|e| Fault::Computer(format!("the code of a new computer: {e}")))?;
    let says = words(seen.code());
    if says != shown.words {
        return Err(Fault::Computer(format!(
            "one screen says {says:?} and the other one {:?}",
            shown.words
        )));
    }
    let same = seen.same_words();
    match tries(until, || device.let_in(&same))? {
        Decided::Counts => {}
        later @ (Decided::Waits { .. } | Decided::NotSent(_)) => {
            return Err(Fault::Computer(format!(
                "the first computer lets a second one in, and it does not come in at once: {later:?}"
            )));
        }
    }
    let address = *device.address();
    let folder = account_folder(path)?;
    let new = tries(until, || {
        let client = connect(&folder, &address.storage, &starts())?;
        let came = joining.hears(&folder, &address, Arc::clone(&client), VERSION);
        came.inspect_err(|_| stop(&client))
    })?;
    new.stop();
    Ok(())
}

fn stop(client: &Client) {
    // drop: without a runtime there is no client that could be running
    drop(block_on(client.stop()));
}
