//! The folder, asked by the server half of the same library: every path but two is refused, and every wish that is not needed.

use ironrdp_rdpdr::{
    pdu::efs::{FileDispositionInformation, FileEndOfFileInformation, FileRenameInformation, FileSystemInformationClassLevel as Volume, LockOperation, RdpLockInfo, SecurityInformation},
    server::RdpdrServer,
    Rdpdr,
};
use ironrdp_svc::SvcProcessor;

use super::*;
use crate::server_test::{Done, Wire, Wish};

const TEXT: &[u8] = b"the script\n#data\nnew=c2VjcmV0\n";

/// The server and the folder, with the channel between them.
struct Pair {
    server: RdpdrServer,
    client: Rdpdr,
}

impl Pair {
    fn new() -> Pair {
        Pair::with(TEXT, 1000)
    }

    fn with(script: &[u8], most_answer: usize) -> Pair {
        let folder = Folder::new(Zeroizing::new(script.to_vec()), most_answer);
        let client = Rdpdr::new(Box::new(folder), "azci".to_string()).with_drives(Some(vec![(DEVICE, FOLDER.to_string())]));
        let mut pair = Pair { server: RdpdrServer::new(Box::new(Wire::default())), client };
        let hello = pair.server.start().unwrap();
        pair.carry(hello);
        assert_eq!(pair.folder().taken(), Taken::Yes, "the server takes the folder");
        pair
    }

    fn carry(&mut self, messages: Vec<SvcMessage>) {
        for message in messages {
            for answer in self.client.process(&message.encode_unframed_pdu().unwrap()).unwrap() {
                let next = self.server.process(&answer.encode_unframed_pdu().unwrap()).unwrap();
                self.carry(next);
            }
        }
    }

    fn folder(&mut self) -> &mut Folder {
        self.client.downcast_backend_mut::<Folder>().unwrap()
    }

    fn wire(&mut self) -> &mut Wire {
        self.server.downcast_backend_mut::<Wire>().unwrap()
    }

    /// Sends one request and takes its one answer.
    fn ask(&mut self, request: impl FnOnce(&mut RdpdrServer) -> PduResult<Vec<SvcMessage>>) -> Done {
        let messages = request(&mut self.server).unwrap();
        self.carry(messages);
        assert_eq!(self.wire().done.len(), 1, "each request has one answer");
        self.wire().done.remove(0)
    }

    fn open_as(&mut self, path: &str, access: DesiredAccess, disposition: CreateDisposition, options: CreateOptions) -> Done {
        self.ask(|server| server.drive_create(DEVICE, path, access, disposition, options))
    }

    fn open(&mut self, path: &str, wish: Wish) -> Done {
        let (access, disposition, options) = wish.parts();
        self.open_as(path, access, disposition, options)
    }

    fn opened(&mut self, path: &str, wish: Wish) -> u32 {
        let done = self.open(path, wish);
        assert_eq!(done.status, NtStatus::SUCCESS, "{path}");
        done.file
    }

    /// The folder itself, as `dir` opens it.
    fn root(&mut self) -> u32 {
        let done = self.open_as("\\", DesiredAccess::FILE_READ_DATA_OR_FILE_LIST_DIRECTORY | DesiredAccess::SYNCHRONIZE, CreateDisposition::FILE_OPEN, CreateOptions::FILE_DIRECTORY_FILE);
        assert_eq!(done.status, NtStatus::SUCCESS);
        done.file
    }

    fn read(&mut self, file: u32, length: u32, offset: u64) -> Done {
        self.ask(|server| server.drive_read(DEVICE, file, length, offset))
    }

    fn write(&mut self, file: u32, data: &[u8], offset: u64) -> Done {
        self.ask(|server| server.drive_write(DEVICE, file, data.to_vec(), offset))
    }

    fn set(&mut self, file: u32, wish: FileInformationClass) -> Done {
        self.ask(|server| server.drive_set_information(DEVICE, file, wish))
    }
}

#[test]
fn the_script_is_read_in_parts_and_each_read_counts() {
    let mut pair = Pair::new();
    assert_eq!(pair.folder().script_reads(), 0);
    let file = pair.opened("\\azci.ps1", Wish::Read);
    assert_eq!(pair.folder().script_reads(), 0, "an open file is no read one");
    assert_eq!(pair.read(file, 10, 0).data, b"the script");
    assert_eq!(pair.read(file, 65536, 10).data, &TEXT[10..]);
    let end = pair.read(file, 65536, TEXT.len() as u64);
    assert_eq!((end.status, end.data.len()), (NtStatus::END_OF_FILE, 0));
    assert_eq!(pair.read(file, 1, u64::MAX).status, NtStatus::END_OF_FILE);
    assert_eq!(pair.folder().script_reads(), 2);
}

#[test]
fn one_read_gives_at_most_64_kib() {
    let mut pair = Pair::with(&[7; 200_000], 10);
    let file = pair.opened("\\azci.ps1", Wish::Read);
    assert_eq!(pair.read(file, u32::MAX, 0).data.len(), 64 * 1024);
}

#[test]
fn the_answer_grows_at_its_end_and_cannot_be_read() {
    let mut pair = Pair::new();
    let file = pair.opened("\\answer", Wish::Append);
    assert_eq!(pair.write(file, b"one\n", u64::MAX).status, NtStatus::SUCCESS);
    // .NET names the place itself
    assert_eq!(pair.write(file, b"two\n", 4).status, NtStatus::SUCCESS);
    assert_eq!(pair.folder().answer(), b"one\ntwo\n");
    assert_eq!(pair.read(file, 100, 0), Done { status: NtStatus::ACCESS_DENIED, file: 0, data: Vec::new() });
    assert_eq!(pair.open("\\answer", Wish::Read).status, NtStatus::ACCESS_DENIED);
}

#[test]
fn every_other_path_is_refused() {
    let mut pair = Pair::new();
    let paths = [
        "\\secret.txt", "\\..", "\\.", "\\..\\", "\\..\\Users", "\\..\\..\\..\\Windows\\win.ini", "\\x\\..\\answer", "\\.\\answer", "\\\\answer", "\\answer\\", "\\answer ", "\\answer.",
        "\\azci.ps1:stream", "\\azci.ps1::$DATA", "\\answer:x", "\\azci.ps1\\x", "\\azci.ps", "\\azci.ps1x", "answer", "azci.ps1", "/answer", "\\/answer", "C:\\Windows\\win.ini", "\\C:\\answer",
        "\\\\server\\share", "\\\\?\\C:\\", "\\\\.\\pipe\\x", "\\*", "\\?", "\\%TEMP%", "\\~", "\\an\u{0}swer", "\\ａnswer", "\\azci\\azci.ps1",
    ];
    for path in paths {
        for wish in [Wish::Read, Wish::Append, Wish::Overwrite] {
            let done = pair.open(path, wish);
            assert_eq!((done.status, done.file), (NtStatus::NO_SUCH_FILE, 0), "{path:?} {wish:?}");
        }
    }
    let long = format!("\\{}", "a".repeat(30_000));
    assert_eq!(pair.open(&long, Wish::Read).status, NtStatus::NO_SUCH_FILE);
    assert_eq!(pair.folder().script_reads(), 0);
    assert!(pair.folder().answer().is_empty());
}

#[test]
fn upper_case_is_the_same_name_as_on_windows() {
    let mut pair = Pair::new();
    pair.opened("\\AZCI.PS1", Wish::Read);
    pair.opened("\\Answer", Wish::Append);
}

#[test]
fn the_script_cannot_be_changed() {
    let mut pair = Pair::new();
    for wish in [Wish::Append, Wish::Overwrite] {
        assert_eq!(pair.open("\\azci.ps1", wish).status, NtStatus::ACCESS_DENIED);
    }
    let file = pair.opened("\\azci.ps1", Wish::Read);
    assert_eq!(pair.write(file, b"x", 0).status, NtStatus::ACCESS_DENIED);
    assert_eq!(pair.set(file, FileInformationClass::EndOfFile(FileEndOfFileInformation { end_of_file: 0 })).status, NtStatus::ACCESS_DENIED);
    assert_eq!(pair.read(file, 1000, 0).data, TEXT);
}

#[test]
fn a_delete_a_new_name_and_a_new_file_are_refused() {
    let mut pair = Pair::new();
    for (path, wish) in [("\\azci.ps1", Wish::Read), ("\\answer", Wish::Append)] {
        let (access, disposition, options) = wish.parts();
        assert_eq!(pair.open_as(path, access.clone(), disposition, options.clone() | CreateOptions::FILE_DELETE_ON_CLOSE).status, NtStatus::ACCESS_DENIED);
        assert_eq!(pair.open_as(path, access.clone() | DesiredAccess::DELETE, disposition, options.clone()).status, NtStatus::ACCESS_DENIED);
        assert_eq!(pair.open_as(path, access.clone(), CreateDisposition::FILE_CREATE, options.clone()).status, NtStatus::OBJECT_NAME_COLLISION);
        for other in [CreateDisposition::FILE_SUPERSEDE, CreateDisposition::FILE_OVERWRITE, CreateDisposition::FILE_OVERWRITE_IF, CreateDisposition::from(77)] {
            assert_eq!(pair.open_as(path, access.clone(), other, options.clone()).status, NtStatus::ACCESS_DENIED);
        }
        let file = pair.opened(path, wish);
        assert_eq!(pair.set(file, FileInformationClass::Disposition(FileDispositionInformation { delete_pending: 1 })).status, NtStatus::ACCESS_DENIED);
        let name = FileRenameInformation { replace_if_exists: Boolean::True, file_name: "\\other".to_string() };
        assert_eq!(pair.set(file, FileInformationClass::Rename(name)).status, NtStatus::ACCESS_DENIED);
    }
    assert_eq!(pair.open("\\other", Wish::Read).status, NtStatus::NO_SUCH_FILE);
}

#[test]
fn the_answer_has_a_limit() {
    let mut pair = Pair::with(TEXT, 8);
    let file = pair.opened("\\answer", Wish::Append);
    assert_eq!(pair.write(file, b"12345678", u64::MAX).status, NtStatus::SUCCESS);
    assert!(!pair.folder().is_too_much());
    assert_eq!(pair.write(file, b"9", u64::MAX).status, NtStatus::DISK_FULL);
    assert!(pair.folder().is_too_much());
    for place in [8, 1 << 40, u64::MAX - 1] {
        assert_eq!(pair.write(file, b"9", place).status, NtStatus::DISK_FULL, "at {place}");
    }
    assert_eq!(pair.set(file, FileInformationClass::EndOfFile(FileEndOfFileInformation { end_of_file: i64::MAX })).status, NtStatus::DISK_FULL);
    assert_eq!(pair.set(file, FileInformationClass::EndOfFile(FileEndOfFileInformation { end_of_file: -1 })).status, NtStatus::INVALID_PARAMETER);
    assert_eq!(pair.folder().answer(), b"12345678");
}

#[test]
fn a_closed_file_is_gone_and_at_most_32_are_open() {
    let mut pair = Pair::new();
    let files: Vec<u32> = (0..32).map(|_| pair.opened("\\azci.ps1", Wish::Read)).collect();
    assert_eq!(pair.open("\\azci.ps1", Wish::Read).status, NtStatus::INSUFFICIENT_RESOURCES);
    let first = files[0];
    assert_eq!(pair.ask(|server| server.drive_close(DEVICE, first)).status, NtStatus::SUCCESS);
    assert_eq!(pair.ask(|server| server.drive_close(DEVICE, first)).status, NtStatus::INVALID_HANDLE);
    assert_eq!(pair.read(first, 10, 0).status, NtStatus::INVALID_HANDLE);
    assert_eq!(pair.write(first, b"x", 0).status, NtStatus::INVALID_HANDLE);
    let next = pair.opened("\\azci.ps1", Wish::Read);
    assert!(!files.contains(&next), "an old number does not come again");
}

#[test]
fn the_list_has_the_two_names() {
    let mut pair = Pair::new();
    let root = pair.root();
    pair.wire().names.clear();
    let mut list = |first: bool| pair.ask(|server| server.drive_query_directory(DEVICE, root, FileInformationClassLevel::FILE_NAMES_INFORMATION, "\\*", first)).status;
    assert_eq!([list(true), list(false), list(false)], [NtStatus::SUCCESS, NtStatus::SUCCESS, NtStatus::NO_MORE_FILES]);
    let mut one = |path: &str| pair.ask(|server| server.drive_query_directory(DEVICE, root, FileInformationClassLevel::FILE_NAMES_INFORMATION, path, true)).status;
    assert_eq!([one("\\azci.ps1"), one("\\secret.txt"), one("\\..")], [NtStatus::SUCCESS, NtStatus::NO_SUCH_FILE, NtStatus::NO_SUCH_FILE]);
    assert_eq!(pair.wire().names, ["azci.ps1", "answer", "azci.ps1"]);
    assert_eq!(pair.read(root, 10, 0).status, NtStatus::ACCESS_DENIED);
    assert_eq!(pair.write(root, b"x", 0).status, NtStatus::ACCESS_DENIED);
}

/// Windows waits half a minute for an answer that does not come, so each kind of request gets one.
#[test]
fn each_other_request_has_an_answer() {
    let mut pair = Pair::new();
    let file = pair.opened("\\azci.ps1", Wish::Read);
    type Level = FileInformationClassLevel;
    for level in [Level::FILE_BASIC_INFORMATION, Level::FILE_STANDARD_INFORMATION, Level::FILE_ATTRIBUTE_TAG_INFORMATION] {
        assert_eq!(pair.ask(|server| server.drive_query_information(DEVICE, file, level)).status, NtStatus::SUCCESS);
    }
    for level in [Volume::FILE_FS_VOLUME_INFORMATION, Volume::FILE_FS_SIZE_INFORMATION, Volume::FILE_FS_ATTRIBUTE_INFORMATION, Volume::FILE_FS_FULL_SIZE_INFORMATION, Volume::FILE_FS_DEVICE_INFORMATION] {
        assert_eq!(pair.ask(|server| server.drive_query_volume_information(DEVICE, file, level)).status, NtStatus::SUCCESS);
    }
    assert_eq!(pair.ask(|server| server.drive_flush_buffers(DEVICE, file)).status, NtStatus::SUCCESS);
    let lock = vec![RdpLockInfo { length: 1, offset: 0 }];
    let refused = [
        pair.ask(|server| server.drive_lock_control(DEVICE, file, LockOperation::Exclusive, false, lock)).status,
        pair.ask(|server| server.drive_notify_change_directory(DEVICE, file, false, 1)).status,
        pair.ask(|server| server.drive_query_security(DEVICE, file, SecurityInformation::DACL)).status,
        pair.ask(|server| server.drive_set_security(DEVICE, file, SecurityInformation::DACL, vec![0; 20])).status,
        pair.ask(|server| server.drive_device_control(DEVICE, file, 0x0009_00a8, Vec::new(), 1000)).status,
    ];
    assert_eq!(refused, [NtStatus::NOT_SUPPORTED; 5]);
}

#[test]
fn an_exchanged_script_is_what_the_next_read_gives() {
    let mut pair = Pair::new();
    let file = pair.opened("\\azci.ps1", Wish::Read);
    pair.folder().exchange_script(Zeroizing::new(b"without".to_vec()));
    assert_eq!(pair.read(file, 1000, 0).data, b"without");
}

#[test]
fn a_new_start_of_the_channel_forgets_the_open_files() {
    let mut pair = Pair::new();
    let file = pair.opened("\\answer", Wish::Append);
    pair.write(file, b"stays", u64::MAX);
    pair.folder().reset().unwrap();
    assert_eq!(pair.folder().taken(), Taken::NotYet);
    assert_eq!(pair.write(file, b"x", u64::MAX).status, NtStatus::INVALID_HANDLE);
    assert_eq!(pair.folder().answer(), b"stays");
}

#[test]
fn the_debug_text_has_sizes_and_no_script() {
    let text = format!("{:?}", Pair::new().folder());
    assert!(!text.contains("c2VjcmV0") && !text.contains("99, 50, 86"), "{text}");
    assert!(text.contains(&TEXT.len().to_string()), "{text}");
}
