//! The one table of the limits of single fields and of bodies. The limits of a whole connection, such as the streams at one time, stand in
//! `azlin_contract::native`; the node says them in its answer to `hello`.
//!
//! They are constants. A node that wants less refuses with a status, it does not change what a header may look like.

use azlin_content::pack::HARD_MAX;
use azlin_links as links;
use azlin_merkle::{MAX_LEAVES, MAX_PROOF_HASHES};
use azlin_sync_node::{HEAD_MAX, HISTORY_PAGE_MAX, RECORD_MAX};

const KIB: u32 = 1024;
const MIB: u64 = 1024 * 1024;

/// The most bytes of one object. Every object is a pack, so it is the longest pack that `azlin_content` makes or reads.
pub const OBJECT_MOST: u32 = HARD_MAX.get();

/// The most bytes of the answer to `object_get` for a restore: the signed record, which is the root of a tree, and the rows of the space that was asked
/// for with their proofs.
pub const RESTORE_MOST: u32 = 64 * KIB;
/// The most keys that sign one restore. One that signs the map is enough for a device. A new map key signs the newest restore again, so there are two
/// for a time.
pub const RESTORE_SIGNERS_MOST: u32 = 4;
/// The most rows of a restore that belong to one space: its chain, its log, and the team log of the account for a member.
pub const RESTORED_ROWS_MOST: u32 = 3;
/// The most rows of a restore.
pub const TREE_ROWS_MOST: u64 = MAX_LEAVES.0;
/// The most hashes in the proof of one row.
pub const TREE_PATH_MOST: u32 = MAX_PROOF_HASHES as u32;

/// The files in one answer to `inbox_list`. Each brings the signatures of its sender.
pub const INBOX_MOST: u32 = 256;

/// The most names in one order, such as the one of an `object_delete`, and the most entries in one answer to `object_list`.
pub const NAMES_MOST: u32 = 1000;

/// The most bytes of the body of `hello`: the three below and what CBOR adds.
pub const HELLO_BODY_MOST: u64 = 36 * KIB as u64;
/// A credential with its certificate. In suite 3 the two have about 12.6 KB; `azlin_creds::DOCUMENT_MAX` is the same number.
pub const CREDENTIAL_MOST: u32 = 24 * KIB;
/// The public key of a device or an app. In suite 3 it has 2,626 bytes.
pub const PUBLIC_KEY_MOST: u32 = 4 * KIB;
/// A set of signatures. In suite 3 it has 4,765 bytes.
pub const SIGNATURES_MOST: u32 = 7 * KIB;

/// The certificate of the key with which the metadata group signs: a public key, a set of signatures, and a few numbers. In suite 3 it has about 7.5 KB.
pub const CERTIFICATE_MOST: u32 = PUBLIC_KEY_MOST + SIGNATURES_MOST + KIB;

/// The most bytes of the question of `session_refresh`: who asks, and his signatures.
pub const REFRESH_BODY_MOST: u64 = 8 * KIB as u64;
/// The most bytes of the answer to `session_refresh`: a credential with its certificate, and a few words.
pub const REFRESH_ANSWER_MOST: u64 = 32 * KIB as u64;

/// The most bytes of a signed map, and of the signed list of the seeds.
pub const MAP_MOST: u64 = 8 * MIB;

/// The most bytes of a head, as the metadata group keeps it.
pub const HEAD_MOST: u64 = HEAD_MAX.get();

/// The longest wait that a node may ask for, in milliseconds: one hour.
pub const WAIT_MOST_MS: u64 = 3_600_000;

/// The last second of the year 9999. A later time is a fault of whoever wrote it, and every calendar can still show this one.
pub const TIME_MOST: u64 = 253_402_300_799;

/// The other servers that `overloaded` names.
pub const OTHERS_MOST: u32 = 8;

/// The most bytes of the answer to `price_list`: the signed prices of an operator, and the rows of the keys that signed them.
pub const PRICES_MOST: u64 = azlin_cluster_map::prices::MAX_SIGNED_PRICES as u64;
/// The most bytes of a signed document of `azlin_creds`: an entitlement, a member assertion, an attestation of a sign-on service.
pub const DOCUMENT_MOST: u32 = 24 * KIB;

/// The public keys of a device, `azlin_regbase::StrongColumns::to_bytes`. In suite 3 they have 4,291 bytes.
pub const DEVICE_KEYS_MOST: u32 = 8 * KIB;
/// The name of a device, sealed to its owner. The sealing alone has about 1.2 KB in suite 3.
pub const LABEL_MOST: u32 = 4 * KIB;
/// The pieces of evidence for one new device, and the most bytes of one.
pub const EVIDENCE_PIECES_MOST: u32 = 8;
pub const EVIDENCE_MOST: u32 = 24 * KIB;
/// A token of Apple's or Google's push service, sealed to the push relay.
pub const PUSH_TOKEN_MOST: u32 = 4 * KIB;

/// The metadata groups in which one device can have spaces.
pub const GROUPS_MOST: u32 = 64;
/// The spaces in one message of a `watch`. A device with more sends several; `spaces_per_watch` of `hello` limits all of them together.
pub const WATCHED_MOST: u32 = 1000;
/// The parts of the list of spaces that are compared in one message.
pub const RANGES_MOST: u32 = 256;
/// The objects that one event names before their commit.
pub const WRITTEN_MOST: u32 = 64;

/// A stripe of an object, and so the longest shard, has at most 4 MiB.
pub const STRIPE_MOST: u32 = 4 * 1024 * KIB;
/// The shards of one stripe, data and parity together.
pub const SHARDS_MOST: u32 = 32;
/// The servers that sign for one pack.
pub const RECEIPTS_MOST: u32 = 32;
/// The objects that one new head needs, and those that it frees: its own entry and what one change can name.
pub const NEEDS_MOST: u32 = 1025;
/// The token of an upload that a client codes itself.
pub const SESSION_TOKEN_MOST: u32 = KIB;
/// The signed receipt for one shard.
pub const RECEIPT_MOST: u64 = 8 * KIB as u64;

/// The heads in one answer to `head_list`.
pub const HEADS_MOST: u32 = HISTORY_PAGE_MAX as u32;
/// The sealed bytes of one message in a log.
pub const RECORD_MOST: u32 = RECORD_MAX.get() as u32;
/// The signed bytes of one record: a sealed message or the names of an order, and beside them who wrote it, when, and what he had read. An order names at
/// most 1,000 objects, and not so many when they have long names.
pub const RECORD_TEXT_MOST: u32 = RECORD_MOST + 4 * KIB;
/// The body of `log_append`: a message and one set of signatures. An order does not come this way; it may bring passkeys and is longer.
pub const LOG_APPEND_MOST: u64 = (RECORD_TEXT_MOST + SIGNATURES_MOST + KIB) as u64;
/// The logs in one table of ends, and the bytes of the table.
pub const LOG_ENDS_MOST: u32 = azlin_chain::LOG_ENDS_MOST as u32;
pub const LOG_ENDS_BODY_MOST: u64 = 4 * MIB;
/// The logs that a refused new key names, because its table does not have them.
pub const LOGS_NAMED_MOST: u32 = 1000;
/// The records in one answer to `log_get`.
pub const RECORDS_MOST: u32 = 256;
/// The bytes of such an answer: 1 MiB of records, and what CBOR adds to 256 of them.
pub const RECORDS_BODY_MOST: u64 = MIB + 32 * KIB as u64;

/// A key wrapped to somebody. In suite 3 a key of a space makes about 6.6 KB with its signature. `azlin_keys` has the same number.
pub const ENVELOPE_MOST: u32 = 10 * KIB;
/// The wraps in one question or answer.
pub const ENVELOPES_MOST: u32 = 1000;
/// The wraps that one question calls damaged.
pub const DAMAGED_MOST: u32 = 32;
/// The spaces in one part of the list of somebody's spaces.
pub const SPACES_MOST: u32 = 1000;
/// The signed bytes of one entry of the chain of a space (`azlin_spaces::PREIMAGE_MAX`), and of the team log (`azlin_teamlog::PREIMAGE_MAX`).
pub const SPACE_ENTRY_MOST: u32 = 16 * KIB;
pub const TEAM_ENTRY_MOST: u32 = 64 * KIB;
/// The entries in one change of the team log. All of them are taken, or none.
pub const TEAM_CHANGE_ENTRIES_MOST: u32 = 4;
/// The first change of an account or of a person who joins: his keys, his wraps and his ways back have about 44 KB. The node looks up the invitation
/// or the number of the account before it reads this body.
pub const FIRST_CHANGE_MOST: u64 = 128 * KIB as u64;
/// Every other body of somebody without a credential.
pub const STRANGER_BODY_MOST: u64 = 32 * KIB as u64;
/// An order of the operator to a server, with its signature. Anybody can send one, so the server reads no more than this before it has checked it.
pub const NODE_ORDER_MOST: u64 = 64 * KIB as u64;
/// The file of such an order. It is read only behind a good order.
pub const NODE_ORDER_FILE_MOST: u64 = 3 * MIB;
/// The answer of a server to an order.
pub const NODE_ANSWER_MOST: u64 = MIB;
/// What a new device is told by the one that lets it in: at most 4,096 spaces, those that were used last first.
pub const NOTE_MOST: u32 = 1024 * KIB;
/// The guests' accounts that one new key of a space names.
pub const GUESTS_MOST: u32 = 1024;
/// The entries in a proof that somebody belongs to an account, or that a right has ended, and the bytes of the whole proof.
pub const PROOF_ENTRIES_MOST: u32 = 32;
pub const PROOF_MOST: u64 = 256 * KIB as u64;
/// The rows of the tree over an account that one answer shows: the one that was asked for, the device and the member of each administrator who
/// brought him in, and the groups on the way. Example: Anna is in "Berlin", "Berlin" is in "sales", and "sales" has the role in the space. An
/// administrator with a phone let her in, and the founder let him in.
pub const PROOF_ROWS_MOST: u32 = 64;
/// The bytes of one such row. The longest one that is made today has less than 1 KiB.
pub const TEAM_STATE_ROW_MOST: u32 = 2 * KIB;
/// The hashes on the way from one device's number to the root of the signed time: a million may ask at once.
pub const TIME_PATH_MOST: u32 = azlin_chain::TIME_PATH_MOST as u32;
/// The other signers of one entry, and its passkeys.
pub const COSIGNERS_MOST: u32 = 16;
/// The sealed names of an entry of the team log.
pub const NAMES_SEALED_MOST: u32 = 4 * KIB;
/// The entries in one answer to `team_log_get` or `space_chain_get`.
pub const ENTRIES_MOST: u32 = 256;
/// The objects and parts of objects that one link may read.
pub const LINK_GRANTS_MOST: u32 = links::MAX_GRANTS as u32;
/// The people to whom the key of one link is wrapped.
pub const LINK_WRAPS_MOST: u32 = links::MAX_WRAPS as u32;
/// The people, or the groups, for whom one link is.
pub const LINK_PEOPLE_MOST: u32 = links::MAX_PEOPLE as u32;
/// What the server keeps of a password. Nobody can guess the password from it without the server's own key.
pub const PASSWORD_RECORD_MOST: u32 = links::OPAQUE_RECORD_MAX_LEN as u32;
/// The salt of a password and how much work a guess is.
pub const LOGIN_MOST: u64 = 4 * KIB as u64;
/// The proof that somebody knows the password of a link.
pub const LOGIN_PROOF: u64 = 32;
pub const TITLE_MOST: u32 = links::TITLE_MAX_LEN as u32;
pub const MESSAGE_MOST: u32 = links::MESSAGE_MAX_LEN as u32;
/// The key of a link, sealed with the key of its space. Both keys have 32 bytes, and with a password there is a third one.
pub const LINK_KEY_SEALED_MOST: u32 = KIB;
/// The public key of a file request, sealed with the key of a link. The key alone has about 1.6 KB, the most of it for ML-KEM-1024.
pub const REQUEST_KEY_SEALED_MOST: u32 = 4 * KIB;
/// The changes in one `link_update`: each option once, and the people who are let in.
pub const LINK_CHANGES_MOST: u32 = 32;
/// The links that one `link_revoke` ends, and those in one answer to `link_list`.
pub const LINKS_MOST: u32 = 1000;
/// The longest time that an option of a link can name: ten years, in seconds.
pub const SPAN_MOST: u64 = 3650 * 86_400;

/// The regions that keep a copy of one space.
pub const REPLICAS_MOST: u32 = 8;
/// One piece of the tables of an account on their way to another region.
pub const SEGMENT_MOST: u32 = 1024 * KIB;
