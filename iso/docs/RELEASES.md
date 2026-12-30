# Releases: hardware profiles, images, signing, activation, rollout

A release is a tag (`v1.2.0`) with its release decisions committed (`iso/releases/<tag>/release.toml`), and for
each arch one **image**: the kernel with its initramfs, the ISO and the disk image, described by a signed
manifest (`azlin-image-v1`) that lists every artifact's and every 1 MiB chunk's SHA-256. Images live only in the
control database: the chunks in `release_blobs`, the manifest in `images`, its signature in `image_sigs`, the
phone approval that put it live in `image_approvals`. Nodes trust an image by its signature, its manifest and
their own checks, never by where it came from. The design is
[planning/architecture.md](../../planning/architecture.md) §2.19 and §2.20.

No release has been cut and no production key exists. The signer is built (the Keychain of an AzCtl signed with the
Developer ID, or an offline machine). Missing before the first release: the two production keys, and the
approval app of the phones, since no node installs a release image without a phone's approval.

## Hardware profiles

A profile is one server model as found on the real machine: `iso/kernel/profiles/<slug>.toml` (arch, CPU level,
devices with their drivers, firmware, watchdog, boot arguments) and `<slug>.config` (its kernel fragment). The
slug is `<model>-<arch>[-<cpu>]-<storage>`, at most 40 characters, never reused. `iso/kernel/drivers.toml` maps
every driver to its Kconfig symbols. The profiles today:

| Slug | What | State |
|---|---|---|
| `qemu-arm64-v80-virtio` | the arm64 dev VM on the Mac | confirmed |
| `kvm-arm64-v82-virtio` | a rented ARM64 virtual server (KVM, virtio, Neoverse N1), read on the running server | confirmed |
| `qemu-x86-v1-virtio` | the x86 test VM on Linux | confirmed |
| `kvm-x86-v3-virtio` | the overflow block's virtual servers (KVM, virtio, x86-64-v3) | draft |
| `t640-x86-v4-xfs12disk` | the stage-0 rented Dell T640 | draft |
| `dedicated-x86-v3-nvme` | rented dedicated servers of any provider, one entry for each network card they are sold with (igb, e1000e, igc, r8169) | draft |

A slug describes the hardware (the model or the hypervisor, the arch level, the disks), never who rents
it out; `kvm-x86-v3-virtio` carried its provider's name until 2026-10-29.

A **draft** is written from a specification, not captured. Its drivers are built into the image of its arch and
tested, but no image covering it is uploaded or activated (`image upload`, and the control database's trigger,
refuse it).

```sh
azctl profile list                         # the files beside their rows in the control database, their servers
azctl profile register                     # every checked-in profile into hw_profiles (drafts stay unconfirmed)
azctl profile capture t640.txt --slug t640-x86-v4-xfs12disk --out iso/kernel/profiles/t640-x86-v4-xfs12disk.toml
```

### Adding a new server type

1. Boot the provider's rescue system or a live Debian on the server and run `iso/kernel/probes/capture.sh`
   (the commands of `iso/kernel/probes/README.md`); cut serials out of the output.
2. `azctl profile capture <output> --slug <slug> --out iso/kernel/profiles/<slug>.toml`: the storage and network
   functions with their drivers and the CPU level from the flags. Check every `role`.
3. Write `iso/kernel/profiles/<slug>.config`: the Kconfig symbols of its drivers (as `drivers.toml` names them;
   add a driver there first if it is new), its platform extras (EDAC, the watchdog, the console). Never
   `mitigations=off`. Add the slug to `PROFILES` in `iso/crates/azctl/src/ctl/profiles.rs`. The unit tests check
   that the directory and the list agree, that every driver is in `drivers.toml` and built by the merged
   fragments, and that no option takes two values in its arch's image.
4. Review and merge. Then run the image workflow by hand for the profile:
   `gh workflow run iso-image.yml -f tag=<tag> -f profile=<slug>` (it builds the image line of the profile's arch).
5. `azctl profile register <slug>`, then the first boot (the configuration check must be green) and the
   self-upgrade drill before `server confirm`.

That is all a new server type takes: a profile file, its kernel fragment, a manual CI run.

## One image per arch

Each arch has one image line, built for the arch's baseline CPU: `generic-x86-v1` and `generic-arm64-v80`. It
carries the drivers of every profile of its arch (the merged fragments: `common.config`, `x86.config` or
`arm64.config`, then each profile's). A node refuses an image whose manifest lacks a driver bound to its own
disk or network controllers, so a wrong image never boots a machine it cannot drive.

Both lines have the same files: the kernel that a running node takes as its update, and the disk image and the
ISO for a new server. An x86 server starts them by BIOS or by UEFI, an ARM64 server by UEFI. The build stops when
one of the files is missing. Everything is cross-compiled, so one computer builds both lines.

A person never chooses between them. For a new server azctl takes the processor that the server's rescue system
names, and the newest active image for it (`for_processor` in `ctl/image.rs`); without one it says so before it
sends anything to the server. A node takes the image for its own processor and refuses the other, by the name
in the signed manifest.

```sh
azctl build fetch                                           # pinned inputs: kernel, Limine, Zig, intel-ucode, xfsprogs, ...
azctl build --image-binaries --kernels --images              # both lines; --image generic-arm64-v80 for one
ls iso/out/images/generic-x86-v1/                           # kernel iso disk.img.zst manifest.json SHA256SUMS
azctl build check-inputs                                    # every pin against the newest upstream; red when behind
```

The x86 kernel builds in the microcode each profile names (`firmware`, from Intel's pinned release
`intel-ucode` 20260925) with `CONFIG_EXTRA_FIRMWARE`: the kernel loads it early, before any initrd, which our
slots never have. The disk image is compressed with `zstd -19 --long=27`, so slot B's copy of the kernel costs
almost nothing.

## Cutting a release

```sh
azctl release prepare v1.2.0 --floor v1.1.0 --min-from v1.0.0 --approvers-min 1   # commits iso/releases/v1.2.0/release.toml, tags
git push origin v1.2.0
gh workflow run iso-image.yml -f tag=v1.2.0 -f profile="all non-draft"             # CI: unsigned images, one per line
git checkout v1.2.0 && azctl build --image-binaries --kernels --images             # the owner's own build, both lines

# the steps from here to `activate` once for generic-x86-v1 and once for generic-arm64-v80
azctl image import-ci generic-x86-v1 v1.2.0 --run <run id>   # the artifact into staging, checked
azctl image reproduce generic-x86-v1 v1.2.0                  # the local build against CI's bytes
azctl image sign generic-x86-v1 v1.2.0                       # every check again, then the fingerprint (--signature <file>: the offline signer's)
azctl image upload generic-x86-v1 v1.2.0                     # the chunks, then the rows (uploaded)
azctl image verify generic-x86-v1 v1.2.0                     # read back as a node reads it (verified)
azctl image activate generic-x86-v1 v1.2.0 --approval <file> --confirm v1.2.0   # the phone's approval (active)
azctl rollout start v1.2.0
```

CI checks the tag before it builds it (`.github/actions/release-tag`, used by `iso-image.yml` and
`iso-release.yml`): an ordered version (`v1`, `v1.2`, `v1.2.3`), an ANNOTATED tag (`release prepare` makes one
with `git tag -a`; a lightweight tag is a label anybody can move) and contained in the default branch. Anything
else is refused before a line of it is checked out, because the job that follows holds the repository's
variables and, for the Workers, the deploy token.

`image import-ci --run` and the check that the manifest's commit is its tag's ask GitHub's API themselves (no
`gh`, no git): the repository is `ci.repo` (`azctl config set ci.repo <owner/name>`), else the GitHub remote
of the checkout azctl runs in, and the token `ci/github-token` in this computer's key store (read access to
the repository's contents and Actions; `AZLIN_SECRET_CI_GITHUB_TOKEN` stands in for it).

The release decisions come from the release file, not from the build, so CI and the owner's machine write the
same manifest: `floor` (the lowest version a node that ran this one may ever run again; a downgrade permission
cannot go below it), `min_from` (the lowest running version that hands over to it directly) and `approvers_min`
(the lowest approver list a node running it accepts).

**What stops a tampered CI artifact from being signed: the owner's own build.** `image sign` signs only when the
local build of the same tag produced the same bytes, the manifest's commit is the tag's, its inputs are the pins,
its version is new and ordered for its line, every covered profile is registered and confirmed with the same
device set, and every chunk's hash is recomputed. The GUI shows the difference from the active image (inputs,
profiles, drivers, floor) before the prompt.

## The keys

A release key is suite 3: Ed25519 and ML-DSA-87, and both must verify. Both come from one 32-byte seed, which is
what every backup holds. Its public half is a line `azlin-release-key-1:<base64>`.

- **The production pair.** `AZLIN_RELEASE_PUBKEY = "<current>,<next>"`: two keys, compiled into every image. A
  build with a control URL takes exactly two different production keys.
  - The current key is an item of the macOS Keychain that opens for a fingerprint each time (`biometryCurrentSet`).
    `azctl release key new --share-b <file> --share-c <file>` makes it. macOS gives such an item only to an AzCtl
    signed with the Developer ID and its Keychain access group; any other build says so and makes nothing.
  - Without that Mac the offline signer signs: `azctl release key new --offline-export <file>` on the offline machine
    makes a key, `azctl release offline-sign manifest.json --key <file> --out manifest.sig` shows the image and signs
    it, and `azctl image sign <slug> <version> --signature manifest.sig` checks and takes the signature.
  - The next key is always made on the offline machine, whole, as such an export.
- **The approver list in the image.** `AZLIN_APPROVERS_ANCHOR = "<number>:<SHA-256>:<SHA-256 of list 1>"` names the
  newest approver list (`azctl approvers --json`: `anchor`). For more than one control database: one each,
  comma-separated, and only databases whose approvers may approve for each other. List 1 is
  signed by the two release keys of its time, so after a rotation nothing can start from it: an image and an AzCtl start
  from the list they were built with. The manifest says which keys and lists an image trusts, and `image sign` and
  `image activate` refuse an image whose servers would not accept the newest list. So list 1 exists before the first
  release image is built.
- **Rotation**, with K1 the current key, K2 the next, K3 a new one from the offline machine:
  1. Release an image with `AZLIN_RELEASE_PUBKEY = K2,K3` and the newest list as `AZLIN_APPROVERS_ANCHOR`. Sign it with
     **K2** on the offline machine (`release offline-sign`, `image sign --signature`): the servers trust K2 already, and so
     does the AzCtl of the new release. Build that AzCtl with the same two values.
  2. Roll it out to every server.
  3. `azctl release key import --export <file of K2> --share-b <file> --share-c <file>`: K2 becomes the key of this
     computer, with shares of its own; a paired phone confirms it.
  4. When no server runs an older image any more: `azctl image retire` those images. Keep the shares of K1 until then.
  A change of the approver list while servers still run an older image needs a signature those servers know as well (K1 or
  a listed phone, with K2 and K3): `azctl approvers` stores nothing before every image in use accepts the new list, and
  says what is missing.
- **Test keys.** The dev key (`azctl release key new --dev --share-b <file>`, sealed with a passphrase in
  `dev/state/release-dev.key.sealed`, its public half in `release-dev.pub`) and the suites' run key
  (`dev/state/release-run.key`) are another kind of key, `azlin-test-key-1:`. Only a dev build of azctl makes and
  trusts them. A release build drops one that was compiled in, a build with a control URL refuses it, and no build
  takes a release image that one signed. Every signature with the dev key asks for the passphrase on the terminal, or
  reads it from stdin (`--passphrase-stdin`, what the GUI does).
- **The shares.** The current key's seed is split 2 of 3 (KEYVAULT25 6.7): A for the paired phone, B a
  passphrase-sealed file in the safe, C a printed sheet kept elsewhere. The approval app is not built, so nothing makes
  share A yet and the backup is B and C together: losing one of them loses the backup. Any two rebuild the key:
  `azctl release key import --share <B file> --share <C file>`, checked against the public key the shares name.
- `azctl release key status`: the dev key, the compiled-in keys' ids, the Keychain.
- **The phone.** The approval app is not built. `cargo run -p azlin-pair --features tls-aws-lc-rs,software-key --example
  phone_standin` plays it on a computer for tests: its approvals say tier `test` and count for images of a test key only.

## What a node checks

From its signed nodes row a node knows its profile and its `desired_release`; its arch is compiled in. It reads
the active image covering its profile at that version from the control database (nothing else: no bucket, no
peer, no mirror) and runs, in s3d before the fetch and in init again before `kexec_file_load`:

1. a compiled-in release key's signature over the exact manifest bytes, both algorithms of it; on a release build,
   the `release` channel (a dev image is refused here, whatever signed it); a release image never by a test key;
2. the manifest's arch is the node's;
3. the version is ordered and not below what runs or the promoted floor without a release key's downgrade
   permission, never below a signed manifest floor, and the running version is not below `min_from`;
4. the CPU baseline is one the node's CPU runs (from `/proc/cpuinfo`);
5. every driver bound now to one of its storage or network controllers is in the manifest's `drivers`;
6. the kernel is at most 64 MiB, and every chunk and the whole kernel have their listed SHA-256 (a wrong chunk is
   named and the read stops);
7. for a release image (and always on a release build): a phone's `azlin-activate-v1` approval naming this exact
   manifest, its signing key, not past its `not_after`, given with Face ID or Touch ID at the strong tier by an
   approver of the node's current approver list. init walks the approver lists from the one it holds in the ESP,
   each signed by two different groups (current release key, next release key, an approver of the list before),
   never below the manifest's `approvers_min`.

init keeps the promoted floor (`release-floor`), the highest signed floor (`image-floor`) and the newest accepted
approver list (`approvers`) in the ESP, which s3d cannot write.

When the control database is down, `azctl image push <slug> <version> --node <n> --approval <file>` sends the
signed image to a node's admin port, where the same checks run behind the same upgrade gate.

## Rolling out

```sh
azctl rollout start v1.2.0                     # every target node needs an active image covering its profile at v1.2.0
azctl rollout start v1.2.0 --block b1 --soak-secs 1200
azctl rollout status                           # desired against running, the halt flag, recent actions, active versions
azctl rollout halt --reason "latency up"
azctl rollout resume
azctl release allow-downgrade v1.1.0 --out v1.1.0.downgrade --dev   # with the release key (phase A: the dev key)
azctl rollback v1.1.0 --permission v1.1.0.downgrade
azctl image retire generic-x86-v1 v1.0.0
azctl image gc --apply                         # keeps what runs, each rollback target, the newest media
```

After the hand-over init writes the other ESP slot, kexecs, and after ten healthy minutes makes the new slot the
cold-boot default; a panic or hang before that resets into the old slot (the rollback).

## New servers

`azctl image media generic-x86-v1 <version> --iso` writes the ISO of an active image (read from the control
database, checked against its signed manifest) for the iDRAC's virtual media. `node provision` and `node move`
copy the disk image of the newest active image covering the server's profile over SSH into the rescue system,
which checks its SHA-256 before `dd` and writes the profile's boot arguments into the ESP's `limine.conf`; the
rescue system never fetches a URL.

A server that starts from the ISO is no node and stores nothing. It is a rescue system of our own, for a provider that
has a drive for an ISO and no rescue system. The released ISO has an empty place of 32 KiB, `azlin/start.cpi`. AzCtl
writes there what one server needs: its network, a join code that works once, and the public key of this computer.
Every other byte stays as it was released, so the rest can be compared with the release. The provider keeps the file, so
no key that lasts is in it.

- The server takes the signed orders of that one computer, on port 443. They are the orders of the rescue system
  (`azlin-node-setup`): list the disks, write the image to the one that the person picked, give it its settings.
- Nothing is written before the order that names the disk and all that is on it.
- Do not put such an ISO at an address on the internet, where some providers want to fetch it from: whoever has the
  address has the join code. Take the rescue system there.
- When the ISO stays in the drive, the server starts the release on its disk and never the one of the ISO. `azctl status
  <block>` and the Overview page then say that the ISO is still in the drive, and the log of the node says
  `iso-in-drive`. A release that is older than the node may run does not start this way.

## Testing without hardware

`azctl test chaos --processes --scenario rolling-upgrade` publishes a dev image signed with the run's key and
rolls it out across the process-mode nodes (each ends, and the keeper, `azctl node-keeper`, starts it as the new release; a server uses kexec). `bad-release`
publishes one signed with a key nobody trusts and checks that no node moves. `azctl test e2e --only images`
stores a 12 MiB file in the environment's sqld and reads it back two rows per query, and checks the images'
guard rails on the real sqld. The real kexec path runs only on Linux (`azctl test kernel`, the VM drills).

## Public downloads

The Storage Server page of the website (azul.rs/storage) offers two downloads: the ISO and AzCtl. They are not built
for the page. They are the artifacts of a release, and `storage-publish.yml` copies them to a public place.

| File | What | From |
|---|---|---|
| `StorageServer-x86_64.iso` | the boot image of one storage server (x86-64 only: arm64 has no ISO) | `iso-image.yml`, image `generic-x86-v1` |
| `AzCtl-macos-arm64.tar.gz` | AzCtl for macOS on Apple silicon | `azctl-standalone.yml` |
| `AzCtl-linux-x86_64.tar.gz` | AzCtl for Linux on x86-64 | `azctl-standalone.yml` |
| `StorageServer-x86_64.kernel.config`, `SOURCES.txt` | the kernel configuration of the ISO and the pinned upstream inputs it was built from (the kernel is GPL-2.0, so the ISO is never published without them) | `iso-image.yml`, the manifest |
| `SHA256SUMS` | the SHA-256 of every file above | the publish job |

The public place is a repository that holds nothing but these files (`fschutt/azlin-storage-downloads`, or the one the
repository variable `STORAGE_DOWNLOADS_REPO` names). Each publish makes the release `storage-<tag>` there once, and never
changes it, and replaces the assets of the release `storage-latest`. The page links `storage-latest`, so its addresses
never change. The token that writes there is a fine-grained token of that one repository. It cannot touch azul or this
repository. The site build needs no network: the deploy asks GitHub which assets exist and marks the others "Coming soon".

The files are not signed. CI never signs (see above), and no key of ours signs a download yet. The job checks what it
can: the run ids are runs of the right workflows, AzCtl was built from the tag's own commit, the ISO's manifest names the
tag and the commit and its SHA-256 matches the file, the AzCtl files are executables of the right platform, and every
published file is downloaded again from its public address and compared.

One-time setup. The token is made in the browser (Settings, Developer settings, Fine-grained tokens): resource owner
`fschutt`, only the repository `azlin-storage-downloads`, permission Contents: read and write, nothing else. `gh secret set`
asks for it on its own line, so it is never in a file or a shell history.

```sh
gh repo create fschutt/azlin-storage-downloads --public --add-readme --description "Downloads of the Azlin Storage Server: the ISO and AzCtl"
gh api -X PUT repos/fschutt/azul-apps/environments/public-release           # add yourself as a required reviewer in the web UI if you want a stop
gh secret set STORAGE_DOWNLOADS_TOKEN --env public-release -R fschutt/azul-apps
gh variable set STORAGE_DOWNLOADS_REPO --body fschutt/azlin-storage-downloads -R fschutt/azul-apps   # only for another name
```

Every release:

```sh
azctl release prepare v1.0.0 --floor v1.0.0 --min-from v1.0.0 --approvers-min 1   # the first release takes itself as floor
git push origin main v1.0.0
gh workflow run iso-image.yml -f tag=v1.0.0 -f profile="all non-draft"
gh workflow run azctl-standalone.yml --ref v1.0.0                                  # platforms: all
# after both finished (`gh run list`), and after `azctl image reproduce` if the ISO is to be trusted:
gh workflow run storage-publish.yml -f tag=v1.0.0 -f iso_run=<iso-image run id> -f azctl_run=<azctl-standalone run id>
gh workflow run storage-publish.yml -f tag=v1.0.0 -f iso_run=<id> -f azctl_run=<id> -f dry_run=false
gh workflow run rust.yml -R fschutt/azul -f run_mode=website                       # the site shows the buttons live
```

The first command of the two publish runs is a dry run: it checks and assembles the files, and you can download them
from the run (`storage-downloads-<tag>`). Nothing is published until `dry_run=false`.

