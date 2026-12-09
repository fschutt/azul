//! The lights: which paths each role looks at, how the worst path decides, how a measured result
//! replaces a claim, and that every state has a word and a shape that are its own.

use super::*;
use crate::vm::unblock::{of, Basis, Cite, READ_ON};

const PAGE: Cite = Cite { basis: Basis::Page, url: "https://example.test/doc", read: "2026-12-01" };
const GUESS: Cite = Cite { basis: Basis::Memory, url: "", read: "2026-11-01" };

fn row(in_ssh: Reach, in_web: Reach, in_smtp: Reach, out_https: Reach, out_smtp: Reach) -> Unblock {
    let mut entry = *of("hetzner").unwrap();
    entry.in_ssh = Sourced { value: in_ssh, cite: PAGE };
    entry.in_web = Sourced { value: in_web, cite: PAGE };
    entry.in_smtp = Sourced { value: in_smtp, cite: PAGE };
    entry.out_https = Sourced { value: out_https, cite: PAGE };
    entry.out_smtp = Sourced { value: out_smtp, cite: PAGE };
    entry
}

#[test]
fn each_role_looks_at_its_own_paths() {
    assert_eq!(Role::Mail.channels(Direction::Inbound), &[Channel::InSmtp, Channel::InWeb]);
    assert_eq!(Role::Mail.channels(Direction::Outbound), &[Channel::OutSmtp]);
    assert_eq!(Role::Pages.channels(Direction::Inbound), &[Channel::InWeb]);
    assert_eq!(Role::Pages.channels(Direction::Outbound), &[Channel::OutHttps]);
    assert_eq!(Role::Runner.channels(Direction::Inbound), &[Channel::InSsh]);
    assert_eq!(Role::Runner.channels(Direction::Outbound), &[Channel::OutHttps]);
    assert_eq!(Role::Mail.side_channels(), &[Channel::Out587, Channel::Out465]);
    assert!(Role::Pages.side_channels().is_empty() && Role::Runner.side_channels().is_empty());
}

#[test]
fn a_reach_is_a_light_and_the_states_have_their_own_word_shape_and_sentence() {
    use Reach::*;
    assert_eq!(
        [Open, RelayOnly, ClosedAtFirst, Blocked, Capped, Disputed, Reach::Unknown].map(light_of),
        [Light::Open, Light::Open, Light::ClosedAtFirst, Light::Closed, Light::Closed, Light::NotKnown, Light::NotKnown]
    );
    let all = [Light::Open, Light::ClosedAtFirst, Light::Closed, Light::NotKnown];
    for list in [all.map(Light::key).to_vec(), all.map(Light::why_key).to_vec()] {
        let mut sorted = list.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), 4);
    }
    let shapes = all.map(Light::shape);
    assert_eq!(shapes, [Shape::Disc, Shape::Triangle, Shape::Square, Shape::Ring]);
}

#[test]
fn the_worst_path_of_a_light_is_the_light() {
    // mail in needs port 25 and the web ports: one closed path makes the light yellow
    let entry = row(Reach::Open, Reach::Open, Reach::ClosedAtFirst, Reach::Open, Reach::Open);
    assert_eq!(lights(&entry, Role::Mail, &Probe::new()).inbound.light, Light::ClosedAtFirst);
    // a path that is not known does not hide a path that is closed
    let entry = row(Reach::Open, Reach::Unknown, Reach::Blocked, Reach::Open, Reach::Open);
    assert_eq!(lights(&entry, Role::Mail, &Probe::new()).inbound.light, Light::Closed);
    // and a path that is not known makes an otherwise open light not known
    let entry = row(Reach::Open, Reach::Unknown, Reach::Open, Reach::Open, Reach::Open);
    assert_eq!(lights(&entry, Role::Mail, &Probe::new()).inbound.light, Light::NotKnown);
    // pages and runners do not look at port 25
    let entry = row(Reach::Open, Reach::Open, Reach::Blocked, Reach::Open, Reach::Blocked);
    for role in [Role::Pages, Role::Runner] {
        let result = lights(&entry, role, &Probe::new());
        assert_eq!((result.inbound.light, result.outbound.light), (Light::Open, Light::Open), "{role:?}");
    }
    assert_eq!(lights(&entry, Role::Mail, &Probe::new()).outbound.light, Light::Closed);
}

#[test]
fn the_two_lights_of_the_real_rows_for_mail_follow_the_documented_port_25() {
    let digitalocean = lights(of("digitalocean").unwrap(), Role::Mail, &Probe::new());
    assert_eq!(digitalocean.outbound.light, Light::Closed);
    assert!(digitalocean.outbound.verified);
    let hetzner = lights(of("hetzner").unwrap(), Role::Mail, &Probe::new());
    assert_eq!(hetzner.outbound.light, Light::ClosedAtFirst);
    assert_eq!(hetzner.outbound.source, Source::ProviderSays);
    assert_eq!(hetzner.outbound.read, Some(READ_ON));
    let hostinger = lights(of("hostinger").unwrap(), Role::Mail, &Probe::new());
    assert_eq!(hostinger.outbound.light, Light::Closed, "open but five mails a minute is not a mail server");
}

#[test]
fn the_way_to_a_relay_is_told_next_to_the_lights_for_mail_and_changes_no_light() {
    let hetzner = lights(of("hetzner").unwrap(), Role::Mail, &Probe::new());
    let side: Vec<(Channel, Reach)> = hetzner.side.iter().map(|p| (p.channel, p.reach)).collect();
    assert_eq!(side, vec![(Channel::Out587, Reach::Open), (Channel::Out465, Reach::ClosedAtFirst)]);
    assert_eq!(hetzner.outbound.light, Light::ClosedAtFirst);
    assert!(lights(of("hetzner").unwrap(), Role::Pages, &Probe::new()).side.is_empty());
}

#[test]
fn a_measured_open_path_replaces_the_claim_and_the_light_says_so() {
    let entry = row(Reach::Open, Reach::Open, Reach::Open, Reach::Open, Reach::ClosedAtFirst);
    let claimed = lights(&entry, Role::Mail, &Probe::new());
    assert_eq!((claimed.outbound.light, claimed.outbound.source, claimed.outbound.measured_at), (Light::ClosedAtFirst, Source::ProviderSays, None));
    let probe = Probe::new().with(Channel::OutSmtp, true, 1_796_000_000);
    let measured = lights(&entry, Role::Mail, &probe);
    assert_eq!((measured.outbound.light, measured.outbound.source, measured.outbound.measured_at), (Light::Open, Source::Measured, Some(1_796_000_000)));
    assert!(measured.outbound.parts[0].measured.is_some());
    assert_eq!(measured.outbound.parts[0].claim.value, Reach::ClosedAtFirst, "what the provider said is kept next to it");
    assert_eq!(measured.outbound.read, None, "a measured light rests on no page");
    // the inbound light is not touched by a measurement of another path
    assert_eq!(measured.inbound, claimed.inbound);
}

#[test]
fn a_measured_closed_path_keeps_the_way_to_open_it_unless_the_provider_has_none() {
    let probe = Probe::new().with(Channel::OutSmtp, false, 5).with(Channel::InWeb, false, 6);
    // the provider said open and it is not: closed at first where there is a way to open it
    let entry = row(Reach::Open, Reach::Open, Reach::Open, Reach::Open, Reach::Open);
    let result = lights(&entry, Role::Mail, &probe);
    assert_eq!((result.outbound.light, result.inbound.light), (Light::ClosedAtFirst, Light::ClosedAtFirst));
    // the provider has no way: closed
    let mut none = entry;
    none.way = Sourced { value: UnblockWay::NotAtAll, cite: PAGE };
    assert_eq!(lights(&none, Role::Mail, &probe).outbound.light, Light::Closed);
    // what the provider said closed stays as it said
    let blocked = row(Reach::Open, Reach::Open, Reach::Open, Reach::Open, Reach::Blocked);
    assert_eq!(lights(&blocked, Role::Mail, &probe).outbound.light, Light::Closed);
    // a claim that was not known becomes known by the measurement
    let unknown = row(Reach::Open, Reach::Open, Reach::Open, Reach::Open, Reach::Unknown);
    assert_eq!(lights(&unknown, Role::Mail, &Probe::new()).outbound.light, Light::NotKnown);
    assert_eq!(lights(&unknown, Role::Mail, &probe).outbound.light, Light::ClosedAtFirst);
}

#[test]
fn a_light_that_is_measured_for_some_paths_says_so_and_a_later_result_replaces_an_earlier_one() {
    let entry = row(Reach::Open, Reach::ClosedAtFirst, Reach::ClosedAtFirst, Reach::Open, Reach::Open);
    let some = lights(&entry, Role::Mail, &Probe::new().with(Channel::InSmtp, true, 10));
    assert_eq!(some.inbound.source, Source::Both);
    assert_eq!(some.inbound.light, Light::ClosedAtFirst, "the web ports are still the claim");
    let all = lights(&entry, Role::Mail, &Probe::new().with(Channel::InSmtp, true, 10).with(Channel::InWeb, true, 20));
    assert_eq!((all.inbound.source, all.inbound.light, all.inbound.measured_at), (Source::Measured, Light::Open, Some(20)));
    let probe = Probe::new().with(Channel::InSmtp, false, 10).with(Channel::InSmtp, true, 30);
    assert_eq!(probe.get(Channel::InSmtp), Some(Measured { open: true, at: 30 }));
    assert_eq!(probe.get(Channel::OutSmtp), None);
}

#[test]
fn a_light_is_verified_only_when_every_path_is_read_on_a_page_or_measured() {
    let mut entry = row(Reach::Open, Reach::Open, Reach::Open, Reach::Open, Reach::Open);
    assert!(lights(&entry, Role::Mail, &Probe::new()).inbound.verified);
    entry.in_web = Sourced { value: Reach::Open, cite: GUESS };
    let guessed = lights(&entry, Role::Mail, &Probe::new());
    assert!(!guessed.inbound.verified && guessed.outbound.verified);
    assert_eq!(guessed.inbound.read, Some("2026-11-01"), "the oldest day of the paths");
    let measured = lights(&entry, Role::Mail, &Probe::new().with(Channel::InWeb, true, 1));
    assert!(measured.inbound.verified, "the port 25 path is read on a page and the web path is measured");
}

#[test]
fn a_time_is_shown_as_its_day_and_a_time_out_of_range_is_held_to_the_nearest_day() {
    assert_eq!(day_of(3_600), "1970-01-01");
    assert_eq!(day_of(951_786_000), "2000-02-29");
    assert_eq!(day_of(1_796_778_000), "2026-12-09");
    assert_eq!(day_of(4_107_546_000), "2100-03-01");
    assert_eq!(day_of(253_402_218_000), "9999-12-31");
    assert_eq!(day_of(-5), "1970-01-01");
    assert_eq!(day_of(i64::MAX), "9999-12-31");
    assert_eq!(day_of(i64::MIN), "1970-01-01");
}

#[test]
fn the_small_print_says_whose_word_it_is_the_day_and_whether_it_is_only_a_guess() {
    let mut entry = row(Reach::Open, Reach::Open, Reach::Open, Reach::Open, Reach::Open);
    let notes = lights(&entry, Role::Mail, &Probe::new()).outbound.notes("Hetzner");
    assert_eq!(notes.len(), 1);
    assert_eq!((notes[0].key.as_str(), notes[0].get("provider"), notes[0].get("day")), ("azworkspace-vm-light-source-provider", Some("Hetzner"), Some("2026-12-01")));
    let measured = lights(&entry, Role::Mail, &Probe::new().with(Channel::OutSmtp, true, 1_796_778_000)).outbound.notes("Hetzner");
    assert_eq!((measured[0].key.as_str(), measured[0].get("day")), ("azworkspace-vm-light-source-measured", Some("2026-12-09")));
    entry.out_smtp = Sourced { value: Reach::Open, cite: GUESS };
    let guessed = lights(&entry, Role::Mail, &Probe::new()).outbound.notes("Hetzner");
    assert_eq!(guessed.len(), 2);
    assert_eq!(guessed[1].key, "azworkspace-vm-light-unverified");
    let both = lights(&entry, Role::Mail, &Probe::new().with(Channel::InSmtp, true, 1_796_778_000)).inbound.notes("Hetzner");
    assert_eq!(both[0].key, "azworkspace-vm-light-source-both");
}
