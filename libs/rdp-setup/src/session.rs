//! One connection as a state machine: bytes of the server go in, bytes for the server come out, and the time is a number that the caller gives. So a test can
//! play a server and let an hour pass in a millisecond; the network is in `net.rs`.
//!
//! The steps of a connection that sets up a server:
//!
//! 1. The first message: which ways to sign in both sides know. Only the way that proves the password first is taken.
//! 2. TLS. The certificate has to be the one that the person said yes to.
//! 3. The sign-in: both sides prove that they know the password, and the server proves that the certificate is its own.
//! 4. The desktop comes up, and the server takes our folder (`folder.rs`).
//! 5. The line that starts the script is typed. That it started is seen in the folder: the script was read, the answer begins.
//! 6. The script tells in the answer how far it is, and signs the session out at its end.

use std::{
    collections::VecDeque,
    io::{Read, Write},
    mem,
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use ironrdp_connector::{
    connection_activation::{ConnectionActivationFactory, ConnectionActivationSequence, ConnectionActivationState},
    credssp::{CredsspAuth, CredsspSequence},
    sspi::{
        credssp::{NStatusCode, TsRequest},
        generator::GeneratorState,
        ErrorKind,
    },
    ClientConnector, Config, ConnectionOutcome, ConnectorError, ConnectorErrorKind, Credentials, DesktopSize, Sequence, ServerName,
};
use ironrdp_core::{Decode, ReadCursor, WriteBuf};
use ironrdp_graphics::image_processing::PixelFormat;
use ironrdp_pdu::{
    basic_output::fast_path::{FastPathHeader, FastPathUpdatePdu, Fragmentation},
    gcc::{ChannelName, ConnectionType, KeyboardType, RdpVersion},
    input::fast_path::FastPathInputEvent,
    nego::{FailureCode, NegoRequestData},
    rdp::{
        capability_sets::{InputFlags, MajorPlatformType, RailSupportLevel},
        client_info::{PerformanceFlags, TimezoneInfo},
    },
    Action, PduHint, PduResult,
};
use ironrdp_rdpdr::Rdpdr;
use ironrdp_session::{image::DecodedImage, ActiveStage, ActiveStageBuilder, ActiveStageOutput};
use ironrdp_svc::{SvcClientProcessor, SvcMessage, SvcProcessor};
use rustls::ClientConnection;
use zeroize::Zeroizing;

use crate::{
    folder::{Folder, Taken, DEVICE, FOLDER},
    keys::{self, Press},
    limits::Limits,
    outcome::{At, End, Event, Look, NewPassword, Picture, Refusal, Stop, TooMuch, Way, Why},
    script::{typed_line, Job, Reader, Said},
    tls::{self, Good, Witness},
};

/// How we call ourselves. Windows shows it in the list of the signed-in people.
const CLIENT: &str = "azci";
/// The picture we ask for: small, and with room for the box "Run" and the question for the rights.
const PICTURE: DesktopSize = DesktopSize { width: 1024, height: 768 };
/// The order of the tries to start the script. The desktop can be slow after the first sign-in of an account, so "Run" comes twice before the console.
const TRIES: [Way; 5] = [Way::RunBox, Way::RunBox, Way::Console, Way::RunBox, Way::Console];
/// Steps of the handshake that need no byte of the server come in a row of two or three. A longer row would be a fault in the protocol library.
const MOST_OWN_STEPS: u8 = 16;
/// The line has a time limit on the server; the script gets this much on top to say so.
const AFTER_LINE: Duration = Duration::from_secs(90);

/// Who signs in.
pub struct Account {
    pub user: String,
    /// The domain of the account, when it is none of the server itself.
    pub domain: Option<String>,
    pub password: Zeroizing<String>,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account").field("user", &self.user).field("domain", &self.domain).finish_non_exhaustive()
    }
}

/// The channel for sound. A Windows server uses the channel of the folder only when the client offers this one too (MS-RDPEFS, appendix A, note 1). What
/// comes over it is dropped.
#[derive(Debug)]
struct Silent;

ironrdp_core::impl_as_any!(Silent);

impl SvcProcessor for Silent {
    fn channel_name(&self) -> ChannelName {
        ChannelName::from_static(b"rdpsnd\0\0")
    }

    fn process(&mut self, _payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        Ok(Vec::new())
    }
}

impl SvcClientProcessor for Silent {}

/// Where the script is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The desktop is not there yet.
    Opening,
    /// The folder was taken, and the desktop gets a moment to come up.
    Settling,
    /// The try with this number is typed, or waits for the script.
    Trying(usize),
    /// The script was read and has not said anything yet: no more typing, or it would run twice.
    Opened,
    /// Windows asks for the rights of the administrator.
    Asking,
    /// The script has the rights and prepares the line.
    Started,
    Running,
    /// All is said, and the server signs the session out.
    Leaving,
}

/// The connection after the handshake.
struct Desktop {
    stage: ActiveStage,
    image: DecodedImage,
    factory: ConnectionActivationFactory,
    /// The server changes the picture, and both sides agree on it again.
    restart: Option<ConnectionActivationSequence>,
    restarts: u8,
    /// Bytes of a change of the picture whose last part has not come yet.
    parts: usize,
    reader: Reader,
    step: Step,
    since: Duration,
    keys: VecDeque<(Duration, Vec<FastPathInputEvent>)>,
    /// The end, once the script has said it.
    result: Option<Result<i32, Why>>,
    /// Whether the yes to the question for the rights was given: it is given once.
    consented: bool,
}

enum Phase {
    Greeting(Box<ClientConnector>),
    Certificate(Box<ClientConnector>),
    SigningIn(Box<ClientConnector>, Box<CredsspSequence>),
    Settings(Box<ClientConnector>),
    Desktop(Box<Desktop>),
    Over,
}

/// What this connection is for.
enum Goal {
    Look,
    Run(Job),
}

/// One connection to one server.
pub struct Session {
    host: String,
    limits: Limits,
    goal: Goal,
    phase: Phase,
    good: Good,
    now: Duration,
    received: u64,
    /// Bytes of the server that wait for the rest of their message; without the TLS around them.
    plain: Vec<u8>,
    /// Bytes for the server, as they go into the network.
    out: Vec<u8>,
    tls: Option<(ClientConnection, Arc<Witness>)>,
    events: VecDeque<Event>,
    end: Option<End>,
}

/// Whether the machine can go on with what it has.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Next {
    Again,
    Wait,
}

fn settings(account: &Account) -> Config {
    #[allow(deprecated)] // the field must be named; `audio_playback_mode` decides
    Config {
        desktop_size: PICTURE,
        monitor_layout: None,
        desktop_scale_factor: 0,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        // Only the sign-in that proves the password first is offered: with `enable_tls` a server could choose the one that shows a login screen.
        enable_tls: false,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        credentials: Credentials::UsernamePassword { username: account.user.clone(), password: account.password.as_str().to_string() },
        domain: account.domain.clone(),
        client_build: 0,
        client_name: CLIENT.to_string(),
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_functional_keys_count: 12,
        // English (US): the few keys that go by their place are where the client thinks they are
        keyboard_layout: 0x409,
        connection_type: ConnectionType::Wan,
        ime_file_name: String::new(),
        bitmap: None,
        dig_product_id: String::new(),
        client_dir: String::new(),
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: RailSupportLevel::empty(),
        platform: MajorPlatformType::UNSPECIFIED,
        hardware_id: None,
        // The first message goes out before the encryption, and it would have the name of the account in it.
        request_data: Some(NegoRequestData::cookie(CLIENT.to_string())),
        autologon: true,
        enable_audio_playback: false,
        enable_audio_capture: false,
        audio_playback_mode: Some(ironrdp_connector::AudioPlaybackMode::Disabled),
        performance_flags: PerformanceFlags::DISABLE_WALLPAPER | PerformanceFlags::DISABLE_FULLWINDOWDRAG | PerformanceFlags::DISABLE_MENUANIMATIONS | PerformanceFlags::DISABLE_THEMING,
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        compression_type: None,
        enable_server_pointer: false,
        pointer_software_rendering: false,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
        rdp_version: RdpVersion::V5_PLUS,
    }
}

/// What the protocol library says is wrong with the sign-in or the handshake.
fn why(error: &ConnectorError) -> Why {
    match error.kind() {
        ConnectorErrorKind::Credssp(error) => match (error.nstatus, error.error_type) {
            // The server compared the keys, and it saw another one than we did: "message altered", in the two forms that Windows writes it.
            (Some(NStatusCode(0xc007_030f | 0x8009_030f)), _) => Why::SomebodyBetween,
            (Some(code), _) => Why::Refused(refusal(code)),
            // the proof that the server owns the certificate did not come out right
            (None, ErrorKind::MessageAltered | ErrorKind::DecryptFailure) => Why::SomebodyBetween,
            (None, ErrorKind::LogonDenied) => Why::Refused(Refusal::Password),
            (None, _) => Why::Damaged("sign-in"),
        },
        ConnectorErrorKind::AccessDenied => Why::Refused(Refusal::NotAllowed),
        ConnectorErrorKind::Negotiation(failure) => match failure.code() {
            // it has TLS with a login screen, or the old encryption without a certificate
            FailureCode::SSL_REQUIRED_BY_SERVER | FailureCode::SSL_NOT_ALLOWED_BY_SERVER | FailureCode::SSL_CERT_NOT_ON_SERVER => Why::NoNetworkSignIn,
            _ => Why::OtherSignIn,
        },
        _ => Why::Damaged("handshake"),
    }
}

fn refusal(code: NStatusCode) -> Refusal {
    match code {
        NStatusCode::LOGON_FAILURE | NStatusCode::WRONG_PASSWORD | NStatusCode::NO_SUCH_USER => Refusal::Password,
        NStatusCode::PASSWORD_EXPIRED | NStatusCode::PASSWORD_MUST_CHANGE => Refusal::PasswordExpired,
        NStatusCode::ACCOUNT_LOCKED_OUT => Refusal::Locked,
        NStatusCode::ACCOUNT_DISABLED => Refusal::Disabled,
        NStatusCode::ACCOUNT_RESTRICTION | NStatusCode::INVALID_LOGON_HOURS | NStatusCode::INVALID_WORKSTATION | NStatusCode::LOGON_NOT_GRANTED | NStatusCode::LOGON_TYPE_NOT_GRANTED | NStatusCode::CTX_LOGON_DISABLED => Refusal::NotAllowed,
        NStatusCode(other) => Refusal::Other(other),
    }
}

/// Runs a part of the protocol library with its log messages off. They print messages of the server, and at the level "trace" also what we send.
fn quiet<T>(work: impl FnOnce() -> T) -> T {
    tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::new(), work)
}

impl Session {
    /// Looks at the certificate of the server and ends. No user and no password go over this connection.
    #[must_use]
    pub fn look(host: &str, limits: Limits) -> Session {
        let nobody = Account { user: String::new(), domain: None, password: Zeroizing::default() };
        Session::new(host, Good::Any, &nobody, Goal::Look, limits)
    }

    /// Signs in and does the job. `certificate` is the SHA-256 of the one that the person said yes to ([`crate::Certificate::hash`]).
    #[must_use]
    pub fn run(host: &str, certificate: [u8; 32], account: &Account, job: Job, limits: Limits) -> Session {
        Session::new(host, Good::This(certificate), account, Goal::Run(job), limits)
    }

    fn new(host: &str, good: Good, account: &Account, goal: Goal, limits: Limits) -> Session {
        // The address goes into a field that says which address the client has. The server gets no true one.
        let address = SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0));
        let mut connector = ClientConnector::new(settings(account), address);
        if let Goal::Run(job) = &goal {
            let folder = Folder::new(job.file(true), limits.answer);
            let drives = Rdpdr::new(Box::new(folder), CLIENT.to_string()).with_drives(Some(vec![(DEVICE, FOLDER.to_string())]));
            connector = connector.with_static_channel(Silent).with_static_channel(drives);
        }
        connector.static_channels.set_max_message_size(limits.channel_message);
        let mut session = Session {
            host: host.to_string(),
            limits,
            goal,
            phase: Phase::Greeting(Box::new(connector)),
            good,
            now: Duration::ZERO,
            received: 0,
            plain: Vec::new(),
            out: Vec::new(),
            tls: None,
            events: VecDeque::new(),
            end: None,
        };
        session.go_on();
        session
    }

    /// Bytes from the server, `now` after the start of the connection.
    pub fn feed(&mut self, bytes: &[u8], now: Duration) {
        if self.end.is_some() {
            return;
        }
        self.now = self.now.max(now);
        self.received = self.received.saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        if self.received > self.limits.received {
            return self.stop(Why::TooMuch(TooMuch::Received));
        }
        match quiet(|| self.decrypt(bytes)) {
            Ok(()) => self.go_on(),
            Err(why) => self.stop(why),
        }
    }

    /// The time moved on: sends keys whose moment has come, and ends a step that took too long.
    pub fn tick(&mut self, now: Duration) {
        self.now = self.now.max(now);
        if self.end.is_none() {
            self.go_on();
        }
    }

    /// The server closed the connection.
    pub fn closed(&mut self) {
        if self.end.is_none() {
            self.over();
        }
    }

    /// The person does not want to go on.
    pub fn cancel(&mut self) {
        if self.end.is_none() {
            self.stop(Why::Cancelled);
        }
    }

    /// The bytes that go to the server now.
    pub fn take(&mut self) -> Vec<u8> {
        mem::take(&mut self.out)
    }

    pub fn event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    /// The result, once the connection is over. What [`Session::take`] still has is sent before the connection is closed.
    #[must_use]
    pub fn end(&self) -> Option<&End> {
        self.end.as_ref()
    }

    /// When [`Session::tick`] has something to do at the latest.
    #[must_use]
    pub fn wake(&self) -> Duration {
        let deadline = self.deadline();
        match &self.phase {
            Phase::Desktop(desktop) => desktop.keys.front().map_or(deadline, |(at, _)| deadline.min(*at)),
            Phase::Greeting(_) | Phase::Certificate(_) | Phase::SigningIn(..) | Phase::Settings(_) | Phase::Over => deadline,
        }
    }

    fn deadline(&self) -> Duration {
        let Phase::Desktop(desktop) = &self.phase else { return self.limits.sign_in };
        let limit = match desktop.step {
            Step::Opening => self.limits.desktop,
            Step::Settling => self.limits.settle,
            Step::Trying(_) | Step::Opened => self.limits.start,
            Step::Asking => self.limits.consent,
            // a new password is set in a moment, and a slow server gets the time of a start for it
            Step::Started => self.limits.start,
            Step::Running => match &self.goal {
                Goal::Run(job) => Duration::from_secs(u64::from(job.seconds())) + AFTER_LINE,
                Goal::Look => Duration::ZERO,
            },
            Step::Leaving => self.limits.leave,
        };
        desktop.since.saturating_add(limit)
    }

    fn at(&self) -> At {
        match &self.phase {
            Phase::Greeting(_) => At::Greeting,
            Phase::Certificate(_) => At::Certificate,
            Phase::SigningIn(..) | Phase::Settings(_) | Phase::Over => At::SigningIn,
            Phase::Desktop(desktop) => match desktop.step {
                Step::Opening | Step::Settling => At::Desktop,
                Step::Trying(_) | Step::Opened => At::Starting,
                Step::Asking => At::Consent,
                Step::Started | Step::Running => At::Running,
                Step::Leaving => At::Leaving,
            },
        }
    }

    fn stop(&mut self, why: Why) {
        let at = self.at();
        let picture = match &self.phase {
            Phase::Desktop(desktop) => Some(Picture { width: desktop.image.width(), height: desktop.image.height(), rgbx: desktop.image.data().to_vec() }),
            Phase::Greeting(_) | Phase::Certificate(_) | Phase::SigningIn(..) | Phase::Settings(_) | Phase::Over => None,
        };
        self.finish(End::Stopped(Stop { at, why, picture }));
    }

    fn finish(&mut self, end: End) {
        if let Some((tls, _)) = &mut self.tls {
            tls.send_close_notify();
        }
        self.flush();
        self.phase = Phase::Over;
        self.plain = Vec::new();
        self.end = Some(end);
    }

    /// The connection is closed. That is the good end when the script has said its last word.
    fn over(&mut self) {
        let result = match &mut self.phase {
            Phase::Desktop(desktop) => desktop.result.take(),
            Phase::Greeting(_) | Phase::Certificate(_) | Phase::SigningIn(..) | Phase::Settings(_) | Phase::Over => None,
        };
        match result {
            Some(Ok(code)) => self.finish(End::Ran(code)),
            Some(Err(why)) => self.stop(why),
            None => self.stop(Why::Closed),
        }
    }

    /// Takes the TLS off what came, once there is one.
    fn decrypt(&mut self, bytes: &[u8]) -> Result<(), Why> {
        let Some((tls, witness)) = &mut self.tls else {
            self.plain.extend_from_slice(bytes);
            return Ok(());
        };
        let mut rest = bytes;
        while !rest.is_empty() {
            let before = rest.len();
            tls.read_tls(&mut rest).map_err(|_| Why::Tls)?;
            let state = match tls.process_new_packets() {
                Ok(state) => state,
                Err(error) => {
                    return Err(match (error, witness.seen(), self.good) {
                        (_, Some(seen), Good::This(wanted)) if seen.hash() != wanted => Why::OtherCertificate(seen),
                        (rustls::Error::InvalidCertificate(_), _, _) => Why::BadCertificate,
                        (_, _, _) => Why::Tls,
                    });
                }
            };
            let count = state.plaintext_bytes_to_read();
            if count > 0 {
                let start = self.plain.len();
                self.plain.resize(start + count, 0);
                let place = self.plain.get_mut(start..).ok_or(Why::Tls)?;
                tls.reader().read_exact(place).map_err(|_| Why::Tls)?;
            }
            if rest.len() == before && count == 0 {
                return Err(Why::Tls);
            }
        }
        Ok(())
    }

    /// Moves what TLS wants to send into `out`.
    fn flush(&mut self) {
        if let Some((tls, _)) = &mut self.tls {
            while tls.wants_write() {
                match tls.write_tls(&mut self.out) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        }
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), Why> {
        if bytes.is_empty() {
            return Ok(());
        }
        match &mut self.tls {
            Some((tls, _)) => tls.writer().write_all(bytes).map_err(|_| Why::Tls)?,
            None => self.out.extend_from_slice(bytes),
        }
        self.flush();
        if self.out.len() > self.limits.waiting {
            return Err(Why::TooMuch(TooMuch::Waiting));
        }
        Ok(())
    }

    /// The next whole message, when it is there. `hint` knows the kind that is awaited, and other kinds are dropped.
    fn message(&mut self, hint: &dyn PduHint) -> Result<Option<Vec<u8>>, Why> {
        loop {
            let Some((wanted, size)) = hint.find_size(&self.plain).map_err(|_| Why::Damaged("length"))? else {
                return if self.plain.len() > self.limits.sign_in_message { Err(Why::TooMuch(TooMuch::Message)) } else { Ok(None) };
            };
            if size == 0 {
                return Err(Why::Damaged("length"));
            }
            if size > self.limits.sign_in_message {
                return Err(Why::TooMuch(TooMuch::Message));
            }
            if self.plain.len() < size {
                return Ok(None);
            }
            let message: Vec<u8> = self.plain.drain(..size).collect();
            if wanted {
                return Ok(Some(message));
            }
        }
    }

    /// Does everything that can be done with the bytes and the time there are.
    fn go_on(&mut self) {
        let result = quiet(|| {
            loop {
                match self.advance()? {
                    Next::Again if self.end.is_none() => {}
                    Next::Again | Next::Wait => return Ok(()),
                }
            }
        });
        if let Err(why) = result {
            return self.stop(why);
        }
        self.flush();
        if self.end.is_none() && self.now >= self.deadline() {
            self.late();
        }
    }

    /// The time for a step is over.
    fn late(&mut self) {
        let step = match &self.phase {
            Phase::Desktop(desktop) => desktop.step,
            Phase::Greeting(_) | Phase::Certificate(_) | Phase::SigningIn(..) | Phase::Settings(_) | Phase::Over => return self.stop(Why::NoAnswer),
        };
        match step {
            Step::Opening => {
                let taken = self.folder().map_or(Taken::NotYet, |folder| folder.taken());
                self.stop(if taken == Taken::NotYet { Why::NoFolder } else { Why::NoAnswer });
            }
            Step::Settling => self.try_to_start(0),
            Step::Trying(number) => self.try_to_start(number + 1),
            Step::Opened | Step::Asking | Step::Started | Step::Running => self.stop(Why::NoAnswer),
            // the script is over, and the server only takes long to sign the session out
            Step::Leaving => self.over(),
        }
    }

    fn try_to_start(&mut self, number: usize) {
        let Some(way) = TRIES.get(number).copied() else { return self.stop(Why::NotStarted) };
        let keys = match way {
            Way::RunBox => keys::run_box(&typed_line()),
            Way::Console => keys::console(&typed_line()),
        };
        self.events.push_back(Event::Trying(way));
        self.step(Step::Trying(number), keys);
        self.go_on();
    }

    /// Begins the next step of the script, and lays out the keys that belong to it.
    fn step(&mut self, step: Step, keys: Vec<Press>) {
        let now = self.now;
        if let Phase::Desktop(desktop) = &mut self.phase {
            desktop.step = step;
            desktop.since = now;
            let mut at = now;
            desktop.keys = keys
                .into_iter()
                .map(|press| {
                    at = at.saturating_add(press.after);
                    (at, press.keys)
                })
                .collect();
            // the time of a try begins when the last key is pressed
            if matches!(step, Step::Trying(_) | Step::Asking) {
                desktop.since = at;
            }
        }
    }

    fn folder(&mut self) -> Option<&mut Folder> {
        match &mut self.phase {
            Phase::Desktop(desktop) => desktop.stage.get_svc_processor_mut::<Rdpdr>()?.downcast_backend_mut::<Folder>(),
            Phase::Greeting(_) | Phase::Certificate(_) | Phase::SigningIn(..) | Phase::Settings(_) | Phase::Over => None,
        }
    }

    fn advance(&mut self) -> Result<Next, Why> {
        match mem::replace(&mut self.phase, Phase::Over) {
            Phase::Greeting(connector) => self.greet(connector),
            Phase::Certificate(connector) => self.shake(connector),
            Phase::SigningIn(connector, sequence) => self.sign_in(connector, sequence),
            Phase::Settings(connector) => self.agree(connector),
            Phase::Desktop(desktop) => {
                self.phase = Phase::Desktop(desktop);
                self.work()
            }
            Phase::Over => Ok(Next::Wait),
        }
    }

    /// The first message goes out and its answer comes: which way to sign in the server takes.
    fn greet(&mut self, mut connector: Box<ClientConnector>) -> Result<Next, Why> {
        let mut buffer = WriteBuf::new();
        if connector.should_perform_security_upgrade() {
            // the client speaks first in TLS: bytes that are here already are none of the server's
            if !self.plain.is_empty() {
                self.phase = Phase::Greeting(connector);
                return Err(Why::Damaged("greeting"));
            }
            let host = self.host.clone();
            let Some(tls) = tls::connection(&host, self.good) else {
                self.phase = Phase::Greeting(connector);
                return Err(Why::Host);
            };
            self.tls = Some(tls);
            connector.mark_security_upgrade_as_done();
            self.phase = Phase::Certificate(connector);
            self.flush();
            return Ok(Next::Again);
        }
        let (next, sent) = match connector.next_pdu_hint() {
            None => (Next::Again, connector.step_no_input(&mut buffer)),
            Some(hint) => match self.message(hint) {
                Ok(Some(message)) => (Next::Again, connector.step(&message, None, &mut buffer)),
                Ok(None) => (Next::Wait, Ok(ironrdp_connector::Written::Nothing)),
                Err(why) => {
                    self.phase = Phase::Greeting(connector);
                    return Err(why);
                }
            },
        };
        // the phase stays the same when a step fails, so that the end says where it was
        self.phase = Phase::Greeting(connector);
        sent.map_err(|error| why(&error))?;
        self.send(buffer.filled())?;
        Ok(next)
    }

    /// The TLS handshake. After it the certificate is known, and the server has shown that it holds the key.
    fn shake(&mut self, connector: Box<ClientConnector>) -> Result<Next, Why> {
        self.phase = Phase::Certificate(connector);
        self.flush();
        let Some((tls, witness)) = &self.tls else { return Err(Why::Tls) };
        if tls.is_handshaking() {
            return Ok(Next::Wait);
        }
        let certificate = witness.seen().ok_or(Why::BadCertificate)?;
        let exchange = tls::exchange(tls);
        match &self.goal {
            Goal::Look => {
                self.finish(End::Looked(Look { certificate, exchange }));
                return Ok(Next::Wait);
            }
            Goal::Run(_) => {}
        }
        let Phase::Certificate(connector) = mem::replace(&mut self.phase, Phase::Over) else { return Err(Why::Tls) };
        // The library takes the way of the server only when it is one that we offered, and we offered the two with a proof.
        if !connector.should_perform_credssp() {
            return Err(Why::NoNetworkSignIn);
        }
        let begun = CredsspSequence::init_for_connector(&connector, ServerName::new(self.host.as_str()), certificate.public_key().to_vec(), CredsspAuth::Ntlm);
        let (mut sequence, first) = begun.map_err(|error| why(&error))?;
        let sent = self.answer(&mut sequence, first);
        self.phase = Phase::SigningIn(connector, Box::new(sequence));
        sent?;
        Ok(Next::Again)
    }

    /// One message of the sign-in: what the server said goes in, our answer goes out.
    fn answer(&mut self, sequence: &mut CredsspSequence, request: TsRequest) -> Result<(), Why> {
        let state = {
            let mut work = sequence.process_ts_request(request);
            match work.start() {
                GeneratorState::Completed(state) => state.map_err(|error| why(&ConnectorError::new("sign-in", ConnectorErrorKind::Credssp(error))))?,
                // this would be a question to a server of a domain; the way we chose needs none
                GeneratorState::Suspended(_) => return Err(Why::OtherSignIn),
            }
        };
        let mut buffer = WriteBuf::new();
        sequence.handle_process_result(state, &mut buffer).map_err(|error| why(&error))?;
        self.send(buffer.filled())
    }

    fn sign_in(&mut self, connector: Box<ClientConnector>, mut sequence: Box<CredsspSequence>) -> Result<Next, Why> {
        let result = self.sign_in_step(&mut sequence);
        match result {
            Ok(SignIn::Over) => {
                let mut connector = connector;
                if let Err(error) = connector.complete_credssp(*sequence) {
                    self.phase = Phase::Settings(connector);
                    return Err(why(&error));
                }
                let exchange = self.tls.as_ref().map(|(tls, _)| tls::exchange(tls)).ok_or(Why::Tls)?;
                self.events.push_back(Event::SignedIn(exchange));
                self.phase = Phase::Settings(connector);
                Ok(Next::Again)
            }
            Ok(SignIn::Next(next)) => {
                self.phase = Phase::SigningIn(connector, sequence);
                Ok(next)
            }
            Err(why) => {
                self.phase = Phase::SigningIn(connector, sequence);
                Err(why)
            }
        }
    }

    fn sign_in_step(&mut self, sequence: &mut CredsspSequence) -> Result<SignIn, Why> {
        let Some(hint) = sequence.next_pdu_hint() else { return Ok(SignIn::Over) };
        let Some(message) = self.message(hint)? else { return Ok(SignIn::Next(Next::Wait)) };
        match sequence.decode_server_message(&message).map_err(|error| why(&error))? {
            // a server from before March 2018 proves its key in a way that somebody on the way can use
            Some(request) if request.version < 5 && request.error_code.is_none() => Err(Why::OldSignIn),
            Some(request) => self.answer(sequence, request).map(|()| SignIn::Next(Next::Again)),
            None => Ok(SignIn::Over),
        }
    }

    /// The settings of the connection: channels, picture, licence.
    fn agree(&mut self, mut connector: Box<ClientConnector>) -> Result<Next, Why> {
        let result = self.agree_step(&mut connector);
        let outcome = connector.state.take_outcome();
        self.phase = Phase::Settings(connector);
        let next = result?;
        match outcome {
            None => Ok(next),
            Some(ConnectionOutcome::Redirected(_)) => Err(Why::Redirected),
            Some(ConnectionOutcome::Connected(connected)) => {
                self.has_room(connected.desktop_size)?;
                if !connected.input_flags.contains(InputFlags::UNICODE) || !connected.input_flags.intersects(InputFlags::FASTPATH_INPUT | InputFlags::FASTPATH_INPUT_2) {
                    return Err(Why::NoKeys);
                }
                let mut stage = ActiveStageBuilder {
                    static_channels: connected.static_channels,
                    user_channel_id: connected.user_channel_id,
                    io_channel_id: connected.io_channel_id,
                    message_channel_id: connected.message_channel_id,
                    share_id: connected.share_id,
                    compression_type: connected.compression_type,
                    enable_server_pointer: connected.enable_server_pointer,
                    pointer_software_rendering: connected.pointer_software_rendering,
                }
                .build();
                stage.set_enable_server_pointer(false);
                self.phase = Phase::Desktop(Box::new(Desktop {
                    stage,
                    image: picture(connected.desktop_size),
                    factory: connected.activation_factory,
                    restart: None,
                    restarts: 0,
                    parts: 0,
                    reader: Reader::default(),
                    step: Step::Opening,
                    since: self.now,
                    keys: VecDeque::new(),
                    result: None,
                    consented: false,
                }));
                Ok(Next::Again)
            }
        }
    }

    fn agree_step(&mut self, connector: &mut ClientConnector) -> Result<Next, Why> {
        let mut buffer = WriteBuf::new();
        for _ in 0..MOST_OWN_STEPS {
            buffer.clear();
            if connector.should_perform_multitransport() {
                // the server offers a second connection over UDP; one is enough
                connector.skip_multitransport(&mut buffer).map_err(|error| why(&error))?;
                self.send(buffer.filled())?;
                continue;
            }
            let Some(hint) = connector.next_pdu_hint() else {
                let written = connector.step_no_input(&mut buffer).map_err(|error| why(&error))?;
                self.send(buffer.filled())?;
                if written.is_nothing() {
                    return Ok(Next::Again);
                }
                continue;
            };
            let Some(message) = self.message(hint)? else { return Ok(Next::Wait) };
            connector.step(&message, None, &mut buffer).map_err(|error| why(&error))?;
            self.send(buffer.filled())?;
            return Ok(Next::Again);
        }
        Err(Why::Damaged("settings"))
    }

    fn has_room(&self, size: DesktopSize) -> Result<(), Why> {
        if size.width == 0 || size.height == 0 {
            return Err(Why::Damaged("picture"));
        }
        if size.width > self.limits.width || size.height > self.limits.height {
            return Err(Why::TooMuch(TooMuch::Picture { width: size.width, height: size.height }));
        }
        Ok(())
    }

    /// The desktop is there: one message of the server, then what the script said, then the keys whose time has come.
    fn work(&mut self) -> Result<Next, Why> {
        let next = self.one_message()?;
        if self.end.is_some() {
            return Ok(Next::Wait);
        }
        self.watch_folder()?;
        self.press()?;
        Ok(next)
    }

    fn one_message(&mut self) -> Result<Next, Why> {
        let is_restart = match &self.phase {
            Phase::Desktop(desktop) => desktop.restart.is_some(),
            Phase::Greeting(_) | Phase::Certificate(_) | Phase::SigningIn(..) | Phase::Settings(_) | Phase::Over => return Ok(Next::Wait),
        };
        if is_restart {
            return self.restart_step();
        }
        let Some(info) = ironrdp_pdu::find_size(&self.plain).map_err(|_| Why::Damaged("length"))? else { return Ok(Next::Wait) };
        if info.length == 0 {
            return Err(Why::Damaged("length"));
        }
        if self.plain.len() < info.length {
            return Ok(Next::Wait);
        }
        let message: Vec<u8> = self.plain.drain(..info.length).collect();
        let outputs = self.process(info.action, &message)?;
        self.take_outputs(outputs)?;
        Ok(Next::Again)
    }

    fn process(&mut self, action: Action, message: &[u8]) -> Result<Vec<ActiveStageOutput>, Why> {
        let most = self.limits.picture_parts;
        match &mut self.phase {
            Phase::Desktop(desktop) => {
                let Desktop { stage, image, parts, .. } = &mut **desktop;
                if action == Action::FastPath {
                    *parts = parts_after(*parts, message);
                    if *parts > most {
                        return Err(Why::TooMuch(TooMuch::Message));
                    }
                }
                stage.process(image, action, message, None).map_err(|_| Why::Damaged("session"))
            }
            Phase::Greeting(_) | Phase::Certificate(_) | Phase::SigningIn(..) | Phase::Settings(_) | Phase::Over => Ok(Vec::new()),
        }
    }

    fn take_outputs(&mut self, outputs: Vec<ActiveStageOutput>) -> Result<(), Why> {
        for output in outputs {
            match output {
                ActiveStageOutput::ResponseFrame(frame) => self.send(&frame)?,
                ActiveStageOutput::Terminate(_) => {
                    self.over();
                    return Ok(());
                }
                ActiveStageOutput::DeactivateAll => self.restart()?,
                ActiveStageOutput::ServerRedirection(_) => return Err(Why::Redirected),
                // The picture is in `image` already; the rest is for a client with a window, a loudspeaker or a second connection.
                ActiveStageOutput::GraphicsUpdate(_)
                | ActiveStageOutput::PointerDefault
                | ActiveStageOutput::PointerHidden
                | ActiveStageOutput::PointerPosition { .. }
                | ActiveStageOutput::PointerBitmap(_)
                | ActiveStageOutput::MonitorLayout(_)
                | ActiveStageOutput::WindowingOrders(_)
                | ActiveStageOutput::WindowSurfaceUpdates(_)
                | ActiveStageOutput::SaveSessionInfo { .. }
                | ActiveStageOutput::SessionId(_)
                | ActiveStageOutput::MultitransportRequest(_)
                | ActiveStageOutput::AutoDetect(_)
                | ActiveStageOutput::AutoReconnectCookie(_)
                | ActiveStageOutput::LogonErrors(_)
                | ActiveStageOutput::AutoReconnectFailed
                | ActiveStageOutput::KeyboardIndicators(_)
                | ActiveStageOutput::KeyboardImeStatus(_)
                | ActiveStageOutput::PlaySound(_)
                | ActiveStageOutput::ServerStatus(_) => {}
            }
        }
        Ok(())
    }

    /// The server begins the picture anew, for example between the login screen and the desktop.
    fn restart(&mut self) -> Result<(), Why> {
        let most = self.limits.restarts;
        if let Phase::Desktop(desktop) = &mut self.phase {
            desktop.restarts = desktop.restarts.saturating_add(1);
            if desktop.restarts > most {
                return Err(Why::TooMuch(TooMuch::Restarts));
            }
            desktop.restart = Some(desktop.factory.create());
        }
        Ok(())
    }

    fn restart_step(&mut self) -> Result<Next, Why> {
        let Phase::Desktop(desktop) = &mut self.phase else { return Ok(Next::Wait) };
        let Some(mut sequence) = desktop.restart.take() else { return Ok(Next::Again) };
        if let ConnectionActivationState::Finalized { desktop_size, share_id, static_channel_chunk_size, .. } = sequence.connection_activation_state() {
            let taken = desktop.stage.reactivate(sequence.io_channel_id(), sequence.user_channel_id(), share_id, false, false, static_channel_chunk_size);
            if !taken {
                return Err(Why::Damaged("session"));
            }
            self.has_room(desktop_size)?;
            if let Phase::Desktop(desktop) = &mut self.phase {
                desktop.image = picture(desktop_size);
            }
            return Ok(Next::Again);
        }
        let mut buffer = WriteBuf::new();
        let (next, result) = match sequence.next_pdu_hint() {
            None => (Next::Again, sequence.step_no_input(&mut buffer).map(|_| ()).map_err(|error| why(&error))),
            Some(hint) => match self.message(hint)? {
                None => (Next::Wait, Ok(())),
                Some(message) => (Next::Again, sequence.step(&message, None, &mut buffer).map(|_| ()).map_err(|error| why(&error))),
            },
        };
        result?;
        if matches!(sequence.connection_activation_state(), ConnectionActivationState::Redirected { .. }) {
            return Err(Why::Redirected);
        }
        if let Phase::Desktop(desktop) = &mut self.phase {
            desktop.restart = Some(sequence);
        }
        self.send(buffer.filled())?;
        Ok(next)
    }

    /// Looks into the folder: was the script read, and what did it say?
    fn watch_folder(&mut self) -> Result<(), Why> {
        let Some(folder) = self.folder() else { return Ok(()) };
        let (taken, reads, too_much) = (folder.taken(), folder.script_reads(), folder.is_too_much());
        let step = match &self.phase {
            Phase::Desktop(desktop) => desktop.step,
            Phase::Greeting(_) | Phase::Certificate(_) | Phase::SigningIn(..) | Phase::Settings(_) | Phase::Over => return Ok(()),
        };
        if too_much {
            return Err(Why::TooMuch(TooMuch::Answer));
        }
        match (step, taken) {
            (Step::Leaving, _) => return Ok(()),
            (_, Taken::Refused) => return Err(Why::NoFolder),
            (Step::Opening, Taken::Yes) => {
                self.events.push_back(Event::Desktop);
                self.step(Step::Settling, Vec::new());
            }
            (Step::Opening, Taken::NotYet) | (Step::Settling | Step::Opened | Step::Asking | Step::Started | Step::Running, _) => {}
            (Step::Trying(_), _) if reads > 0 => self.step(Step::Opened, Vec::new()),
            (Step::Trying(_), _) => {}
        }
        while let Some(said) = self.said() {
            self.hear(said)?;
        }
        Ok(())
    }

    fn said(&mut self) -> Option<Said> {
        let Phase::Desktop(desktop) = &mut self.phase else { return None };
        if desktop.step == Step::Leaving {
            return None;
        }
        let Desktop { stage, reader, .. } = &mut **desktop;
        let folder = stage.get_svc_processor_mut::<Rdpdr>()?.downcast_backend_mut::<Folder>()?;
        reader.next(folder.answer())
    }

    /// One line of the script.
    fn hear(&mut self, said: Said) -> Result<(), Why> {
        match said {
            Said::Started => {
                self.events.push_back(Event::Started);
                self.step(Step::Started, Vec::new());
            }
            Said::Asking => {
                let Phase::Desktop(desktop) = &mut self.phase else { return Ok(()) };
                if mem::replace(&mut desktop.consented, true) {
                    return Err(Why::ScriptFailed);
                }
                self.events.push_back(Event::Asking);
                self.step(Step::Asking, keys::consent());
            }
            Said::Refused => self.leave(Err(Why::ConsentRefused)),
            Said::NotAdmin => self.leave(Err(Why::NotAdministrator)),
            Said::NewPasswordDone | Said::NewPasswordRefused => {
                let Goal::Run(job) = &self.goal else { return Ok(()) };
                if !job.has_new_password() {
                    return Err(Why::ScriptFailed);
                }
                // the server has read the password: it goes out of the file, where another program of the session could read it
                let without = job.file(false);
                if let Some(folder) = self.folder() {
                    folder.exchange_script(without);
                }
                self.events.push_back(Event::NewPassword(if said == Said::NewPasswordDone { NewPassword::Done } else { NewPassword::Refused }));
            }
            Said::Running => {
                self.events.push_back(Event::Running);
                self.step(Step::Running, Vec::new());
            }
            Said::Text(text) => self.events.push_back(Event::Said(text)),
            Said::End(code) => self.leave(Ok(code)),
            Said::Late => self.leave(Err(Why::Late)),
            Said::Broken => self.leave(Err(Why::ScriptFailed)),
            Said::Unknown => {}
        }
        Ok(())
    }

    /// The script has said its last word: the server gets a moment to sign the session out.
    fn leave(&mut self, result: Result<i32, Why>) {
        if let Phase::Desktop(desktop) = &mut self.phase {
            desktop.result = Some(result);
        }
        self.step(Step::Leaving, Vec::new());
    }

    /// Sends the keys whose time has come.
    fn press(&mut self) -> Result<(), Why> {
        let now = self.now;
        loop {
            let Phase::Desktop(desktop) = &mut self.phase else { return Ok(()) };
            // while the picture starts anew the server takes no keys
            if desktop.restart.is_some() || desktop.keys.front().is_none_or(|(at, _)| *at > now) {
                return Ok(());
            }
            let Some((_, keys)) = desktop.keys.pop_front() else { return Ok(()) };
            let Desktop { stage, image, .. } = &mut **desktop;
            let outputs = stage.process_fastpath_input(image, &keys).map_err(|_| Why::Damaged("keys"))?;
            self.take_outputs(outputs)?;
        }
    }
}

/// How far the sign-in is.
enum SignIn {
    Next(Next),
    Over,
}

/// A change of the picture can come in many parts. The library puts them together and has no limit for them, so they are counted here: `before` bytes wait,
/// `message` comes, and the result is what waits then.
fn parts_after(before: usize, message: &[u8]) -> usize {
    let mut waiting = before;
    let mut rest = ReadCursor::new(message);
    if FastPathHeader::decode(&mut rest).is_err() {
        return waiting;
    }
    while !rest.is_empty() {
        // what cannot be read here is refused by the library, which reads it in the same way
        let Ok(update) = FastPathUpdatePdu::decode(&mut rest) else { return waiting };
        waiting = match update.fragmentation {
            Fragmentation::Single | Fragmentation::Last => 0,
            Fragmentation::First => update.data.len(),
            Fragmentation::Next => waiting.saturating_add(update.data.len()),
        };
    }
    waiting
}

fn picture(size: DesktopSize) -> DecodedImage {
    DecodedImage::new(PixelFormat::RgbX32, size.width, size.height)
}

#[cfg(test)]
#[path = "session_test.rs"]
mod session_test;
