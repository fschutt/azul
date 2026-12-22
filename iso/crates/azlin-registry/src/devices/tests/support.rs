//! Helpers of the checks of lane W1-S9c: a world built on the test kit, new devices with real key
//! pairs, assertions about outcomes, and the plan reader (COMMON-W1R R7).

// a helper that no check of the moment needs is no defect of the kit
#![allow(dead_code)]

use std::env::VarError;
use std::fs;
use std::path::PathBuf;

use azlin_keys::{ChainSeq, Secret, SignKeypair, UnixTime};
use azlin_regbase::{
    sign_key_proof, AccountId, Challenge, DayStart, DeviceId, KeyProof, MemberId, ProofPurpose,
};

use crate::apply::Applied;
use crate::devices::{
    apply_device, sweep_holds, DeviceAddFacts, DeviceCmd, DeviceKeys, DeviceOutcome, DeviceRefusal,
    DeviceReply, RecoveryEvidence, SweepReport,
};
use crate::rows::{DeviceRow, DeviceState, EnrolledBy, FamilyRow, MemberRow};
use crate::store::{Change, PageLimit, RegistryRead};
use crate::testkit::Fixture;

/// A leader stamp inside the fixture's day (eight hours into 2027-01-15): not a day start.
pub const NOW: u64 = 1_800_000_000;

/// The enrollment hold of the fixtures' policies: 48 hours, in seconds.
pub const HOLD: u64 = 48 * 3_600;

/// One day in seconds.
pub const DAY: u64 = 86_400;

/// The stamp `unix` seconds after the epoch.
pub fn at(unix: u64) -> UnixTime {
    UnixTime::from_secs(unix)
}

/// The day start of the day `unix` is in.
pub fn day(unix: u64) -> DayStart {
    DayStart::of(UnixTime::from_secs(unix))
}

/// A device that is about to enroll: an id, a real signing key pair and its keys.
pub struct NewDevice {
    /// The device id.
    pub id: DeviceId,
    /// The device's key pair.
    pub pair: SignKeypair,
    /// The keys it registers.
    pub keys: DeviceKeys,
}

/// The new device of this seed (ids and keys are functions of the seed, so a test names them).
pub fn new_device(seed: u8) -> NewDevice {
    let pair = SignKeypair::from_seed(&Secret::from_bytes([seed; 32]));
    NewDevice {
        id: DeviceId::from_bytes([seed; 16]),
        keys: DeviceKeys {
            sign_pub: pair.verify_key(),
            kx_pub: [seed ^ 0x55; 32],
            pq_pub: None,
        },
        pair,
    }
}

impl NewDevice {
    /// This device's proof for `device_enroll_finish` over the challenge of `challenge` bytes.
    pub fn proof(&self, account: &AccountId, challenge: u8) -> KeyProof {
        sign_key_proof(
            ProofPurpose::EnrollFinish,
            account,
            self.id.as_bytes(),
            &Challenge::from_bytes([challenge; 16]),
            &self.pair,
        )
    }
}

/// A registry with accounts, built on the test kit, with the Raft index counted.
pub struct World {
    /// The test kit's fixture (the registry is `f.reg`).
    pub f: Fixture,
    /// The business account.
    pub account: AccountId,
    /// Its owner (two active devices).
    pub owner: MemberId,
    /// Its one admin (two active devices).
    pub admin: MemberId,
    /// A plain member with one active device.
    pub alice: MemberId,
    /// A plain member with two active devices.
    pub bob: MemberId,
    /// The Raft index of the last entry applied.
    pub index: u64,
}

impl World {
    /// The business fixture: an owner, one admin, two members.
    pub fn business() -> World {
        let f = Fixture::business(1, 2);
        let account = f.account;
        let owner = f.owner;
        let admin = f.admins[0];
        let alice = f.members[0];
        let bob = f.members[1];
        World {
            f,
            account,
            owner,
            admin,
            alice,
            bob,
            index: 100,
        }
    }

    /// Applies `cmd` at `unix` as the next Raft entry and commits its changes.
    pub fn run(&mut self, unix: u64, cmd: DeviceCmd) -> Applied<DeviceOutcome> {
        self.index += 1;
        let ctx = self.f.ctx(self.index, unix);
        let applied = apply_device(&self.f.reg, &ctx, &cmd).unwrap();
        self.f.commit(&applied).unwrap();
        applied
    }

    /// Applies `cmd` at `unix` without committing (the leader's dry run).
    pub fn dry(&self, unix: u64, cmd: &DeviceCmd) -> Applied<DeviceOutcome> {
        let ctx = self.f.ctx(self.index + 1, unix);
        apply_device(&self.f.reg, &ctx, cmd).unwrap()
    }

    /// Runs one pass of `sweep_holds` at `unix` with `limit` rows and commits it.
    pub fn sweep(&mut self, unix: u64, limit: usize) -> Applied<SweepReport> {
        self.index += 1;
        let ctx = self.f.ctx(self.index, unix);
        let applied = sweep_holds(&self.f.reg, &ctx, PageLimit::new(limit).unwrap()).unwrap();
        self.f.commit(&applied).unwrap();
        applied
    }

    /// The row of a device.
    pub fn device(&self, id: DeviceId) -> DeviceRow {
        self.f.reg.device(&id).unwrap().unwrap()
    }

    /// The rows of a member's devices, in id order.
    pub fn devices_of(&self, member: MemberId) -> Vec<DeviceRow> {
        self.f
            .reg
            .devices_of_member(&self.account, &member)
            .unwrap()
    }

    /// An active device of the member (the first in id order).
    pub fn active_device(&self, member: MemberId) -> DeviceId {
        self.devices_of(member)
            .into_iter()
            .find(|row| row.state == DeviceState::Active)
            .map(|row| row.device)
            .unwrap()
    }

    /// The families of a device.
    pub fn families(&self, device: DeviceId) -> Vec<FamilyRow> {
        self.f.reg.families_of_device(&device).unwrap()
    }

    /// Changes a member's row.
    pub fn edit_member(&mut self, member: MemberId, edit: impl FnOnce(&mut MemberRow)) {
        let mut row = self.f.reg.member(&self.account, &member).unwrap().unwrap();
        edit(&mut row);
        self.f.reg.seed(&[Change::PutMember(row)]);
    }

    /// A begin of `dev` for `member` at `NOW`, committed.
    pub fn begin(&mut self, member: MemberId, dev: &NewDevice) -> Applied<DeviceOutcome> {
        let cmd = self.begin_cmd(member, dev);
        self.run(NOW, cmd)
    }

    /// The command of a begin.
    pub fn begin_cmd(&self, member: MemberId, dev: &NewDevice) -> DeviceCmd {
        DeviceCmd::EnrollBegin {
            account: self.account,
            member,
            device: dev.id,
            keys: dev.keys.clone(),
            label_sealed: None,
            evidence: None,
        }
    }

    /// The facts of an own-device approval of `dev` for `member` signed by `signer`.
    pub fn own_facts(
        &self,
        member: MemberId,
        dev: &NewDevice,
        signer: Option<DeviceId>,
    ) -> DeviceAddFacts {
        DeviceAddFacts {
            account: self.account,
            member,
            device: dev.id,
            keys: dev.keys.clone(),
            path: EnrolledBy::OwnDevice,
            signer,
            quorum_met: false,
            recovery: None,
            entry_seq: ChainSeq::new(50),
            entry_hash: [0xab; 32],
        }
    }

    /// The facts of a quorum approval of `dev` for `member`.
    pub fn quorum_facts(&self, member: MemberId, dev: &NewDevice) -> DeviceAddFacts {
        DeviceAddFacts {
            path: EnrolledBy::Quorum,
            quorum_met: true,
            ..self.own_facts(member, dev, None)
        }
    }

    /// The facts of a recovery of `dev` for `member` with this evidence.
    pub fn recovery_facts(
        &self,
        member: MemberId,
        dev: &NewDevice,
        recovery: Option<RecoveryEvidence>,
    ) -> DeviceAddFacts {
        DeviceAddFacts {
            path: EnrolledBy::RecoveryCode,
            recovery,
            ..self.own_facts(member, dev, None)
        }
    }

    /// Begins `dev` for `member` and approves it with `facts` made by `make`, both at `NOW`.
    pub fn enroll(
        &mut self,
        member: MemberId,
        dev: &NewDevice,
        make: impl FnOnce(&World, MemberId, &NewDevice) -> DeviceAddFacts,
    ) -> Applied<DeviceOutcome> {
        self.begin(member, dev);
        let facts = make(self, member, dev);
        self.run(NOW, DeviceCmd::EnrollApprove(facts))
    }

    /// A new, active device of `member` that enrolled through its own device (begin and approve).
    pub fn enroll_own(&mut self, member: MemberId, dev: &NewDevice) {
        let signer = self.active_device(member);
        let applied = self.enroll(member, dev, |w, m, d| w.own_facts(m, d, Some(signer)));
        assert_eq!(
            reply(&applied),
            DeviceReply::Enrolled { hold_until: None },
            "an own-device enrollment is active at once"
        );
    }
}

/// The reply of a command that was done; a refusal fails the test.
pub fn reply(applied: &Applied<DeviceOutcome>) -> DeviceReply {
    match applied.reply {
        DeviceOutcome::Done(reply) => reply,
        DeviceOutcome::Refused(why) => panic!("the command was refused: {why:?}"),
    }
}

/// The refusal of a command that was refused; a refusal has no change, no event and no effect, and
/// a command that was done fails the test.
pub fn refusal(applied: &Applied<DeviceOutcome>) -> DeviceRefusal {
    match applied.reply {
        DeviceOutcome::Refused(why) => {
            assert!(
                applied.changes.is_empty()
                    && applied.events.is_empty()
                    && applied.effects.is_empty(),
                "a refusal changes nothing: {applied:?}"
            );
            why
        }
        DeviceOutcome::Done(reply) => panic!("the command was done, not refused: {reply:?}"),
    }
}

/// Asserts that a command changed nothing and told nothing.
pub fn assert_no_effect<R: std::fmt::Debug>(applied: &Applied<R>) {
    assert!(
        applied.changes.is_empty() && applied.events.is_empty() && applied.effects.is_empty(),
        "expected no change, no event and no effect: {applied:?}"
    );
}

// ---- the plan reader (COMMON-W1R R7) ---------------------------------------------------------------

/// The text of `planning/tables.md`: every table of the plan. The clean edition of 2026-11-21 moved the
/// tables out of `architecture.md`, which keeps the text. The file `AZLIN_TABLES_MD` names, else the copy
/// beside this repository's `iso/`. When it is absent the check prints `SKIPPED: tables not present` and
/// passes, unless `AZLIN_TABLES_MD` is set: then an absent file is a failure.
pub fn tables() -> Option<String> {
    let (path, named) = match std::env::var("AZLIN_TABLES_MD") {
        Ok(path) => (PathBuf::from(path), true),
        Err(VarError::NotPresent) => (
            PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../planning/tables.md"
            )),
            false,
        ),
        Err(error) => panic!("AZLIN_TABLES_MD is not readable: {error}"),
    };
    match fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(error) => {
            assert!(!named, "AZLIN_TABLES_MD names {}: {error}", path.display());
            println!("SKIPPED: tables not present ({})", path.display());
            None
        }
    }
}

/// The lines of the table block of `tables.md` whose heading starts with `heading` (`### 2.5 table: the
/// status codes`), up to the next heading of any level (a line inside a code fence is no heading).
pub fn table_block(tables: &str, heading: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    let mut fence = false;
    for line in tables.lines() {
        if line.starts_with("```") {
            fence = !fence;
        }
        if !fence && line.starts_with('#') {
            if inside {
                break;
            }
            inside = line.starts_with(heading);
        }
        if inside {
            out.push(line.to_string());
        }
    }
    assert!(!out.is_empty(), "no table block {heading:?} in tables.md");
    out
}

/// The backticked words (`[a-z][a-z0-9_]*`) of a text, in order.
pub fn backticked_words(text: &str) -> Vec<String> {
    text.split('`')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, word)| word.trim())
        .filter(|word| {
            let mut chars = word.chars();
            chars.next().is_some_and(|c| c.is_ascii_lowercase())
                && word
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
        .map(str::to_string)
        .collect()
}

/// The cells of a markdown table row `| a | b |`.
pub fn cells(line: &str) -> Vec<String> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

/// The data rows of the markdown table under `section`'s first line that contains `header`.
pub fn table_rows(section: &[String], header: &str) -> Vec<Vec<String>> {
    let start = section
        .iter()
        .position(|line| line.starts_with('|') && line.contains(header))
        .unwrap_or_else(|| panic!("no table with header {header:?}"));
    section
        .iter()
        .skip(start + 2)
        .take_while(|line| line.starts_with('|'))
        .map(|line| cells(line))
        .collect()
}
