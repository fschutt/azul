//! What the tests of the devices stand on: a company with four people, new devices with real keys, and steps that are applied
//! and written.

use azlin_keys::UnixTime;
use azlin_policy::Policy;
use azlin_regbase::{AccountId, AccountKind, DayStart, DeviceId, MemberId};

use crate::apply::{Applied, ApplyCtx};
use crate::devices::{
    begin, sweep_begins, BeginSweep, Begun, DeviceKeys, DeviceOutcome, DeviceRefusal, EnrollBegin,
    Vouched,
};
use crate::rows::{DeviceRow, DeviceState, MemberRow, RevokeReason};
use crate::store::{Change, PageLimit, RegistryRead};
use crate::testkit::{devices_out, keys_with, signing_key, Fixture};

/// Eight in the morning on the day on which every fixture starts.
pub const NOW: u64 = 1_800_000_000;

pub const DAY: u64 = 86_400;

pub fn at(unix: u64) -> UnixTime {
    UnixTime::from_secs(unix)
}

/// The day in which `unix` lies.
pub fn day(unix: u64) -> DayStart {
    DayStart::of(at(unix))
}

/// A device that nobody knows yet. The number and the keys come out of the seed.
pub struct NewDevice {
    pub id: DeviceId,
    pub keys: DeviceKeys,
}

pub fn new_device(seed: u8) -> NewDevice {
    NewDevice {
        id: DeviceId::from_bytes([seed; 16]),
        keys: DeviceKeys {
            bundles: keys_with(&signing_key(seed)),
            hardware: None,
        },
    }
}

/// The word of the sign-in for exactly this question.
pub fn word_for(cmd: &EnrollBegin) -> Vouched {
    Vouched::for_tests(cmd.account, cmd.member, cmd.device)
}

/// A company with an owner, an admin and two members.
pub struct World {
    pub f: Fixture,
    pub account: AccountId,
    pub owner: MemberId,
    pub admin: MemberId,
    /// She has one device that counts.
    pub alice: MemberId,
    /// He has two.
    pub bob: MemberId,
    /// The rules of all of them.
    pub rules: Policy,
    /// The number of the last step.
    pub index: u64,
}

impl World {
    pub fn business() -> World {
        let f = Fixture::business(1, 2);
        World {
            account: f.account,
            owner: f.owner,
            admin: f.admins[0],
            alice: f.members[0],
            bob: f.members[1],
            rules: Policy::defaults(AccountKind::Business),
            index: 100,
            f,
        }
    }

    /// The next step at this time.
    pub fn next(&mut self, unix: u64) -> ApplyCtx {
        self.index += 1;
        self.f.ctx(self.index, unix)
    }

    /// What `member` sends for his new device.
    pub fn asks(&self, member: MemberId, new: &NewDevice) -> EnrollBegin {
        EnrollBegin {
            account: self.account,
            member,
            device: new.id,
            keys: new.keys.clone(),
            label_sealed: None,
            evidence: None,
        }
    }

    /// He asks, and the sign-in of the company has said that it is he.
    pub fn run(&mut self, unix: u64, cmd: &EnrollBegin) -> Applied<DeviceOutcome<Begun>> {
        self.run_with(unix, &word_for(cmd), cmd)
    }

    /// Somebody asks with this word.
    pub fn run_with(
        &mut self,
        unix: u64,
        word: &Vouched,
        cmd: &EnrollBegin,
    ) -> Applied<DeviceOutcome<Begun>> {
        let ctx = self.next(unix);
        let applied = begin(&self.f.reg, &ctx, word, &self.rules, cmd).unwrap();
        self.f.commit(&applied).unwrap();
        applied
    }

    /// A new device of `member` asks at [`NOW`].
    pub fn begin(&mut self, member: MemberId, new: &NewDevice) -> Applied<DeviceOutcome<Begun>> {
        let cmd = self.asks(member, new);
        self.run(NOW, &cmd)
    }

    /// The device is taken out, as an entry of the team log does it.
    pub fn takes_out(&mut self, device: DeviceId) {
        let ctx = self.next(NOW);
        let out = devices_out(&self.f.reg, &ctx, &[device], RevokeReason::DeviceRemoved).unwrap();
        self.f.commit(&out).unwrap();
    }

    pub fn sweep(&mut self, unix: u64, limit: usize) -> Applied<BeginSweep> {
        let ctx = self.next(unix);
        let limit = PageLimit::new(limit).unwrap();
        let applied = sweep_begins(&self.f.reg, &ctx, limit).unwrap();
        self.f.commit(&applied).unwrap();
        applied
    }

    pub fn device(&self, id: DeviceId) -> DeviceRow {
        self.f.reg.device(&id).unwrap().unwrap()
    }

    /// The devices of a member, in the order of their numbers.
    pub fn devices_of(&self, member: MemberId) -> Vec<DeviceRow> {
        let rows = self.f.reg.devices_of_member(&self.account, &member);
        rows.unwrap()
    }

    /// The first device of the member that counts.
    pub fn active_device(&self, member: MemberId) -> DeviceId {
        let mut rows = self.devices_of(member).into_iter();
        let active = rows.find(|row| row.state == DeviceState::Active);
        active.unwrap().device
    }

    pub fn edit_member(&mut self, member: MemberId, edit: impl FnOnce(&mut MemberRow)) {
        let mut row = self.f.reg.member(&self.account, &member).unwrap().unwrap();
        edit(&mut row);
        self.f.reg.seed(&[Change::PutMember(row)]);
    }

    /// Writes the row of a device as somebody else has left it.
    pub fn edit_device(&mut self, device: DeviceId, edit: impl FnOnce(&mut DeviceRow)) {
        let mut row = self.device(device);
        edit(&mut row);
        self.f.reg.seed(&[Change::PutDevice(row)]);
    }

    /// A device of `member` that asked so many days before [`NOW`], and nobody has let it in.
    pub fn asked_days_ago(&mut self, account: AccountId, member: MemberId, days: u64) -> DeviceId {
        let id = self.f.add_device(account, member, DeviceState::Pending);
        self.edit_device(id, |row| row.last_seen = day(NOW - days * DAY));
        id
    }
}

/// The answer to a step that is done.
pub fn reply<T: Copy>(applied: &Applied<DeviceOutcome<T>>) -> T {
    match applied.reply {
        DeviceOutcome::Done(reply) => reply,
        DeviceOutcome::Refused(why) => panic!("refused: {why:?}"),
    }
}

/// Why a step was refused. A refusal changes nothing and nobody hears of it.
pub fn refusal<T: core::fmt::Debug>(applied: &Applied<DeviceOutcome<T>>) -> DeviceRefusal {
    match &applied.reply {
        DeviceOutcome::Refused(why) => {
            assert_no_effect(applied);
            *why
        }
        DeviceOutcome::Done(reply) => panic!("it is done: {reply:?}"),
    }
}

/// The step changes nothing and nobody hears of it.
pub fn assert_no_effect<R: core::fmt::Debug>(applied: &Applied<R>) {
    assert!(
        applied.changes.is_empty() && applied.events.is_empty() && applied.effects.is_empty(),
        "{applied:?}"
    );
}
