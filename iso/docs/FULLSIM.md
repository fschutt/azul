# The whole system on one machine

AzCtl's Local page starts it with one button: the **Local stack** card's Start all (the stage-0
preset), then **Check it works**, then **Open AzDrive (test profile A)** to buy with the test card
and upload and **(test profile B)** to read it back; from a terminal `azctl dev stack up --check`
does the same ([../../local/README.md](../../local/README.md)). `local/fullsim.sh` is the
command-line wrapper this page follows: it builds, runs `azctl dev stack up --check` for stage 0
and starts AzCtl.

`local/fullsim.sh` starts every part of Azlin on this computer, the way production runs them, with
fake money only: the control plane and payment database (AzCtl's own stand-in for Turso, or sqld
when Local testing chooses it), the environment's
own secrets repo, the operator's keys and a signed price ladder, the payment sandbox (Stripe-,
GoCardless-, dLocal- and EBANX-shaped test providers, loopback only), the token server selling
through it, the stage 0 storage server with 12 simulated disks under the signed 4 + 2 map, the
off-site copy, the watcher and its alerts, the iroh relay and the apps' database. Then AzDrive
buys a drive from it, stores files on it and reads them back on a second computer, and AzCtl
shows the money and the bytes arriving.

The same script runs on macOS and on Linux. On macOS the storage server runs as a host process
with directory disks (`--processes`, the default there); on Linux it boots the Azlin image in QEMU
with 12 sparse disk images (`--vms`, the default there). Everything else is the same.

## Start it

Once, the tools: Node.js (the Workers; wrangler comes through npx), Python 3.11+ (the scripts),
a Rust toolchain; on Linux also QEMU with KVM and the image (`cd iso && cargo run -p azctl
--features dev -- build --image-binaries --kernels --images`). The azul checkout sits next to this
repository (`../azul`) for AzDrive and AzCtl.

```sh
cd azul-apps                       # a checkout of main
local/fullsim.sh                   # builds azctl, azinit and the sandbox, starts everything,
                                   # makes a smoke purchase, starts AzCtl if it is built
```

It takes about two minutes on a warm build and prints every address, the logs and what to do
next. `local/status.sh` shows what runs; `--disks N` changes the disk count (at least 6),
`--worker-token` runs the token server's Worker build in workerd instead of azctl's native one.

| Part | Address |
| --- | --- |
| token server | `http://127.0.0.1:8081` (`/v1/tiers`) |
| payment sandbox | `http://127.0.0.1:8784` (test cards and test IBANs only) |
| storage (S3, the load balancer) | `http://127.0.0.1:9000`; the server `:9001`, admin `:9101` |
| control plane (sqld) | `http://127.0.0.1:8080` |
| watcher | `http://127.0.0.1:8783`, its schedule every 5 minutes; notices go to `:8799` |
| off-site copy (WebDAV stand-in) | `:8797` (fault admin `:8798`) |
| apps database, relay, AzMeet | `:8082`, `:3340`, `:8790` |

Debug ports for AzDrive's scripted runs start at 8800.

## Buy a drive in AzDrive, by hand

```sh
cd ../azul
cargo build --release -p AzDrive --features fake-providers   # the fakes exist only in such a build
. ../azul-apps/local/state/env                               # the stack's addresses
target/release/AzDrive --data-dir /tmp/azdrive-try           # its own data folder
```

1. **+ Add drive... > Buy storage.** AzDrive asks where you live, with its guess from the
   system's locale picked. *Proves:* the country decides the currency, the prices and the
   payment methods (`GET /v1/tiers?country=`, `/v1/checkout/options`); a sanctioned country is
   refused there.
2. **A tier, "Card", the consent box, Buy.** *Proves:* a checkout at the token server with the
   app's claim key, through the provider the token server picked; the checkout is on the
   keyring's list before anything is paid.
3. **The popover:** a lock with the page's host (`127.0.0.1:8784 - card fields by Fake
   Stripe`), the card artwork and the sandbox's card fields. Type `4242 4242 4242 4242`, any
   future `MM / YY`, any CVC, your name, then **Pay**. `4000 0025 0000 3155` asks for 3-D
   Secure (press Complete), `4000 0000 0000 0002` is declined (the popover says why; Pay again
   with another card). *Proves:* the fields page talks to the app only through cancelled
   navigations (`/_bridge/...`), the app's Pay reaches the page as a fragment command, the
   sandbox's signed webhook approves the checkout.
4. **The drive appears**, encrypted as it arrives: its recovery sheet shows the recovery code;
   type the groups it asks for. *Proves:* the sealed sign-up opened with the claim key, the
   period tokens issued blind and kept, the drive encrypted on this computer.
5. **Copy files and folders into it** (paste or drop). *Proves:* every file is compressed and
   encrypted before it leaves; the bucket holds random names only.

AzCtl, the operator's window (`AZ_LINK_PATH=../azul/target/azul-lib cargo build -p AzCtl --features dev` in this
repository; `local/fullsim.sh` starts it when it is built): Customers > Payments shows the
checkout and the payment, Finance the journal entry and the VAT, Servers & disks and Health the
server's 12 disks, its placement groups and the stored bytes, Alerts what the watcher opened,
Local environment the stack itself. The same from a shell:

```sh
export AZLIN_DEV_STATE=$PWD/local/state/dev
iso/target/debug/azctl --env dev payments list --all     # the checkout, the payment
iso/target/debug/azctl --env dev finance journal         # the sale, VAT, the hash chain
iso/target/debug/azctl --env dev check                   # every shard of a sample of chunks
iso/target/debug/azctl --env dev connections             # drives, devices, the drive pools
```

A window AzDrive keeps its secrets (drive sessions, unfinished checkouts) in the file
`AZ_KEYRING_FILE` names - the env file sets it to the profile's `keyring.json` - and never in the
login keychain your own apps use. A second AzDrive, the "other computer", gets a file and a data
folder of its own:

```sh
AZ_KEYRING_FILE=/tmp/azdrive-two/keyring.json target/release/AzDrive --data-dir /tmp/azdrive-two
```

There: + Add drive... > "Pick up a paid drive with a claim code", then the drive's menu > "Unlock
with the recovery code". AzDrive prints the claim code only for a cash purchase; the scripted run
below reads a card purchase's from the first profile's keyring file while the checkout is open
and does this part for you.
(An azul older than the keyring-file change, df7161f9d, keeps a window app's secrets in the login
keychain: run one window AzDrive at a time then.)

## The whole flow, scripted

```sh
local/fullsim-drive.sh --bin ../azul/target/release/AzDrive
```

It runs `../azul/scripts/azdrive_fullsim_e2e.py`: the real AzDrive, headless, does everything of
the section above (the sandbox's page is played by the script the way its own script plays it:
nothing loads in a headless web view), copies a 5 MB file and a folder of 24 small files into the
new drive, and a second AzDrive profile - another computer, its own keyring - picks the drive up
with the purchase's claim code, unlocks it with the recovery code and copies everything back:
the sha256 of every file must match. Then it shows where the new chunks lie:

```
chunk 708f966d86a06d78c788f481cc6f0be9  pg     6  on n1: 6 of 6 shards  (parity True, hash True)
    shard 0 data    disk 1 (n1/azlin-data0)      ok
    shard 1 data    disk 9 (n1/azlin-data6)      ok
    ...
    shard 5 parity  disk 12 (n1/azlin-data9)     ok
```

every chunk 4 data and 2 parity shards on 6 different disks (`local/shards.py new`, from `azctl
check --deep`: the server reads each shard where it lies, checks it against its hash and
recomputes the parity), and the payment and the journal entry. `--card 4000002500003155` pays
with 3-D Secure, `--decline-first` tries the declined card first, `--pay blik` buys as a payer in
Poland does (the tiers in zloty, the BLIK page in the popover, the sandbox's test code `123456`
approved on its fake phone). Logs, screenshots and `result.json` stay in
`local/state/fullsim-drive/<time>/`.

## Thousands of small files

```sh
local/fullsim-drive.sh --bin ../azul/target/release/AzDrive --pack-files 5000
```

An encrypted drive packs small files into shared pack objects. The run copies 5,000 small files
into the drive (half under `keep/`, half under `drop/`) and checks the bucket holds far fewer
objects than files; the second profile reads them all back, deletes `drop/`, starts again and
idles through a maintenance round (`--maintain-wait`, 120 s: sparse packs repacked, emptied ones
retired), then reads `keep/` back once more - byte for byte.

## A disk dies under an upload

```sh
local/fullsim-drive.sh --bin ../azul/target/release/AzDrive --disk-kill
```

While a 120 MB file uploads, `local/drills/disk.sh pull n1 azlin-data3` takes a data disk away
(the server's fault layer in process mode: every read and write of that disk fails as a pulled
disk's does; a hot-unplug of the VM's disk in VM mode). What must hold:

- the upload goes on and completes: the new chunks go to the other 11 disks, 6 shards each;
- the repair rebuilds what the disk held on the other disks: every group back at 6 of 6
  (`azctl repair status`, `local/shards.py summary`), `azctl check` not red;
- the server restarts with the disk back (`azctl dev node restart n1`), the groups settle, and
  the running AzDrive lists the drive and takes one more file;
- the second computer reads every file back, byte for byte.

`local/drills/disk.sh plug n1 azlin-data3` gives a pulled disk back without a restart. The other
disk drills (bad sectors, a slow disk, a disk dying slowly, a new disk in a free bay) need the VMs:
`local/drills/disk.sh --help` and [STORAGE-TESTS.md](STORAGE-TESTS.md).

## Money: declines, renewals, refunds

```sh
AZLIN_TOKEN_URL=http://127.0.0.1:8081 AZLIN_PAY_SANDBOX=http://127.0.0.1:8784 \
  iso/target/debug/azctl test purchase
```

runs every money path against the stack: a declined card and a real card number refused, the
period tokens, a renewal at the price its checkout locked, a monthly plan with its free month, a
SEPA debit the bank returns, a chargeback, a refund at the provider, every local method of the
token server's countries, a Pix through the dLocal and EBANX stand-ins, and the journal's hash
chain. Afterwards:

```sh
azctl --env dev payments list                 # the open reversals: the returned debit, the chargeback
azctl --env dev finance journal               # each sale and each reversal, the chain verified
azctl --env dev alerts list                   # payment-reversal is open for exactly those
azctl --env dev payments refund <event> --account none --amount <all of it> --yes # an operator's refund of an AzDrive purchase
```

An operator's refund of the drive AzDrive just bought, end to end:

```sh
local/fullsim-drive.sh --bin ../azul/target/release/AzDrive --refund
```

buys and fills the drive as above, then refunds its payment (`azctl payments refund`): the
provider's webhook books the refund on the checkout already handled - an operator's own refund is
no reversal for anyone to accept, and no payment-reversal alert opens for it - the journal shows
the reversal, and `azctl test money` runs the stack's money flows (declined cards and their
reasons, a renewal at the locked price, refunds, a provider that hangs, a sanctioned country, the
books recomputed from the journal).

The watcher evaluates its rules every five minutes, as in production (the loop beside its
Worker: `azctl dev stack status`); `curl -s '127.0.0.1:8783/__scheduled?cron=*/5+*+*+*+*'`
runs it at once.

## Rebuilt something?

```sh
(cd iso && cargo build -p azctl -p azinit -p azul-pay-sandbox --features azctl/dev,azinit/dev)
azctl --env dev dev restart all     # the sandbox, the server and the token server on the new
                                    # build; the drives, payments and books stay
```

`azctl dev restart token|sandbox|nodes` restarts one part. The payment sandbox keeps its test
payments in memory only: it starts empty, so a refund of a payment made before the restart is
refused there. A rebuilt AzDrive needs only a restart of AzDrive.

## Stop, start clean

```sh
local/fullsim.sh --down     # stop everything; `local/fullsim.sh` starts it again (clean storage
                            # and database: `azctl dev up` starts every environment new)
local/fullsim.sh --wipe     # stop and delete local/state (databases, disks, keys, drives)
```

A window AzDrive's entries for the stack's drives stay in the login keychain (`com.azul.keyring`,
accounts `azul-storage/s3/d_...` and `azcloud/checkouts`); Keychain Access removes them.
