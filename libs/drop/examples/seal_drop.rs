//! Seals one message to the public key of a drive, as the mail server of the drive does: for a test that has the drive and no
//! mail server.
//!
//!     seal_drop KEY RECEIVED FOLDER < message
//!
//! KEY is the line that `azdrive cloud mail-key` shows, RECEIVED the seconds since 1970. The sealed file is written into FOLDER
//! under the name of the drop, and the key of the object it has to become in the bucket is printed.

use std::{
    error::Error,
    io::{Read, Write},
    path::Path,
};

use azlin_drop::{handover, plain, seal, DropMeta, DropPublicRecord, Folder, OsEntropy};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [key, received, folder] = args.as_slice() else {
        return Err("seal_drop KEY RECEIVED FOLDER < message".into());
    };
    let mut line: serde_json::Value = serde_json::from_str(key)?;
    let record: DropPublicRecord = serde_json::from_value(line["drop"].take())?;
    let public = record.to_public()?;
    let mut message = Vec::new();
    std::io::stdin().read_to_end(&mut message)?;

    let name = handover::new_name(&mut OsEntropy)?;
    let meta = DropMeta::new(received.parse()?, Folder::Inbox, &[]);
    let sealed = seal(&public, format!("drop:{name}").as_bytes(), &plain::encode(&meta, &message)?, &mut OsEntropy)?;
    std::fs::write(Path::new(folder).join(&name), sealed)?;
    writeln!(std::io::stdout(), "{}", handover::object_key(&name)?)?;
    Ok(())
}
