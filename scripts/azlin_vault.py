#!/usr/bin/env python3
"""Reads a drive's SEALED period vault on this computer (AZ-K13), for the E2E scripts.

AzDrive keeps each drive's period vault - the issue keys of paid checkouts and the period tokens -
as `<drives file's folder>/period-tokens/<drive id>.json`, but sealed. A file starts with the
24-byte AZX header (`AZX`, the kind 5, the format version 1, the suite 3, the id of the key, a flag
byte of zero), then a 24-byte nonce and XChaCha20-Poly1305's ciphertext. The key is a random
256-bit one in the keyring entry `azul-storage/vault-key/<drive id>` (base64url, no padding) and
nowhere else. The associated data is the 24 header bytes, `AZB1 sealed file v2|` and
`azcloud-kit/period-vault|<drive id>` (examples/azul-storage/src/crypto/blob.rs). The script does
not check the key id in the header: that takes BLAKE3, and the tag proves the key anyway.

A file written before the header starts with `AZB1`, then the nonce and the ciphertext, with the
associated data `azul-storage/blob/v1|azcloud-kit/period-vault|<drive id>`. It is read as well. A
vault an older version wrote is plain JSON and is read as it is.

Pure Python 3 (the standard library has no ChaCha): XChaCha20-Poly1305 as in
draft-irtf-cfrg-xchacha, checked against its test vector by `python3 scripts/azlin_vault.py`.
"""
import base64
import json
import struct
import sys

MAGIC = b"AZB1"
AXZ_START = b"AZX\x05"
AAD_LABEL = b"azul-storage/blob/v1|"
AXZ_AAD_LABEL = b"AZB1 sealed file v2|"
AXZ_HEADER_LEN = 24
AXZ_SUITE = b"\x00\x03"
_MASK = 0xFFFFFFFF


def _rotl(value, count):
    return ((value << count) & _MASK) | (value >> (32 - count))


def _quarter(state, a, b, c, d):
    state[a] = (state[a] + state[b]) & _MASK
    state[d] = _rotl(state[d] ^ state[a], 16)
    state[c] = (state[c] + state[d]) & _MASK
    state[b] = _rotl(state[b] ^ state[c], 12)
    state[a] = (state[a] + state[b]) & _MASK
    state[d] = _rotl(state[d] ^ state[a], 8)
    state[c] = (state[c] + state[d]) & _MASK
    state[b] = _rotl(state[b] ^ state[c], 7)


def _rounds(state):
    work = list(state)
    for _ in range(10):
        _quarter(work, 0, 4, 8, 12)
        _quarter(work, 1, 5, 9, 13)
        _quarter(work, 2, 6, 10, 14)
        _quarter(work, 3, 7, 11, 15)
        _quarter(work, 0, 5, 10, 15)
        _quarter(work, 1, 6, 11, 12)
        _quarter(work, 2, 7, 8, 13)
        _quarter(work, 3, 4, 9, 14)
    return work


_CONSTANTS = [0x61707865, 0x3320646E, 0x79622D32, 0x6B206574]


def _block(key, counter, nonce12):
    state = _CONSTANTS + list(struct.unpack("<8I", key)) + [counter] + list(struct.unpack("<3I", nonce12))
    work = _rounds(state)
    return struct.pack("<16I", *[(w + s) & _MASK for w, s in zip(work, state)])


def _hchacha20(key, nonce16):
    state = _CONSTANTS + list(struct.unpack("<8I", key)) + list(struct.unpack("<4I", nonce16))
    work = _rounds(state)
    return struct.pack("<8I", *(work[0:4] + work[12:16]))


def _stream_xor(key, nonce12, counter, data):
    out = bytearray()
    for offset in range(0, len(data), 64):
        block = _block(key, counter + offset // 64, nonce12)
        chunk = data[offset:offset + 64]
        out.extend(a ^ b for a, b in zip(chunk, block))
    return bytes(out)


def _poly1305(key, message):
    r = int.from_bytes(key[:16], "little") & 0x0FFFFFFC0FFFFFFC0FFFFFFC0FFFFFFF
    s = int.from_bytes(key[16:32], "little")
    p = (1 << 130) - 5
    acc = 0
    for offset in range(0, len(message), 16):
        chunk = message[offset:offset + 16]
        acc = ((acc + int.from_bytes(chunk + b"\x01", "little")) * r) % p
    return ((acc + s) & ((1 << 128) - 1)).to_bytes(16, "little")


def _pad16(data):
    return b"\x00" * (-len(data) % 16)


def xchacha20poly1305_open(key, nonce24, sealed, aad):
    """The plaintext of `sealed` (ciphertext + 16-byte tag); ValueError when it does not authenticate."""
    if len(key) != 32 or len(nonce24) != 24 or len(sealed) < 16:
        raise ValueError("a key, a nonce or a sealed text of the wrong length")
    subkey = _hchacha20(key, nonce24[:16])
    nonce12 = b"\x00\x00\x00\x00" + nonce24[16:]
    ciphertext, tag = sealed[:-16], sealed[-16:]
    one_time = _block(subkey, 0, nonce12)[:32]
    mac_data = (aad + _pad16(aad) + ciphertext + _pad16(ciphertext)
                + struct.pack("<QQ", len(aad), len(ciphertext)))
    expected = _poly1305(one_time, mac_data)
    if not _constant_time_equal(expected, tag):
        raise ValueError("the sealed text does not authenticate")
    return _stream_xor(subkey, nonce12, 1, ciphertext)


def xchacha20poly1305_seal(key, nonce24, plain, aad):
    """`plain` sealed: ciphertext + 16-byte tag. For the self-test, which makes a file by hand."""
    if len(key) != 32 or len(nonce24) != 24:
        raise ValueError("a key or a nonce of the wrong length")
    subkey = _hchacha20(key, nonce24[:16])
    nonce12 = b"\x00\x00\x00\x00" + nonce24[16:]
    one_time = _block(subkey, 0, nonce12)[:32]
    ciphertext = _stream_xor(subkey, nonce12, 1, plain)
    mac_data = (aad + _pad16(aad) + ciphertext + _pad16(ciphertext)
                + struct.pack("<QQ", len(aad), len(ciphertext)))
    return ciphertext + _poly1305(one_time, mac_data)


def _constant_time_equal(a, b):
    result = 0
    for x, y in zip(a, b):
        result |= x ^ y
    return result == 0 and len(a) == len(b)


def is_sealed(data):
    """Whether `data` starts like a sealed vault file: the AZX header of a vault, or `AZB1`."""
    return data.startswith(AXZ_START) or data.startswith(MAGIC)


def open_sealed(key_text, drive_id, data, role="vault"):
    """The JSON object a sealed vault file holds; `key_text` is the keyring entry's text."""
    key = base64.urlsafe_b64decode(key_text.strip() + "=" * (-len(key_text.strip()) % 4))
    context = ("azcloud-kit/period-%s|%s" % (role, drive_id)).encode()
    if data.startswith(AXZ_START):
        if len(data) < AXZ_HEADER_LEN + 24 + 16:
            raise ValueError("the sealed vault file is cut short")
        header = data[:AXZ_HEADER_LEN]
        if header[4] != 1:
            raise ValueError("a vault file of the format version %d" % header[4])
        if header[5:7] != AXZ_SUITE:
            raise ValueError("a vault file of the suite %d" % int.from_bytes(header[5:7], "big"))
        if header[23] != 0:
            raise ValueError("a vault file with a flag set")
        nonce, sealed = data[AXZ_HEADER_LEN:AXZ_HEADER_LEN + 24], data[AXZ_HEADER_LEN + 24:]
        aad = header + AXZ_AAD_LABEL + context
        return json.loads(xchacha20poly1305_open(key, nonce, sealed, aad))
    if not data.startswith(MAGIC) or len(data) < len(MAGIC) + 24 + 16:
        raise ValueError("it is no sealed vault file")
    nonce, sealed = data[4:28], data[28:]
    aad = AAD_LABEL + context
    return json.loads(xchacha20poly1305_open(key, nonce, sealed, aad))


def read_vault(path, drive_id, keyring_entries):
    """The vault at `path` as a dict. `keyring_entries` is a function from a keyring file's path to
    its {entry: text}; here it is called as `keyring_entries()` for the one the script reads.
    A plain file (an older version) is read as it is."""
    with open(path, "rb") as handle:
        data = handle.read()
    if not is_sealed(data):
        return json.loads(data)
    key_text = keyring_entries().get("azul-storage/vault-key/" + drive_id)
    if not key_text:
        raise ValueError("the vault is sealed and the keyring has no key for %s" % drive_id)
    return open_sealed(key_text, drive_id, data)


def _self_test_files():
    """A vault file of the form with the AZX header and of the form before it, made by hand."""
    key = bytes(range(32))
    key_text = base64.urlsafe_b64encode(key).decode().rstrip("=")
    nonce = bytes(range(100, 124))
    plain = b'{"grants": [], "tokens": ["t1"]}'
    context = b"azcloud-kit/period-vault|d_1"
    header = AXZ_START + b"\x01" + AXZ_SUITE + bytes(range(16)) + b"\x00"
    assert len(header) == AXZ_HEADER_LEN
    new = header + nonce + xchacha20poly1305_seal(key, nonce, plain, header + AXZ_AAD_LABEL + context)
    old = MAGIC + nonce + xchacha20poly1305_seal(key, nonce, plain, AAD_LABEL + context)
    assert is_sealed(new) and is_sealed(old) and not is_sealed(b'{"grants": []}')
    assert len(new) == len(old) + 20
    for data in (new, old):
        assert open_sealed(key_text, "d_1", data) == {"grants": [], "tokens": ["t1"]}
    for bad in (new[:-1], new[:30], old[:-1], new[:4] + b"\x02" + new[5:], new[:5] + b"\x00\x09" + new[7:],
                new[:23] + b"\x01" + new[24:]):
        try:
            open_sealed(key_text, "d_1", bad)
        except ValueError:
            continue
        raise AssertionError("a changed vault file opened")
    try:
        open_sealed(key_text, "d_2", new)
    except ValueError:
        pass
    else:
        raise AssertionError("a vault file opened for another drive")


# Two files the Rust side wrote (azul-storage, crypto/blob_axz_test.rs): the key is 32 times 0x42, the
# drive is "d_1", the plaintext is {"grants":[],"tokens":["t1"]}. The first is of the form before the
# AZX header, the second of the form with it.
RUST_KEY_TEXT = base64.urlsafe_b64encode(bytes([0x42]) * 32).decode().rstrip("=")
RUST_FILE_OLD = bytes.fromhex(
    "415a4231242424242424242424242424242424242424242424242424de7cb0170f4a38d58015646722aa79a55994e0c9"
    "5e252fbf5550c41016ffa19fd75ca5f5a9a740f0c5833351ba")
RUST_FILE_NEW = bytes.fromhex(
    "415a58050100033c55c5961b1031cda00ce64990c592a500242424242424242424242424242424242424242424242424"
    "de7cb0170f4a38d58015646722aa79a55994e0c95e252fbf5550c410162b5cfff646468134dc85cdfb00f621c4"
    "")


def _self_test_rust_files():
    """The two files the Rust side wrote open here."""
    for data in (RUST_FILE_OLD, RUST_FILE_NEW):
        assert open_sealed(RUST_KEY_TEXT, "d_1", data) == {"grants": [], "tokens": ["t1"]}
    assert len(RUST_FILE_NEW) == len(RUST_FILE_OLD) + 20


def _self_test():
    # draft-irtf-cfrg-xchacha-03, appendix A.3.1.
    key = bytes.fromhex("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f")
    nonce = bytes.fromhex("404142434445464748494a4b4c4d4e4f5051525354555657")
    aad = bytes.fromhex("50515253c0c1c2c3c4c5c6c7")
    sealed = bytes.fromhex(
        "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb"
        "731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b452"
        "2f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff9"
        "21f9664c97637da9768812f615c68b13b52e"
        "c0875924c1c7987947deafd8780acf49")
    plain = xchacha20poly1305_open(key, nonce, sealed, aad)
    expected = bytes.fromhex(
        "4c616469657320616e642047656e746c656d656e206f662074686520636c6173"
        "73206f66202739393a204966204920636f756c64206f6666657220796f75206f"
        "6e6c79206f6e652074697020666f7220746865206675747572652c2073756e73"
        "637265656e20776f756c642062652069742e")
    assert plain == expected, plain
    tampered = bytearray(sealed)
    tampered[3] ^= 1
    try:
        xchacha20poly1305_open(key, nonce, bytes(tampered), aad)
    except ValueError:
        pass
    else:
        raise AssertionError("a changed text opened")
    _self_test_files()
    _self_test_rust_files()
    print("azlin_vault: the XChaCha20-Poly1305 test vector opens, a changed text does not; "
          "a vault file of both forms opens")


if __name__ == "__main__":
    _self_test()
    sys.exit(0)
