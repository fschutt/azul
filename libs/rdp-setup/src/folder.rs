//! The folder that the server sees as `\\tsclient\azci` while it is connected to us. It lives in the memory of this program: no folder of the
//! person's disk is behind it. It holds two names:
//!
//! - `azci.ps1` can be read. It is the script, and after its last line the data for this one server (the line to run, a new password).
//! - `answer` can be written and not read. The script writes there how far it is.
//!
//! Every other path is refused, for example `\..\Users`, `\azci.ps1:stream` or `\secret.txt`, and so is every other wish: a write into the script, a
//! read of the answer, a delete, a new name. The folder also shows how far the server got: it opened the script, it wrote a line.

use std::fmt;

use ironrdp_pdu::PduResult;
use ironrdp_rdpdr::{
    pdu::{
        efs::{
            Boolean, Characteristics, ClientDriveLockControlResponse, ClientDriveNotifyChangeDirectoryResponse, ClientDriveQueryDirectoryResponse,
            ClientDriveQueryInformationResponse, ClientDriveQuerySecurityResponse, ClientDriveQueryVolumeInformationResponse, ClientDriveSetInformationResponse,
            ClientDriveSetSecurityResponse, CreateDisposition, CreateOptions, DesiredAccess, DeviceCloseResponse, DeviceControlRequest, DeviceControlResponse,
            DeviceCreateRequest, DeviceCreateResponse, DeviceFlushBuffersResponse, DeviceIoRequest, DeviceIoResponse, DeviceReadRequest, DeviceReadResponse,
            DeviceWriteRequest, DeviceWriteResponse, FileAttributeTagInformation, FileAttributes, FileBasicInformation, FileBothDirectoryInformation,
            FileDirectoryInformation, FileFsAttributeInformation, FileFsDeviceInformation, FileFsFullSizeInformation, FileFsSizeInformation,
            FileFsVolumeInformation, FileFullDirectoryInformation, FileInformationClass, FileInformationClassLevel, FileNamesInformation, FileStandardInformation,
            FileSystemAttributes, FileSystemInformationClass, FileSystemInformationClassLevel, Information, NtStatus, ServerDeviceAnnounceResponse,
            ServerDriveIoRequest, ServerDriveQueryDirectoryRequest, ServerDriveQueryInformationRequest, ServerDriveQueryVolumeInformationRequest,
            ServerDriveSetInformationRequest,
        },
        esc::{ScardCall, ScardIoCtlCode},
        RdpdrPdu,
    },
    RdpdrBackend,
};
use ironrdp_svc::SvcMessage;
use zeroize::Zeroizing;

/// The name of the folder: the server finds it as `\\tsclient\azci`.
pub const FOLDER: &str = "azci";
/// The number of our one device.
pub const DEVICE: u32 = 1;
const SCRIPT: &str = "azci.ps1";
const ANSWER: &str = "answer";
/// More open files than this at one time are refused. A PowerShell that starts and reads one script needs two or three.
const MOST_OPEN: usize = 32;
/// The most bytes that one read gives, whatever the server asks for.
const MOST_READ: usize = 64 * 1024;
/// 1 January 2026 as Windows counts time (steps of 100 ns since 1601): both files have this one date.
const DATE: i64 = 134_116_992_000_000_000;

/// The one device type a folder has for Windows (`FILE_DEVICE_DISK`).
const DISK: u32 = 7;

/// What a path of the server names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Root,
    Script,
    Answer,
}

impl What {
    /// The three paths that exist, and `None` for all others. The comparison is with the whole text, so `\x\..\answer` is none of them.
    fn of(path: &str) -> Option<What> {
        let name = match path {
            "" | "\\" => return Some(What::Root),
            _ => path.strip_prefix('\\')?,
        };
        if name.eq_ignore_ascii_case(SCRIPT) {
            Some(What::Script)
        } else if name.eq_ignore_ascii_case(ANSWER) {
            Some(What::Answer)
        } else {
            None
        }
    }
}

/// An open file or folder of the server.
#[derive(Debug)]
struct Open {
    id: u32,
    what: What,
    /// For the folder: the names that are still to be told.
    left: Vec<What>,
}

/// What the server did about our folder as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// The server has said nothing about it yet.
    NotYet,
    Yes,
    /// The server does not take folders of clients: a policy forbids it, for example.
    Refused,
}

/// The folder.
pub struct Folder {
    script: Zeroizing<Vec<u8>>,
    answer: Vec<u8>,
    most_answer: usize,
    open: Vec<Open>,
    next: u32,
    taken: Taken,
    reads: u32,
    too_much: bool,
}

impl fmt::Debug for Folder {
    /// The script holds a password at times, so only sizes are printed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Folder").field("script", &self.script.len()).field("answer", &self.answer.len()).field("open", &self.open.len()).field("taken", &self.taken).finish_non_exhaustive()
    }
}

ironrdp_core::impl_as_any!(Folder);

/// What may be asked of a file that is read: its bytes and its attributes.
const READING: DesiredAccess = DesiredAccess::FILE_READ_DATA_OR_FILE_LIST_DIRECTORY
    .union(DesiredAccess::FILE_READ_EA)
    .union(DesiredAccess::FILE_EXECUTE)
    .union(DesiredAccess::FILE_READ_ATTRIBUTES)
    .union(DesiredAccess::READ_CONTROL)
    .union(DesiredAccess::SYNCHRONIZE)
    .union(DesiredAccess::MAXIMUM_ALLOWED)
    .union(DesiredAccess::GENERIC_EXECUTE)
    .union(DesiredAccess::GENERIC_READ);

/// What may be asked of the answer: more bytes at its end, and its attributes. The bytes that are in it stay out of reach.
const WRITING: DesiredAccess = DesiredAccess::FILE_WRITE_DATA_OR_FILE_ADD_FILE
    .union(DesiredAccess::FILE_APPEND_DATA_OR_FILE_ADD_SUBDIRECTORY)
    .union(DesiredAccess::FILE_WRITE_EA)
    .union(DesiredAccess::FILE_WRITE_ATTRIBUTES)
    .union(DesiredAccess::FILE_READ_EA)
    .union(DesiredAccess::FILE_READ_ATTRIBUTES)
    .union(DesiredAccess::READ_CONTROL)
    .union(DesiredAccess::SYNCHRONIZE)
    .union(DesiredAccess::GENERIC_WRITE);

impl Folder {
    /// A folder with this script. The answer takes at most `most_answer` bytes.
    #[must_use]
    pub fn new(script: Zeroizing<Vec<u8>>, most_answer: usize) -> Folder {
        Folder { script, answer: Vec::new(), most_answer, open: Vec::new(), next: 1, taken: Taken::NotYet, reads: 0, too_much: false }
    }

    #[must_use]
    pub fn taken(&self) -> Taken {
        self.taken
    }

    /// How often bytes of the script were given out: more than 0 means that the line we typed has started.
    #[must_use]
    pub fn script_reads(&self) -> u32 {
        self.reads
    }

    /// Everything the script has written.
    #[must_use]
    pub fn answer(&self) -> &[u8] {
        &self.answer
    }

    /// Whether the server wanted to write more than the answer takes.
    #[must_use]
    pub fn is_too_much(&self) -> bool {
        self.too_much
    }

    /// Exchanges the script, for example for one without the password that the server has taken by now.
    pub fn exchange_script(&mut self, script: Zeroizing<Vec<u8>>) {
        self.script = script;
    }

    fn size(&self, what: What) -> i64 {
        let size = match what {
            What::Root => 0,
            What::Script => self.script.len(),
            What::Answer => self.answer.len(),
        };
        i64::try_from(size).unwrap_or(i64::MAX)
    }

    fn find(&self, request: &DeviceIoRequest) -> Option<What> {
        self.open.iter().find(|open| open.id == request.file_id).map(|open| open.what)
    }

    /// Whether the server may open `path` in the way it asks for.
    fn may_open(&self, request: &DeviceCreateRequest) -> Result<What, NtStatus> {
        let what = What::of(&request.path).ok_or(NtStatus::NO_SUCH_FILE)?;
        if request.create_options.contains(CreateOptions::FILE_DELETE_ON_CLOSE) {
            return Err(NtStatus::ACCESS_DENIED);
        }
        // `FILE_CREATE` wants a file that was not there, the rest of the list empties the file
        match request.create_disposition {
            CreateDisposition::FILE_OPEN | CreateDisposition::FILE_OPEN_IF => {}
            CreateDisposition::FILE_CREATE => return Err(NtStatus::OBJECT_NAME_COLLISION),
            _ => return Err(NtStatus::ACCESS_DENIED),
        }
        let (allowed, is_folder) = match what {
            What::Root => (READING, true),
            What::Script => (READING, false),
            What::Answer => (WRITING, false),
        };
        if is_folder && request.create_options.contains(CreateOptions::FILE_NON_DIRECTORY_FILE) {
            return Err(NtStatus::FILE_IS_A_DIRECTORY);
        }
        if !is_folder && request.create_options.contains(CreateOptions::FILE_DIRECTORY_FILE) {
            return Err(NtStatus::NOT_A_DIRECTORY);
        }
        if !allowed.contains(request.desired_access.clone()) {
            return Err(NtStatus::ACCESS_DENIED);
        }
        if self.open.len() >= MOST_OPEN {
            return Err(NtStatus::INSUFFICIENT_RESOURCES);
        }
        Ok(what)
    }

    fn create(&mut self, request: DeviceCreateRequest) -> RdpdrPdu {
        let (status, file_id, information) = match self.may_open(&request) {
            Ok(what) => {
                let id = self.next;
                // after four thousand million files the number of an old one comes again: such a server gets no more
                match id.checked_add(1) {
                    Some(next) => {
                        self.next = next;
                        self.open.push(Open { id, what, left: Vec::new() });
                        (NtStatus::SUCCESS, id, Information::FILE_OPENED)
                    }
                    None => (NtStatus::INSUFFICIENT_RESOURCES, 0, Information::empty()),
                }
            }
            Err(status) => (status, 0, Information::empty()),
        };
        RdpdrPdu::DeviceCreateResponse(DeviceCreateResponse { device_io_reply: DeviceIoResponse::new(request.device_io_request, status), file_id, information })
    }

    fn close(&mut self, request: DeviceIoRequest) -> RdpdrPdu {
        let before = self.open.len();
        self.open.retain(|open| open.id != request.file_id);
        let status = if self.open.len() < before { NtStatus::SUCCESS } else { NtStatus::INVALID_HANDLE };
        RdpdrPdu::DeviceCloseResponse(DeviceCloseResponse { device_io_response: DeviceIoResponse::new(request, status) })
    }

    fn read(&mut self, request: DeviceReadRequest) -> RdpdrPdu {
        let (status, read_data) = match self.find(&request.device_io_request) {
            None => (NtStatus::INVALID_HANDLE, Vec::new()),
            Some(What::Root | What::Answer) => (NtStatus::ACCESS_DENIED, Vec::new()),
            Some(What::Script) => {
                let from = usize::try_from(request.offset).unwrap_or(usize::MAX);
                let wanted = usize::try_from(request.length).unwrap_or(usize::MAX).min(MOST_READ);
                let part: Vec<u8> = self.script.iter().skip(from).take(wanted).copied().collect();
                if part.is_empty() && wanted > 0 {
                    (NtStatus::END_OF_FILE, part)
                } else {
                    self.reads = self.reads.saturating_add(1);
                    (NtStatus::SUCCESS, part)
                }
            }
        };
        RdpdrPdu::DeviceReadResponse(DeviceReadResponse { device_io_reply: DeviceIoResponse::new(request.device_io_request, status), read_data })
    }

    /// Where `count` bytes at `offset` end, or `None` when the answer does not take them.
    fn end_of(&self, offset: u64, count: usize) -> Option<(usize, usize)> {
        // Windows writes "at the end" as an offset with every bit set
        let from = if offset == u64::MAX { self.answer.len() } else { usize::try_from(offset).ok()? };
        let end = from.checked_add(count)?;
        (end <= self.most_answer).then_some((from, end))
    }

    fn write(&mut self, request: DeviceWriteRequest) -> RdpdrPdu {
        let (status, length) = match self.find(&request.device_io_request) {
            None => (NtStatus::INVALID_HANDLE, 0),
            Some(What::Root | What::Script) => (NtStatus::ACCESS_DENIED, 0),
            Some(What::Answer) => match self.end_of(request.offset, request.write_data.len()) {
                None => {
                    self.too_much = true;
                    (NtStatus::DISK_FULL, 0)
                }
                Some((from, end)) => {
                    if self.answer.len() < end {
                        self.answer.resize(end, 0);
                    }
                    if let Some(place) = self.answer.get_mut(from..end) {
                        place.copy_from_slice(&request.write_data);
                    }
                    (NtStatus::SUCCESS, u32::try_from(request.write_data.len()).unwrap_or(0))
                }
            },
        };
        RdpdrPdu::DeviceWriteResponse(DeviceWriteResponse { device_io_reply: DeviceIoResponse::new(request.device_io_request, status), length })
    }

    fn attributes(what: What) -> FileAttributes {
        match what {
            What::Root => FileAttributes::FILE_ATTRIBUTE_DIRECTORY,
            What::Script => FileAttributes::FILE_ATTRIBUTE_READONLY,
            What::Answer => FileAttributes::FILE_ATTRIBUTE_NORMAL,
        }
    }

    fn information(&self, request: ServerDriveQueryInformationRequest) -> RdpdrPdu {
        let (status, buffer) = match self.find(&request.device_io_request) {
            None => (NtStatus::INVALID_HANDLE, None),
            Some(what) => {
                let found = match request.file_info_class_lvl {
                    FileInformationClassLevel::FILE_BASIC_INFORMATION => Some(FileInformationClass::Basic(FileBasicInformation {
                        creation_time: DATE,
                        last_access_time: DATE,
                        last_write_time: DATE,
                        change_time: DATE,
                        file_attributes: Folder::attributes(what),
                    })),
                    FileInformationClassLevel::FILE_STANDARD_INFORMATION => Some(FileInformationClass::Standard(FileStandardInformation {
                        allocation_size: self.size(what),
                        end_of_file: self.size(what),
                        number_of_links: 1,
                        delete_pending: Boolean::False,
                        directory: if what == What::Root { Boolean::True } else { Boolean::False },
                    })),
                    FileInformationClassLevel::FILE_ATTRIBUTE_TAG_INFORMATION => {
                        Some(FileInformationClass::AttributeTag(FileAttributeTagInformation { file_attributes: Folder::attributes(what), reparse_tag: 0 }))
                    }
                    _ => None,
                };
                (if found.is_some() { NtStatus::SUCCESS } else { NtStatus::NOT_SUPPORTED }, found)
            }
        };
        RdpdrPdu::ClientDriveQueryInformationResponse(ClientDriveQueryInformationResponse { device_io_response: DeviceIoResponse::new(request.device_io_request, status), buffer })
    }

    /// The wishes about a file that only change what it says of itself are taken and have no effect (its times, the space it reserves). A new length counts for
    /// the answer; a delete and a new name are refused.
    fn set_information(&mut self, request: &ServerDriveSetInformationRequest) -> Option<RdpdrPdu> {
        let status = match (self.find(&request.device_io_request), &request.set_buffer) {
            (None, _) => NtStatus::INVALID_HANDLE,
            (Some(What::Answer), FileInformationClass::Basic(_) | FileInformationClass::Allocation(_)) => NtStatus::SUCCESS,
            (Some(What::Answer), FileInformationClass::EndOfFile(end)) => match usize::try_from(end.end_of_file) {
                Ok(end) if end <= self.most_answer => {
                    self.answer.resize(end, 0);
                    NtStatus::SUCCESS
                }
                Ok(_) => {
                    self.too_much = true;
                    NtStatus::DISK_FULL
                }
                Err(_) => NtStatus::INVALID_PARAMETER,
            },
            (Some(_), _) => NtStatus::ACCESS_DENIED,
        };
        ClientDriveSetInformationResponse::new(request, status).ok().map(RdpdrPdu::ClientDriveSetInformationResponse)
    }

    /// The names of the folder, one with each request, as Windows asks for them.
    fn list(&mut self, request: ServerDriveQueryDirectoryRequest) -> RdpdrPdu {
        let id = request.device_io_request.file_id;
        let next = match self.open.iter_mut().find(|open| open.id == id) {
            None => Err(NtStatus::INVALID_HANDLE),
            Some(open) if open.what != What::Root => Err(NtStatus::NOT_A_DIRECTORY),
            Some(open) => {
                let first = request.initial_query != 0;
                if first {
                    open.left = match request.path.trim_start_matches('\\') {
                        "*" | "*.*" => vec![What::Answer, What::Script],
                        name => What::of(&format!("\\{name}")).filter(|what| *what != What::Root).into_iter().collect(),
                    };
                }
                open.left.pop().ok_or(if first { NtStatus::NO_SUCH_FILE } else { NtStatus::NO_MORE_FILES })
            }
        };
        let entry = next.and_then(|what| {
            let name = String::from(if what == What::Script { SCRIPT } else { ANSWER });
            let (size, attributes) = (self.size(what), Folder::attributes(what));
            match request.file_info_class_lvl {
                FileInformationClassLevel::FILE_BOTH_DIRECTORY_INFORMATION => Ok(FileInformationClass::BothDirectory(FileBothDirectoryInformation::new(DATE, DATE, DATE, DATE, size, attributes, name))),
                FileInformationClassLevel::FILE_FULL_DIRECTORY_INFORMATION => Ok(FileInformationClass::FullDirectory(FileFullDirectoryInformation::new(DATE, DATE, DATE, DATE, size, attributes, name))),
                FileInformationClassLevel::FILE_DIRECTORY_INFORMATION => Ok(FileInformationClass::Directory(FileDirectoryInformation::new(DATE, DATE, DATE, DATE, size, attributes, name))),
                FileInformationClassLevel::FILE_NAMES_INFORMATION => Ok(FileInformationClass::Names(FileNamesInformation::new(name))),
                _ => Err(NtStatus::NOT_SUPPORTED),
            }
        });
        let (status, buffer) = match entry {
            Ok(entry) => (NtStatus::SUCCESS, Some(entry)),
            Err(status) => (status, None),
        };
        RdpdrPdu::ClientDriveQueryDirectoryResponse(ClientDriveQueryDirectoryResponse { device_io_reply: DeviceIoResponse::new(request.device_io_request, status), buffer })
    }

    /// What Windows asks of a drive before it opens a file there: its name, its size, how it keeps files.
    fn volume(request: ServerDriveQueryVolumeInformationRequest) -> RdpdrPdu {
        let buffer = match request.fs_info_class_lvl {
            FileSystemInformationClassLevel::FILE_FS_VOLUME_INFORMATION => Some(FileSystemInformationClass::FileFsVolumeInformation(FileFsVolumeInformation {
                volume_creation_time: DATE,
                volume_serial_number: 1,
                supports_objects: Boolean::False,
                volume_label: String::from(FOLDER),
            })),
            FileSystemInformationClassLevel::FILE_FS_SIZE_INFORMATION => {
                Some(FileSystemInformationClass::FileFsSizeInformation(FileFsSizeInformation { total_alloc_units: 256, available_alloc_units: 256, sectors_per_alloc_unit: 8, bytes_per_sector: 512 }))
            }
            FileSystemInformationClassLevel::FILE_FS_ATTRIBUTE_INFORMATION => Some(FileSystemInformationClass::FileFsAttributeInformation(FileFsAttributeInformation {
                file_system_attributes: FileSystemAttributes::FILE_UNICODE_ON_DISK | FileSystemAttributes::FILE_CASE_PRESERVED_NAMES,
                max_component_name_len: 255,
                // Windows knows what a FAT32 drive cannot do, and asks for none of it: no owners, no streams
                file_system_name: String::from("FAT32"),
            })),
            FileSystemInformationClassLevel::FILE_FS_FULL_SIZE_INFORMATION => Some(FileSystemInformationClass::FileFsFullSizeInformation(FileFsFullSizeInformation {
                total_alloc_units: 256,
                caller_available_alloc_units: 256,
                actual_available_alloc_units: 256,
                sectors_per_alloc_unit: 8,
                bytes_per_sector: 512,
            })),
            FileSystemInformationClassLevel::FILE_FS_DEVICE_INFORMATION => {
                Some(FileSystemInformationClass::FileFsDeviceInformation(FileFsDeviceInformation { device_type: DISK, characteristics: Characteristics::FILE_REMOTE_DEVICE }))
            }
            _ => None,
        };
        let status = if buffer.is_some() { NtStatus::SUCCESS } else { NtStatus::NOT_SUPPORTED };
        RdpdrPdu::ClientDriveQueryVolumeInformationResponse(ClientDriveQueryVolumeInformationResponse { device_io_reply: DeviceIoResponse::new(request.device_io_request, status), buffer })
    }

    /// The answer to one request. Each request gets one: Windows waits half a minute for a missing one.
    fn answer_to(&mut self, request: ServerDriveIoRequest) -> Option<RdpdrPdu> {
        Some(match request {
            ServerDriveIoRequest::ServerCreateDriveRequest(request) => self.create(request),
            ServerDriveIoRequest::DeviceCloseRequest(request) => self.close(request.device_io_request),
            ServerDriveIoRequest::DeviceReadRequest(request) => self.read(request),
            ServerDriveIoRequest::DeviceWriteRequest(request) => self.write(request),
            ServerDriveIoRequest::DeviceFlushBuffersRequest(request) => {
                RdpdrPdu::DeviceFlushBuffersResponse(DeviceFlushBuffersResponse { device_io_response: DeviceIoResponse::new(request.device_io_request, NtStatus::SUCCESS) })
            }
            ServerDriveIoRequest::ServerDriveQueryInformationRequest(request) => self.information(request),
            ServerDriveIoRequest::ServerDriveSetInformationRequest(request) => return self.set_information(&request),
            ServerDriveIoRequest::ServerDriveQueryDirectoryRequest(request) => self.list(request),
            ServerDriveIoRequest::ServerDriveQueryVolumeInformationRequest(request) => Folder::volume(request),
            ServerDriveIoRequest::ServerDriveNotifyChangeDirectoryRequest(request) => {
                RdpdrPdu::ClientDriveNotifyChangeDirectoryResponse(ClientDriveNotifyChangeDirectoryResponse::new(request.device_io_request, NtStatus::NOT_SUPPORTED, Vec::new()))
            }
            ServerDriveIoRequest::ServerDriveLockControlRequest(request) => {
                RdpdrPdu::ClientDriveLockControlResponse(ClientDriveLockControlResponse { device_io_reply: DeviceIoResponse::new(request.device_io_request, NtStatus::NOT_SUPPORTED) })
            }
            ServerDriveIoRequest::ServerDriveQuerySecurityRequest(request) => RdpdrPdu::ClientDriveQuerySecurityResponse(ClientDriveQuerySecurityResponse {
                device_io_response: DeviceIoResponse::new(request.device_io_request, NtStatus::NOT_SUPPORTED),
                security_descriptor: None,
            }),
            ServerDriveIoRequest::ServerDriveSetSecurityRequest(request) => {
                return ClientDriveSetSecurityResponse::new(&request, NtStatus::NOT_SUPPORTED).ok().map(RdpdrPdu::ClientDriveSetSecurityResponse);
            }
            ServerDriveIoRequest::DeviceControlRequest(request) => RdpdrPdu::DeviceControlResponse(DeviceControlResponse::new(request, NtStatus::NOT_SUPPORTED, None)),
        })
    }
}

impl RdpdrBackend for Folder {
    /// The server starts the drives anew: its open files are gone, what the script wrote stays.
    fn reset(&mut self) -> PduResult<()> {
        self.open.clear();
        self.taken = Taken::NotYet;
        Ok(())
    }

    fn remove_drive(&mut self, _device: u32) -> PduResult<Vec<SvcMessage>> {
        self.open.clear();
        self.taken = Taken::Refused;
        Ok(Vec::new())
    }

    fn handle_server_device_announce_response(&mut self, answer: ServerDeviceAnnounceResponse) -> PduResult<()> {
        if answer.device_id == DEVICE {
            self.taken = if answer.result_code == NtStatus::SUCCESS { Taken::Yes } else { Taken::Refused };
        }
        Ok(())
    }

    /// We announce no reader for smart cards, so a request for one belongs to no device.
    fn handle_scard_call(&mut self, request: DeviceControlRequest<ScardIoCtlCode>, _call: ScardCall) -> PduResult<Vec<SvcMessage>> {
        Ok(vec![SvcMessage::from(RdpdrPdu::DeviceControlResponse(DeviceControlResponse::new(request, NtStatus::NOT_SUPPORTED, None)))])
    }

    fn handle_drive_io_request(&mut self, request: ServerDriveIoRequest) -> PduResult<Vec<SvcMessage>> {
        Ok(self.answer_to(request).map(SvcMessage::from).into_iter().collect())
    }
}

#[cfg(test)]
#[path = "folder_test.rs"]
mod folder_test;
