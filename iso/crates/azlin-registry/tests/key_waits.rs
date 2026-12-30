//! No server gives a device a key before its wait is over (planning/architecture.md section 7.5, section 2.4 "Time is the leader's stamp,
//! checked").
//!
//! *Example.* A thief has the paper with Anna's code and lets his laptop in. Bob, the second owner, has 48 hours to stop him. That is worth
//! something only if no server lets the laptop in earlier: not when a server starts again and has forgotten how long the laptop waits, not when
//! a clock jumps ahead, and not when some of the servers believe that the time is up.
//!
//! What the servers are here, and at which doors a device asks them, stands in `cluster/mod.rs`.

mod cluster;

use std::path::{Path, PathBuf};

use azlin_contract::native::Right;
use azlin_creds::{Scope, Scopes};
use azlin_escalate_e2::account::{add, Account, Draft};
use azlin_escalate_e2::people::Device;
use azlin_escalate_e2::world::{team, AnnaIs, Has, People};
use azlin_escalate_e2::{check, order, Fault};
use azlin_regbase::LeaderTime;
use azlin_registry::check::Reach;
use azlin_registry::dispatch::team_log::keys::KeyRefused;
use azlin_registry::dispatch::team_log::NotAdded;
use azlin_registry::session::{Reaches, RefreshOutcome};
use azlin_seams::{Epoch, Span};
use azlin_teamlog::{AppName, Op, OpName};
use azlin_timeguard::{Held, How, Leadership, Passed};
use azlin_wire::question::Ask as _;
use azlin_wire::values::Setting;
use azlin_wire::verbs::{KeysOf, SpaceKeyGet};

use cluster::{is_no, Asks, Became, Clock, Group};

/// Who lets Anna's new laptop in. None of them can do it at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Through {
    /// Bob, the other owner. He has no passkey at hand, so it could be a program on his computer.
    OtherOwner,
    /// The code on her paper.
    Paper,
    /// Two of her contacts.
    Contacts,
}

impl Through {
    const ALL: [Through; 3] = [Through::OtherOwner, Through::Paper, Through::Contacts];

    const fn wait(self) -> Span {
        match self {
            Through::OtherOwner => order::WITHOUT_PASSKEY,
            Through::Paper => order::PAPER,
            Through::Contacts => order::CONTACTS,
        }
    }
}

/// Anna's new laptop, which waits.
struct Story {
    account: Account,
    people: People,
    group: Group,
    laptop: Device,
    asks: Asks,
    /// The order that ends the wait with a no.
    stop: Op,
    /// The end of the wait.
    ends: LeaderTime,
}

impl Story {
    /// The order to let the laptop in was written a moment ago. `number` decides all random bytes.
    fn of(through: Through, servers: u64, number: u64) -> Result<Story, Fault> {
        let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, number)?;
        let mut group = Group::of(servers, &account)?;
        let laptop = Device::draw(people.anna.id, account.dice())?;
        let lets_in = add(&laptop);
        let what = "a new laptop for Anna";
        let sent = match through {
            Through::OtherOwner => {
                let bob = &people.other(0)?.device;
                account.takes(what, Draft::new(bob, lets_in))?
            }
            Through::Paper => {
                let paper = people.anna.paper.typed()?;
                account.takes(what, Draft::new(&paper, lets_in))?
            }
            Through::Contacts => {
                let cards = people.anna.two_cards()?;
                account.takes(what, Draft::new(&cards, lets_in))?
            }
        };
        account.waits_until(&sent, OpName::DeviceAdd, through.wait())?;

        // Whoever has the paper has Anna's key too, and could wrap it to the laptop at once. The servers do not keep it.
        let refused = group.refuse_a_key_for(&account, &laptop)?;
        if refused != NotAdded::Key(KeyRefused::NoClaim) {
            return Err(Fault(format!(
                "a key for a laptop that waits is refused with {refused:?}"
            )));
        }
        group.hears(&account)?;

        let asks = Asks::of(account.number(), &laptop, account.dice())?;
        let ends = group.waits_until(&asks)?;
        check(
            "the servers know the end of the wait",
            Some(ends) == account.now().checked_add(through.wait()),
        )?;
        group.nobody_opens("a moment after the order", &asks)?;
        Ok(Story {
            stop: sent.stop(),
            account,
            people,
            group,
            laptop,
            asks,
            ends,
        })
    }

    /// Time passes for everybody.
    fn passes(&mut self, time: Span) -> Result<(), Fault> {
        self.account.passes(time)?;
        self.group.passes(time);
        Ok(())
    }

    /// The time moves to so long before the end of the wait.
    fn is_before_the_end(&mut self, left: Span) -> Result<(), Fault> {
        let to = self.ends.checked_sub(left);
        let time = to.and_then(|to| to.elapsed_since(self.group.now()));
        self.passes(time.ok_or_else(|| Fault::new("that time has passed already"))?)
    }

    /// The regular work is done, and nobody lets the laptop in.
    fn stays_shut(&mut self, when: &str) -> Result<How, Fault> {
        let how = self.group.regular_work()?;
        self.group.nobody_opens(when, &self.asks)?;
        Ok(how)
    }

    /// The regular work is done, and everybody lets the laptop in.
    fn opens(&mut self, when: &str) -> Result<(), Fault> {
        self.group.regular_work()?;
        self.group.everybody_opens(when, &self.asks)
    }
}

#[test]
fn no_server_gives_a_key_before_the_wait_is_over() -> Result<(), Fault> {
    for (through, number) in Through::ALL.into_iter().zip(4_001..) {
        let mut story = Story::of(through, 3, number)?;
        story.is_before_the_end(Span::secs(through.wait().as_secs() / 2))?;
        story.stays_shut(&format!("{through:?}: half of the wait"))?;
        story.is_before_the_end(Span::secs(1))?;
        story.stays_shut(&format!("{through:?}: one second is left"))?;
        story.passes(Span::secs(1))?;
        // The servers let nobody in by looking at the clock. An order in the log does it, on all of them at the same place.
        story
            .group
            .nobody_opens("before the regular work", &story.asks)?;
        story.opens(&format!("{through:?}: the wait is over"))?;
        check("the log says so too", story.account.works(&story.laptop)?)?;
    }
    Ok(())
}

// ---- servers that start again ----

/// Every hour one server starts again, and every third time it is the one that leads.
#[test]
fn a_server_that_starts_again_has_not_waited() -> Result<(), Fault> {
    let mut story = Story::of(Through::Paper, 3, 4_010)?;
    for hour in 1..48 {
        story.passes(Span::hours(1))?;
        let server = hour % 3 + 1;
        story.group.starts_again(server)?;
        let when = format!("hour {hour}, server {server} has started again");
        story.group.nobody_opens(&when, &story.asks)?;
        story.stays_shut(&when)?;
    }
    story.is_before_the_end(Span::secs(1))?;
    story.stays_shut("one second is left")?;
    story.passes(Span::secs(1))?;
    story.opens("48 hours, however often somebody started again")
}

/// All of them start again in the same moment, and another one leads afterwards.
#[test]
fn all_servers_start_again_and_the_laptop_still_waits() -> Result<(), Fault> {
    let mut story = Story::of(Through::Paper, 3, 4_011)?;
    story.is_before_the_end(Span::hours(1))?;
    for server in 1..=3 {
        story.group.starts_again(server)?;
    }
    story.group.leads(2)?;
    story
        .group
        .nobody_opens("nobody has written an order yet", &story.asks)?;
    story.stays_shut("one hour is left")?;
    story.is_before_the_end(Span::secs(1))?;
    story.stays_shut("one second is left")?;
    story.passes(Span::secs(1))?;
    story.opens("the wait is over")
}

#[test]
fn a_server_that_was_off_lets_nobody_in_before_it_has_read() -> Result<(), Fault> {
    let mut story = Story::of(Through::Paper, 3, 4_012)?;
    story.is_before_the_end(Span::hours(1))?;
    story.group.stops(3)?;
    story.is_before_the_end(Span::ZERO)?;
    story.opens("the two others")?;

    // Server 3 has not read that the laptop counts now. Without the log it knows no more than an hour ago.
    story.passes(Span::hours(5))?;
    story.group.starts_again(3)?;
    check(
        "server 3 says no before it has read",
        story.group.is_shut_at(3, &story.asks)?,
    )?;
    story.opens("server 3 has read the log")
}

/// Nobody leads, so nobody writes a time, and the wait does not end by itself.
#[test]
fn a_group_that_was_off_does_its_work_first() -> Result<(), Fault> {
    let mut story = Story::of(Through::Paper, 3, 4_013)?;
    story.is_before_the_end(Span::hours(3))?;
    for server in 1..=3 {
        story.group.stops(server)?;
    }
    story.passes(Span::hours(6))?;
    for server in 1..=3 {
        story.group.starts_again(server)?;
        story
            .group
            .nobody_opens("some of the servers run", &story.asks)?;
    }
    story.opens("the first regular work after the pause")
}

// ---- clocks that go wrong ----

/// Thirty seconds before the end the clock of the leader jumps. Whatever it shows, no order that it writes ends the wait a second early.
#[test]
fn the_clock_of_the_leader_jumps_ahead() -> Result<(), Fault> {
    let jumps = [
        Span::secs(8),
        Span::minutes(1),
        Span::days(1),
        Span::days(3_650),
    ];
    for (by, number) in jumps.into_iter().zip(4_020..) {
        let jumped = format!("ahead by {} seconds", by.as_secs());
        let mut story = Story::of(Through::Paper, 3, number)?;
        story.is_before_the_end(Span::secs(30))?;
        story.stays_shut("half a minute is left")?;
        story.group.sets_clock(1, Clock::Ahead(by))?;
        for left in (1..30).rev() {
            story.passes(Span::secs(1))?;
            story.stays_shut(&format!("{jumped}, {left} seconds are left"))?;
        }

        // An order of somebody else does not end the wait either. The servers look first what is due, and then at the order.
        let tasks = Op::App {
            name: AppName::new("tasks").map_err(Fault::at("the name of an app"))?,
            body: b"milk".to_vec(),
        };
        let note = Draft::new(&story.people.anna.device, tasks);
        story.account.takes("a note", note)?;
        story.group.hears(&story.account)?;
        story
            .group
            .nobody_opens(&format!("{jumped}, a note"), &story.asks)?;

        story.passes(Span::secs(1))?;
        if by <= Span::secs(10) {
            // Clocks may differ by ten seconds. The leader goes on, held back by its steady clock and by the others.
            story.opens(&jumped)?;
            continue;
        }
        // It does not trust its clock, and the time of the group stands still: the wait ends late and never early.
        let how = story.stays_shut(&format!("{jumped}, the leader cannot say the time"))?;
        check(
            "the leader knows that its clock is wrong",
            matches!(how, How::Held(Held::OwnClock(_))),
        )?;
        story.passes(Span::minutes(1))?;
        story.stays_shut(&format!("{jumped}, a minute later"))?;
        match story.group.leadership()? {
            Leadership::HandOver { to, .. } => story.group.leads(to.get())?,
            Leadership::Keep => {
                return Err(Fault(format!(
                    "{jumped}: a server that does not know the time goes on leading"
                )))
            }
        }
        story.opens(&format!("{jumped}, another server leads"))?;
    }
    Ok(())
}

/// A program that has just started has no steady clock to compare with. So the first time that it writes is the dangerous one.
#[test]
fn a_leader_starts_again_with_a_wrong_clock() -> Result<(), Fault> {
    let wrong = [
        Clock::Ahead(Span::days(3)),
        Clock::AheadAndSure(Span::days(3)),
    ];
    for (clock, number) in wrong.into_iter().zip(4_030..) {
        let mut story = Story::of(Through::Paper, 3, number)?;
        story.passes(Span::hours(1))?;
        story.stays_shut("one hour")?;
        story.group.sets_clock(1, clock)?;
        story.group.starts_again(1)?;
        let when = format!("{clock:?} after a start");
        story.group.nobody_opens(&when, &story.asks)?;
        let how = story.stays_shut(&when)?;
        let held = match clock {
            Clock::Ahead(_) => matches!(how, How::Held(Held::OwnClock(_))),
            Clock::AheadAndSure(_) => matches!(how, How::SlowedByVoters(_)),
            Clock::Right | Clock::AheadAndAlone(_) | Clock::BehindAndAlone(_) => false,
        };
        check("the leader is held back", held)?;
        story.is_before_the_end(Span::secs(1))?;
        story.stays_shut(&format!("{when}, one second is left"))?;
        story.group.sets_clock(1, Clock::Right)?;
        story.passes(Span::secs(1))?;
        story.opens(&format!("{when}, the clock is right again"))?;
    }
    Ok(())
}

/// Five servers. Two of them are sure that the 48 hours are over, and one of the two leads.
#[test]
fn two_servers_that_say_the_time_is_up_end_no_wait() -> Result<(), Fault> {
    let mut story = Story::of(Through::Paper, 5, 4_040)?;
    story.passes(Span::hours(1))?;
    for server in [4, 5] {
        story
            .group
            .sets_clock(server, Clock::AheadAndSure(order::PAPER))?;
    }
    story.group.leads(5)?;
    let how = story.stays_shut("two of five say that the time is up")?;
    check(
        "the three others hold it back",
        matches!(how, How::SlowedByVoters(_)),
    )?;
    let ends = story.ends;
    check(
        "so for the group the time has not passed",
        story.group.has_passed(ends)? == Passed::NotYet,
    )?;

    // The other three are off. Two of five are no majority, so nobody can say what time it is, and nobody can write an order.
    for server in 1..=3 {
        story.group.stops(server)?;
    }
    story.passes(Span::secs(6))?;
    let how = story.group.stamp()?.how;
    check(
        "too few are left to say the time",
        how == How::Held(Held::TooFewVotersHeard {
            heard: 2,
            needed: 3,
        }),
    )?;
    check(
        "that is not a yes",
        story.group.has_passed(ends)?
            == Passed::Unknown {
                heard: 2,
                needed: 3,
            },
    )?;
    check(
        "two servers write no order",
        story.group.regular_work().is_err(),
    )?;
    story
        .group
        .nobody_opens("the two that are left", &story.asks)?;

    for server in 1..=3 {
        story.group.starts_again(server)?;
    }
    story.stays_shut("all five again")?;
    story.is_before_the_end(Span::secs(1))?;
    story.stays_shut("one second is left")?;
    // Server 5 hears from the others that it is wrong, and the operator from server 5. While it leads, no wait has to end.
    story.group.leads(1)?;
    story.passes(Span::secs(1))?;
    story.opens("48 hours by the clocks of the three")
}

/// The other side of it: the group knows no other time than the one of its majority. When the clocks and the signed time of three servers of
/// five are in one hand, the wait ends when that hand wants. So the servers of a group belong into different houses.
///
/// This test shows as well that the ones above can go red: here all doors are open too early.
#[test]
fn more_than_half_decide_what_time_it_is() -> Result<(), Fault> {
    let mut story = Story::of(Through::Paper, 5, 4_041)?;
    story.passes(Span::hours(1))?;
    for server in [3, 4, 5] {
        story
            .group
            .sets_clock(server, Clock::AheadAndSure(order::PAPER))?;
    }
    story.group.leads(5)?;
    story.opens("three of five say that the time is up")
}

/// A device can ask any server. One whose clock is years ahead does not let it in on its own.
#[test]
fn a_server_whose_clock_is_ahead_gives_no_key() -> Result<(), Fault> {
    let ten_years = Span::days(3_650);
    for (through, number) in Through::ALL.into_iter().zip(4_050..) {
        let mut story = Story::of(through, 3, number)?;
        story.group.sets_clock(2, Clock::Ahead(ten_years))?;
        story.group.sets_clock(3, Clock::AheadAndSure(ten_years))?;
        story
            .group
            .nobody_opens(&format!("{through:?}: two clocks are ahead"), &story.asks)?;
        story.passes(Span::hours(1))?;
        story.stays_shut(&format!("{through:?}: an hour later"))?;
        story.group.starts_again(2)?;
        story.group.starts_again(3)?;
        story
            .group
            .nobody_opens(&format!("{through:?}: both started again"), &story.asks)?;
    }
    Ok(())
}

// ---- without signed time ----

/// Somebody owns the line of all servers. He lets no signed answer through and answers the questions for the unsigned time himself: he says that
/// it is two days later. The programs start again and believe him, because nobody tells them otherwise. People go on working, and no wait ends.
#[test]
fn without_signed_time_no_wait_ends() -> Result<(), Fault> {
    let mut story = Story::of(Through::Paper, 3, 4_080)?;
    story.passes(Span::hours(1))?;
    for server in 1..=3 {
        let clock = Clock::AheadAndAlone(order::PAPER);
        story.group.sets_clock(server, clock)?;
    }
    for server in 1..=3 {
        story.group.starts_again(server)?;
    }
    let agreed = story.group.stamp()?.agreed;
    check(
        "nobody can say that this time has passed",
        matches!(agreed, Passed::Unknown { .. }),
    )?;
    story.stays_shut("all clocks say that the 48 hours are over")?;

    for server in 1..=3 {
        story.group.sets_clock(server, Clock::Right)?;
    }
    story.stays_shut("the signed time is back")?;
    story.is_before_the_end(Span::secs(1))?;
    story.stays_shut("one second is left")?;
    // The log is an hour ahead since then. The wait ends when the right clocks have come that far too: late, and not early.
    story.passes(Span::hours(1))?;
    story.passes(Span::secs(1))?;
    story.opens("the clocks say so too")
}

/// The other way round: he holds the clocks back, and the time of the log stands still for two days. Only then the thief shows Anna's paper. An
/// order with the time of the day before yesterday has no 48 hours left as soon as somebody writes the right time again, and nobody would have had
/// the time to say no. So no such wait begins while the time in the log is not the time of the signed clocks, or it counts from then on.
#[test]
fn a_wait_that_begins_without_signed_time_is_no_shorter() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, 4_081)?;
    let mut group = Group::of(3, &account)?;
    let old = account.now();
    account.passes(order::PAPER)?;
    group.passes(order::PAPER);
    for server in 1..=3 {
        group.sets_clock(server, Clock::BehindAndAlone(order::PAPER))?;
    }
    for server in 1..=3 {
        group.starts_again(server)?;
    }

    let laptop = Device::draw(people.anna.id, account.dice())?;
    let paper = people.anna.paper.typed()?;
    let lets_in = Draft::new(&paper, add(&laptop)).signed_at(old);
    account.takes("the paper", lets_in)?;
    let asks = Asks::of(account.number(), &laptop, account.dice())?;
    let mut became = group.is_sent(&account)?;
    group.nobody_opens("without signed time", &asks)?;
    for server in 1..=3 {
        group.sets_clock(server, Clock::Right)?;
    }
    // The leader still writes the old time: what it writes runs no faster than its steady clock. All clocks agree that this time has passed, and
    // that alone does not say how long ago. The next leader writes the right time at once.
    if let Became::Refused(_) = became {
        became = group.is_sent(&account)?;
    }
    group.nobody_opens("the same leader", &asks)?;
    group.leads(2)?;
    match became {
        Became::Taken => {}
        Became::Refused(_) => group.hears(&account)?,
    }

    group.regular_work()?;
    group.nobody_opens("the signed time is back", &asks)?;
    group.passes(Span::secs(order::PAPER.as_secs() - 1));
    group.regular_work()?;
    group.nobody_opens("one second is left", &asks)?;
    group.passes(Span::secs(1));
    group.regular_work()?;
    group.everybody_opens("48 hours after the paper", &asks)
}

// ---- a wait that ends with a no ----

/// Bob does not know the laptop that the paper let in, and stops it. No clock and no start brings it back.
#[test]
fn a_laptop_that_was_stopped_never_comes_in() -> Result<(), Fault> {
    let mut story = Story::of(Through::Paper, 3, 4_060)?;
    story.passes(Span::hours(47))?;
    story.stays_shut("one hour is left")?;
    let bob = story.people.other(0)?;
    let stop = Draft::new(&bob.device, story.stop.clone()).seen_by(&bob.passkey);
    story.account.takes("Bob says no", stop)?;
    story.group.hears(&story.account)?;
    story.group.is_out("Bob said no", &story.asks)?;

    story.passes(Span::hours(1))?;
    story.group.regular_work()?;
    story.group.is_out("48 hours are over", &story.asks)?;
    for server in 1..=3 {
        story.group.starts_again(server)?;
        story
            .group
            .sets_clock(server, Clock::AheadAndSure(Span::days(30)))?;
    }
    story.group.leads(1)?;
    story.group.regular_work()?;
    story
        .group
        .is_out("all clocks say that a month has passed", &story.asks)
}

// ---- the paper alone ----

/// With the paper somebody proves at once that he is Anna, and the servers give him a credential for it. With that he can let a laptop in and
/// read the log, and it opens no door to a key: her key comes to the laptop, 48 hours later.
#[test]
fn the_paper_alone_brings_no_key() -> Result<(), Fault> {
    let mut story = Story::of(Through::Paper, 3, 4_070)?;
    let anna = story.people.anna.id;
    let paper = story.people.anna.paper.typed()?;
    let answers = story.group.answers_to(anna, &paper, story.account.dice())?;
    for answer in answers {
        match answer {
            RefreshOutcome::Granted(grant) => check(
                "a credential that lets a device in, and names none",
                grant.facts.reaches == Reaches::Recovering
                    && grant.facts.device.is_none()
                    && grant.own.is_empty(),
            )?,
            RefreshOutcome::Refused(why) => {
                return Err(Fault(format!(
                    "the paper counts, and it is refused: {why:?}"
                )))
            }
            RefreshOutcome::NotTheNewest { attempt } => {
                return Err(Fault(format!(
                    "only a device counts its questions, and this is number {attempt}"
                )))
            }
        }
    }

    let reach = Scopes::new(vec![Scope::Recovering]).map_err(Fault::at("one scope"))?;
    let reach = Reach::Only(reach);
    for right in Right::ALL {
        // What anybody may ask, a paper of a service that proves itself, and what this credential is for.
        if matches!(right, Right::Anybody | Right::Service | Right::Recovering) {
            continue;
        }
        for may in story.group.answers_without_a_device(anna, &reach, *right)? {
            check(
                &format!("{right:?} is not for the paper: {may}"),
                is_no(&may),
            )?;
        }
    }
    let wants_her_key = SpaceKeyGet {
        of: KeysOf::Owner,
        from: Epoch::FIRST,
        after: Setting::Unset,
    };
    check(
        "and the message that asks for a wrapped key needs one of those rights",
        !matches!(
            wants_her_key.right(),
            Right::Anybody | Right::Service | Right::Recovering | Right::Joining
        ),
    )?;
    story.stays_shut("the paper was shown, and the laptop still waits")?;
    Ok(())
}

// ---- the server program ----

/// All of the above is true for a leader that takes its time from `azlin-timeguard`. So the server has to do that: with the clock of the
/// machine alone, one jump of it would end every wait of the group at once.
#[test]
fn the_server_takes_the_time_of_an_order_from_the_guard() -> Result<(), Fault> {
    let server = Path::new(env!("CARGO_MANIFEST_DIR")).join("../azinit/src/s3d");
    let mut asks_the_guard = false;
    let mut by_the_clock_alone = Vec::new();
    for file in sources_in(&server)? {
        let text = std::fs::read_to_string(&file).map_err(Fault::at("reading a source file"))?;
        for (number, line) in program_of(&text) {
            asks_the_guard |= line.contains("Stamper::taking_office(");
            if line.contains("leader_stamp(") {
                by_the_clock_alone.push(format!("{}:{number}", file.display()));
            }
        }
    }
    if !by_the_clock_alone.is_empty() {
        return Err(Fault(format!(
            "a time that comes from the clock of the leader alone: {by_the_clock_alone:?}"
        )));
    }
    check(
        "a server that takes office makes an `azlin_timeguard::Stamper`",
        asks_the_guard,
    )
}

/// All source files below a folder, without the files of tests.
fn sources_in(folder: &Path) -> Result<Vec<PathBuf>, Fault> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let entries = std::fs::read_dir(&folder).map_err(Fault::at("reading the source"))?;
        for entry in entries {
            let path = entry.map_err(Fault::at("reading the source"))?.path();
            let name = path.file_stem().and_then(|name| name.to_str());
            let of_tests = name.is_some_and(|name| {
                name == "tests" || name.ends_with("_test") || name.ends_with("_tests")
            });
            if of_tests {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|end| end == "rs") {
                found.push(path);
            }
        }
    }
    check("the source of the server is there", !found.is_empty())?;
    Ok(found)
}

/// The lines of a file up to the tests at its end, each with its number, and without the comments.
fn program_of(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines()
        .zip(1..)
        .map(|(line, number)| (number, line))
        .take_while(|(_, line)| !line.starts_with("mod tests {"))
        .filter(|(_, line)| !line.trim_start().starts_with("//"))
}
