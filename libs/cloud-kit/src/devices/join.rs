//! This computer comes into an account that another computer of the person opens to it.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use azlin_client::{
    enroll::{DeviceNote, Foreknown, NewDevice, OwnDevice, Standing},
    first::AccountAddress,
    signed_in::Remembered,
    Client, ClientVersion, LeftNote,
};
use azlin_enroll::join_code::JoinCode;
use azlin_seams::{OsEntropy, SpaceId};
use azlin_session::Ended;
use azul_crypto::policy::Policy;
use azul_storage::runtime::block_on;

use super::{
    fault::Fault,
    folder::{here, AccountFolder, Here, Starts},
    this_device::ThisDevice,
    words::words,
};

/// How long the servers may take until all of them know the entry that let this computer in.
const UNTIL_KNOWN: Duration = Duration::from_secs(30);
const ASK_AGAIN: Duration = Duration::from_secs(1);

/// A computer that is in no account yet and wants to come into one.
///
/// 1. [`Joining::begin`], and the screen shows [`Joining::shown`].
/// 2. The other computer reads the code. The person sees the same six words on both screens and lets this one in.
/// 3. The other computer shows a line, and this one goes on with it ([`Joining::hears`]).
///
/// Its keys are on no disk before the servers know it. When the program ends in the middle, it begins anew with other keys. A computer that is let
/// in and has to wait is known already, so its keys are kept.
#[derive(Debug)]
pub struct Joining(NewDevice);

/// What the screen shows. All of it is public: whoever photographs it can let this computer into his own account, and no more.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    /// The lines of the code, one for each square.
    pub code: String,
    /// The words that both screens show.
    pub words: String,
}

impl Joining {
    /// Draws the keys of this computer.
    ///
    /// # Errors
    ///
    /// The system gives no random bytes.
    pub fn begin() -> Result<Joining, Fault> {
        Ok(Joining(NewDevice::draw(
            None,
            Instant::now(),
            &mut OsEntropy,
        )?))
    }

    /// The code and the words.
    ///
    /// # Errors
    ///
    /// [`Fault::CodeTooOld`] after a quarter of an hour. Then it begins anew.
    pub fn shown(&self) -> Result<Shown, Fault> {
        let code: JoinCode = self.0.code(Instant::now()).map_err(|_| Fault::CodeTooOld)?;
        let squares = code
            .squares()
            .map_err(|why| Fault::Computer(why.to_string()))?;
        Ok(Shown {
            code: squares.join("\n"),
            words: words(&code),
        })
    }

    /// Goes on with the line that the other computer shows. When the network fails in the middle, the same call can be made again. `client` was started in the folder of `folder`
    /// ([`client_folder`](super::client_folder)) for the storage of that line.
    ///
    /// When a colleague has let this computer in, it counts a day later, so that the person can say no when it is not hers. Then this gives
    /// [`Fault::Waits`], and the keys lie in the folder. After that nobody shows a code any more: [`ThisDevice::open`] goes on by itself.
    ///
    /// # Errors
    ///
    /// [`Fault::SignedOut`]: the servers do not know this computer. Nobody has let it in, or the line is an old one.
    /// [`Fault::BadNote`] and [`Fault::BadList`]: the servers show less than the other computer has seen.
    pub fn hears(
        &self,
        folder: &AccountFolder,
        address: &AccountAddress,
        client: Arc<Client>,
        version: ClientVersion,
    ) -> Result<ThisDevice, Fault> {
        let own = OwnDevice::from_secret_bytes(&self.0.own().to_secret_bytes())?;
        let device = ThisDevice::of(folder, *address, client, version, own)?;
        match comes_in(folder, &device) {
            Ok(()) => Ok(device),
            Err(waits @ Fault::Waits { .. }) => {
                folder.waits(address, self.0.own())?;
                Err(waits)
            }
            Err(why) => Err(why),
        }
    }
}

/// The same for a computer that had to wait, with the keys that lie in the folder since then.
pub(super) fn has_waited(
    folder: &AccountFolder,
    address: &AccountAddress,
    starts: &Starts,
) -> Result<ThisDevice, Fault> {
    let device = ThisDevice::start(folder, address, starts)?;
    match comes_in(folder, &device) {
        Ok(()) => Ok(device),
        Err(why) => {
            device.stop();
            Err(why)
        }
    }
}

/// The servers know this computer, and the signed log says that it counts. Then the folder belongs to the account.
fn comes_in(folder: &AccountFolder, device: &ThisDevice) -> Result<(), Fault> {
    first_credential(device)?;
    let account = device.account();
    let team = device.team()?;
    let now = device.now()?;
    // No wait ends after the time at which the servers signed the log: since then somebody can have said no.
    let known = team.signed().map_or(now, |signed| signed.min(now));
    match device.own().standing(&team.at(now), &account, known) {
        Ok(Standing::In { .. }) => {}
        Ok(Standing::Waits { until, .. }) => return Err(Fault::Waits { until: Some(until) }),
        Ok(Standing::Out) => {
            // Somebody has said no while it waited, and that is signed. The keys never count, so the folder is free for the next try.
            if let Here::LetIn(address) = here(folder)? {
                folder.forgets_let_in(&address)?;
            }
            return Err(Fault::SignedOut(Ended::TakenOut));
        }
        Ok(Standing::NotThere | Standing::OtherKeys) | Err(_) => return Err(Fault::OtherAccount),
    }

    let named = team.note_for(&device.id());
    let came = match block_on(device.client().note())?? {
        LeftNote::Here(note) => Some(note),
        LeftNote::NotThere => None,
    };
    let policy = Policy::strongest().at(now.as_secs());
    let note = DeviceNote::open(
        &policy,
        &account,
        device.own(),
        named.as_ref(),
        came.as_ref(),
    )?;
    let spaces = match note {
        Foreknown::Nothing => Vec::new(),
        Foreknown::Places(note) => take_over(device, &note)?,
    };
    let member = device.member(&team.at(now))?;
    folder.is_in(*device.address(), (device.own(), member), spaces)?;
    // drop: the note names the spaces that count, and the next look finds what is newer
    drop(device.look_for_spaces());
    Ok(())
}

/// Signs in for the first time. The server that is asked can be a moment behind the one that took the entry.
pub(super) fn first_credential(device: &ThisDevice) -> Result<(), Fault> {
    let began = Instant::now();
    loop {
        match device.renew() {
            Err(Fault::SignedOut(Ended::NotKnown)) if began.elapsed() < UNTIL_KNOWN => {
                std::thread::sleep(ASK_AGAIN)
            }
            done => return done,
        }
    }
}

/// Takes what the other computer has seen as the least that the servers have to show from now on.
fn take_over(device: &ThisDevice, note: &DeviceNote) -> Result<Vec<SpaceId>, Fault> {
    let client = device.client();
    block_on(Remembered::take_over(client, device.account(), note))??;
    // Read once more, and now it has to go as far as the note says.
    device.team()?;
    for known in &note.spaces {
        if let Some(newest) = known.files {
            block_on(client.join_noted(known.space, None, newest))??;
        }
    }
    Ok(note.spaces.iter().map(|known| known.space).collect())
}
