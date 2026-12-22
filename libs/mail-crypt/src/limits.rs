//! The caps of everything that is read. A real message stays far below them; a larger one is refused
//! with the number that was too big, before memory is reserved for it.

/// The caps. Sizes are bytes unless the name says otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// The largest message read for signatures and encryption.
    pub message: usize,
    /// The largest header block of a message or a part.
    pub head: usize,
    /// The most header fields of a message or a part.
    pub head_fields: usize,
    /// How deep multiparts may be nested.
    pub mime_depth: usize,
    /// The most parts of a whole message.
    pub mime_parts: usize,
    /// The longest line of an armor block, its headers included.
    pub armor_line: usize,
    /// The most header lines of an armor block.
    pub armor_headers: usize,
    /// The most armor blocks looked at in one text.
    pub armor_blocks: usize,
    /// The most encrypted parts opened in one message.
    pub encrypted_parts: usize,
    /// The largest text that comes out of decryption, unpacked: as large as a message may be. Up to twice as much
    /// memory is used for it.
    pub plain: usize,
    /// How many times larger than the encrypted data the unpacked text may be, once it is above
    /// `ratio_free` (a decompression bomb).
    pub ratio: usize,
    /// Below this size the ratio is not asked.
    pub ratio_free: usize,
    /// How many layers of packets (compressed in signed in compressed) are followed.
    pub nesting: usize,
    /// The most packets of a message or a key.
    pub packets: usize,
    /// The most recipients a message may name.
    pub recipients: usize,
    /// The most own keys tried on a message that hides its recipients.
    pub hidden_tries: usize,
    /// The most signatures looked at on one text.
    pub signatures: usize,
    /// The most keys with one 64-bit key ID that are tried for a signature.
    pub same_id: usize,
    /// The largest single public key (with its signatures).
    pub cert: usize,
    /// The largest file of keys that is imported.
    pub key_file: usize,
    /// The most keys of one file.
    pub keys_in_file: usize,
    /// The most memory a passphrase may ask for (Argon2), in KiB.
    pub s2k_memory_kib: u32,
    /// The most bytes a passphrase may be hashed over (iterated and salted).
    pub s2k_bytes: u64,
    /// The largest key an Autocrypt header may carry, in base64 characters.
    pub autocrypt_header: usize,
    /// The most Autocrypt-Gossip headers read in one message.
    pub gossip: usize,
    /// The largest answer of a Web Key Directory.
    pub wkd_answer: usize,
    /// The most contacts of the key book.
    pub contacts: usize,
    /// The largest file of the key book.
    pub key_book: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            message: 128 * 1024 * 1024,
            head: 256 * 1024,
            head_fields: 1000,
            mime_depth: 16,
            mime_parts: 1000,
            armor_line: 4096,
            armor_headers: 32,
            armor_blocks: 16,
            encrypted_parts: 8,
            plain: 128 * 1024 * 1024,
            ratio: 100,
            ratio_free: 8 * 1024 * 1024,
            nesting: 4,
            packets: 4096,
            recipients: 1000,
            hidden_tries: 8,
            signatures: 16,
            same_id: 4,
            cert: 1024 * 1024,
            key_file: 8 * 1024 * 1024,
            keys_in_file: 200,
            s2k_memory_kib: 1024 * 1024,
            s2k_bytes: 128 * 1024 * 1024,
            autocrypt_header: 64 * 1024,
            gossip: 64,
            wkd_answer: 256 * 1024,
            contacts: 20_000,
            key_book: 256 * 1024 * 1024,
        }
    }
}
