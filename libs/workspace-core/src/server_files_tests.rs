//! The list of the program that copies the mail into the drive: which entry is taken, what makes one unfit, and how its file is fetched and compared.

use std::{fs, path::Path, sync::Mutex};

use azul_storage::{
    testing::TempDir,
    transport::{HttpCall, HttpReply, Transport},
};

use crate::{
    download::sha256_of,
    server_files::{chosen_binary, program, ServerBinary},
};

const X86: &str = "x86_64-unknown-linux-musl";
const ARM: &str = "aarch64-unknown-linux-musl";
const PROGRAM: &[u8] = b"drive program, a bit longer";

fn published(target: &str) -> ServerBinary {
    ServerBinary {
        name: "azdrive".to_string(),
        version: "0.5.0".to_string(),
        target: target.to_string(),
        url: format!("https://github.com/fschutt/azul/releases/download/server-tools-0.5.0/azdrive-{target}"),
        sha256: sha256_of(PROGRAM),
        size: PROGRAM.len() as u64,
        local_path: None,
    }
}

/// An address that has this file, or none.
struct Address {
    file: Option<Vec<u8>>,
    asked: Mutex<Vec<String>>,
}

impl Address {
    fn with(file: Option<&[u8]>) -> Address {
        Address { file: file.map(<[u8]>::to_vec), asked: Mutex::default() }
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

impl Transport for Address {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.asked.lock().unwrap().push(call.url.clone());
        Ok(match &self.file {
            Some(file) => HttpReply { status: 200, headers: Vec::new(), body: file.clone() },
            None => HttpReply { status: 404, headers: Vec::new(), body: Vec::new() },
        })
    }
}

#[test]
fn a_server_gets_the_program_for_its_processor() {
    let list = [published(X86), published(ARM)];
    assert_eq!(chosen_binary(&list, ARM).unwrap(), &list[1]);
    let not = |list: &[ServerBinary], target: &str| chosen_binary(list, target).unwrap_err().key;
    assert_eq!(not(&list[..1], ARM), "azworkspace-deliver-binaries");
    assert_eq!(not(&list, "riscv64-unknown-linux-musl"), "azworkspace-deliver-binaries");
    let other = ServerBinary { name: "sh".to_string(), ..published(X86) };
    assert_eq!(not(&[other], X86), "azworkspace-deliver-binaries", "a program that the app does not know is not taken");
}

#[test]
fn a_file_that_is_not_the_one_of_the_list_goes_nowhere() {
    let binary = published(X86);
    let fetched = |file: Option<&[u8]>| program(&binary, Path::new("."), &Address::with(file));
    assert_eq!(fetched(Some(PROGRAM)).unwrap(), PROGRAM);
    assert_eq!(fetched(Some(b"another program")).unwrap_err().key, "azworkspace-install-checksum");
    assert_eq!(fetched(None).unwrap_err().key, "azworkspace-install-download");
}

#[test]
fn an_entry_that_is_not_valid_is_refused_before_anybody_is_asked() {
    let bad = |change: &dyn Fn(&mut ServerBinary)| {
        let (mut binary, address) = (published(X86), Address::with(Some(PROGRAM)));
        change(&mut binary);
        let words = program(&binary, Path::new("."), &address).unwrap_err();
        assert_eq!((words.key.as_str(), address.asked()), ("azworkspace-deliver-binary-bad", 0));
        words.get("field").map(str::to_string).unwrap()
    };
    assert_eq!(bad(&|b| b.sha256 = "abc".to_string()), "sha256");
    assert_eq!(bad(&|b| b.url = "http://example.org/x".to_string()), "url");
    assert_eq!(bad(&|b| b.url = "https://example.org/$(id)".to_string()), "url");
    assert_eq!(bad(&|b| b.url = String::new()), "url");
    assert_eq!(bad(&|b| b.version = "0.1".to_string()), "version");
    assert_eq!(bad(&|b| b.version = "0.1.0; id".to_string()), "version");
    assert_eq!(bad(&|b| b.size = 0), "size");
    assert_eq!(bad(&|b| b.size = 1 << 40), "size");
    assert_eq!(bad(&|b| b.local_path = Some(String::new())), "local_path");
    assert_eq!(bad(&|b| b.local_path = Some("a\nb".to_string())), "local_path");
}

#[test]
fn a_file_of_this_computer_wins_over_the_address_and_is_compared_as_well() {
    let dir = TempDir::new("azdrive-local");
    let file = dir.path().join("azdrive");
    let address = Address::with(Some(PROGRAM));
    let local = |path: &str| ServerBinary { local_path: Some(path.to_string()), url: String::new(), ..published(X86) };
    fs::write(&file, PROGRAM).unwrap();
    assert_eq!(program(&local("azdrive"), dir.path(), &address).unwrap(), PROGRAM, "found from the folder of the list");
    assert_eq!(program(&local(file.to_str().unwrap()), Path::new("/nowhere"), &address).unwrap(), PROGRAM);
    // of the same length, longer, shorter, and none
    for other in [Some("DRIVE program, a bit longer"), Some("drive program, a bit longer than it was"), Some("drive"), None] {
        match other {
            Some(text) => fs::write(&file, text).unwrap(),
            None => fs::remove_file(&file).unwrap(),
        }
        assert_eq!(program(&local("azdrive"), dir.path(), &address).unwrap_err().get("field"), Some("local_path"));
    }
    assert_eq!(address.asked(), 0);
}

#[test]
fn a_list_may_have_a_local_file_and_no_address_and_the_old_lists_are_still_read() {
    let local = ServerBinary { local_path: Some("azdrive".to_string()), url: String::new(), ..published(X86) };
    let text = serde_json::to_string(&local).unwrap();
    assert_eq!(serde_json::from_str::<ServerBinary>(&text).unwrap(), local);
    let text = serde_json::to_string(&published(X86)).unwrap();
    assert!(!text.contains("local_path"));
    assert_eq!(serde_json::from_str::<ServerBinary>(&text).unwrap(), published(X86));
}

/// The list that the app carries.
#[test]
fn the_published_list_has_a_valid_program_for_both_processors() {
    let file: serde_json::Value = serde_json::from_str(include_str!("../../deliver/server-binaries.json")).unwrap();
    let list: Vec<ServerBinary> = serde_json::from_value(file["binaries"].clone()).unwrap();
    for target in [X86, ARM] {
        let binary = chosen_binary(&list, target).unwrap();
        binary.check().unwrap();
        assert!(binary.number().is_ok() && binary.local_path.is_none());
    }
}
