# Releases: build, sign, publish, roll out

A release is a set of artifacts in `out/` (`azinit-x86_64`, `azinit-aarch64`, the kernels
`cloud-x86.bzImage`, `t640.bzImage`, `qemu-arm64.Image`, the ISOs and disk images, the host binaries),
a `SHA256SUMS` over them, a signature of `SHA256SUMS`, and one `releases` row per target in Turso with
the download URL. Nodes trust a release by its signature, never by where it came from (D27, D34).

No release has been cut yet (there is no `iso/releases/` yet). azul-apps runs no CI, so the CI path below
(`iso-release.yml`) is written but unused; the local path without GitHub (`--offline`, below) is the one to
take today. Upgrades are proven in process mode only; the real kexec has not run.

Decided on 2026-10-21, not built yet: the images go into Turso and nodes pull them from there only. R2 is
no longer a mirror or a store for images; the amendment of the same day dropped it
([DECISIONS-2026-10-21.md](../../planning/research/DECISIONS-2026-10-21.md); the plan is
[notes/plans/iso-images-in-turso.md](../../notes/plans/iso-images-in-turso.md)). Until that is built,
`release publish` uploads to the `azlin-releases` bucket as described below. Its R2 upload is still in the
code and runs only when the `release.r2_*` secrets exist: leave them unset.

## One-time setup

| What | Where | How |
|---|---|---|
| Release signing key | the `release` environment of the GitHub repo (`AZLIN_RELEASE_KEY`), its public half compiled into the image | `azctl release keygen` prints a pair; `gh secret set AZLIN_RELEASE_KEY --env release`; `gh variable set AZLIN_RELEASE_PUBKEY` (comma-separated for current + next key) |
| The compiled-in control URL | `AZLIN_CONTROL_URL` at build time (a release build always has it; dev builds fall back to node.toml) | `gh variable set AZLIN_CONTROL_URL` |
| Dev signing key | `dev/state/release-dev.key`, created on first use; the dev nodes trust it through `dev.release_pubkeys` in node.toml | nothing to do |

## Building everything locally (D59)

```sh
azctl build fetch                 # pinned inputs into ~/.cache/azlin/build: kernel 7.2.12, Limine, Zig, sqld, vendored crates, Debian image
azctl build --all                 # host binaries, image binaries (musl, reproducible), kernels, ISOs, disk images -> out/, SHA256SUMS, manifest.json
azctl build --offline             # the same from the input cache only (D60)
azctl build --kernels --images --target cloud-x86    # one target
azctl build check-inputs          # newer kernel / Limine / Zig and known CVEs
```

On macOS the kernels and images build inside the pinned Debian container (`image/Dockerfile`); Docker,
colima or OrbStack all work. Two builds of the same inputs produce the same `SHA256SUMS`; the CI release
job builds twice and compares.

## Cutting a release

```sh
azctl build --all
azctl release prepare v2          # copies out/SHA256SUMS to releases/v2/, commits, tags v2
git push origin main v2
gh workflow run iso-release.yml -f tag=v2
```

The workflow builds the tag twice on clean runners, compares both `SHA256SUMS` with the committed one,
signs in the `release` environment (which can require a reviewer), uploads the artifacts and the signature
to the GitHub release, and deploys the Workers (`wrangler deploy --env trial`). Then:

```sh
azctl release publish v2          # artifacts, SHA256SUMS and .sig to the azlin-releases bucket (first block); releases rows in Turso
azctl test release v2             # fetches the published sums and signature, verifies, compares with the local build, runs the suites
```

Without GitHub (D60): `azctl build --offline && azctl release sign v2 --offline && azctl release publish v2
--offline`; the signing key comes from the secrets repo and CI re-verifies the bytes later.

The releases bucket (`azlin-releases`) is public for reads: nodes fetch kernels and sums without
credentials; the signature is what they check.

## Rolling out

```sh
azctl rollout start v2                         # canary first (highest slot), one node per block, waits per node
azctl rollout start v2 --block b1 --soak-secs 1200
azctl rollout status                           # desired against running release, the halt flag, recent actions
azctl rollout halt --reason "latency up"       # freezes every rollout (nodes honour the knob)
azctl rollout resume
azctl release allow-downgrade v1 --out v1.downgrade   # with the release key, where releases are signed
azctl rollback v1 --permission v1.downgrade    # every node (of --block) back to v1 at once
```

**No downgrade without the release key (F17).** The signature names its release (`azlin-sig-v2 <key
id> <version> <sig>` over `azlin-release-v2`, the version and `SHA256SUMS`), so a release row cannot
pass old bytes off as a new version. Every release ever published stays validly signed, so the
version is checked twice. s3d keeps the highest release it ran (`release-floor.json` on its first
data disk) and refuses a lower ordered version before it fetches anything. init, which stages the
kernel, decides again on its own: it refuses a version below what runs or below its own floor
(`release-floor` in the ESP, which s3d cannot write, raised when a slot is promoted), and a version
it cannot order. A floor file that exists and does not read refuses every hand-over and raises an
error event; a missing one is the first boot.

A downgrade needs a permission the release key signed for that exact version
(`azlin-downgrade-v1 <key id> <version> <sig>`). `azctl rollback --permission` hands it to every node
(`POST /admin/allow-downgrade`, the admin token), which checks it and passes it to init with the
kernel (`/run/azlin/next/downgrade.sig`); then it sets `desired_release`. Whoever can write Turso,
or s3d itself, cannot make one. Release tags are ordered versions (`v1`, `v1.2`, `v1.2.3`); a
release build refuses anything else. Test labels (`v-chaos-...`) only roll out in dev builds'
process mode, where no init stages a kernel.

What a node does (`azinit s3d`, M7): on its next control poll it sees `desired_release`; it waits for the
gate (every peer ready and not draining, no missing piece in the block, its own repair done, no halt; this
is the block store's gate: the v1 gate, which puts the server into maintenance and waits until no placement
group drops below the rule because of it, is not built yet),
fetches `SHA256SUMS` and the signature, verifies them for that version against the compiled-in keys, refuses a version below its floor, downloads its target's
kernel, checks the SHA-256, drains for 60 s, writes the kernel and the version to `/run/azlin/next/` and
touches `ready`. `init` copies the kernel into the other ESP slot, records the pending promotion, loads it
with `kexec_file_load` and kexecs (about five seconds, no firmware boot). After ten healthy minutes init
makes the new slot the cold-boot default in `limine.conf`; a panic or hang before that resets into the old
slot and init logs the rollback; an s3d that fails five starts within ten minutes rolls back too (a reboot
into the old default, or the other slot made the default again once promoted; at most once a day).
Every release file is fetched from the control database first (`release_blobs`: `release publish`
stores each kernel and `SHA256SUMS` there in 1 MiB rows, read in order; the versions below every
node's release are retired), then from its URL (the node's resolver, its 7-day stale answers
included), then, when the URL is the node's own block, from each of the block's nodes by IP with the
URL's host as the TLS name, then from the mirror `azctl node-config release_mirror <base URL>` names
(the same paths below it; leave it unset, R2 is no longer a mirror). Where the bytes come from is not a
trust input: each is checked against the signed `SHA256SUMS`, at most 64 MiB, so a control-database
writer can choose among signed releases but cannot make one, and the other sources keep a fix rolling
out while the control plane is down. `rollout start` waits for `node_status.release` and the soak before the
next node; a node that does not come back stops the rollout (`rollout-stopped` in `rollout_log`).

Mixed versions in one block are expected during a rollout (§7.7 rule 1): every persistent format carries a
version and the new release writes the old format until all nodes run it.

## Testing the mechanism without hardware

`azctl test chaos --processes --scenario rolling-upgrade` publishes a test release signed with the dev key
and rolls it out across the three process-mode nodes under load (they re-execute themselves instead of
kexec). `bad-release` publishes one with an untrusted signature and checks that no node moves and every
node logs an `upgrade` error. `upgrade-panic` and `upgrade-hang` make the canary die or never answer
and check that the rollout stops with the block still serving. `mixed-versions` keeps one node on the
new release for a while before the rest follow. The real kexec path is exercised by `azctl test e2e --vms`
with a published release and on the first server; neither has run yet.
