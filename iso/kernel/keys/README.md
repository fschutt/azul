# Kernel maintainer keys

`kernel-release.gpg` holds the public keys whose detached signatures `azctl build bump-kernel` accepts on a
kernel tarball (REVIEW28 T2-1). The trust root is NOT this file but `KERNEL_SIGNERS` in
`iso/crates/azctl/src/ctl/inputs.rs`: fingerprints of the signers' primary keys. A key added here signs
nothing until its fingerprint is added there, in a commit (a test compares the two:
`t2_1_the_pinned_keyring_holds_exactly_the_pinned_signers_keys`).

| signer | primary key fingerprint | signs |
|---|---|---|
| Greg Kroah-Hartman <gregkh@kernel.org> | `647F 2865 4894 E3BD 4571 99BE 38DB BDC8 6092 693E` | the stable and longterm releases |

The fingerprint is the one kernel.org lists at <https://www.kernel.org/category/signatures.html>. The file
was made on 2026-11-05 from kernel.org's web key directory and checked against `linux-7.2.12.tar.xz`, the
pinned tarball (its `.tar.sign` verifies: `GOODSIG` / `VALIDSIG` of that fingerprint):

```sh
export GNUPGHOME=$(mktemp -d)
gpg --auto-key-locate clear,wkd --locate-keys gregkh@kernel.org
gpg --list-keys --with-colons | grep fpr          # compare with the page above before going on
gpg --export --export-options export-minimal 647F28654894E3BD457199BE38DBBDC86092693E > iso/kernel/keys/kernel-release.gpg
xz -cd linux-7.2.12.tar.xz | gpgv --keyring iso/kernel/keys/kernel-release.gpg --status-fd 2 linux-7.2.12.tar.sign -
```

kernel.org also signs `sha256sums.asc` with an autosigner key, and says that file is not a replacement for the
maintainers' signatures: it is not used. A release another maintainer signed (Sasha Levin signs some) is
refused until that maintainer's key is added here and its fingerprint to `KERNEL_SIGNERS`.
