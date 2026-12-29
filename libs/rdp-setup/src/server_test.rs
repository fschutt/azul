//! A remote desktop server for the tests. It lives in the memory of the test: bytes go in, bytes come out. The handshake, the sign-in and the drive channel are
//! the server half of the same protocol library. What Windows does with the keys and with the folder is played here step by step ([`Act`]), so a test can also
//! make it a bad server.

use std::{
    collections::VecDeque,
    io::{Read, Write},
    mem,
    net::TcpListener,
    sync::Arc,
    thread,
    time::Duration,
};

use azlin_tls::run_ca::RunCa;
use ironrdp_acceptor::{credssp::CredsspSequence, Acceptor};
use ironrdp_connector::{
    sspi::{credssp::EarlyUserAuthResult, generator::GeneratorState, AuthIdentity, Username},
    DesktopSize, Sequence as _, ServerName,
};
use ironrdp_core::{decode, encode_vec, Encode, WriteBuf};
use ironrdp_pdu::{
    input::fast_path::{FastPathInput, FastPathInputEvent, KeyboardFlags},
    mcs::{DisconnectProviderUltimatum, DisconnectReason, McsMessage, SendDataIndication},
    nego::SecurityProtocol,
    rdp::{
        capability_sets::{self as sets, CapabilitySet, InputFlags},
        headers::{ServerDeactivateAll, ShareControlHeader, ShareControlPdu},
    },
    x224::X224,
    Action, PduHint, PduResult,
};
use ironrdp_rdpdr::{
    pdu::efs::{
        ClientDriveLockControlResponse, ClientDriveNotifyChangeDirectoryResponse, ClientDriveQueryDirectoryResponse, ClientDriveQueryInformationResponse,
        ClientDriveQuerySecurityResponse, ClientDriveQueryVolumeInformationResponse, ClientDriveSetInformationResponse, ClientDriveSetSecurityResponse, CreateDisposition,
        CreateOptions, DesiredAccess, DeviceAnnounceHeader, DeviceCloseResponse, DeviceControlResponse, DeviceCreateResponse, DeviceFlushBuffersResponse, DeviceIoResponse,
        DeviceReadResponse, DeviceWriteResponse, FileInformationClass, NtStatus,
    },
    server::{RdpdrServer, RdpdrServerBackend},
};
use ironrdp_svc::{server_encode_svc_messages, StaticChannelSet, SvcMessage, SvcProcessor};
use rustls::{ServerConfig, ServerConnection};

use crate::{
    folder::DEVICE,
    net::Server,
    script::typed_line,
    tls::{self, Certificate, Good},
};

pub(crate) const HOST: &str = "server.example";
pub(crate) const USER: &str = "Administrator";
pub(crate) const PASSWORD: &str = "correct horse 7!";

/// The answer to one request to the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Done {
    pub(crate) status: NtStatus,
    /// The number of the file that was opened.
    pub(crate) file: u32,
    /// The bytes that were read.
    pub(crate) data: Vec<u8>,
}

/// Takes the answers of the folder.
#[derive(Debug, Default)]
pub(crate) struct Wire {
    pub(crate) done: Vec<Done>,
    pub(crate) names: Vec<String>,
    refuses: bool,
}

ironrdp_core::impl_as_any!(Wire);

impl Wire {
    fn say(&mut self, answer: &DeviceIoResponse) -> PduResult<()> {
        self.done.push(Done { status: answer.io_status, file: 0, data: Vec::new() });
        Ok(())
    }
}

impl RdpdrServerBackend for Wire {
    fn on_device_announce(&mut self, devices: &[DeviceAnnounceHeader]) -> Vec<(u32, bool)> {
        devices.iter().map(|device| (device.device_id(), !self.refuses)).collect()
    }

    fn on_device_remove(&mut self, _device_ids: &[u32]) {}

    fn on_client_name(&mut self, computer_name: &str) {
        self.names.push(computer_name.to_string());
    }

    fn on_create_complete(&mut self, answer: &DeviceCreateResponse) -> PduResult<()> {
        self.done.push(Done { status: answer.device_io_reply.io_status, file: answer.file_id, data: Vec::new() });
        Ok(())
    }

    fn on_read_complete(&mut self, answer: &DeviceReadResponse) -> PduResult<()> {
        self.done.push(Done { status: answer.device_io_reply.io_status, file: 0, data: answer.read_data.clone() });
        Ok(())
    }

    fn on_close_complete(&mut self, answer: &DeviceCloseResponse) -> PduResult<()> {
        self.say(&answer.device_io_response)
    }

    fn on_write_complete(&mut self, answer: &DeviceWriteResponse) -> PduResult<()> {
        self.say(&answer.device_io_reply)
    }

    fn on_flush_buffers_complete(&mut self, answer: &DeviceFlushBuffersResponse) -> PduResult<()> {
        self.say(&answer.device_io_response)
    }

    fn on_device_control_complete(&mut self, answer: &DeviceControlResponse) -> PduResult<()> {
        self.say(&answer.device_io_reply)
    }

    fn on_query_information_complete(&mut self, answer: &ClientDriveQueryInformationResponse) -> PduResult<()> {
        self.say(&answer.device_io_response)
    }

    fn on_set_information_complete(&mut self, answer: &ClientDriveSetInformationResponse) -> PduResult<()> {
        self.say(answer.device_io_reply())
    }

    fn on_query_directory_complete(&mut self, answer: &ClientDriveQueryDirectoryResponse) -> PduResult<()> {
        if let Some(FileInformationClass::Names(entry)) = &answer.buffer {
            self.names.push(entry.file_name.clone());
        }
        self.say(&answer.device_io_reply)
    }

    fn on_notify_change_directory_complete(&mut self, answer: &ClientDriveNotifyChangeDirectoryResponse) -> PduResult<()> {
        self.say(&answer.device_io_reply)
    }

    fn on_query_volume_information_complete(&mut self, answer: &ClientDriveQueryVolumeInformationResponse) -> PduResult<()> {
        self.say(&answer.device_io_reply)
    }

    fn on_lock_control_complete(&mut self, answer: &ClientDriveLockControlResponse) -> PduResult<()> {
        self.say(&answer.device_io_reply)
    }

    fn on_query_security_complete(&mut self, answer: &ClientDriveQuerySecurityResponse) -> PduResult<()> {
        self.say(&answer.device_io_response)
    }

    fn on_set_security_complete(&mut self, answer: &ClientDriveSetSecurityResponse) -> PduResult<()> {
        self.say(&answer.device_io_response)
    }
}

/// How a file is opened. The three wishes are what PowerShell asks for, as Windows passes them on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wish {
    Read,
    Append,
    /// As a program does it that wants to replace the file.
    Overwrite,
}

impl Wish {
    pub(crate) fn parts(self) -> (DesiredAccess, CreateDisposition, CreateOptions) {
        let (attributes, file) = (DesiredAccess::FILE_READ_ATTRIBUTES | DesiredAccess::SYNCHRONIZE | DesiredAccess::READ_CONTROL, CreateOptions::FILE_NON_DIRECTORY_FILE);
        let write = attributes.clone() | DesiredAccess::FILE_WRITE_DATA_OR_FILE_ADD_FILE | DesiredAccess::FILE_APPEND_DATA_OR_FILE_ADD_SUBDIRECTORY | DesiredAccess::FILE_WRITE_EA | DesiredAccess::FILE_WRITE_ATTRIBUTES;
        match self {
            Wish::Read => (attributes | DesiredAccess::FILE_READ_DATA_OR_FILE_LIST_DIRECTORY | DesiredAccess::FILE_READ_EA, CreateDisposition::FILE_OPEN, file),
            Wish::Append => (write, CreateDisposition::FILE_OPEN_IF, file),
            Wish::Overwrite => (write, CreateDisposition::FILE_OVERWRITE_IF, file),
        }
    }
}

/// One thing that happens on the server after the line was entered there.
#[derive(Clone, Debug)]
pub(crate) enum Act {
    Open(&'static str, Wish),
    /// Reads from the file that was opened last.
    Read { length: u32, offset: u64 },
    Write { data: Vec<u8>, offset: u64 },
    Close,
    /// Waits until somebody presses "Left" and "Enter", as the question for the rights does.
    AwaitYes,
    /// So many reads at once, without a wait for their answers.
    ManyReads(usize),
    /// Bytes that go to the client as they are, inside the encryption.
    Raw(Vec<u8>),
    /// The same bytes again and again.
    Flood(Vec<u8>),
    /// The server ends the session.
    SignOut,
}

/// The acts of a PowerShell that reads the script and then writes these lines, each in one piece.
pub(crate) fn script(lines: &[&str]) -> Vec<Act> {
    let mut acts = read_script();
    acts.extend(say(lines));
    acts
}

pub(crate) fn read_script() -> Vec<Act> {
    vec![Act::Open("\\azci.ps1", Wish::Read), Act::Read { length: 65536, offset: 0 }, Act::Close]
}

pub(crate) fn say(lines: &[&str]) -> Vec<Act> {
    let mut acts = vec![Act::Open("\\answer", Wish::Append)];
    // `u64::MAX` is "at the end of the file"
    acts.extend(lines.iter().map(|line| Act::Write { data: format!("{line}\n").into_bytes(), offset: u64::MAX }));
    acts.push(Act::Close);
    acts
}

/// Where the server stops to speak.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Silent {
    Never,
    AtOnce,
    InTls,
    InSignIn,
    /// It shows a desktop and never asks for the folder.
    AtDesktop,
}

/// What is on its screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Screen {
    /// Windows+R opens "Run".
    Desktop,
    /// The menu of a server without a desktop: `15` leaves it to PowerShell.
    Menu,
    /// Keys do not lead anywhere, for example because a notice of the company covers the desktop.
    Notice,
}

#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub(crate) offers: SecurityProtocol,
    pub(crate) size: (u16, u16),
    /// The picture starts anew with these sizes, one after the other.
    pub(crate) restarts: Vec<(u16, u16)>,
    pub(crate) screen: Screen,
    pub(crate) silent: Silent,
    pub(crate) takes_folder: bool,
    pub(crate) takes_characters: bool,
    /// The sign-in of a Windows from before March 2018.
    pub(crate) is_old: bool,
    /// Somebody stands between: the TLS is his, the sign-in goes on to a server with another key.
    pub(crate) is_between: bool,
    /// The password of its account.
    pub(crate) password: String,
    pub(crate) acts: Vec<Act>,
}

impl Default for Plan {
    fn default() -> Plan {
        Plan {
            offers: SecurityProtocol::HYBRID | SecurityProtocol::HYBRID_EX,
            size: (1024, 768),
            restarts: Vec::new(),
            screen: Screen::Desktop,
            silent: Silent::Never,
            takes_folder: true,
            takes_characters: true,
            is_old: false,
            is_between: false,
            password: PASSWORD.to_string(),
            acts: script(&["AZ-RDP=started", "AZ-RDP=running", "| hello", "AZ-RDP=end 0"]).into_iter().chain([Act::SignOut]).collect(),
        }
    }
}

/// What the keys have done so far.
#[derive(Debug, Default)]
struct Keyboard {
    windows: bool,
    /// The box "Run" is open.
    run: bool,
    /// The menu was left, and PowerShell waits for lines.
    shell: bool,
    line: Vec<u16>,
    left: bool,
    yes: bool,
}

enum Stage {
    Greeting(Box<Acceptor>),
    SignIn(Box<Acceptor>, Box<CredsspSequence<'static>>),
    Settings(Box<Acceptor>),
    Desktop,
    Silent,
    Over,
}

pub(crate) struct Machine {
    plan: Plan,
    config: Arc<ServerConfig>,
    pub(crate) certificate: Certificate,
    stage: Stage,
    tls: Option<ServerConnection>,
    plain: Vec<u8>,
    out: Vec<u8>,
    channels: StaticChannelSet,
    user: u16,
    io: u16,
    acts: VecDeque<Act>,
    asked: usize,
    flood: Vec<u8>,
    keyboard: Keyboard,
    /// How often the line of the script was entered.
    pub(crate) starts: usize,
    /// The bytes of the client that came before the encryption.
    pub(crate) open_bytes: Vec<u8>,
    /// How many bytes came inside the encryption.
    pub(crate) sealed_bytes: usize,
    /// The server has closed the connection.
    pub(crate) is_over: bool,
}

/// Puts the servers behind a real connection of this computer: each takes one connection, one after the other.
pub(crate) fn listen(machines: Vec<Machine>) -> (Server, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = Server { host: "127.0.0.1".to_string(), port: listener.local_addr().unwrap().port() };
    let thread = thread::spawn(move || {
        for mut machine in machines {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            let mut buffer = [0; 16384];
            while let Ok(count @ 1..) = stream.read(&mut buffer) {
                machine.feed(&buffer[..count]);
                if stream.write_all(&machine.take()).is_err() || machine.is_over {
                    break;
                }
            }
        }
    });
    (server, thread)
}

/// The certificate that `config` shows, fetched as a client fetches it.
fn certificate_of(config: &Arc<ServerConfig>) -> Certificate {
    let (mut client, witness) = tls::connection(HOST, Good::Any).unwrap();
    let mut server = ServerConnection::new(Arc::clone(config)).unwrap();
    while client.is_handshaking() || server.is_handshaking() {
        let mut bytes = Vec::new();
        while client.wants_write() {
            client.write_tls(&mut bytes).unwrap();
        }
        let mut rest = bytes.as_slice();
        while !rest.is_empty() {
            server.read_tls(&mut rest).unwrap();
            server.process_new_packets().unwrap();
        }
        let mut bytes = Vec::new();
        while server.wants_write() {
            server.write_tls(&mut bytes).unwrap();
        }
        let mut rest = bytes.as_slice();
        while !rest.is_empty() {
            client.read_tls(&mut rest).unwrap();
            client.process_new_packets().unwrap();
        }
    }
    witness.seen().unwrap()
}

fn capabilities(plan: &Plan) -> Vec<CapabilitySet> {
    let mut input_flags = InputFlags::SCANCODES | InputFlags::FASTPATH_INPUT | InputFlags::FASTPATH_INPUT_2;
    if plan.takes_characters {
        input_flags |= InputFlags::UNICODE;
    }
    vec![
        CapabilitySet::General(sets::General { extra_flags: sets::GeneralExtraFlags::FASTPATH_OUTPUT_SUPPORTED, ..sets::General::default() }),
        CapabilitySet::Bitmap(sets::Bitmap { pref_bits_per_pix: 32, desktop_width: plan.size.0, desktop_height: plan.size.1, desktop_resize_flag: true, drawing_flags: sets::BitmapDrawingFlags::empty() }),
        CapabilitySet::Order(sets::Order::new(sets::OrderFlags::empty(), sets::OrderSupportExFlags::empty(), 2048, 224)),
        CapabilitySet::Pointer(sets::Pointer { color_pointer_cache_size: 25, pointer_cache_size: 25 }),
        CapabilitySet::Input(sets::Input { input_flags, keyboard_layout: 0, keyboard_type: None, keyboard_subtype: 0, keyboard_function_key: 128, keyboard_ime_filename: String::new() }),
        CapabilitySet::VirtualChannel(sets::VirtualChannel { flags: sets::VirtualChannelFlags::NO_COMPRESSION, chunk_size: None }),
    ]
}

impl Machine {
    pub(crate) fn new(plan: Plan) -> Machine {
        Machine::with(plan, RunCa::new("a test", azlin_tls::unix_now(), 3600).unwrap().server(HOST).unwrap())
    }

    /// The same server at the next connection: it shows the same certificate.
    pub(crate) fn again(&self, plan: Plan) -> Machine {
        Machine::with(plan, Arc::clone(&self.config))
    }

    fn with(plan: Plan, config: Arc<ServerConfig>) -> Machine {
        let mut acceptor = Acceptor::new(plan.offers, DesktopSize { width: plan.size.0, height: plan.size.1 }, capabilities(&plan), None);
        acceptor.attach_static_channel(RdpdrServer::new(Box::new(Wire { refuses: !plan.takes_folder, ..Wire::default() })));
        Machine {
            certificate: certificate_of(&config),
            config,
            stage: if plan.silent == Silent::AtOnce { Stage::Silent } else { Stage::Greeting(Box::new(acceptor)) },
            plan,
            tls: None,
            plain: Vec::new(),
            out: Vec::new(),
            channels: StaticChannelSet::new(),
            user: 0,
            io: 0,
            acts: VecDeque::new(),
            asked: 0,
            flood: Vec::new(),
            keyboard: Keyboard::default(),
            starts: 0,
            open_bytes: Vec::new(),
            sealed_bytes: 0,
            is_over: false,
        }
    }

    pub(crate) fn wire(&mut self) -> &mut Wire {
        self.channels.get_by_type_mut::<RdpdrServer>().unwrap().channel_processor_downcast_mut::<RdpdrServer>().unwrap().downcast_backend_mut::<Wire>().unwrap()
    }

    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        if self.tls.is_none() {
            self.open_bytes.extend_from_slice(bytes);
            self.plain.extend_from_slice(bytes);
        } else if !self.decrypt(bytes) {
            self.end();
        }
        while self.step() {}
        self.flush();
    }

    pub(crate) fn take(&mut self) -> Vec<u8> {
        if !self.flood.is_empty() {
            let bytes = self.flood.clone();
            self.send(&bytes);
        }
        self.flush();
        mem::take(&mut self.out)
    }

    fn end(&mut self) {
        self.is_over = true;
        self.stage = Stage::Over;
    }

    fn decrypt(&mut self, bytes: &[u8]) -> bool {
        let Some(tls) = &mut self.tls else { return false };
        let mut rest = bytes;
        while !rest.is_empty() {
            if tls.read_tls(&mut rest).is_err() {
                return false;
            }
            let Ok(state) = tls.process_new_packets() else { return false };
            let mut place = vec![0; state.plaintext_bytes_to_read()];
            tls.reader().read_exact(&mut place).unwrap();
            self.sealed_bytes += place.len();
            self.plain.extend(place);
        }
        true
    }

    fn flush(&mut self) {
        if let Some(tls) = &mut self.tls {
            while tls.wants_write() {
                tls.write_tls(&mut self.out).unwrap();
            }
        }
    }

    fn send(&mut self, bytes: &[u8]) {
        match &mut self.tls {
            Some(tls) => tls.writer().write_all(bytes).unwrap(),
            None => self.out.extend_from_slice(bytes),
        }
        self.flush();
    }

    /// The next whole message of the client.
    fn message(&mut self, hint: &dyn PduHint) -> Option<Vec<u8>> {
        let (_, size) = hint.find_size(&self.plain).unwrap()?;
        (self.plain.len() >= size).then(|| self.plain.drain(..size).collect())
    }

    fn step(&mut self) -> bool {
        match mem::replace(&mut self.stage, Stage::Over) {
            Stage::Greeting(acceptor) if acceptor.reached_security_upgrade().is_some() => self.begin_tls(acceptor),
            Stage::Greeting(acceptor) => self.advance(acceptor, Stage::Greeting),
            Stage::SignIn(acceptor, sequence) => self.sign_in(acceptor, sequence),
            Stage::Settings(acceptor) => self.settings(acceptor),
            Stage::Desktop => {
                self.stage = Stage::Desktop;
                self.desktop()
            }
            Stage::Silent => {
                self.stage = Stage::Silent;
                false
            }
            Stage::Over => false,
        }
    }

    fn advance(&mut self, mut acceptor: Box<Acceptor>, back: fn(Box<Acceptor>) -> Stage) -> bool {
        let message = match acceptor.next_pdu_hint() {
            None => Some(Vec::new()),
            Some(hint) => self.message(hint),
        };
        let Some(message) = message else {
            self.stage = back(acceptor);
            return false;
        };
        let mut buffer = WriteBuf::new();
        let result = acceptor.step(&message, None, &mut buffer);
        self.send(buffer.filled());
        match result {
            Ok(_) => self.stage = back(acceptor),
            Err(_) => self.end(),
        }
        true
    }

    fn begin_tls(&mut self, mut acceptor: Box<Acceptor>) -> bool {
        if self.plan.silent == Silent::InTls {
            self.stage = Stage::Silent;
            return false;
        }
        self.tls = Some(ServerConnection::new(Arc::clone(&self.config)).unwrap());
        acceptor.mark_security_upgrade_as_done();
        if self.plan.silent == Silent::InSignIn {
            self.stage = Stage::Silent;
            return false;
        }
        let key = if self.plan.is_between { Machine::new(Plan::default()).certificate } else { self.certificate.clone() };
        // the sequence borrows the account, and a test may keep it until its end
        let account: &'static AuthIdentity = Box::leak(Box::new(AuthIdentity { username: Username::new(USER, None).unwrap(), password: self.plan.password.clone().into() }));
        let sequence = CredsspSequence::init(account, ServerName::new("azci"), key.public_key().to_vec(), None).unwrap();
        self.stage = Stage::SignIn(acceptor, Box::new(sequence));
        true
    }

    fn sign_in(&mut self, mut acceptor: Box<Acceptor>, mut sequence: Box<CredsspSequence<'static>>) -> bool {
        let message = match sequence.next_pdu_hint() {
            Err(_) => {
                self.end();
                return false;
            }
            Ok(None) => {
                if self.plan.offers.contains(SecurityProtocol::HYBRID_EX) {
                    let mut word = Vec::new();
                    EarlyUserAuthResult::Success.to_buffer(&mut word).unwrap();
                    self.send(&word);
                }
                acceptor.mark_credssp_as_done();
                self.stage = Stage::Settings(acceptor);
                return true;
            }
            Ok(Some(hint)) => self.message(hint),
        };
        let Some(message) = message else {
            self.stage = Stage::SignIn(acceptor, sequence);
            return false;
        };
        let request = sequence.decode_client_message(&message).unwrap().unwrap();
        let result = match sequence.process_ts_request(request).start() {
            GeneratorState::Completed(result) => result,
            GeneratorState::Suspended(_) => panic!("the test server asks no other server"),
        };
        let mut buffer = WriteBuf::new();
        sequence.handle_process_result(result, &mut buffer).unwrap();
        let mut answer = buffer.filled().to_vec();
        if self.plan.is_old {
            // the version is the first number of the message
            if let Some(at) = answer.windows(4).position(|part| part == [0xa0, 3, 2, 1]) {
                answer[at + 4] = 2;
            }
        }
        self.send(&answer);
        self.stage = Stage::SignIn(acceptor, sequence);
        true
    }

    fn settings(&mut self, mut acceptor: Box<Acceptor>) -> bool {
        let Some(result) = acceptor.get_result() else { return self.advance(acceptor, Stage::Settings) };
        if let Some(channels) = result.static_channels {
            self.channels = channels;
        }
        (self.user, self.io) = (result.user_channel_id, result.io_channel_id);
        if !self.plan.restarts.is_empty() {
            let (width, height) = self.plan.restarts.remove(0);
            let stop = ShareControlHeader { share_control_pdu: ShareControlPdu::ServerDeactivateAll(ServerDeactivateAll), pdu_source: self.io, share_id: 0 };
            self.send_to(self.io, &encode_vec(&stop).unwrap());
            self.stage = Stage::Settings(Box::new(Acceptor::new_deactivation_reactivation(*acceptor, DesktopSize { width, height }).unwrap()));
            return true;
        }
        self.stage = Stage::Desktop;
        if self.plan.silent != Silent::AtDesktop {
            let hello = self.channels.get_by_type_mut::<RdpdrServer>().unwrap().start().unwrap();
            self.send_folder(hello);
        }
        true
    }

    fn send_to(&mut self, channel_id: u16, data: &[u8]) {
        let message = X224(SendDataIndication { initiator_id: self.user, channel_id, user_data: data.into() });
        self.send(&encode_vec(&message).unwrap());
    }

    fn send_folder(&mut self, messages: Vec<SvcMessage>) {
        if messages.is_empty() {
            return;
        }
        let channel = self.channels.get_channel_id_by_type::<RdpdrServer>().unwrap();
        self.send(&server_encode_svc_messages(messages, channel, self.user).unwrap());
    }

    fn desktop(&mut self) -> bool {
        let Some(info) = ironrdp_pdu::find_size(&self.plain).unwrap() else { return false };
        if self.plain.len() < info.length {
            return false;
        }
        let message: Vec<u8> = self.plain.drain(..info.length).collect();
        match info.action {
            Action::FastPath => {
                let input: FastPathInput = decode(&message).unwrap();
                for event in input.input_events() {
                    self.key(event);
                }
            }
            Action::X224 => match decode::<X224<McsMessage<'_>>>(&message).unwrap().0 {
                McsMessage::SendDataRequest(data) => {
                    if Some(data.channel_id) == self.channels.get_channel_id_by_type::<RdpdrServer>() {
                        let answers = self.channels.get_by_type_mut::<RdpdrServer>().unwrap().process(&data.user_data).unwrap();
                        self.send_folder(answers);
                    }
                }
                McsMessage::DisconnectProviderUltimatum(_) => self.end(),
                other => panic!("a client does not send this here: {other:?}"),
            },
        }
        self.play();
        true
    }

    fn key(&mut self, event: &FastPathInputEvent) {
        let keyboard = &mut self.keyboard;
        let takes_text = keyboard.run || self.plan.screen == Screen::Menu;
        match event {
            FastPathInputEvent::UnicodeKeyboardEvent(flags, unit) if !flags.contains(KeyboardFlags::RELEASE) => {
                assert!(self.plan.takes_characters, "the server said that it takes no characters");
                if takes_text {
                    keyboard.line.push(*unit);
                }
            }
            FastPathInputEvent::KeyboardEvent(flags, place) => {
                let is_down = !flags.contains(KeyboardFlags::RELEASE);
                match (*place, is_down) {
                    (0x5b, _) => keyboard.windows = is_down,
                    (0x13, true) if keyboard.windows && self.plan.screen == Screen::Desktop => (keyboard.run, keyboard.line) = (true, Vec::new()),
                    (0x13, true) if takes_text => keyboard.line.push(u16::from(b'r')),
                    (0x01, true) => (keyboard.run, keyboard.line) = (false, Vec::new()),
                    (0x0e, true) => drop(keyboard.line.pop()),
                    (0x4b, true) => keyboard.left = true,
                    (0x1c, true) => self.enter(),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn enter(&mut self) {
        let keyboard = &mut self.keyboard;
        keyboard.yes |= mem::take(&mut keyboard.left);
        let line = String::from_utf16(&mem::take(&mut keyboard.line)).unwrap();
        let is_shell = mem::take(&mut keyboard.run) || keyboard.shell;
        if self.plan.screen == Screen::Menu && line == "15" {
            keyboard.shell = true;
        } else if is_shell && line == typed_line() {
            self.starts += 1;
            // a second start finds that the first one is there, and ends
            if self.starts == 1 {
                self.acts = self.plan.acts.clone().into();
                self.asked = self.wire().done.len();
            }
        }
    }

    /// Goes on with the acts, up to the one that waits for an answer of the client.
    fn play(&mut self) {
        while self.starts > 0 && self.wire().done.len() >= self.asked {
            let Some(act) = self.acts.pop_front() else { return };
            let file = self.wire().done.iter().rev().find(|done| done.file != 0).map_or(0, |done| done.file);
            let drive = self.channels.get_by_type_mut::<RdpdrServer>().unwrap().channel_processor_downcast_mut::<RdpdrServer>().unwrap();
            let (count, messages) = match act {
                Act::Open(path, wish) => {
                    let (access, disposition, options) = wish.parts();
                    (1, drive.drive_create(DEVICE, path, access, disposition, options).unwrap())
                }
                Act::Read { length, offset } => (1, drive.drive_read(DEVICE, file, length, offset).unwrap()),
                Act::Write { data, offset } => (1, drive.drive_write(DEVICE, file, data, offset).unwrap()),
                Act::Close => (1, drive.drive_close(DEVICE, file).unwrap()),
                Act::ManyReads(count) => (count, (0..count).flat_map(|_| drive.drive_read(DEVICE, file, 65536, 0).unwrap()).collect()),
                Act::AwaitYes => {
                    if !self.keyboard.yes {
                        self.acts.push_front(Act::AwaitYes);
                        return;
                    }
                    (0, Vec::new())
                }
                Act::Raw(bytes) => {
                    self.send(&bytes);
                    (0, Vec::new())
                }
                Act::Flood(bytes) => {
                    self.flood = bytes;
                    (0, Vec::new())
                }
                Act::SignOut => {
                    self.send(&encode_vec(&X224(DisconnectProviderUltimatum::from_reason(DisconnectReason::UserRequested))).unwrap());
                    return self.end();
                }
            };
            self.asked += count;
            self.send_folder(messages);
        }
    }
}

/// A message for the channel of the folder that says it is `total` bytes long and is only its first part.
pub(crate) fn first_part(channel_id: u16, total: u32, part: &[u8]) -> Vec<u8> {
    let mut data = total.to_le_bytes().to_vec();
    // CHANNEL_FLAG_FIRST
    data.extend(1u32.to_le_bytes());
    data.extend(part);
    encode_vec(&X224(SendDataIndication { initiator_id: 1002, channel_id, user_data: data.into() })).unwrap()
}

/// A change of the picture, as the server sends it on the short way.
pub(crate) fn update(part: ironrdp_pdu::fast_path::Fragmentation, data: &[u8]) -> Vec<u8> {
    use ironrdp_pdu::fast_path::{EncryptionFlags, FastPathHeader, FastPathUpdatePdu, UpdateCode};
    let update = FastPathUpdatePdu { fragmentation: part, update_code: UpdateCode::Bitmap, compression_flags: None, compression_type: None, data };
    let mut bytes = encode_vec(&FastPathHeader::new(EncryptionFlags::empty(), update.size())).unwrap();
    bytes.extend(encode_vec(&update).unwrap());
    bytes
}
