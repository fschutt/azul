//! The mails of a server on their way to the storage: `azdrive sync`.
//!
//! `azdrive deliver` seals each new mail into the spool, together with a signed question to the storage. This side asks the question,
//! sends the sealed file with it, and writes what the servers of the storage have signed next to the file. It holds no key that opens a
//! mail and none that signs one, and it deletes nothing. The other side reads what the servers have signed and decides alone whether a
//! mail may go.
//!
//! | file of the spool | who writes it | what it is |
//! |---|---|---|
//! | `NAME.ask` | deliver | the question `request_upload`, signed by the key of the mail server |
//! | `NAME.azx` | deliver | the sealed file |
//! | `NAME.ack` | sync | the paper: the signed map of the storage and the receipts of its servers |
//! | `NAME.err` | sync | why the file is not done yet |

pub mod account;
pub mod link;
pub mod native;
pub mod storage;
pub mod up;

#[cfg(test)]
pub mod test_storage;
